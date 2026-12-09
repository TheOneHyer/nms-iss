//! Durable `Run_Record` storage for the Probe session Companion.
//!
//! The store writes only beneath the authorized
//! `<Session_Directory>/companion/<run-id>/` directory. Every write is minted by
//! [`SessionPaths`]; there is no fallback write location. The atomic sequence is:
//!
//! 1. serialize the complete record;
//! 2. create `run-record.json.tmp` exclusively, write, `flush`, `sync_all`, and
//!    close it;
//! 3. replace `run-record.json` with the platform atomic replace operation
//!    (`MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` on
//!    Windows); and
//! 4. report `saved` only after the replace succeeds.
//!
//! A failure keeps the previous complete current record, reports the new
//! in-memory value as unsaved, and leaves the temporary file in place as
//! interrupted evidence. A retry uses a fresh exclusive temporary name when
//! the canonical name is already occupied, so an interrupted temp file is
//! never overwritten. Malformed current records and leftover temp files are
//! preserved in place, reported through a [`RecoveryPlan`], and never deleted.
//! A recovery record is written only after the plan is explicitly confirmed.
//!
//! Resume and deduplication use the stable `Evidence_Item` ids and
//! `Observation_Reference`s stored in the record. Screenshot import also lives
//! here: an explicit file pick or clipboard paste is validated, copied or
//! encoded into the run's `screenshots/` directory with exclusive `create_new`
//! names, and returned as `ScreenshotEvidence` plus preview-regeneration
//! inputs. Originals are opened read-only and never modified, and no import
//! path writes outside the authorized `Session_Directory`.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use iss_logic::companion_path::{self, AuthorizedRunRecord};
use iss_logic::companion_run::{
    self, Annotation, Anomaly, CrossCheckRecord, CurrentRecordSource, Gap, ObservationReference,
    RUN_RECORD_FILE, RUN_RECORD_SCHEMA, RUN_RECORD_TEMP_FILE, RecoveryError, RecoveryPlan,
    RecoveryWrite, RunRecord, RunRecordError, SaveStatus, ScreenshotEvidence, ScreenshotFailure,
    ScreenshotFormat, StepRun, TempFileState, WriteOutcome, WriteStage, WriteTransaction,
};
use iss_logic::companion_screenshot::{
    COMPANION_DIRECTORY, MAX_SCREENSHOT_NAME_ATTEMPTS, SCREENSHOT_DIRECTORY, ScreenshotAssociation,
    ScreenshotName, ScreenshotPlan, ScreenshotPlanError, ScreenshotSource,
};
use iss_logic::companion_tail::EvidenceKey as TailEvidenceKey;

use crate::platform::{ClipboardImageError, ClipboardImages, Clock, FilePicker, RgbaImage};
use crate::safety::{SafetyError, SessionPaths};

/// Maximum accepted PNG/JPEG byte length for one screenshot (25 MiB).
pub const MAX_SCREENSHOT_BYTES: u64 = 25 * 1024 * 1024;
/// Maximum accepted width or height for one screenshot (8192 pixels).
pub const MAX_SCREENSHOT_DIMENSION: u32 = 8192;

/// Maximum exclusive temporary-name attempts before a save reports failure.
const MAX_TEMP_ATTEMPTS: usize = 128;
/// Maximum leading-line prefixes considered when locating recoverable JSON.
const MAX_RECOVERY_PREFIX_LINES: usize = 128;
/// Maximum recovery-file name attempts for one timestamp.
const MAX_RECOVERY_NAME_ATTEMPTS: usize = 128;

/// UTC time supplied by an injected clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunTimestamp {
    /// Milliseconds since the Unix epoch.
    pub unix_ms: u64,
    /// RFC 3339 text with millisecond precision.
    pub text: String,
}

impl RunTimestamp {
    /// Builds a timestamp from Unix milliseconds.
    #[must_use]
    pub fn from_unix_ms(unix_ms: u64) -> Self {
        Self {
            unix_ms,
            text: format_rfc3339_ms(unix_ms),
        }
    }

    /// Builds a timestamp with caller-supplied display text.
    #[must_use]
    pub fn new(unix_ms: u64, text: impl Into<String>) -> Self {
        Self {
            unix_ms,
            text: text.into(),
        }
    }

    /// Run-id stamp: `yyyyMMddTHHmmss.fffZ`.
    #[must_use]
    pub fn id_stamp(&self) -> String {
        let parts = utc_parts(self.unix_ms);
        format!(
            "{:04}{:02}{:02}T{:02}{:02}{:02}.{:03}Z",
            parts.year,
            parts.month,
            parts.day,
            parts.hour,
            parts.minute,
            parts.second,
            parts.millis
        )
    }

    /// Recovery-file stamp: `yyyyMMddTHHmmssZ`.
    #[must_use]
    pub fn recovery_stamp(&self) -> String {
        let parts = utc_parts(self.unix_ms);
        format!(
            "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
            parts.year, parts.month, parts.day, parts.hour, parts.minute, parts.second
        )
    }
}

/// Clock used for run ids, recovery names, and save receipts.
pub trait RunClock {
    /// Returns the current UTC time.
    fn now(&self) -> RunTimestamp;
}

impl<F> RunClock for F
where
    F: Fn() -> RunTimestamp,
{
    fn now(&self) -> RunTimestamp {
        self()
    }
}

/// System UTC clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemRunClock;

impl RunClock for SystemRunClock {
    fn now(&self) -> RunTimestamp {
        let unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| {
                u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
            });
        RunTimestamp::from_unix_ms(unix_ms)
    }
}

/// Generates run ids of the form `yyyyMMddTHHmmss.fffZ-<pid>-<counter>`.
///
/// The timestamp comes from the injected clock, the process id separates
/// concurrent Companion processes, and the counter separates runs in one
/// process. The resulting id is one safe path component beneath
/// `<Session_Directory>/companion/`.
#[derive(Debug, Clone)]
pub struct RunIdGenerator<C = SystemRunClock> {
    clock: C,
    process_id: u32,
    next_counter: u64,
}

impl<C> RunIdGenerator<C>
where
    C: RunClock,
{
    /// Creates a generator for this process with counter zero.
    #[must_use]
    pub fn new(clock: C) -> Self {
        Self {
            clock,
            process_id: std::process::id(),
            next_counter: 0,
        }
    }

    /// Creates a deterministic generator with an explicit process id/counter.
    #[must_use]
    pub const fn with_parts(clock: C, process_id: u32, next_counter: u64) -> Self {
        Self {
            clock,
            process_id,
            next_counter,
        }
    }

    /// Returns the next run id and advances the counter.
    pub fn next_id(&mut self) -> String {
        let id = generate_run_id(&self.clock, self.process_id, self.next_counter);
        self.next_counter = self.next_counter.saturating_add(1);
        id
    }

    /// Returns the next run id and its authorized paths.
    pub fn next_paths(&mut self, paths: &SessionPaths) -> Result<RunPaths, RunStoreError> {
        RunPaths::new(paths, self.next_id())
    }

    /// Returns the next run id whose run directory does not exist yet.
    pub fn next_unused_paths(&mut self, paths: &SessionPaths) -> Result<RunPaths, RunStoreError> {
        for _ in 0..MAX_TEMP_ATTEMPTS {
            let candidate = self.next_paths(paths)?;
            match fs::symlink_metadata(candidate.run_dir()) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(candidate),
                Ok(_) => {}
                Err(error) => {
                    return Err(RunStoreError::from_io(
                        "inspect run directory",
                        candidate.run_dir(),
                        &error,
                    ));
                }
            }
        }
        Err(RunStoreError::Io {
            action: "generate run id".to_owned(),
            path: paths.session_id().to_owned(),
            kind: io::ErrorKind::AlreadyExists,
            message: "no unused run id was available".to_owned(),
        })
    }

    /// Consumes the generator and creates a store with the next run id.
    pub fn create_store(
        mut self,
        paths: SessionPaths,
        io_layer: impl RunStoreIo + 'static,
    ) -> Result<RunStore, RunStoreError>
    where
        C: 'static,
    {
        let run_id = self.next_id();
        RunStore::with_sources(paths, run_id, self.clock, io_layer)
    }
}

impl RunIdGenerator<SystemRunClock> {
    /// Creates a generator backed by the system UTC clock.
    #[must_use]
    pub fn system() -> Self {
        Self::new(SystemRunClock)
    }
}

/// Generates one run id from `clock`, `process_id`, and `counter`.
#[must_use]
pub fn generate_run_id(clock: &dyn RunClock, process_id: u32, counter: u64) -> String {
    let now = clock.now();
    format!("{}-{process_id}-{counter}", now.id_stamp())
}

/// Authorized paths for one run directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunPaths {
    run_id: String,
    run_dir: PathBuf,
}

impl RunPaths {
    /// Builds run paths beneath `<Session_Directory>/companion/<run-id>/`.
    ///
    /// The run id is validated as one safe component and the record
    /// destination is authorized by `paths` before any path is returned.
    pub fn new(paths: &SessionPaths, run_id: impl Into<String>) -> Result<Self, RunStoreError> {
        let run_id = run_id.into();
        validate_run_id(&run_id)?;
        let candidate = paths
            .session_dir()
            .join("companion")
            .join(&run_id)
            .join(RUN_RECORD_FILE);
        let authorized = paths.authorize_run_record(&candidate)?;
        let record_path = PathBuf::from(authorized.path());
        let run_dir = record_path.parent().map(Path::to_path_buf).ok_or_else(|| {
            RunStoreError::InvalidRunId {
                run_id: run_id.clone(),
                reason: "the authorized record path has no run directory".to_owned(),
            }
        })?;
        Ok(Self { run_id, run_dir })
    }

    /// Returns the run id.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Returns the run directory.
    #[must_use]
    pub fn run_dir(&self) -> &Path {
        &self.run_dir
    }

    /// Returns the current `run-record.json` path.
    #[must_use]
    pub fn record_path(&self) -> PathBuf {
        self.run_dir.join(RUN_RECORD_FILE)
    }

    /// Returns the canonical `run-record.json.tmp` path.
    #[must_use]
    pub fn temp_path(&self) -> PathBuf {
        self.run_dir.join(RUN_RECORD_TEMP_FILE)
    }

    /// Session_Directory-relative `run-record.json` path.
    #[must_use]
    pub fn relative_record(&self) -> String {
        format!("companion/{}/{RUN_RECORD_FILE}", self.run_id)
    }

    /// Session_Directory-relative canonical temp path.
    #[must_use]
    pub fn relative_temp(&self) -> String {
        format!("companion/{}/{RUN_RECORD_TEMP_FILE}", self.run_id)
    }

    /// Session_Directory-relative path for a file in this run directory.
    #[must_use]
    pub fn relative_file(&self, file_name: &str) -> String {
        format!("companion/{}/{file_name}", self.run_id)
    }

    /// Session_Directory-relative path for a recovery file name.
    #[must_use]
    pub fn relative_recovery(&self, file_name: &str) -> String {
        self.relative_file(file_name)
    }
}

/// An error that prevents or fails a durable `Run_Record` operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStoreError {
    /// The run id is not one safe path component.
    InvalidRunId { run_id: String, reason: String },
    /// The write-safety boundary refused the destination.
    Safety(SafetyError),
    /// A filesystem operation failed.
    Io {
        action: String,
        path: String,
        kind: io::ErrorKind,
        message: String,
    },
    /// Serializing the complete record failed.
    Serialize(String),
    /// The record is not a valid `Run_Record` for this store.
    InvalidRecord(RunRecordError),
    /// A durable reference would not stay Session_Directory-relative.
    InvalidReference { field: String, reason: String },
    /// The record identity disagrees with the attached session/run.
    Identity {
        field: &'static str,
        expected: String,
        found: String,
    },
    /// Recovery was requested without confirmation or with no artifacts.
    Recovery(RecoveryError),
    /// The current record is damaged and must be recovered before saving.
    RecoveryRequired { path: String },
    /// No current `Run_Record` exists to resume.
    NoRunRecord,
    /// No complete record can be recovered from the damaged artifacts.
    NoRecoverableRecord,
}

impl RunStoreError {
    fn from_io(action: &'static str, path: &Path, error: &io::Error) -> Self {
        Self::Io {
            action: action.to_owned(),
            path: path.display().to_string(),
            kind: error.kind(),
            message: error.to_string(),
        }
    }

    fn recovery_required(path: &Path) -> Self {
        Self::RecoveryRequired {
            path: path.display().to_string(),
        }
    }
}

impl fmt::Display for RunStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRunId { run_id, reason } => {
                write!(formatter, "invalid run id {run_id:?}: {reason}")
            }
            Self::Safety(error) => write!(formatter, "{error}"),
            Self::Io {
                action,
                path,
                message,
                ..
            } => write!(formatter, "{action} failed for {path}: {message}"),
            Self::Serialize(error) => write!(formatter, "serialize `Run_Record`: {error}"),
            Self::InvalidRecord(error) => write!(formatter, "{error}"),
            Self::InvalidReference { field, reason } => {
                write!(formatter, "invalid `{field}` reference: {reason}")
            }
            Self::Identity {
                field,
                expected,
                found,
            } => write!(
                formatter,
                "`{field}` is {found:?}, but this store requires {expected:?}; evidence is not merged"
            ),
            Self::Recovery(error) => write!(formatter, "{error}"),
            Self::RecoveryRequired { path } => write!(
                formatter,
                "the current `Run_Record` at {path} is damaged; preserve it and confirm recovery before saving"
            ),
            Self::NoRunRecord => formatter.write_str("no `Run_Record` exists to resume"),
            Self::NoRecoverableRecord => formatter
                .write_str("no complete `Run_Record` can be recovered from the damaged files"),
        }
    }
}

impl std::error::Error for RunStoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Safety(error) => Some(error),
            Self::InvalidRecord(error) => Some(error),
            Self::Recovery(error) => Some(error),
            _ => None,
        }
    }
}

impl From<SafetyError> for RunStoreError {
    fn from(error: SafetyError) -> Self {
        Self::Safety(error)
    }
}

impl From<RecoveryError> for RunStoreError {
    fn from(error: RecoveryError) -> Self {
        Self::Recovery(error)
    }
}

/// Writes a temporary file before the atomic replace.
pub trait TempFileWriter: Write {
    /// Flushes the file data and metadata to durable storage.
    fn sync_all(&mut self) -> io::Result<()>;

    /// Closes the temporary file before the atomic replace.
    ///
    /// The default closes by dropping the writer. Implementations can report a
    /// close failure so callers can distinguish it from flush/sync failure.
    fn close(self: Box<Self>) -> io::Result<()> {
        Ok(())
    }
}

impl TempFileWriter for fs::File {
    fn sync_all(&mut self) -> io::Result<()> {
        fs::File::sync_all(self)
    }
}

/// Filesystem operations used by the store.
///
/// Injecting this trait lets tests fail at the create, write, flush/sync, read,
/// or replace boundary without touching protected paths.
pub trait RunStoreIo {
    /// Creates a directory and any missing parents.
    fn create_dir_all(&self, path: &Path) -> io::Result<()>;

    /// Reads a file.
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;

    /// Creates a new file exclusively for writing.
    fn create_exclusive(&self, path: &Path) -> io::Result<Box<dyn TempFileWriter>>;

    /// Serializes the complete record before any temporary file is created.
    ///
    /// The default uses the real `Run_Record` serializer. Tests can override it
    /// to inject a serialization failure without relying on an invalid model.
    fn serialize_record(&self, record: &RunRecord) -> Result<Vec<u8>, String> {
        record
            .to_json()
            .map(String::into_bytes)
            .map_err(|error| error.to_string())
    }

    /// Atomically replaces `destination` with `source`.
    fn replace(&self, source: &Path, destination: &Path) -> io::Result<()>;
}

/// Platform atomic replace with write-through semantics.
pub trait AtomicReplace {
    /// Atomically replaces `destination` with `source`.
    fn replace(&self, source: &Path, destination: &Path) -> io::Result<()>;
}

impl<F> AtomicReplace for F
where
    F: Fn(&Path, &Path) -> io::Result<()>,
{
    fn replace(&self, source: &Path, destination: &Path) -> io::Result<()> {
        self(source, destination)
    }
}

/// `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` on
/// Windows; an atomic `rename` on other platforms.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlatformAtomicReplace;

impl AtomicReplace for PlatformAtomicReplace {
    fn replace(&self, source: &Path, destination: &Path) -> io::Result<()> {
        replace_file(source, destination)
    }
}

/// Default filesystem implementation used by the Companion.
pub struct FsRunStoreIo {
    replacer: Box<dyn AtomicReplace>,
}

impl FsRunStoreIo {
    /// Creates filesystem I/O with an injected atomic-replace implementation.
    #[must_use]
    pub fn new(replacer: impl AtomicReplace + 'static) -> Self {
        Self {
            replacer: Box::new(replacer),
        }
    }
}

impl Default for FsRunStoreIo {
    fn default() -> Self {
        Self::new(PlatformAtomicReplace)
    }
}

impl fmt::Debug for FsRunStoreIo {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("FsRunStoreIo")
    }
}

impl RunStoreIo for FsRunStoreIo {
    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to follow a symbolic link while reading a Run_Record",
            )),
            Ok(_) => fs::read(path),
            Err(error) => Err(error),
        }
    }

    fn create_exclusive(&self, path: &Path) -> io::Result<Box<dyn TempFileWriter>> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // No sharing: the temporary file is exclusive until it is closed.
            options.share_mode(0);
        }
        Ok(Box::new(options.open(path)?))
    }

    fn replace(&self, source: &Path, destination: &Path) -> io::Result<()> {
        self.replacer.replace(source, destination)
    }
}

/// A malformed or unreadable current record.
#[derive(Debug, Clone, PartialEq)]
pub struct DamagedRecord {
    /// Absolute path of the damaged current record.
    pub path: PathBuf,
    /// Why the record cannot be read.
    pub error: RunRecordError,
    /// A complete leading line range recovered from the damaged bytes.
    pub recoverable_range: Option<companion_run::RecoverableRange>,
    /// The complete record recovered from that leading range.
    pub recoverable_record: Option<RunRecord>,
}

/// The current `run-record.json` state.
#[derive(Debug, Clone, PartialEq)]
pub enum CurrentRecord {
    /// No current record exists.
    Missing,
    /// The current record parsed successfully.
    Valid(RunRecord),
    /// The current record exists but is malformed or unsupported.
    Malformed(DamagedRecord),
    /// The current record could not be read.
    Unreadable { path: PathBuf, error: String },
}

/// The inspected state of one interrupted temp file.
#[derive(Debug, Clone, PartialEq)]
pub enum TempInspection {
    /// The temp file contains a complete record.
    Valid(RunRecord),
    /// The temp file contains a partial or malformed record.
    Malformed {
        error: RunRecordError,
        recoverable_range: Option<companion_run::RecoverableRange>,
        recoverable_record: Option<RunRecord>,
    },
    /// The temp file could not be read.
    Unreadable { error: String },
}

/// One leftover temp file and its recovery state.
#[derive(Debug, Clone, PartialEq)]
pub struct TempArtifact {
    /// Absolute path.
    pub path: PathBuf,
    /// Session_Directory-relative path.
    pub relative_path: String,
    /// Inspection result.
    pub inspection: TempInspection,
    /// A complete line range recoverable from this temp file, when available.
    pub recoverable_range: Option<companion_run::RecoverableRange>,
}

impl TempArtifact {
    /// Returns the temp file's recoverable range, when it has one.
    #[must_use]
    pub const fn recoverable_range(&self) -> Option<&companion_run::RecoverableRange> {
        self.recoverable_range.as_ref()
    }
}

/// The result of inspecting the run directory before a write or resume.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadOutcome {
    /// Current `run-record.json` state.
    pub current: CurrentRecord,
    /// Leftover `run-record.json.tmp*` files, in deterministic name order.
    pub temp_files: Vec<TempArtifact>,
    /// Preservation plan. A recovery record requires explicit confirmation.
    pub recovery_plan: RecoveryPlan,
}

impl LoadOutcome {
    /// Returns the valid current record.
    #[must_use]
    pub const fn record(&self) -> Option<&RunRecord> {
        match &self.current {
            CurrentRecord::Valid(record) => Some(record),
            _ => None,
        }
    }

    /// True when any damaged or interrupted artifact exists.
    #[must_use]
    pub fn has_damage(&self) -> bool {
        !matches!(
            self.current,
            CurrentRecord::Missing | CurrentRecord::Valid(_)
        ) || !self.temp_files.is_empty()
    }

    /// Returns a complete record recovered from a damaged current prefix or a
    /// complete interrupted temp file. It is never used without confirmation.
    #[must_use]
    pub fn recoverable_record(&self) -> Option<RunRecord> {
        if let CurrentRecord::Malformed(damaged) = &self.current
            && let Some(record) = &damaged.recoverable_record
        {
            return Some(record.clone());
        }
        self.temp_files
            .iter()
            .find_map(|temp| match &temp.inspection {
                TempInspection::Valid(record) => Some(record.clone()),
                TempInspection::Malformed {
                    recoverable_record, ..
                } => recoverable_record.clone(),
                TempInspection::Unreadable { .. } => None,
            })
    }
}

/// A save attempt. `unsaved` means the old complete record is still current
/// and `in_memory` must be retried.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct SaveOutcome {
    /// Pure old/new transaction outcome.
    pub write: WriteOutcome,
    /// The failure that prevented the new value from becoming durable.
    pub error: Option<RunStoreError>,
    /// The temp path used (or attempted) for this save.
    pub temp_path: Option<PathBuf>,
    /// Save time reported only after a successful replace.
    pub saved_at: Option<String>,
    /// Preservation plan when damaged artifacts were present.
    pub recovery_plan: Option<RecoveryPlan>,
}

impl SaveOutcome {
    /// True only when the atomic replace succeeded.
    #[must_use]
    pub const fn is_saved(&self) -> bool {
        self.write.is_saved()
    }

    /// True when the latest change is not durable.
    #[must_use]
    pub const fn is_unsaved(&self) -> bool {
        self.write.is_unsaved()
    }

    /// The user-visible save status.
    #[must_use]
    pub const fn status(&self) -> SaveStatus {
        self.write.save_status
    }

    /// The stage that failed, when the failure occurred inside the write
    /// sequence.
    #[must_use]
    pub const fn failed_stage(&self) -> Option<WriteStage> {
        self.write.failed_stage
    }

    /// The complete record still current on disk, when it was a valid record.
    #[must_use]
    pub const fn current_record(&self) -> Option<&RunRecord> {
        self.write.current_record()
    }

    /// The complete in-memory value to retry after a failure.
    #[must_use]
    pub const fn in_memory(&self) -> &RunRecord {
        self.write.in_memory()
    }

    /// The temp-file state after the attempt.
    #[must_use]
    pub const fn temp_file(&self) -> TempFileState {
        self.write.temp_file
    }

    /// The failure reason, if any.
    #[must_use]
    pub const fn unsaved_reason(&self) -> Option<&RunStoreError> {
        self.error.as_ref()
    }
}

/// A confirmed recovery-record write.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct RecoveryOutcome {
    /// Absolute path of the recovery record.
    pub recovery_path: PathBuf,
    /// Session_Directory-relative recovery record path.
    pub recovery_relative: String,
    /// Damaged artifacts left untouched.
    pub preserved_files: Vec<companion_run::PreservedFile>,
    /// Pure old/new transaction outcome for the recovery record.
    pub write: WriteOutcome,
    /// The failure that prevented the recovery record from becoming durable.
    pub error: Option<RunStoreError>,
    /// The temp path used (or attempted) for the recovery write.
    pub temp_path: Option<PathBuf>,
    /// Save time reported only after a successful replace.
    pub saved_at: Option<String>,
}

impl RecoveryOutcome {
    /// True only when the recovery record was written atomically.
    #[must_use]
    pub const fn is_saved(&self) -> bool {
        self.write.is_saved()
    }

    /// True when the recovery record is not durable.
    #[must_use]
    pub const fn is_unsaved(&self) -> bool {
        self.write.is_unsaved()
    }

    /// The complete in-memory recovery record.
    #[must_use]
    pub const fn in_memory(&self) -> &RunRecord {
        self.write.in_memory()
    }
}

/// Resume state after loading and deduplicating a current record.
#[derive(Debug, Clone, PartialEq)]
pub struct ResumeOutcome {
    /// The current record, with duplicate evidence removed in memory only.
    pub record: RunRecord,
    /// What duplicate evidence was removed.
    pub dedupe: DedupeReport,
}

/// Duplicate-evidence removal counts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DedupeReport {
    /// Duplicate step ids merged into the first step.
    pub duplicate_steps: Vec<String>,
    /// Annotations removed by stable id or `Observation_Reference`.
    pub removed_annotations: usize,
    /// Screenshots removed by stable id or relative path.
    pub removed_screenshots: usize,
    /// `Cross_Check`s removed by stable id or prompt id.
    pub removed_cross_checks: usize,
    /// Anomalies removed by stable id.
    pub removed_anomalies: usize,
    /// Gaps removed by stable id.
    pub removed_gaps: usize,
}

impl DedupeReport {
    /// True when no duplicate evidence was found.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.duplicate_steps.is_empty()
            && self.removed_annotations == 0
            && self.removed_screenshots == 0
            && self.removed_cross_checks == 0
            && self.removed_anomalies == 0
            && self.removed_gaps == 0
    }

    /// Total duplicate items removed.
    #[must_use]
    pub fn total_removed(&self) -> usize {
        self.duplicate_steps.len()
            + self.removed_annotations
            + self.removed_screenshots
            + self.removed_cross_checks
            + self.removed_anomalies
            + self.removed_gaps
    }
}

/// Added/duplicate counts for one evidence category during a resume merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MergeCounts {
    /// Items added to the target record.
    pub added: usize,
    /// Items already present by stable id or `Observation_Reference`.
    pub duplicates: usize,
}

/// Resume-merge counts by evidence category.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResumeMergeReport {
    pub fields: MergeCounts,
    pub annotations: MergeCounts,
    pub screenshots: MergeCounts,
    pub cross_checks: MergeCounts,
    pub anomalies: MergeCounts,
    pub gaps: MergeCounts,
    pub added_steps: usize,
}

/// Durable `Run_Record` store for one `<session>/companion/<run-id>/`.
pub struct RunStore {
    paths: SessionPaths,
    run_paths: RunPaths,
    clock: Box<dyn RunClock>,
    io: Box<dyn RunStoreIo>,
    counter: AtomicU64,
    screenshot_counter: AtomicU64,
}

impl fmt::Debug for RunStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RunStore")
            .field("run_id", &self.run_paths.run_id)
            .field("run_dir", &self.run_paths.run_dir)
            .finish_non_exhaustive()
    }
}

/// Inputs needed to regenerate a saved screenshot preview from its durable
/// evidence file. Pixel data is intentionally not stored in the `Run_Record`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenshotPreview {
    /// `Session_Directory`-relative saved image path.
    pub relative_path: String,
    /// Validated saved image format.
    pub format: ScreenshotFormat,
    /// Decoded width in pixels.
    pub width: u32,
    /// Decoded height in pixels.
    pub height: u32,
    /// Saved byte length.
    pub byte_length: u64,
}

/// Decoded, downscaled pixels for an egui screenshot preview.
///
/// The durable evidence remains the original saved file. Preview pixels are
/// regenerated on demand through the same `SessionPaths` authorization used
/// for writes and are never stored in the `Run_Record`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenshotPreviewPixels {
    /// `Session_Directory`-relative saved image path.
    pub relative_path: String,
    /// Original decoded image width.
    pub source_width: u32,
    /// Original decoded image height.
    pub source_height: u32,
    /// Preview width after aspect-preserving downscaling.
    pub width: u32,
    /// Preview height after aspect-preserving downscaling.
    pub height: u32,
    /// RGBA8 preview pixels, row-major.
    pub rgba: Vec<u8>,
}

/// Why a saved screenshot could not be rendered as a preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenshotPreviewError {
    /// The durable reference is not a safe run screenshot path.
    InvalidReference { path: String, reason: String },
    /// The write-safety boundary rejected the read path.
    Safety(SafetyError),
    /// The saved evidence could not be read.
    Read {
        path: String,
        kind: io::ErrorKind,
        message: String,
    },
    /// The saved evidence could no longer be decoded.
    Decode {
        path: String,
        format: String,
        message: String,
    },
}

impl fmt::Display for ScreenshotPreviewError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidReference { path, reason } => {
                write!(
                    formatter,
                    "invalid screenshot preview reference {path}: {reason}"
                )
            }
            Self::Safety(error) => write!(formatter, "{error}"),
            Self::Read { path, message, .. } => {
                write!(formatter, "cannot read saved screenshot {path}: {message}")
            }
            Self::Decode { path, message, .. } => {
                write!(
                    formatter,
                    "cannot decode saved screenshot {path}: {message}"
                )
            }
        }
    }
}

impl std::error::Error for ScreenshotPreviewError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Safety(error) => Some(error),
            _ => None,
        }
    }
}

/// A successfully imported screenshot and its durable evidence.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedScreenshot {
    /// Evidence to add to the associated checklist step.
    pub evidence: ScreenshotEvidence,
    /// Preview dimensions and location; pixels are regenerated from the file.
    pub preview: ScreenshotPreview,
    /// Checklist step and existing observation the image explains.
    pub association: ScreenshotAssociation,
    /// Explicit file or clipboard source.
    pub source: ScreenshotSource,
    /// Authorized absolute destination inside the `Session_Directory`.
    pub destination: PathBuf,
    /// Collision-resistant name used for the destination.
    pub name: ScreenshotName,
}

impl SavedScreenshot {
    /// Associated checklist step id.
    #[must_use]
    pub fn step_id(&self) -> &str {
        self.association.step_id()
    }

    /// Associated Marker or `Probe_Snapshot` reference.
    #[must_use]
    pub const fn reference(&self) -> &ObservationReference {
        self.association.reference()
    }

    /// Adds the evidence to `record` once, without duplicating a successful
    /// import on retry or resume.
    pub fn add_to(&self, record: &mut RunRecord) -> bool {
        let step = record.ensure_step(self.association.step_id());
        if step.screenshots.iter().any(|existing| {
            existing.id == self.evidence.id || existing.relative_path == self.evidence.relative_path
        }) {
            return false;
        }
        step.add_screenshot(self.evidence.clone());
        true
    }
}

/// A failed screenshot import. No `Evidence_Item` or successful reference is
/// created; the failure remains available for the step's evidence-gap summary.
#[derive(Debug, Clone, PartialEq)]
pub struct FailedScreenshot {
    /// Failure record to retain for the evidence-gap summary.
    pub failure: ScreenshotFailure,
    /// Why the import failed.
    pub error: ScreenshotImportError,
    /// Checklist step and existing observation the user intended to explain.
    pub association: ScreenshotAssociation,
    /// Explicit source when it could be established.
    pub source: Option<ScreenshotSource>,
    /// Selected source file, if any. Retry must not modify it.
    pub source_path: Option<PathBuf>,
}

impl FailedScreenshot {
    /// Records the failure on `record` once. It never adds a screenshot.
    pub fn add_to(&self, record: &mut RunRecord) -> bool {
        let step = record.ensure_step(self.association.step_id());
        if step
            .screenshot_failures
            .iter()
            .any(|existing| existing.id == self.failure.id)
        {
            return false;
        }
        step.add_screenshot_failure(self.failure.clone());
        true
    }
}

/// Result of an explicit screenshot import.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub enum ScreenshotImportOutcome {
    /// The image was validated and saved beneath the `Session_Directory`.
    Saved(Box<SavedScreenshot>),
    /// No successful screenshot reference was created.
    Failed(Box<FailedScreenshot>),
}

impl ScreenshotImportOutcome {
    /// True only when the image was saved.
    #[must_use]
    pub const fn is_saved(&self) -> bool {
        matches!(self, Self::Saved(_))
    }

    /// True when no successful screenshot was created.
    #[must_use]
    pub const fn is_failed(&self) -> bool {
        matches!(self, Self::Failed(_))
    }

    /// Returns successful evidence.
    #[must_use]
    pub const fn evidence(&self) -> Option<&ScreenshotEvidence> {
        match self {
            Self::Saved(saved) => Some(&saved.evidence),
            Self::Failed(_) => None,
        }
    }

    /// Returns the failure record.
    #[must_use]
    pub const fn failure(&self) -> Option<&ScreenshotFailure> {
        match self {
            Self::Saved(_) => None,
            Self::Failed(failed) => Some(&failed.failure),
        }
    }

    /// Returns the failure cause.
    #[must_use]
    pub const fn error(&self) -> Option<&ScreenshotImportError> {
        match self {
            Self::Saved(_) => None,
            Self::Failed(failed) => Some(&failed.error),
        }
    }

    /// Adds successful evidence or a failure to the associated step without
    /// duplicating it. Returns true when the record changed.
    pub fn add_to(&self, record: &mut RunRecord) -> bool {
        match self {
            Self::Saved(saved) => saved.add_to(record),
            Self::Failed(failed) => failed.add_to(record),
        }
    }
}

/// Why an explicit screenshot import did not produce an `Evidence_Item`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenshotImportError {
    /// The selected source has no usable file name.
    InvalidSource { path: String, reason: String },
    /// Reading the explicitly selected source failed.
    SourceRead {
        path: String,
        kind: io::ErrorKind,
        message: String,
    },
    /// The source or encoded image exceeded 25 MiB.
    ByteLengthExceeded { actual: u64, max: u64 },
    /// The decoded container is not PNG or JPEG.
    UnsupportedFormat { detected: String },
    /// The decoded dimensions exceed 8192x8192.
    DimensionsTooLarge {
        width: Option<u32>,
        height: Option<u32>,
        max: u32,
    },
    /// The image decoder rejected the bytes.
    Decode { format: String, message: String },
    /// The clipboard image was unavailable or malformed.
    Clipboard(ClipboardImageError),
    /// Encoding clipboard RGBA as PNG failed.
    Encode(String),
    /// Building the collision-resistant plan failed.
    Plan(ScreenshotPlanError),
    /// The write-safety boundary refused the destination.
    Safety(SafetyError),
    /// A destination write failed.
    Io {
        action: String,
        path: String,
        kind: io::ErrorKind,
        message: String,
    },
    /// Every exclusive destination name was already occupied.
    NameAttemptsExhausted { attempts: u64, directory: String },
}

impl ScreenshotImportError {
    /// Stable, machine-readable error label.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidSource { .. } => "invalid-source",
            Self::SourceRead { .. } => "source-read",
            Self::ByteLengthExceeded { .. } => "byte-length",
            Self::UnsupportedFormat { .. } => "unsupported-format",
            Self::DimensionsTooLarge { .. } => "dimensions",
            Self::Decode { .. } => "decode",
            Self::Clipboard(_) => "clipboard",
            Self::Encode(_) => "encode",
            Self::Plan(_) => "plan",
            Self::Safety(_) => "safety",
            Self::Io { .. } => "io",
            Self::NameAttemptsExhausted { .. } => "name-attempts-exhausted",
        }
    }

    /// The source or destination path associated with the failure.
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::InvalidSource { path, .. }
            | Self::SourceRead { path, .. }
            | Self::Io { path, .. } => Some(path),
            Self::Safety(error) => Some(error.path()),
            Self::NameAttemptsExhausted { directory, .. } => Some(directory),
            _ => None,
        }
    }

    fn io(action: &'static str, path: &Path, error: &io::Error) -> Self {
        Self::Io {
            action: action.to_owned(),
            path: path.display().to_string(),
            kind: error.kind(),
            message: error.to_string(),
        }
    }
}

impl fmt::Display for ScreenshotImportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSource { path, reason } => {
                write!(formatter, "invalid screenshot source {path}: {reason}")
            }
            Self::SourceRead { path, message, .. } => {
                write!(formatter, "cannot read screenshot source {path}: {message}")
            }
            Self::ByteLengthExceeded { actual, max } => write!(
                formatter,
                "the screenshot is {actual} bytes; the maximum is {max} bytes (25 MiB)"
            ),
            Self::UnsupportedFormat { detected } => write!(
                formatter,
                "unsupported screenshot format {detected}; only PNG and JPEG are accepted"
            ),
            Self::DimensionsTooLarge { width, height, max } => match (width, height) {
                (Some(width), Some(height)) => write!(
                    formatter,
                    "the screenshot is {width}x{height}; each dimension must be at most {max}"
                ),
                _ => write!(
                    formatter,
                    "the screenshot exceeds the {max}x{max} dimension limit"
                ),
            },
            Self::Decode { format, message } => {
                write!(formatter, "cannot decode {format} screenshot: {message}")
            }
            Self::Clipboard(error) => write!(formatter, "{error}"),
            Self::Encode(message) => {
                write!(formatter, "cannot encode clipboard image as PNG: {message}")
            }
            Self::Plan(error) => write!(formatter, "{error}"),
            Self::Safety(error) => write!(formatter, "{error}"),
            Self::Io {
                action,
                path,
                message,
                ..
            } => write!(formatter, "{action} failed for {path}: {message}"),
            Self::NameAttemptsExhausted {
                attempts,
                directory,
            } => write!(
                formatter,
                "no unused screenshot name was available in {directory} after {attempts} attempts"
            ),
        }
    }
}

impl std::error::Error for ScreenshotImportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Clipboard(error) => Some(error),
            Self::Plan(error) => Some(error),
            Self::Safety(error) => Some(error),
            _ => None,
        }
    }
}

impl From<SafetyError> for ScreenshotImportError {
    fn from(error: SafetyError) -> Self {
        Self::Safety(error)
    }
}

impl From<ClipboardImageError> for ScreenshotImportError {
    fn from(error: ClipboardImageError) -> Self {
        Self::Clipboard(error)
    }
}

impl From<ScreenshotPlanError> for ScreenshotImportError {
    fn from(error: ScreenshotPlanError) -> Self {
        Self::Plan(error)
    }
}

/// A saved screenshot destination and its authorized relative reference.
struct StoredScreenshot {
    name: ScreenshotName,
    destination: PathBuf,
    relative_path: String,
}

/// Validated decoded image facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ValidatedScreenshot {
    format: ScreenshotFormat,
    width: u32,
    height: u32,
}

impl RunStore {
    /// Creates a store with the system clock and filesystem.
    pub fn new(paths: SessionPaths, run_id: impl Into<String>) -> Result<Self, RunStoreError> {
        Self::with_sources(paths, run_id, SystemRunClock, FsRunStoreIo::default())
    }

    /// Creates a store with a generated run id.
    pub fn create_new(
        paths: SessionPaths,
        clock: impl RunClock + 'static,
        process_id: u32,
        counter: u64,
    ) -> Result<Self, RunStoreError> {
        let run_id = generate_run_id(&clock, process_id, counter);
        Self::with_sources(paths, run_id, clock, FsRunStoreIo::default())
    }

    /// Creates a store with explicit clock and I/O injection.
    pub fn with_sources(
        paths: SessionPaths,
        run_id: impl Into<String>,
        clock: impl RunClock + 'static,
        io_layer: impl RunStoreIo + 'static,
    ) -> Result<Self, RunStoreError> {
        let run_paths = RunPaths::new(&paths, run_id)?;
        Ok(Self {
            paths,
            run_paths,
            clock: Box::new(clock),
            io: Box::new(io_layer),
            counter: AtomicU64::new(0),
            screenshot_counter: AtomicU64::new(0),
        })
    }

    /// Replaces the clock used for subsequent operations.
    #[must_use]
    pub fn with_clock(mut self, clock: impl RunClock + 'static) -> Self {
        self.clock = Box::new(clock);
        self
    }

    /// Replaces the filesystem implementation.
    #[must_use]
    pub fn with_io(mut self, io_layer: impl RunStoreIo + 'static) -> Self {
        self.io = Box::new(io_layer);
        self
    }

    /// Replaces the atomic-replace implementation while keeping filesystem I/O.
    #[must_use]
    pub fn with_replacer(mut self, replacer: impl AtomicReplace + 'static) -> Self {
        self.io = Box::new(FsRunStoreIo::new(replacer));
        self
    }

    /// Returns the attached session paths.
    #[must_use]
    pub const fn paths(&self) -> &SessionPaths {
        &self.paths
    }

    /// Returns the run paths.
    #[must_use]
    pub const fn run_paths(&self) -> &RunPaths {
        &self.run_paths
    }

    /// Returns the run id.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.run_paths.run_id
    }

    /// Reads the current record and interrupted temp files without writing.
    pub fn load(&self) -> Result<LoadOutcome, RunStoreError> {
        let current = self.load_current();
        let temp_files = self.load_temp_files()?;

        let mut preserved_files = Vec::new();
        let mut recoverable_range = None;
        match &current {
            CurrentRecord::Valid(_) | CurrentRecord::Missing => {}
            CurrentRecord::Malformed(damaged) => {
                preserved_files.push(companion_run::PreservedFile::new(
                    companion_run::PreservedFileKind::MalformedRecord,
                    self.run_paths.relative_record(),
                    self.run_paths.relative_record(),
                ));
                recoverable_range.clone_from(&damaged.recoverable_range);
            }
            CurrentRecord::Unreadable { .. } => {
                preserved_files.push(companion_run::PreservedFile::new(
                    companion_run::PreservedFileKind::MalformedRecord,
                    self.run_paths.relative_record(),
                    self.run_paths.relative_record(),
                ));
            }
        }
        for temp in &temp_files {
            preserved_files.push(companion_run::PreservedFile::new(
                companion_run::PreservedFileKind::InterruptedTemp,
                temp.relative_path.clone(),
                temp.relative_path.clone(),
            ));
            if recoverable_range.is_none() {
                recoverable_range = temp.recoverable_range().cloned();
            }
        }

        Ok(LoadOutcome {
            current,
            temp_files,
            recovery_plan: RecoveryPlan::new(preserved_files, recoverable_range),
        })
    }

    /// Writes one auxiliary evidence file beneath the run directory.
    ///
    /// Checker output uses this for `pipeline/checker-N.stdout.txt` and
    /// `pipeline/checker-N.stderr.txt`. The relative path must be a safe
    /// forward-slash path with no traversal; the destination and its atomic
    /// temporary file are both authorized by [`SessionPaths`] before writing.
    /// The original file is replaced only by the same atomic sequence used for
    /// the `Run_Record`.
    pub fn write_auxiliary_file(
        &self,
        relative_path: &str,
        bytes: &[u8],
    ) -> Result<(), RunStoreError> {
        if relative_path.is_empty()
            || relative_path.starts_with('/')
            || relative_path.contains('\\')
            || relative_path
                .split('/')
                .any(|segment| segment.is_empty() || segment == "." || segment == "..")
        {
            return Err(RunStoreError::InvalidReference {
                field: "auxiliary_file".to_owned(),
                reason: "expected a safe run-directory-relative forward-slash path".to_owned(),
            });
        }
        let destination = self.run_paths.run_dir().join(relative_path);
        let authorized = self.paths.authorize_run_record(&destination)?;
        let destination = PathBuf::from(authorized.path());
        let parent = destination.parent().ok_or_else(|| RunStoreError::Io {
            action: "create auxiliary evidence directory".to_owned(),
            path: destination.display().to_string(),
            kind: io::ErrorKind::InvalidInput,
            message: "the authorized evidence path has no parent directory".to_owned(),
        })?;
        self.io.create_dir_all(parent).map_err(|error| {
            RunStoreError::from_io("create auxiliary evidence directory", parent, &error)
        })?;
        let attempt = self.write_atomic(&destination, bytes);
        match attempt.stage {
            None => Ok(()),
            Some(_) => Err(attempt.error.unwrap_or_else(|| RunStoreError::Io {
                action: "write auxiliary evidence file".to_owned(),
                path: destination.display().to_string(),
                kind: io::ErrorKind::Other,
                message: "the atomic write failed without an error".to_owned(),
            })),
        }
    }

    /// Saves the complete record atomically.
    ///
    /// The returned [`SaveOutcome`] always carries the in-memory value. When
    /// the replace fails or the current record is damaged, `is_unsaved()` is
    /// true and the previous complete record remains current.
    pub fn save(&self, record: &RunRecord) -> SaveOutcome {
        let loaded = match self.load() {
            Ok(loaded) => loaded,
            Err(error) => {
                return Self::failure_outcome(None, record.clone(), None, error, None, None);
            }
        };
        let old = loaded.record().cloned();
        let recovery_plan = loaded
            .recovery_plan
            .has_preserved_files()
            .then(|| loaded.recovery_plan.clone());

        if let Err(error) = self.validate_record(record) {
            return Self::failure_outcome(old, record.clone(), None, error, None, recovery_plan);
        }

        if matches!(
            loaded.current,
            CurrentRecord::Malformed(_) | CurrentRecord::Unreadable { .. }
        ) {
            return Self::failure_outcome(
                old,
                record.clone(),
                None,
                RunStoreError::recovery_required(&self.run_paths.record_path()),
                None,
                recovery_plan,
            );
        }

        if let Err(error) = self.ensure_run_dir() {
            return Self::failure_outcome(
                old,
                record.clone(),
                Some(WriteStage::Write),
                error,
                None,
                recovery_plan,
            );
        }

        let bytes = match self.serialize_record_bytes(record) {
            Ok(bytes) => bytes,
            Err(error) => {
                return Self::failure_outcome(
                    old,
                    record.clone(),
                    Some(WriteStage::Serialize),
                    error,
                    None,
                    recovery_plan,
                );
            }
        };

        let destination = match self.authorize_record_destination() {
            Ok(destination) => destination,
            Err(error) => {
                return Self::failure_outcome(
                    old,
                    record.clone(),
                    Some(WriteStage::Write),
                    error,
                    None,
                    recovery_plan,
                );
            }
        };

        let attempt = self.write_atomic(&destination, &bytes);
        match attempt.stage {
            None => {
                let saved_at = self.clock.now().text;
                let mut outcome =
                    Self::saved_outcome(old, record.clone(), attempt.temp_path, saved_at);
                outcome.recovery_plan = recovery_plan;
                outcome
            }
            Some(stage) => Self::failure_outcome(
                old,
                record.clone(),
                Some(stage),
                attempt.error.unwrap_or_else(|| RunStoreError::Io {
                    action: "write `Run_Record`".to_owned(),
                    path: destination.display().to_string(),
                    kind: io::ErrorKind::Other,
                    message: "the atomic write failed without an error".to_owned(),
                }),
                attempt.temp_path,
                recovery_plan,
            ),
        }
    }

    /// Resumes a valid current record and removes duplicate evidence in memory.
    ///
    /// The on-disk record is not rewritten. A damaged or missing current
    /// record is not silently replaced by a temp file; it returns an error and
    /// requires the explicit recovery flow.
    pub fn resume(&self) -> Result<ResumeOutcome, RunStoreError> {
        let loaded = self.load()?;
        match &loaded.current {
            CurrentRecord::Valid(record) => {
                self.validate_record(record)?;
                self.resume_from(record.clone())
            }
            CurrentRecord::Malformed(_) | CurrentRecord::Unreadable { .. } => Err(
                RunStoreError::recovery_required(&self.run_paths.record_path()),
            ),
            CurrentRecord::Missing => Err(RunStoreError::NoRunRecord),
        }
    }

    /// Resumes from an explicitly supplied complete record, such as the
    /// confirmed recovery record returned by [`Self::recover`].
    ///
    /// The record identity must match this store. Duplicate evidence is
    /// removed in memory using stable ids and `Observation_Reference`s; the
    /// supplied file is not rewritten.
    pub fn resume_from(&self, record: RunRecord) -> Result<ResumeOutcome, RunStoreError> {
        self.validate_record(&record)?;
        let mut record = record;
        let dedupe = dedupe_record(&mut record);
        Ok(ResumeOutcome { record, dedupe })
    }

    /// Writes a recovery record after the user explicitly confirmed `plan`.
    ///
    /// Every preserved damaged artifact is left untouched. The recovery record
    /// is a separate file, so a later save never silently destroys a malformed
    /// current record or an interrupted temp file.
    pub fn recover(
        &self,
        plan: &RecoveryPlan,
        recovery_record: &RunRecord,
    ) -> Result<RecoveryOutcome, RunStoreError> {
        let RecoveryWrite {
            record,
            preserved_files,
        } = plan.authorize(recovery_record.clone())?;
        self.validate_record(&record)?;
        self.ensure_run_dir()?;
        let (recovery_path, recovery_relative) = self.unique_recovery_path()?;
        let authorized = self.paths.authorize_recovery(&recovery_path)?;
        let destination = PathBuf::from(authorized.path());
        let bytes = self.serialize_record_bytes(&record)?;

        let attempt = self.write_atomic(&destination, &bytes);
        let (write, error, saved_at) = match attempt.stage {
            None => (
                WriteTransaction::new(None, record).commit(),
                None,
                Some(self.clock.now().text),
            ),
            Some(stage) => (
                WriteTransaction::simulate(None, record, Some(stage)),
                Some(attempt.error.unwrap_or_else(|| RunStoreError::Io {
                    action: "write recovery `Run_Record`".to_owned(),
                    path: destination.display().to_string(),
                    kind: io::ErrorKind::Other,
                    message: "the atomic recovery write failed without an error".to_owned(),
                })),
                None,
            ),
        };

        Ok(RecoveryOutcome {
            recovery_path,
            recovery_relative,
            preserved_files,
            write,
            error,
            temp_path: attempt.temp_path,
            saved_at,
        })
    }

    /// Recovers the complete record found by [`Self::load`] after the caller
    /// confirms the load's plan.
    pub fn recover_with_loaded(
        &self,
        loaded: &LoadOutcome,
    ) -> Result<RecoveryOutcome, RunStoreError> {
        let record = loaded
            .recoverable_record()
            .ok_or(RunStoreError::NoRecoverableRecord)?;
        self.recover(&loaded.recovery_plan, &record)
    }

    /// Imports an image the user explicitly selected through the file picker.
    ///
    /// The source is opened read-only and its bytes are copied unchanged. The
    /// original content and filesystem timestamps are never modified.
    pub fn import_file(
        &self,
        evidence_id: impl Into<String>,
        association: ScreenshotAssociation,
        source_path: &Path,
    ) -> ScreenshotImportOutcome {
        let now = self.clock.now();
        self.import_file_at(evidence_id, association, source_path, &now)
    }

    /// Imports an explicitly selected file using an injected platform clock.
    pub fn import_file_with_clock(
        &self,
        evidence_id: impl Into<String>,
        association: ScreenshotAssociation,
        source_path: &Path,
        clock: &dyn Clock,
    ) -> ScreenshotImportOutcome {
        self.import_file_at(evidence_id, association, source_path, &clock.now())
    }

    /// Imports the clipboard image for an explicit user paste.
    ///
    /// The clipboard is read exactly once, only through
    /// [`ClipboardImages::paste_image`]. There is no polling or background
    /// acquisition.
    pub fn import_clipboard(
        &self,
        evidence_id: impl Into<String>,
        association: ScreenshotAssociation,
        clipboard: &dyn ClipboardImages,
    ) -> ScreenshotImportOutcome {
        let now = self.clock.now();
        self.import_clipboard_at(evidence_id, association, clipboard, &now)
    }

    /// Imports an explicit clipboard paste using an injected platform clock.
    pub fn import_clipboard_with_clock(
        &self,
        evidence_id: impl Into<String>,
        association: ScreenshotAssociation,
        clipboard: &dyn ClipboardImages,
        clock: &dyn Clock,
    ) -> ScreenshotImportOutcome {
        self.import_clipboard_at(evidence_id, association, clipboard, &clock.now())
    }

    /// Opens the user-invoked picker and imports the selected image.
    ///
    /// Returns `None` when the user cancels. The picker is opened only by this
    /// explicit call.
    pub fn pick_and_import_file(
        &self,
        evidence_id: impl Into<String>,
        association: ScreenshotAssociation,
        picker: &dyn FilePicker,
    ) -> Option<ScreenshotImportOutcome> {
        let path = picker.pick_image_file()?;
        Some(self.import_file(evidence_id, association, &path))
    }

    /// Picker variant with an injected platform clock.
    pub fn pick_and_import_file_with_clock(
        &self,
        evidence_id: impl Into<String>,
        association: ScreenshotAssociation,
        picker: &dyn FilePicker,
        clock: &dyn Clock,
    ) -> Option<ScreenshotImportOutcome> {
        let path = picker.pick_image_file()?;
        Some(self.import_file_with_clock(evidence_id, association, &path, clock))
    }

    /// Reads and decodes a saved screenshot for an on-demand preview.
    ///
    /// Only a `companion/<run-id>/screenshots/<file>` reference is accepted.
    /// The path is canonical-boundary checked before the read, and the original
    /// saved image is never opened for writing.
    pub fn read_screenshot_preview(
        &self,
        relative_path: &str,
    ) -> Result<ScreenshotPreviewPixels, ScreenshotPreviewError> {
        let segments = relative_path.split('/').collect::<Vec<_>>();
        let valid_shape = segments.len() == 4
            && segments[0] == COMPANION_DIRECTORY
            && segments[2] == SCREENSHOT_DIRECTORY
            && companion_path::validate_session_id(segments[1]).is_ok()
            && !segments[3].is_empty()
            && !segments[3].contains('\\')
            && !segments[3].contains(':');
        if !valid_shape {
            return Err(ScreenshotPreviewError::InvalidReference {
                path: relative_path.to_owned(),
                reason:
                    "expected companion/<run-id>/screenshots/<file> beneath the Session_Directory"
                        .to_owned(),
            });
        }
        let destination = self.paths.session_dir().join(relative_path);
        let authorized = self
            .paths
            .authorize_screenshot(&destination)
            .map_err(ScreenshotPreviewError::Safety)?;
        let path = PathBuf::from(authorized.path());
        let bytes = self
            .io
            .read(&path)
            .map_err(|error| ScreenshotPreviewError::Read {
                path: path.display().to_string(),
                kind: error.kind(),
                message: error.to_string(),
            })?;
        let reader = image::ImageReader::new(io::Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|error| ScreenshotPreviewError::Decode {
                path: path.display().to_string(),
                format: "unknown".to_owned(),
                message: error.to_string(),
            })?;
        let format = match reader.format() {
            Some(image::ImageFormat::Png) => ScreenshotFormat::Png,
            Some(image::ImageFormat::Jpeg) => ScreenshotFormat::Jpeg,
            Some(other) => {
                return Err(ScreenshotPreviewError::Decode {
                    path: path.display().to_string(),
                    format: format!("{other:?}").to_ascii_lowercase(),
                    message: "only PNG and JPEG screenshot previews are supported".to_owned(),
                });
            }
            None => {
                return Err(ScreenshotPreviewError::Decode {
                    path: path.display().to_string(),
                    format: "unknown".to_owned(),
                    message: "the saved screenshot format could not be identified".to_owned(),
                });
            }
        };
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SCREENSHOT_DIMENSION);
        limits.max_image_height = Some(MAX_SCREENSHOT_DIMENSION);
        let mut reader = reader;
        reader.limits(limits);
        let decoded = reader
            .decode()
            .map_err(|error| ScreenshotPreviewError::Decode {
                path: path.display().to_string(),
                format: format.as_str().to_owned(),
                message: error.to_string(),
            })?;
        let source_width = decoded.width();
        let source_height = decoded.height();
        let (width, height) = preview_dimensions(source_width, source_height);
        let rgba = if width == source_width && height == source_height {
            decoded.to_rgba8()
        } else {
            decoded.thumbnail(width, height).to_rgba8()
        };
        Ok(ScreenshotPreviewPixels {
            relative_path: relative_path.to_owned(),
            source_width,
            source_height,
            width,
            height,
            rgba: rgba.into_raw(),
        })
    }

    fn import_file_at(
        &self,
        evidence_id: impl Into<String>,
        association: ScreenshotAssociation,
        source_path: &Path,
        now: &RunTimestamp,
    ) -> ScreenshotImportOutcome {
        let evidence_id = evidence_id.into();
        let counter = self.next_screenshot_counter();
        let Some(file_name) = source_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            return Self::failed_without_plan(
                &evidence_id,
                association,
                None,
                Some(source_path.to_path_buf()),
                &now.text,
                ScreenshotImportError::InvalidSource {
                    path: source_path.display().to_string(),
                    reason: "the selected path has no file name".to_owned(),
                },
            );
        };
        let source_hint = ScreenshotSource::file(file_name.clone(), None).ok();
        let (bytes, modified_at) = match Self::read_screenshot_source(source_path) {
            Ok(read) => read,
            Err(error) => {
                return Self::failed_without_plan(
                    &evidence_id,
                    association,
                    source_hint,
                    Some(source_path.to_path_buf()),
                    &now.text,
                    error,
                );
            }
        };
        let source = match ScreenshotSource::file(file_name, modified_at) {
            Ok(source) => source,
            Err(error) => {
                return Self::failed_without_plan(
                    &evidence_id,
                    association,
                    source_hint,
                    Some(source_path.to_path_buf()),
                    &now.text,
                    error.into(),
                );
            }
        };
        let validated = match validate_screenshot_bytes(&bytes) {
            Ok(validated) => validated,
            Err(error) => {
                return Self::failed_without_plan(
                    &evidence_id,
                    association,
                    Some(source),
                    Some(source_path.to_path_buf()),
                    &now.text,
                    error,
                );
            }
        };
        let plan = match self.screenshot_plan(
            counter,
            now,
            source.clone(),
            association.clone(),
            validated.format,
        ) {
            Ok(plan) => plan,
            Err(error) => {
                return Self::failed_without_plan(
                    &evidence_id,
                    association,
                    Some(source),
                    Some(source_path.to_path_buf()),
                    &now.text,
                    error,
                );
            }
        };
        self.finish_import(
            &plan,
            evidence_id,
            validated,
            &bytes,
            Some(source_path.to_path_buf()),
        )
    }

    fn import_clipboard_at(
        &self,
        evidence_id: impl Into<String>,
        association: ScreenshotAssociation,
        clipboard: &dyn ClipboardImages,
        now: &RunTimestamp,
    ) -> ScreenshotImportOutcome {
        let evidence_id = evidence_id.into();
        let counter = self.next_screenshot_counter();
        let source = ScreenshotSource::clipboard();
        let plan = match self.screenshot_plan(
            counter,
            now,
            source.clone(),
            association.clone(),
            ScreenshotFormat::Png,
        ) {
            Ok(plan) => plan,
            Err(error) => {
                return Self::failed_without_plan(
                    &evidence_id,
                    association,
                    Some(source),
                    None,
                    &now.text,
                    error,
                );
            }
        };
        let image = match clipboard.paste_image() {
            Ok(image) => image,
            Err(error) => {
                return Self::failed_with_plan(&plan, &evidence_id, None, error.into());
            }
        };
        let bytes = match encode_clipboard_png(&image) {
            Ok(bytes) => bytes,
            Err(error) => {
                return Self::failed_with_plan(&plan, &evidence_id, None, error);
            }
        };
        let validated = match validate_screenshot_bytes(&bytes) {
            Ok(validated) => validated,
            Err(error) => {
                return Self::failed_with_plan(&plan, &evidence_id, None, error);
            }
        };
        self.finish_import(&plan, evidence_id, validated, &bytes, None)
    }

    fn finish_import(
        &self,
        plan: &ScreenshotPlan,
        evidence_id: String,
        validated: ValidatedScreenshot,
        bytes: &[u8],
        source_path: Option<PathBuf>,
    ) -> ScreenshotImportOutcome {
        match self.store_screenshot(plan, bytes) {
            Ok(stored) => {
                let byte_length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                let mut evidence = plan.evidence(evidence_id, byte_length);
                evidence.relative_path.clone_from(&stored.relative_path);
                let preview = ScreenshotPreview {
                    relative_path: stored.relative_path.clone(),
                    format: validated.format,
                    width: validated.width,
                    height: validated.height,
                    byte_length,
                };
                ScreenshotImportOutcome::Saved(Box::new(SavedScreenshot {
                    evidence,
                    preview,
                    association: plan.association().clone(),
                    source: plan.source().clone(),
                    destination: stored.destination,
                    name: stored.name,
                }))
            }
            Err(error) => Self::failed_with_plan(plan, &evidence_id, source_path, error),
        }
    }

    fn failed_without_plan(
        evidence_id: &str,
        association: ScreenshotAssociation,
        source: Option<ScreenshotSource>,
        source_path: Option<PathBuf>,
        at: &str,
        error: ScreenshotImportError,
    ) -> ScreenshotImportOutcome {
        let failure = failure_record(evidence_id, at, &association, error.to_string());
        ScreenshotImportOutcome::Failed(Box::new(FailedScreenshot {
            failure,
            error,
            association,
            source,
            source_path,
        }))
    }

    fn failed_with_plan(
        plan: &ScreenshotPlan,
        evidence_id: &str,
        source_path: Option<PathBuf>,
        error: ScreenshotImportError,
    ) -> ScreenshotImportOutcome {
        let failure = plan.failure(evidence_id, error.to_string());
        ScreenshotImportOutcome::Failed(Box::new(FailedScreenshot {
            failure,
            error,
            association: plan.association().clone(),
            source: Some(plan.source().clone()),
            source_path,
        }))
    }

    fn next_screenshot_counter(&self) -> u64 {
        self.screenshot_counter.fetch_add(1, Ordering::Relaxed)
    }

    fn screenshot_plan(
        &self,
        counter: u64,
        now: &RunTimestamp,
        source: ScreenshotSource,
        association: ScreenshotAssociation,
        format: ScreenshotFormat,
    ) -> Result<ScreenshotPlan, ScreenshotImportError> {
        Ok(ScreenshotPlan::new(
            self.run_paths.run_id(),
            counter,
            now.unix_ms,
            now.text.clone(),
            source,
            association,
            format,
        )?)
    }

    fn read_screenshot_source(
        path: &Path,
    ) -> Result<(Vec<u8>, Option<String>), ScreenshotImportError> {
        // Read-only: the original is never opened for writing, and its
        // timestamps are not modified.
        let file = fs::File::open(path).map_err(|error| ScreenshotImportError::SourceRead {
            path: path.display().to_string(),
            kind: error.kind(),
            message: error.to_string(),
        })?;
        let metadata = file
            .metadata()
            .map_err(|error| ScreenshotImportError::SourceRead {
                path: path.display().to_string(),
                kind: error.kind(),
                message: error.to_string(),
            })?;
        let modified_at = metadata.modified().ok().and_then(system_time_rfc3339);
        if metadata.len() > MAX_SCREENSHOT_BYTES {
            return Err(ScreenshotImportError::ByteLengthExceeded {
                actual: metadata.len(),
                max: MAX_SCREENSHOT_BYTES,
            });
        }
        let mut bytes = Vec::with_capacity(
            usize::try_from(metadata.len())
                .unwrap_or(0)
                .min(usize::try_from(MAX_SCREENSHOT_BYTES).unwrap_or(usize::MAX)),
        );
        file.take(MAX_SCREENSHOT_BYTES.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| ScreenshotImportError::SourceRead {
                path: path.display().to_string(),
                kind: error.kind(),
                message: error.to_string(),
            })?;
        let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if actual > MAX_SCREENSHOT_BYTES {
            return Err(ScreenshotImportError::ByteLengthExceeded {
                actual,
                max: MAX_SCREENSHOT_BYTES,
            });
        }
        Ok((bytes, modified_at))
    }

    fn store_screenshot(
        &self,
        plan: &ScreenshotPlan,
        bytes: &[u8],
    ) -> Result<StoredScreenshot, ScreenshotImportError> {
        let mut current = plan.clone();
        for _ in 0..MAX_SCREENSHOT_NAME_ATTEMPTS {
            let name = current.name();
            let candidate = self
                .run_paths
                .run_dir()
                .join(SCREENSHOT_DIRECTORY)
                .join(name.file_name());
            // Authorize before creating the directory, then re-authorize the
            // final destination so a link swapped into place cannot redirect
            // the write.
            let authorized = self.paths.authorize_screenshot(&candidate)?;
            let destination = PathBuf::from(authorized.path());
            let parent =
                destination
                    .parent()
                    .ok_or_else(|| ScreenshotImportError::InvalidSource {
                        path: destination.display().to_string(),
                        reason: "the authorized screenshot path has no parent".to_owned(),
                    })?;
            self.io.create_dir_all(parent).map_err(|error| {
                ScreenshotImportError::io("create screenshot directory", parent, &error)
            })?;
            let authorized = self.paths.authorize_screenshot(&candidate)?;
            let destination = PathBuf::from(authorized.path());
            let relative_path = authorized.relative().as_str().to_owned();
            match self.io.create_exclusive(&destination) {
                Ok(mut writer) => {
                    if let Err(error) = writer.write_all(bytes) {
                        return Err(ScreenshotImportError::io(
                            "write screenshot",
                            &destination,
                            &error,
                        ));
                    }
                    if let Err(error) = writer.flush() {
                        return Err(ScreenshotImportError::io(
                            "flush screenshot",
                            &destination,
                            &error,
                        ));
                    }
                    if let Err(error) = writer.sync_all() {
                        return Err(ScreenshotImportError::io(
                            "sync screenshot",
                            &destination,
                            &error,
                        ));
                    }
                    if let Err(error) = writer.close() {
                        return Err(ScreenshotImportError::io(
                            "close screenshot",
                            &destination,
                            &error,
                        ));
                    }
                    self.screenshot_counter
                        .fetch_max(current.counter().saturating_add(1), Ordering::Relaxed);
                    return Ok(StoredScreenshot {
                        name,
                        destination,
                        relative_path,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    current = current.next_retry()?;
                }
                Err(error) => {
                    return Err(ScreenshotImportError::io(
                        "create screenshot",
                        &destination,
                        &error,
                    ));
                }
            }
        }
        Err(ScreenshotImportError::NameAttemptsExhausted {
            attempts: MAX_SCREENSHOT_NAME_ATTEMPTS,
            directory: self
                .run_paths
                .run_dir()
                .join(SCREENSHOT_DIRECTORY)
                .display()
                .to_string(),
        })
    }

    fn serialize_record_bytes(&self, record: &RunRecord) -> Result<Vec<u8>, RunStoreError> {
        self.io
            .serialize_record(record)
            .map_err(RunStoreError::Serialize)
    }

    fn validate_record(&self, record: &RunRecord) -> Result<(), RunStoreError> {
        if record.schema != RUN_RECORD_SCHEMA {
            return Err(RunStoreError::InvalidRecord(
                RunRecordError::UnsupportedSchema {
                    found: record.schema,
                    expected: RUN_RECORD_SCHEMA,
                },
            ));
        }
        if record.run_id != self.run_paths.run_id {
            return Err(RunStoreError::Identity {
                field: "run_id",
                expected: self.run_paths.run_id.clone(),
                found: record.run_id.clone(),
            });
        }
        if record.session_id != self.paths.session_id() {
            return Err(RunStoreError::Identity {
                field: "session_id",
                expected: self.paths.session_id().to_owned(),
                found: record.session_id.clone(),
            });
        }
        if !companion_run::is_session_relative_reference(&record.session_log) {
            return Err(RunStoreError::InvalidReference {
                field: "session_log".to_owned(),
                reason: "the Session_Log path must stay Session_Directory-relative".to_owned(),
            });
        }
        if !record.has_relative_references() {
            return Err(RunStoreError::InvalidReference {
                field: "screenshot".to_owned(),
                reason: "screenshot references must stay Session_Directory-relative".to_owned(),
            });
        }
        Ok(())
    }

    fn load_current(&self) -> CurrentRecord {
        let path = self.run_paths.record_path();
        match self.read_optional(&path) {
            Ok(Some(bytes)) => match inspect_bytes(&bytes) {
                RecordInspection::Valid(record) => CurrentRecord::Valid(record),
                RecordInspection::Malformed {
                    error,
                    recoverable_range,
                    recoverable_record,
                } => CurrentRecord::Malformed(DamagedRecord {
                    path,
                    error,
                    recoverable_range,
                    recoverable_record,
                }),
            },
            Ok(None) => CurrentRecord::Missing,
            Err(error) => CurrentRecord::Unreadable {
                path,
                error: error.to_string(),
            },
        }
    }

    fn load_temp_files(&self) -> Result<Vec<TempArtifact>, RunStoreError> {
        let mut names = Vec::new();
        match fs::read_dir(&self.run_paths.run_dir) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry.map_err(|error| {
                        RunStoreError::from_io(
                            "read run directory",
                            &self.run_paths.run_dir,
                            &error,
                        )
                    })?;
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if is_interrupted_temp_name(&name) {
                        names.push(name);
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(RunStoreError::from_io(
                    "read run directory",
                    &self.run_paths.run_dir,
                    &error,
                ));
            }
        }
        names.sort();

        let mut artifacts = Vec::new();
        for name in names {
            let path = self.run_paths.run_dir.join(&name);
            let relative_path = self.run_paths.relative_file(&name);
            let (inspection, recoverable_range) = match self.read_optional(&path) {
                Ok(Some(bytes)) => match inspect_bytes(&bytes) {
                    RecordInspection::Valid(record) => {
                        let range = complete_record_range(
                            &bytes,
                            "the interrupted temp file contains a complete `Run_Record`",
                        );
                        (TempInspection::Valid(record), Some(range))
                    }
                    RecordInspection::Malformed {
                        error,
                        recoverable_range,
                        recoverable_record,
                    } => (
                        TempInspection::Malformed {
                            error,
                            recoverable_range: recoverable_range.clone(),
                            recoverable_record,
                        },
                        recoverable_range,
                    ),
                },
                Ok(None) => continue,
                Err(error) => (
                    TempInspection::Unreadable {
                        error: error.to_string(),
                    },
                    None,
                ),
            };
            artifacts.push(TempArtifact {
                path,
                relative_path,
                inspection,
                recoverable_range,
            });
        }
        Ok(artifacts)
    }

    fn read_optional(&self, path: &Path) -> Result<Option<Vec<u8>>, RunStoreError> {
        match self.io.read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(RunStoreError::from_io("read", path, &error)),
        }
    }

    fn ensure_run_dir(&self) -> Result<(), RunStoreError> {
        let authorized = self
            .paths
            .authorize_run_record(&self.run_paths.record_path())?;
        let parent =
            Path::new(authorized.path())
                .parent()
                .ok_or_else(|| RunStoreError::InvalidRunId {
                    run_id: self.run_paths.run_id.clone(),
                    reason: "the authorized record path has no run directory".to_owned(),
                })?;
        self.io
            .create_dir_all(parent)
            .map_err(|error| RunStoreError::from_io("create run directory", parent, &error))?;
        // Re-authorize after creating the directory so a link swapped into
        // place cannot redirect the write.
        self.paths
            .authorize_run_record(&self.run_paths.record_path())?;
        self.paths
            .authorize_run_record_temp(&self.run_paths.temp_path())?;
        Ok(())
    }

    fn authorize_record_destination(&self) -> Result<PathBuf, RunStoreError> {
        let authorized: AuthorizedRunRecord = self
            .paths
            .authorize_run_record(&self.run_paths.record_path())?;
        Ok(PathBuf::from(authorized.path()))
    }

    fn unique_recovery_path(&self) -> Result<(PathBuf, String), RunStoreError> {
        let stamp = self.clock.now().recovery_stamp();
        for attempt in 0..MAX_RECOVERY_NAME_ATTEMPTS {
            let file_name = if attempt == 0 {
                format!("run-record.recovery-{stamp}.json")
            } else {
                format!("run-record.recovery-{stamp}-{attempt}.json")
            };
            let path = self.run_paths.run_dir.join(&file_name);
            match fs::symlink_metadata(&path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let relative = self.run_paths.relative_recovery(&file_name);
                    return Ok((path, relative));
                }
                Ok(_) => {}
                Err(error) => {
                    return Err(RunStoreError::from_io(
                        "inspect recovery destination",
                        &path,
                        &error,
                    ));
                }
            }
        }
        Err(RunStoreError::Io {
            action: "choose recovery destination".to_owned(),
            path: self.run_paths.run_dir.display().to_string(),
            kind: io::ErrorKind::AlreadyExists,
            message: "no unused recovery file name was available".to_owned(),
        })
    }

    fn saved_outcome(
        old: Option<RunRecord>,
        new: RunRecord,
        temp_path: Option<PathBuf>,
        saved_at: String,
    ) -> SaveOutcome {
        SaveOutcome {
            write: WriteTransaction::new(old, new).commit(),
            error: None,
            temp_path,
            saved_at: Some(saved_at),
            recovery_plan: None,
        }
    }

    fn failure_outcome(
        old: Option<RunRecord>,
        new: RunRecord,
        stage: Option<WriteStage>,
        error: RunStoreError,
        temp_path: Option<PathBuf>,
        recovery_plan: Option<RecoveryPlan>,
    ) -> SaveOutcome {
        let write = match stage {
            Some(stage) => WriteTransaction::simulate(old, new, Some(stage)),
            None => WriteOutcome {
                old,
                new,
                current_source: CurrentRecordSource::Old,
                save_status: SaveStatus::Unsaved,
                failed_stage: None,
                temp_file: TempFileState::Absent,
            },
        };
        SaveOutcome {
            write,
            error: Some(error),
            temp_path,
            saved_at: None,
            recovery_plan,
        }
    }

    fn temp_candidates(&self, destination: &Path) -> Vec<PathBuf> {
        let base = destination.with_extension("json.tmp");
        let mut candidates = Vec::with_capacity(MAX_TEMP_ATTEMPTS + 1);
        candidates.push(base.clone());
        let parent = base.parent().unwrap_or_else(|| Path::new("."));
        let base_name = base.file_name().map_or_else(
            || RUN_RECORD_TEMP_FILE.to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        let stamp = self.clock.now().id_stamp();
        for _ in 0..MAX_TEMP_ATTEMPTS {
            let counter = self.counter.fetch_add(1, Ordering::Relaxed);
            candidates.push(parent.join(format!("{base_name}.{stamp}-{counter}")));
        }
        candidates
    }

    fn write_atomic(&self, destination: &Path, bytes: &[u8]) -> AtomicWriteResult {
        for candidate in self.temp_candidates(destination) {
            if let Err(error) = self.paths.authorize_run_record_temp(&candidate) {
                return AtomicWriteResult {
                    stage: Some(WriteStage::Write),
                    error: Some(error.into()),
                    temp_path: Some(candidate),
                };
            }
            match self.io.create_exclusive(&candidate) {
                Ok(mut writer) => {
                    if let Err(error) = writer.write_all(bytes) {
                        return AtomicWriteResult {
                            stage: Some(WriteStage::Write),
                            error: Some(RunStoreError::from_io(
                                "write temp file",
                                &candidate,
                                &error,
                            )),
                            temp_path: Some(candidate),
                        };
                    }
                    if let Err(error) = writer.flush() {
                        return AtomicWriteResult {
                            stage: Some(WriteStage::Flush),
                            error: Some(RunStoreError::from_io(
                                "flush temp file",
                                &candidate,
                                &error,
                            )),
                            temp_path: Some(candidate),
                        };
                    }
                    if let Err(error) = writer.sync_all() {
                        return AtomicWriteResult {
                            stage: Some(WriteStage::Flush),
                            error: Some(RunStoreError::from_io(
                                "sync temp file",
                                &candidate,
                                &error,
                            )),
                            temp_path: Some(candidate),
                        };
                    }
                    if let Err(error) = writer.close() {
                        return AtomicWriteResult {
                            stage: Some(WriteStage::Flush),
                            error: Some(RunStoreError::from_io(
                                "close temp file",
                                &candidate,
                                &error,
                            )),
                            temp_path: Some(candidate),
                        };
                    }
                    if let Err(error) = self.io.replace(&candidate, destination) {
                        return AtomicWriteResult {
                            stage: Some(WriteStage::Replace),
                            error: Some(RunStoreError::from_io(
                                "atomically replace `Run_Record`",
                                destination,
                                &error,
                            )),
                            temp_path: Some(candidate),
                        };
                    }
                    return AtomicWriteResult {
                        stage: None,
                        error: None,
                        temp_path: Some(candidate),
                    };
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    return AtomicWriteResult {
                        stage: Some(WriteStage::Write),
                        error: Some(RunStoreError::from_io(
                            "create temp file",
                            &candidate,
                            &error,
                        )),
                        temp_path: Some(candidate),
                    };
                }
            }
        }
        AtomicWriteResult {
            stage: Some(WriteStage::Write),
            error: Some(RunStoreError::Io {
                action: "create temp file".to_owned(),
                path: destination.display().to_string(),
                kind: io::ErrorKind::AlreadyExists,
                message: "no exclusive temporary file name was available".to_owned(),
            }),
            temp_path: None,
        }
    }
}

/// Builds the non-Evidence_Item failure record for the gap summary.
fn failure_record(
    id: &str,
    at: &str,
    association: &ScreenshotAssociation,
    reason: String,
) -> ScreenshotFailure {
    let mut failure = ScreenshotFailure::new(id, at, reason);
    failure.prompt_id = association.prompt_id().map(str::to_owned);
    failure.reference = Some(association.reference().clone());
    failure
}

/// Validates actual decoded bytes: PNG/JPEG magic, 25 MiB, 8192x8192, and a
/// complete decode. The extension and source label are not trusted.
/// Largest edge of an on-demand UI preview. Evidence keeps its original size.
const MAX_PREVIEW_DIMENSION: u32 = 512;

fn preview_dimensions(width: u32, height: u32) -> (u32, u32) {
    let longest = u64::from(width.max(height));
    let max = u64::from(MAX_PREVIEW_DIMENSION);
    if longest <= max {
        return (width.max(1), height.max(1));
    }
    let scaled = |value: u32| {
        let numerator = u64::from(value) * max + longest / 2;
        u32::try_from((numerator / longest).max(1)).unwrap_or(MAX_PREVIEW_DIMENSION)
    };
    (scaled(width), scaled(height))
}

fn validate_screenshot_bytes(bytes: &[u8]) -> Result<ValidatedScreenshot, ScreenshotImportError> {
    use image::ImageDecoder as _;

    let byte_length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if byte_length > MAX_SCREENSHOT_BYTES {
        return Err(ScreenshotImportError::ByteLengthExceeded {
            actual: byte_length,
            max: MAX_SCREENSHOT_BYTES,
        });
    }
    let reader = image::ImageReader::new(io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| ScreenshotImportError::Decode {
            format: "unknown".to_owned(),
            message: error.to_string(),
        })?;
    let format = match reader.format() {
        Some(image::ImageFormat::Png) => ScreenshotFormat::Png,
        Some(image::ImageFormat::Jpeg) => ScreenshotFormat::Jpeg,
        Some(other) => {
            return Err(ScreenshotImportError::UnsupportedFormat {
                detected: format!("{other:?}"),
            });
        }
        None => {
            return Err(ScreenshotImportError::UnsupportedFormat {
                detected: "unknown".to_owned(),
            });
        }
    };
    let mut reader = reader;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SCREENSHOT_DIMENSION);
    limits.max_image_height = Some(MAX_SCREENSHOT_DIMENSION);
    // The dimension cap bounds the pixel count; allow the largest supported
    // 16-bit 8192x8192 RGBA decode while still rejecting runaway allocations.
    limits.max_alloc = Some(1024 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader
        .into_decoder()
        .map_err(|error| image_decode_error(format, &error))?;
    let (width, height) = decoder.dimensions();
    if width > MAX_SCREENSHOT_DIMENSION || height > MAX_SCREENSHOT_DIMENSION {
        return Err(ScreenshotImportError::DimensionsTooLarge {
            width: Some(width),
            height: Some(height),
            max: MAX_SCREENSHOT_DIMENSION,
        });
    }
    // Decoding the full image proves the bytes are readable; unsupported or
    // truncated images never become evidence.
    image::DynamicImage::from_decoder(decoder)
        .map_err(|error| image_decode_error(format, &error))?;
    Ok(ValidatedScreenshot {
        format,
        width,
        height,
    })
}

fn image_decode_error(
    format: ScreenshotFormat,
    error: &image::ImageError,
) -> ScreenshotImportError {
    if let image::ImageError::Limits(limit) = error
        && limit.kind() == image::error::LimitErrorKind::DimensionError
    {
        return ScreenshotImportError::DimensionsTooLarge {
            width: None,
            height: None,
            max: MAX_SCREENSHOT_DIMENSION,
        };
    }
    ScreenshotImportError::Decode {
        format: format.as_str().to_owned(),
        message: error.to_string(),
    }
}

/// Encodes an explicitly pasted RGBA image as PNG, checking the dimension
/// limit before allocating the encoded buffer.
fn encode_clipboard_png(image: &RgbaImage) -> Result<Vec<u8>, ScreenshotImportError> {
    use image::ImageEncoder as _;

    let (width, height) = (image.width(), image.height());
    if width > MAX_SCREENSHOT_DIMENSION || height > MAX_SCREENSHOT_DIMENSION {
        return Err(ScreenshotImportError::DimensionsTooLarge {
            width: Some(width),
            height: Some(height),
            max: MAX_SCREENSHOT_DIMENSION,
        });
    }
    let mut bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
    encoder
        .write_image(
            image.as_rgba(),
            width,
            height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|error| ScreenshotImportError::Encode(error.to_string()))?;
    Ok(bytes)
}

/// Formats a source filesystem time as RFC 3339 with millisecond precision.
fn system_time_rfc3339(time: SystemTime) -> Option<String> {
    let duration = time.duration_since(UNIX_EPOCH).ok()?;
    let unix_ms = u64::try_from(duration.as_millis()).ok()?;
    Some(format_rfc3339_ms(unix_ms))
}

struct AtomicWriteResult {
    stage: Option<WriteStage>,
    error: Option<RunStoreError>,
    temp_path: Option<PathBuf>,
}

/// Appends an annotation unless its stable id or the same labelled
/// `Observation_Reference` already exists.
pub fn append_annotation_unique(step: &mut StepRun, annotation: Annotation) -> bool {
    if step
        .annotations
        .iter()
        .any(|existing| existing.id == annotation.id)
    {
        return false;
    }
    if step.annotations.iter().any(|existing| {
        existing.label == annotation.label
            && observation_equivalent(&existing.reference, &annotation.reference)
    }) {
        return false;
    }
    step.annotations.push(annotation);
    true
}

/// Appends a screenshot unless its stable id or relative path already exists.
pub fn append_screenshot_unique(step: &mut StepRun, screenshot: ScreenshotEvidence) -> bool {
    if step.screenshots.iter().any(|existing| {
        existing.id == screenshot.id || existing.relative_path == screenshot.relative_path
    }) {
        return false;
    }
    step.screenshots.push(screenshot);
    true
}

/// Appends a `Cross_Check` unless its stable id or prompt id already exists.
pub fn append_cross_check_unique(step: &mut StepRun, cross_check: CrossCheckRecord) -> bool {
    if step.cross_checks.iter().any(|existing| {
        existing.id == cross_check.id || existing.prompt_id == cross_check.prompt_id
    }) {
        return false;
    }
    step.cross_checks.push(cross_check);
    true
}

/// Appends an anomaly unless its stable id already exists.
pub fn append_anomaly_unique(step: &mut StepRun, anomaly: Anomaly) -> bool {
    if step
        .anomalies
        .iter()
        .any(|existing| existing.id == anomaly.id)
    {
        return false;
    }
    step.anomalies.push(anomaly);
    true
}

/// Appends a gap unless its stable id already exists.
pub fn append_gap_unique(step: &mut StepRun, gap: Gap) -> bool {
    if step.gaps.iter().any(|existing| existing.id == gap.id) {
        return false;
    }
    step.gaps.push(gap);
    true
}

/// Removes duplicate evidence from `record` in memory, keeping the first
/// occurrence. Stable `Evidence_Item` ids and `Observation_Reference`s decide
/// identity; distinct annotations on the same observation remain distinct
/// when their labels differ.
pub fn dedupe_record(record: &mut RunRecord) -> DedupeReport {
    let mut report = DedupeReport::default();
    let mut merged: Vec<StepRun> = Vec::with_capacity(record.steps.len());
    for step in std::mem::take(&mut record.steps) {
        if let Some(existing) = merged
            .iter_mut()
            .find(|existing| existing.step_id == step.step_id)
        {
            report.duplicate_steps.push(step.step_id.clone());
            merge_step(existing, step, &mut report);
        } else {
            merged.push(step);
        }
    }
    record.steps = merged;
    for step in &mut record.steps {
        dedupe_step(step, &mut report);
    }
    report
}

/// Merges `incoming` evidence into `target` without duplicating stable ids or
/// `Observation_Reference`s. Target values, statuses, and notes are never
/// overwritten; only new evidence is added.
pub fn merge_resume(
    target: &mut RunRecord,
    incoming: &RunRecord,
) -> Result<ResumeMergeReport, RunStoreError> {
    if target.session_id != incoming.session_id {
        return Err(RunStoreError::Identity {
            field: "session_id",
            expected: target.session_id.clone(),
            found: incoming.session_id.clone(),
        });
    }
    if target.checklist != incoming.checklist {
        return Err(RunStoreError::Identity {
            field: "checklist",
            expected: format!(
                "{}@{}#{}",
                target.checklist.name, target.checklist.version, target.checklist.sha256
            ),
            found: format!(
                "{}@{}#{}",
                incoming.checklist.name, incoming.checklist.version, incoming.checklist.sha256
            ),
        });
    }

    let mut incoming = incoming.clone();
    dedupe_record(&mut incoming);
    dedupe_record(target);
    let mut report = ResumeMergeReport::default();
    for incoming_step in incoming.steps {
        if let Some(step) = target
            .steps
            .iter_mut()
            .find(|step| step.step_id == incoming_step.step_id)
        {
            merge_step_into_report(step, incoming_step, &mut report);
        } else {
            report.added_steps += 1;
            report.fields.added += incoming_step.fields.len();
            report.annotations.added += incoming_step.annotations.len();
            report.screenshots.added += incoming_step.screenshots.len();
            report.cross_checks.added += incoming_step.cross_checks.len();
            report.anomalies.added += incoming_step.anomalies.len();
            report.gaps.added += incoming_step.gaps.len();
            target.steps.push(incoming_step);
        }
    }
    Ok(report)
}

fn merge_step(target: &mut StepRun, source: StepRun, report: &mut DedupeReport) {
    for (field_id, field) in source.fields {
        target.fields.entry(field_id).or_insert(field);
    }
    target.revisions.extend(source.revisions);
    for annotation in source.annotations {
        if append_annotation_unique(target, annotation) {
        } else {
            report.removed_annotations += 1;
        }
    }
    for screenshot in source.screenshots {
        if append_screenshot_unique(target, screenshot) {
        } else {
            report.removed_screenshots += 1;
        }
    }
    for cross_check in source.cross_checks {
        if append_cross_check_unique(target, cross_check) {
        } else {
            report.removed_cross_checks += 1;
        }
    }
    for anomaly in source.anomalies {
        if append_anomaly_unique(target, anomaly) {
        } else {
            report.removed_anomalies += 1;
        }
    }
    for gap in source.gaps {
        if append_gap_unique(target, gap) {
        } else {
            report.removed_gaps += 1;
        }
    }
    if target.notes.is_empty() {
        target.notes = source.notes;
    }
}

fn merge_step_into_report(target: &mut StepRun, source: StepRun, report: &mut ResumeMergeReport) {
    for (field_id, field) in source.fields {
        match target.fields.entry(field_id) {
            std::collections::btree_map::Entry::Occupied(_) => report.fields.duplicates += 1,
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(field);
                report.fields.added += 1;
            }
        }
    }
    for annotation in source.annotations {
        if append_annotation_unique(target, annotation) {
            report.annotations.added += 1;
        } else {
            report.annotations.duplicates += 1;
        }
    }
    for screenshot in source.screenshots {
        if append_screenshot_unique(target, screenshot) {
            report.screenshots.added += 1;
        } else {
            report.screenshots.duplicates += 1;
        }
    }
    for cross_check in source.cross_checks {
        if append_cross_check_unique(target, cross_check) {
            report.cross_checks.added += 1;
        } else {
            report.cross_checks.duplicates += 1;
        }
    }
    for anomaly in source.anomalies {
        if append_anomaly_unique(target, anomaly) {
            report.anomalies.added += 1;
        } else {
            report.anomalies.duplicates += 1;
        }
    }
    for gap in source.gaps {
        if append_gap_unique(target, gap) {
            report.gaps.added += 1;
        } else {
            report.gaps.duplicates += 1;
        }
    }
}

fn dedupe_step(step: &mut StepRun, report: &mut DedupeReport) {
    for annotation in std::mem::take(&mut step.annotations) {
        if append_annotation_unique(step, annotation) {
        } else {
            report.removed_annotations += 1;
        }
    }
    for screenshot in std::mem::take(&mut step.screenshots) {
        if append_screenshot_unique(step, screenshot) {
        } else {
            report.removed_screenshots += 1;
        }
    }
    for cross_check in std::mem::take(&mut step.cross_checks) {
        if append_cross_check_unique(step, cross_check) {
        } else {
            report.removed_cross_checks += 1;
        }
    }
    for anomaly in std::mem::take(&mut step.anomalies) {
        if append_anomaly_unique(step, anomaly) {
        } else {
            report.removed_anomalies += 1;
        }
    }
    for gap in std::mem::take(&mut step.gaps) {
        if append_gap_unique(step, gap) {
        } else {
            report.removed_gaps += 1;
        }
    }
}

fn observation_equivalent(left: &ObservationReference, right: &ObservationReference) -> bool {
    if left == right {
        return true;
    }
    let left_keys: Vec<TailEvidenceKey> = left.evidence_keys();
    let right_keys: Vec<TailEvidenceKey> = right.evidence_keys();
    !left_keys.is_empty() && left_keys == right_keys
}

fn validate_run_id(run_id: &str) -> Result<(), RunStoreError> {
    companion_path::validate_session_id(run_id).map_err(|error| RunStoreError::InvalidRunId {
        run_id: run_id.to_owned(),
        reason: error.reason().to_owned(),
    })
}

fn is_interrupted_temp_name(name: &str) -> bool {
    name.contains(".tmp")
        && (name.starts_with(RUN_RECORD_FILE) || name.starts_with("run-record.recovery-"))
}

fn complete_record_range(bytes: &[u8], reason: &str) -> companion_run::RecoverableRange {
    let line_count = std::str::from_utf8(bytes).map_or(1, |text| text.lines().count().max(1));
    companion_run::RecoverableRange::new(1, line_count, reason)
}

enum RecordInspection {
    Valid(RunRecord),
    Malformed {
        error: RunRecordError,
        recoverable_range: Option<companion_run::RecoverableRange>,
        recoverable_record: Option<RunRecord>,
    },
}

fn inspect_bytes(bytes: &[u8]) -> RecordInspection {
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            return RecordInspection::Malformed {
                error: RunRecordError::InvalidJson(format!("the file is not UTF-8: {error}")),
                recoverable_range: None,
                recoverable_record: None,
            };
        }
    };
    match RunRecord::parse(text) {
        Ok(record) => RecordInspection::Valid(record),
        Err(error) => {
            let (recoverable_range, recoverable_record) = recover_prefix(text);
            RecordInspection::Malformed {
                error,
                recoverable_range,
                recoverable_record,
            }
        }
    }
}

/// Finds a complete `Run_Record` at the start of a damaged file.
///
/// A truncated write, or a valid record followed by garbage, can still yield a
/// complete leading value. The returned range is reported before the user
/// decides whether to create a recovery record.
fn recover_prefix(text: &str) -> (Option<companion_run::RecoverableRange>, Option<RunRecord>) {
    let mut stream = serde_json::Deserializer::from_str(text).into_iter::<serde_json::Value>();
    if let Some(Ok(value)) = stream.next() {
        let offset = stream.byte_offset();
        if let Ok(record) = RunRecord::from_json_value(value) {
            let end_line = line_for_offset(text, offset);
            let reason = if offset < text.trim_end().len() {
                format!(
                    "the first {end_line} line(s) contain a complete `Run_Record`; trailing content is damaged"
                )
            } else {
                format!("the first {end_line} line(s) contain a complete `Run_Record`")
            };
            return (
                Some(companion_run::RecoverableRange::new(1, end_line, reason)),
                Some(record),
            );
        }
    }

    let lines: Vec<&str> = text.lines().collect();
    let max_end = lines.len().min(MAX_RECOVERY_PREFIX_LINES);
    for end in (1..=max_end).rev() {
        let candidate = lines[..end].join("\n");
        if let Ok(record) = RunRecord::parse(&candidate) {
            return (
                Some(companion_run::RecoverableRange::new(
                    1,
                    end,
                    format!("the first {end} line(s) parse as a complete `Run_Record`"),
                )),
                Some(record),
            );
        }
    }
    (None, None)
}

fn line_for_offset(text: &str, offset: usize) -> usize {
    let prefix = text.get(..offset).unwrap_or(text);
    prefix.bytes().filter(|byte| *byte == b'\n').count() + 1
}

#[cfg(windows)]
fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    let source_wide: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination_wide: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: both pointers are NUL-terminated UTF-16 buffers that remain alive
    // for the call; MoveFileExW does not retain them.
    let result = unsafe {
        MoveFileExW(
            source_wide.as_ptr(),
            destination_wide.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(source, destination)
}

struct UtcParts {
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    millis: u32,
}

fn utc_parts(unix_ms: u64) -> UtcParts {
    let seconds = i64::try_from(unix_ms / 1_000).unwrap_or(i64::MAX);
    let millis = u32::try_from(unix_ms % 1_000).unwrap_or(0);
    let days = seconds.div_euclid(86_400);
    let second_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    UtcParts {
        year,
        month,
        day,
        hour: u32::try_from(second_of_day / 3_600).unwrap_or(0),
        minute: u32::try_from((second_of_day % 3_600) / 60).unwrap_or(0),
        second: u32::try_from(second_of_day % 60).unwrap_or(0),
        millis,
    }
}

/// Days-since-epoch to `(year, month, day)`; Howard Hinnant's
/// `civil_from_days`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    (year + i64::from(month <= 2), month, day)
}

fn format_rfc3339_ms(unix_ms: u64) -> String {
    let parts = utc_parts(unix_ms);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        parts.year, parts.month, parts.day, parts.hour, parts.minute, parts.second, parts.millis
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};

    use iss_logic::companion_checklist::DefinitionId;
    use iss_logic::companion_run::{
        Annotation, CompletionStatus, ObservationRecordRef, ObservationReference,
        PreservedFileKind, RUN_RECORD_FILE, RUN_RECORD_TEMP_FILE, RecoveryError, RunRecord,
        StepRun, WriteStage,
    };
    use serde_json::json;

    use super::*;
    use crate::safety::{SafetyRoots, SessionPaths};

    const SESSION_ID: &str = "20261206T150000Z-3fa2";
    const RUN_ID: &str = "20261206T151000.123Z-1234-0";
    const FIXED_MS: u64 = 1_796_569_800_123;

    struct Fixture {
        temp: tempfile::TempDir,
        paths: SessionPaths,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().expect("temp output root");
            let output = temp.path().join("output");
            let session = output.join(SESSION_ID);
            fs::create_dir_all(&session).expect("session directory");
            let paths = SessionPaths::new(&output, SESSION_ID, &SafetyRoots::from_roots(&[], None))
                .expect("valid session paths");
            Self { temp, paths }
        }

        fn store(&self) -> RunStore {
            RunStore::with_sources(
                self.paths.clone(),
                RUN_ID,
                || RunTimestamp::from_unix_ms(FIXED_MS),
                FsRunStoreIo::default(),
            )
            .expect("store")
        }

        fn temp_path(&self) -> &Path {
            self.temp.path()
        }
    }

    fn definition() -> DefinitionId {
        DefinitionId {
            name: "inventory_layout".to_owned(),
            version: 1,
            schema: 1,
            sha256: "abc123".to_owned(),
        }
    }

    fn record() -> RunRecord {
        let mut record = RunRecord::new(
            RUN_ID,
            SESSION_ID,
            definition(),
            "inventory_layout",
            "0.1.0",
            "2026-12-06T15:10:00.123Z",
        );
        let mut step = StepRun::new("stable-world");
        step.status = CompletionStatus::InProgress;
        record.steps.push(step);
        record
    }

    fn reference() -> ObservationReference {
        ObservationReference::new(
            SESSION_ID,
            "inventory_snapshot",
            "inventory_layout",
            "observation",
        )
        .with_record(ObservationRecordRef::new(42, 43, "2026-12-06T15:02:03.456Z").with_id(3_u64))
        .with_marker(companion_run::MarkerReference::new(40, 41, 4))
    }

    fn read_record(path: &Path) -> RunRecord {
        RunRecord::parse(&fs::read_to_string(path).expect("record text")).expect("valid record")
    }

    fn validate_run_id_error(error: &companion_path::PathError) -> RunStoreError {
        RunStoreError::InvalidRunId {
            run_id: error.path().to_owned(),
            reason: error.reason().to_owned(),
        }
    }

    #[test]
    fn successful_save_writes_complete_record_and_removes_temp() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let record = record();

        let outcome = store.save(&record);
        assert!(outcome.is_saved(), "{:?}", outcome.error);
        assert_eq!(outcome.in_memory(), &record);
        assert_eq!(outcome.current_record(), Some(&record));
        assert!(outcome.saved_at.is_some());
        assert_eq!(
            read_record(&store.run_paths().record_path()),
            record,
            "the complete record must be current"
        );
        assert!(
            !store.run_paths().temp_path().exists(),
            "a successful replace removes the temp file"
        );
    }

    #[test]
    fn failed_replace_keeps_old_record_and_in_memory_for_retry() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let old = record();
        assert!(store.save(&old).is_saved());

        let mut new = old.clone();
        new.touch("2026-12-06T15:20:00.000Z");
        new.steps[0].notes = "new note".to_owned();

        let failing = store.with_replacer(|_source: &Path, _destination: &Path| {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected replace failure",
            ))
        });
        let outcome = failing.save(&new);
        assert!(outcome.is_unsaved());
        assert_eq!(outcome.failed_stage(), Some(WriteStage::Replace));
        assert_eq!(outcome.current_record(), Some(&old));
        assert_eq!(outcome.in_memory(), &new);
        assert_eq!(
            read_record(&failing.run_paths().record_path()),
            old,
            "the old complete record must remain current"
        );
        assert!(
            failing.run_paths().temp_path().is_file(),
            "the interrupted temp file must be preserved"
        );

        let retry = failing.with_replacer(PlatformAtomicReplace);
        let outcome = retry.save(&new);
        assert!(outcome.is_saved(), "{:?}", outcome.error);
        assert_eq!(read_record(&retry.run_paths().record_path()), new);
        assert!(
            retry.run_paths().temp_path().is_file(),
            "the earlier interrupted temp file must not be overwritten"
        );
    }

    #[test]
    fn malformed_current_and_temp_are_preserved_and_recovery_needs_confirmation() {
        let fixture = Fixture::new();
        let store = fixture.store();
        fs::create_dir_all(store.run_paths().run_dir()).expect("run dir");
        let current_path = store.run_paths().record_path();
        let temp_path = store.run_paths().temp_path();
        let damaged_current = b"{ definitely not json";
        let damaged_temp = b"{\"schema\":1,\"run_id\":\"run-1\"}";
        fs::write(&current_path, damaged_current).expect("damaged current");
        fs::write(&temp_path, damaged_temp).expect("damaged temp");

        let loaded = store.load().expect("load");
        assert!(matches!(loaded.current, CurrentRecord::Malformed(_)));
        assert_eq!(loaded.temp_files.len(), 1);
        assert!(loaded.recovery_plan.requires_confirmation());
        assert!(
            loaded
                .recovery_plan
                .preserved(PreservedFileKind::MalformedRecord)
                .is_some()
        );
        assert!(
            loaded
                .recovery_plan
                .preserved(PreservedFileKind::InterruptedTemp)
                .is_some()
        );
        assert_eq!(
            fs::read(&current_path).expect("current"),
            damaged_current,
            "load must not modify the damaged current record"
        );
        assert_eq!(
            fs::read(&temp_path).expect("temp"),
            damaged_temp,
            "load must not modify the interrupted temp"
        );

        let mut plan = loaded.recovery_plan.clone();
        assert_eq!(
            store.recover(&plan, &record()).expect_err("unconfirmed"),
            RunStoreError::Recovery(RecoveryError::ConfirmationRequired)
        );
        plan.confirm();
        let outcome = store.recover(&plan, &record()).expect("confirmed recovery");
        assert!(outcome.is_saved(), "{:?}", outcome.error);
        assert!(outcome.recovery_path.is_file());
        assert!(
            outcome
                .recovery_path
                .file_name()
                .expect("name")
                .to_string_lossy()
                .starts_with("run-record.recovery-")
        );
        assert_eq!(
            fs::read(&current_path).expect("current"),
            damaged_current,
            "recovery must leave the damaged current record in place"
        );
        assert_eq!(
            fs::read(&temp_path).expect("temp"),
            damaged_temp,
            "recovery must leave the interrupted temp in place"
        );
    }

    #[test]
    fn reports_recoverable_prefix_without_replaying_trailing_damage() {
        let fixture = Fixture::new();
        let store = fixture.store();
        fs::create_dir_all(store.run_paths().run_dir()).expect("run dir");
        let record = record();
        let damaged = format!("{}\n{{\"trailing\":true}}", record.to_json().expect("json"));
        fs::write(store.run_paths().record_path(), damaged).expect("damaged current");

        let loaded = store.load().expect("load");
        let CurrentRecord::Malformed(damaged) = &loaded.current else {
            panic!("expected a malformed current record");
        };
        let range = damaged
            .recoverable_range
            .as_ref()
            .expect("recoverable prefix");
        assert_eq!(range.start_line, 1);
        assert_eq!(range.end_line, 1);
        assert_eq!(damaged.recoverable_record.as_ref(), Some(&record));
        assert_eq!(loaded.recoverable_record(), Some(record));
    }

    #[test]
    fn resume_dedupes_stable_ids_and_observation_references() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let mut record = record();
        let reference = reference();
        let step = &mut record.steps[0];
        step.add_annotation(Annotation::new(
            "a-1".to_owned(),
            "same label".to_owned(),
            reference.clone(),
        ));
        step.add_annotation(Annotation::new(
            "a-2".to_owned(),
            "same label".to_owned(),
            reference.clone(),
        ));
        step.add_annotation(Annotation::new(
            "a-1".to_owned(),
            "different id/value".to_owned(),
            reference.clone(),
        ));
        step.add_annotation(Annotation::new(
            "a-3".to_owned(),
            "different label".to_owned(),
            reference,
        ));
        assert!(store.save(&record).is_saved());

        let resumed = store.resume().expect("resume");
        assert_eq!(resumed.record.steps[0].annotations.len(), 2);
        assert_eq!(resumed.dedupe.removed_annotations, 2);
        assert_eq!(
            resumed.record.steps[0]
                .annotations
                .iter()
                .map(|annotation| annotation.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a-1", "a-3"]
        );
    }

    #[test]
    fn resume_merge_uses_stable_ids_and_observation_references() {
        let mut target = record();
        target.steps[0].add_annotation(Annotation::new(
            "a-1".to_owned(),
            "same label".to_owned(),
            reference(),
        ));
        let mut incoming = record();
        incoming.steps[0].add_annotation(Annotation::new(
            "a-2".to_owned(),
            "same label".to_owned(),
            reference(),
        ));
        incoming.steps[0].add_annotation(Annotation::new(
            "a-3".to_owned(),
            "new label".to_owned(),
            reference(),
        ));

        let report = merge_resume(&mut target, &incoming).expect("merge");
        assert_eq!(target.steps[0].annotations.len(), 2);
        assert_eq!(report.annotations.added, 1);
        assert_eq!(report.annotations.duplicates, 1);
    }

    #[test]
    fn generated_run_ids_are_unique_safe_path_components() {
        let mut generator =
            RunIdGenerator::with_parts(|| RunTimestamp::from_unix_ms(FIXED_MS), 1234, 0);
        let first = generator.next_id();
        let second = generator.next_id();
        assert_ne!(first, second);
        assert!(first.ends_with("-1234-0"), "{first}");
        assert!(second.ends_with("-1234-1"), "{second}");
        assert!(companion_path::validate_session_id(&first).is_ok());

        let fixture = Fixture::new();
        let run_paths = RunPaths::new(&fixture.paths, &first).expect("run paths");
        assert_eq!(
            run_paths.run_dir(),
            fixture.paths.session_dir().join("companion").join(&first)
        );
        assert_eq!(
            run_paths.relative_record(),
            format!("companion/{first}/{RUN_RECORD_FILE}")
        );
    }

    #[test]
    fn save_refuses_a_record_from_another_run_without_touching_disk() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let mut wrong = record();
        wrong.run_id = "another-run".to_owned();

        let outcome = store.save(&wrong);
        assert!(outcome.is_unsaved());
        assert!(matches!(
            outcome.error,
            Some(RunStoreError::Identity {
                field: "run_id",
                ..
            })
        ));
        assert!(!store.run_paths().run_dir().exists());
    }

    #[test]
    fn save_refuses_to_overwrite_a_malformed_current_record() {
        let fixture = Fixture::new();
        let store = fixture.store();
        fs::create_dir_all(store.run_paths().run_dir()).expect("run dir");
        let current_path = store.run_paths().record_path();
        fs::write(&current_path, b"{broken").expect("damaged");

        let outcome = store.save(&record());
        assert!(outcome.is_unsaved());
        assert!(matches!(
            outcome.error,
            Some(RunStoreError::RecoveryRequired { .. })
        ));
        assert!(outcome.recovery_plan.is_some());
        assert_eq!(
            fs::read(&current_path).expect("current"),
            b"{broken",
            "the malformed current record must remain in place"
        );
    }

    #[test]
    fn recovery_record_is_not_written_without_confirmation() {
        let fixture = Fixture::new();
        let store = fixture.store();
        fs::create_dir_all(store.run_paths().run_dir()).expect("run dir");
        fs::write(store.run_paths().temp_path(), b"partial").expect("temp");
        let loaded = store.load().expect("load");
        let plan = loaded.recovery_plan.clone();
        assert!(plan.requires_confirmation());

        let before = fs::read_dir(store.run_paths().run_dir())
            .expect("dir")
            .count();
        let error = store.recover(&plan, &record()).expect_err("unconfirmed");
        assert_eq!(
            error,
            RunStoreError::Recovery(RecoveryError::ConfirmationRequired)
        );
        let after = fs::read_dir(store.run_paths().run_dir())
            .expect("dir")
            .count();
        assert_eq!(before, after, "no recovery file may be created");
    }

    #[test]
    fn confirmed_recovery_record_can_be_resumed_explicitly() {
        let fixture = Fixture::new();
        let store = fixture.store();
        fs::create_dir_all(store.run_paths().run_dir()).expect("run dir");
        fs::write(store.run_paths().record_path(), b"{broken").expect("damaged");
        let loaded = store.load().expect("load");
        let mut plan = loaded.recovery_plan.clone();
        plan.confirm();

        let outcome = store.recover(&plan, &record()).expect("recovery");
        assert!(outcome.is_saved(), "{:?}", outcome.error);
        let resumed = store
            .resume_from(outcome.in_memory().clone())
            .expect("explicit recovery resume");
        assert_eq!(resumed.record, record());
        assert!(
            store.resume().is_err(),
            "the damaged current record must not be silently replaced"
        );
    }

    #[test]
    fn valid_interrupted_temp_reports_full_recoverable_range() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let record = record();
        assert!(store.save(&record).is_saved());
        fs::write(
            store.run_paths().temp_path(),
            record.to_json().expect("json"),
        )
        .expect("temp");

        let loaded = store.load().expect("load");
        let temp = &loaded.temp_files[0];
        let range = temp.recoverable_range().expect("recoverable range");
        assert_eq!(range.start_line, 1);
        assert_eq!(range.end_line, 1);
        assert!(
            loaded.recovery_plan.recoverable_range.is_some(),
            "the plan must report the recoverable temp range"
        );
    }

    #[test]
    fn recovery_temp_is_preserved_as_interrupted_evidence() {
        let fixture = Fixture::new();
        let store = fixture.store();
        fs::create_dir_all(store.run_paths().run_dir()).expect("run dir");
        let recovery_temp = store
            .run_paths()
            .run_dir()
            .join("run-record.recovery-20261206T151000Z.json.tmp");
        fs::write(&recovery_temp, b"partial recovery").expect("recovery temp");

        let loaded = store.load().expect("load");
        assert_eq!(loaded.temp_files.len(), 1);
        assert_eq!(loaded.temp_files[0].path, recovery_temp);
        assert!(loaded.recovery_plan.requires_confirmation());
        assert_eq!(
            fs::read(&recovery_temp).expect("recovery temp"),
            b"partial recovery"
        );
    }

    #[test]
    fn timestamp_format_matches_run_and_recovery_names() {
        let timestamp = RunTimestamp::from_unix_ms(FIXED_MS);
        assert_eq!(timestamp.id_stamp(), "20261206T151000.123Z");
        assert_eq!(timestamp.recovery_stamp(), "20261206T151000Z");
        assert_eq!(timestamp.text, "2026-12-06T15:10:00.123Z");
    }

    #[test]
    fn recovery_file_name_uses_authorized_run_directory() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let (path, relative) = store.unique_recovery_path().expect("recovery path");
        assert_eq!(
            path.parent(),
            Some(store.run_paths().run_dir()),
            "recovery records stay in the run directory"
        );
        assert!(path.starts_with(fixture.paths.session_dir()));
        assert!(relative.starts_with("companion/"));
        assert!(
            Path::new(&relative)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        );
    }

    #[test]
    fn save_is_atomic_at_every_injected_replace_failure() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let old = record();
        assert!(store.save(&old).is_saved());
        let mut new = old.clone();
        new.steps[0].notes = "changed".to_owned();

        let failing = store
            .with_replacer(|_source: &Path, _destination: &Path| Err(io::Error::other("injected")));
        let outcome = failing.save(&new);
        assert_eq!(outcome.status(), SaveStatus::Unsaved);
        assert_eq!(outcome.temp_file(), TempFileState::Complete);
        assert_eq!(outcome.current_record(), Some(&old));
        assert_eq!(outcome.in_memory(), &new);
        assert!(outcome.saved_at.is_none());
        assert!(matches!(outcome.error, Some(RunStoreError::Io { .. })));
        assert_eq!(read_record(&failing.run_paths().record_path()), old);
    }

    #[test]
    fn resume_missing_or_malformed_does_not_use_temp_silently() {
        let fixture = Fixture::new();
        let store = fixture.store();
        assert_eq!(
            store.resume().expect_err("missing"),
            RunStoreError::NoRunRecord
        );

        fs::create_dir_all(store.run_paths().run_dir()).expect("run dir");
        fs::write(
            store.run_paths().temp_path(),
            record().to_json().expect("json"),
        )
        .expect("temp");
        assert_eq!(
            store.resume().expect_err("no current"),
            RunStoreError::NoRunRecord,
            "a temp file is interrupted evidence, not an automatic resume"
        );
        let loaded = store.load().expect("load");
        assert!(loaded.recoverable_record().is_some());
    }

    #[test]
    fn merge_resume_rejects_a_different_checklist_identity() {
        let mut target = record();
        let mut incoming = record();
        incoming.checklist.version = 2;
        let error = merge_resume(&mut target, &incoming).expect_err("identity mismatch");
        assert!(matches!(
            error,
            RunStoreError::Identity {
                field: "checklist",
                ..
            }
        ));
        assert_eq!(target.steps.len(), 1);
    }

    #[test]
    fn save_writes_only_inside_the_session_run_directory() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let mut record = record();
        let mut extra = StepRun::new("another-step");
        extra.notes.push_str("note");
        record.steps.push(extra);
        assert!(store.save(&record).is_saved());
        let record_path = store.run_paths().record_path();
        assert!(record_path.starts_with(fixture.paths.session_dir()));
        assert!(record_path.ends_with(Path::new(RUN_ID).join(RUN_RECORD_FILE)));
        let entries: Vec<PathBuf> = fs::read_dir(store.run_paths().run_dir())
            .expect("dir")
            .map(|entry| entry.expect("entry").path())
            .collect();
        assert_eq!(entries, vec![record_path]);
    }

    #[test]
    fn save_does_not_write_when_record_references_are_not_relative() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let mut record = record();
        record.session_log = "../session.jsonl".to_owned();
        let outcome = store.save(&record);
        assert!(outcome.is_unsaved());
        assert!(matches!(
            outcome.error,
            Some(RunStoreError::InvalidReference { .. })
        ));
        assert!(!store.run_paths().run_dir().exists());
    }

    #[test]
    fn load_reports_valid_current_and_interrupted_temp_without_writing() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let record = record();
        assert!(store.save(&record).is_saved());
        let temp_path = store.run_paths().temp_path();
        fs::write(&temp_path, record.to_json().expect("json")).expect("temp");
        let before = fs::read(&temp_path).expect("temp bytes");

        let loaded = store.load().expect("load");
        assert_eq!(loaded.record(), Some(&record));
        assert_eq!(loaded.temp_files.len(), 1);
        assert!(matches!(
            loaded.temp_files[0].inspection,
            TempInspection::Valid(_)
        ));
        assert!(loaded.recovery_plan.requires_confirmation());
        assert_eq!(fs::read(&temp_path).expect("temp bytes"), before);
    }

    #[test]
    fn merge_resume_adds_new_steps_without_overwriting_existing_values() {
        let mut target = record();
        target.steps[0].notes = "target notes".to_owned();
        target.steps[0].set_field(
            "field",
            json!("target"),
            companion_run::Provenance::User,
            "2026-12-06T15:11:00Z",
            None,
        );
        let mut incoming = record();
        incoming.steps[0].notes = "incoming notes".to_owned();
        incoming.steps[0].set_field(
            "field",
            json!("incoming"),
            companion_run::Provenance::User,
            "2026-12-06T15:12:00Z",
            None,
        );
        incoming.steps.push(StepRun::new("new-step"));
        incoming.steps[1].notes = "new step notes".to_owned();

        let report = merge_resume(&mut target, &incoming).expect("merge");
        assert_eq!(report.added_steps, 1);
        assert_eq!(report.fields.duplicates, 1);
        assert_eq!(target.steps[0].notes, "target notes");
        assert_eq!(
            target.steps[0]
                .fields
                .get("field")
                .map(|field| &field.value),
            Some(&json!("target"))
        );
        assert_eq!(target.steps[1].notes, "new step notes");
    }

    #[test]
    fn recovery_write_failure_keeps_old_current_and_temp_untouched() {
        let fixture = Fixture::new();
        let store = fixture.store();
        fs::create_dir_all(store.run_paths().run_dir()).expect("run dir");
        let current_path = store.run_paths().record_path();
        let temp_path = store.run_paths().temp_path();
        fs::write(&current_path, b"{broken").expect("current");
        fs::write(&temp_path, b"partial").expect("temp");
        let mut plan = store.load().expect("load").recovery_plan;
        plan.confirm();

        let failing = store
            .with_replacer(|_source: &Path, _destination: &Path| Err(io::Error::other("injected")));
        let outcome = failing.recover(&plan, &record()).expect("recovery attempt");
        assert!(outcome.is_unsaved());
        assert_eq!(
            fs::read(&current_path).expect("current"),
            b"{broken",
            "a failed recovery write must not touch the current record"
        );
        assert_eq!(
            fs::read(&temp_path).expect("temp"),
            b"partial",
            "a failed recovery write must not touch the interrupted temp"
        );
        assert!(outcome.error.is_some());
    }

    #[test]
    fn failure_before_write_reports_unsaved_without_temp_state() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let mut record = record();
        record.run_id = "other-run".to_owned();
        let outcome = store.save(&record);
        assert!(outcome.is_unsaved());
        assert_eq!(outcome.failed_stage(), None);
        assert_eq!(outcome.temp_file(), TempFileState::Absent);
        assert!(outcome.saved_at.is_none());
        assert_eq!(outcome.in_memory().run_id, "other-run");
    }

    #[test]
    fn recovery_path_never_overwrites_an_existing_recovery_record() {
        let fixture = Fixture::new();
        let store = fixture.store();
        fs::create_dir_all(store.run_paths().run_dir()).expect("run dir");
        let first = store.unique_recovery_path().expect("first");
        fs::write(&first.0, b"existing").expect("existing recovery");
        let second = store.unique_recovery_path().expect("second");
        assert_ne!(first.0, second.0);
        assert!(second.0.starts_with(fixture.paths.session_dir()));
    }

    #[test]
    fn load_reports_valid_current_and_temp_files_in_name_order() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let record = record();
        assert!(store.save(&record).is_saved());
        let base = store.run_paths().temp_path();
        fs::write(&base, record.to_json().expect("json")).expect("temp");
        fs::write(
            store
                .run_paths()
                .run_dir()
                .join(format!("{RUN_RECORD_TEMP_FILE}.20261206T151000.123Z-0")),
            b"partial",
        )
        .expect("alternate temp");

        let loaded = store.load().expect("load");
        assert_eq!(loaded.temp_files.len(), 2);
        assert_eq!(loaded.temp_files[0].path, base);
        assert!(
            loaded.temp_files[1]
                .path
                .file_name()
                .expect("name")
                .to_string_lossy()
                .starts_with(RUN_RECORD_TEMP_FILE)
        );
    }

    #[test]
    fn save_after_recovery_plan_still_requires_explicit_recovery() {
        let fixture = Fixture::new();
        let store = fixture.store();
        fs::create_dir_all(store.run_paths().run_dir()).expect("run dir");
        let current_path = store.run_paths().record_path();
        fs::write(&current_path, b"{broken").expect("damaged");
        let loaded = store.load().expect("load");
        let mut plan = loaded.recovery_plan.clone();
        plan.confirm();
        let outcome = store.recover(&plan, &record()).expect("recovery");
        assert!(outcome.is_saved());

        let save = store.save(&record());
        assert!(save.is_unsaved());
        assert!(matches!(
            save.error,
            Some(RunStoreError::RecoveryRequired { .. })
        ));
        assert_eq!(fs::read(&current_path).expect("current"), b"{broken");
    }

    #[test]
    fn dedupe_keeps_distinct_screenshots_on_the_same_observation() {
        let mut record = record();
        let step = &mut record.steps[0];
        for (id, path) in [("s-1", "a.png"), ("s-2", "b.png")] {
            let mut screenshot = ScreenshotEvidence::new(
                id.to_owned(),
                format!("companion/{RUN_ID}/screenshots/{path}"),
                "2026-12-06T15:12:00Z".to_owned(),
                10,
                companion_run::ScreenshotFormat::Png,
            );
            screenshot.reference = Some(reference());
            step.add_screenshot(screenshot);
        }
        let report = dedupe_record(&mut record);
        assert!(report.is_clean());
        assert_eq!(record.steps[0].screenshots.len(), 2);
    }

    #[test]
    fn run_store_error_display_names_the_failed_operation() {
        let error = RunStoreError::from_io(
            "write temp file",
            Path::new("run-record.json.tmp"),
            &io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        );
        let text = error.to_string();
        assert!(text.contains("write temp file"));
        assert!(text.contains("run-record.json.tmp"));
        assert!(text.contains("denied"));

        let error = validate_run_id_error(
            &companion_path::validate_session_id("../escape").expect_err("invalid"),
        );
        assert!(matches!(error, RunStoreError::InvalidRunId { .. }));
    }

    fn screenshot_association() -> ScreenshotAssociation {
        ScreenshotAssociation::new("stable-world", reference())
            .expect("association")
            .with_prompt("stable-world-grid")
            .with_caption("Stable-world grid")
    }

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder as _;

        let pixels = vec![0x7f_u8; (width * height * 4) as usize];
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&pixels, width, height, image::ExtendedColorType::Rgba8)
            .expect("encode png");
        bytes
    }

    fn jpeg_bytes(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder as _;

        let pixels = vec![0x7f_u8; (width * height * 3) as usize];
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .write_image(&pixels, width, height, image::ExtendedColorType::Rgb8)
            .expect("encode jpeg");
        bytes
    }

    fn write_source(directory: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = directory.join(name);
        fs::write(&path, bytes).expect("source fixture");
        path
    }

    #[test]
    fn file_import_copies_readonly_source_and_records_metadata() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let source = write_source(fixture.temp_path(), "Grid (1).png", &png_bytes(2, 3));
        let modified =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let file = fs::OpenOptions::new()
            .write(true)
            .open(&source)
            .expect("source for timestamp");
        file.set_modified(modified)
            .expect("set source modified time");
        drop(file);

        let before = fs::metadata(&source).expect("source metadata");
        let before_created = before.created().ok();
        let before_modified = before.modified().expect("modified");
        let before_bytes = fs::read(&source).expect("source bytes");

        let outcome = store.import_file("s-1", screenshot_association(), &source);
        let saved = match &outcome {
            ScreenshotImportOutcome::Saved(saved) => saved,
            ScreenshotImportOutcome::Failed(failed) => panic!("import failed: {}", failed.error),
        };
        assert_eq!(saved.evidence.id, "s-1");
        assert_eq!(saved.evidence.source, "Grid (1).png");
        assert!(saved.evidence.source_modified_at.is_some());
        assert_eq!(
            saved.evidence.imported_at,
            RunTimestamp::from_unix_ms(FIXED_MS).text
        );
        assert_eq!(saved.evidence.byte_length, before_bytes.len() as u64);
        assert_eq!(saved.evidence.format, ScreenshotFormat::Png);
        assert_eq!(saved.evidence.caption.as_deref(), Some("Stable-world grid"));
        assert_eq!(
            saved.evidence.prompt_id.as_deref(),
            Some("stable-world-grid")
        );
        assert_eq!(saved.evidence.reference, Some(reference()));
        assert_eq!(saved.preview.width, 2);
        assert_eq!(saved.preview.height, 3);
        assert_eq!(saved.preview.relative_path, saved.evidence.relative_path);
        assert_eq!(saved.step_id(), "stable-world");
        assert!(
            saved
                .evidence
                .relative_path
                .starts_with(&format!("companion/{RUN_ID}/screenshots/"))
        );
        assert_eq!(
            fs::read(&saved.destination).expect("saved bytes"),
            before_bytes
        );

        let after = fs::metadata(&source).expect("source metadata");
        assert_eq!(fs::read(&source).expect("source bytes"), before_bytes);
        assert_eq!(after.modified().expect("modified"), before_modified);
        assert_eq!(after.created().ok(), before_created);
    }

    #[test]
    fn jpeg_source_is_copied_with_jpg_extension() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let source = write_source(fixture.temp_path(), "photo.jpeg", &jpeg_bytes(4, 5));
        let saved = match store.import_file("s-1", screenshot_association(), &source) {
            ScreenshotImportOutcome::Saved(saved) => saved,
            ScreenshotImportOutcome::Failed(failed) => panic!("import failed: {}", failed.error),
        };
        assert_eq!(saved.evidence.format, ScreenshotFormat::Jpeg);
        assert_eq!(saved.preview.width, 4);
        assert_eq!(saved.preview.height, 5);
        assert!(
            saved
                .destination
                .extension()
                .is_some_and(|ext| ext == "jpg")
        );
    }

    #[test]
    fn garbage_and_oversized_dimensions_create_no_file_or_evidence() {
        let fixture = Fixture::new();
        let store = fixture.store();

        let garbage = write_source(fixture.temp_path(), "garbage.png", b"not an image");
        let outcome = store.import_file("s-garbage", screenshot_association(), &garbage);
        let failed = match &outcome {
            ScreenshotImportOutcome::Failed(failed) => failed,
            ScreenshotImportOutcome::Saved(_) => panic!("garbage must fail"),
        };
        assert!(matches!(
            failed.error,
            ScreenshotImportError::UnsupportedFormat { .. }
        ));
        assert!(failed.failure.reference.is_some());
        assert!(outcome.evidence().is_none());

        let oversized = write_source(fixture.temp_path(), "wide.png", &png_bytes(8_193, 1));
        let outcome = store.import_file("s-wide", screenshot_association(), &oversized);
        assert!(matches!(
            outcome.error(),
            Some(ScreenshotImportError::DimensionsTooLarge { .. })
        ));
        assert!(
            !store
                .run_paths()
                .run_dir()
                .join(SCREENSHOT_DIRECTORY)
                .exists()
        );
    }

    struct FakeClipboard {
        result: Result<RgbaImage, ClipboardImageError>,
        reads: std::cell::Cell<u32>,
    }

    impl ClipboardImages for FakeClipboard {
        fn paste_image(&self) -> Result<RgbaImage, ClipboardImageError> {
            self.reads.set(self.reads.get() + 1);
            self.result.clone()
        }
    }

    #[test]
    fn clipboard_is_read_only_by_explicit_paste_and_encoded_as_png() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let image = RgbaImage::new(2, 2, vec![9; 16]).expect("rgba");
        let clipboard = FakeClipboard {
            result: Ok(image),
            reads: std::cell::Cell::new(0),
        };
        assert_eq!(clipboard.reads.get(), 0, "no background read");

        let saved = match store.import_clipboard("s-clip", screenshot_association(), &clipboard) {
            ScreenshotImportOutcome::Saved(saved) => saved,
            ScreenshotImportOutcome::Failed(failed) => panic!("import failed: {}", failed.error),
        };
        assert_eq!(clipboard.reads.get(), 1);
        assert_eq!(saved.evidence.source, "clipboard");
        assert_eq!(saved.evidence.source_modified_at, None);
        assert_eq!(saved.evidence.format, ScreenshotFormat::Png);
        assert_eq!(saved.preview.width, 2);
        assert_eq!(saved.preview.height, 2);
        let decoded = image::ImageReader::open(&saved.destination)
            .expect("open saved clipboard image")
            .decode()
            .expect("decode saved clipboard image");
        assert_eq!(decoded.width(), 2);
        assert_eq!(decoded.height(), 2);
    }

    #[test]
    fn oversized_clipboard_dimensions_are_rejected_without_a_file() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let image = RgbaImage::new(8_193, 1, vec![0; 8_193 * 4]).expect("rgba");
        let clipboard = FakeClipboard {
            result: Ok(image),
            reads: std::cell::Cell::new(0),
        };
        let outcome = store.import_clipboard("s-clip", screenshot_association(), &clipboard);
        assert_eq!(clipboard.reads.get(), 1);
        assert!(matches!(
            outcome.error(),
            Some(ScreenshotImportError::DimensionsTooLarge { .. })
        ));
        assert!(
            !store
                .run_paths()
                .run_dir()
                .join(SCREENSHOT_DIRECTORY)
                .exists()
        );
    }

    #[test]
    fn destination_collision_retries_next_counter_without_overwriting() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let source_bytes = png_bytes(2, 2);
        let source = write_source(fixture.temp_path(), "collision.png", &source_bytes);
        let source_kind = ScreenshotSource::file("collision.png", None).expect("source");
        let now = RunTimestamp::from_unix_ms(FIXED_MS);
        let occupied_plan = ScreenshotPlan::new(
            RUN_ID,
            0,
            FIXED_MS,
            now.text.clone(),
            source_kind,
            screenshot_association(),
            ScreenshotFormat::Png,
        )
        .expect("occupied plan");
        let occupied = store
            .run_paths()
            .run_dir()
            .join(SCREENSHOT_DIRECTORY)
            .join(occupied_plan.name().file_name());
        fs::create_dir_all(occupied.parent().expect("parent")).expect("screenshots dir");
        fs::write(&occupied, b"occupied").expect("occupied destination");

        let saved = match store.import_file("s-collision", screenshot_association(), &source) {
            ScreenshotImportOutcome::Saved(saved) => saved,
            ScreenshotImportOutcome::Failed(failed) => panic!("import failed: {}", failed.error),
        };
        assert_eq!(saved.name.counter(), 1);
        assert_ne!(saved.destination, occupied);
        assert_eq!(fs::read(&occupied).expect("occupied"), b"occupied");
        assert_eq!(fs::read(&saved.destination).expect("saved"), source_bytes);
    }

    #[test]
    fn failed_import_does_not_duplicate_or_remove_prior_evidence() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let source = write_source(fixture.temp_path(), "ok.png", &png_bytes(1, 1));
        let mut record = record();
        let first = store.import_file("s-1", screenshot_association(), &source);
        assert!(first.add_to(&mut record));
        assert!(
            !first.add_to(&mut record),
            "retry must not duplicate evidence"
        );

        let garbage = write_source(fixture.temp_path(), "bad.png", b"garbage");
        let failed = store.import_file("s-2", screenshot_association(), &garbage);
        assert!(failed.add_to(&mut record));
        assert!(!failed.add_to(&mut record));
        assert_eq!(record.steps[0].screenshots.len(), 1);
        assert_eq!(record.steps[0].screenshot_failures.len(), 1);
        assert!(failed.evidence().is_none());
    }
}
