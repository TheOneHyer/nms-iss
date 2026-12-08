//! Session discovery and attachment classification for the external Companion.
//!
//! This module is the pure decision layer behind the Companion's session
//! selector. It knows nothing about the filesystem: callers supply the
//! `Session_Directory` name, the parsed `session.json` metadata, the parsed
//! `Session_Header` (when a log exists), whether `session.jsonl` is present, the
//! result of the app's path-confinement check, and the available
//! `Checklist_Definitions`. [`classify_session`] returns the session-list entry
//! state from the design's discovery/attachment table.
//!
//! The metadata model mirrors the existing `session.json` producer
//! (`tools/lib/ProbeRun.psm1`) and the Python `iss_probe.session` loader:
//! required fields are `schema`, `session_id`, `game_build`, `nmspy`, `pymhf`,
//! `build_mismatch`, and `probes`; `started_at`, `backup_dir`, and `eligibility`
//! are optional. Unknown fields are preserved so they can be copied into the
//! `Run_Record` as source evidence.
//!
//! Malformed metadata is reported as one error per offending field rather than
//! only the first serde failure. No function here opens a file, creates a
//! directory, or reads the game, saves, or backup folders.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::session_log::{Record, RecordBody};

/// The only `session.json` and `Session_Header` schema version this module reads.
pub const SESSION_METADATA_SCHEMA: u32 = 1;

/// File name of the `Session_Metadata` inside a `Session_Directory`.
pub const SESSION_METADATA_FILE: &str = "session.json";

/// Field name used for an error that applies to the whole metadata document.
pub const ROOT_FIELD: &str = "$root";

/// Field name used when `session.json` is absent.
pub const MISSING_METADATA_FIELD: &str = "session.json";

/// One missing, mistyped, or unsupported `session.json` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataFieldError {
    /// The JSON field name, or [`ROOT_FIELD`]/[`MISSING_METADATA_FIELD`].
    pub field: String,
    /// Human-readable reason, suitable for the session selector.
    pub message: String,
}

impl MetadataFieldError {
    /// Creates a field error.
    #[must_use]
    pub fn new(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for MetadataFieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} field `{}`: {}",
            SESSION_METADATA_FILE, self.field, self.message
        )
    }
}

/// Alias for callers that use the shorter name.
pub type MetadataError = MetadataFieldError;

/// Alias for callers that name the metadata document.
pub type SessionMetadataError = MetadataFieldError;

/// The existing `session.json` model, plus any fields a newer producer added.
///
/// Unknown fields live in [`Self::unknown`] and are serialized back unchanged.
/// Required-field validation is performed by [`Self::parse`] so a document with
/// several problems reports all of them; deriving `Deserialize` alone would
/// stop at the first serde error.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SessionMetadata {
    /// Metadata schema version; must be [`SESSION_METADATA_SCHEMA`].
    pub schema: u32,
    /// Session id assigned by the `Probe_Runner`.
    pub session_id: String,
    /// Session start time, when the producer recorded it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// Hello Games build number, or `Unknown`.
    pub game_build: String,
    /// Installed `nmspy` version.
    pub nmspy: String,
    /// `pyMHF` version.
    pub pymhf: String,
    /// True when `nmspy` does not match the `Game_Build`.
    pub build_mismatch: bool,
    /// Probes loaded into the session, in runner order.
    pub probes: Vec<String>,
    /// Verified backup directory recorded by the runner. Display only; the
    /// Companion never opens this path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_dir: Option<String>,
    /// Per-hook eligibility table from the signature scan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eligibility: Option<Map<String, Value>>,
    /// Every field this model does not know, preserved verbatim.
    #[serde(flatten)]
    pub unknown: Map<String, Value>,
}

impl<'de> Deserialize<'de> for SessionMetadata {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(value).map_err(|errors| {
            let detail = errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ");
            serde::de::Error::custom(format!("invalid session metadata: {detail}"))
        })
    }
}

impl SessionMetadata {
    /// Parses and validates `session.json` text.
    ///
    /// Returns every missing, mistyped, or unsupported field. Unknown fields
    /// are retained in [`Self::unknown`]. The text must be a JSON object.
    pub fn parse(text: &str) -> Result<Self, Vec<MetadataFieldError>> {
        let value: Value = serde_json::from_str(text).map_err(|error| {
            vec![MetadataFieldError::new(
                ROOT_FIELD,
                format!("invalid JSON: {error}"),
            )]
        })?;
        Self::from_value(value)
    }

    /// Alias for [`Self::parse`] for callers that name the source format.
    pub fn from_json(text: &str) -> Result<Self, Vec<MetadataFieldError>> {
        Self::parse(text)
    }

    /// Validates an already-parsed JSON value.
    pub fn from_value(value: Value) -> Result<Self, Vec<MetadataFieldError>> {
        let mut object = match value {
            Value::Object(object) => object,
            other => {
                return Err(vec![MetadataFieldError::new(
                    ROOT_FIELD,
                    format!("must be a JSON object, found {}", value_kind(&other)),
                )]);
            }
        };
        let mut errors = Vec::new();

        let schema = take_schema(&mut object, &mut errors);
        let session_id = take_required_string(&mut object, "session_id", &mut errors);
        let started_at = take_optional_string(&mut object, "started_at", &mut errors);
        let game_build = take_required_string(&mut object, "game_build", &mut errors);
        let nmspy = take_required_string(&mut object, "nmspy", &mut errors);
        let pymhf = take_required_string(&mut object, "pymhf", &mut errors);
        let build_mismatch = take_required_bool(&mut object, "build_mismatch", &mut errors);
        let probes = take_probes(&mut object, &mut errors);
        let backup_dir = take_optional_string(&mut object, "backup_dir", &mut errors);
        let eligibility = take_optional_object(&mut object, "eligibility", &mut errors);

        if !errors.is_empty() {
            return Err(errors);
        }

        // All required fields are present and valid, so these are Some.
        Ok(Self {
            schema: schema.unwrap_or_default(),
            session_id: session_id.unwrap_or_default(),
            started_at,
            game_build: game_build.unwrap_or_default(),
            nmspy: nmspy.unwrap_or_default(),
            pymhf: pymhf.unwrap_or_default(),
            build_mismatch: build_mismatch.unwrap_or_default(),
            probes: probes.unwrap_or_default(),
            backup_dir,
            eligibility,
            unknown: object,
        })
    }

    /// Returns an unknown field preserved from the input document.
    #[must_use]
    pub fn unknown_field(&self, name: &str) -> Option<&Value> {
        self.unknown.get(name)
    }

    /// The session start time, when the producer recorded one.
    #[must_use]
    pub fn started_at(&self) -> Option<&str> {
        self.started_at.as_deref()
    }
}

/// Parses `session.json` text into the metadata model.
pub fn parse_session_metadata(text: &str) -> Result<SessionMetadata, Vec<MetadataFieldError>> {
    SessionMetadata::parse(text)
}

/// The `Session_Header` fields used for identity and evidence display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionHeader {
    /// Header schema version.
    pub schema: u32,
    /// Session id written by the Probe.
    pub session_id: String,
    /// `Game_Build` recorded in the header.
    pub game_build: String,
    /// `nmspy` version recorded in the header.
    pub nmspy: String,
    /// `pyMHF` version recorded in the header.
    pub pymhf: String,
    /// `Build_Mismatch` recorded in the header.
    pub build_mismatch: bool,
    /// Probes recorded in the header.
    pub probes: Vec<String>,
    /// Start time recorded in the header.
    pub started_at: String,
}

impl SessionHeader {
    /// Extracts a `Session_Header` from a parsed `session_log` record.
    ///
    /// The record must be a `header` with `seq` 0, `probe` `session`, and a
    /// supported schema. These are the same structural rules used by
    /// `session_log::validate_log`, plus the schema check.
    pub fn from_record(record: &Record) -> Result<Self, String> {
        if record.seq != 0 {
            return Err(format!(
                "session header must have seq 0, found {}",
                record.seq
            ));
        }
        if record.probe != "session" {
            return Err(format!(
                "session header probe must be `session`, found `{}`",
                record.probe
            ));
        }
        let RecordBody::Header {
            schema,
            session_id,
            game_build,
            nmspy,
            pymhf,
            build_mismatch,
            probes,
            started_at,
        } = &record.body
        else {
            return Err(format!(
                "first record must be a session header, found `{}`",
                record.body.kind_name()
            ));
        };
        if *schema != SESSION_METADATA_SCHEMA {
            return Err(format!(
                "unsupported session header schema {schema}; expected {SESSION_METADATA_SCHEMA}"
            ));
        }
        Ok(Self {
            schema: *schema,
            session_id: session_id.clone(),
            game_build: game_build.clone(),
            nmspy: nmspy.clone(),
            pymhf: pymhf.clone(),
            build_mismatch: *build_mismatch,
            probes: probes.clone(),
            started_at: started_at.clone(),
        })
    }

    /// Parses the first `session.jsonl` line as a `Session_Header`.
    pub fn parse_line(line: &str) -> Result<Self, String> {
        let record: Record = serde_json::from_str(line)
            .map_err(|error| format!("invalid session header record: {error}"))?;
        Self::from_record(&record)
    }

    /// Compares the metadata-derived header fields with `Session_Metadata`.
    ///
    /// `session_id` is included. `started_at` is only compared when the
    /// metadata carries it; the existing Python loader otherwise substitutes
    /// its own start time. The returned list is empty for a consistent header.
    #[must_use]
    pub fn inconsistencies_with(&self, metadata: &SessionMetadata) -> Vec<HeaderFieldMismatch> {
        let mut mismatches = Vec::new();
        compare_field(
            &mut mismatches,
            "session_id",
            &metadata.session_id,
            &self.session_id,
        );
        compare_field(
            &mut mismatches,
            "game_build",
            &metadata.game_build,
            &self.game_build,
        );
        compare_field(&mut mismatches, "nmspy", &metadata.nmspy, &self.nmspy);
        compare_field(&mut mismatches, "pymhf", &metadata.pymhf, &self.pymhf);
        if metadata.build_mismatch != self.build_mismatch {
            mismatches.push(HeaderFieldMismatch {
                field: "build_mismatch".to_owned(),
                metadata_value: metadata.build_mismatch.to_string(),
                header_value: self.build_mismatch.to_string(),
            });
        }
        if metadata.probes != self.probes {
            mismatches.push(HeaderFieldMismatch {
                field: "probes".to_owned(),
                metadata_value: format!("{:?}", metadata.probes),
                header_value: format!("{:?}", self.probes),
            });
        }
        if let Some(metadata_started_at) = metadata.started_at.as_deref()
            && metadata_started_at != self.started_at
        {
            mismatches.push(HeaderFieldMismatch {
                field: "started_at".to_owned(),
                metadata_value: metadata_started_at.to_owned(),
                header_value: self.started_at.clone(),
            });
        }
        mismatches
    }
}

fn compare_field(
    mismatches: &mut Vec<HeaderFieldMismatch>,
    field: &str,
    metadata_value: &str,
    header_value: &str,
) {
    if metadata_value != header_value {
        mismatches.push(HeaderFieldMismatch {
            field: field.to_owned(),
            metadata_value: metadata_value.to_owned(),
            header_value: header_value.to_owned(),
        });
    }
}

/// One `Session_Metadata` value that disagrees with the `Session_Header`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderFieldMismatch {
    /// Header/metadata field name.
    pub field: String,
    /// Value from `session.json`.
    pub metadata_value: String,
    /// Value from the first `session.jsonl` record.
    pub header_value: String,
}

/// Which of the three session identity sources a value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentitySource {
    /// The `Session_Directory` name.
    DirectoryName,
    /// `session.json` `session_id`.
    Metadata,
    /// `Session_Header` `session_id`.
    Header,
}

impl IdentitySource {
    /// Human-readable source label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DirectoryName => "session directory name",
            Self::Metadata => "session.json session_id",
            Self::Header => "session.jsonl header session_id",
        }
    }
}

/// One disagreement between two observed identity values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityMismatch {
    /// First source.
    pub left: IdentitySource,
    /// First observed value.
    pub left_value: String,
    /// Second source.
    pub right: IdentitySource,
    /// Second observed value.
    pub right_value: String,
}

/// Every observed session id, and the exact comparison between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityComparison {
    /// `Session_Directory` name.
    pub directory: String,
    /// `session.json` session id, when metadata parsed.
    pub metadata: Option<String>,
    /// `Session_Header` session id, when a valid header was supplied.
    pub header: Option<String>,
}

impl IdentityComparison {
    /// Builds an identity comparison from the three observed values.
    #[must_use]
    pub fn new(
        directory_name: impl Into<String>,
        metadata_id: Option<&str>,
        header_id: Option<&str>,
    ) -> Self {
        Self {
            directory: directory_name.into(),
            metadata: metadata_id.map(str::to_owned),
            header: header_id.map(str::to_owned),
        }
    }

    /// True when metadata and directory names are both present and equal.
    #[must_use]
    pub fn metadata_matches_directory(&self) -> bool {
        self.metadata.as_deref() == Some(self.directory.as_str())
    }

    /// True when metadata and header ids are both present and equal.
    #[must_use]
    pub fn metadata_matches_header(&self) -> bool {
        matches!((&self.metadata, &self.header), (Some(metadata), Some(header)) if metadata == header)
    }

    /// True when directory, metadata, and header are all present and equal.
    #[must_use]
    pub fn all_match(&self) -> bool {
        self.metadata_matches_directory()
            && self.metadata_matches_header()
            && self.header.as_deref() == Some(self.directory.as_str())
    }

    /// Every disagreement among the observed values, with source labels.
    ///
    /// Missing values are not treated as a pair mismatch; the classification
    /// state handles an absent header or malformed metadata separately.
    #[must_use]
    pub fn mismatches(&self) -> Vec<IdentityMismatch> {
        let mut mismatches = Vec::new();
        if let Some(metadata) = &self.metadata {
            if metadata != &self.directory {
                mismatches.push(IdentityMismatch {
                    left: IdentitySource::DirectoryName,
                    left_value: self.directory.clone(),
                    right: IdentitySource::Metadata,
                    right_value: metadata.clone(),
                });
            }
            if let Some(header) = &self.header {
                if metadata != header {
                    mismatches.push(IdentityMismatch {
                        left: IdentitySource::Metadata,
                        left_value: metadata.clone(),
                        right: IdentitySource::Header,
                        right_value: header.clone(),
                    });
                }
                if header != &self.directory {
                    mismatches.push(IdentityMismatch {
                        left: IdentitySource::DirectoryName,
                        left_value: self.directory.clone(),
                        right: IdentitySource::Header,
                        right_value: header.clone(),
                    });
                }
            }
        }
        mismatches
    }
}

/// Alias matching the design's name for the identity value.
pub type SessionIdentity = IdentityComparison;

/// Compares `Session_Directory`, metadata, and header session ids.
#[must_use]
pub fn compare_identity(
    directory_name: &str,
    metadata_id: Option<&str>,
    header_id: Option<&str>,
) -> IdentityComparison {
    IdentityComparison {
        directory: directory_name.to_owned(),
        metadata: metadata_id.map(str::to_owned),
        header: header_id.map(str::to_owned),
    }
}

/// A `Checklist_Definition` reduced to the fields needed for session selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistDefinitionSummary {
    /// Definition name.
    pub name: String,
    /// Probe names the definition applies to.
    pub probes: Vec<String>,
}

impl ChecklistDefinitionSummary {
    /// Creates a definition summary.
    #[must_use]
    pub fn new(name: impl Into<String>, probes: Vec<String>) -> Self {
        Self {
            name: name.into(),
            probes,
        }
    }

    /// True when this definition applies to at least one of `loaded`.
    #[must_use]
    pub fn covers_any(&self, loaded: &[String]) -> bool {
        self.probes
            .iter()
            .any(|probe| loaded.iter().any(|candidate| candidate == probe))
    }
}

/// Alias for callers that use the design's shorter name.
pub type DefinitionSummary = ChecklistDefinitionSummary;

/// What the caller knows about `session.json`.
///
/// `SessionMetadata` is kept unboxed so callers can construct and inspect the
/// valid case directly; the enum is only held by the short-lived candidate and
/// entry values, so the size difference is acceptable.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum MetadataStatus {
    /// The file is absent.
    Missing,
    /// The file exists but one or more fields are invalid.
    Malformed(Vec<MetadataFieldError>),
    /// The file parsed and validated.
    Valid(SessionMetadata),
}

impl MetadataStatus {
    /// Parses metadata text into a status.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match SessionMetadata::parse(text) {
            Ok(metadata) => Self::Valid(metadata),
            Err(errors) => Self::Malformed(errors),
        }
    }

    /// The parsed metadata, when valid.
    #[must_use]
    pub const fn metadata(&self) -> Option<&SessionMetadata> {
        match self {
            Self::Valid(metadata) => Some(metadata),
            Self::Missing | Self::Malformed(_) => None,
        }
    }

    /// Field errors, including the synthetic missing-file error.
    #[must_use]
    pub fn errors(&self) -> Vec<MetadataFieldError> {
        match self {
            Self::Missing => vec![MetadataFieldError::new(
                MISSING_METADATA_FIELD,
                "session.json is missing",
            )],
            Self::Malformed(errors) => errors.clone(),
            Self::Valid(_) => Vec::new(),
        }
    }
}

/// What the caller knows about the first `session.jsonl` record.
#[derive(Debug, Clone, PartialEq)]
pub enum HeaderStatus {
    /// No log or no header has been read.
    Missing,
    /// A header record exists but is malformed or inconsistent.
    Invalid(String),
    /// A valid `Session_Header` was read.
    Valid(SessionHeader),
}

impl HeaderStatus {
    /// Parses a first log line into a status.
    #[must_use]
    pub fn parse_line(line: &str) -> Self {
        match SessionHeader::parse_line(line) {
            Ok(header) => Self::Valid(header),
            Err(error) => Self::Invalid(error),
        }
    }

    /// The parsed header, when valid.
    #[must_use]
    pub const fn header(&self) -> Option<&SessionHeader> {
        match self {
            Self::Valid(header) => Some(header),
            Self::Missing | Self::Invalid(_) => None,
        }
    }
}

/// The app's canonical-path decision for the `Session_Directory`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocationStatus {
    /// The directory resolved as a direct child of the configured output root.
    Valid,
    /// The directory is outside the output root or failed the safety checks.
    Invalid { path: String, reason: String },
}

impl LocationStatus {
    /// A rejected location with its path and reason.
    #[must_use]
    pub fn invalid(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Invalid {
            path: path.into(),
            reason: reason.into(),
        }
    }
}

/// All pure facts used to classify one candidate `Session_Directory`.
///
/// The caller performs all I/O. `log_present` is false when `session.jsonl`
/// does not exist; `header` should be [`HeaderStatus::Missing`] in that case.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionCandidate {
    /// Immediate child directory name, not a full path.
    pub directory_name: String,
    /// `session.json` status.
    pub metadata: MetadataStatus,
    /// First `session.jsonl` record status.
    pub header: HeaderStatus,
    /// Whether `session.jsonl` exists.
    pub log_present: bool,
    /// Canonical-path decision from the app.
    pub location: LocationStatus,
    /// Available `Checklist_Definitions`.
    pub definitions: Vec<ChecklistDefinitionSummary>,
}

impl SessionCandidate {
    /// Creates a candidate with no log, a valid location, and no definitions.
    #[must_use]
    pub fn new(directory_name: impl Into<String>, metadata: MetadataStatus) -> Self {
        Self {
            directory_name: directory_name.into(),
            metadata,
            header: HeaderStatus::Missing,
            log_present: false,
            location: LocationStatus::Valid,
            definitions: Vec::new(),
        }
    }
}

/// Alias emphasizing that a candidate is the input to classification.
pub type SessionClassificationInput = SessionCandidate;

/// The session-list state from the design's discovery/attachment table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionEntryState {
    /// Metadata, identity, supported Probe, and header are all usable.
    Ready,
    /// Metadata is valid and `session.jsonl` has not appeared yet.
    WaitingForLog,
    /// Header is malformed or disagrees with metadata.
    HeaderMismatch,
    /// Metadata session id disagrees with the directory name.
    IdentityMismatch,
    /// `session.json` is missing, malformed, or unsupported.
    MalformedMetadata,
    /// No `Checklist_Definition` covers any loaded Probe.
    UnsupportedProbe,
    /// The directory is outside the configured output root.
    InvalidLocation,
}

impl SessionEntryState {
    /// The exact state label used by the design and UI.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::WaitingForLog => "waiting-for-log",
            Self::HeaderMismatch => "header-mismatch",
            Self::IdentityMismatch => "identity-mismatch",
            Self::MalformedMetadata => "malformed-metadata",
            Self::UnsupportedProbe => "unsupported-probe",
            Self::InvalidLocation => "invalid-location",
        }
    }

    /// Parses a design state label.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "ready" => Some(Self::Ready),
            "waiting-for-log" => Some(Self::WaitingForLog),
            "header-mismatch" => Some(Self::HeaderMismatch),
            "identity-mismatch" => Some(Self::IdentityMismatch),
            "malformed-metadata" => Some(Self::MalformedMetadata),
            "unsupported-probe" => Some(Self::UnsupportedProbe),
            "invalid-location" => Some(Self::InvalidLocation),
            _ => None,
        }
    }

    /// True only for a session that can start a verified checklist run.
    #[must_use]
    pub const fn allows_new_run(self) -> bool {
        matches!(self, Self::Ready)
    }

    /// True when checklist preparation may proceed without observations.
    #[must_use]
    pub const fn allows_preparation(self) -> bool {
        matches!(self, Self::Ready | Self::WaitingForLog)
    }

    /// True when the run may be recorded only as an integrity gap.
    #[must_use]
    pub const fn allows_integrity_gap_run(self) -> bool {
        matches!(self, Self::HeaderMismatch)
    }

    /// True when the session is review-only and no `Run_Record` may be written.
    #[must_use]
    pub const fn is_read_only(self) -> bool {
        matches!(
            self,
            Self::IdentityMismatch
                | Self::MalformedMetadata
                | Self::UnsupportedProbe
                | Self::InvalidLocation
        )
    }
}

impl fmt::Display for SessionEntryState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Alias for the session-list state.
pub type SessionState = SessionEntryState;

/// The result of classifying one candidate `Session_Directory`.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionEntry {
    /// The design-table state.
    pub state: SessionEntryState,
    /// `Session_Directory` name.
    pub directory_name: String,
    /// Valid metadata, when available.
    pub metadata: Option<SessionMetadata>,
    /// Per-field metadata errors, empty when metadata is valid.
    pub metadata_errors: Vec<MetadataFieldError>,
    /// Valid header, when available.
    pub header: Option<SessionHeader>,
    /// Header parse/invariant error, when the header was not valid.
    pub header_error: Option<String>,
    /// All observed identity values and their comparison.
    pub identity: IdentityComparison,
    /// Probes loaded by the session.
    pub loaded_probes: Vec<String>,
    /// Loaded probes with at least one compatible definition.
    pub supported_probes: Vec<String>,
    /// Loaded probes with no compatible definition.
    pub unsupported_probes: Vec<String>,
    /// Definitions that apply to at least one loaded Probe.
    pub compatible_checklists: Vec<ChecklistDefinitionSummary>,
    /// Metadata/header fields that disagree.
    pub header_mismatches: Vec<HeaderFieldMismatch>,
    /// Rejected path and reason for [`SessionEntryState::InvalidLocation`].
    pub location_error: Option<LocationError>,
}

impl SessionEntry {
    /// Classifies a candidate using the design's discovery/attachment table.
    #[must_use]
    pub fn classify(candidate: &SessionCandidate) -> Self {
        let metadata = candidate.metadata.metadata().cloned();
        let metadata_errors = candidate.metadata.errors();
        let header = candidate.header.header().cloned();
        let header_error = match &candidate.header {
            HeaderStatus::Invalid(error) => Some(error.clone()),
            HeaderStatus::Missing | HeaderStatus::Valid(_) => None,
        };
        let identity = compare_identity(
            &candidate.directory_name,
            metadata.as_ref().map(|value| value.session_id.as_str()),
            header.as_ref().map(|value| value.session_id.as_str()),
        );

        let loaded_probes = metadata
            .as_ref()
            .map_or_else(Vec::new, |value| value.probes.clone());
        let compatible_checklists: Vec<ChecklistDefinitionSummary> = candidate
            .definitions
            .iter()
            .filter(|definition| definition.covers_any(&loaded_probes))
            .cloned()
            .collect();
        let supported_probes: Vec<String> = loaded_probes
            .iter()
            .filter(|probe| {
                compatible_checklists
                    .iter()
                    .any(|definition| definition.probes.iter().any(|item| item == *probe))
            })
            .cloned()
            .collect();
        let unsupported_probes: Vec<String> = loaded_probes
            .iter()
            .filter(|probe| !supported_probes.contains(probe))
            .cloned()
            .collect();
        let header_mismatches = match (&metadata, &header) {
            (Some(metadata), Some(header)) => header.inconsistencies_with(metadata),
            _ => Vec::new(),
        };
        let location_error = match &candidate.location {
            LocationStatus::Valid => None,
            LocationStatus::Invalid { path, reason } => Some(LocationError {
                path: path.clone(),
                reason: reason.clone(),
            }),
        };

        // Precedence follows the design table's safety order: location and
        // metadata first, then identity, header integrity, checklist support,
        // log availability, and finally ready.
        let state = if location_error.is_some() {
            SessionEntryState::InvalidLocation
        } else if metadata.is_none() {
            SessionEntryState::MalformedMetadata
        } else if !identity.metadata_matches_directory() {
            SessionEntryState::IdentityMismatch
        } else if !header_mismatches.is_empty()
            || matches!(candidate.header, HeaderStatus::Invalid(_))
            || (matches!(candidate.header, HeaderStatus::Missing) && candidate.log_present)
        {
            SessionEntryState::HeaderMismatch
        } else if compatible_checklists.is_empty() {
            SessionEntryState::UnsupportedProbe
        } else if !candidate.log_present && header.is_none() {
            SessionEntryState::WaitingForLog
        } else {
            SessionEntryState::Ready
        };

        Self {
            state,
            directory_name: candidate.directory_name.clone(),
            metadata,
            metadata_errors,
            header,
            header_error,
            identity,
            loaded_probes,
            supported_probes,
            unsupported_probes,
            compatible_checklists,
            header_mismatches,
            location_error,
        }
    }

    /// The metadata session id, when metadata is valid.
    #[must_use]
    pub fn session_id(&self) -> Option<&str> {
        self.metadata
            .as_ref()
            .map(|metadata| metadata.session_id.as_str())
    }

    /// Start time from metadata, falling back to the header.
    #[must_use]
    pub fn start_time(&self) -> Option<&str> {
        self.metadata
            .as_ref()
            .and_then(SessionMetadata::started_at)
            .or_else(|| {
                self.header
                    .as_ref()
                    .map(|header| header.started_at.as_str())
            })
    }

    /// The recorded backup directory, without opening it.
    #[must_use]
    pub fn backup_dir(&self) -> Option<&str> {
        self.metadata
            .as_ref()
            .and_then(|metadata| metadata.backup_dir.as_deref())
    }
}

/// Rejected `Session_Directory` path and the check that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationError {
    /// Rejected path.
    pub path: String,
    /// Why the location was refused.
    pub reason: String,
}

/// Classifies one candidate `Session_Directory`.
#[must_use]
pub fn classify_session(candidate: &SessionCandidate) -> SessionEntry {
    SessionEntry::classify(candidate)
}

fn take_required_string(
    object: &mut Map<String, Value>,
    field: &str,
    errors: &mut Vec<MetadataFieldError>,
) -> Option<String> {
    match object.remove(field) {
        None => {
            errors.push(MetadataFieldError::new(field, "is required"));
            None
        }
        Some(Value::String(value)) => Some(value),
        Some(other) => {
            errors.push(MetadataFieldError::new(
                field,
                format!("must be a string, found {}", value_kind(&other)),
            ));
            None
        }
    }
}

fn take_optional_string(
    object: &mut Map<String, Value>,
    field: &str,
    errors: &mut Vec<MetadataFieldError>,
) -> Option<String> {
    match object.remove(field) {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(value),
        Some(other) => {
            errors.push(MetadataFieldError::new(
                field,
                format!("must be a string or null, found {}", value_kind(&other)),
            ));
            None
        }
    }
}

fn take_required_bool(
    object: &mut Map<String, Value>,
    field: &str,
    errors: &mut Vec<MetadataFieldError>,
) -> Option<bool> {
    match object.remove(field) {
        None => {
            errors.push(MetadataFieldError::new(field, "is required"));
            None
        }
        Some(Value::Bool(value)) => Some(value),
        Some(other) => {
            errors.push(MetadataFieldError::new(
                field,
                format!("must be a boolean, found {}", value_kind(&other)),
            ));
            None
        }
    }
}

fn take_schema(
    object: &mut Map<String, Value>,
    errors: &mut Vec<MetadataFieldError>,
) -> Option<u32> {
    match object.remove("schema") {
        None => {
            errors.push(MetadataFieldError::new("schema", "is required"));
            None
        }
        Some(Value::Number(value)) => match value.as_u64().and_then(|v| u32::try_from(v).ok()) {
            Some(schema) if schema == SESSION_METADATA_SCHEMA => Some(schema),
            Some(schema) => {
                errors.push(MetadataFieldError::new(
                    "schema",
                    format!("unsupported schema {schema}; expected {SESSION_METADATA_SCHEMA}"),
                ));
                None
            }
            None => {
                errors.push(MetadataFieldError::new(
                    "schema",
                    "must be a non-negative 32-bit integer",
                ));
                None
            }
        },
        Some(other) => {
            errors.push(MetadataFieldError::new(
                "schema",
                format!("must be an integer, found {}", value_kind(&other)),
            ));
            None
        }
    }
}

fn take_probes(
    object: &mut Map<String, Value>,
    errors: &mut Vec<MetadataFieldError>,
) -> Option<Vec<String>> {
    match object.remove("probes") {
        None => {
            errors.push(MetadataFieldError::new("probes", "is required"));
            None
        }
        Some(Value::Array(values)) => {
            let mut probes = Vec::with_capacity(values.len());
            let mut valid = true;
            for (index, value) in values.into_iter().enumerate() {
                match value {
                    Value::String(probe) => probes.push(probe),
                    other => {
                        errors.push(MetadataFieldError::new(
                            "probes",
                            format!(
                                "entry {index} must be a string, found {}",
                                value_kind(&other)
                            ),
                        ));
                        valid = false;
                    }
                }
            }
            valid.then_some(probes)
        }
        Some(other) => {
            errors.push(MetadataFieldError::new(
                "probes",
                format!("must be an array of strings, found {}", value_kind(&other)),
            ));
            None
        }
    }
}

fn take_optional_object(
    object: &mut Map<String, Value>,
    field: &str,
    errors: &mut Vec<MetadataFieldError>,
) -> Option<Map<String, Value>> {
    match object.remove(field) {
        None | Some(Value::Null) => None,
        Some(Value::Object(value)) => Some(value),
        Some(other) => {
            errors.push(MetadataFieldError::new(
                field,
                format!("must be an object, found {}", value_kind(&other)),
            ));
            None
        }
    }
}

fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SESSION_ID: &str = "20261206T150000Z-3fa2";

    fn metadata_json() -> String {
        json!({
            "schema": 1,
            "session_id": SESSION_ID,
            "started_at": "2026-12-06T15:00:00Z",
            "game_build": "187408",
            "nmspy": "187080.0",
            "pymhf": "0.2.5",
            "build_mismatch": true,
            "probes": ["take_trace"],
            "backup_dir": r"C:\Users\theon\NMS-Save-Backups\NMS-test",
            "eligibility": {
                "probe.take_trace.Take": {
                    "status": "unique",
                    "target_valid": true,
                    "pattern": "48 89 5C 24",
                    "overlaps": []
                }
            },
            "future_field": { "kept": true }
        })
        .to_string()
    }

    fn metadata() -> SessionMetadata {
        SessionMetadata::parse(&metadata_json()).expect("valid metadata")
    }

    fn header() -> SessionHeader {
        SessionHeader {
            schema: 1,
            session_id: SESSION_ID.to_owned(),
            game_build: "187408".to_owned(),
            nmspy: "187080.0".to_owned(),
            pymhf: "0.2.5".to_owned(),
            build_mismatch: true,
            probes: vec!["take_trace".to_owned()],
            started_at: "2026-12-06T15:00:00Z".to_owned(),
        }
    }

    fn definition(name: &str, probes: &[&str]) -> ChecklistDefinitionSummary {
        ChecklistDefinitionSummary::new(
            name,
            probes.iter().map(|probe| (*probe).to_owned()).collect(),
        )
    }

    fn ready_candidate() -> SessionCandidate {
        SessionCandidate {
            directory_name: SESSION_ID.to_owned(),
            metadata: MetadataStatus::Valid(metadata()),
            header: HeaderStatus::Valid(header()),
            log_present: true,
            location: LocationStatus::Valid,
            definitions: vec![definition("take_trace", &["take_trace"])],
        }
    }

    #[test]
    fn parses_producer_metadata_and_preserves_unknown_fields() {
        let parsed = metadata();
        assert_eq!(parsed.schema, 1);
        assert_eq!(parsed.session_id, SESSION_ID);
        assert_eq!(parsed.started_at(), Some("2026-12-06T15:00:00Z"));
        assert_eq!(parsed.game_build, "187408");
        assert_eq!(parsed.nmspy, "187080.0");
        assert_eq!(parsed.pymhf, "0.2.5");
        assert!(parsed.build_mismatch);
        assert_eq!(parsed.probes, vec!["take_trace"]);
        assert_eq!(
            parsed.backup_dir.as_deref(),
            Some(r"C:\Users\theon\NMS-Save-Backups\NMS-test")
        );
        assert_eq!(
            parsed
                .eligibility
                .as_ref()
                .and_then(|value| value.get("probe.take_trace.Take"))
                .and_then(|value| value.get("status"))
                .and_then(Value::as_str),
            Some("unique")
        );
        assert_eq!(
            parsed.unknown_field("future_field"),
            Some(&json!({ "kept": true }))
        );

        let round_trip = serde_json::to_value(&parsed).expect("metadata serializes");
        assert_eq!(round_trip["future_field"], json!({ "kept": true }));
        assert_eq!(round_trip["session_id"], json!(SESSION_ID));
    }

    #[test]
    fn reports_every_missing_required_field() {
        let errors = SessionMetadata::parse("{}").expect_err("empty metadata is invalid");
        let fields: Vec<&str> = errors.iter().map(|error| error.field.as_str()).collect();
        assert_eq!(
            fields,
            vec![
                "schema",
                "session_id",
                "game_build",
                "nmspy",
                "pymhf",
                "build_mismatch",
                "probes"
            ]
        );
        assert!(errors.iter().all(|error| error.message == "is required"));
    }

    #[test]
    fn reports_mistyped_fields_without_short_circuiting() {
        let errors = SessionMetadata::parse(
            &json!({
                "schema": 1,
                "session_id": 7,
                "game_build": "187408",
                "nmspy": "187080.0",
                "pymhf": "0.2.5",
                "build_mismatch": "yes",
                "probes": ["take_trace", 9],
                "backup_dir": 12,
                "eligibility": []
            })
            .to_string(),
        )
        .expect_err("mistyped metadata is invalid");

        let fields: Vec<&str> = errors.iter().map(|error| error.field.as_str()).collect();
        assert_eq!(
            fields,
            vec![
                "session_id",
                "build_mismatch",
                "probes",
                "backup_dir",
                "eligibility"
            ]
        );
        assert!(errors[0].message.contains("must be a string"));
        assert!(errors[1].message.contains("must be a boolean"));
        assert!(errors[2].message.contains("entry 1"));
        assert!(errors[3].message.contains("must be a string or null"));
        assert!(errors[4].message.contains("must be an object"));
    }

    #[test]
    fn rejects_unsupported_schema_with_its_field() {
        let mut value = serde_json::to_value(metadata()).expect("metadata serializes");
        value["schema"] = json!(2);
        let errors = SessionMetadata::from_value(value).expect_err("schema 2 is unsupported");
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].field, "schema");
        assert!(errors[0].message.contains("unsupported schema 2"));

        let mut value = serde_json::to_value(metadata()).expect("metadata serializes");
        value["schema"] = json!(2);
        let direct: Result<SessionMetadata, _> = serde_json::from_str(&value.to_string());
        assert!(direct.is_err(), "serde deserialization must validate too");
    }

    #[test]
    fn accepts_missing_optional_fields_and_preserves_unknown_fields() {
        let value = json!({
            "schema": 1,
            "session_id": SESSION_ID,
            "game_build": "187408",
            "nmspy": "187080.0",
            "pymhf": "0.2.5",
            "build_mismatch": false,
            "probes": [],
            "future": 1
        });
        let parsed = SessionMetadata::from_value(value).expect("optional fields may be absent");
        assert_eq!(parsed.started_at, None);
        assert_eq!(parsed.backup_dir, None);
        assert_eq!(parsed.eligibility, None);
        assert_eq!(parsed.unknown_field("future"), Some(&json!(1)));
    }

    #[test]
    fn invalid_json_and_non_object_have_root_errors() {
        let errors = SessionMetadata::parse("{").expect_err("invalid JSON");
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].field, ROOT_FIELD);
        assert!(errors[0].message.contains("invalid JSON"));

        let errors = SessionMetadata::parse("[]").expect_err("array is not metadata");
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].field, ROOT_FIELD);
        assert!(errors[0].message.contains("must be a JSON object"));
    }

    #[test]
    fn header_parse_uses_session_log_model_and_checks_invariants() {
        let line = serde_json::to_string(&Record {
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
                probes: vec!["take_trace".to_owned()],
                started_at: "2026-12-06T15:00:00Z".to_owned(),
            },
        })
        .expect("header serializes");
        assert_eq!(
            SessionHeader::parse_line(&line).expect("valid header"),
            header()
        );

        let mut wrong_seq: Value = serde_json::from_str(&line).expect("header JSON");
        wrong_seq["seq"] = json!(1);
        let error = SessionHeader::parse_line(&wrong_seq.to_string()).expect_err("seq must be 0");
        assert!(error.contains("seq 0"));

        let mut missing_field: Value = serde_json::from_str(&line).expect("header JSON");
        missing_field
            .as_object_mut()
            .expect("header object")
            .remove("nmspy");
        let error =
            SessionHeader::parse_line(&missing_field.to_string()).expect_err("nmspy is required");
        assert!(error.contains("nmspy"));
    }

    #[test]
    fn identity_comparison_names_each_observed_value() {
        let all = compare_identity(SESSION_ID, Some(SESSION_ID), Some(SESSION_ID));
        assert!(all.all_match());
        assert_eq!(all.mismatches(), Vec::<IdentityMismatch>::new());
        assert!(SessionIdentity::new(SESSION_ID, Some(SESSION_ID), Some(SESSION_ID)).all_match());

        let directory = compare_identity("other", Some(SESSION_ID), Some(SESSION_ID));
        assert!(!directory.metadata_matches_directory());
        let mismatches = directory.mismatches();
        assert_eq!(mismatches.len(), 2);
        assert_eq!(mismatches[0].left, IdentitySource::DirectoryName);
        assert_eq!(mismatches[0].left_value, "other");
        assert_eq!(mismatches[0].right_value, SESSION_ID);

        let header = compare_identity(SESSION_ID, Some(SESSION_ID), Some("other"));
        assert!(header.metadata_matches_directory());
        assert!(!header.metadata_matches_header());
        assert_eq!(header.mismatches().len(), 2);

        let all_differ = compare_identity("a", Some("b"), Some("c"));
        assert_eq!(all_differ.mismatches().len(), 3);

        let no_header = compare_identity(SESSION_ID, Some(SESSION_ID), None);
        assert!(no_header.metadata_matches_directory());
        assert!(!no_header.all_match());
        assert_eq!(no_header.mismatches(), Vec::<IdentityMismatch>::new());
    }

    #[test]
    fn classifies_ready_and_waiting_for_log() {
        let ready = classify_session(&ready_candidate());
        assert_eq!(ready.state, SessionEntryState::Ready);
        assert_eq!(ready.state.as_str(), "ready");
        assert!(ready.state.allows_new_run());
        assert_eq!(ready.session_id(), Some(SESSION_ID));
        assert_eq!(ready.start_time(), Some("2026-12-06T15:00:00Z"));
        assert_eq!(
            ready.backup_dir(),
            Some(r"C:\Users\theon\NMS-Save-Backups\NMS-test")
        );
        assert_eq!(ready.supported_probes, vec!["take_trace"]);
        assert_eq!(ready.unsupported_probes, Vec::<String>::new());

        let mut waiting = ready_candidate();
        waiting.header = HeaderStatus::Missing;
        waiting.log_present = false;
        let entry = classify_session(&waiting);
        assert_eq!(entry.state, SessionEntryState::WaitingForLog);
        assert!(entry.state.allows_preparation());
        assert!(!entry.state.allows_new_run());
    }

    #[test]
    fn classifies_header_and_identity_mismatches() {
        let mut header_mismatch = ready_candidate();
        let mut changed = header();
        changed.session_id = "20261206T150000Z-ffff".to_owned();
        header_mismatch.header = HeaderStatus::Valid(changed);
        let entry = classify_session(&header_mismatch);
        assert_eq!(entry.state, SessionEntryState::HeaderMismatch);
        assert!(entry.state.allows_integrity_gap_run());
        assert_eq!(entry.header_mismatches[0].field, "session_id");
        assert_eq!(entry.identity.metadata, Some(SESSION_ID.to_owned()));
        assert_eq!(
            entry.identity.header.as_deref(),
            Some("20261206T150000Z-ffff")
        );

        let mut header_fields = ready_candidate();
        let mut changed = header();
        changed.game_build = "186923".to_owned();
        header_fields.header = HeaderStatus::Valid(changed);
        let entry = classify_session(&header_fields);
        assert_eq!(entry.state, SessionEntryState::HeaderMismatch);
        assert_eq!(entry.header_mismatches[0].field, "game_build");

        let mut malformed_header = ready_candidate();
        malformed_header.header = HeaderStatus::Invalid("missing nmspy".to_owned());
        let entry = classify_session(&malformed_header);
        assert_eq!(entry.state, SessionEntryState::HeaderMismatch);
        assert_eq!(entry.header_error.as_deref(), Some("missing nmspy"));

        let mut identity = ready_candidate();
        identity.directory_name = "20261206T150000Z-ffff".to_owned();
        let entry = classify_session(&identity);
        assert_eq!(entry.state, SessionEntryState::IdentityMismatch);
        assert!(entry.state.is_read_only());
        assert_eq!(entry.identity.directory, "20261206T150000Z-ffff");
        assert_eq!(entry.identity.metadata.as_deref(), Some(SESSION_ID));
    }

    #[test]
    fn classifies_malformed_metadata_unsupported_probe_and_invalid_location() {
        let mut missing = ready_candidate();
        missing.metadata = MetadataStatus::Missing;
        let entry = classify_session(&missing);
        assert_eq!(entry.state, SessionEntryState::MalformedMetadata);
        assert_eq!(entry.metadata_errors[0].field, MISSING_METADATA_FIELD);
        assert!(entry.metadata.is_none());

        let mut malformed = ready_candidate();
        malformed.metadata =
            MetadataStatus::Malformed(vec![MetadataFieldError::new("session_id", "is required")]);
        let entry = classify_session(&malformed);
        assert_eq!(entry.state, SessionEntryState::MalformedMetadata);
        assert_eq!(entry.metadata_errors[0].field, "session_id");

        let mut unsupported = ready_candidate();
        unsupported.definitions = vec![definition("inventory_layout", &["inventory_layout"])];
        let entry = classify_session(&unsupported);
        assert_eq!(entry.state, SessionEntryState::UnsupportedProbe);
        assert_eq!(entry.unsupported_probes, vec!["take_trace"]);
        assert_eq!(
            entry.compatible_checklists,
            Vec::<ChecklistDefinitionSummary>::new()
        );

        let mut invalid = ready_candidate();
        invalid.location = LocationStatus::invalid("C:\\outside", "outside the output root");
        let entry = classify_session(&invalid);
        assert_eq!(entry.state, SessionEntryState::InvalidLocation);
        assert_eq!(
            entry.location_error,
            Some(LocationError {
                path: "C:\\outside".to_owned(),
                reason: "outside the output root".to_owned()
            })
        );
    }

    #[test]
    fn multi_probe_sessions_require_a_compatible_checklist_choice() {
        let mut candidate = ready_candidate();
        candidate.metadata = MetadataStatus::Valid(SessionMetadata {
            probes: vec!["take_trace".to_owned(), "reach_watch".to_owned()],
            ..metadata()
        });
        candidate.header = HeaderStatus::Valid(SessionHeader {
            probes: vec!["take_trace".to_owned(), "reach_watch".to_owned()],
            ..header()
        });
        candidate.definitions = vec![
            definition("take_trace", &["take_trace"]),
            definition("entry_points", &["entry_points"]),
        ];

        let entry = classify_session(&candidate);
        assert_eq!(entry.state, SessionEntryState::Ready);
        assert_eq!(entry.supported_probes, vec!["take_trace"]);
        assert_eq!(entry.unsupported_probes, vec!["reach_watch"]);
        assert_eq!(
            entry
                .compatible_checklists
                .iter()
                .map(|checklist| checklist.name.as_str())
                .collect::<Vec<_>>(),
            vec!["take_trace"]
        );

        candidate.definitions = vec![
            definition("take_trace", &["take_trace"]),
            definition("reach_watch", &["reach_watch"]),
        ];
        let entry = classify_session(&candidate);
        assert_eq!(entry.state, SessionEntryState::Ready);
        assert_eq!(entry.compatible_checklists.len(), 2);
        assert_eq!(entry.unsupported_probes, Vec::<String>::new());
    }

    #[test]
    fn state_labels_round_trip() {
        for state in [
            SessionEntryState::Ready,
            SessionEntryState::WaitingForLog,
            SessionEntryState::HeaderMismatch,
            SessionEntryState::IdentityMismatch,
            SessionEntryState::MalformedMetadata,
            SessionEntryState::UnsupportedProbe,
            SessionEntryState::InvalidLocation,
        ] {
            assert_eq!(SessionEntryState::parse(state.as_str()), Some(state));
        }
        assert_eq!(SessionEntryState::parse("unknown"), None);
    }
}
