//! Incremental `Session_Log` tailing for the external Companion.
//! The module is the pure state machine behind the Companion's live log view:
//! callers feed it the bytes they read (in any chunk sizes), pass an injected
//! clock for staleness, and report file identity/length observations. It never
//! opens a file, reads the clock, or touches the game, saves, or backups.
//!
//! The state machine follows the design's "Incremental log tailing" rules:
//!
//! 1. Only newline-terminated lines are complete. Trailing partial bytes stay
//!    in [`TailState::pending`] until their newline arrives, so a line is never
//!    classified before it is complete.
//! 2. A complete line that is invalid JSON or lacks required record fields
//!    records an integrity error at its 1-based line and processing continues
//!    with later lines.
//! 3. The first line must be a `header` record with `seq = 0`, `probe =
//!    "session"`, and every required header field. Header session ids are
//!    checked against caller-supplied expectations.
//! 4. Sequence numbers must be strictly increasing. Every violation records
//!    the line and both sequence values; the first is retained separately.
//! 5. A valid close record sets [`TailState::closed`], stores its end time and
//!    declared observation count, and never implies a `probe-check` result.
//!    Records after close are integrity anomalies.
//! 6. Integrity counters distinguish `error`, `anomaly`, `layout_unverified`,
//!    `skipped-hook`, and `dropped` records from malformed and out-of-order
//!    lines. Skipped hooks never count as observations.
//! 7. [`TailStatus`] is `waiting`, `live`, `paused`, `stale`, `malformed`,
//!    `truncated`, or `closed`, always accompanied by text and the last-update
//!    time in [`TailStatusReport`].
//! 8. Length shrinkage, replacement, or unreadability stops continuous
//!    updates, records the affected byte/line range, and preserves every
//!    already parsed record. [`TailState::rescan`] starts a new read
//!    generation; evidence keys remain deduplicated by session id, selector,
//!    sequence, and stable observation id.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::companion_session::{SESSION_METADATA_SCHEMA, SessionHeader};
use crate::session_log::{Record, RecordBody};

/// Default interval after which an open, unchanged log is reported `stale`.
pub const DEFAULT_STALE_AFTER_MS: u64 = 30_000;

/// Maximum number of raw line bytes retained as error context.
pub const MAX_ERROR_CONTEXT_BYTES: usize = 240;

/// The Companion's live-log state label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TailStatus {
    /// No log bytes or no complete header has arrived yet.
    #[default]
    Waiting,
    /// The log is open, readable, and producing complete records.
    Live,
    /// The user paused the displayed log position.
    Paused,
    /// The open log has produced no new bytes for the configured interval.
    Stale,
    /// A line, the header, or the sequence is malformed.
    Malformed,
    /// The log shrank, was replaced, or became unreadable.
    Truncated,
    /// A valid closing record was observed.
    Closed,
}

impl TailStatus {
    /// The exact status label used by the design and UI.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Live => "live",
            Self::Paused => "paused",
            Self::Stale => "stale",
            Self::Malformed => "malformed",
            Self::Truncated => "truncated",
            Self::Closed => "closed",
        }
    }

    /// Short human-readable status text. The full status report adds the
    /// last-update time and any truncation detail.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Waiting => "waiting for session log",
            Self::Live => "live",
            Self::Paused => "paused",
            Self::Stale => "stale: no new log bytes",
            Self::Malformed => "malformed session log",
            Self::Truncated => "truncated or replaced session log",
            Self::Closed => "closed",
        }
    }

    /// Parses a design status label.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "waiting" => Some(Self::Waiting),
            "live" => Some(Self::Live),
            "paused" => Some(Self::Paused),
            "stale" => Some(Self::Stale),
            "malformed" => Some(Self::Malformed),
            "truncated" => Some(Self::Truncated),
            "closed" => Some(Self::Closed),
            _ => None,
        }
    }

    /// True when the status is one of the terminal evidence states.
    #[must_use]
    pub const fn is_closed_or_truncated(self) -> bool {
        matches!(self, Self::Closed | Self::Truncated)
    }
}

impl fmt::Display for TailStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// An injected clock sample: monotonic milliseconds for staleness plus the
/// RFC 3339 text to show as the last-update time.
///
/// The app supplies both values; the pure module never reads a system clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailTime {
    /// Monotonic milliseconds, used only for elapsed-time comparisons.
    pub unix_ms: u64,
    /// RFC 3339 text for display, when the caller has it.
    pub text: Option<String>,
}

impl TailTime {
    /// Creates a clock sample with display text.
    #[must_use]
    pub fn new(unix_ms: u64, text: impl Into<String>) -> Self {
        Self {
            unix_ms,
            text: Some(text.into()),
        }
    }

    /// Creates a clock sample without display text.
    #[must_use]
    pub const fn from_unix_ms(unix_ms: u64) -> Self {
        Self {
            unix_ms,
            text: None,
        }
    }
}

impl From<u64> for TailTime {
    fn from(unix_ms: u64) -> Self {
        Self::from_unix_ms(unix_ms)
    }
}

impl From<(u64, &str)> for TailTime {
    fn from((unix_ms, text): (u64, &str)) -> Self {
        Self::new(unix_ms, text)
    }
}

impl From<(u64, String)> for TailTime {
    fn from((unix_ms, text): (u64, String)) -> Self {
        Self::new(unix_ms, text)
    }
}

impl From<&TailTime> for TailTime {
    fn from(time: &TailTime) -> Self {
        time.clone()
    }
}

/// Injected tail configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TailConfig {
    /// Elapsed monotonic milliseconds before an open log is `stale`.
    pub stale_after_ms: u64,
}

impl Default for TailConfig {
    fn default() -> Self {
        Self {
            stale_after_ms: DEFAULT_STALE_AFTER_MS,
        }
    }
}

impl TailConfig {
    /// Creates a config with the given stale interval.
    #[must_use]
    pub const fn new(stale_after_ms: u64) -> Self {
        Self { stale_after_ms }
    }
}

/// A half-open byte range, `start..end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

impl ByteRange {
    /// Creates a half-open range. The caller keeps `start <= end`.
    #[must_use]
    pub const fn new(start: u64, end: u64) -> Self {
        Self { start, end }
    }

    /// Number of bytes in the range.
    #[must_use]
    pub const fn len(self) -> u64 {
        self.end.saturating_sub(self.start)
    }

    /// True when the range contains no bytes.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.start >= self.end
    }

    /// True when `offset` is inside the half-open range.
    #[must_use]
    pub const fn contains(self, offset: u64) -> bool {
        self.start <= offset && offset < self.end
    }
}

/// An inclusive 1-based line range affected by truncation or replacement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AffectedLineRange {
    pub start_line: usize,
    pub end_line: usize,
    pub reason: String,
}

impl AffectedLineRange {
    /// Creates an inclusive line range.
    #[must_use]
    pub fn new(start_line: usize, end_line: usize, reason: impl Into<String>) -> Self {
        Self {
            start_line,
            end_line: end_line.max(start_line),
            reason: reason.into(),
        }
    }

    /// True when `line` is inside the inclusive range.
    #[must_use]
    pub const fn contains(&self, line: usize) -> bool {
        self.start_line <= line && line <= self.end_line
    }
}

/// Identity of the file being tailed. The app supplies this from its own
/// read-only file metadata; the pure module never queries the filesystem.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileIdentity {
    /// Volume/device identifier.
    pub volume: u64,
    /// File identifier within the volume.
    pub file_index: u64,
}

impl FileIdentity {
    /// Creates a file identity.
    #[must_use]
    pub const fn new(volume: u64, file_index: u64) -> Self {
        Self { volume, file_index }
    }
}

impl From<(u64, u64)> for FileIdentity {
    fn from((volume, file_index): (u64, u64)) -> Self {
        Self::new(volume, file_index)
    }
}

/// One read-only observation of the log file, supplied by the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileObservation {
    /// Current file identity, when the app can obtain it.
    pub identity: Option<FileIdentity>,
    /// Current byte length, when readable.
    pub len: u64,
    /// False when the app could not read the file.
    pub readable: bool,
}

impl FileObservation {
    /// Creates a readable file observation.
    #[must_use]
    pub fn new(identity: impl Into<FileIdentity>, len: u64) -> Self {
        Self {
            identity: Some(identity.into()),
            len,
            readable: true,
        }
    }

    /// Creates an observation without a known identity.
    #[must_use]
    pub const fn without_identity(len: u64) -> Self {
        Self {
            identity: None,
            len,
            readable: true,
        }
    }

    /// Creates an unreadable observation.
    #[must_use]
    pub fn unreadable(identity: Option<FileIdentity>) -> Self {
        Self {
            identity,
            len: 0,
            readable: false,
        }
    }
}

/// Why continuous tailing stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TruncationReason {
    /// The file length fell below the previously read offset.
    Shrunk,
    /// The file identity changed.
    Replaced,
    /// The file could not be read.
    Unreadable,
}

impl TruncationReason {
    /// Short human-readable reason.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Shrunk => "truncated",
            Self::Replaced => "replaced",
            Self::Unreadable => "unreadable",
        }
    }
}

/// Details of the discontinuity that stopped continuous tailing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TruncationInfo {
    pub reason: TruncationReason,
    pub message: String,
    /// Byte offset reached before the discontinuity.
    pub previous_offset: u64,
    /// New file length when it is known.
    pub new_length: Option<u64>,
    /// File identity before the discontinuity.
    pub previous_identity: Option<FileIdentity>,
    /// Replacement identity, when one was observed.
    pub new_identity: Option<FileIdentity>,
    /// Affected bytes, when the old and new lengths make that meaningful.
    pub byte_range: Option<ByteRange>,
    /// Affected lines, when the tail has line information.
    pub line_ranges: Vec<AffectedLineRange>,
    /// Read generation in which the discontinuity occurred.
    pub generation: u64,
}

/// The extracted, validated `Session_Header` and its location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderState {
    /// No complete first line has arrived.
    Missing,
    /// The first line is a valid header.
    Valid {
        line: usize,
        header: SessionHeader,
        /// Observed session id, repeated for convenience.
        session_id: String,
    },
    /// The first line is malformed or is not a valid header.
    Invalid {
        line: usize,
        reason: String,
        /// Session id if a header record parsed but failed validation.
        session_id: Option<String>,
    },
}

impl HeaderState {
    /// The validated header, when present.
    #[must_use]
    pub const fn header(&self) -> Option<&SessionHeader> {
        match self {
            Self::Valid { header, .. } => Some(header),
            Self::Missing | Self::Invalid { .. } => None,
        }
    }

    /// The session id observed in a parsed header record.
    #[must_use]
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::Valid { session_id, .. } => Some(session_id),
            Self::Invalid { session_id, .. } => session_id.as_deref(),
            Self::Missing => None,
        }
    }

    /// True when the first line was a valid header.
    #[must_use]
    pub const fn is_valid(&self) -> bool {
        matches!(self, Self::Valid { .. })
    }

    /// True when the first line has been processed.
    #[must_use]
    pub const fn is_checked(&self) -> bool {
        !matches!(self, Self::Missing)
    }
}

/// Kind of integrity error located in the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TailErrorKind {
    /// Invalid JSON (including an empty line).
    MalformedJson,
    /// Valid JSON with missing or mistyped record fields.
    InvalidRecord,
    /// The first line is not a valid session header.
    InvalidHeader,
    /// A sequence number is not strictly greater than its predecessor.
    OutOfOrderSequence,
    /// A record appears after the closing record.
    RecordAfterClose,
    /// A second header record appears after the session header.
    UnexpectedHeader,
    /// The header session id disagrees with an expected identity.
    SessionIdentityMismatch,
}

/// One integrity error with its 1-based line and available context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailError {
    pub line: usize,
    pub kind: TailErrorKind,
    pub message: String,
    /// A short lossy excerpt of the offending line, or other available context.
    pub context: Option<String>,
    /// Byte range of the offending line, when known.
    pub byte_range: Option<ByteRange>,
}

impl TailError {
    /// Creates an error.
    #[must_use]
    pub fn new(line: usize, kind: TailErrorKind, message: impl Into<String>) -> Self {
        Self {
            line,
            kind,
            message: message.into(),
            context: None,
            byte_range: None,
        }
    }

    /// Attaches the offending line's byte range and raw context.
    #[must_use]
    pub fn with_context(mut self, byte_range: ByteRange, raw_line: &[u8]) -> Self {
        self.byte_range = Some(byte_range);
        self.context = Some(line_context(raw_line));
        self
    }

    /// True for the two line-parse failure kinds.
    #[must_use]
    pub const fn is_malformed(&self) -> bool {
        matches!(
            self.kind,
            TailErrorKind::MalformedJson | TailErrorKind::InvalidRecord
        )
    }
}

/// Alias for callers that use the design's integrity wording.
pub type IntegrityError = TailError;

/// A sequence-number violation with both values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequenceViolation {
    pub line: usize,
    pub previous_seq: u64,
    pub found_seq: u64,
    pub byte_range: Option<ByteRange>,
}

impl SequenceViolation {
    /// The sequence value on the previous complete record.
    #[must_use]
    pub const fn previous(&self) -> u64 {
        self.previous_seq
    }

    /// The out-of-order value on this line.
    #[must_use]
    pub const fn found(&self) -> u64 {
        self.found_seq
    }
}

/// A close record and the independently observed observation count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseInfo {
    pub line: usize,
    pub seq: u64,
    /// The record's common timestamp.
    pub t: String,
    /// The close record's declared end time.
    pub ended_at: String,
    /// The close record's declared observation count.
    pub observation_count: u64,
    /// Observation records the tail actually parsed before this close.
    pub observed_observations: u64,
}

/// Kind of non-record integrity anomaly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AnomalyKind {
    RecordAfterClose,
    UnexpectedHeader,
    SessionIdentityMismatch,
    Truncated,
    Replaced,
    Unreadable,
}

/// A generated integrity anomaly. This is separate from probe-produced
/// `anomaly` records so counters remain an exact fold over the records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailAnomaly {
    pub line: Option<usize>,
    pub kind: AnomalyKind,
    pub message: String,
    pub byte_range: Option<ByteRange>,
}

/// One parsed record with its location and generation.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordEntry {
    pub line: usize,
    /// Start of the line content (after the previous newline).
    pub byte_start: u64,
    /// End of the line content, excluding its newline.
    pub byte_end: u64,
    pub generation: u64,
    pub after_close: bool,
    pub record: Record,
}

impl RecordEntry {
    /// The record's `kind` string.
    #[must_use]
    pub fn kind_name(&self) -> &'static str {
        self.record.body.kind_name()
    }
}

/// An event emitted while feeding bytes or observing file state.
#[derive(Debug, Clone, PartialEq)]
pub enum TailEvent {
    /// A valid session header was accepted.
    Header { line: usize, record: Record },
    /// A complete record was accepted. Close records also emit
    /// [`Self::Close`] with the stored close state.
    Record { line: usize, record: Record },
    /// An integrity error was located.
    Error(TailError),
    /// A sequence number was not strictly increasing.
    SequenceViolation(SequenceViolation),
    /// A non-record integrity anomaly was observed.
    Anomaly(TailAnomaly),
    /// A valid close record was observed.
    Close(CloseInfo),
    /// Continuous tailing stopped.
    Truncated(TruncationInfo),
    /// A caller-requested rescan started a new read generation.
    Rescan { generation: u64 },
}

impl TailEvent {
    /// The event's record, when it carries one.
    #[must_use]
    pub const fn record(&self) -> Option<&Record> {
        match self {
            Self::Header { record, .. } | Self::Record { record, .. } => Some(record),
            _ => None,
        }
    }

    /// The event's 1-based line, when it carries one.
    #[must_use]
    pub fn line(&self) -> Option<usize> {
        match self {
            Self::Header { line, .. } | Self::Record { line, .. } => Some(*line),
            Self::Error(error) => Some(error.line),
            Self::SequenceViolation(violation) => Some(violation.line),
            Self::Anomaly(anomaly) => anomaly.line,
            Self::Close(close) => Some(close.line),
            Self::Truncated(info) => {
                if info.line_ranges.is_empty() {
                    None
                } else {
                    Some(info.line_ranges[0].start_line)
                }
            }
            Self::Rescan { .. } => None,
        }
    }
}

/// Counters that are an exact fold over the parsed records and the located
/// malformed/out-of-order lines. Skipped hooks are never observations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct IntegrityCounters {
    /// Probe-produced `error` records.
    pub errors: u64,
    /// Probe-produced `anomaly` records.
    pub anomalies: u64,
    /// Observations marked `layout_unverified`.
    pub layout_unverified: u64,
    /// `skipped-hook` records. Never observations.
    pub skipped_hooks: u64,
    /// `dropped` records.
    pub dropped: u64,
    /// Complete lines that are invalid JSON or lack required fields.
    pub malformed: u64,
    /// Parsed records whose sequence is not strictly increasing.
    pub out_of_order: u64,
}

impl IntegrityCounters {
    /// Alias for [`Self::dropped`] using the requirement's wording.
    #[must_use]
    pub const fn dropped_records(self) -> u64 {
        self.dropped
    }

    /// Alias for [`Self::malformed`] using the requirement's wording.
    #[must_use]
    pub const fn malformed_lines(self) -> u64 {
        self.malformed
    }

    /// Alias for [`Self::out_of_order`] using the requirement's wording.
    #[must_use]
    pub const fn out_of_order_lines(self) -> u64 {
        self.out_of_order
    }

    /// All line/record integrity issues, excluding probe `error` and
    /// `anomaly` records, which are observations in their own right.
    #[must_use]
    pub const fn integrity_issues(self) -> u64 {
        self.malformed + self.out_of_order
    }

    /// True when no malformed or out-of-order line was seen.
    #[must_use]
    pub const fn is_clean(self) -> bool {
        self.integrity_issues() == 0
    }
}

/// Stable identity used to deduplicate evidence across read generations.
///
/// The tail does not know a checklist selector, so its own keys use an empty
/// selector. The Companion can construct selector-specific keys with
/// [`Self::for_record`] when resolving `Evidence_Items`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EvidenceKey {
    pub session_id: Option<String>,
    pub selector: String,
    pub seq: u64,
    pub kind: String,
    pub stable_id: Option<String>,
}

impl EvidenceKey {
    /// Builds a key for `record` under `selector`.
    #[must_use]
    pub fn for_record(session_id: Option<&str>, selector: &str, record: &Record) -> Self {
        Self {
            session_id: session_id.map(str::to_owned),
            selector: selector.to_owned(),
            seq: record.seq,
            kind: record.body.kind_name().to_owned(),
            stable_id: stable_record_id(record),
        }
    }
}

/// One archived read generation preserved across a rescan.
#[derive(Debug, Clone, PartialEq)]
pub struct PreservedGeneration {
    pub generation: u64,
    pub records: Vec<Record>,
    /// Dedup keys aligned one-to-one with `records`.
    pub record_keys: Vec<EvidenceKey>,
    pub close: Option<CloseInfo>,
    pub counters: IntegrityCounters,
    pub truncation: Option<TruncationInfo>,
}

/// The status label, display text, and injected last-update time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailStatusReport {
    pub status: TailStatus,
    pub text: String,
    /// RFC 3339 text supplied by the caller, when available.
    pub last_update: Option<String>,
    /// Monotonic time of the last observed byte growth.
    pub last_update_unix_ms: Option<u64>,
}

/// Alias for callers that name the complete status value.
pub type TailStatusView = TailStatusReport;
/// Alias for callers that name the state-label enum.
pub type TailStateKind = TailStatus;

/// The design's `SessionIntegrityState`, assembled from the tail state.
#[derive(Debug, Clone, PartialEq)]
pub struct IntegrityState {
    pub status: TailStatus,
    pub text: String,
    pub last_update: Option<String>,
    pub last_seq: Option<u64>,
    pub close: Option<CloseInfo>,
    pub counters: IntegrityCounters,
    pub line_ranges: Vec<AffectedLineRange>,
    pub generation: u64,
    pub truncated: bool,
    /// Parsed `observation` records; skipped hooks never increment this.
    pub observations: u64,
    /// True when the log has no valid close and is not truncated.
    pub open_or_incomplete: bool,
    /// True only for a clean, header-valid, closed, non-truncated log.
    pub complete: bool,
}

/// Alias for callers that include the tail prefix in the type name.
pub type TailIntegrityState = IntegrityState;

/// Pure incremental JSONL state machine for one `Session_Log`.
#[derive(Debug, Clone)]
pub struct TailState {
    config: TailConfig,
    pending: Vec<u8>,
    complete_bytes: u64,
    bytes_fed: u64,
    read_offset: u64,
    next_line: usize,
    header: HeaderState,
    records: Vec<Record>,
    record_keys: Vec<EvidenceKey>,
    entries: Vec<RecordEntry>,
    errors: Vec<TailError>,
    sequence_violations: Vec<SequenceViolation>,
    anomalies: Vec<TailAnomaly>,
    counters: IntegrityCounters,
    last_seq: Option<u64>,
    close: Option<CloseInfo>,
    closes: Vec<CloseInfo>,
    closed: bool,
    observed_observations: u64,
    paused: bool,
    truncated: Option<TruncationInfo>,
    affected_byte_ranges: Vec<ByteRange>,
    affected_line_ranges: Vec<AffectedLineRange>,
    generation: u64,
    preserved: Vec<PreservedGeneration>,
    evidence_keys: BTreeSet<EvidenceKey>,
    file_identity: Option<FileIdentity>,
    last_file_len: Option<u64>,
    last_activity_ms: Option<u64>,
    last_update: Option<TailTime>,
    expected_session_id: Option<String>,
    expected_directory_name: Option<String>,
}

impl Default for TailState {
    fn default() -> Self {
        Self::new()
    }
}

impl TailState {
    /// Creates an empty tail with the default 30 s stale interval.
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(TailConfig::default())
    }

    /// Creates an empty tail with an injected stale interval.
    #[must_use]
    pub fn with_config(config: TailConfig) -> Self {
        Self {
            config,
            pending: Vec::new(),
            complete_bytes: 0,
            bytes_fed: 0,
            read_offset: 0,
            next_line: 1,
            header: HeaderState::Missing,
            records: Vec::new(),
            record_keys: Vec::new(),
            entries: Vec::new(),
            errors: Vec::new(),
            sequence_violations: Vec::new(),
            anomalies: Vec::new(),
            counters: IntegrityCounters::default(),
            last_seq: None,
            close: None,
            closes: Vec::new(),
            closed: false,
            observed_observations: 0,
            paused: false,
            truncated: None,
            affected_byte_ranges: Vec::new(),
            affected_line_ranges: Vec::new(),
            generation: 0,
            preserved: Vec::new(),
            evidence_keys: BTreeSet::new(),
            file_identity: None,
            last_file_len: None,
            last_activity_ms: None,
            last_update: None,
            expected_session_id: None,
            expected_directory_name: None,
        }
    }

    /// Sets the session id expected from `session.json`.
    pub fn set_expected_session_id(&mut self, session_id: impl Into<String>) {
        self.expected_session_id = Some(session_id.into());
    }

    /// Sets the `Session_Directory` name expected to match the header id.
    pub fn set_expected_directory_name(&mut self, directory_name: impl Into<String>) {
        self.expected_directory_name = Some(directory_name.into());
    }

    /// Builder-style expected directory name.
    #[must_use]
    pub fn with_expected_directory_name(mut self, directory_name: impl Into<String>) -> Self {
        self.set_expected_directory_name(directory_name);
        self
    }
    #[must_use]
    pub fn with_expected_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.set_expected_session_id(session_id);
        self
    }

    /// Feeds bytes without a clock sample. Complete records, errors, counters,
    /// and close state are identical to [`Self::feed_at`]; only staleness and
    /// the last-update time cannot advance.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<TailEvent> {
        self.feed_inner(bytes, None)
    }

    /// Feeds bytes with an injected clock sample.
    pub fn feed_at(&mut self, bytes: &[u8], now: impl Into<TailTime>) -> Vec<TailEvent> {
        let now = now.into();
        if !bytes.is_empty() {
            self.note_activity(&now);
        }
        self.feed_inner(bytes, Some(now))
    }

    /// Alias for [`Self::feed_at`] for callers that name the time explicitly.
    pub fn feed_with_time(&mut self, bytes: &[u8], now: impl Into<TailTime>) -> Vec<TailEvent> {
        self.feed_at(bytes, now)
    }

    /// The trailing bytes that are not yet a complete newline-terminated line.
    #[must_use]
    pub fn pending(&self) -> &[u8] {
        &self.pending
    }

    /// Number of bytes in the pending partial line.
    #[must_use]
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// Byte offset immediately after the last complete line.
    #[must_use]
    pub const fn byte_offset(&self) -> u64 {
        self.complete_bytes
    }

    /// Total bytes accepted in the current generation, including pending.
    #[must_use]
    pub const fn bytes_fed(&self) -> u64 {
        self.bytes_fed
    }

    /// Read offset used for truncation detection.
    #[must_use]
    pub const fn read_offset(&self) -> u64 {
        self.read_offset
    }

    /// The 1-based line number the next complete line will have.
    #[must_use]
    pub const fn next_line(&self) -> usize {
        self.next_line
    }

    /// The current read generation.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Parsed records in the current generation, in file order.
    #[must_use]
    pub fn records(&self) -> &[Record] {
        &self.records
    }

    /// Parsed records with line, byte, and generation context.
    #[must_use]
    pub fn record_entries(&self) -> &[RecordEntry] {
        &self.entries
    }

    /// The header validation state.
    #[must_use]
    pub const fn header_state(&self) -> &HeaderState {
        &self.header
    }

    /// The validated header, when the first line was valid.
    #[must_use]
    pub const fn header(&self) -> Option<&SessionHeader> {
        self.header.header()
    }

    /// The session id observed in the header, when any header parsed.
    #[must_use]
    pub fn session_id(&self) -> Option<&str> {
        self.header.session_id()
    }

    /// The last parsed sequence number, or `None` when no record parsed.
    #[must_use]
    pub const fn last_seq(&self) -> Option<u64> {
        self.last_seq
    }

    /// The first close record, when one was observed.
    #[must_use]
    pub const fn close(&self) -> Option<&CloseInfo> {
        self.close.as_ref()
    }

    /// Every close record, including duplicates after the first.
    #[must_use]
    pub fn closes(&self) -> &[CloseInfo] {
        &self.closes
    }

    /// True when a valid close record was observed.
    #[must_use]
    pub const fn closed(&self) -> bool {
        self.closed
    }

    /// Alias for [`Self::closed`].
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    /// True when the log has no close and is not truncated.
    #[must_use]
    pub const fn open_or_incomplete(&self) -> bool {
        !self.closed && self.truncated.is_none()
    }

    /// True only when a valid header and close exist, no malformed or
    /// out-of-order line was seen, and the log was not truncated.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.closed
            && self.header.is_valid()
            && self.truncated.is_none()
            && self.counters.is_clean()
    }

    /// The close record's declared end time, when closed.
    #[must_use]
    pub fn ended_at(&self) -> Option<&str> {
        self.close.as_ref().map(|close| close.ended_at.as_str())
    }

    /// The close record's declared observation count, when closed.
    #[must_use]
    pub fn close_observation_count(&self) -> Option<u64> {
        self.close.as_ref().map(|close| close.observation_count)
    }

    /// The number of `observation` records parsed before the close.
    #[must_use]
    pub const fn observed_observations(&self) -> u64 {
        self.observed_observations
    }

    /// Exact record/line counters.
    #[must_use]
    pub const fn counters(&self) -> &IntegrityCounters {
        &self.counters
    }

    /// Integrity errors, including malformed lines, header errors, sequence
    /// violations, and records after close.
    #[must_use]
    pub fn errors(&self) -> &[TailError] {
        &self.errors
    }

    /// Alias for [`Self::errors`].
    #[must_use]
    pub fn integrity_errors(&self) -> &[TailError] {
        self.errors()
    }

    /// Malformed-line errors only.
    pub fn malformed_errors(&self) -> impl Iterator<Item = &TailError> {
        self.errors.iter().filter(|error| error.is_malformed())
    }

    /// Probe-produced `error` records with their line context.
    #[must_use]
    pub fn error_records(&self) -> Vec<&RecordEntry> {
        self.entries
            .iter()
            .filter(|entry| matches!(entry.record.body, RecordBody::Error { .. }))
            .collect()
    }

    /// Non-record integrity anomalies.
    #[must_use]
    pub fn anomalies(&self) -> &[TailAnomaly] {
        &self.anomalies
    }

    /// Probe-produced `anomaly` records with their line context.
    #[must_use]
    pub fn anomaly_records(&self) -> Vec<&RecordEntry> {
        self.entries
            .iter()
            .filter(|entry| matches!(entry.record.body, RecordBody::Anomaly { .. }))
            .collect()
    }

    /// Observations marked `layout_unverified`.
    #[must_use]
    pub fn layout_unverified_records(&self) -> Vec<&RecordEntry> {
        self.entries
            .iter()
            .filter(|entry| {
                matches!(
                    entry.record.body,
                    RecordBody::Observation {
                        layout_unverified: Some(true),
                        ..
                    }
                )
            })
            .collect()
    }

    /// `skipped-hook` records. They are never counted as observations.
    #[must_use]
    pub fn skipped_hooks(&self) -> Vec<&RecordEntry> {
        self.entries
            .iter()
            .filter(|entry| matches!(entry.record.body, RecordBody::SkippedHook { .. }))
            .collect()
    }

    /// `dropped` records.
    #[must_use]
    pub fn dropped_records(&self) -> Vec<&RecordEntry> {
        self.entries
            .iter()
            .filter(|entry| matches!(entry.record.body, RecordBody::Dropped { .. }))
            .collect()
    }

    /// Every sequence violation, in line order.
    #[must_use]
    pub fn sequence_violations(&self) -> &[SequenceViolation] {
        &self.sequence_violations
    }

    /// The first sequence violation, which is the one the UI highlights.
    #[must_use]
    pub fn first_out_of_order(&self) -> Option<&SequenceViolation> {
        self.sequence_violations.first()
    }

    /// Every affected line range, including ranges from earlier generations.
    #[must_use]
    pub fn affected_line_ranges(&self) -> &[AffectedLineRange] {
        &self.affected_line_ranges
    }

    /// Alias matching the design's `line_ranges` name.
    #[must_use]
    pub fn line_ranges(&self) -> &[AffectedLineRange] {
        self.affected_line_ranges()
    }

    /// Affected byte ranges, when available.
    #[must_use]
    pub fn affected_byte_ranges(&self) -> &[ByteRange] {
        &self.affected_byte_ranges
    }

    /// The discontinuity that stopped continuous updates, if any.
    #[must_use]
    pub const fn truncation(&self) -> Option<&TruncationInfo> {
        self.truncated.as_ref()
    }

    /// True while parsed records can still be presented as continuous.
    #[must_use]
    pub const fn is_continuous(&self) -> bool {
        self.truncated.is_none()
    }

    /// True when the user paused the displayed log position.
    #[must_use]
    pub const fn is_paused(&self) -> bool {
        self.paused
    }

    /// Pauses the displayed log position. The app continues reading bytes.
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Resumes the displayed log position.
    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// The tail configuration.
    #[must_use]
    pub const fn config(&self) -> TailConfig {
        self.config
    }

    /// The last injected clock sample.
    #[must_use]
    pub const fn last_update(&self) -> Option<&TailTime> {
        self.last_update.as_ref()
    }

    /// Records a last-update time without adding bytes.
    pub fn set_last_update(&mut self, now: impl Into<TailTime>) {
        self.last_update = Some(now.into());
    }

    /// The status at `now`, using the injected clock for staleness.
    pub fn status_at(&self, now: impl Into<TailTime>) -> TailStatus {
        let now = now.into();
        if self.truncated.is_some() {
            return TailStatus::Truncated;
        }
        if self.counters.malformed > 0
            || self.counters.out_of_order > 0
            || matches!(self.header, HeaderState::Invalid { .. })
        {
            return TailStatus::Malformed;
        }
        if self.closed {
            return TailStatus::Closed;
        }
        if self.paused {
            return TailStatus::Paused;
        }
        if !self.header.is_valid() {
            return TailStatus::Waiting;
        }
        if self.is_stale_at(now.unix_ms) {
            return TailStatus::Stale;
        }
        TailStatus::Live
    }

    /// The status using the most recently supplied clock sample.
    #[must_use]
    pub fn status_report(&self) -> TailStatusReport {
        let now = self
            .last_update
            .clone()
            .or_else(|| self.last_activity_ms.map(TailTime::from_unix_ms))
            .unwrap_or_else(|| TailTime::from_unix_ms(0));
        self.status_report_at(now)
    }

    /// The status using the most recently supplied clock sample.
    #[must_use]
    pub fn status(&self) -> TailStatus {
        let now = self
            .last_update
            .clone()
            .or_else(|| self.last_activity_ms.map(TailTime::from_unix_ms))
            .unwrap_or_else(|| TailTime::from_unix_ms(0));
        self.status_at(now)
    }

    /// The full integrity state using the most recently supplied clock.
    #[must_use]
    pub fn integrity(&self) -> IntegrityState {
        let now = self
            .last_update
            .clone()
            .or_else(|| self.last_activity_ms.map(TailTime::from_unix_ms))
            .unwrap_or_else(|| TailTime::from_unix_ms(0));
        self.integrity_at(now)
    }

    /// Changes the stale interval without resetting any other state.
    pub fn set_stale_after_ms(&mut self, stale_after_ms: u64) {
        self.config.stale_after_ms = stale_after_ms;
    }

    /// Builder-style stale interval.
    #[must_use]
    pub fn with_stale_after_ms(mut self, stale_after_ms: u64) -> Self {
        self.set_stale_after_ms(stale_after_ms);
        self
    }

    /// The status with display text and last-update time.
    pub fn status_report_at(&self, now: impl Into<TailTime>) -> TailStatusReport {
        let now = now.into();
        let status = self.status_at(&now);
        let text = match status {
            TailStatus::Truncated => self
                .truncated
                .as_ref()
                .map_or_else(|| status.text().to_owned(), |info| info.message.clone()),
            TailStatus::Malformed => {
                if matches!(self.header, HeaderState::Invalid { .. }) {
                    "malformed session header".to_owned()
                } else {
                    format!(
                        "malformed session log: {} malformed line(s), {} out-of-order record(s)",
                        self.counters.malformed, self.counters.out_of_order
                    )
                }
            }
            TailStatus::Stale => format!(
                "stale: no new log bytes for at least {} ms",
                now.unix_ms
                    .saturating_sub(self.last_activity_ms.unwrap_or(now.unix_ms))
            ),
            _ => status.text().to_owned(),
        };
        TailStatusReport {
            status,
            text,
            last_update: self
                .last_update
                .as_ref()
                .and_then(|time| {
                    time.text
                        .clone()
                        .or_else(|| Some(format_unix_ms(time.unix_ms)))
                })
                .or_else(|| self.last_activity_ms.map(format_unix_ms)),
            last_update_unix_ms: self
                .last_update
                .as_ref()
                .map(|time| time.unix_ms)
                .or(self.last_activity_ms),
        }
    }

    /// Alias for [`Self::status_report_at`].
    pub fn status_view_at(&self, now: impl Into<TailTime>) -> TailStatusReport {
        self.status_report_at(now)
    }

    /// The full integrity state at `now`.
    pub fn integrity_at(&self, now: impl Into<TailTime>) -> IntegrityState {
        let report = self.status_report_at(now);
        IntegrityState {
            status: report.status,
            text: report.text,
            last_update: report.last_update,
            last_seq: self.last_seq,
            close: self.close.clone(),
            counters: self.counters,
            line_ranges: self.affected_line_ranges.clone(),
            generation: self.generation,
            truncated: self.truncated.is_some(),
            observations: self.observed_observations,
            open_or_incomplete: self.open_or_incomplete(),
            complete: self.is_complete(),
        }
    }

    /// Alias for [`Self::integrity_at`].
    pub fn integrity_state_at(&self, now: impl Into<TailTime>) -> IntegrityState {
        self.integrity_at(now)
    }

    /// Observes file identity/length with an injected clock sample.
    ///
    /// Returns a truncation event when the file shrank, was replaced, or is
    /// unreadable; otherwise returns an empty vector. New byte growth resets
    /// the stale clock but does not parse bytes: callers still feed the bytes
    /// they read.
    pub fn observe_file_at(
        &mut self,
        now: impl Into<TailTime>,
        file: &FileObservation,
    ) -> Vec<TailEvent> {
        if self.truncated.is_some() {
            return Vec::new();
        }
        let now = now.into();
        if let Some(identity) = &file.identity {
            if let Some(previous) = &self.file_identity {
                if previous != identity {
                    return self.mark_replaced_at(now, identity.clone());
                }
            } else {
                self.file_identity = Some(identity.clone());
            }
        }

        if !file.readable {
            return self.mark_unreadable_at(now, "session log is unreadable");
        }

        if file.len < self.read_offset {
            return self.mark_truncated_at(now, file.len);
        }

        let grew = self
            .last_file_len
            .is_some_and(|previous| file.len > previous);
        self.last_file_len = Some(file.len);
        if grew && file.len > self.read_offset {
            self.note_activity(&now);
        }
        Vec::new()
    }

    /// Alias for [`Self::observe_file_at`].
    pub fn observe_file(
        &mut self,
        now: impl Into<TailTime>,
        file: &FileObservation,
    ) -> Vec<TailEvent> {
        self.observe_file_at(now, file)
    }

    /// Marks the log truncated at `new_length` without a clock sample.
    pub fn mark_truncated(&mut self, new_length: u64) -> Vec<TailEvent> {
        let now = self
            .last_update
            .clone()
            .unwrap_or_else(|| TailTime::from_unix_ms(0));
        self.mark_truncated_at(now, new_length)
    }

    /// Marks the log truncated at `new_length` with an injected clock.
    pub fn mark_truncated_at(
        &mut self,
        now: impl Into<TailTime>,
        new_length: u64,
    ) -> Vec<TailEvent> {
        if self.truncated.is_some() {
            return Vec::new();
        }
        let now = now.into();
        let previous_offset = self.read_offset;
        let byte_range =
            (new_length < previous_offset).then_some(ByteRange::new(new_length, previous_offset));
        let line_ranges = self.affected_lines_for_shrink(new_length);
        let message = format!(
            "session log truncated at byte {new_length} after reading byte {previous_offset}"
        );
        self.begin_truncation(
            TruncationReason::Shrunk,
            message,
            Some(new_length),
            None,
            byte_range,
            line_ranges,
            now,
        )
    }

    /// Marks the log replaced by `new_identity` without a clock sample.
    pub fn mark_replaced(&mut self, new_identity: FileIdentity) -> Vec<TailEvent> {
        let now = self
            .last_update
            .clone()
            .unwrap_or_else(|| TailTime::from_unix_ms(0));
        self.mark_replaced_at(now, new_identity)
    }

    /// Marks the log replaced by `new_identity` with an injected clock.
    pub fn mark_replaced_at(
        &mut self,
        now: impl Into<TailTime>,
        new_identity: FileIdentity,
    ) -> Vec<TailEvent> {
        if self.truncated.is_some() {
            return Vec::new();
        }
        let previous_identity = self.file_identity.clone();
        let previous_offset = self.read_offset;
        let byte_range = (previous_offset > 0).then_some(ByteRange::new(0, previous_offset));
        let last_line = self.last_known_line();
        let line_ranges = if last_line == 0 {
            Vec::new()
        } else {
            vec![AffectedLineRange::new(
                1,
                last_line,
                "session log was replaced; every line in the new file is a new read generation",
            )]
        };
        let message = format!(
            "session log was replaced (old identity {previous_identity:?}, new identity {new_identity:?})"
        );
        let events = self.begin_truncation(
            TruncationReason::Replaced,
            message,
            None,
            Some(new_identity.clone()),
            byte_range,
            line_ranges,
            now.into(),
        );
        self.file_identity = Some(new_identity);
        events
    }

    /// Marks the log unreadable without a clock sample.
    pub fn mark_unreadable(&mut self, reason: impl Into<String>) -> Vec<TailEvent> {
        let now = self
            .last_update
            .clone()
            .unwrap_or_else(|| TailTime::from_unix_ms(0));
        self.mark_unreadable_at(now, reason)
    }

    /// Marks the log unreadable with an injected clock.
    pub fn mark_unreadable_at(
        &mut self,
        now: impl Into<TailTime>,
        reason: impl Into<String>,
    ) -> Vec<TailEvent> {
        if self.truncated.is_some() {
            return Vec::new();
        }
        let line = self.next_line;
        let line_ranges = vec![AffectedLineRange::new(
            line,
            line,
            "session log became unreadable before a complete line arrived",
        )];
        self.begin_truncation(
            TruncationReason::Unreadable,
            reason.into(),
            None,
            None,
            None,
            line_ranges,
            now.into(),
        )
    }

    /// Starts a new read generation, preserving the current generation and
    /// its evidence keys. The caller must feed the replacement from byte 0.
    pub fn rescan(&mut self) -> Vec<TailEvent> {
        let now = self
            .last_update
            .clone()
            .unwrap_or_else(|| TailTime::from_unix_ms(0));
        self.rescan_at(now)
    }

    /// Starts a new read generation with an injected clock sample.
    pub fn rescan_at(&mut self, now: impl Into<TailTime>) -> Vec<TailEvent> {
        self.rescan_with_identity(now, None)
    }

    /// Starts a new read generation and records the replacement identity.
    pub fn rescan_with_identity(
        &mut self,
        now: impl Into<TailTime>,
        identity: Option<FileIdentity>,
    ) -> Vec<TailEvent> {
        let now = now.into();
        if !self.records.is_empty()
            || self.header.is_checked()
            || self.truncated.is_some()
            || !self.pending.is_empty()
        {
            self.preserved.push(PreservedGeneration {
                generation: self.generation,
                records: self.records.clone(),
                record_keys: self.record_keys.clone(),
                close: self.close.clone(),
                counters: self.counters,
                truncation: self.truncated.clone(),
            });
        }

        self.generation = self.generation.saturating_add(1);
        self.pending.clear();
        self.complete_bytes = 0;
        self.bytes_fed = 0;
        self.read_offset = 0;
        self.next_line = 1;
        self.header = HeaderState::Missing;
        self.records.clear();
        self.record_keys.clear();
        self.entries.clear();
        self.errors.clear();
        self.sequence_violations.clear();
        self.anomalies.clear();
        self.counters = IntegrityCounters::default();
        self.last_seq = None;
        self.close = None;
        self.closes.clear();
        self.closed = false;
        self.observed_observations = 0;
        self.paused = false;
        self.truncated = None;
        self.file_identity = identity;
        self.last_file_len = None;
        self.last_activity_ms = Some(now.unix_ms);
        self.last_update = Some(now);
        // Evidence keys intentionally survive the generation reset.

        vec![TailEvent::Rescan {
            generation: self.generation,
        }]
    }

    /// Generations archived by prior rescans.
    #[must_use]
    pub fn preserved_generations(&self) -> &[PreservedGeneration] {
        &self.preserved
    }

    /// Every evidence key observed in any generation, deduplicated.
    #[must_use]
    pub fn evidence_keys(&self) -> &BTreeSet<EvidenceKey> {
        &self.evidence_keys
    }

    /// Records from all generations, deduplicated by [`EvidenceKey`].
    #[must_use]
    pub fn evidence_records(&self) -> Vec<Record> {
        let mut seen = BTreeSet::new();
        let mut records = Vec::new();
        for (record, key) in self
            .preserved
            .iter()
            .flat_map(|generation| generation.records.iter().zip(generation.record_keys.iter()))
            .chain(self.records.iter().zip(self.record_keys.iter()))
        {
            if seen.insert(key.clone()) {
                records.push(record.clone());
            }
        }
        records
    }

    /// Builds the dedup key a selector would use for `record`.
    #[must_use]
    pub fn evidence_key(&self, selector: &str, record: &Record) -> EvidenceKey {
        EvidenceKey::for_record(self.session_id(), selector, record)
    }

    fn feed_inner(&mut self, bytes: &[u8], now: Option<TailTime>) -> Vec<TailEvent> {
        let mut events = Vec::new();
        if bytes.is_empty() || self.truncated.is_some() {
            return events;
        }
        if let Some(now) = now {
            self.last_update = Some(now);
        }
        self.bytes_fed = self.bytes_fed.saturating_add(bytes.len() as u64);
        self.read_offset = self.bytes_fed;
        self.pending.extend_from_slice(bytes);
        self.process_complete_lines(&mut events);
        events
    }

    fn note_activity(&mut self, now: &TailTime) {
        self.last_activity_ms = Some(now.unix_ms);
        self.last_update = Some(now.clone());
    }

    fn is_stale_at(&self, now_ms: u64) -> bool {
        match self.last_activity_ms {
            Some(last) => now_ms.saturating_sub(last) >= self.config.stale_after_ms,
            None => false,
        }
    }

    fn process_complete_lines(&mut self, events: &mut Vec<TailEvent>) {
        let mut consumed = 0;
        while let Some(relative_end) = memchr::memchr(b'\n', &self.pending[consumed..]) {
            let end = consumed + relative_end;
            let raw_line = self.pending[consumed..end].to_vec();
            let content_range = ByteRange::new(
                self.complete_bytes,
                self.complete_bytes.saturating_add(raw_line.len() as u64),
            );
            self.complete_bytes = self
                .complete_bytes
                .saturating_add(raw_line.len() as u64 + 1);
            consumed = end + 1;

            let line = self.next_line;
            self.next_line = self.next_line.saturating_add(1);
            self.process_line(line, content_range, &raw_line, events);
        }
        self.pending.drain(..consumed);
    }

    #[allow(clippy::too_many_lines)]
    fn process_line(
        &mut self,
        line: usize,
        byte_range: ByteRange,
        raw_line: &[u8],
        events: &mut Vec<TailEvent>,
    ) {
        // `str::lines` treats CRLF as one terminator, so a trailing CR is not
        // part of the JSON text.
        let parse_bytes = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        let first_line = line == 1;

        let record: Record = match serde_json::from_slice(parse_bytes) {
            Ok(record) => record,
            Err(error) => {
                self.counters.malformed = self.counters.malformed.saturating_add(1);
                let kind = if error.is_data() {
                    TailErrorKind::InvalidRecord
                } else {
                    TailErrorKind::MalformedJson
                };
                let tail_error =
                    TailError::new(line, kind, format!("invalid session record: {error}"))
                        .with_context(byte_range, raw_line);
                self.errors.push(tail_error.clone());
                events.push(TailEvent::Error(tail_error));

                if first_line {
                    self.header = HeaderState::Invalid {
                        line,
                        reason: format!("first line is not a valid session header: {error}"),
                        session_id: None,
                    };
                }
                return;
            }
        };

        let mut header_was_valid_before = self.header.is_valid();
        if first_line {
            self.header = self.validate_header(line, &record, events);
            header_was_valid_before = self.header.is_valid();
        } else if matches!(record.body, RecordBody::Header { .. }) {
            self.record_anomaly(
                AnomalyKind::UnexpectedHeader,
                Some(line),
                format!(
                    "unexpected `{}` record after the session header",
                    record.body.kind_name()
                ),
                Some(byte_range),
                events,
            );
        }

        if let Some(previous_seq) = self.last_seq
            && record.seq <= previous_seq
        {
            let violation = SequenceViolation {
                line,
                previous_seq,
                found_seq: record.seq,
                byte_range: Some(byte_range),
            };
            self.counters.out_of_order = self.counters.out_of_order.saturating_add(1);
            self.sequence_violations.push(violation.clone());
            let error = TailError {
                line,
                kind: TailErrorKind::OutOfOrderSequence,
                message: format!(
                    "sequence number {} is not greater than previous sequence number {previous_seq}",
                    record.seq
                ),
                context: Some(line_context(raw_line)),
                byte_range: Some(byte_range),
            };
            self.errors.push(error.clone());
            events.push(TailEvent::Error(error));
            events.push(TailEvent::SequenceViolation(violation));
        }
        self.last_seq = Some(record.seq);

        let after_close = self.closed;
        if after_close {
            self.record_anomaly(
                AnomalyKind::RecordAfterClose,
                Some(line),
                format!(
                    "record `{}` with seq {} appears after the close record",
                    record.body.kind_name(),
                    record.seq
                ),
                Some(byte_range),
                events,
            );
        }

        self.apply_record_counters(&record);
        if matches!(record.body, RecordBody::Observation { .. }) {
            self.observed_observations = self.observed_observations.saturating_add(1);
        }

        let entry = RecordEntry {
            line,
            byte_start: byte_range.start,
            byte_end: byte_range.end,
            generation: self.generation,
            after_close,
            record: record.clone(),
        };
        let key = EvidenceKey::for_record(self.session_id(), "", &record);
        self.evidence_keys.insert(key.clone());
        self.record_keys.push(key);
        self.entries.push(entry);
        self.records.push(record.clone());

        if let RecordBody::Close {
            ended_at,
            observation_count,
        } = &record.body
        {
            let close = CloseInfo {
                line,
                seq: record.seq,
                t: record.t.clone(),
                ended_at: ended_at.clone(),
                observation_count: *observation_count,
                observed_observations: self.observed_observations,
            };
            self.closes.push(close.clone());
            if self.closed {
                self.record_anomaly(
                    AnomalyKind::RecordAfterClose,
                    Some(line),
                    "duplicate close record; the first close remains authoritative".to_owned(),
                    Some(byte_range),
                    events,
                );
            } else {
                self.closed = true;
                self.close = Some(close.clone());
                events.push(TailEvent::Close(close));
            }
        }

        if first_line && header_was_valid_before {
            events.push(TailEvent::Header {
                line,
                record: record.clone(),
            });
        } else {
            events.push(TailEvent::Record {
                line,
                record: record.clone(),
            });
        }

        if first_line {
            let valid_header = match &self.header {
                HeaderState::Valid { header, .. } => Some(header.clone()),
                _ => None,
            };
            if let Some(header) = valid_header {
                self.check_expected_identity(line, &header, byte_range, events);
            }
        }
    }

    fn validate_header(
        &mut self,
        line: usize,
        record: &Record,
        events: &mut Vec<TailEvent>,
    ) -> HeaderState {
        match SessionHeader::from_record(record) {
            Ok(header) => HeaderState::Valid {
                line,
                session_id: header.session_id.clone(),
                header,
            },
            Err(reason) => {
                let state = HeaderState::Invalid {
                    line,
                    reason: reason.clone(),
                    session_id: match &record.body {
                        RecordBody::Header { session_id, .. } => Some(session_id.clone()),
                        _ => None,
                    },
                };
                let error = TailError::new(line, TailErrorKind::InvalidHeader, reason);
                self.errors.push(error.clone());
                events.push(TailEvent::Error(error));
                // A header error is not a second malformed-line count: the
                // line parsed as a record, but is not a valid header.
                state
            }
        }
    }

    fn check_expected_identity(
        &mut self,
        line: usize,
        header: &SessionHeader,
        byte_range: ByteRange,
        events: &mut Vec<TailEvent>,
    ) {
        let mut mismatches = Vec::new();
        if let Some(expected) = &self.expected_session_id
            && expected != &header.session_id
        {
            mismatches.push(format!(
                "metadata session id `{expected}` differs from header session id `{}`",
                header.session_id
            ));
        }
        if let Some(expected) = &self.expected_directory_name
            && expected != &header.session_id
        {
            mismatches.push(format!(
                "Session_Directory name `{expected}` differs from header session id `{}`",
                header.session_id
            ));
        }
        for message in mismatches {
            let error = TailError {
                line,
                kind: TailErrorKind::SessionIdentityMismatch,
                message: message.clone(),
                context: None,
                byte_range: Some(byte_range),
            };
            self.errors.push(error.clone());
            events.push(TailEvent::Error(error));
            self.record_anomaly(
                AnomalyKind::SessionIdentityMismatch,
                Some(line),
                message,
                Some(byte_range),
                events,
            );
        }
    }

    fn apply_record_counters(&mut self, record: &Record) {
        match &record.body {
            RecordBody::Error { .. } => {
                self.counters.errors = self.counters.errors.saturating_add(1);
            }
            RecordBody::Anomaly { .. } => {
                self.counters.anomalies = self.counters.anomalies.saturating_add(1);
            }
            RecordBody::Observation {
                layout_unverified: Some(true),
                ..
            } => {
                self.counters.layout_unverified = self.counters.layout_unverified.saturating_add(1);
            }
            RecordBody::SkippedHook { .. } => {
                self.counters.skipped_hooks = self.counters.skipped_hooks.saturating_add(1);
            }
            RecordBody::Dropped { .. } => {
                self.counters.dropped = self.counters.dropped.saturating_add(1);
            }
            _ => {}
        }
    }

    fn record_anomaly(
        &mut self,
        kind: AnomalyKind,
        line: Option<usize>,
        message: String,
        byte_range: Option<ByteRange>,
        events: &mut Vec<TailEvent>,
    ) {
        let anomaly = TailAnomaly {
            line,
            kind,
            message,
            byte_range,
        };
        self.anomalies.push(anomaly.clone());
        events.push(TailEvent::Anomaly(anomaly));
    }

    fn last_known_line(&self) -> usize {
        let complete = self.next_line.saturating_sub(1);
        if self.pending.is_empty() {
            complete
        } else {
            complete.saturating_add(1)
        }
    }

    fn affected_lines_for_shrink(&self, new_length: u64) -> Vec<AffectedLineRange> {
        let last_line = self.last_known_line();
        if last_line == 0 {
            return Vec::new();
        }

        let first_affected = self
            .entries
            .iter()
            .find(|entry| new_length < entry.byte_end.saturating_add(1))
            .map_or(last_line, |entry| entry.line);

        vec![AffectedLineRange::new(
            first_affected,
            last_line,
            format!(
                "session log length {new_length} is below the previously read byte {}",
                self.read_offset
            ),
        )]
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_truncation(
        &mut self,
        reason: TruncationReason,
        message: String,
        new_length: Option<u64>,
        new_identity: Option<FileIdentity>,
        byte_range: Option<ByteRange>,
        line_ranges: Vec<AffectedLineRange>,
        now: TailTime,
    ) -> Vec<TailEvent> {
        if self.truncated.is_some() {
            return Vec::new();
        }
        let previous_offset = self.read_offset;
        let previous_identity = self.file_identity.clone();
        let info = TruncationInfo {
            reason,
            message,
            previous_offset,
            new_length,
            previous_identity,
            new_identity,
            byte_range,
            line_ranges: line_ranges.clone(),
            generation: self.generation,
        };
        if let Some(byte_range) = byte_range {
            self.affected_byte_ranges.push(byte_range);
        }
        self.affected_line_ranges.extend(line_ranges);
        self.truncated = Some(info.clone());
        self.pending.clear();
        self.last_update = Some(now);
        vec![TailEvent::Truncated(info)]
    }
}

/// Extracts a stable observation id from common probe record shapes.
fn stable_record_id(record: &Record) -> Option<String> {
    match &record.body {
        RecordBody::Marker { data } => Some(format!("marker:{}", data.number)),
        RecordBody::Observation { data, .. } => {
            const ID_FIELDS: [&str; 8] = [
                "id", "snapshot", "sample", "window", "call", "sequence", "number", "offset",
            ];
            ID_FIELDS.iter().find_map(|field| {
                data.get(*field)
                    .filter(|value| value.is_string() || value.is_number())
                    .map(|value| format!("{field}:{value}"))
            })
        }
        _ => None,
    }
}

/// Builds the lossy, bounded context excerpt for an offending line.
fn line_context(raw_line: &[u8]) -> String {
    let end = raw_line.len().min(MAX_ERROR_CONTEXT_BYTES);
    let mut text = String::from_utf8_lossy(&raw_line[..end]).into_owned();
    if raw_line.len() > MAX_ERROR_CONTEXT_BYTES {
        text.push('…');
    }
    text
}

/// Formats Unix milliseconds as RFC 3339 UTC with millisecond precision.
fn format_unix_ms(unix_ms: u64) -> String {
    let seconds = unix_ms / 1_000;
    let millis = unix_ms % 1_000;
    let days = i64::try_from(seconds / 86_400).unwrap_or(i64::MAX);
    let second_of_day = seconds % 86_400;
    let hour = second_of_day / 3_600;
    let minute = (second_of_day % 3_600) / 60;
    let second = second_of_day % 60;

    // Civil-from-days, valid for the proleptic Gregorian calendar.
    let z = days.saturating_add(719_468);
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    if month <= 2 {
        year += 1;
    }

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}
///
/// This is a compile-time relationship check: both models intentionally share
/// the same schema version.
const _: () = assert!(SESSION_METADATA_SCHEMA == 1);

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, Value, json};

    fn object(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            _ => panic!("expected JSON object"),
        }
    }

    fn header(session_id: &str) -> Record {
        Record {
            seq: 0,
            t: "2026-12-06T15:00:00Z".to_owned(),
            probe: "session".to_owned(),
            body: RecordBody::Header {
                schema: 1,
                session_id: session_id.to_owned(),
                game_build: "187408".to_owned(),
                nmspy: "187080.0".to_owned(),
                pymhf: "0.2.5".to_owned(),
                build_mismatch: true,
                probes: vec!["take_trace".to_owned()],
                started_at: "2026-12-06T15:00:00Z".to_owned(),
            },
        }
    }

    fn observation(seq: u64, marker: u64) -> Record {
        Record {
            seq,
            t: "2026-12-06T15:00:01Z".to_owned(),
            probe: "take_trace".to_owned(),
            body: RecordBody::Observation {
                data: object(json!({"snapshot": seq, "value": 10})),
                layout_unverified: Some(true),
                thread: Some(42),
                on_game_thread: Some(true),
                marker: Some(marker),
            },
        }
    }

    fn marker(seq: u64, number: u64) -> Record {
        Record {
            seq,
            t: "2026-12-06T15:00:02Z".to_owned(),
            probe: "take_trace".to_owned(),
            body: RecordBody::Marker {
                data: crate::session_log::MarkerData { number },
            },
        }
    }

    fn close(seq: u64, count: u64) -> Record {
        Record {
            seq,
            t: "2026-12-06T15:10:00Z".to_owned(),
            probe: "session".to_owned(),
            body: RecordBody::Close {
                ended_at: "2026-12-06T15:10:00Z".to_owned(),
                observation_count: count,
            },
        }
    }

    fn line(record: &Record) -> Vec<u8> {
        let mut bytes = serde_json::to_vec(record).expect("record serializes");
        bytes.push(b'\n');
        bytes
    }

    fn bytes(records: &[Record]) -> Vec<u8> {
        records.iter().flat_map(line).collect()
    }

    #[test]
    fn trailing_partial_line_waits_for_its_newline_and_parses_once() {
        let mut tail = TailState::new();
        let full = line(&header("session-a"));
        let split = full.len() - 5;

        let first = tail.feed(&full[..split]);
        assert_eq!(first, Vec::<TailEvent>::new());
        assert_eq!(tail.records().len(), 0);
        assert_eq!(tail.pending(), &full[..split]);

        let second = tail.feed(&full[split..]);
        assert_eq!(tail.records(), &[header("session-a")]);
        assert_eq!(tail.pending(), &[] as &[u8]);
        assert_eq!(second.len(), 1);
        assert!(matches!(second[0], TailEvent::Header { line: 1, .. }));

        assert_eq!(tail.feed(&[]), Vec::<TailEvent>::new());
        assert_eq!(tail.records().len(), 1);
    }

    #[test]
    fn one_byte_chunks_match_a_whole_feed() {
        let input = bytes(&[
            header("session-a"),
            observation(1, 0),
            marker(2, 1),
            close(3, 1),
        ]);

        let mut whole = TailState::new();
        let whole_events = whole.feed(&input);

        let mut chunked = TailState::new();
        let mut chunked_events = Vec::new();
        for byte in &input {
            chunked_events.extend(chunked.feed(&[*byte]));
        }

        assert_eq!(chunked.records(), whole.records());
        assert_eq!(chunked.errors(), whole.errors());
        assert_eq!(chunked.counters(), whole.counters());
        assert_eq!(chunked.close(), whole.close());
        assert_eq!(chunked.pending(), whole.pending());
        assert_eq!(chunked_events, whole_events);
    }

    #[test]
    fn malformed_line_does_not_stop_later_complete_lines() {
        let mut tail = TailState::new();
        let input = [
            line(&header("session-a")),
            b"{not json}\n".to_vec(),
            line(&observation(1, 0)),
        ]
        .concat();

        tail.feed(&input);

        assert_eq!(tail.counters().malformed, 1);
        assert_eq!(tail.errors().len(), 1);
        assert_eq!(tail.errors()[0].line, 2);
        assert_eq!(tail.errors()[0].kind, TailErrorKind::MalformedJson);
        assert!(tail.errors()[0].context.is_some());
        assert_eq!(tail.records().len(), 2);
        assert_eq!(tail.records()[1], observation(1, 0));
    }

    #[test]
    fn missing_required_field_is_located_and_later_lines_survive() {
        let mut tail = TailState::new();
        let mut bad: Value = serde_json::to_value(observation(1, 0)).expect("serializes");
        bad.as_object_mut().expect("object").remove("probe");
        let input = [
            line(&header("session-a")),
            serde_json::to_vec(&bad).expect("serializes"),
            b"\n".to_vec(),
            line(&observation(2, 0)),
        ]
        .concat();

        tail.feed(&input);

        assert_eq!(tail.counters().malformed, 1);
        assert_eq!(tail.errors()[0].line, 2);
        assert_eq!(tail.errors()[0].kind, TailErrorKind::InvalidRecord);
        assert!(tail.errors()[0].message.contains("probe"));
        assert_eq!(tail.records().len(), 2);
        assert_eq!(tail.last_seq(), Some(2));
    }

    #[test]
    fn first_line_must_be_a_valid_header() {
        let mut wrong_kind = TailState::new();
        wrong_kind.feed(&bytes(&[observation(1, 0)]));
        assert!(matches!(
            wrong_kind.header_state(),
            HeaderState::Invalid { line: 1, .. }
        ));
        assert!(wrong_kind.header().is_none());

        let mut wrong_seq = TailState::new();
        let mut record = header("session-a");
        record.seq = 3;
        wrong_seq.feed(&bytes(&[record]));
        assert!(matches!(
            wrong_seq.header_state(),
            HeaderState::Invalid { line: 1, .. }
        ));
        assert!(wrong_seq.errors().iter().any(|error| {
            error.kind == TailErrorKind::InvalidHeader && error.message.contains("seq 0")
        }));

        let mut wrong_probe = TailState::new();
        let mut record = header("session-a");
        record.probe = "take_trace".to_owned();
        wrong_probe.feed(&bytes(&[record]));
        assert!(matches!(
            wrong_probe.header_state(),
            HeaderState::Invalid { line: 1, .. }
        ));
    }

    #[test]
    fn malformed_header_line_does_not_accept_a_later_header() {
        let mut tail = TailState::new();
        let input = [
            b"{bad header}\n".to_vec(),
            line(&header("session-a")),
            line(&observation(1, 0)),
        ]
        .concat();
        tail.feed(&input);

        assert!(matches!(
            tail.header_state(),
            HeaderState::Invalid { line: 1, .. }
        ));
        assert_eq!(tail.counters().malformed, 1);
        assert_eq!(tail.records().len(), 2);
        assert_eq!(tail.records()[0], header("session-a"));
        assert!(tail.anomalies().iter().any(|anomaly| {
            anomaly.kind == AnomalyKind::UnexpectedHeader && anomaly.line == Some(2)
        }));
    }

    #[test]
    fn sequence_must_be_strictly_increasing_and_first_violation_has_both_values() {
        let mut tail = TailState::new();
        let mut duplicate = observation(1, 0);
        duplicate.seq = 1;
        let mut lower = marker(2, 1);
        lower.seq = 0;
        let input = bytes(&[header("session-a"), observation(1, 0), duplicate, lower]);

        tail.feed(&input);

        assert_eq!(tail.counters().out_of_order, 2);
        let first = tail.first_out_of_order().expect("first violation");
        assert_eq!(first.line, 3);
        assert_eq!(first.previous_seq, 1);
        assert_eq!(first.found_seq, 1);
        assert_eq!(tail.sequence_violations()[1].line, 4);
        assert_eq!(tail.sequence_violations()[1].previous_seq, 1);
        assert_eq!(tail.sequence_violations()[1].found_seq, 0);
        assert_eq!(tail.records().len(), 4);
        assert_eq!(tail.last_seq(), Some(0));
    }

    #[test]
    fn close_records_end_time_count_and_records_after_close_are_anomalies() {
        let mut tail = TailState::new();
        let input = bytes(&[
            header("session-a"),
            observation(1, 0),
            close(2, 1),
            marker(3, 2),
        ]);

        tail.feed(&input);

        let close_info = tail.close().expect("close");
        assert_eq!(close_info.ended_at, "2026-12-06T15:10:00Z");
        assert_eq!(close_info.observation_count, 1);
        assert_eq!(close_info.observed_observations, 1);
        assert!(tail.closed());
        assert!(tail.is_complete());
        assert!(!tail.open_or_incomplete());
        assert_eq!(tail.observed_observations(), 1);
        assert_eq!(tail.records().len(), 4);
        assert!(tail.anomalies().iter().any(|anomaly| {
            anomaly.kind == AnomalyKind::RecordAfterClose && anomaly.line == Some(4)
        }));
        assert!(tail.record_entries()[3].after_close);
    }

    #[test]
    fn counters_are_an_exact_record_fold_and_skipped_hooks_are_not_observations() {
        let mut records = vec![header("session-a")];
        records.push(observation(1, 0));
        records.push(Record {
            seq: 2,
            t: "2026-12-06T15:00:03Z".to_owned(),
            probe: "take_trace".to_owned(),
            body: RecordBody::Anomaly {
                data: crate::session_log::AnomalyData {
                    reason: "odd".to_owned(),
                },
            },
        });
        records.push(Record {
            seq: 3,
            t: "2026-12-06T15:00:03Z".to_owned(),
            probe: "take_trace".to_owned(),
            body: RecordBody::Error {
                data: crate::session_log::ErrorData {
                    message: "error".to_owned(),
                },
            },
        });
        records.push(Record {
            seq: 4,
            t: "2026-12-06T15:00:03Z".to_owned(),
            probe: "take_trace".to_owned(),
            body: RecordBody::SkippedHook {
                data: crate::session_log::SkippedHookData {
                    hook: "Hook".to_owned(),
                    reason: "ambiguous".to_owned(),
                },
            },
        });
        records.push(Record {
            seq: 5,
            t: "2026-12-06T15:00:03Z".to_owned(),
            probe: "take_trace".to_owned(),
            body: RecordBody::Dropped {
                data: crate::session_log::DroppedData {
                    hook: "Hook".to_owned(),
                    count: 3,
                    window: 1,
                },
            },
        });

        let mut tail = TailState::new();
        tail.feed(&bytes(&records));

        assert_eq!(tail.counters().errors, 1);
        assert_eq!(tail.counters().anomalies, 1);
        assert_eq!(tail.counters().layout_unverified, 1);
        assert_eq!(tail.counters().skipped_hooks, 1);
        assert_eq!(tail.counters().dropped, 1);
        assert_eq!(tail.counters().dropped_records(), 1);
        assert_eq!(tail.observed_observations(), 1);
        assert_eq!(tail.error_records().len(), 1);
        assert_eq!(tail.anomaly_records().len(), 1);
        assert_eq!(tail.layout_unverified_records().len(), 1);
        assert_eq!(tail.skipped_hooks().len(), 1);
        assert_eq!(tail.dropped_records().len(), 1);
    }

    #[test]
    fn status_covers_waiting_live_paused_stale_malformed_and_closed() {
        let mut tail = TailState::new();
        assert_eq!(tail.status_at(0_u64), TailStatus::Waiting);

        let input = bytes(&[header("session-a"), observation(1, 0)]);
        tail.feed_at(&input, TailTime::new(1_000, "2026-12-06T15:00:01Z"));
        assert_eq!(tail.status_at(1_000_u64), TailStatus::Live);

        tail.pause();
        assert_eq!(tail.status_at(1_000_u64), TailStatus::Paused);
        tail.resume();

        let report = tail.status_report_at(31_000_u64);
        assert_eq!(report.status, TailStatus::Stale);
        assert_eq!(report.last_update.as_deref(), Some("2026-12-06T15:00:01Z"));
        assert_eq!(report.last_update_unix_ms, Some(1_000));

        let mut malformed = TailState::new();
        malformed.feed(&bytes(&[header("session-a")]));
        malformed.feed(b"{bad}\n");
        assert_eq!(malformed.status_at(0_u64), TailStatus::Malformed);

        let mut closed = TailState::new();
        closed.feed(&bytes(&[header("session-a"), close(1, 0)]));
        assert_eq!(closed.status_at(0_u64), TailStatus::Closed);
    }

    #[test]
    fn truncation_preserves_records_and_identifies_affected_ranges() {
        let mut tail = TailState::new();
        let input = bytes(&[header("session-a"), observation(1, 0), marker(2, 1)]);
        tail.feed_at(&input, 100_u64);
        let records_before = tail.records().to_vec();
        let read_offset = tail.read_offset();
        let new_length = line(&header("session-a")).len() as u64 + 2;

        let events = tail.mark_truncated_at(200_u64, new_length);

        assert_eq!(tail.records(), records_before);
        assert_eq!(tail.status_at(200_u64), TailStatus::Truncated);
        assert!(!tail.is_continuous());
        assert_eq!(tail.pending(), &[] as &[u8]);
        let info = tail.truncation().expect("truncation info");
        assert_eq!(info.reason, TruncationReason::Shrunk);
        assert_eq!(info.previous_offset, read_offset);
        assert_eq!(info.new_length, Some(new_length));
        assert_eq!(
            info.byte_range,
            Some(ByteRange::new(new_length, read_offset))
        );
        let range = tail.affected_line_ranges().last().expect("line range");
        assert_eq!(range.start_line, 2);
        assert_eq!(range.end_line, 3);
        assert!(matches!(events[0], TailEvent::Truncated(_)));

        // Bytes from the shrunk file are not appended as continuous evidence.
        assert_eq!(
            tail.feed(&line(&observation(3, 0))),
            Vec::<TailEvent>::new()
        );
        assert_eq!(tail.records(), records_before);
    }

    #[test]
    fn replacement_is_detected_by_identity_and_preserves_evidence() {
        let mut tail = TailState::new();
        tail.feed_at(&bytes(&[header("session-a"), observation(1, 0)]), 10_u64);
        tail.observe_file_at(10_u64, &FileObservation::new((1, 1), tail.read_offset()));
        let before = tail.records().to_vec();

        let events = tail.observe_file_at(20_u64, &FileObservation::new((1, 2), 0));
        let info = tail.truncation().expect("replacement info");
        assert_eq!(info.reason, TruncationReason::Replaced);
        assert_eq!(info.previous_identity, Some(FileIdentity::new(1, 1)));
        assert_eq!(info.new_identity, Some(FileIdentity::new(1, 2)));
        assert!(!tail.is_continuous());
        assert_eq!(tail.records(), before);
        assert!(matches!(events[0], TailEvent::Truncated(_)));
        assert!(tail.affected_line_ranges().iter().any(|range| {
            range.start_line == 1 && range.end_line == 2 && range.reason.contains("replaced")
        }));
    }

    #[test]
    fn rescan_starts_a_new_generation_and_deduplicates_evidence() {
        let input = bytes(&[header("session-a"), observation(1, 0), close(2, 1)]);
        let mut tail = TailState::new();
        tail.feed(&input);
        let first_keys = tail.evidence_keys().clone();
        let first_evidence = tail.evidence_records();
        assert_eq!(first_evidence.len(), 3);

        let events = tail.rescan_at(5_000_u64);
        assert_eq!(events, vec![TailEvent::Rescan { generation: 1 }]);
        assert_eq!(tail.generation(), 1);
        assert_eq!(tail.records(), &[]);
        assert!(!tail.closed());
        assert_eq!(tail.preserved_generations().len(), 1);

        tail.feed(&input);
        assert_eq!(tail.generation(), 1);
        assert_eq!(tail.records().len(), 3);
        assert_eq!(tail.evidence_records(), first_evidence);
        for key in first_keys {
            assert!(tail.evidence_keys().contains(&key));
        }
    }

    #[test]
    fn crlf_split_across_chunks_matches_str_lines() {
        let input = b"{\"seq\":0,\"t\":\"x\",\"probe\":\"session\",\"kind\":\"close\",\"ended_at\":\"x\",\"observation_count\":0}\r\n";
        let mut tail = TailState::new();
        for byte in input {
            tail.feed(&[*byte]);
        }
        assert_eq!(tail.records().len(), 1);
        assert!(matches!(tail.records()[0].body, RecordBody::Close { .. }));
        assert_eq!(tail.pending(), &[] as &[u8]);
    }

    #[test]
    fn status_report_formats_injected_unix_time_without_a_clock_dependency() {
        let mut tail = TailState::new();
        tail.feed_at(&bytes(&[header("session-a")]), 1_234_u64);
        let report = tail.status_report_at(1_234_u64);
        assert_eq!(
            report.last_update.as_deref(),
            Some("1970-01-01T00:00:01.234Z")
        );
        assert_eq!(report.last_update_unix_ms, Some(1_234));
    }

    #[test]
    fn replacement_evidence_keeps_each_generations_session_identity() {
        let mut tail = TailState::new();
        tail.feed(&bytes(&[header("session-a"), observation(1, 0)]));
        tail.rescan();
        tail.feed(&bytes(&[header("session-b"), observation(1, 0)]));

        let evidence = tail.evidence_records();
        assert_eq!(evidence.len(), 4);
        assert_eq!(tail.evidence_keys().len(), 4);
        assert!(
            tail.evidence_keys()
                .iter()
                .any(|key| key.session_id.as_deref() == Some("session-a"))
        );
        assert!(
            tail.evidence_keys()
                .iter()
                .any(|key| key.session_id.as_deref() == Some("session-b"))
        );
        assert_eq!(tail.preserved_generations()[0].record_keys.len(), 2);
    }

    #[test]
    fn header_identity_mismatches_are_reported_without_hiding_the_header() {
        let mut tail = TailState::new()
            .with_expected_session_id("metadata-id")
            .with_expected_directory_name("directory-id");
        tail.set_expected_directory_name("directory-id");
        tail.feed(&bytes(&[header("header-id")]));

        let state = tail.header_state();
        assert!(state.is_valid());
        assert_eq!(tail.session_id(), Some("header-id"));
        let mismatches: Vec<_> = tail
            .errors()
            .iter()
            .filter(|error| error.kind == TailErrorKind::SessionIdentityMismatch)
            .collect();
        assert_eq!(mismatches.len(), 2);
        assert!(mismatches[0].message.contains("metadata-id"));
        assert!(mismatches[1].message.contains("directory-id"));
        assert_eq!(
            tail.evidence_key("marker", &tail.records()[0]).session_id,
            Some("header-id".to_owned())
        );
    }
}
