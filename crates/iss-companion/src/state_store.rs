//! Durable Workbench settings and not-yet-attached `Pipeline_Record` storage.
//!
//! The store has two write areas, and every write is authorized before it
//! happens:
//!
//! - `<repo>/.iss/workbench/` holds `settings.json` and the `pipelines/`
//!   directory of `Pipeline_Record`s that have not yet been copied into a run.
//!   [`iss_logic::workbench_state::StatePathPolicy`] mints the authorized
//!   destination, and this module supplies the filesystem facts it cannot
//!   know: the resolved destination and the reparse-point ancestors below the
//!   repository root.
//! - A `Pipeline_Record` copy into an attached run's
//!   `companion/<run-id>/pipeline/` directory uses the existing
//!   [`SessionPaths`] boundary.
//!
//! Settings and Pipeline records are written by creating a temporary file in
//! the destination directory, flushing and syncing it, closing it, and then
//! atomically replacing the destination. The original file remains complete
//! when any earlier step fails. When a Pipeline record is copied into a run,
//! the original bytes in `.iss/workbench/` are not rewritten: a separate
//! transfer note records the session, run, copy path, and SHA-256.

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use iss_logic::companion_checklist::sha256_hex;
use iss_logic::companion_path::validate_session_id;
use iss_logic::companion_run::{PipelineRecordReference, PipelineSummary, RunRecord};
use iss_logic::workbench_pipeline::{PIPELINE_RECORD_SCHEMA, PipelineRecord};
use iss_logic::workbench_state::{
    AuthorizedStateWrite, PIPELINE_STATE_DIR, SETTINGS_FILE, StatePathError, StatePathPolicy,
    WorkbenchSettings, load_settings,
};
use serde::{Deserialize, Serialize};

use crate::run_store::{AtomicReplace, PlatformAtomicReplace, RunPaths, RunStoreError};
use crate::safety::{SafetyError, SafetyRoots, SessionPaths};

/// Directory beneath a `Run_Directory` that receives copied Pipeline evidence.
pub const RUN_PIPELINE_DIRECTORY: &str = "pipeline";
/// Directory beneath the Workbench state directory holding Attempt output for
/// Pipelines that have not been copied into a run yet.
pub const PIPELINE_OUTPUT_DIRECTORY: &str = "pipeline";
/// File name of the copied `Pipeline_Record` in the run's `pipeline/` folder.
pub const RUN_PIPELINE_RECORD_FILE: &str = "pipeline-record.json";
/// Suffix for the transfer note written beside a copied Pipeline record.
pub const TRANSFER_NOTE_SUFFIX: &str = ".transfer.json";
/// Schema version for a transfer note.
pub const TRANSFER_NOTE_SCHEMA: u32 = 1;

const MAX_TEMP_ATTEMPTS: usize = 128;

/// A failed Workbench state operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateStoreError {
    /// The repository root could not be established.
    RepositoryRoot { path: String, reason: String },
    /// The pure state-path policy refused a destination.
    StatePath(StatePathError),
    /// The destination resolves through a link or otherwise escapes the
    /// authorized state directory.
    UnsafePath { path: String, reason: String },
    /// A Pipeline id cannot be used as one safe file-name component.
    InvalidPipelineId { pipeline_id: String, reason: String },
    /// A stored Pipeline record is malformed or belongs to another id.
    InvalidPipelineRecord { path: String, reason: String },
    /// The requested Pipeline record is not present.
    MissingPipeline { path: String },
    /// Settings or Pipeline serialization failed.
    Serialize(String),
    /// The existing session write boundary refused a copy destination.
    Safety(SafetyError),
    /// The run id or run path is invalid.
    Run(RunStoreError),
    /// A filesystem operation failed.
    Io {
        action: &'static str,
        path: String,
        kind: io::ErrorKind,
        message: String,
    },
}

impl StateStoreError {
    fn io(action: &'static str, path: &Path, error: &io::Error) -> Self {
        Self::Io {
            action,
            path: path.display().to_string(),
            kind: error.kind(),
            message: error.to_string(),
        }
    }

    fn unsafe_path(path: &Path, reason: impl Into<String>) -> Self {
        Self::UnsafePath {
            path: path.display().to_string(),
            reason: reason.into(),
        }
    }
}

impl fmt::Display for StateStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RepositoryRoot { path, reason } => {
                write!(formatter, "repository root {path} is unusable: {reason}")
            }
            Self::StatePath(error) => write!(formatter, "{error}"),
            Self::UnsafePath { path, reason } => {
                write!(formatter, "{path}: unsafe Workbench state path: {reason}")
            }
            Self::InvalidPipelineId {
                pipeline_id,
                reason,
            } => {
                write!(formatter, "invalid Pipeline id {pipeline_id:?}: {reason}")
            }
            Self::InvalidPipelineRecord { path, reason } => {
                write!(formatter, "invalid Pipeline record {path}: {reason}")
            }
            Self::MissingPipeline { path } => {
                write!(formatter, "no Pipeline record exists at {path}")
            }
            Self::Serialize(error) => write!(formatter, "serialize Workbench state: {error}"),
            Self::Safety(error) => write!(formatter, "{error}"),
            Self::Run(error) => write!(formatter, "{error}"),
            Self::Io {
                action,
                path,
                message,
                ..
            } => write!(formatter, "{action} failed for {path}: {message}"),
        }
    }
}

impl std::error::Error for StateStoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::StatePath(error) => Some(error),
            Self::Safety(error) => Some(error),
            Self::Run(error) => Some(error),
            _ => None,
        }
    }
}

impl From<StatePathError> for StateStoreError {
    fn from(error: StatePathError) -> Self {
        Self::StatePath(error)
    }
}

impl From<SafetyError> for StateStoreError {
    fn from(error: SafetyError) -> Self {
        Self::Safety(error)
    }
}

impl From<RunStoreError> for StateStoreError {
    fn from(error: RunStoreError) -> Self {
        Self::Run(error)
    }
}

/// The outcome of reading `settings.json`.
///
/// A missing file yields the default settings with `existed = false`. A
/// malformed file yields the default settings and the parse error while the
/// stored bytes remain untouched, so the UI can report the problem without
/// overwriting evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsRead {
    /// The settings file path.
    pub path: PathBuf,
    /// Whether the file existed.
    pub existed: bool,
    /// The settings to apply.
    pub settings: WorkbenchSettings,
    /// The parse error when defaults were used for a malformed file.
    pub error: Option<String>,
}

impl SettingsRead {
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
}

/// A completed atomic state-file replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct StateWriteReceipt {
    /// The destination path.
    pub path: PathBuf,
    /// The temporary path used for the replacement.
    pub temp_path: PathBuf,
    /// Number of bytes written.
    pub bytes_written: u64,
    /// Lowercase hex SHA-256 of the written bytes.
    pub sha256: String,
}

/// A transfer note written beside a Pipeline record that remains in
/// `.iss/workbench/` after its copy into a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PipelineTransferNote {
    /// Transfer-note schema version.
    pub schema: u32,
    /// The Pipeline whose original record remains in the state directory.
    pub pipeline_id: String,
    /// The attached `Session_Directory` name.
    pub session_id: String,
    /// The run that received the copy.
    pub run_id: String,
    /// `Run_Directory`-relative copy path.
    pub path: String,
    /// Lowercase hex SHA-256 of the copied bytes.
    pub sha256: String,
}

/// One Attempt output file copied into a run's `pipeline/` folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineOutputCopy {
    /// File name shared by the state output directory and the run copy.
    pub name: String,
    /// Destination path in the `Run_Directory`.
    pub path: PathBuf,
    /// Lowercase hex SHA-256 of the copied bytes.
    pub sha256: String,
}

/// The result of copying one Pipeline record into a run.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct PipelineTransfer {
    /// The Pipeline id.
    pub pipeline_id: String,
    /// The Probe associated with the Pipeline.
    pub probe: String,
    /// The attached `Session_Directory` name.
    pub session_id: String,
    /// The run that received the copy.
    pub run_id: String,
    /// The unchanged original in `.iss/workbench/`.
    pub source_path: PathBuf,
    /// The copied `pipeline-record.json` in the run.
    pub copy_path: PathBuf,
    /// Attempt output files copied alongside the record.
    pub outputs: Vec<PipelineOutputCopy>,
    /// The transfer note written beside the original.
    pub transfer_note_path: PathBuf,
    /// Lowercase hex SHA-256 of both the original and copied bytes.
    pub sha256: String,
}

impl PipelineTransfer {
    /// Builds the `Run_Directory`-relative reference for `Run_Record`.
    #[must_use]
    pub fn record_reference(&self) -> PipelineRecordReference {
        PipelineRecordReference {
            path: format!("{RUN_PIPELINE_DIRECTORY}/{RUN_PIPELINE_RECORD_FILE}"),
            sha256: self.sha256.clone(),
        }
    }

    /// Records the copy path and SHA-256 in a schema-2 `Run_Record` without
    /// discarding an existing Pipeline summary.
    pub fn apply_to_run_record(&self, record: &mut RunRecord) {
        let summary = record.pipeline.get_or_insert_with(PipelineSummary::default);
        if summary.probe.is_empty() {
            summary.probe.clone_from(&self.probe);
        }
        summary.record = Some(self.record_reference());
    }
}

/// Atomic `.iss/workbench/` settings and Pipeline-record store.
///
/// Construction never creates the state directory. A write creates only the
/// authorized directory chain it needs. Reads of missing files return `None`
/// (or default settings) and leave the directory absent.
pub struct WorkbenchStateStore {
    policy: StatePathPolicy,
    repository_root: PathBuf,
    state_directory: PathBuf,
    replacer: Box<dyn AtomicReplace>,
}

impl fmt::Debug for WorkbenchStateStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WorkbenchStateStore")
            .field("state_directory", &self.state_directory)
            .finish_non_exhaustive()
    }
}

/// Short alias for callers that do not need the Workbench prefix.
pub type StateStore = WorkbenchStateStore;

impl WorkbenchStateStore {
    /// Opens the standard `<repository_root>/.iss/workbench` state store.
    ///
    /// `protected_roots` are the game, saves, backup, and metadata backup
    /// locations gathered by the app. They are used as text only. The
    /// repository root must exist; the state directory may be created by a
    /// later authorized write.
    pub fn open(repository_root: &Path, protected_roots: &[&str]) -> Result<Self, StateStoreError> {
        let repository_root =
            fs::canonicalize(repository_root).map_err(|error| StateStoreError::RepositoryRoot {
                path: repository_root.display().to_string(),
                reason: format!("cannot canonicalize the repository root: {error}"),
            })?;
        if !repository_root.is_dir() {
            return Err(StateStoreError::RepositoryRoot {
                path: repository_root.display().to_string(),
                reason: "the repository root is not a directory".to_owned(),
            });
        }

        let repository_text = path_text(&repository_root)?;
        let policy = StatePathPolicy::for_repository_root(&repository_text, protected_roots)?;
        let state_directory = repository_root.join(".iss").join("workbench");
        let store = Self {
            policy,
            repository_root,
            state_directory,
            replacer: Box::new(PlatformAtomicReplace),
        };
        store.validate_state_directory()?;
        Ok(store)
    }

    /// Opens the store using roots already collected by the Companion.
    pub fn open_with_safety_roots(
        repository_root: &Path,
        safety_roots: &SafetyRoots,
    ) -> Result<Self, StateStoreError> {
        let roots: Vec<&str> = safety_roots.roots().iter().map(String::as_str).collect();
        Self::open(repository_root, &roots)
    }

    /// Replaces the atomic-replace implementation used by tests.
    #[must_use]
    pub fn with_replacer(mut self, replacer: impl AtomicReplace + 'static) -> Self {
        self.replacer = Box::new(replacer);
        self
    }

    /// Returns the Workbench state directory.
    #[must_use]
    pub fn state_directory(&self) -> &Path {
        &self.state_directory
    }

    /// Returns the settings file path.
    #[must_use]
    pub fn settings_path(&self) -> PathBuf {
        self.state_directory.join(SETTINGS_FILE)
    }

    /// Returns the Pipeline-record directory.
    #[must_use]
    pub fn pipelines_directory(&self) -> PathBuf {
        self.state_directory.join(PIPELINE_STATE_DIR)
    }

    /// Returns the state path for one Pipeline record.
    pub fn pipeline_record_path(&self, pipeline_id: &str) -> Result<PathBuf, StateStoreError> {
        Ok(self
            .pipelines_directory()
            .join(pipeline_file_name(pipeline_id)?))
    }

    /// Returns the state directory for a Pipeline record's configured
    /// `outputs_dir`. Relative values are resolved beneath the state directory;
    /// absolute values must still pass the state write policy.
    pub fn pipeline_outputs_directory_for_record(
        &self,
        record: &PipelineRecord,
    ) -> Result<PathBuf, StateStoreError> {
        if record.outputs_dir.trim().is_empty() {
            return self.pipeline_outputs_directory(&record.pipeline_id);
        }
        let configured = PathBuf::from(&record.outputs_dir);
        let directory = if configured.is_absolute() {
            configured
        } else if configured.starts_with(".iss") {
            self.repository_root.join(configured)
        } else {
            self.state_directory.join(configured)
        };
        let authorized = self.authorize_write_path(&directory)?;
        Ok(self.path_for_authorized(&authorized))
    }

    /// Returns the state-directory-relative output directory for one Pipeline.
    ///
    /// Attempt output is stored at
    /// `.iss/workbench/pipeline/<pipeline-id>/` before the Pipeline is copied
    /// into a run. The same file names are then copied into the run's
    /// `pipeline/` folder.
    pub fn pipeline_outputs_directory(
        &self,
        pipeline_id: &str,
    ) -> Result<PathBuf, StateStoreError> {
        // Reuse the Pipeline id validation so an output directory can never
        // escape the state root through a crafted id.
        let _ = self.pipeline_record_path(pipeline_id)?;
        Ok(self
            .state_directory
            .join(PIPELINE_OUTPUT_DIRECTORY)
            .join(pipeline_id))
    }

    /// Atomically writes one Attempt output file beneath a Pipeline's
    /// configured output directory.
    pub fn write_pipeline_output_at(
        &self,
        directory: &Path,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<StateWriteReceipt, StateStoreError> {
        validate_output_file_name(file_name)?;
        self.write_state_file(&directory.join(file_name), bytes)
    }

    /// Atomically writes one Attempt output file beneath
    /// `.iss/workbench/pipeline/<pipeline-id>/`.
    pub fn write_pipeline_output(
        &self,
        pipeline_id: &str,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<StateWriteReceipt, StateStoreError> {
        validate_output_file_name(file_name)?;
        let destination = self
            .pipeline_outputs_directory(pipeline_id)?
            .join(file_name);
        self.write_state_file(&destination, bytes)
    }

    /// Reads one Attempt output file, returning `None` when it is absent.
    pub fn read_pipeline_output(
        &self,
        pipeline_id: &str,
        file_name: &str,
    ) -> Result<Option<Vec<u8>>, StateStoreError> {
        let directory = self.pipeline_outputs_directory(pipeline_id)?;
        self.read_pipeline_output_at(&directory, file_name)
    }

    /// Reads one Attempt output file from an explicit Pipeline output
    /// directory.
    pub fn read_pipeline_output_at(
        &self,
        directory: &Path,
        file_name: &str,
    ) -> Result<Option<Vec<u8>>, StateStoreError> {
        validate_output_file_name(file_name)?;
        self.read_state_file(&directory.join(file_name))
    }

    /// Lists the regular Attempt output file names for one Pipeline.
    pub fn list_pipeline_outputs(&self, pipeline_id: &str) -> Result<Vec<String>, StateStoreError> {
        let directory = self.pipeline_outputs_directory(pipeline_id)?;
        self.list_pipeline_outputs_at(&directory)
    }

    /// Lists regular Attempt output file names in an explicit Pipeline output
    /// directory.
    pub fn list_pipeline_outputs_at(
        &self,
        directory: &Path,
    ) -> Result<Vec<String>, StateStoreError> {
        let authorized = self.authorize_write_path(directory)?;
        let directory = self.path_for_authorized(&authorized);
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(StateStoreError::io(
                    "list Pipeline output",
                    &directory,
                    &error,
                ));
            }
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry
                .map_err(|error| StateStoreError::io("list Pipeline output", &directory, &error))?;
            let file_type = entry.file_type().map_err(|error| {
                StateStoreError::io("inspect Pipeline output", &entry.path(), &error)
            })?;
            if !file_type.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.contains(".tmp") {
                continue;
            }
            names.push(name.to_owned());
        }
        names.sort();
        Ok(names)
    }

    /// Returns the transfer-note path for one Pipeline record.
    pub fn pipeline_transfer_note_path(
        &self,
        pipeline_id: &str,
    ) -> Result<PathBuf, StateStoreError> {
        let mut name = pipeline_file_name(pipeline_id)?;
        name.push_str(TRANSFER_NOTE_SUFFIX);
        Ok(self.pipelines_directory().join(name))
    }

    /// Authorizes a destination through the task 12.1 state-path policy.
    ///
    /// The returned wrapper is the only value [`Self::write_authorized`]
    /// accepts. Existing reparse-point files are refused even though the pure
    /// policy cannot see them; ancestor reparse points are passed to the
    /// policy for the check and the error it names.
    pub fn authorize_write_path(
        &self,
        destination: &Path,
    ) -> Result<AuthorizedStateWrite, StateStoreError> {
        let reparse_points = self.reparse_points_below_repo(destination)?;
        let reparse_refs = as_strs(&reparse_points);
        self.policy.authorize_directory(&reparse_refs)?;

        if let Ok(metadata) = fs::symlink_metadata(destination)
            && metadata_is_reparse(&metadata)
        {
            return Err(StateStoreError::unsafe_path(
                destination,
                "the destination is a symbolic link, junction, or other reparse point",
            ));
        }

        // Check the lexical destination first: the policy can see the
        // reparse-point ancestors the app found. Checking only the canonical
        // resolution would lose that ancestry when a link points to another
        // directory inside the state root.
        let destination_text = path_text(destination)?;
        self.policy.authorize(&destination_text, &reparse_refs)?;

        let resolved = Self::resolve_destination(destination)?;
        Ok(self.policy.authorize(&resolved, &reparse_refs)?)
    }

    /// Reads `settings.json`, returning defaults when it is missing or
    /// malformed. A malformed file is left byte-for-byte untouched.
    pub fn load_settings(&self) -> Result<SettingsRead, StateStoreError> {
        let path = self.settings_path();
        let Some(bytes) = self.read_state_file(&path)? else {
            return Ok(SettingsRead {
                path,
                existed: false,
                settings: WorkbenchSettings::default(),
                error: None,
            });
        };

        let loaded = match String::from_utf8(bytes) {
            Ok(text) => load_settings(&text),
            Err(_) => iss_logic::workbench_state::SettingsLoad {
                settings: WorkbenchSettings::default(),
                error: Some("invalid Workbench settings: the file is not UTF-8".to_owned()),
            },
        };
        Ok(SettingsRead {
            path,
            existed: true,
            settings: loaded.settings,
            error: loaded.error,
        })
    }

    /// Validates and atomically writes `settings.json`.
    pub fn save_settings(
        &self,
        settings: &WorkbenchSettings,
    ) -> Result<StateWriteReceipt, StateStoreError> {
        let json = settings
            .to_json()
            .map_err(|error| StateStoreError::Serialize(error.to_string()))?;
        self.write_state_file(&self.settings_path(), json.as_bytes())
    }

    /// Loads one Pipeline record, returning `None` when it is absent.
    pub fn load_pipeline_record(
        &self,
        pipeline_id: &str,
    ) -> Result<Option<PipelineRecord>, StateStoreError> {
        let path = self.pipeline_record_path(pipeline_id)?;
        let Some(bytes) = self.read_state_file(&path)? else {
            return Ok(None);
        };
        let record = parse_pipeline_record(&path, &bytes)?;
        ensure_pipeline_identity(&path, pipeline_id, &record)?;
        Ok(Some(record))
    }

    /// Atomically writes one Pipeline record beneath `pipelines/`.
    pub fn save_pipeline_record(
        &self,
        record: &PipelineRecord,
    ) -> Result<StateWriteReceipt, StateStoreError> {
        if record.pipeline_id.is_empty() {
            return Err(StateStoreError::InvalidPipelineId {
                pipeline_id: record.pipeline_id.clone(),
                reason: "the Pipeline id is empty".to_owned(),
            });
        }
        if record.schema != PIPELINE_RECORD_SCHEMA {
            return Err(StateStoreError::InvalidPipelineRecord {
                path: self
                    .pipeline_record_path(&record.pipeline_id)?
                    .display()
                    .to_string(),
                reason: format!(
                    "unsupported Pipeline schema {}; expected {PIPELINE_RECORD_SCHEMA}",
                    record.schema
                ),
            });
        }
        let path = self.pipeline_record_path(&record.pipeline_id)?;
        let bytes = serde_json::to_vec_pretty(record)
            .map_err(|error| StateStoreError::Serialize(error.to_string()))?;
        self.write_state_file(&path, &bytes)
    }

    /// Lists the valid Pipeline records in `pipelines/`, ordered by id.
    ///
    /// Temp files, transfer notes, symlinks, and non-file entries are ignored.
    /// A malformed record is an error and is left untouched.
    pub fn list_pipeline_records(&self) -> Result<Vec<PipelineRecord>, StateStoreError> {
        let directory = self.pipelines_directory();
        let reparse_points = self.reparse_points_below_repo(&directory)?;
        self.policy.authorize_directory(&as_strs(&reparse_points))?;
        let authorized_directory = self.authorize_write_path(&directory)?;
        let directory = self.path_for_authorized(&authorized_directory);
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(StateStoreError::io(
                    "list Pipeline records",
                    &directory,
                    &error,
                ));
            }
        };

        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| {
                StateStoreError::io("list Pipeline records", &directory, &error)
            })?;
            let file_type = entry.file_type().map_err(|error| {
                StateStoreError::io("inspect Pipeline record", &entry.path(), &error)
            })?;
            if !file_type.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !Path::new(name)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                || name.ends_with(TRANSFER_NOTE_SUFFIX)
            {
                continue;
            }
            paths.push(entry.path());
        }
        paths.sort();

        let mut records = Vec::new();
        for path in paths {
            let Some(bytes) = self.read_state_file(&path)? else {
                continue;
            };
            let record = parse_pipeline_record(&path, &bytes)?;
            let expected = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default();
            ensure_pipeline_identity(&path, expected, &record)?;
            records.push(record);
        }
        Ok(records)
    }

    /// Writes arbitrary bytes only through an already authorized destination.
    ///
    /// The wrapper is re-authorized against this store, so a wrapper minted
    /// for another state directory cannot redirect the write.
    pub fn write_authorized(
        &self,
        authorized: &AuthorizedStateWrite,
        bytes: &[u8],
    ) -> Result<StateWriteReceipt, StateStoreError> {
        let requested = PathBuf::from(authorized.path());
        let reauthorized = self.authorize_write_path(&requested)?;
        self.write_state_authorized(&reauthorized, bytes)
    }

    /// Copies one Pipeline record into
    /// `<Session_Directory>/companion/<run-id>/pipeline/pipeline-record.json`.
    ///
    /// The source bytes in `.iss/workbench/` are only read. The copy is an
    /// atomic replacement, a transfer note is written beside the original,
    /// and the returned reference is ready for the schema-2 `Run_Record`.
    pub fn copy_pipeline_to_run(
        &self,
        pipeline_id: &str,
        session_paths: &SessionPaths,
        run_id: &str,
    ) -> Result<PipelineTransfer, StateStoreError> {
        let source_path = self.pipeline_record_path(pipeline_id)?;
        let bytes = self.read_state_file(&source_path)?.ok_or_else(|| {
            StateStoreError::MissingPipeline {
                path: source_path.display().to_string(),
            }
        })?;
        let record = parse_pipeline_record(&source_path, &bytes)?;
        ensure_pipeline_identity(&source_path, pipeline_id, &record)?;

        let run_paths = RunPaths::new(session_paths, run_id)?;
        let pipeline_directory = run_paths.run_dir().join(RUN_PIPELINE_DIRECTORY);
        let copy_path = pipeline_directory.join(RUN_PIPELINE_RECORD_FILE);
        let note_path = self.pipeline_transfer_note_path(pipeline_id)?;
        let note = PipelineTransferNote {
            schema: TRANSFER_NOTE_SCHEMA,
            pipeline_id: pipeline_id.to_owned(),
            session_id: session_paths.session_id().to_owned(),
            run_id: run_id.to_owned(),
            path: format!("{RUN_PIPELINE_DIRECTORY}/{RUN_PIPELINE_RECORD_FILE}"),
            sha256: sha256_hex(&bytes),
        };
        let note_bytes = serde_json::to_vec_pretty(&note)
            .map_err(|error| StateStoreError::Serialize(error.to_string()))?;

        // Authorize both destinations before creating or replacing anything.
        session_paths.authorize_run_record(&copy_path)?;
        self.authorize_write_path(&note_path)?;

        let mut ensure_run_parent = |directory: &Path| {
            let authorized = session_paths.authorize_run_record(directory)?;
            fs::create_dir_all(authorized.path()).map_err(|error| {
                StateStoreError::io("create run Pipeline directory", directory, &error)
            })?;
            session_paths.authorize_run_record(directory)?;
            Ok(())
        };
        let mut authorize_run_path = |path: &Path| {
            let authorized = session_paths.authorize_run_record(path)?;
            Ok(PathBuf::from(authorized.path()))
        };
        let copy_receipt = self.atomic_write_via(
            &copy_path,
            &bytes,
            &mut ensure_run_parent,
            &mut authorize_run_path,
        )?;

        let output_directory = self.pipeline_outputs_directory_for_record(&record)?;
        let outputs =
            self.copy_pipeline_outputs_to_run(&output_directory, &run_paths, session_paths)?;

        let _ = self.write_state_file(&note_path, &note_bytes)?;

        Ok(PipelineTransfer {
            pipeline_id: pipeline_id.to_owned(),
            probe: record.probe,
            session_id: session_paths.session_id().to_owned(),
            run_id: run_id.to_owned(),
            source_path,
            copy_path: copy_receipt.path,
            outputs,
            transfer_note_path: note_path,
            sha256: note.sha256,
        })
    }

    /// Copies a Pipeline record into a run and records the copy reference in
    /// the supplied schema-2 `Run_Record`. The caller saves that record.
    pub fn copy_pipeline_to_run_record(
        &self,
        pipeline_id: &str,
        session_paths: &SessionPaths,
        run_record: &mut RunRecord,
    ) -> Result<PipelineTransfer, StateStoreError> {
        let run_id = run_record.run_id.clone();
        let transfer = self.copy_pipeline_to_run(pipeline_id, session_paths, &run_id)?;
        transfer.apply_to_run_record(run_record);
        Ok(transfer)
    }

    /// Validates the state directory and its existing ancestors without
    /// creating anything.
    fn validate_state_directory(&self) -> Result<(), StateStoreError> {
        let reparse_points = self.reparse_points_below_repo(&self.state_directory)?;
        self.policy.authorize_directory(&as_strs(&reparse_points))?;

        if let Ok(metadata) = fs::symlink_metadata(&self.state_directory) {
            if metadata_is_reparse(&metadata) {
                return Err(StateStoreError::unsafe_path(
                    &self.state_directory,
                    "the Workbench_State_Directory is a symbolic link, junction, or other reparse point",
                ));
            }
            if !metadata.is_dir() {
                return Err(StateStoreError::unsafe_path(
                    &self.state_directory,
                    "the Workbench_State_Directory exists but is not a directory",
                ));
            }
        }
        Ok(())
    }

    /// Creates the state directory and any missing ancestors, checking every
    /// existing component for a reparse point before and after creation.
    fn ensure_state_directory(&self) -> Result<(), StateStoreError> {
        let reparse_points = self.reparse_points_below_repo(&self.state_directory)?;
        self.policy.authorize_directory(&as_strs(&reparse_points))?;
        Self::ensure_chain(&self.repository_root, &self.state_directory)?;
        self.validate_state_directory()
    }

    /// Creates a directory at or below the state directory.
    fn ensure_directory(&self, directory: &Path) -> Result<(), StateStoreError> {
        if directory == self.state_directory {
            return self.ensure_state_directory();
        }
        if !directory.starts_with(&self.state_directory) {
            return Err(StateStoreError::unsafe_path(
                directory,
                "the directory is outside the Workbench_State_Directory",
            ));
        }
        self.ensure_state_directory()?;
        Self::ensure_chain(&self.state_directory, directory)?;
        let reparse_points = self.reparse_points_below_repo(directory)?;
        self.policy.authorize_directory(&as_strs(&reparse_points))?;
        Ok(())
    }

    /// Creates each missing component from `base` to `target` without
    /// following a link.
    fn ensure_chain(base: &Path, target: &Path) -> Result<(), StateStoreError> {
        let relative = target.strip_prefix(base).map_err(|_| {
            StateStoreError::unsafe_path(target, "the directory is outside its authorized root")
        })?;
        let mut current = base.to_path_buf();
        for component in relative.components() {
            let Component::Normal(name) = component else {
                return Err(StateStoreError::unsafe_path(
                    target,
                    "the directory path contains a non-normal component",
                ));
            };
            current.push(name);
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    if metadata_is_reparse(&metadata) {
                        return Err(StateStoreError::unsafe_path(
                            &current,
                            "a state-directory ancestor is a symbolic link, junction, or other reparse point",
                        ));
                    }
                    if !metadata.is_dir() {
                        return Err(StateStoreError::unsafe_path(
                            &current,
                            "a state-directory ancestor is not a directory",
                        ));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    fs::create_dir(&current).map_err(|error| {
                        StateStoreError::io("create state directory", &current, &error)
                    })?;
                    let metadata = fs::symlink_metadata(&current).map_err(|error| {
                        StateStoreError::io("verify state directory", &current, &error)
                    })?;
                    if metadata_is_reparse(&metadata) || !metadata.is_dir() {
                        return Err(StateStoreError::unsafe_path(
                            &current,
                            "the created state-directory component is not a plain directory",
                        ));
                    }
                }
                Err(error) => {
                    return Err(StateStoreError::io(
                        "inspect state directory",
                        &current,
                        &error,
                    ));
                }
            }
        }
        Ok(())
    }

    /// Returns existing reparse points below the repository root for
    /// `target` and its ancestors.
    fn reparse_points_below_repo(&self, target: &Path) -> Result<Vec<String>, StateStoreError> {
        let mut points = Vec::new();
        for ancestor in target.ancestors() {
            if ancestor == self.repository_root {
                break;
            }
            if !ancestor.starts_with(&self.repository_root) {
                break;
            }
            match fs::symlink_metadata(ancestor) {
                Ok(metadata) if metadata_is_reparse(&metadata) => {
                    points.push(path_text(ancestor)?);
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(StateStoreError::io(
                        "inspect state reparse point",
                        ancestor,
                        &error,
                    ));
                }
            }
        }
        Ok(points)
    }

    /// Resolves the nearest existing ancestor so the pure policy classifies
    /// the real destination rather than a link's lexical path.
    fn resolve_destination(destination: &Path) -> Result<String, StateStoreError> {
        let (ancestor, tail) = nearest_existing_ancestor(destination).map_err(|error| {
            StateStoreError::io("resolve state destination", destination, &error)
        })?;
        let canonical_ancestor = fs::canonicalize(&ancestor).map_err(|error| {
            StateStoreError::io("canonicalize state destination", &ancestor, &error)
        })?;
        let resolved = if tail.as_os_str().is_empty() {
            canonical_ancestor
        } else {
            canonical_ancestor.join(tail)
        };
        path_text(&resolved)
    }

    /// Reads a state file after authorization. Missing files return `None`.
    fn read_state_file(&self, path: &Path) -> Result<Option<Vec<u8>>, StateStoreError> {
        let authorized = self.authorize_write_path(path)?;
        let path = self.path_for_authorized(&authorized);
        match fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(StateStoreError::io("read Workbench state", &path, &error)),
        }
    }

    /// Builds the real write path from the policy-validated relative path.
    fn path_for_authorized(&self, authorized: &AuthorizedStateWrite) -> PathBuf {
        let mut path = self.state_directory.clone();
        for component in authorized.components() {
            path.push(component);
        }
        path
    }

    fn write_state_file(
        &self,
        destination: &Path,
        bytes: &[u8],
    ) -> Result<StateWriteReceipt, StateStoreError> {
        let authorized = self.authorize_write_path(destination)?;
        self.write_state_authorized(&authorized, bytes)
    }

    fn write_state_authorized(
        &self,
        authorized: &AuthorizedStateWrite,
        bytes: &[u8],
    ) -> Result<StateWriteReceipt, StateStoreError> {
        let mut ensure_parent = |directory: &Path| self.ensure_directory(directory);
        let mut authorize = |path: &Path| {
            let authorized = self.authorize_write_path(path)?;
            Ok(self.path_for_authorized(&authorized))
        };
        self.atomic_write_via(
            &self.path_for_authorized(authorized),
            bytes,
            &mut ensure_parent,
            &mut authorize,
        )
    }

    /// Shared temp-file-and-replace implementation. `ensure_parent` prepares
    /// the destination directory; `authorize` returns the path that may be
    /// written after applying the appropriate state or run-directory policy.
    fn atomic_write_via(
        &self,
        destination: &Path,
        bytes: &[u8],
        mut ensure_parent: impl FnMut(&Path) -> Result<(), StateStoreError>,
        mut authorize: impl FnMut(&Path) -> Result<PathBuf, StateStoreError>,
    ) -> Result<StateWriteReceipt, StateStoreError> {
        let mut destination = authorize(destination)?;
        let mut parent = destination.parent().map(Path::to_path_buf).ok_or_else(|| {
            StateStoreError::unsafe_path(destination.as_path(), "the destination has no parent")
        })?;
        ensure_parent(&parent)?;
        destination = authorize(destination.as_path())?;
        parent = destination.parent().map(Path::to_path_buf).ok_or_else(|| {
            StateStoreError::unsafe_path(destination.as_path(), "the destination has no parent")
        })?;
        ensure_parent(&parent)?;

        let file_name = destination
            .file_name()
            .ok_or_else(|| {
                StateStoreError::unsafe_path(
                    destination.as_path(),
                    "the destination has no file name",
                )
            })?
            .to_os_string();

        let mut last_error = None;
        for attempt in 0..MAX_TEMP_ATTEMPTS {
            let temp_path = parent.join(temp_file_name(&file_name, attempt));
            match fs::symlink_metadata(&temp_path) {
                Ok(_) => continue,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(StateStoreError::io(
                        "inspect temporary state file",
                        &temp_path,
                        &error,
                    ));
                }
            }

            let temp_path = authorize(&temp_path)?;
            let mut file = match create_exclusive(&temp_path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(StateStoreError::io(
                        "create temporary state file",
                        &temp_path,
                        &error,
                    ));
                }
            };
            let temp_path = authorize(&temp_path)?;
            if let Err(error) = file.write_all(bytes) {
                last_error = Some(StateStoreError::io(
                    "write temporary state file",
                    &temp_path,
                    &error,
                ));
                break;
            }
            if let Err(error) = file.sync_all() {
                last_error = Some(StateStoreError::io(
                    "sync temporary state file",
                    &temp_path,
                    &error,
                ));
                break;
            }
            drop(file);

            let destination = authorize(destination.as_path())?;
            let temp_path = authorize(&temp_path)?;
            if let Err(error) = self.replacer.replace(&temp_path, &destination) {
                return Err(StateStoreError::io(
                    "atomically replace Workbench state",
                    &destination,
                    &error,
                ));
            }
            return Ok(StateWriteReceipt {
                path: destination,
                temp_path,
                bytes_written: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                sha256: sha256_hex(bytes),
            });
        }

        if let Some(error) = last_error {
            return Err(error);
        }
        Err(StateStoreError::Io {
            action: "create temporary state file",
            path: parent.display().to_string(),
            kind: io::ErrorKind::AlreadyExists,
            message: "no unused temporary state file name was available".to_owned(),
        })
    }

    /// Copies every regular file from a Pipeline's state output directory into
    /// the run's `pipeline/` folder. Missing output directories yield an empty
    /// list; the original bytes are only read.
    fn copy_pipeline_outputs_to_run(
        &self,
        output_directory: &Path,
        run_paths: &RunPaths,
        session_paths: &SessionPaths,
    ) -> Result<Vec<PipelineOutputCopy>, StateStoreError> {
        let authorized_directory = self.authorize_write_path(output_directory)?;
        let source_directory = self.path_for_authorized(&authorized_directory);
        let entries = match fs::read_dir(&source_directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(StateStoreError::io(
                    "list Pipeline output for copy",
                    &source_directory,
                    &error,
                ));
            }
        };

        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| {
                StateStoreError::io("list Pipeline output for copy", &source_directory, &error)
            })?;
            let file_type = entry.file_type().map_err(|error| {
                StateStoreError::io("inspect Pipeline output for copy", &entry.path(), &error)
            })?;
            if !file_type.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.contains(".tmp") {
                continue;
            }
            validate_output_file_name(name)?;
            names.push(name.to_owned());
        }
        names.sort();

        let mut copies = Vec::new();
        for name in names {
            let source = source_directory.join(&name);
            let _ = self.authorize_write_path(&source)?;
            let bytes = fs::read(&source).map_err(|error| {
                StateStoreError::io("read Pipeline output for copy", &source, &error)
            })?;
            let destination = run_paths.run_dir().join(RUN_PIPELINE_DIRECTORY).join(&name);
            let mut ensure_run_parent = |directory: &Path| {
                let authorized = session_paths.authorize_run_record(directory)?;
                fs::create_dir_all(authorized.path()).map_err(|error| {
                    StateStoreError::io("create run Pipeline directory", directory, &error)
                })?;
                session_paths.authorize_run_record(directory)?;
                Ok(())
            };
            let mut authorize_run_path = |path: &Path| {
                let authorized = session_paths.authorize_run_record(path)?;
                Ok(PathBuf::from(authorized.path()))
            };
            let receipt = self.atomic_write_via(
                &destination,
                &bytes,
                &mut ensure_run_parent,
                &mut authorize_run_path,
            )?;
            copies.push(PipelineOutputCopy {
                name,
                path: receipt.path,
                sha256: sha256_hex(&bytes),
            });
        }
        Ok(copies)
    }
}

/// Returns the `.json` file name for one Pipeline id.
fn pipeline_file_name(pipeline_id: &str) -> Result<String, StateStoreError> {
    if let Err(error) = validate_session_id(pipeline_id) {
        return Err(StateStoreError::InvalidPipelineId {
            pipeline_id: pipeline_id.to_owned(),
            reason: error.reason().to_owned(),
        });
    }
    Ok(format!("{pipeline_id}.json"))
}

/// Validates that an Attempt output name is one safe file-name component.
fn validate_output_file_name(file_name: &str) -> Result<(), StateStoreError> {
    if let Err(error) = validate_session_id(file_name) {
        return Err(StateStoreError::InvalidPipelineId {
            pipeline_id: file_name.to_owned(),
            reason: format!("invalid Pipeline output file name: {}", error.reason()),
        });
    }
    Ok(())
}

fn parse_pipeline_record(path: &Path, bytes: &[u8]) -> Result<PipelineRecord, StateStoreError> {
    let record: PipelineRecord =
        serde_json::from_slice(bytes).map_err(|error| StateStoreError::InvalidPipelineRecord {
            path: path.display().to_string(),
            reason: error.to_string(),
        })?;
    if record.schema != PIPELINE_RECORD_SCHEMA {
        return Err(StateStoreError::InvalidPipelineRecord {
            path: path.display().to_string(),
            reason: format!(
                "unsupported Pipeline schema {}; expected {PIPELINE_RECORD_SCHEMA}",
                record.schema
            ),
        });
    }
    Ok(record)
}

fn ensure_pipeline_identity(
    path: &Path,
    expected_id: &str,
    record: &PipelineRecord,
) -> Result<(), StateStoreError> {
    if record.pipeline_id != expected_id {
        return Err(StateStoreError::InvalidPipelineRecord {
            path: path.display().to_string(),
            reason: format!(
                "the record names Pipeline id {:?}, but the file requires {expected_id:?}",
                record.pipeline_id
            ),
        });
    }
    Ok(())
}

fn temp_file_name(file_name: &OsString, attempt: usize) -> OsString {
    let mut name = file_name.clone();
    if attempt == 0 {
        name.push(".tmp");
    } else {
        name.push(format!(".tmp.{attempt}"));
    }
    name
}

fn create_exclusive(path: &Path) -> io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // The temporary file stays exclusive until it is closed for replace.
        options.share_mode(0);
    }
    options.open(path)
}

fn nearest_existing_ancestor(path: &Path) -> io::Result<(PathBuf, PathBuf)> {
    let mut ancestor = path.to_path_buf();
    let mut tail: Vec<OsString> = Vec::new();

    loop {
        match fs::symlink_metadata(&ancestor) {
            Ok(_) => {
                let mut tail_path = PathBuf::new();
                for component in tail.iter().rev() {
                    tail_path.push(component);
                }
                return Ok((ancestor, tail_path));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(name) = ancestor.file_name() else {
                    return Err(error);
                };
                tail.push(name.to_os_string());
                if !ancestor.pop() {
                    return Err(error);
                }
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(windows)]
fn metadata_is_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn metadata_is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

fn path_text(path: &Path) -> Result<String, StateStoreError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| StateStoreError::unsafe_path(path, "the resolved path is not valid UTF-8"))
}

fn as_strs(values: &[String]) -> Vec<&str> {
    values.iter().map(String::as_str).collect()
}
