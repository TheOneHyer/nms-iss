//! Workbench settings and write authorization for the Workbench state folder.
//!
//! `Workbench_State_Directory` is the second authorized write root, beside an
//! attached session's `Run_Directory`. It is `<repo>/.iss/workbench/` and holds
//! the user's settings and the `Pipeline_Record`s that have not yet been copied
//! into a run. This module is the pure decision layer for that root:
//!
//! - [`WorkbenchSettings`] is the settings model, with defaults and a
//!   parse-or-default loader. Malformed JSON or an invalid setting never
//!   panics and never produces a partially applied configuration;
//!   [`load_settings`] returns the defaults and the parse error so the UI can
//!   display it while leaving the stored bytes untouched.
//! - [`StatePathPolicy`] authorizes a canonical destination for a settings or
//!   pipeline-state write. It reuses [`path_guard::classify`] and the
//!   Companion's protected name patterns, extends the confinement predicate to
//!   the Workbench state directory, refuses a reparse-point ancestor below the
//!   repository root, and refuses a state directory or destination under a
//!   `Protected_Root`.
//!
//! Everything here is pure and deterministic: no filesystem, reparse-point
//! query, registry, clock, or Windows API. The caller supplies canonical paths
//! and the reparse-point ancestors it discovered; the I/O wrapper in
//! `iss-companion` performs the temporary-file-and-replace write only after
//! this module authorizes both the target and the temporary path.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::companion_path::{self, COMPANION_NAME_PATTERNS, RelativeEvidencePath};
use crate::path_guard::{self, Decision};
use crate::workbench_theme::Theme;

pub use crate::companion_run::ScreenshotSourceKind;

/// Schema version for the settings document.
pub const SETTINGS_SCHEMA: u32 = 1;
/// Settings file name inside `Workbench_State_Directory`.
pub const SETTINGS_FILE: &str = "settings.json";
/// Temporary settings file used for an atomic replace.
pub const SETTINGS_TEMP_FILE: &str = "settings.json.tmp";
/// Subdirectory holding not-yet-attached `Pipeline_Record`s.
pub const PIPELINE_STATE_DIR: &str = "pipelines";
/// Repository-relative Workbench state directory, using `/` separators.
pub const WORKBENCH_STATE_DIRECTORY: &str = ".iss/workbench";

/// Minimum user text size, in percent of the normal UI size.
pub const MIN_TEXT_SIZE_PERCENT: u16 = 100;
/// Maximum user text size, in percent of the normal UI size.
pub const MAX_TEXT_SIZE_PERCENT: u16 = 200;
/// Step between supported text sizes.
pub const TEXT_SIZE_STEP_PERCENT: u16 = 10;
/// Default user text size.
pub const DEFAULT_TEXT_SIZE_PERCENT: u16 = 100;

/// Minimum `Log_Viewer` size as a percentage of the available dock space.
pub const MIN_LOG_VIEWER_SIZE_PERCENT: u16 = 10;
/// Maximum `Log_Viewer` size as a percentage of the available dock space.
pub const MAX_LOG_VIEWER_SIZE_PERCENT: u16 = 100;
/// Default `Log_Viewer` size. A right dock at this size meets the 40% default.
pub const DEFAULT_LOG_VIEWER_SIZE_PERCENT: u16 = 40;

const REMEDIATION_STATE: &str = "use the Workbench_State_Directory beneath the repository's .iss folder; the Workbench does not write to another location";
const REMEDIATION_CONTAINMENT: &str = "keep the write inside the authorized Workbench_State_Directory; do not traverse to another directory";
const REMEDIATION_RELATIVE: &str = "use a safe relative state path with no dot segments, drive prefixes, or protected session files";
const REMEDIATION_REPARSE: &str = "remove the symbolic link, junction, or other reparse point before writing Workbench state; the Workbench will not follow it";
const REMEDIATION_PROTECTED: &str = "move the Workbench state directory out of game, saves, and backup locations; the Workbench will not write to a protected root";

/// Text-spacing choice from WCAG 1.4.12.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Spacing {
    /// Normal line height, letter spacing, and paragraph spacing.
    #[default]
    Normal,
    /// The wider spacing values required by WCAG 1.4.12.
    Wide,
}

impl Spacing {
    /// Every spacing choice in settings order.
    pub const ALL: [Self; 2] = [Self::Normal, Self::Wide];

    /// Stable label used by settings and accessible names.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Wide => "wide",
        }
    }
}

/// Alias that makes the settings role explicit.
pub type TextSpacing = Spacing;

/// `Log_Viewer` dock placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LogPlacement {
    /// Dock the `Log_Viewer` on the right.
    #[default]
    Right,
    /// Dock the `Log_Viewer` at the bottom.
    Bottom,
}

impl LogPlacement {
    /// Every placement in settings order.
    pub const ALL: [Self; 2] = [Self::Right, Self::Bottom];

    /// Stable label used by settings and accessible names.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Bottom => "bottom",
        }
    }
}

/// Alias that makes the dock role explicit.
pub type LogDock = LogPlacement;

/// Persisted `Log_Viewer` placement and size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogViewerSettings {
    /// Right-side or bottom dock.
    pub placement: LogPlacement,
    /// Share of the available dock dimension, in percent.
    pub size_percent: u16,
}

impl Default for LogViewerSettings {
    fn default() -> Self {
        Self {
            placement: LogPlacement::Right,
            size_percent: DEFAULT_LOG_VIEWER_SIZE_PERCENT,
        }
    }
}

/// One persisted `Screenshot_Source_Folder` choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScreenshotSourceSetting {
    /// Canonical or user-entered folder path. The I/O layer resolves and
    /// authorizes it before watching.
    pub path: String,
    /// Whether the Workbench may list this folder.
    pub enabled: bool,
    /// How the folder was discovered.
    pub kind: ScreenshotSourceKind,
}

impl Default for ScreenshotSourceSetting {
    fn default() -> Self {
        Self {
            path: String::new(),
            enabled: true,
            kind: ScreenshotSourceKind::UserFolder,
        }
    }
}

/// The complete persisted Workbench settings value.
///
/// Missing fields are filled from [`Default`] so a settings file written by an
/// older Workbench still loads. Unknown fields, invalid JSON, an unsupported
/// settings schema, an invalid text-size step, or invalid nested values make
/// the whole document malformed; the loader then uses the default settings and
/// reports the error rather than applying part of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorkbenchSettings {
    /// Settings schema version. Only [`SETTINGS_SCHEMA`] is supported.
    pub schema: u32,
    /// Light, Dark, or System theme.
    pub theme: Theme,
    /// User text size from 100 to 200 percent in 10 percent steps.
    pub text_size_percent: u16,
    /// Normal or wide text spacing.
    pub spacing: Spacing,
    /// `Log_Viewer` placement and size.
    pub log_viewer: LogViewerSettings,
    /// User-configured screenshot source folders.
    pub screenshot_sources: Vec<ScreenshotSourceSetting>,
}

impl Default for WorkbenchSettings {
    fn default() -> Self {
        Self {
            schema: SETTINGS_SCHEMA,
            theme: Theme::default(),
            text_size_percent: DEFAULT_TEXT_SIZE_PERCENT,
            spacing: Spacing::default(),
            log_viewer: LogViewerSettings::default(),
            screenshot_sources: Vec::new(),
        }
    }
}

impl WorkbenchSettings {
    /// Creates the default settings value.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns true when `percent` is a supported text-size step.
    #[must_use]
    pub fn is_valid_text_size_percent(percent: u16) -> bool {
        (MIN_TEXT_SIZE_PERCENT..=MAX_TEXT_SIZE_PERCENT).contains(&percent)
            && (percent - MIN_TEXT_SIZE_PERCENT).is_multiple_of(TEXT_SIZE_STEP_PERCENT)
    }

    /// Validates semantic values that serde cannot express.
    pub fn validate(&self) -> Result<(), SettingsError> {
        if self.schema != SETTINGS_SCHEMA {
            return Err(SettingsError::UnsupportedSchema {
                found: self.schema,
                expected: SETTINGS_SCHEMA,
            });
        }
        if !Self::is_valid_text_size_percent(self.text_size_percent) {
            return Err(SettingsError::invalid_value(
                "text_size_percent",
                format!(
                    "expected {}..={} in steps of {}, found {}",
                    MIN_TEXT_SIZE_PERCENT,
                    MAX_TEXT_SIZE_PERCENT,
                    TEXT_SIZE_STEP_PERCENT,
                    self.text_size_percent
                ),
            ));
        }
        if !(MIN_LOG_VIEWER_SIZE_PERCENT..=MAX_LOG_VIEWER_SIZE_PERCENT)
            .contains(&self.log_viewer.size_percent)
        {
            return Err(SettingsError::invalid_value(
                "log_viewer.size_percent",
                format!(
                    "expected {}..={}, found {}",
                    MIN_LOG_VIEWER_SIZE_PERCENT,
                    MAX_LOG_VIEWER_SIZE_PERCENT,
                    self.log_viewer.size_percent
                ),
            ));
        }
        for (index, source) in self.screenshot_sources.iter().enumerate() {
            if source.path.trim().is_empty() {
                return Err(SettingsError::invalid_value(
                    "screenshot_sources",
                    format!("entry {index} has an empty path"),
                ));
            }
        }
        Ok(())
    }

    /// Serializes a validated settings value as JSON.
    pub fn to_json(&self) -> Result<String, SettingsError> {
        self.validate()?;
        serde_json::to_string_pretty(self).map_err(|error| SettingsError::Json(error.to_string()))
    }

    /// Parses and validates a settings document.
    pub fn parse(input: &str) -> Result<Self, SettingsError> {
        parse_settings(input)
    }

    /// Parses a settings document, falling back to defaults on any error.
    #[must_use]
    pub fn load(input: &str) -> SettingsLoad {
        load_settings(input)
    }
}

/// Alias for callers that refer to the settings value without the Workbench
/// prefix.
pub type Settings = WorkbenchSettings;

/// A settings parsing or semantic-validation failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    /// The document is not valid JSON for the settings model.
    Json(String),
    /// The document declares an unsupported settings schema.
    UnsupportedSchema { found: u32, expected: u32 },
    /// A setting is outside the range the Workbench can apply.
    InvalidValue { field: &'static str, reason: String },
}

impl SettingsError {
    fn invalid_value(field: &'static str, reason: String) -> Self {
        Self::InvalidValue { field, reason }
    }

    /// Returns the affected field for a semantic error.
    #[must_use]
    pub const fn field(&self) -> Option<&'static str> {
        match self {
            Self::InvalidValue { field, .. } => Some(field),
            Self::Json(_) | Self::UnsupportedSchema { .. } => None,
        }
    }
}

impl fmt::Display for SettingsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(error) => write!(formatter, "invalid Workbench settings: {error}"),
            Self::UnsupportedSchema { found, expected } => write!(
                formatter,
                "unsupported Workbench settings schema {found}; expected {expected}"
            ),
            Self::InvalidValue { field, reason } => {
                write!(formatter, "invalid Workbench setting {field}: {reason}")
            }
        }
    }
}

impl std::error::Error for SettingsError {}

/// The result of the parse-or-default settings loader.
///
/// `error` is `Some` exactly when `settings` is the default value because the
/// input was malformed. The loader never mutates or truncates the input; the
/// I/O store uses this to leave a malformed file unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsLoad {
    /// The parsed settings, or [`WorkbenchSettings::default`] on error.
    pub settings: WorkbenchSettings,
    /// The parse error to show when defaults were used.
    pub error: Option<String>,
}

impl SettingsLoad {
    /// Returns the settings to apply.
    #[must_use]
    pub const fn settings(&self) -> &WorkbenchSettings {
        &self.settings
    }

    /// Returns the parse error, if defaults were used.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// True when malformed input caused the defaults to be selected.
    #[must_use]
    pub const fn used_defaults(&self) -> bool {
        self.error.is_some()
    }

    /// Consumes the outcome and returns the settings to apply.
    #[must_use]
    pub fn into_settings(self) -> WorkbenchSettings {
        self.settings
    }
}

/// Parses and validates one JSON settings document.
///
/// This is pure and never panics. Callers that need the settings even when the
/// document is malformed use [`load_settings`].
pub fn parse_settings(input: &str) -> Result<WorkbenchSettings, SettingsError> {
    // A serde struct also accepts a positional JSON array, so require the
    // object shape explicitly. Otherwise `[]` would silently become the
    // default settings and a malformed file would look valid.
    let value: serde_json::Value =
        serde_json::from_str(input).map_err(|error| SettingsError::Json(error.to_string()))?;
    if !value.is_object() {
        return Err(SettingsError::Json(
            "the settings document must be one JSON object".to_string(),
        ));
    }
    let settings: WorkbenchSettings =
        serde_json::from_value(value).map_err(|error| SettingsError::Json(error.to_string()))?;
    settings.validate()?;
    Ok(settings)
}

/// Loads one settings document, returning defaults and the error on malformed
/// input.
///
/// The input is only read. The stored bytes are never changed, satisfying the
/// rule that a malformed settings file stays available for inspection.
#[must_use]
pub fn load_settings(input: &str) -> SettingsLoad {
    match parse_settings(input) {
        Ok(settings) => SettingsLoad {
            settings,
            error: None,
        },
        Err(error) => SettingsLoad {
            settings: WorkbenchSettings::default(),
            error: Some(error.to_string()),
        },
    }
}

/// Alias for [`load_settings`] emphasizing the parse-or-default behavior.
#[must_use]
pub fn parse_settings_or_default(input: &str) -> SettingsLoad {
    load_settings(input)
}

/// Which state-path check rejected a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatePathCheck {
    /// The repository root is empty or unresolved.
    RepositoryRoot,
    /// The state directory is not safely beneath the repository root.
    StateDirectory,
    /// The destination is not strictly beneath the state directory.
    Containment,
    /// The destination's relative path is not a safe state path.
    RelativePath,
    /// The state directory or destination has a reparse-point ancestor below
    /// the repository root.
    ReparsePoint,
    /// The state directory or destination resolves under a `Protected_Root`.
    ProtectedRoot,
}

impl StatePathCheck {
    /// Returns a short human-readable name for the failed check.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RepositoryRoot => "repository-root validation",
            Self::StateDirectory => "state-directory validation",
            Self::Containment => "state-directory containment",
            Self::RelativePath => "relative-path validation",
            Self::ReparsePoint => "reparse-point ancestor",
            Self::ProtectedRoot => "protected-root classification",
        }
    }
}

impl fmt::Display for StatePathCheck {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A refused Workbench state write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatePathError {
    path: String,
    check: StatePathCheck,
    reason: String,
    remediation: &'static str,
}

impl StatePathError {
    fn new(
        path: impl Into<String>,
        check: StatePathCheck,
        reason: impl Into<String>,
        remediation: &'static str,
    ) -> Self {
        Self {
            path: path.into(),
            check,
            reason: reason.into(),
            remediation,
        }
    }

    /// Returns the rejected path exactly as it was supplied.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the safety check that failed.
    #[must_use]
    pub const fn check(&self) -> StatePathCheck {
        self.check
    }

    /// Returns why the check failed.
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// Returns the remediation. There is no less-restrictive fallback.
    #[must_use]
    pub const fn remediation(&self) -> &'static str {
        self.remediation
    }
}

impl fmt::Display for StatePathError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: {} failed: {}; remediation: {}",
            self.path, self.check, self.reason, self.remediation
        )
    }
}

impl std::error::Error for StatePathError {}

/// A canonical state-directory destination authorized by
/// [`StatePathPolicy`].
///
/// The constructor is private. The I/O store accepts only this wrapper, so it
/// cannot write settings or pipeline state before the path checks pass.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AuthorizedStateWrite {
    path: String,
    relative: String,
}

impl AuthorizedStateWrite {
    /// Returns the canonical destination to write.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the Workbench-state-directory-relative path with `/`
    /// separators.
    #[must_use]
    pub fn relative(&self) -> &str {
        &self.relative
    }

    /// Iterates over the relative path's components.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.relative.split('/')
    }
}

/// Pure write authorization for one canonical `Workbench_State_Directory`.
///
/// `repository_root` and `state_directory` are app-supplied canonical paths.
/// The state directory must be strictly below the repository root. Each write
/// must be strictly below the state directory. `reparse_points` is the list of
/// symlink, junction, and other reparse-point ancestors the app found; the
/// policy rejects a write when one of them is the state directory or any
/// ancestor of the state directory or destination below the repository root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatePathPolicy {
    repository_root: String,
    state_directory: String,
    protected_roots: Vec<String>,
}

impl StatePathPolicy {
    /// Builds a policy from app-supplied canonical paths.
    ///
    /// `protected_roots` contains the game, saves, backup, and metadata
    /// `backup_dir` roots. Protected name patterns are always applied.
    pub fn new(
        repository_root: &str,
        state_directory: &str,
        protected_roots: &[&str],
    ) -> Result<Self, StatePathError> {
        let repository_root = companion_path::normalize_path(repository_root);
        if repository_root.is_empty() {
            return Err(StatePathError::new(
                repository_root,
                StatePathCheck::RepositoryRoot,
                "the repository root is empty or unresolved",
                REMEDIATION_STATE,
            ));
        }

        let state_directory = companion_path::normalize_path(state_directory);
        if state_directory.is_empty() {
            return Err(StatePathError::new(
                state_directory,
                StatePathCheck::StateDirectory,
                "the Workbench_State_Directory is empty or unresolved",
                REMEDIATION_STATE,
            ));
        }
        let root_folded = fold(&repository_root);
        let state_folded = fold(&state_directory);
        if state_folded == root_folded || !is_strictly_beneath(&state_folded, &root_folded) {
            return Err(StatePathError::new(
                state_directory,
                StatePathCheck::StateDirectory,
                "the Workbench_State_Directory must be strictly beneath the repository root",
                REMEDIATION_STATE,
            ));
        }

        let protected_roots: Vec<String> = protected_roots
            .iter()
            .map(|root| companion_path::normalize_path(root))
            .filter(|root| !root.is_empty())
            .collect();

        let policy = Self {
            repository_root,
            state_directory,
            protected_roots,
        };
        if policy.is_protected(&policy.state_directory) {
            return Err(StatePathError::new(
                policy.state_directory,
                StatePathCheck::ProtectedRoot,
                "the Workbench_State_Directory resolves under a protected root",
                REMEDIATION_PROTECTED,
            ));
        }
        Ok(policy)
    }

    /// Builds the policy for the standard `<repo>/.iss/workbench` location.
    pub fn for_repository_root(
        repository_root: &str,
        protected_roots: &[&str],
    ) -> Result<Self, StatePathError> {
        let trimmed = repository_root.trim_end_matches(['/', '\\']);
        let state_directory = if trimmed.is_empty() {
            String::new()
        } else {
            format!("{trimmed}/{WORKBENCH_STATE_DIRECTORY}")
        };
        Self::new(repository_root, &state_directory, protected_roots)
    }

    /// Returns the normalized repository root.
    #[must_use]
    pub fn repository_root(&self) -> &str {
        &self.repository_root
    }

    /// Returns the normalized `Workbench_State_Directory`.
    #[must_use]
    pub fn state_directory(&self) -> &str {
        &self.state_directory
    }

    /// Authorizes the state directory itself for writes.
    ///
    /// The I/O store calls this after checking the directory's ancestors. It
    /// verifies the protected roots and the supplied reparse-point list for
    /// the state directory and its ancestors, but does not inspect a nested
    /// child path.
    pub fn authorize_directory(
        &self,
        reparse_points: &[&str],
    ) -> Result<AuthorizedStateDirectory, StatePathError> {
        self.reject_reparse_ancestors(&self.state_directory, reparse_points)?;
        if self.is_protected(&self.state_directory) {
            return Err(StatePathError::new(
                self.state_directory.clone(),
                StatePathCheck::ProtectedRoot,
                "the Workbench_State_Directory resolves under a protected root",
                REMEDIATION_PROTECTED,
            ));
        }
        Ok(AuthorizedStateDirectory {
            path: self.state_directory.clone(),
        })
    }

    /// Authorizes a canonical settings or pipeline-state destination.
    ///
    /// `reparse_points` may contain unrelated paths; only a reparse point that
    /// is the state directory, an ancestor of it, the destination, or an
    /// ancestor of the destination below the repository root rejects the
    /// write. `canonical_destination` must already be the resolved target, so
    /// a destination whose real target lies under a `Protected_Root` is
    /// classified as such here.
    pub fn authorize(
        &self,
        canonical_destination: &str,
        reparse_points: &[&str],
    ) -> Result<AuthorizedStateWrite, StatePathError> {
        let candidate = companion_path::normalize_path(canonical_destination);
        if candidate.is_empty() {
            return Err(StatePathError::new(
                canonical_destination,
                StatePathCheck::Containment,
                "the destination is empty or unresolved",
                REMEDIATION_CONTAINMENT,
            ));
        }

        let state_folded = fold(&self.state_directory);
        let candidate_folded = fold(&candidate);
        if candidate_folded == state_folded {
            return Err(StatePathError::new(
                canonical_destination,
                StatePathCheck::Containment,
                "the destination is the Workbench_State_Directory itself, not a file inside it",
                REMEDIATION_CONTAINMENT,
            ));
        }
        if !is_strictly_beneath(&candidate_folded, &state_folded) {
            return Err(StatePathError::new(
                canonical_destination,
                StatePathCheck::Containment,
                "the destination is not beneath the Workbench_State_Directory",
                REMEDIATION_CONTAINMENT,
            ));
        }

        // ASCII case folding preserves byte lengths, so the folded prefix
        // length also slices the case-preserving normalized candidate.
        let relative_start = state_folded.len() + 1;
        let relative =
            RelativeEvidencePath::parse(&candidate[relative_start..], canonical_destination)
                .map_err(|error| {
                    StatePathError::new(
                        canonical_destination,
                        StatePathCheck::RelativePath,
                        error.reason(),
                        REMEDIATION_RELATIVE,
                    )
                })?;

        self.reject_reparse_ancestors(&candidate, reparse_points)?;

        if self.is_protected(&self.state_directory) || self.is_protected(&candidate) {
            return Err(StatePathError::new(
                canonical_destination,
                StatePathCheck::ProtectedRoot,
                "the destination resolves under a protected game, saves, or backup root",
                REMEDIATION_PROTECTED,
            ));
        }

        Ok(AuthorizedStateWrite {
            path: canonical_destination.to_string(),
            relative: relative.as_str().to_string(),
        })
    }

    /// Alias for [`Self::authorize`] for settings destinations.
    pub fn authorize_settings(
        &self,
        canonical_destination: &str,
        reparse_points: &[&str],
    ) -> Result<AuthorizedStateWrite, StatePathError> {
        self.authorize(canonical_destination, reparse_points)
    }

    /// Alias for [`Self::authorize`] for not-yet-attached pipeline records.
    pub fn authorize_pipeline_record(
        &self,
        canonical_destination: &str,
        reparse_points: &[&str],
    ) -> Result<AuthorizedStateWrite, StatePathError> {
        self.authorize(canonical_destination, reparse_points)
    }

    /// Returns true when `path` is classified as a protected root.
    fn is_protected(&self, path: &str) -> bool {
        let roots: Vec<&str> = self.protected_roots.iter().map(String::as_str).collect();
        path_guard::classify(path, &roots, &COMPANION_NAME_PATTERNS) == Decision::Ask
    }

    /// Rejects reparse points at or above the state directory or destination.
    fn reject_reparse_ancestors(
        &self,
        destination: &str,
        reparse_points: &[&str],
    ) -> Result<(), StatePathError> {
        let root_folded = fold(&self.repository_root);
        let state_folded = fold(&self.state_directory);
        let destination_folded = fold(destination);

        for reparse_point in reparse_points {
            let point = companion_path::normalize_path(reparse_point);
            if point.is_empty() {
                continue;
            }
            let point_folded = fold(&point);
            // Only ancestors below the repository root are in scope. A
            // reparse point at the repository root itself is already part of
            // the canonical root the app resolved.
            if point_folded == root_folded || !is_strictly_beneath(&point_folded, &root_folded) {
                continue;
            }

            let state_ancestor =
                point_folded == state_folded || is_strictly_beneath(&state_folded, &point_folded);
            let destination_ancestor = is_strictly_beneath(&destination_folded, &point_folded);
            if state_ancestor || destination_ancestor {
                return Err(StatePathError::new(
                    *reparse_point,
                    StatePathCheck::ReparsePoint,
                    "the Workbench state path has a symbolic-link, junction, or reparse-point ancestor below the repository root",
                    REMEDIATION_REPARSE,
                ));
            }
        }
        Ok(())
    }
}

/// Alias for [`StatePathPolicy`] using the shorter state-path name.
pub type WorkbenchStatePathPolicy = StatePathPolicy;

/// A state directory authorized for use by [`StatePathPolicy`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AuthorizedStateDirectory {
    path: String,
}

impl AuthorizedStateDirectory {
    /// Returns the canonical state directory.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// Authorizes one state write without constructing a reusable policy.
///
/// This is the functional form of [`StatePathPolicy::authorize`]; it performs
/// exactly the same checks.
pub fn authorize_state_write(
    repository_root: &str,
    state_directory: &str,
    canonical_destination: &str,
    protected_roots: &[&str],
    reparse_points: &[&str],
) -> Result<AuthorizedStateWrite, StatePathError> {
    StatePathPolicy::new(repository_root, state_directory, protected_roots)?
        .authorize(canonical_destination, reparse_points)
}

/// Returns the standard repository-relative state directory for `repo_root`.
#[must_use]
pub fn workbench_state_directory(repository_root: &str) -> String {
    let trimmed = repository_root.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return WORKBENCH_STATE_DIRECTORY.to_string();
    }
    companion_path::normalize_path(&format!("{trimmed}/{WORKBENCH_STATE_DIRECTORY}"))
}

/// Lowercases ASCII for case-insensitive path comparison while preserving byte
/// length, so slicing with the folded length stays valid.
fn fold(path: &str) -> String {
    path.to_ascii_lowercase()
}

/// Returns true when folded `path` is strictly below folded `root` on a path
/// segment boundary.
fn is_strictly_beneath(path: &str, root: &str) -> bool {
    if root.is_empty() || path.len() <= root.len() {
        return false;
    }
    if root.ends_with('/') {
        path.starts_with(root)
    } else {
        path.strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO: &str = r"C:\Repos\ISS";
    const STATE: &str = r"C:\Repos\ISS\.iss\workbench";
    const SETTINGS: &str = r"C:\Repos\ISS\.iss\workbench\settings.json";

    fn policy() -> StatePathPolicy {
        StatePathPolicy::new(REPO, STATE, &[]).expect("valid state paths")
    }

    #[test]
    fn defaults_round_trip_through_json() {
        let settings = WorkbenchSettings::default();
        let json = settings.to_json().expect("serialize defaults");
        let parsed = parse_settings(&json).expect("parse defaults");
        assert_eq!(parsed, settings);
        assert_eq!(parsed.theme, Theme::Dark);
        assert_eq!(parsed.text_size_percent, 100);
        assert_eq!(parsed.spacing, Spacing::Normal);
        assert_eq!(parsed.log_viewer.placement, LogPlacement::Right);
        assert_eq!(parsed.log_viewer.size_percent, 40);
    }

    #[test]
    fn settings_round_trip_preserves_every_choice() {
        let settings = WorkbenchSettings {
            schema: SETTINGS_SCHEMA,
            theme: Theme::Light,
            text_size_percent: 150,
            spacing: Spacing::Wide,
            log_viewer: LogViewerSettings {
                placement: LogPlacement::Bottom,
                size_percent: 55,
            },
            screenshot_sources: vec![ScreenshotSourceSetting {
                path: r"D:\Captures\No Man's Sky Helper".to_string(),
                enabled: false,
                kind: ScreenshotSourceKind::UserFolder,
            }],
        };
        let json = settings.to_json().expect("serialize settings");
        assert_eq!(parse_settings(&json).expect("parse settings"), settings);
    }

    #[test]
    fn malformed_settings_fall_back_to_defaults_without_panic() {
        for input in [
            "",
            "not json at all",
            "{ \"theme\": ",
            "[]",
            r#"{"schema":2}"#,
            r#"{"text_size_percent":95}"#,
            r#"{"text_size_percent":105}"#,
            r#"{"log_viewer":{"size_percent":0}}"#,
            r#"{"unknown_setting":true}"#,
        ] {
            let loaded = load_settings(input);
            assert_eq!(loaded.settings, WorkbenchSettings::default(), "{input}");
            assert!(loaded.error.is_some(), "{input}");
            assert!(loaded.used_defaults(), "{input}");
        }
    }

    #[test]
    fn missing_fields_use_defaults_and_valid_text_sizes_are_accepted() {
        let loaded = load_settings(r#"{"theme":"light"}"#);
        assert!(!loaded.used_defaults());
        assert_eq!(loaded.settings.theme, Theme::Light);
        assert_eq!(loaded.settings.text_size_percent, 100);

        for percent in [100, 110, 150, 190, 200] {
            assert!(WorkbenchSettings::is_valid_text_size_percent(percent));
            let settings = WorkbenchSettings {
                text_size_percent: percent,
                ..WorkbenchSettings::default()
            };
            let json = settings.to_json().expect("valid text size");
            assert_eq!(parse_settings(&json).expect("round trip"), settings);
        }
        for percent in [0, 99, 101, 105, 201] {
            assert!(!WorkbenchSettings::is_valid_text_size_percent(percent));
        }
    }

    #[test]
    fn authorizes_files_inside_the_state_directory() {
        let authorized = policy()
            .authorize(SETTINGS, &[])
            .expect("settings path is inside the state directory");
        assert_eq!(authorized.path(), SETTINGS);
        assert_eq!(authorized.relative(), "settings.json");

        let pipeline = policy()
            .authorize_pipeline_record(
                r"C:\Repos\ISS\.iss\workbench\pipelines\pipeline-1.json",
                &[],
            )
            .expect("pipeline path is inside the state directory");
        assert_eq!(pipeline.relative(), "pipelines/pipeline-1.json");
        assert_eq!(
            pipeline.components().collect::<Vec<_>>(),
            ["pipelines", "pipeline-1.json"]
        );
    }

    #[test]
    fn containment_and_case_insensitive_comparisons_hold() {
        let policy = StatePathPolicy::new("c:/repos/ISS/", r"\\?\C:\Repos\ISS\.iss\workbench", &[])
            .expect("policy");
        assert!(
            policy
                .authorize(r"C:\repos\iss\.iss\WORKBENCH\settings.json", &[])
                .is_ok()
        );
        for destination in [
            STATE.to_string(),
            format!(r"{STATE}-evil\settings.json"),
            format!(r"{STATE}\..\escape\settings.json"),
            r"C:\Repos\ISS\other\settings.json".to_string(),
            String::new(),
        ] {
            let error = policy
                .authorize(&destination, &[])
                .expect_err("escape must be refused");
            assert_eq!(error.check(), StatePathCheck::Containment, "{destination}");
            assert_eq!(error.path(), destination);
        }
    }

    #[test]
    fn reparse_point_state_directory_or_ancestor_is_refused() {
        let policy = policy();
        for points in [
            vec![r"C:\Repos\ISS\.iss"],
            vec![STATE],
            vec![r"C:\Repos\ISS\.iss\workbench\pipelines"],
            vec![r"C:\Repos\other", r"C:\Repos\ISS\.iss"],
        ] {
            let error = policy
                .authorize(
                    r"C:\Repos\ISS\.iss\workbench\pipelines\pipeline-1.json",
                    &points,
                )
                .expect_err("reparse ancestor must be refused");
            assert_eq!(error.check(), StatePathCheck::ReparsePoint, "{points:?}");
        }

        // The repository root itself and unrelated reparse points do not
        // reject an otherwise confined write.
        assert!(
            policy
                .authorize(SETTINGS, &[REPO, r"D:\Other\linked", r"C:\Repos\other"])
                .is_ok()
        );
        assert!(policy.authorize_directory(&[]).is_ok());
        assert!(policy.authorize_directory(&[r"C:\Repos\ISS\.iss"]).is_err());
    }

    #[test]
    fn protected_roots_and_name_patterns_are_refused() {
        let protected_state = StatePathPolicy::new(REPO, STATE, &[REPO])
            .expect_err("a state directory under a protected root must be refused");
        assert_eq!(protected_state.check(), StatePathCheck::ProtectedRoot);

        let relocated =
            StatePathPolicy::new(r"D:\relocated", r"D:\relocated\HelloGames\workbench", &[])
                .expect_err("protected name pattern must refuse the state directory");
        assert_eq!(relocated.check(), StatePathCheck::ProtectedRoot);

        let state_under_repo = StatePathPolicy::new(
            r"D:\relocated",
            r"D:\relocated\state",
            &[r"D:\relocated\state\protected"],
        )
        .expect("policy");
        let error = state_under_repo
            .authorize(r"D:\relocated\state\protected\settings.json", &[])
            .expect_err("nested protected root must refuse");
        assert_eq!(error.check(), StatePathCheck::ProtectedRoot);
        assert!(error.remediation().contains("will not write"));
    }

    #[test]
    fn state_directory_must_be_beneath_the_repository_root() {
        for state in ["", REPO, r"C:\Elsewhere\workbench"] {
            let error = StatePathPolicy::new(REPO, state, &[])
                .expect_err("invalid state directory must be refused");
            assert!(
                matches!(
                    error.check(),
                    StatePathCheck::StateDirectory | StatePathCheck::ProtectedRoot
                ),
                "{state}: {error}"
            );
        }
        assert_eq!(
            workbench_state_directory(REPO),
            "C:/Repos/ISS/.iss/workbench"
        );
        assert!(
            StatePathPolicy::for_repository_root(REPO, &[])
                .expect("standard state directory")
                .authorize(SETTINGS, &[])
                .is_ok()
        );
    }

    #[test]
    fn errors_name_path_check_reason_and_remediation() {
        let error = policy()
            .authorize(r"C:\Repos\ISS\outside.json", &[])
            .expect_err("outside path");
        let text = error.to_string();
        assert!(text.contains(error.path()));
        assert!(text.contains(error.check().as_str()));
        assert!(text.contains(error.reason()));
        assert!(text.contains(error.remediation()));
        assert_ne!(error.remediation(), "");
    }
}
