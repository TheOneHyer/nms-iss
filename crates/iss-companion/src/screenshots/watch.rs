//! Read-only screenshot folder watching and tray correlation.
//!
//! One [`ScreenshotWatch`] owns the enabled [`WatchSource`]s, each folder's
//! watch-start baseline and previous listing, and the pending/attached/dismissed
//! candidate state. A poll asks the injected [`ScreenshotDirectoryLister`] for
//! direct child file metadata at most once per second per enabled folder. It
//! applies [`iss_logic::workbench_screenshot::is_candidate`] to that listing
//! and then uses [`iss_logic::workbench_screenshot::suggest_step`] and
//! [`iss_logic::workbench_screenshot::suggest_observations`] to preselect a
//! unique tray suggestion.
//!
//! The module never creates a `Marker` or `Probe_Snapshot`, never navigates a
//! checklist, never requests focus, and never opens Explorer. Those actions
//! stay in the application's explicit user-action methods. Originals are only
//! ever read; attaching copies bytes through the existing screenshot import
//! service.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iss_logic::companion_checklist::ChecklistDefinition;
use iss_logic::companion_run::{
    MarkerReference as RunMarkerReference, NavigationEntry, ObservationRecordRef,
    ObservationReference as RunReference, ScreenshotSourceKind, ScreenshotSourceMeta,
};
use iss_logic::companion_selector::ObservationReference;
use iss_logic::path_guard::Decision;
pub use iss_logic::workbench_screenshot::{CandidateMeta, CandidateState, Suggestion};
use iss_logic::workbench_screenshot::{
    CorrelationTime, ScreenshotPrompt, is_candidate, suggest_observations, suggest_step,
};
use iss_logic::workbench_state::ScreenshotSourceSetting;

use crate::platform::known_folders::{
    DirectoryLister, KnownFolderResolver, ScreenshotFolderSource,
    discover_known_screenshot_folders, discover_steam_screenshot_folders_with,
};
use crate::run_store::RunTimestamp;
use crate::safety::SafetyRoots;

/// Minimum interval between two listings of one enabled source folder.
pub const SCREENSHOT_WATCH_INTERVAL: Duration = Duration::from_secs(1);
/// The interval in milliseconds, for callers that persist or display it.
pub const SCREENSHOT_WATCH_INTERVAL_MS: u64 = 1_000;

/// One configured `Screenshot_Source_Folder`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WatchSource {
    /// How the folder was discovered.
    pub kind: ScreenshotSourceKind,
    /// Folder to list. It is never opened for writing.
    pub path: PathBuf,
    /// Whether the watcher may list this folder.
    pub enabled: bool,
}

impl WatchSource {
    /// Creates an enabled source.
    #[must_use]
    pub fn new(kind: ScreenshotSourceKind, path: impl Into<PathBuf>) -> Self {
        Self {
            kind,
            path: path.into(),
            enabled: true,
        }
    }

    /// Creates a source with an explicit enabled state.
    #[must_use]
    pub fn with_enabled(
        kind: ScreenshotSourceKind,
        path: impl Into<PathBuf>,
        enabled: bool,
    ) -> Self {
        Self {
            kind,
            path: path.into(),
            enabled,
        }
    }

    /// Builds the watcher source from persisted settings.
    #[must_use]
    pub fn from_setting(setting: &ScreenshotSourceSetting) -> Self {
        Self {
            kind: setting.kind,
            path: PathBuf::from(&setting.path),
            enabled: setting.enabled,
        }
    }

    /// Converts back to the persisted settings form.
    #[must_use]
    pub fn to_setting(&self) -> ScreenshotSourceSetting {
        ScreenshotSourceSetting {
            path: self.path.to_string_lossy().into_owned(),
            enabled: self.enabled,
            kind: self.kind,
        }
    }

    /// Stable case-insensitive identity used to merge settings and runtime
    /// state. The display path keeps the user's original spelling.
    #[must_use]
    pub fn key(&self) -> String {
        source_key(&self.path)
    }
}

impl From<&ScreenshotSourceSetting> for WatchSource {
    fn from(setting: &ScreenshotSourceSetting) -> Self {
        Self::from_setting(setting)
    }
}

/// Stable case-insensitive path identity for source operations.
#[must_use]
pub fn source_key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

/// Why a configured folder is or is not being watched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceAvailability {
    /// The user disabled this source; it is not listed.
    Disabled,
    /// The source is configured but has not had its first listing yet.
    NotListed,
    /// The latest listing succeeded.
    Available,
    /// The source is missing, unreadable, relative, or protected.
    Unavailable { reason: String },
}

impl SourceAvailability {
    /// True only when the latest listing succeeded.
    #[must_use]
    pub const fn is_available(&self) -> bool {
        matches!(self, Self::Available)
    }

    /// True when the source is enabled and not known to be unavailable.
    #[must_use]
    pub const fn is_watchable(&self) -> bool {
        matches!(self, Self::NotListed | Self::Available)
    }

    /// The unavailable/disabled reason, when there is one.
    #[must_use]
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Unavailable { reason } => Some(reason),
            Self::Disabled => Some("disabled by the user"),
            Self::NotListed => Some("not listed yet"),
            Self::Available => None,
        }
    }

    /// Stable label for diagnostics and tests.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::NotListed => "not-listed",
            Self::Available => "available",
            Self::Unavailable { .. } => "unavailable",
        }
    }
}

impl fmt::Display for SourceAvailability {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable { reason } => write!(formatter, "unavailable: {reason}"),
            other => formatter.write_str(other.as_str()),
        }
    }
}

/// One configured source and its current watch status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceStatus {
    /// The configured source.
    pub source: WatchSource,
    /// Current availability.
    pub availability: SourceAvailability,
    /// The resolved folder path after a successful safety check.
    pub resolved_path: Option<PathBuf>,
    /// Last time this folder was listed, if ever.
    pub last_listed_unix_ms: Option<u64>,
}

impl SourceStatus {
    /// True when the source is enabled and available.
    #[must_use]
    pub const fn is_watched(&self) -> bool {
        self.source.enabled && self.availability.is_available()
    }
}

/// Lifecycle state of a tray candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CandidateStatus {
    /// Offered in the tray, awaiting attach or dismiss.
    Pending,
    /// Copied through the screenshot importer and recorded.
    Attached,
    /// Dismissed without copying.
    Dismissed,
}

impl CandidateStatus {
    /// Stable label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Attached => "attached",
            Self::Dismissed => "dismissed",
        }
    }
}

impl fmt::Display for CandidateStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One image offered by the `Screenshot_Tray`.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenshotCandidate {
    /// Stable identity for this session, source, file, and metadata snapshot.
    pub id: String,
    /// Session that was attached when the candidate was found.
    pub session_id: String,
    /// Kind of source folder.
    pub source_kind: ScreenshotSourceKind,
    /// Configured source folder identity.
    pub folder: PathBuf,
    /// Original file name and listing metadata.
    pub meta: CandidateMeta,
    /// RFC 3339 capture time used by the correlation rules.
    pub captured_at: String,
    /// Full read-only source path used by preview and the existing importer.
    pub source_path: PathBuf,
    /// Plausible step/prompt/observation combinations in the time window.
    pub suggestions: Vec<Suggestion>,
    /// Step suggested by `Navigation_History`, if any.
    pub suggested_step: Option<String>,
    /// Prompt suggested when exactly one full suggestion exists.
    pub suggested_prompt_id: Option<String>,
    /// Observation suggested when exactly one full suggestion exists.
    pub suggested_reference: Option<ObservationReference>,
    /// User-selected attach target, preselected only for one suggestion.
    pub selected_step: Option<String>,
    /// User-selected screenshot prompt.
    pub selected_prompt_id: Option<String>,
    /// User-selected observation.
    pub selected_reference: Option<ObservationReference>,
    /// True when the user chose a target instead of accepting the unique
    /// automatic suggestion.
    pub user_changed_suggestion: bool,
    /// Pending, attached, or dismissed.
    pub status: CandidateStatus,
    /// Evidence id created when the candidate was attached.
    pub attached_evidence_id: Option<String>,
}

impl ScreenshotCandidate {
    /// Original file name from the watched folder.
    #[must_use]
    pub fn file_name(&self) -> &str {
        &self.meta.file_name
    }

    /// Capture time used for correlation.
    #[must_use]
    pub const fn capture_time_unix_ms(&self) -> u64 {
        self.meta.capture_time_unix_ms
    }

    /// Read-only source path used for preview and the existing importer.
    #[must_use]
    pub fn source_path(&self) -> &Path {
        &self.source_path
    }

    /// Selected step id.
    #[must_use]
    pub fn step_id(&self) -> Option<&str> {
        self.selected_step.as_deref()
    }

    /// Selected screenshot prompt id.
    #[must_use]
    pub fn prompt_id(&self) -> Option<&str> {
        self.selected_prompt_id.as_deref()
    }

    /// Selected observation reference.
    #[must_use]
    pub const fn reference(&self) -> Option<&ObservationReference> {
        self.selected_reference.as_ref()
    }

    /// True when one activation of Attach can import the candidate.
    #[must_use]
    pub fn attach_enabled(&self) -> bool {
        self.attach_ready()
    }

    /// True when this candidate has a complete selected target and can be
    /// attached with one activation.
    #[must_use]
    pub fn attach_ready(&self) -> bool {
        self.status == CandidateStatus::Pending
            && self.selected_step.is_some()
            && self.selected_prompt_id.is_some()
            && self
                .selected_reference
                .as_ref()
                .is_some_and(|reference| !reference.records.is_empty())
            && self.selection_is_suggested()
    }

    /// True when the selected step/prompt/observation is one of the current
    /// suggestions. A stale selection after new log activity cannot attach.
    #[must_use]
    pub fn selection_is_suggested(&self) -> bool {
        let (Some(step), Some(prompt), Some(reference)) = (
            self.selected_step.as_deref(),
            self.selected_prompt_id.as_deref(),
            self.selected_reference.as_ref(),
        ) else {
            return false;
        };
        self.suggestions.iter().any(|suggestion| {
            suggestion.step_id == step
                && suggestion.prompt_id == prompt
                && &suggestion.reference == reference
        })
    }

    /// Source metadata recorded on the screenshot evidence when attached.
    #[must_use]
    pub fn source_meta(&self) -> ScreenshotSourceMeta {
        let mut meta = ScreenshotSourceMeta::new(
            self.source_kind,
            self.folder.to_string_lossy().into_owned(),
            self.meta.file_name.clone(),
            self.captured_at.clone(),
        );
        meta.suggested_step.clone_from(&self.suggested_step);
        meta.suggested_prompt_id
            .clone_from(&self.suggested_prompt_id);
        meta.suggested_reference = self
            .suggested_reference
            .as_ref()
            .map(run_reference_from_selector);
        meta.user_changed_suggestion = self.user_changed_suggestion;
        meta
    }

    fn recompute_suggestions(&mut self, context: TrayContext<'_>) {
        let suggested_step =
            suggest_step(context.navigation_history, self.meta.capture_time_unix_ms);
        let suggestions = suggested_step
            .as_deref()
            .and_then(|step_id| {
                context
                    .definition
                    .steps
                    .iter()
                    .find(|step| step.id == step_id)
            })
            .map_or_else(Vec::new, |step| {
                suggest_observations(step, context.observations, self.meta.capture_time_unix_ms)
            });

        self.suggested_step.clone_from(&suggested_step);
        self.suggested_prompt_id = None;
        self.suggested_reference = None;
        if let [only] = suggestions.as_slice() {
            self.suggested_prompt_id = Some(only.prompt_id.clone());
            self.suggested_reference = Some(only.reference.clone());
        }
        self.suggestions = suggestions;

        if self.user_changed_suggestion {
            return;
        }
        self.selected_step = suggested_step;
        if let [only] = self.suggestions.as_slice() {
            self.selected_step = Some(only.step_id.clone());
            self.selected_prompt_id = Some(only.prompt_id.clone());
            self.selected_reference = Some(only.reference.clone());
        } else {
            self.selected_prompt_id = None;
            self.selected_reference = None;
        }
    }
}

/// Inputs used to correlate candidates with checklist steps and observations.
#[derive(Debug, Clone, Copy)]
pub struct TrayContext<'a> {
    /// Timestamped explicit step navigation.
    pub navigation_history: &'a [NavigationEntry],
    /// All current `Marker/Probe_Snapshot` references available to the app.
    pub observations: &'a [ObservationReference],
    /// Active checklist definition.
    pub definition: &'a ChecklistDefinition,
}

/// What one watch poll did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchPoll {
    /// Folders listed during this poll.
    pub listed_sources: Vec<PathBuf>,
    /// Newly offered pending candidate ids.
    pub new_candidates: Vec<String>,
}

/// Injected read-only directory metadata source.
///
/// Implementations must list direct children only. They must not recurse,
/// follow links out of the folder, open images for writing, or modify any
/// entry. The production implementation uses `std::fs::read_dir` and metadata;
/// tests use [`TestScreenshotLister`] or a closure.
pub trait ScreenshotDirectoryLister: Send + Sync {
    /// Returns metadata for direct child files.
    fn list_direct_files(&self, directory: &Path) -> io::Result<Vec<CandidateMeta>>;

    /// Resolves a folder for the `Protected_Root` check.
    ///
    /// The default synthetic implementation returns the path unchanged.
    fn resolve(&self, directory: &Path) -> io::Result<PathBuf> {
        Ok(directory.to_path_buf())
    }
}

impl<F> ScreenshotDirectoryLister for F
where
    F: Fn(&Path) -> io::Result<Vec<CandidateMeta>> + Send + Sync,
{
    fn list_direct_files(&self, directory: &Path) -> io::Result<Vec<CandidateMeta>> {
        self(directory)
    }
}

impl<T> ScreenshotDirectoryLister for Arc<T>
where
    T: ScreenshotDirectoryLister + ?Sized,
{
    fn list_direct_files(&self, directory: &Path) -> io::Result<Vec<CandidateMeta>> {
        (**self).list_direct_files(directory)
    }

    fn resolve(&self, directory: &Path) -> io::Result<PathBuf> {
        (**self).resolve(directory)
    }
}

/// Production read-only, non-recursive directory lister.
#[derive(Debug, Clone, Copy, Default)]
pub struct FilesystemScreenshotLister;

impl FilesystemScreenshotLister {
    /// Creates a lister. Construction performs no I/O.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl ScreenshotDirectoryLister for FilesystemScreenshotLister {
    fn list_direct_files(&self, directory: &Path) -> io::Result<Vec<CandidateMeta>> {
        let entries = fs::read_dir(directory)?;
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry?;
            let file_type = entry.file_type()?;
            // No recursion, no directory candidates, and no following links
            // out of the watched folder.
            if !file_type.is_file() || file_type.is_symlink() {
                continue;
            }
            let metadata = entry.metadata()?;
            let modified = system_time_unix_ms(metadata.modified());
            let created = system_time_unix_ms(metadata.created());
            let capture = if created == 0 { modified } else { created };
            files.push(CandidateMeta::new(
                entry.file_name().to_string_lossy().into_owned(),
                capture,
                metadata.len(),
                modified,
            ));
        }
        files.sort_by(|left, right| {
            left.file_name
                .to_lowercase()
                .cmp(&right.file_name.to_lowercase())
                .then_with(|| left.file_name.cmp(&right.file_name))
        });
        Ok(files)
    }

    fn resolve(&self, directory: &Path) -> io::Result<PathBuf> {
        fs::canonicalize(directory)
    }
}

fn system_time_unix_ms(time: io::Result<SystemTime>) -> u64 {
    time.ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

/// True only for a plain direct-child file name, not a path or traversal.
fn is_plain_file_name(file_name: &str) -> bool {
    if file_name.is_empty()
        || file_name == "."
        || file_name == ".."
        || file_name.contains(['/', '\\', ':'])
    {
        return false;
    }
    Path::new(file_name)
        .file_name()
        .is_some_and(|name| name == file_name)
}

#[derive(Debug, Default)]
struct TestListerState {
    listings: BTreeMap<PathBuf, Result<Vec<CandidateMeta>, io::ErrorKind>>,
    resolved: BTreeMap<PathBuf, PathBuf>,
    calls: BTreeMap<PathBuf, usize>,
}

/// In-memory directory lister for deterministic tests.
#[derive(Debug, Clone, Default)]
pub struct TestScreenshotLister {
    state: Arc<Mutex<TestListerState>>,
}

impl TestScreenshotLister {
    /// Creates an empty lister.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the listing for `directory` and returns the lister.
    #[must_use]
    pub fn with_listing(
        self,
        directory: impl Into<PathBuf>,
        files: impl IntoIterator<Item = CandidateMeta>,
    ) -> Self {
        self.set_listing(directory, files);
        self
    }

    /// Makes `directory` fail with `kind` and returns the lister.
    #[must_use]
    pub fn with_failure(self, directory: impl Into<PathBuf>, kind: io::ErrorKind) -> Self {
        self.set_failure(directory, kind);
        self
    }

    /// Adds a synthetic resolved path and returns the lister.
    #[must_use]
    pub fn with_resolved(
        self,
        directory: impl Into<PathBuf>,
        resolved: impl Into<PathBuf>,
    ) -> Self {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .resolved
            .insert(directory.into(), resolved.into());
        self
    }

    /// Replaces the direct-child listing for `directory`.
    pub fn set_listing(
        &self,
        directory: impl Into<PathBuf>,
        files: impl IntoIterator<Item = CandidateMeta>,
    ) {
        lock(&self.state)
            .listings
            .insert(directory.into(), Ok(files.into_iter().collect()));
    }

    /// Makes future listings of `directory` fail.
    pub fn set_failure(&self, directory: impl Into<PathBuf>, kind: io::ErrorKind) {
        lock(&self.state)
            .listings
            .insert(directory.into(), Err(kind));
    }

    /// Number of times `directory` was listed.
    #[must_use]
    pub fn call_count(&self, directory: &Path) -> usize {
        lock(&self.state).calls.get(directory).copied().unwrap_or(0)
    }

    /// Total listing calls across every directory.
    #[must_use]
    pub fn total_calls(&self) -> usize {
        lock(&self.state).calls.values().sum()
    }
}

impl ScreenshotDirectoryLister for TestScreenshotLister {
    fn list_direct_files(&self, directory: &Path) -> io::Result<Vec<CandidateMeta>> {
        let mut state = lock(&self.state);
        *state.calls.entry(directory.to_path_buf()).or_default() += 1;
        match state.listings.get(directory) {
            Some(Ok(files)) => Ok(files.clone()),
            Some(Err(kind)) => Err(io::Error::new(*kind, "synthetic listing failure")),
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "synthetic directory has no listing",
            )),
        }
    }

    fn resolve(&self, directory: &Path) -> io::Result<PathBuf> {
        Ok(lock(&self.state)
            .resolved
            .get(directory)
            .cloned()
            .unwrap_or_else(|| directory.to_path_buf()))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A compatibility alias for callers that name the lister by its role.
pub type ScreenshotLister = dyn ScreenshotDirectoryLister;

#[derive(Debug)]
struct FolderRuntime {
    source: WatchSource,
    availability: SourceAvailability,
    resolved_path: Option<PathBuf>,
    last_listed: Option<Instant>,
    last_listed_unix_ms: Option<u64>,
    /// File-name baseline captured when this folder started being watched.
    baseline: Option<BTreeSet<String>>,
    /// The immediately preceding listing, used by the stability clause.
    previous: BTreeMap<String, CandidateMeta>,
}

impl FolderRuntime {
    fn new(source: WatchSource) -> Self {
        let availability = if source.enabled {
            SourceAvailability::NotListed
        } else {
            SourceAvailability::Disabled
        };
        Self {
            source,
            availability,
            resolved_path: None,
            last_listed: None,
            last_listed_unix_ms: None,
            baseline: None,
            previous: BTreeMap::new(),
        }
    }

    fn reset_watch(&mut self) {
        self.baseline = None;
        self.previous.clear();
        self.last_listed = None;
        self.last_listed_unix_ms = None;
        self.resolved_path = None;
        self.availability = if self.source.enabled {
            SourceAvailability::NotListed
        } else {
            SourceAvailability::Disabled
        };
    }

    fn status(&self) -> SourceStatus {
        SourceStatus {
            source: self.source.clone(),
            availability: self.availability.clone(),
            resolved_path: self.resolved_path.clone(),
            last_listed_unix_ms: self.last_listed_unix_ms,
        }
    }
}

/// Owns enabled sources, stable-listing state, and tray candidate state.
pub struct ScreenshotWatch {
    lister: Arc<dyn ScreenshotDirectoryLister>,
    safety_roots: SafetyRoots,
    session_id: String,
    session_start_unix_ms: u64,
    sources: BTreeMap<String, WatchSource>,
    runtimes: BTreeMap<String, FolderRuntime>,
    candidates: BTreeMap<String, ScreenshotCandidate>,
}

impl fmt::Debug for ScreenshotWatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ScreenshotWatch")
            .field("session_id", &self.session_id)
            .field("session_start_unix_ms", &self.session_start_unix_ms)
            .field("sources", &self.sources.len())
            .field("candidates", &self.candidates.len())
            .finish_non_exhaustive()
    }
}

impl ScreenshotWatch {
    /// Creates a watcher with no session and no sources.
    #[must_use]
    pub fn new(lister: Arc<dyn ScreenshotDirectoryLister>) -> Self {
        Self {
            lister,
            safety_roots: SafetyRoots::from_roots(&[], None),
            session_id: String::new(),
            session_start_unix_ms: 0,
            sources: BTreeMap::new(),
            runtimes: BTreeMap::new(),
            candidates: BTreeMap::new(),
        }
    }

    /// Creates a watcher with configured sources.
    #[must_use]
    pub fn with_sources(
        lister: Arc<dyn ScreenshotDirectoryLister>,
        sources: impl IntoIterator<Item = WatchSource>,
    ) -> Self {
        let mut watch = Self::new(lister);
        watch.set_sources(sources);
        watch
    }

    /// Replaces the injected lister without losing candidate state.
    pub fn set_lister(&mut self, lister: Arc<dyn ScreenshotDirectoryLister>) {
        self.lister = lister;
        for runtime in self.runtimes.values_mut() {
            runtime.reset_watch();
        }
    }

    /// Updates the roots used to reject protected source folders.
    pub fn set_safety_roots(&mut self, safety_roots: SafetyRoots) {
        self.safety_roots = safety_roots;
        for runtime in self.runtimes.values_mut() {
            runtime.reset_watch();
        }
    }

    /// Adds or replaces sources. Runtime state survives for unchanged paths;
    /// disabling or re-enabling a source starts a fresh watch baseline.
    pub fn set_sources(&mut self, sources: impl IntoIterator<Item = WatchSource>) {
        let mut configured = BTreeMap::new();
        for source in sources {
            configured.entry(source.key()).or_insert(source);
        }

        let removed: Vec<String> = self
            .sources
            .keys()
            .filter(|key| !configured.contains_key(*key))
            .cloned()
            .collect();
        for key in &removed {
            self.sources.remove(key);
            self.runtimes.remove(key);
        }
        if !removed.is_empty() {
            self.candidates
                .retain(|_, candidate| self.sources.contains_key(&source_key(&candidate.folder)));
        }

        for (key, source) in configured {
            let enabled_changed = self
                .sources
                .get(&key)
                .is_some_and(|previous| previous.enabled != source.enabled);
            self.sources.insert(key.clone(), source.clone());
            match self.runtimes.get_mut(&key) {
                Some(runtime) => {
                    runtime.source = source;
                    if enabled_changed {
                        runtime.reset_watch();
                    }
                }
                None => {
                    self.runtimes.insert(key, FolderRuntime::new(source));
                }
            }
        }
    }

    /// Starts watching for `session_id`. Candidate state and dismissed/attached
    /// history are retained; each enabled folder gets a fresh baseline.
    pub fn begin_session(&mut self, session_id: impl Into<String>, session_start_unix_ms: u64) {
        let session_id = session_id.into();
        if self.session_id == session_id && self.session_start_unix_ms == session_start_unix_ms {
            return;
        }
        self.session_id = session_id;
        self.session_start_unix_ms = session_start_unix_ms;
        for runtime in self.runtimes.values_mut() {
            runtime.reset_watch();
        }
    }

    /// Stops watching without deleting candidate history.
    pub fn end_session(&mut self) {
        self.session_id.clear();
        for runtime in self.runtimes.values_mut() {
            runtime.reset_watch();
        }
    }

    /// The attached session id, or an empty string when no session is watched.
    #[must_use]
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// The configured sources, sorted by path identity.
    #[must_use]
    pub fn sources(&self) -> Vec<WatchSource> {
        self.sources.values().cloned().collect()
    }

    /// Current status of every configured source.
    #[must_use]
    pub fn source_statuses(&self) -> Vec<SourceStatus> {
        self.runtimes.values().map(FolderRuntime::status).collect()
    }

    /// Current status of one source.
    #[must_use]
    pub fn source_status(&self, path: &Path) -> Option<SourceStatus> {
        self.runtimes
            .get(&source_key(path))
            .map(FolderRuntime::status)
    }

    /// All candidates for the current session, newest capture first.
    #[must_use]
    pub fn candidates(&self) -> Vec<ScreenshotCandidate> {
        let mut candidates: Vec<_> = self
            .candidates
            .values()
            .filter(|candidate| candidate.session_id == self.session_id)
            .cloned()
            .collect();
        sort_candidates(&mut candidates);
        candidates
    }

    /// Pending candidates for the current session, newest capture first.
    #[must_use]
    pub fn pending_candidates(&self) -> Vec<ScreenshotCandidate> {
        let mut candidates: Vec<_> = self
            .candidates
            .values()
            .filter(|candidate| {
                candidate.session_id == self.session_id
                    && candidate.status == CandidateStatus::Pending
            })
            .cloned()
            .collect();
        sort_candidates(&mut candidates);
        candidates
    }

    /// Looks up one candidate by its stable id.
    #[must_use]
    pub fn candidate(&self, id: &str) -> Option<&ScreenshotCandidate> {
        self.candidates.get(id)
    }

    /// Selects one of the suggestions shown for a pending candidate.
    pub fn select_candidate_suggestion(&mut self, id: &str, index: usize) -> Result<(), String> {
        let candidate = self
            .candidates
            .get_mut(id)
            .ok_or_else(|| format!("screenshot candidate `{id}` is no longer available"))?;
        if candidate.status != CandidateStatus::Pending {
            return Err(format!(
                "screenshot candidate `{id}` is {}",
                candidate.status
            ));
        }
        let suggestion = candidate
            .suggestions
            .get(index)
            .cloned()
            .ok_or_else(|| format!("screenshot suggestion {index} is no longer available"))?;
        candidate.selected_step = Some(suggestion.step_id.clone());
        candidate.selected_prompt_id = Some(suggestion.prompt_id.clone());
        candidate.selected_reference = Some(suggestion.reference.clone());
        candidate.user_changed_suggestion = !(candidate.suggestions.len() == 1
            && candidate.suggestions.first() == Some(&suggestion));
        Ok(())
    }

    /// Dismisses a pending candidate without copying or deleting the original.
    pub fn dismiss(&mut self, id: &str) -> Result<(), String> {
        let candidate = self
            .candidates
            .get_mut(id)
            .ok_or_else(|| format!("screenshot candidate `{id}` is no longer available"))?;
        if candidate.status != CandidateStatus::Pending {
            return Err(format!(
                "screenshot candidate `{id}` is {} and cannot be dismissed",
                candidate.status
            ));
        }
        candidate.status = CandidateStatus::Dismissed;
        Ok(())
    }

    /// Marks a pending candidate attached after the importer and `Run_Record`
    /// save both succeed.
    pub fn mark_attached(
        &mut self,
        id: &str,
        evidence_id: impl Into<String>,
    ) -> Result<(), String> {
        let candidate = self
            .candidates
            .get_mut(id)
            .ok_or_else(|| format!("screenshot candidate `{id}` is no longer available"))?;
        if candidate.status != CandidateStatus::Pending {
            return Err(format!(
                "screenshot candidate `{id}` is {} and cannot be attached",
                candidate.status
            ));
        }
        candidate.status = CandidateStatus::Attached;
        candidate.attached_evidence_id = Some(evidence_id.into());
        Ok(())
    }

    /// Lists every enabled folder that is due, applying the one-per-second
    /// per-folder limit.
    pub fn poll_if_due(
        &mut self,
        now: Instant,
        now_unix_ms: u64,
        context: Option<TrayContext<'_>>,
    ) -> WatchPoll {
        self.poll_inner(now, now_unix_ms, context, false)
    }

    /// Lists every enabled folder immediately, ignoring the one-second limit.
    /// This is intended for explicit user refresh or deterministic tests; the
    /// application's timer path uses [`Self::poll_if_due`].
    pub fn poll_at(
        &mut self,
        now: Instant,
        now_unix_ms: u64,
        context: Option<TrayContext<'_>>,
    ) -> WatchPoll {
        self.poll_inner(now, now_unix_ms, context, true)
    }

    fn poll_inner(
        &mut self,
        now: Instant,
        now_unix_ms: u64,
        context: Option<TrayContext<'_>>,
        force: bool,
    ) -> WatchPoll {
        let mut report = WatchPoll::default();
        if self.session_id.is_empty() {
            return report;
        }

        let Self {
            lister,
            safety_roots,
            session_id,
            session_start_unix_ms,
            runtimes,
            candidates,
            ..
        } = self;
        for runtime in runtimes.values_mut() {
            if !runtime.source.enabled {
                continue;
            }
            let due = force
                || runtime.last_listed.is_none_or(|last| {
                    now.saturating_duration_since(last) >= SCREENSHOT_WATCH_INTERVAL
                });
            if !due {
                continue;
            }
            runtime.last_listed = Some(now);
            runtime.last_listed_unix_ms = Some(now_unix_ms);
            report.listed_sources.push(runtime.source.path.clone());
            poll_folder(
                lister.as_ref(),
                safety_roots,
                session_id,
                *session_start_unix_ms,
                runtime,
                candidates,
                &mut report,
            );
        }

        if let Some(context) = context {
            for candidate in candidates.values_mut() {
                if candidate.session_id == self.session_id
                    && candidate.status == CandidateStatus::Pending
                {
                    candidate.recompute_suggestions(context);
                }
            }
        }
        report
    }
}

fn sort_candidates(candidates: &mut [ScreenshotCandidate]) {
    candidates.sort_by(|left, right| {
        right
            .meta
            .capture_time_unix_ms
            .cmp(&left.meta.capture_time_unix_ms)
            .then_with(|| {
                left.meta
                    .file_name
                    .to_lowercase()
                    .cmp(&right.meta.file_name.to_lowercase())
            })
            .then_with(|| left.id.cmp(&right.id))
    });
}

#[allow(clippy::too_many_lines)]
fn poll_folder(
    lister: &dyn ScreenshotDirectoryLister,
    safety_roots: &SafetyRoots,
    session_id: &str,
    session_start_unix_ms: u64,
    runtime: &mut FolderRuntime,
    candidates: &mut BTreeMap<String, ScreenshotCandidate>,
    report: &mut WatchPoll,
) {
    let source = runtime.source.clone();
    let source_text = source.path.to_string_lossy().into_owned();
    if source_text.trim().is_empty() {
        mark_unavailable(runtime, "the source path is empty");
        return;
    }
    if !source.path.is_absolute() {
        mark_unavailable(runtime, "the source path is not absolute");
        return;
    }
    if safety_roots.classify(&source_text) == Decision::Ask {
        mark_unavailable(
            runtime,
            "the folder is under a protected game, saves, or backup root",
        );
        return;
    }

    let resolved = match lister.resolve(&source.path) {
        Ok(resolved) => resolved,
        Err(error) => {
            mark_unavailable(runtime, &format!("the folder cannot be resolved: {error}"));
            return;
        }
    };
    let resolved_text = resolved.to_string_lossy();
    if safety_roots.classify(resolved_text.as_ref()) == Decision::Ask {
        mark_unavailable(
            runtime,
            "the folder resolves under a protected game, saves, or backup root",
        );
        return;
    }

    let listing = match lister.list_direct_files(&source.path) {
        Ok(listing) => listing,
        Err(error) => {
            mark_unavailable(runtime, &format!("the folder cannot be listed: {error}"));
            return;
        }
    };
    runtime.availability = SourceAvailability::Available;
    runtime.resolved_path = Some(resolved);

    let current: BTreeMap<String, CandidateMeta> = listing
        .into_iter()
        .map(|meta| (meta.file_name.to_lowercase(), meta))
        .collect();
    let Some(baseline) = runtime.baseline.as_ref() else {
        runtime.baseline = Some(current.keys().cloned().collect());
        runtime.previous = current;
        return;
    };

    let mut eligible_ids = BTreeSet::new();
    for meta in current.values() {
        // The injected lister is data too. Never let a path-like name turn the
        // candidate's read/copy path into an escape from the source folder.
        if !is_plain_file_name(&meta.file_name) {
            continue;
        }
        let previous = runtime.previous.get(&meta.file_name.to_lowercase());
        let state = is_candidate(meta, baseline, session_start_unix_ms, previous);
        if state != CandidateState::Eligible {
            continue;
        }
        let id = candidate_id(session_id, &source, meta);
        eligible_ids.insert(id.clone());
        let source_path = source.path.join(&meta.file_name);
        let captured_at = RunTimestamp::from_unix_ms(meta.capture_time_unix_ms).text;
        if let Some(existing) = candidates.get_mut(&id) {
            existing.meta = meta.clone();
            existing.source_path = source_path;
            existing.captured_at = captured_at;
        } else {
            candidates.insert(
                id.clone(),
                ScreenshotCandidate {
                    id: id.clone(),
                    session_id: session_id.to_owned(),
                    source_kind: source.kind,
                    folder: source.path.clone(),
                    meta: meta.clone(),
                    captured_at,
                    source_path,
                    suggestions: Vec::new(),
                    suggested_step: None,
                    suggested_prompt_id: None,
                    suggested_reference: None,
                    selected_step: None,
                    selected_prompt_id: None,
                    selected_reference: None,
                    user_changed_suggestion: false,
                    status: CandidateStatus::Pending,
                    attached_evidence_id: None,
                },
            );
            report.new_candidates.push(id);
        }
    }

    // A pending candidate whose file changed or disappeared is no longer the
    // stable candidate that was shown. Keep attached/dismissed history.
    candidates.retain(|id, candidate| {
        candidate.status != CandidateStatus::Pending
            || candidate.session_id != session_id
            || source_key(&candidate.folder) != runtime.source.key()
            || eligible_ids.contains(id)
    });
    runtime.previous = current;
}

fn mark_unavailable(runtime: &mut FolderRuntime, reason: &str) {
    runtime.availability = SourceAvailability::Unavailable {
        reason: reason.to_owned(),
    };
    runtime.resolved_path = None;
    runtime.baseline = None;
    runtime.previous.clear();
}

fn run_reference_from_selector(reference: &ObservationReference) -> RunReference {
    RunReference {
        session_id: reference.session_id.clone(),
        selector: reference.selector.clone(),
        probe: reference.probe.clone(),
        kind: reference.kind.clone(),
        records: reference
            .records
            .iter()
            .map(|record| ObservationRecordRef {
                seq: record.seq,
                line: record.line,
                t: record.t.clone(),
                id: record.id.clone(),
                context: record.context.clone(),
            })
            .collect(),
        marker: reference
            .marker
            .as_ref()
            .map(|marker| RunMarkerReference::new(marker.seq, marker.line, marker.number)),
        layout_unverified: reference.layout_unverified,
    }
}

fn candidate_id(session_id: &str, source: &WatchSource, meta: &CandidateMeta) -> String {
    let folder = source_key(&source.path);
    format!(
        "{}:{}:{}:{}:{}:{}:{}",
        session_id.len(),
        session_id,
        folder.len(),
        folder,
        meta.file_name.to_lowercase(),
        meta.capture_time_unix_ms,
        meta.size,
    ) + &format!(":{}", meta.modified_unix_ms)
}

/// Discovers Windows known-folder and Steam candidates without modifying any
/// directory. `steam_dir` is the doctor-recorded path when available.
///
/// Missing known folders are omitted by the existing adapter. A missing Steam
/// `userdata` directory yields no Steam candidates; other enumeration errors
/// are returned so the UI can show why Steam discovery is unavailable.
pub fn discover_screenshot_sources_with(
    steam_dir: Option<&Path>,
    known_folders: &dyn KnownFolderResolver,
    directories: &dyn DirectoryLister,
) -> io::Result<Vec<ScreenshotFolderSource>> {
    let mut sources = discover_known_screenshot_folders(known_folders);
    if let Some(steam_dir) = steam_dir {
        sources.extend(
            discover_steam_screenshot_folders_with(steam_dir, directories)?
                .into_iter()
                .map(|path| ScreenshotFolderSource::new(ScreenshotSourceKind::Steam, path)),
        );
    }
    let mut seen = BTreeSet::new();
    sources.retain(|source| seen.insert(source_key(&source.path)));
    Ok(sources)
}

/// Reads `steam_dir` from `<repo>/.iss/local.toml` without writing the file.
///
/// A missing file or an empty value yields `None`. Malformed TOML is returned
/// as an error so the caller can report the discovery problem.
pub fn read_steam_dir_from_local_config(repo_root: &Path) -> io::Result<Option<PathBuf>> {
    #[derive(serde::Deserialize)]
    struct LocalConfig {
        #[serde(default)]
        steam_dir: String,
    }

    let path = repo_root.join(".iss").join("local.toml");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let config: LocalConfig = toml::from_str(&text)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    if config.steam_dir.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(config.steam_dir)))
    }
}

/// Parses the RFC 3339 session start used by the candidate time window.
#[must_use]
pub fn unix_ms_from_rfc3339(value: &str) -> Option<u64> {
    let nanos = value.epoch_nanos()?;
    if nanos < 0 {
        return None;
    }
    u64::try_from(nanos / 1_000_000).ok()
}

/// Builds the source prompt association expected by the tray's candidate.
#[must_use]
pub fn prompt_association(prompt: &ScreenshotPrompt) -> &str {
    &prompt.association
}

#[cfg(test)]
mod tests {
    use super::*;
    use iss_logic::companion_checklist::{ChecklistStep, Phase};
    use iss_logic::companion_run::RUN_RECORD_SCHEMA;
    use iss_logic::companion_selector::{MarkerReference, ObservationRecord};

    const SESSION: &str = "20261206T150000Z-3fa2";
    const SESSION_START_MS: u64 = 1_796_569_200_000;

    fn meta(name: &str, capture: u64, size: u64, modified: u64) -> CandidateMeta {
        CandidateMeta::new(name, capture, size, modified)
    }

    fn reference(selector: &str, t: &str) -> ObservationReference {
        ObservationReference {
            session_id: SESSION.to_owned(),
            selector: selector.to_owned(),
            probe: "inventory_layout".to_owned(),
            kind: "observation".to_owned(),
            records: vec![ObservationRecord {
                seq: 1,
                line: 2,
                t: t.to_owned(),
                id: None,
                context: BTreeMap::new(),
            }],
            marker: None,
            layout_unverified: false,
        }
    }

    fn definition(selector: &str) -> ChecklistDefinition {
        ChecklistDefinition {
            schema: 2,
            name: "test".to_owned(),
            version: 2,
            title: "Test".to_owned(),
            probes: vec!["test".to_owned()],
            source: "docs/testing/probe-sessions.md#test".to_owned(),
            selectors: BTreeMap::new(),
            steps: vec![ChecklistStep {
                id: "capture".to_owned(),
                order: 10,
                phase: Phase::Procedure,
                title: "Capture".to_owned(),
                instruction: "Capture.".to_owned(),
                next_action: "Attach.".to_owned(),
                source: "docs/testing/probe-sessions.md#test".to_owned(),
                expected: Vec::new(),
                required_markers: 0,
                observations: Vec::new(),
                fields: Vec::new(),
                screenshots: vec![ScreenshotPrompt {
                    id: "grid".to_owned(),
                    prompt: "Capture the grid.".to_owned(),
                    association: selector.to_owned(),
                    required: false,
                }],
                cross_checks: Vec::new(),
                allow_not_covered: false,
            }],
        }
    }

    fn navigation() -> Vec<NavigationEntry> {
        vec![NavigationEntry::new("2026-12-06T15:00:00Z", "capture")]
    }

    fn source(path: &Path) -> WatchSource {
        WatchSource::new(ScreenshotSourceKind::UserFolder, path)
    }

    #[test]
    fn watch_uses_baseline_then_two_stable_listings() {
        let folder = PathBuf::from(r"D:\Synthetic\Screenshots");
        let lister = TestScreenshotLister::new().with_listing(&folder, Vec::new());
        let mut watch = ScreenshotWatch::with_sources(Arc::new(lister.clone()), [source(&folder)]);
        watch.begin_session(SESSION, SESSION_START_MS);
        let definition = definition("snapshot");
        let observations = vec![reference("snapshot", "2026-12-06T15:02:00Z")];
        let context = TrayContext {
            navigation_history: &navigation(),
            observations: &observations,
            definition: &definition,
        };
        let start = Instant::now();

        // The first successful listing is the watch-start baseline.
        assert_eq!(
            watch
                .poll_if_due(start, SESSION_START_MS, Some(context))
                .new_candidates
                .len(),
            0
        );
        let new_file = meta(
            "new.png",
            SESSION_START_MS + 120_000,
            100,
            SESSION_START_MS + 120_000,
        );
        lister.set_listing(&folder, [new_file.clone()]);
        // One second is too soon to list this folder again.
        assert_eq!(
            watch
                .poll_if_due(
                    start + Duration::from_millis(999),
                    SESSION_START_MS + 1_000,
                    Some(context),
                )
                .listed_sources
                .len(),
            0
        );
        // First sighting is only awaiting stability.
        assert_eq!(
            watch
                .poll_if_due(
                    start + SCREENSHOT_WATCH_INTERVAL,
                    SESSION_START_MS + 1_000,
                    Some(context),
                )
                .new_candidates
                .len(),
            0
        );
        // The second identical listing is eligible and preselects one target.
        let report = watch.poll_if_due(
            start + SCREENSHOT_WATCH_INTERVAL * 2,
            SESSION_START_MS + 2_000,
            Some(context),
        );
        assert_eq!(report.new_candidates.len(), 1);
        let candidate = watch.pending_candidates().pop().expect("candidate");
        assert!(candidate.attach_ready());
        assert_eq!(candidate.selected_step.as_deref(), Some("capture"));
        assert_eq!(candidate.selected_prompt_id.as_deref(), Some("grid"));
        assert_eq!(candidate.suggestions.len(), 1);
    }

    #[test]
    fn files_present_at_watch_start_and_disabled_sources_are_not_listed() {
        let folder = PathBuf::from(r"D:\Synthetic\Screenshots");
        let old = meta("old.png", SESSION_START_MS, 10, SESSION_START_MS);
        let lister = TestScreenshotLister::new().with_listing(&folder, [old]);
        let disabled = WatchSource::with_enabled(ScreenshotSourceKind::UserFolder, &folder, false);
        let mut watch = ScreenshotWatch::with_sources(Arc::new(lister.clone()), [disabled]);
        watch.begin_session(SESSION, SESSION_START_MS);
        assert_eq!(
            watch
                .poll_at(Instant::now(), SESSION_START_MS, None)
                .listed_sources
                .len(),
            0
        );
        assert_eq!(lister.total_calls(), 0);

        watch.set_sources([source(&folder)]);
        watch.poll_at(Instant::now(), SESSION_START_MS, None);
        assert_eq!(watch.pending_candidates().len(), 0);
        assert_eq!(lister.call_count(&folder), 1);
    }

    #[test]
    fn dismissed_and_attached_state_survive_later_listings() {
        let folder = PathBuf::from(r"D:\Synthetic\Screenshots");
        let file = meta(
            "new.png",
            SESSION_START_MS + 1_000,
            10,
            SESSION_START_MS + 1_000,
        );
        let lister = TestScreenshotLister::new().with_listing(&folder, Vec::new());
        let mut watch = ScreenshotWatch::with_sources(Arc::new(lister.clone()), [source(&folder)]);
        watch.begin_session(SESSION, SESSION_START_MS);
        let start = Instant::now();
        watch.poll_at(start, SESSION_START_MS, None);
        lister.set_listing(&folder, [file.clone()]);
        watch.poll_at(start + SCREENSHOT_WATCH_INTERVAL, SESSION_START_MS, None);
        let id = watch
            .poll_at(
                start + SCREENSHOT_WATCH_INTERVAL * 2,
                SESSION_START_MS,
                None,
            )
            .new_candidates
            .pop()
            .expect("candidate");
        watch.dismiss(&id).expect("dismiss");
        assert_eq!(watch.pending_candidates().len(), 0);
        watch.poll_at(
            start + SCREENSHOT_WATCH_INTERVAL * 3,
            SESSION_START_MS,
            None,
        );
        assert_eq!(watch.pending_candidates().len(), 0);
        assert_eq!(
            watch.candidate(&id).expect("candidate").status,
            CandidateStatus::Dismissed
        );

        lister.set_listing(&folder, Vec::new());
        watch.poll_at(
            start + SCREENSHOT_WATCH_INTERVAL * 4,
            SESSION_START_MS,
            None,
        );
        assert_eq!(watch.pending_candidates().len(), 0);
        assert_eq!(watch.candidates().len(), 1);
        assert_eq!(
            watch.candidate(&id).expect("history").status,
            CandidateStatus::Dismissed
        );
    }

    #[test]
    fn protected_and_unreadable_sources_are_never_listed() {
        let protected = PathBuf::from(r"C:\Users\tester\AppData\Roaming\HelloGames\NMS\shots");
        let lister = TestScreenshotLister::new().with_listing(&protected, Vec::new());
        let mut watch =
            ScreenshotWatch::with_sources(Arc::new(lister.clone()), [source(&protected)]);
        watch.begin_session(SESSION, SESSION_START_MS);
        watch.poll_at(Instant::now(), SESSION_START_MS, None);
        let status = watch.source_status(&protected).expect("source");
        assert_eq!(
            status.availability.as_str(),
            "unavailable",
            "protected source: {status:?}"
        );
        assert_eq!(lister.call_count(&protected), 0);

        let missing = PathBuf::from(r"D:\Synthetic\Missing");
        let lister =
            TestScreenshotLister::new().with_failure(&missing, io::ErrorKind::PermissionDenied);
        let mut watch = ScreenshotWatch::with_sources(Arc::new(lister), [source(&missing)]);
        watch.begin_session(SESSION, SESSION_START_MS);
        watch.poll_at(Instant::now(), SESSION_START_MS, None);
        let status = watch.source_status(&missing).expect("source");
        assert!(matches!(
            status.availability,
            SourceAvailability::Unavailable { .. }
        ));
    }

    #[test]
    fn source_metadata_records_suggestion_and_user_change() {
        let folder = PathBuf::from(r"D:\Synthetic\Screenshots");
        let file = meta(
            "capture.png",
            SESSION_START_MS + 120_000,
            10,
            SESSION_START_MS + 120_000,
        );
        let lister = TestScreenshotLister::new().with_listing(&folder, Vec::new());
        let mut watch = ScreenshotWatch::with_sources(Arc::new(lister.clone()), [source(&folder)]);
        watch.begin_session(SESSION, SESSION_START_MS);
        let definition = definition("snapshot");
        let observations = vec![reference("snapshot", "2026-12-06T15:02:00Z")];
        let context = TrayContext {
            navigation_history: &navigation(),
            observations: &observations,
            definition: &definition,
        };
        let start = Instant::now();
        watch.poll_at(start, SESSION_START_MS, Some(context));
        lister.set_listing(&folder, [file]);
        watch.poll_at(
            start + SCREENSHOT_WATCH_INTERVAL,
            SESSION_START_MS,
            Some(context),
        );
        let id = watch
            .poll_at(
                start + SCREENSHOT_WATCH_INTERVAL * 2,
                SESSION_START_MS,
                Some(context),
            )
            .new_candidates
            .pop()
            .expect("candidate");
        let candidate = watch.candidate(&id).expect("candidate");
        let meta = candidate.source_meta();
        assert_eq!(meta.kind, ScreenshotSourceKind::UserFolder);
        assert_eq!(meta.original_file_name, "capture.png");
        assert_eq!(meta.suggested_step.as_deref(), Some("capture"));
        assert_eq!(meta.suggested_prompt_id.as_deref(), Some("grid"));
        assert!(!meta.user_changed_suggestion);
    }

    #[test]
    fn local_config_steam_dir_and_timestamp_are_read_only_inputs() {
        let temp = tempfile::tempdir().expect("temp repo");
        fs::create_dir_all(temp.path().join(".iss")).expect(".iss");
        fs::write(
            temp.path().join(".iss").join("local.toml"),
            "schema = 1\nsteam_dir = 'D:\\Steam'\n",
        )
        .expect("local config");
        assert_eq!(
            read_steam_dir_from_local_config(temp.path()).expect("read local config"),
            Some(PathBuf::from(r"D:\Steam"))
        );
        assert_eq!(
            unix_ms_from_rfc3339("2026-12-06T15:00:00Z"),
            Some(SESSION_START_MS)
        );
        assert_eq!(unix_ms_from_rfc3339("not a timestamp"), None);

        // Keep the schema constant used by the app's Run_Record checks close
        // to this test so a future schema change is reviewed with the watcher.
        assert_eq!(RUN_RECORD_SCHEMA, 2);
    }

    #[test]
    fn marker_and_snapshot_suggestions_are_deduplicated_by_the_app_layer() {
        let mut marker = reference("marker", "2026-12-06T15:02:01Z");
        marker.kind = "marker".to_owned();
        marker.marker = Some(MarkerReference::new(1, 2, 1));
        let snapshot = reference("snapshot", "2026-12-06T15:02:01Z");
        let mut definition = definition("snapshot");
        definition.steps[0].screenshots.push(ScreenshotPrompt {
            id: "marker-view".to_owned(),
            prompt: "Capture the marker.".to_owned(),
            association: "marker".to_owned(),
            required: false,
        });
        let suggestions = suggest_observations(
            &definition.steps[0],
            &[marker, snapshot],
            "2026-12-06T15:02:02Z",
        );
        assert_eq!(suggestions.len(), 2);
        let prompt_ids: BTreeSet<&str> = suggestions
            .iter()
            .map(|suggestion| suggestion.prompt_id.as_str())
            .collect();
        assert_eq!(
            prompt_ids,
            BTreeSet::from(["grid", "marker-view"]),
            "both prompt associations remain candidates"
        );
        assert!(suggestions.iter().any(|suggestion| {
            suggestion.prompt_id == "marker-view" && suggestion.reference.selector == "marker"
        }));
    }
}
