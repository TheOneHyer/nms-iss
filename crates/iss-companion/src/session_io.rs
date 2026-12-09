//! Read-only session discovery and attachment for the external Companion.
//!
//! [`SessionCatalog`] lists the immediate children of the configured
//! `probes/output/` root. It never creates the output root or a
//! `Session_Directory`; a missing root is an empty catalog, not an error.
//! Metadata and the first `session.jsonl` record are opened read-only with
//! explicit byte limits, then classified by
//! [`iss_logic::companion_session`].
//!
//! The directory picker is invoked only by a user action. The picker-facing
//! path is split into an [`RfdSessionDirectoryPicker`] wrapper and
//! [`SessionCatalog::select_directory`], so outside-root rejection and
//! classification can be exercised without a GUI.
//!
//! The read-only tail poller lives here as well. It polls `session.jsonl` every
//! 250 ms, opens it read-only with all three Windows share modes, reads only
//! from the previous byte offset, and feeds bytes to
//! [`iss_logic::companion_tail::TailState`]. A missing log stays in the
//! `waiting` state until it is created. Poll events carry data only: they never
//! request focus or describe a UI/editor/scroll-position change.
//!
//! `backup_dir` is never opened.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use iss_logic::companion_session::{
    ChecklistDefinitionSummary, HeaderStatus, LocationError, LocationStatus, MetadataStatus,
    SessionCandidate, SessionEntry, SessionEntryState, SessionHeader, SessionMetadata,
};
pub use iss_logic::companion_tail::{
    AffectedLineRange, ByteRange, FileIdentity, FileObservation, TailConfig, TailEvent, TailState,
    TailStatus, TailStatusReport, TailTime, TruncationInfo, TruncationReason,
};

/// Maximum number of bytes read from `session.json`.
pub const SESSION_METADATA_MAX_BYTES: u64 = 64 * 1024;
/// Maximum number of bytes read from the first `session.jsonl` line.
pub const SESSION_HEADER_MAX_BYTES: u64 = 64 * 1024;
/// Interval between read-only `Session_Log` polls.
pub const TAIL_POLL_INTERVAL_MS: u64 = 250;
/// Interval between read-only `Session_Log` polls.
pub const TAIL_POLL_INTERVAL: Duration = Duration::from_millis(TAIL_POLL_INTERVAL_MS);

/// Backward-compatible short names for the read limits.
pub const METADATA_MAX_BYTES: u64 = SESSION_METADATA_MAX_BYTES;
pub const HEADER_MAX_BYTES: u64 = SESSION_HEADER_MAX_BYTES;

/// A catalog-level failure with the path that could not be enumerated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogError {
    pub path: PathBuf,
    pub message: String,
}

impl CatalogError {
    fn new(path: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.message)
    }
}

impl std::error::Error for CatalogError {}

/// The user's compatible checklist choice for one session attachment.
///
/// Multi-Probe sessions require an explicit choice. If the chosen definition
/// applies to more than one loaded Probe, `probe` must also be supplied so all
/// annotations retain the correct Probe context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistSelection {
    pub checklist_name: String,
    pub probe: Option<String>,
}

impl ChecklistSelection {
    #[must_use]
    pub fn new(checklist_name: impl Into<String>, probe: Option<String>) -> Self {
        Self {
            checklist_name: checklist_name.into(),
            probe,
        }
    }

    #[must_use]
    pub fn checklist_only(checklist_name: impl Into<String>) -> Self {
        Self::new(checklist_name, None)
    }

    #[must_use]
    pub fn for_probe(checklist_name: impl Into<String>, probe: impl Into<String>) -> Self {
        Self::new(checklist_name, Some(probe.into()))
    }
}

/// Why a checklist choice cannot be used for the selected session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachError {
    /// The state is review-only according to the design's state table.
    StateNotAttachable(SessionEntryState),
    /// No definition applies to a loaded Probe.
    NoCompatibleChecklist,
    /// A multi-Probe session needs an explicit checklist choice.
    ChecklistSelectionRequired {
        loaded_probes: Vec<String>,
        compatible_checklists: Vec<String>,
    },
    /// The selected name is not among the compatible definitions.
    UnknownChecklist {
        requested: String,
        compatible_checklists: Vec<String>,
    },
    /// Multiple definitions share the selected name and no Probe disambiguates.
    AmbiguousChecklist {
        requested: String,
        matching_count: usize,
    },
    /// The selected Probe is not loaded by this session.
    ProbeNotLoaded {
        probe: String,
        loaded_probes: Vec<String>,
    },
    /// The definition does not apply to the selected Probe.
    ChecklistDoesNotCoverProbe { checklist: String, probe: String },
    /// The definition covers multiple loaded Probes; the user must choose one.
    ProbeSelectionRequired {
        checklist: String,
        eligible_probes: Vec<String>,
    },
}

impl fmt::Display for AttachError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StateNotAttachable(state) => {
                write!(f, "session state `{state}` is read-only")
            }
            Self::NoCompatibleChecklist => {
                f.write_str("no compatible checklist is available for this session")
            }
            Self::ChecklistSelectionRequired {
                loaded_probes,
                compatible_checklists,
            } => write!(
                f,
                "an explicit compatible checklist selection is required; loaded Probes: {}; compatible checklists: {}",
                loaded_probes.join(", "),
                compatible_checklists.join(", ")
            ),
            Self::UnknownChecklist {
                requested,
                compatible_checklists,
            } => write!(
                f,
                "checklist `{requested}` is not compatible; available: {}",
                compatible_checklists.join(", ")
            ),
            Self::AmbiguousChecklist {
                requested,
                matching_count,
            } => write!(
                f,
                "checklist `{requested}` matches {matching_count} definitions; choose a Probe to disambiguate"
            ),
            Self::ProbeNotLoaded {
                probe,
                loaded_probes,
            } => write!(
                f,
                "Probe `{probe}` is not loaded by this session; loaded: {}",
                loaded_probes.join(", ")
            ),
            Self::ChecklistDoesNotCoverProbe { checklist, probe } => {
                write!(
                    f,
                    "checklist `{checklist}` does not apply to Probe `{probe}`"
                )
            }
            Self::ProbeSelectionRequired {
                checklist,
                eligible_probes,
            } => write!(
                f,
                "checklist `{checklist}` covers multiple loaded Probes ({}); choose one",
                eligible_probes.join(", ")
            ),
        }
    }
}

impl std::error::Error for AttachError {}

/// The behavior allowed when attaching to a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentMode {
    /// A verified checklist run may start.
    NewRun,
    /// Checklist preparation may proceed, but observations are not yet available.
    PrepareWithoutLog,
    /// A run may be recorded only as an integrity gap.
    IntegrityGap,
}

impl AttachmentMode {
    fn for_state(state: SessionEntryState) -> Option<Self> {
        match state {
            SessionEntryState::Ready => Some(Self::NewRun),
            SessionEntryState::WaitingForLog => Some(Self::PrepareWithoutLog),
            SessionEntryState::HeaderMismatch => Some(Self::IntegrityGap),
            SessionEntryState::IdentityMismatch
            | SessionEntryState::MalformedMetadata
            | SessionEntryState::UnsupportedProbe
            | SessionEntryState::InvalidLocation => None,
        }
    }

    #[must_use]
    pub const fn allows_observations(self) -> bool {
        matches!(self, Self::NewRun)
    }

    #[must_use]
    pub const fn is_integrity_gap(self) -> bool {
        matches!(self, Self::IntegrityGap)
    }
}

/// A session plus the user's compatible checklist and Probe context.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionAttachment {
    pub session: SessionEntry,
    pub session_dir: PathBuf,
    pub checklist: ChecklistDefinitionSummary,
    pub probe: String,
    pub mode: AttachmentMode,
}

impl SessionAttachment {
    #[must_use]
    pub fn metadata(&self) -> Option<&SessionMetadata> {
        self.session.metadata.as_ref()
    }

    #[must_use]
    pub fn header(&self) -> Option<&SessionHeader> {
        self.session.header.as_ref()
    }
}

/// Result of a user-invoked directory selection.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum DirectorySelection {
    Cancelled,
    Selected(SessionEntry),
    /// The selected directory is outside the output root (or cannot be safely
    /// resolved); its path and reason are suitable for direct display.
    Rejected(LocationError),
}

impl DirectorySelection {
    #[must_use]
    pub const fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }

    #[must_use]
    pub const fn selected(&self) -> Option<&SessionEntry> {
        match self {
            Self::Selected(entry) => Some(entry),
            Self::Cancelled | Self::Rejected(_) => None,
        }
    }

    #[must_use]
    pub const fn rejection(&self) -> Option<&LocationError> {
        match self {
            Self::Rejected(error) => Some(error),
            Self::Cancelled | Self::Selected(_) => None,
        }
    }
}

/// User-invoked native directory picker.
pub trait SessionDirectoryPicker {
    /// Shows the picker and returns the chosen directory, or `None` on cancel.
    fn pick_directory(&self) -> Option<PathBuf>;
}

/// `rfd` implementation. Call only from an explicit user action.
#[derive(Debug, Clone, Default)]
pub struct RfdSessionDirectoryPicker {
    pub start_directory: Option<PathBuf>,
}

impl RfdSessionDirectoryPicker {
    #[must_use]
    pub fn new(start_directory: Option<PathBuf>) -> Self {
        Self { start_directory }
    }
}

impl SessionDirectoryPicker for RfdSessionDirectoryPicker {
    fn pick_directory(&self) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new();
        if let Some(directory) = self.start_directory.as_deref() {
            dialog = dialog.set_directory(directory);
        }
        dialog.pick_folder()
    }
}

/// Read-only catalog of existing `Session_Directory` entries.
#[derive(Debug, Clone)]
pub struct SessionCatalog {
    output_root: PathBuf,
    definitions: Vec<ChecklistDefinitionSummary>,
    entries: Vec<SessionEntry>,
    canonical_root: Option<PathBuf>,
    root_available: bool,
    last_error: Option<CatalogError>,
}

impl SessionCatalog {
    /// Creates a catalog and performs the initial read-only discovery.
    ///
    /// A missing output root leaves an empty, usable catalog and does not
    /// create anything. Other enumeration failures are available through
    /// [`Self::error`].
    #[must_use]
    pub fn new(
        output_root: impl Into<PathBuf>,
        definitions: Vec<ChecklistDefinitionSummary>,
    ) -> Self {
        let mut catalog = Self {
            output_root: output_root.into(),
            definitions,
            entries: Vec::new(),
            canonical_root: None,
            root_available: false,
            last_error: None,
        };
        let _ = catalog.refresh();
        catalog
    }

    /// Creates a catalog, returning a root enumeration failure.
    pub fn try_new(
        output_root: impl Into<PathBuf>,
        definitions: Vec<ChecklistDefinitionSummary>,
    ) -> Result<Self, CatalogError> {
        let catalog = Self::new(output_root, definitions);
        match catalog.last_error.clone() {
            Some(error) => Err(error),
            None => Ok(catalog),
        }
    }

    #[must_use]
    pub fn output_root(&self) -> &Path {
        &self.output_root
    }

    #[must_use]
    pub fn definitions(&self) -> &[ChecklistDefinitionSummary] {
        &self.definitions
    }

    /// Replaces the checklist summaries used for subsequent classification.
    pub fn set_definitions(&mut self, definitions: Vec<ChecklistDefinitionSummary>) {
        self.definitions = definitions;
    }

    #[must_use]
    pub fn entries(&self) -> &[SessionEntry] {
        &self.entries
    }

    #[must_use]
    pub fn error(&self) -> Option<&CatalogError> {
        self.last_error.as_ref()
    }

    /// True when the configured output root exists and is a directory.
    #[must_use]
    pub const fn root_available(&self) -> bool {
        self.root_available
    }

    /// Re-enumerates immediate children without creating the root.
    pub fn refresh(&mut self) -> Result<(), CatalogError> {
        self.entries.clear();
        self.canonical_root = None;
        self.root_available = false;
        self.last_error = None;

        let root_metadata = match fs::metadata(&self.output_root) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // The Probe_Runner creates the root when it creates a session.
                // The Companion must not create it.
                return Ok(());
            }
            Err(error) => {
                return Err(
                    self.fail_refresh(format!("could not inspect configured output root: {error}"))
                );
            }
        };
        if !root_metadata.is_dir() {
            return Err(self.fail_refresh("configured output root is not a directory"));
        }

        let canonical_root = match fs::canonicalize(&self.output_root) {
            Ok(path) => path,
            Err(error) => {
                return Err(
                    self.fail_refresh(format!("could not resolve configured output root: {error}"))
                );
            }
        };
        let read_dir = match fs::read_dir(&canonical_root) {
            Ok(read_dir) => read_dir,
            Err(error) => {
                return Err(self.fail_refresh(format!(
                    "could not enumerate configured output root: {error}"
                )));
            }
        };

        self.canonical_root = Some(canonical_root.clone());
        self.root_available = true;

        let mut entries = Vec::new();
        for child in read_dir {
            let child = match child {
                Ok(child) => child,
                Err(error) => {
                    return Err(self.fail_refresh(format!(
                        "could not enumerate configured output root: {error}"
                    )));
                }
            };
            let child_path = child.path();
            let file_type = match child.file_type() {
                Ok(file_type) => file_type,
                Err(error) => {
                    return Err(self.fail_refresh_at(
                        &child_path,
                        format!("could not inspect directory entry: {error}"),
                    ));
                }
            };

            let is_directory = file_type.is_dir()
                || (file_type.is_symlink()
                    && fs::metadata(&child_path).is_ok_and(|metadata| metadata.is_dir()));
            if !is_directory {
                continue;
            }
            if let Some(entry) = classify_child(&canonical_root, &child_path, &self.definitions) {
                entries.push(entry);
            }
        }

        entries.sort_by(|left, right| left.directory_name.cmp(&right.directory_name));
        self.entries = entries;
        Ok(())
    }

    /// Classifies one already-selected directory without showing a picker.
    ///
    /// This is the GUI-free path used by the picker integration. A directory
    /// outside the configured output root is rejected with its path and
    /// reason; a direct child that is otherwise invalid is returned as a
    /// [`SessionEntryState::InvalidLocation`] or another classified entry.
    pub fn classify_selected_directory(
        &self,
        selected: impl AsRef<Path>,
    ) -> Result<SessionEntry, LocationError> {
        let selected = selected.as_ref();
        let display_path = selected.display().to_string();
        let canonical_root = self.canonical_root.as_ref().ok_or_else(|| LocationError {
            path: display_path.clone(),
            reason: if self.output_root.exists() {
                "the configured output root could not be resolved".to_owned()
            } else {
                format!(
                    "the configured output root `{}` does not exist",
                    self.output_root.display()
                )
            },
        })?;

        let canonical = fs::canonicalize(selected).map_err(|error| LocationError {
            path: display_path.clone(),
            reason: format!("could not resolve selected directory: {error}"),
        })?;
        if !canonical.is_dir() {
            return Err(LocationError {
                path: display_path,
                reason: "the selected path is not a directory".to_owned(),
            });
        }
        if canonical.parent() != Some(canonical_root.as_path()) {
            let reason = if canonical.starts_with(canonical_root) {
                format!(
                    "the selected directory resolves to `{}`, which is not an immediate child of the configured output root `{}`",
                    canonical.display(),
                    self.output_root.display()
                )
            } else {
                format!(
                    "the selected directory resolves outside the configured output root `{}` to `{}`",
                    self.output_root.display(),
                    canonical.display()
                )
            };
            return Err(LocationError {
                path: display_path,
                reason,
            });
        }

        let _directory_name = selected
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| LocationError {
                path: display_path.clone(),
                reason: "the selected directory name is not valid UTF-8".to_owned(),
            })?
            .to_owned();

        classify_child(canonical_root, selected, &self.definitions).ok_or_else(|| LocationError {
            path: display_path,
            reason: "the selected path is not a readable directory".to_owned(),
        })
    }

    /// Adds or refreshes a directly selected directory in the catalog.
    pub fn select_directory(&mut self, selected: impl AsRef<Path>) -> DirectorySelection {
        match self.classify_selected_directory(selected) {
            Ok(entry) => {
                self.entries
                    .retain(|existing| existing.directory_name != entry.directory_name);
                self.entries.push(entry.clone());
                self.entries
                    .sort_by(|left, right| left.directory_name.cmp(&right.directory_name));
                DirectorySelection::Selected(entry)
            }
            Err(error) => DirectorySelection::Rejected(error),
        }
    }

    /// Runs the user-invoked picker and classifies a selected directory.
    pub fn pick_session_directory(
        &mut self,
        picker: &dyn SessionDirectoryPicker,
    ) -> DirectorySelection {
        match picker.pick_directory() {
            Some(selected) => self.select_directory(selected),
            None => DirectorySelection::Cancelled,
        }
    }

    /// Runs the native `rfd` picker. The caller must invoke this only in
    /// response to an explicit user action.
    pub fn pick_session_directory_with_rfd(&mut self) -> DirectorySelection {
        let start = self.output_root.is_dir().then(|| self.output_root.clone());
        self.pick_session_directory(&RfdSessionDirectoryPicker::new(start))
    }

    /// Returns the display path for a catalog entry.
    #[must_use]
    pub fn entry_directory(&self, entry: &SessionEntry) -> PathBuf {
        self.output_root.join(&entry.directory_name)
    }

    /// Selects the compatible checklist and Probe context for a session.
    pub fn attach(
        &self,
        entry: &SessionEntry,
        selection: Option<&ChecklistSelection>,
    ) -> Result<SessionAttachment, AttachError> {
        let Some(mode) = AttachmentMode::for_state(entry.state) else {
            return Err(AttachError::StateNotAttachable(entry.state));
        };
        if entry.compatible_checklists.is_empty() {
            return Err(AttachError::NoCompatibleChecklist);
        }
        let (checklist, probe) = resolve_checklist(entry, selection)?;
        Ok(SessionAttachment {
            session: entry.clone(),
            session_dir: self.entry_directory(entry),
            checklist,
            probe,
            mode,
        })
    }

    fn fail_refresh(&mut self, message: impl Into<String>) -> CatalogError {
        let path = self.output_root.clone();
        self.fail_refresh_at(&path, message)
    }

    fn fail_refresh_at(&mut self, path: &Path, message: impl Into<String>) -> CatalogError {
        let error = CatalogError::new(path.to_path_buf(), message);
        self.entries.clear();
        self.canonical_root = None;
        self.root_available = false;
        self.last_error = Some(error.clone());
        error
    }
}

fn resolve_checklist(
    entry: &SessionEntry,
    selection: Option<&ChecklistSelection>,
) -> Result<(ChecklistDefinitionSummary, String), AttachError> {
    let compatible_names = || {
        entry
            .compatible_checklists
            .iter()
            .map(|checklist| checklist.name.clone())
            .collect::<Vec<_>>()
    };

    // A multi-Probe session is never attached implicitly, even when only one
    // compatible definition is available.
    let selection = match selection {
        Some(selection) => selection,
        None if entry.loaded_probes.len() > 1 || entry.compatible_checklists.len() > 1 => {
            return Err(AttachError::ChecklistSelectionRequired {
                loaded_probes: entry.loaded_probes.clone(),
                compatible_checklists: compatible_names(),
            });
        }
        None => {
            let checklist = &entry.compatible_checklists[0];
            let probe = eligible_probes(checklist, &entry.loaded_probes)
                .first()
                .cloned()
                .ok_or(AttachError::NoCompatibleChecklist)?;
            return Ok((checklist.clone(), probe));
        }
    };

    let named: Vec<&ChecklistDefinitionSummary> = entry
        .compatible_checklists
        .iter()
        .filter(|checklist| checklist.name == selection.checklist_name)
        .collect();
    if named.is_empty() {
        return Err(AttachError::UnknownChecklist {
            requested: selection.checklist_name.clone(),
            compatible_checklists: compatible_names(),
        });
    }

    let eligible_for_name = named
        .iter()
        .flat_map(|checklist| eligible_probes(checklist, &entry.loaded_probes))
        .collect::<Vec<_>>();
    let probe = match selection.probe.as_deref() {
        Some(probe) if !entry.loaded_probes.iter().any(|loaded| loaded == probe) => {
            return Err(AttachError::ProbeNotLoaded {
                probe: probe.to_owned(),
                loaded_probes: entry.loaded_probes.clone(),
            });
        }
        Some(probe) if !eligible_for_name.iter().any(|eligible| eligible == probe) => {
            return Err(AttachError::ChecklistDoesNotCoverProbe {
                checklist: selection.checklist_name.clone(),
                probe: probe.to_owned(),
            });
        }
        Some(probe) => probe.to_owned(),
        None => {
            let mut unique = eligible_for_name;
            unique.sort();
            unique.dedup();
            match unique.as_slice() {
                [only] => only.clone(),
                [] => return Err(AttachError::NoCompatibleChecklist),
                _ => {
                    return Err(AttachError::ProbeSelectionRequired {
                        checklist: selection.checklist_name.clone(),
                        eligible_probes: unique,
                    });
                }
            }
        }
    };

    let matching: Vec<&ChecklistDefinitionSummary> = named
        .into_iter()
        .filter(|checklist| checklist.probes.iter().any(|candidate| candidate == &probe))
        .collect();
    let checklist = match matching.as_slice() {
        [only] => (*only).clone(),
        [] => {
            return Err(AttachError::ChecklistDoesNotCoverProbe {
                checklist: selection.checklist_name.clone(),
                probe,
            });
        }
        _ => {
            return Err(AttachError::AmbiguousChecklist {
                requested: selection.checklist_name.clone(),
                matching_count: matching.len(),
            });
        }
    };
    Ok((checklist, probe))
}

fn eligible_probes(
    checklist: &ChecklistDefinitionSummary,
    loaded_probes: &[String],
) -> Vec<String> {
    loaded_probes
        .iter()
        .filter(|probe| checklist.probes.iter().any(|candidate| candidate == *probe))
        .cloned()
        .collect()
}

fn classify_child(
    canonical_root: &Path,
    child_path: &Path,
    definitions: &[ChecklistDefinitionSummary],
) -> Option<SessionEntry> {
    let directory_name = child_path.file_name()?.to_string_lossy().into_owned();
    let location = session_location(canonical_root, child_path);

    let (metadata, header, log_present) = match &location {
        LocationStatus::Invalid { .. } => (MetadataStatus::Missing, HeaderStatus::Missing, false),
        LocationStatus::Valid => {
            let session_directory = match fs::canonicalize(child_path) {
                Ok(path) => path,
                Err(error) => {
                    let invalid = LocationStatus::invalid(
                        child_path.display().to_string(),
                        format!("could not resolve Session_Directory: {error}"),
                    );
                    return Some(classify_candidate(
                        &directory_name,
                        invalid,
                        MetadataStatus::Missing,
                        HeaderStatus::Missing,
                        false,
                        definitions,
                    ));
                }
            };
            let metadata_file =
                existing_session_file(&session_directory, child_path, "session.json");
            let log_file = existing_session_file(&session_directory, child_path, "session.jsonl");
            if let Some(location) = invalid_file_location(&metadata_file, &log_file) {
                return Some(classify_candidate(
                    &directory_name,
                    location,
                    MetadataStatus::Missing,
                    HeaderStatus::Missing,
                    false,
                    definitions,
                ));
            }
            (
                read_metadata(metadata_file.resolved()),
                read_header(log_file.resolved()),
                log_file.exists(),
            )
        }
    };

    Some(classify_candidate(
        &directory_name,
        location,
        metadata,
        header,
        log_present,
        definitions,
    ))
}

fn classify_candidate(
    directory_name: &str,
    location: LocationStatus,
    metadata: MetadataStatus,
    header: HeaderStatus,
    log_present: bool,
    definitions: &[ChecklistDefinitionSummary],
) -> SessionEntry {
    let candidate = SessionCandidate {
        directory_name: directory_name.to_owned(),
        metadata,
        header,
        log_present,
        location,
        definitions: definitions.to_vec(),
    };
    iss_logic::companion_session::classify_session(&candidate)
}

fn session_location(canonical_root: &Path, child_path: &Path) -> LocationStatus {
    let canonical = match fs::canonicalize(child_path) {
        Ok(canonical) => canonical,
        Err(error) => {
            return LocationStatus::invalid(
                child_path.display().to_string(),
                format!("could not resolve Session_Directory: {error}"),
            );
        }
    };
    if canonical.parent() != Some(canonical_root) {
        return LocationStatus::invalid(
            child_path.display().to_string(),
            format!(
                "Session_Directory resolves to `{}`, which is not an immediate child of the configured output root `{}`",
                canonical.display(),
                canonical_root.display()
            ),
        );
    }
    LocationStatus::Valid
}

enum SessionFile {
    Missing,
    Resolved(PathBuf),
    Invalid(LocationError),
}

impl SessionFile {
    fn resolved(&self) -> Option<&Path> {
        match self {
            Self::Resolved(path) => Some(path),
            Self::Missing | Self::Invalid(_) => None,
        }
    }

    fn exists(&self) -> bool {
        matches!(self, Self::Resolved(_))
    }
}

fn existing_session_file(
    canonical_session_directory: &Path,
    session_directory: &Path,
    name: &str,
) -> SessionFile {
    let logical_path = session_directory.join(name);
    if let Err(error) = fs::symlink_metadata(&logical_path) {
        return if error.kind() == io::ErrorKind::NotFound {
            SessionFile::Missing
        } else {
            SessionFile::Invalid(LocationError {
                path: logical_path.display().to_string(),
                reason: format!("could not inspect session file: {error}"),
            })
        };
    }

    match fs::canonicalize(&logical_path) {
        Ok(resolved) if resolved.starts_with(canonical_session_directory) => {
            SessionFile::Resolved(resolved)
        }
        Ok(resolved) => SessionFile::Invalid(LocationError {
            path: logical_path.display().to_string(),
            reason: format!(
                "session file resolves outside its Session_Directory to `{}`",
                resolved.display()
            ),
        }),
        Err(error) => SessionFile::Invalid(LocationError {
            path: logical_path.display().to_string(),
            reason: format!("could not resolve session file: {error}"),
        }),
    }
}

fn invalid_file_location(metadata: &SessionFile, log: &SessionFile) -> Option<LocationStatus> {
    let ((SessionFile::Invalid(invalid), _) | (_, SessionFile::Invalid(invalid))) = (metadata, log)
    else {
        return None;
    };
    Some(LocationStatus::Invalid {
        path: invalid.path.clone(),
        reason: invalid.reason.clone(),
    })
}

fn read_metadata(path: Option<&Path>) -> MetadataStatus {
    let Some(path) = path else {
        return MetadataStatus::Missing;
    };
    let bytes = match read_limited(path, SESSION_METADATA_MAX_BYTES) {
        Ok(bytes) => bytes,
        Err(LimitedRead::TooLarge) => {
            return MetadataStatus::Malformed(vec![
                iss_logic::companion_session::MetadataFieldError::new(
                    iss_logic::companion_session::ROOT_FIELD,
                    format!(
                        "{} exceeds the {SESSION_METADATA_MAX_BYTES}-byte read limit",
                        iss_logic::companion_session::SESSION_METADATA_FILE
                    ),
                ),
            ]);
        }
        Err(LimitedRead::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
            return MetadataStatus::Missing;
        }
        Err(LimitedRead::Io(error)) => {
            return MetadataStatus::Malformed(vec![
                iss_logic::companion_session::MetadataFieldError::new(
                    iss_logic::companion_session::ROOT_FIELD,
                    format!("could not read session.json read-only: {error}"),
                ),
            ]);
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            return MetadataStatus::Malformed(vec![
                iss_logic::companion_session::MetadataFieldError::new(
                    iss_logic::companion_session::ROOT_FIELD,
                    format!("session.json is not UTF-8: {error}"),
                ),
            ]);
        }
    };
    MetadataStatus::parse(&text)
}

fn read_header(path: Option<&Path>) -> HeaderStatus {
    let Some(path) = path else {
        return HeaderStatus::Missing;
    };
    let line = match read_first_line(path, SESSION_HEADER_MAX_BYTES) {
        Ok(line) => line,
        Err(LimitedRead::TooLarge) => {
            return HeaderStatus::Invalid(format!(
                "session.jsonl header exceeds the {SESSION_HEADER_MAX_BYTES}-byte read limit"
            ));
        }
        Err(LimitedRead::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
            return HeaderStatus::Missing;
        }
        Err(LimitedRead::Io(error)) => {
            return HeaderStatus::Invalid(format!(
                "could not read the session.jsonl header read-only: {error}"
            ));
        }
    };
    if line.is_empty() {
        return HeaderStatus::Invalid(
            "session.jsonl is empty; the session header is not available yet".to_owned(),
        );
    }
    HeaderStatus::parse_line(&line)
}

enum LimitedRead {
    TooLarge,
    Io(io::Error),
}

impl From<io::Error> for LimitedRead {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, LimitedRead> {
    let file = open_read_shared(path)?;
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(LimitedRead::TooLarge);
    }
    Ok(bytes)
}

fn read_first_line(path: &Path, limit: u64) -> Result<String, LimitedRead> {
    let file = open_read_shared(path)?;
    let mut reader = BufReader::new(file.take(limit.saturating_add(1)));
    let mut bytes = Vec::new();
    reader.read_until(b'\n', &mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(LimitedRead::TooLarge);
    }
    while matches!(bytes.last(), Some(b'\n' | b'\r')) {
        bytes.pop();
    }
    String::from_utf8(bytes).map_err(|error| {
        LimitedRead::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("session header is not UTF-8: {error}"),
        ))
    })
}

#[cfg(windows)]
fn open_read_shared(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };

    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(path)
}

#[cfg(not(windows))]
fn open_read_shared(path: &Path) -> io::Result<File> {
    fs::OpenOptions::new().read(true).open(path)
}

/// Injected time source for the tail poller.
///
/// Implementations return monotonic milliseconds for staleness together with
/// optional display text. Tests use a fixed/fake source; the app uses
/// [`SystemTailClock`].
pub trait TailClock {
    fn now(&self) -> TailTime;
}

impl<F> TailClock for F
where
    F: Fn() -> TailTime,
{
    fn now(&self) -> TailTime {
        self()
    }
}

/// Monotonic clock anchored to the wall clock once at construction.
///
/// Elapsed time comes from [`Instant`], so a system clock adjustment cannot
/// make an open log look fresh or stale incorrectly. The wall-clock anchor is
/// only for the displayed last-update time.
#[derive(Debug, Clone)]
pub struct SystemTailClock {
    started: Instant,
    wall_clock_unix_ms: u64,
}

impl SystemTailClock {
    #[must_use]
    pub fn new() -> Self {
        let wall_clock_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| {
                u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
            });
        Self {
            started: Instant::now(),
            wall_clock_unix_ms,
        }
    }
}

impl Default for SystemTailClock {
    fn default() -> Self {
        Self::new()
    }
}

impl TailClock for SystemTailClock {
    fn now(&self) -> TailTime {
        let elapsed = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        TailTime::from_unix_ms(self.wall_clock_unix_ms.saturating_add(elapsed))
    }
}

/// Injected poll-tick source.
///
/// `wait_for_next_tick` returns `false` when the caller should stop polling.
/// The production ticker sleeps for [`TAIL_POLL_INTERVAL`]; tests can advance
/// a fake clock and return a fixed number of ticks.
pub trait PollTicker {
    fn wait_for_next_tick(&mut self) -> bool;
}

impl<F> PollTicker for F
where
    F: FnMut() -> bool,
{
    fn wait_for_next_tick(&mut self) -> bool {
        self()
    }
}

/// The production 250 ms ticker. The first tick is immediate.
#[derive(Debug, Clone)]
pub struct IntervalTicker {
    interval: Duration,
    first_tick: bool,
}

impl IntervalTicker {
    #[must_use]
    pub const fn new(interval: Duration) -> Self {
        Self {
            interval,
            first_tick: true,
        }
    }
}

impl Default for IntervalTicker {
    fn default() -> Self {
        Self::new(TAIL_POLL_INTERVAL)
    }
}

impl PollTicker for IntervalTicker {
    fn wait_for_next_tick(&mut self) -> bool {
        if self.first_tick {
            self.first_tick = false;
        } else {
            thread::sleep(self.interval);
        }
        true
    }
}

/// A status transition produced by the poller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailStatusTransition {
    pub previous: TailStatus,
    pub current: TailStatus,
    pub report: TailStatusReport,
}

/// One data-only event from the read-only tail poller.
///
/// The poller never requests focus and never carries a view/editor/scroll
/// position. Consumers decide how to update their display from the already
/// captured tail state.
#[derive(Debug, Clone, PartialEq)]
pub enum TailPollEvent {
    /// An event from the pure tail state machine: header, record, error,
    /// close, sequence violation, anomaly, or truncation.
    Tail(TailEvent),
    /// The live/waiting/paused/stale/malformed/truncated/closed state changed.
    StatusChanged(TailStatusTransition),
}

impl TailPollEvent {
    #[must_use]
    pub const fn as_tail(&self) -> Option<&TailEvent> {
        match self {
            Self::Tail(event) => Some(event),
            Self::StatusChanged(_) => None,
        }
    }

    #[must_use]
    pub const fn status_transition(&self) -> Option<&TailStatusTransition> {
        match self {
            Self::StatusChanged(transition) => Some(transition),
            Self::Tail(_) => None,
        }
    }

    /// The record carried by this event, when it has one.
    #[must_use]
    pub const fn record(&self) -> Option<&iss_logic::session_log::Record> {
        match self {
            Self::Tail(event) => event.record(),
            Self::StatusChanged(_) => None,
        }
    }

    /// The affected byte range, when the event reports a truncation or
    /// replacement whose range is known.
    #[must_use]
    pub fn affected_byte_range(&self) -> Option<ByteRange> {
        match self {
            Self::Tail(TailEvent::Truncated(info)) => info.byte_range,
            _ => None,
        }
    }

    /// Affected line ranges, when available.
    #[must_use]
    pub fn affected_line_ranges(&self) -> &[AffectedLineRange] {
        match self {
            Self::Tail(TailEvent::Truncated(info)) => &info.line_ranges,
            _ => &[],
        }
    }
}

impl From<TailEvent> for TailPollEvent {
    fn from(event: TailEvent) -> Self {
        Self::Tail(event)
    }
}

/// Result of one read-only poll.
#[derive(Debug, Clone, PartialEq)]
pub struct TailPollOutcome {
    /// New data events. The poller emits only events, not UI commands.
    pub events: Vec<TailPollEvent>,
    /// Current status with text and last-update time.
    pub status: TailStatusReport,
    /// Bytes read from the previous offset during this poll.
    pub bytes_read: u64,
    /// True when `session.jsonl` existed during this poll.
    pub log_present: bool,
    /// True for the first successful read after attach, resume, or rescan.
    ///
    /// Records carried by this poll are the catch-up batch: the Workbench
    /// marks them as Backlog observations and never auto-registers them.
    pub catch_up: bool,
}

impl TailPollOutcome {
    #[must_use]
    pub const fn status(&self) -> TailStatus {
        self.status.status
    }

    #[must_use]
    pub const fn is_waiting(&self) -> bool {
        matches!(self.status.status, TailStatus::Waiting)
    }

    /// Records carried by this poll, in file order.
    pub fn records(&self) -> impl Iterator<Item = &iss_logic::session_log::Record> {
        self.events.iter().filter_map(TailPollEvent::record)
    }

    /// The first truncation reported by this poll, when any.
    #[must_use]
    pub fn truncation(&self) -> Option<&TruncationInfo> {
        self.events.iter().find_map(|event| match event {
            TailPollEvent::Tail(TailEvent::Truncated(info)) => Some(info),
            _ => None,
        })
    }
}

/// Read-only `Session_Log` poller.
///
/// Each poll opens the log with read access and, on Windows,
/// `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`, observes file
/// identity/length, reads only bytes after the previous offset, and feeds them
/// to [`TailState`]. It never retains an open handle between polls, so the
/// probe writer can keep appending. Already parsed records and evidence stay
/// in the tail state across truncation, replacement, pause, and rescans.
pub struct TailPoller {
    log_path: PathBuf,
    tail: TailState,
    clock: Box<dyn TailClock>,
    ticker: Box<dyn PollTicker>,
    previous_len: Option<u64>,
    saw_log: bool,
    last_status: TailStatus,
    /// False until the first successful read after attach, resume, or rescan.
    catch_up_complete: bool,
}

impl TailPoller {
    /// Creates a poller with the system clock and 250 ms ticker.
    #[must_use]
    pub fn new(log_path: impl Into<PathBuf>) -> Self {
        Self::with_tail(log_path, TailState::new())
    }

    /// Creates a poller with a custom stale interval.
    #[must_use]
    pub fn with_config(log_path: impl Into<PathBuf>, config: TailConfig) -> Self {
        Self::with_tail(log_path, TailState::with_config(config))
    }

    /// Creates a poller with existing tail state, using system sources.
    #[must_use]
    pub fn with_tail(log_path: impl Into<PathBuf>, tail: TailState) -> Self {
        Self::with_tail_and_sources(
            log_path,
            tail,
            SystemTailClock::default(),
            IntervalTicker::default(),
        )
    }

    /// Creates a poller with injected clock and ticker sources.
    #[must_use]
    pub fn with_sources(
        log_path: impl Into<PathBuf>,
        clock: impl TailClock + 'static,
        ticker: impl PollTicker + 'static,
    ) -> Self {
        Self::with_tail_and_sources(log_path, TailState::new(), clock, ticker)
    }

    /// Creates a poller with existing tail state plus injected sources.
    #[must_use]
    pub fn with_tail_and_sources(
        log_path: impl Into<PathBuf>,
        tail: TailState,
        clock: impl TailClock + 'static,
        ticker: impl PollTicker + 'static,
    ) -> Self {
        Self {
            log_path: log_path.into(),
            tail,
            clock: Box::new(clock),
            ticker: Box::new(ticker),
            previous_len: None,
            saw_log: false,
            last_status: TailStatus::Waiting,
            catch_up_complete: false,
        }
    }

    #[must_use]
    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    #[must_use]
    pub const fn tail(&self) -> &TailState {
        &self.tail
    }

    /// Mutable access for session-id/directory expectations. Reading position
    /// remains owned by the poller.
    pub const fn tail_mut(&mut self) -> &mut TailState {
        &mut self.tail
    }

    #[must_use]
    pub const fn last_status(&self) -> TailStatus {
        self.last_status
    }

    #[must_use]
    pub const fn is_paused(&self) -> bool {
        self.tail.is_paused()
    }

    /// Pauses or resumes the displayed position. The poller keeps reading and
    /// parsing bytes in either state.
    pub fn set_paused(&mut self, paused: bool) {
        if paused {
            self.tail.pause();
        } else {
            self.tail.resume();
        }
    }

    /// Polls once using the injected clock.
    pub fn poll_once(&mut self) -> TailPollOutcome {
        let now = self.clock.now();
        self.poll_once_at(now)
    }

    /// Polls once at a caller-supplied time, for deterministic tests.
    pub fn poll_once_at(&mut self, now: impl Into<TailTime>) -> TailPollOutcome {
        let now = now.into();
        let mut events = Vec::new();
        let mut bytes_read = 0;
        let mut log_present = false;

        match open_read_shared(&self.log_path) {
            Ok(file) => {
                log_present = true;
                self.saw_log = true;
                self.observe_open_file(&now, file, &mut events, &mut bytes_read);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // A log that never existed is the normal waiting state. If it
                // existed and then disappeared, continuous evidence cannot be
                // claimed, so keep it as an unreadable discontinuity.
                if self.saw_log {
                    events.extend(
                        self.tail
                            .mark_unreadable_at(&now, "session log is no longer present")
                            .into_iter()
                            .map(TailPollEvent::Tail),
                    );
                    self.previous_len = None;
                }
            }
            Err(error) => {
                events.extend(
                    self.tail
                        .mark_unreadable_at(
                            &now,
                            format!("could not open session log read-only: {error}"),
                        )
                        .into_iter()
                        .map(TailPollEvent::Tail),
                );
            }
        }

        let report = self.tail.status_report_at(&now);
        if report.status != self.last_status {
            events.push(TailPollEvent::StatusChanged(TailStatusTransition {
                previous: self.last_status,
                current: report.status,
                report: report.clone(),
            }));
            self.last_status = report.status;
        }

        let catch_up = log_present && !self.catch_up_complete;
        if log_present {
            self.catch_up_complete = true;
        }

        TailPollOutcome {
            events,
            status: report,
            bytes_read,
            log_present,
            catch_up,
        }
    }

    /// Runs ticks until the injected ticker stops, returning emitted events.
    pub fn run(&mut self) -> Vec<TailPollEvent> {
        let mut events = Vec::new();
        self.run_with(|event| events.push(event));
        events
    }

    /// Runs ticks until the injected ticker stops and forwards each event.
    /// Returns the number of polls performed.
    pub fn run_with(&mut self, mut emit: impl FnMut(TailPollEvent)) -> usize {
        let mut polls = 0;
        while self.ticker.wait_for_next_tick() {
            polls += 1;
            for event in self.poll_once().events {
                emit(event);
            }
        }
        polls
    }

    /// Starts a new read generation, preserving all captured evidence.
    pub fn rescan(&mut self) -> Vec<TailPollEvent> {
        let now = self.clock.now();
        self.rescan_at(now)
    }

    /// Starts a new read generation at a caller-supplied time.
    pub fn rescan_at(&mut self, now: impl Into<TailTime>) -> Vec<TailPollEvent> {
        let now = now.into();
        let events = self
            .tail
            .rescan_at(now)
            .into_iter()
            .map(TailPollEvent::Tail)
            .collect();
        self.previous_len = None;
        self.last_status = TailStatus::Waiting;
        self.catch_up_complete = false;
        events
    }

    fn observe_open_file(
        &mut self,
        now: &TailTime,
        mut file: File,
        events: &mut Vec<TailPollEvent>,
        bytes_read: &mut u64,
    ) {
        let metadata = match file.metadata() {
            Ok(metadata) => metadata,
            Err(error) => {
                events.extend(
                    self.tail
                        .mark_unreadable_at(
                            now,
                            format!("could not inspect session log read-only: {error}"),
                        )
                        .into_iter()
                        .map(TailPollEvent::Tail),
                );
                return;
            }
        };

        let len = metadata.len();
        let observation = FileObservation {
            identity: file_identity(&file),
            len,
            readable: true,
        };

        let mut tail_events = self.tail.observe_file_at(now, &observation);

        // TailState detects a shrink below the read offset. Detect every
        // other shrink too: unchanged or different bytes below the previous
        // end are still a discontinuous evidence range.
        if self.tail.truncation().is_none()
            && let Some(previous_len) = self.previous_len
            && len < previous_len
        {
            tail_events.extend(self.tail.mark_truncated_at(now, len));
        }
        self.previous_len = Some(len);
        events.extend(tail_events.into_iter().map(TailPollEvent::Tail));

        if self.tail.truncation().is_some() {
            return;
        }

        // `read_offset` includes any pending partial line, so feeding the
        // bytes after it completes that line exactly once.
        let offset = self.tail.read_offset();
        if len <= offset {
            return;
        }
        match read_bytes_at(&mut file, offset, len - offset) {
            Ok(bytes) if bytes.is_empty() => {}
            Ok(bytes) => {
                *bytes_read = bytes.len() as u64;
                events.extend(
                    self.tail
                        .feed_at(&bytes, now)
                        .into_iter()
                        .map(TailPollEvent::Tail),
                );
            }
            Err(error) => {
                events.extend(
                    self.tail
                        .mark_unreadable_at(
                            now,
                            format!("could not read session log bytes read-only: {error}"),
                        )
                        .into_iter()
                        .map(TailPollEvent::Tail),
                );
            }
        }
    }
}

fn read_bytes_at(file: &mut File, offset: u64, len: u64) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.take(len).read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[cfg(windows)]
fn file_identity(file: &File) -> Option<FileIdentity> {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };

    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` owns a valid read handle and `information` is a writable
    // value of the exact type the API fills.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut information) };
    if ok == 0 {
        return None;
    }
    let index =
        (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow);
    Some(FileIdentity::new(
        u64::from(information.dwVolumeSerialNumber),
        index,
    ))
}

#[cfg(unix)]
fn file_identity(file: &File) -> Option<FileIdentity> {
    use std::os::unix::fs::MetadataExt;

    let metadata = file.metadata().ok()?;
    Some(FileIdentity::new(metadata.dev(), metadata.ino()))
}

#[cfg(not(any(windows, unix)))]
fn file_identity(_file: &File) -> Option<FileIdentity> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use iss_logic::session_log::{Record, RecordBody};
    use serde_json::json;

    const SESSION_ID: &str = "20261206T150000Z-3fa2";

    fn definition(name: &str, probes: &[&str]) -> ChecklistDefinitionSummary {
        ChecklistDefinitionSummary::new(
            name,
            probes.iter().map(|probe| (*probe).to_owned()).collect(),
        )
    }

    fn metadata(probes: &[&str]) -> String {
        json!({
            "schema": 1,
            "session_id": SESSION_ID,
            "started_at": "2026-12-06T15:00:00Z",
            "game_build": "187408",
            "nmspy": "187080.0",
            "pymhf": "0.2.5",
            "build_mismatch": true,
            "probes": probes,
            "backup_dir": r"Z:\does\not\exist\backup"
        })
        .to_string()
    }

    fn header(probes: &[&str]) -> String {
        serde_json::to_string(&Record {
            seq: 0,
            t: "2026-12-06T15:00:00Z".to_owned(),
            probe: "session".to_owned(),
            body: RecordBody::Header {
                schema: 1,
                session_id: SESSION_ID.to_owned(),
                game_build: "187408".to_owned(),
                nmspy: "187080.0".to_owned(),
                pymhf: "0.2.5".to_owned(),
                build_mismatch: true,
                probes: probes.iter().map(|probe| (*probe).to_owned()).collect(),
                started_at: "2026-12-06T15:00:00Z".to_owned(),
            },
        })
        .expect("header serializes")
    }

    fn write_session(
        root: &Path,
        name: &str,
        metadata_text: &str,
        log_text: Option<&str>,
    ) -> PathBuf {
        let session = root.join(name);
        fs::create_dir_all(&session).expect("session directory");
        fs::write(session.join("session.json"), metadata_text).expect("metadata");
        if let Some(log_text) = log_text {
            fs::write(session.join("session.jsonl"), log_text).expect("log");
        }
        session
    }

    #[test]
    fn missing_root_is_empty_and_is_not_created() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("missing-output");
        let catalog = SessionCatalog::new(
            root.clone(),
            vec![definition("take_trace", &["take_trace"])],
        );

        assert_eq!(catalog.entries().len(), 0);
        assert!(!catalog.root_available());
        assert!(catalog.error().is_none());
        assert!(!root.exists());
    }

    #[test]
    fn discovers_reads_and_classifies_metadata_and_header_read_only() {
        let temp = tempfile::tempdir().expect("tempdir");
        write_session(
            temp.path(),
            SESSION_ID,
            &metadata(&["take_trace"]),
            Some(&format!("{}\n", header(&["take_trace"]))),
        );
        fs::create_dir(temp.path().join("not-a-session")).expect("child");
        fs::write(temp.path().join("plain-file"), b"ignored").expect("file");

        let catalog =
            SessionCatalog::new(temp.path(), vec![definition("take_trace", &["take_trace"])]);
        let entries = catalog.entries();
        assert_eq!(entries.len(), 2);
        let session = entries
            .iter()
            .find(|entry| entry.directory_name == SESSION_ID)
            .expect("session entry");
        assert_eq!(session.state, SessionEntryState::Ready);
        assert_eq!(
            session
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.backup_dir.as_deref()),
            Some(r"Z:\does\not\exist\backup")
        );
        assert_eq!(
            session
                .header
                .as_ref()
                .map(|header| header.session_id.as_str()),
            Some(SESSION_ID)
        );
        assert_eq!(
            catalog.entry_directory(session),
            temp.path().join(SESSION_ID)
        );
    }

    #[test]
    fn multi_probe_attachment_requires_explicit_compatible_selection() {
        let temp = tempfile::tempdir().expect("tempdir");
        write_session(
            temp.path(),
            SESSION_ID,
            &metadata(&["take_trace", "reach_watch"]),
            Some(&format!("{}\n", header(&["take_trace", "reach_watch"]))),
        );
        let catalog = SessionCatalog::new(
            temp.path(),
            vec![
                definition("take_trace", &["take_trace"]),
                definition("reach_watch", &["reach_watch"]),
            ],
        );
        let entry = &catalog.entries()[0];

        let error = catalog.attach(entry, None).expect_err("explicit choice");
        assert!(matches!(
            error,
            AttachError::ChecklistSelectionRequired { .. }
        ));

        let attachment = catalog
            .attach(
                entry,
                Some(&ChecklistSelection::checklist_only("reach_watch")),
            )
            .expect("compatible selection");
        assert_eq!(attachment.probe, "reach_watch");
        assert_eq!(attachment.checklist.name, "reach_watch");
        assert_eq!(attachment.mode, AttachmentMode::NewRun);
    }

    #[test]
    fn picker_path_rejects_outside_root_with_path_and_reason() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("output");
        let outside = temp.path().join("outside");
        fs::create_dir(&root).expect("root");
        fs::create_dir(&outside).expect("outside");

        let mut catalog =
            SessionCatalog::new(root, vec![definition("take_trace", &["take_trace"])]);
        let selection = catalog.select_directory(&outside);
        let rejection = selection.rejection().expect("outside root is rejected");
        assert_eq!(rejection.path, outside.display().to_string());
        assert!(rejection.reason.contains("outside"));
        assert_eq!(catalog.entries().len(), 0);
    }

    struct FakePicker(Option<PathBuf>);

    impl SessionDirectoryPicker for FakePicker {
        fn pick_directory(&self) -> Option<PathBuf> {
            self.0.clone()
        }
    }

    #[test]
    fn picker_integration_uses_the_gui_free_selection_path() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("output");
        fs::create_dir(&root).expect("root");
        write_session(
            &root,
            SESSION_ID,
            &metadata(&["take_trace"]),
            Some(&format!("{}\n", header(&["take_trace"]))),
        );
        let mut catalog =
            SessionCatalog::new(&root, vec![definition("take_trace", &["take_trace"])]);
        let picker = FakePicker(Some(root.join(SESSION_ID)));

        let selection = catalog.pick_session_directory(&picker);
        assert_eq!(
            selection.selected().map(|entry| entry.state),
            Some(SessionEntryState::Ready)
        );
    }

    fn observation_line(seq: u64, value: &str) -> String {
        let data = serde_json::Map::from_iter([("value".to_owned(), json!(value))]);
        let record = Record {
            seq,
            t: "2026-12-06T15:00:01Z".to_owned(),
            probe: "take_trace".to_owned(),
            body: RecordBody::Observation {
                data,
                layout_unverified: None,
                thread: None,
                on_game_thread: None,
                marker: None,
            },
        };
        format!("{}\n", serde_json::to_string(&record).expect("observation"))
    }

    fn log_with(header: &str, observations: &[String]) -> String {
        let mut text = format!("{header}\n");
        for observation in observations {
            text.push_str(observation);
        }
        text
    }

    fn tail_event(event: &TailPollEvent) -> Option<&TailEvent> {
        event.as_tail()
    }

    #[test]
    fn tail_reads_only_appended_bytes_and_preserves_log_content() {
        use std::io::Write;

        let temp = tempfile::tempdir().expect("tempdir");
        let log = temp.path().join("session.jsonl");
        let initial = log_with(&header(&["take_trace"]), &[]);
        fs::write(&log, &initial).expect("initial log");

        let mut poller = TailPoller::new(&log);
        let first = poller.poll_once_at(TailTime::from_unix_ms(1_000));
        assert_eq!(first.status(), TailStatus::Live);
        assert_eq!(first.bytes_read, initial.len() as u64);
        assert_eq!(poller.tail().records().len(), 1);
        assert!(
            first
                .events
                .iter()
                .any(|event| matches!(tail_event(event), Some(TailEvent::Header { line: 1, .. })))
        );

        let appended = observation_line(1, "appended");
        let mut writer = fs::OpenOptions::new()
            .append(true)
            .open(&log)
            .expect("writer can append");
        writer.write_all(appended.as_bytes()).expect("append");
        writer.flush().expect("flush");
        drop(writer);

        let second = poller.poll_once_at(TailTime::from_unix_ms(1_250));
        assert_eq!(second.bytes_read, appended.len() as u64);
        assert_eq!(poller.tail().records().len(), 2);
        assert_eq!(poller.tail().records()[1].seq, 1);
        assert_eq!(
            fs::read_to_string(&log).expect("read log"),
            format!("{initial}{appended}"),
            "the poller never modifies the Session_Log"
        );
    }

    #[test]
    fn missing_log_waits_then_starts_when_created() {
        let temp = tempfile::tempdir().expect("tempdir");
        let log = temp.path().join("session.jsonl");
        let mut poller = TailPoller::new(&log);

        let waiting = poller.poll_once_at(TailTime::from_unix_ms(0));
        assert!(waiting.is_waiting());
        assert!(!waiting.log_present);
        assert!(poller.tail().truncation().is_none());
        assert!(waiting.events.is_empty(), "initial waiting is the baseline");

        fs::write(&log, log_with(&header(&["take_trace"]), &[])).expect("create log");
        let live = poller.poll_once_at(TailTime::from_unix_ms(250));
        assert_eq!(live.status(), TailStatus::Live);
        assert!(live.log_present);
        assert!(
            live.events
                .iter()
                .any(|event| matches!(tail_event(event), Some(TailEvent::Header { .. })))
        );
        let transition = live
            .events
            .iter()
            .find_map(TailPollEvent::status_transition)
            .expect("waiting to live transition");
        assert_eq!(transition.previous, TailStatus::Waiting);
        assert_eq!(transition.current, TailStatus::Live);
    }

    #[test]
    fn stale_open_log_is_reported_and_new_bytes_make_it_live_again() {
        use std::io::Write;

        let temp = tempfile::tempdir().expect("tempdir");
        let log = temp.path().join("session.jsonl");
        fs::write(&log, log_with(&header(&["take_trace"]), &[])).expect("log");
        let mut poller = TailPoller::with_config(&log, TailConfig::new(30_000));

        assert_eq!(
            poller.poll_once_at(TailTime::from_unix_ms(1_000)).status(),
            TailStatus::Live
        );
        let stale = poller.poll_once_at(TailTime::from_unix_ms(31_000));
        assert_eq!(stale.status(), TailStatus::Stale);
        let transition = stale
            .events
            .iter()
            .find_map(TailPollEvent::status_transition)
            .expect("live to stale transition");
        assert_eq!(transition.previous, TailStatus::Live);
        assert_eq!(transition.current, TailStatus::Stale);
        assert!(transition.report.text.contains("30000"));

        let mut writer = fs::OpenOptions::new()
            .append(true)
            .open(&log)
            .expect("append");
        writer
            .write_all(observation_line(1, "after-stale").as_bytes())
            .expect("append bytes");
        writer.flush().expect("flush");
        drop(writer);

        let live = poller.poll_once_at(TailTime::from_unix_ms(31_250));
        assert_eq!(live.status(), TailStatus::Live);
        assert_eq!(poller.tail().records().len(), 2);
        assert!(
            live.events
                .iter()
                .any(|event| matches!(tail_event(event), Some(TailEvent::Record { .. })))
        );
    }

    #[test]
    fn length_shrink_emits_truncation_with_affected_ranges_and_preserves_records() {
        let temp = tempfile::tempdir().expect("tempdir");
        let log = temp.path().join("session.jsonl");
        let original = log_with(
            &header(&["take_trace"]),
            &[observation_line(1, "before-shrink")],
        );
        fs::write(&log, &original).expect("log");
        let mut poller = TailPoller::new(&log);
        assert_eq!(
            poller.poll_once_at(TailTime::from_unix_ms(0)).status(),
            TailStatus::Live
        );
        assert_eq!(poller.tail().records().len(), 2);

        let shortened = log_with(&header(&["take_trace"]), &[]);
        fs::write(&log, &shortened).expect("truncate log");
        let outcome = poller.poll_once_at(TailTime::from_unix_ms(250));

        assert_eq!(outcome.status(), TailStatus::Truncated);
        let info = outcome.truncation().expect("truncation event");
        assert_eq!(info.reason, TruncationReason::Shrunk);
        assert_eq!(info.previous_offset, original.len() as u64);
        assert_eq!(info.new_length, Some(shortened.len() as u64));
        assert_eq!(
            info.byte_range,
            Some(ByteRange::new(
                shortened.len() as u64,
                original.len() as u64
            ))
        );
        assert!(
            info.line_ranges
                .iter()
                .any(|range| range.contains(2) && range.reason.contains("previously read")),
            "affected line range should include the removed record: {info:?}"
        );
        assert_eq!(
            poller.tail().records().len(),
            2,
            "already parsed records are preserved"
        );
        assert!(outcome.events.iter().any(|event| {
            event.affected_byte_range()
                == Some(ByteRange::new(
                    shortened.len() as u64,
                    original.len() as u64,
                ))
        }));
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn file_identity_change_emits_replaced_truncation() {
        let temp = tempfile::tempdir().expect("tempdir");
        let log = temp.path().join("session.jsonl");
        let replacement = temp.path().join("replacement.jsonl");
        let original = log_with(&header(&["take_trace"]), &[observation_line(1, "original")]);
        let replacement_text = log_with(
            &header(&["take_trace"]),
            &[observation_line(1, "replacement")],
        );
        fs::write(&log, &original).expect("log");
        // Create the replacement while the original still exists so the two
        // files must have distinct identities.
        fs::write(&replacement, &replacement_text).expect("replacement");

        let mut poller = TailPoller::new(&log);
        assert_eq!(
            poller.poll_once_at(TailTime::from_unix_ms(0)).status(),
            TailStatus::Live
        );

        fs::remove_file(&log).expect("remove original");
        fs::rename(&replacement, &log).expect("install replacement");
        let outcome = poller.poll_once_at(TailTime::from_unix_ms(250));

        assert_eq!(outcome.status(), TailStatus::Truncated);
        let info = outcome.truncation().expect("replacement event");
        assert_eq!(info.reason, TruncationReason::Replaced);
        assert!(info.previous_identity.is_some());
        assert!(info.new_identity.is_some());
        assert_ne!(info.previous_identity, info.new_identity);
        assert_eq!(
            poller.tail().records()[1].seq,
            1,
            "old generation records are preserved"
        );
    }

    #[test]
    fn pause_holds_status_but_continues_reading_bytes() {
        use std::io::Write;

        let temp = tempfile::tempdir().expect("tempdir");
        let log = temp.path().join("session.jsonl");
        fs::write(&log, log_with(&header(&["take_trace"]), &[])).expect("log");
        let mut poller = TailPoller::new(&log);
        assert_eq!(
            poller.poll_once_at(TailTime::from_unix_ms(0)).status(),
            TailStatus::Live
        );

        poller.set_paused(true);
        assert!(poller.is_paused());
        let paused = poller.poll_once_at(TailTime::from_unix_ms(250));
        assert_eq!(paused.status(), TailStatus::Paused);
        assert!(paused.events.iter().any(|event| matches!(
            event.status_transition(),
            Some(transition) if transition.previous == TailStatus::Live
                && transition.current == TailStatus::Paused
        )));

        let mut writer = fs::OpenOptions::new()
            .append(true)
            .open(&log)
            .expect("append");
        writer
            .write_all(observation_line(1, "while-paused").as_bytes())
            .expect("append bytes");
        writer.flush().expect("flush");
        drop(writer);

        let still_paused = poller.poll_once_at(TailTime::from_unix_ms(500));
        assert_eq!(still_paused.status(), TailStatus::Paused);
        assert_eq!(
            poller.tail().records().len(),
            2,
            "pause must not stop the underlying read"
        );

        poller.set_paused(false);
        let resumed = poller.poll_once_at(TailTime::from_unix_ms(750));
        assert_eq!(resumed.status(), TailStatus::Live);
    }

    #[test]
    fn injected_clock_and_tick_source_drive_deterministic_run() {
        use std::cell::Cell;
        use std::rc::Rc;

        let temp = tempfile::tempdir().expect("tempdir");
        let log = temp.path().join("session.jsonl");
        fs::write(&log, log_with(&header(&["take_trace"]), &[])).expect("log");

        let now = Rc::new(Cell::new(0_u64));
        let clock_now = Rc::clone(&now);
        let tick_now = Rc::clone(&now);
        let mut poller = TailPoller::with_sources(
            &log,
            move || TailTime::from_unix_ms(clock_now.get()),
            move || {
                if tick_now.get() >= TAIL_POLL_INTERVAL_MS {
                    false
                } else {
                    tick_now.set(tick_now.get() + TAIL_POLL_INTERVAL_MS);
                    true
                }
            },
        );

        let events = poller.run();
        assert_eq!(now.get(), TAIL_POLL_INTERVAL_MS, "one 250 ms tick elapsed");
        assert!(
            events
                .iter()
                .any(|event| matches!(tail_event(event), Some(TailEvent::Header { .. })))
        );
        assert_eq!(poller.tail().records().len(), 1);
    }
}
