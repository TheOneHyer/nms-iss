//! Versioned `Run_Record` state, revisions, and durable-write models.
//!
//! `RunRecord` is the Companion's only durable state. It ties one checklist
//! execution to its `Session_Directory`, `Checklist_Definition` identity, session
//! evidence, and per-step evidence. The model is deliberately pure: this
//! module serializes values and decides old/new write and recovery outcomes,
//! but performs no filesystem access, reads no clock, and never opens a game,
//! saves, or backup path.
//!
//! The record distinguishes source provenance for every `Step_Field` value:
//! `user`, `metadata`, or `log`. Schema 2 replaces the user-marked
//! `probe_check` status with recorded [`CheckerResult`] values; the old status
//! and its revisions are retained only as [`LegacyProbeCheck`] data after a
//! confirmed schema-1 migration. There is still no field for a
//! `Confidence_Tag` or a `Fact_Entry`, and `RunRecord::parse` rejects documents
//! that try to add one.
//!
//! Atomic persistence is modelled by [`WriteTransaction`]. A failed stage
//! leaves the complete previous record current (or absence when there was no
//! previous record) and keeps the new record in memory as unsaved; the
//! interrupted `.tmp` file is preserved as evidence rather than deleted.
//! [`RecoveryPlan`] models the required user confirmation before a recovery
//! record is created from malformed current JSON or a leftover temp file.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::companion_checklist::{
    ChecklistDefinition, ChecklistStep, CrossCheckPrompt, DefinitionId, FieldSource, FieldType,
    ObservationSpec, Phase, ScreenshotPrompt, StepField,
};
use crate::companion_session::{SessionHeader, SessionMetadata};
pub use crate::companion_tail::{AffectedLineRange, IntegrityCounters};
use crate::companion_tail::{EvidenceKey, IntegrityState, TailStatus};

/// The `Run_Record` schema version this module writes.
///
/// Schema 1 remains readable so an existing record can be migrated only after
/// explicit user confirmation; schema 2 is the only version written.
pub const RUN_RECORD_SCHEMA: u32 = 2;

/// The schema versions [`RunRecord::parse`] accepts.
pub const READABLE_RUN_RECORD_SCHEMAS: [u32; 2] = [1, RUN_RECORD_SCHEMA];

/// Alias that makes the versioned-schema role explicit at call sites.
pub const RUN_RECORD_SCHEMA_VERSION: u32 = RUN_RECORD_SCHEMA;

/// Current `Run_Record` file name inside a run directory.
pub const RUN_RECORD_FILE: &str = "run-record.json";

/// Byte-identical schema-1 copy written beside the record during migration.
pub const RUN_RECORD_SCHEMA_1_FILE: &str = "run-record.schema-1.json";

/// Atomic temporary file name used while replacing [`RUN_RECORD_FILE`].
pub const RUN_RECORD_TEMP_FILE: &str = "run-record.json.tmp";

/// The `Session_Directory`-relative `Session_Log` path used by default.
pub const DEFAULT_SESSION_LOG: &str = "session.jsonl";

/// Prefix for stable annotation ids (`a-1`, `a-2`, ...).
pub const ANNOTATION_ID_PREFIX: &str = "a";
/// Prefix for stable screenshot ids.
pub const SCREENSHOT_ID_PREFIX: &str = "s";
/// Prefix for stable anomaly ids.
pub const ANOMALY_ID_PREFIX: &str = "x";
/// Prefix for stable gap ids.
pub const GAP_ID_PREFIX: &str = "g";
/// Prefix for stable `Cross_Check` ids.
pub const CROSS_CHECK_ID_PREFIX: &str = "cc";

/// Keys that would represent a `Confidence_Tag`, `Fact_Entry`, or a singular
/// automatic checker claim. Schema-2 `checker_results` are recorded command
/// evidence and are allowed; the legacy singular claim keys remain forbidden.
pub const FORBIDDEN_CLAIM_KEYS: [&str; 15] = [
    "confidence",
    "confidence_tag",
    "confidence-tag",
    "confidenceTag",
    "fact_entry",
    "fact-entry",
    "factEntry",
    "probe_check_result",
    "probe-check-result",
    "probeCheckResult",
    "automatic_outcome",
    "automatic-outcome",
    "automaticOutcome",
    "checker_result",
    "checkerResult",
];

/// A stable ``Evidence_Item`` id. Ids are assigned once and retained in the
/// record so a restart does not duplicate evidence.
pub type EvidenceItemId = String;

/// Alias for callers that omit the `Item` suffix.
pub type EvidenceId = EvidenceItemId;

/// Stable run id assigned by the Companion.
pub type RunId = String;
/// Stable session id assigned by the `Probe_Runner`.
pub type SessionId = String;
/// Alias for the checklist identity stored in the record.
pub type ChecklistIdentity = DefinitionId;

/// A parse or schema error for a `Run_Record`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunRecordError {
    /// The document is not valid JSON for the `Run_Record` model.
    InvalidJson(String),
    /// The document declares an unsupported schema version.
    UnsupportedSchema { found: u32, expected: u32 },
    /// The document tries to carry a `Confidence_Tag`, `Fact_Entry`, or automatic
    /// checker result.
    ForbiddenClaim { key: String },
}

impl fmt::Display for RunRecordError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidJson(error) => write!(formatter, "invalid `Run_Record`: {error}"),
            Self::UnsupportedSchema { found, expected } => write!(
                formatter,
                "unsupported `Run_Record` schema {found}; expected {expected}"
            ),
            Self::ForbiddenClaim { key } => write!(
                formatter,
                "`Run_Record` must not contain a `Confidence_Tag`, `Fact_Entry`, or automatic checker result (`{key}`)"
            ),
        }
    }
}

impl std::error::Error for RunRecordError {}

/// Creates a stable id from `prefix` and a monotonic `counter`.
///
/// The caller persists the result immediately; ids are never derived from
/// mutable evidence content, so later revisions keep the same id.
#[must_use]
pub fn evidence_id(prefix: &str, counter: u64) -> EvidenceItemId {
    format!("{prefix}-{counter}")
}

/// Returns the first unused `prefix-N` id, starting at 1.
///
/// This is a pure helper for the store: the selected id is then written into
/// the `Run_Record` and reused on resume.
#[must_use]
pub fn next_evidence_id<'a>(
    prefix: &str,
    existing: impl IntoIterator<Item = &'a str>,
) -> EvidenceItemId {
    let used: BTreeSet<&str> = existing.into_iter().collect();
    let mut counter = 1_u64;
    loop {
        let candidate = evidence_id(prefix, counter);
        if !used.contains(candidate.as_str()) {
            return candidate;
        }
        counter += 1;
    }
}

/// True when a `Session_Directory`-relative reference is safe to store.
///
/// References use forward slashes and never start with a drive/UNC prefix or
/// contain a parent-directory segment. The app still performs canonical-path
/// authorization before any I/O; this check keeps the durable data relocatable.
#[must_use]
pub fn is_session_relative_reference(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.starts_with('\\') {
        return false;
    }
    if path.contains(':') || path.contains('\0') {
        return false;
    }
    let mut saw_segment = false;
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return false;
        }
        saw_segment = true;
    }
    saw_segment
}

/// Recursively finds the first key that would represent a forbidden claim.
///
/// Matching ignores case and `_`/`-` separators, so `confidence_tag`,
/// `confidence-tag`, and `confidenceTag` are all rejected.
#[must_use]
pub fn find_forbidden_claim_key(value: &Value) -> Option<&'static str> {
    match value {
        Value::Object(object) => {
            for key in object.keys() {
                if let Some(forbidden) = canonical_claim_key(key) {
                    return Some(forbidden);
                }
            }
            for child in object.values() {
                if let Some(forbidden) = find_forbidden_claim_key(child) {
                    return Some(forbidden);
                }
            }
            None
        }
        Value::Array(items) => items.iter().find_map(find_forbidden_claim_key),
        _ => None,
    }
}

fn canonical_claim_key(key: &str) -> Option<&'static str> {
    let normalized: String = key
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect();
    FORBIDDEN_CLAIM_KEYS.iter().copied().find(|candidate| {
        let candidate_normalized: String = candidate
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .flat_map(char::to_lowercase)
            .collect();
        candidate_normalized == normalized
    })
}

/// Who created a Marker/`Probe_Snapshot` registration.
///
/// `auto-registered` values are produced only by the live `Auto_Registration`
/// rules; `user` values come from an explicit app-local action or an assignment
/// of a `Pending_Observation`. Both remain user-reversible evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RegistrationProvenance {
    /// Created by the user through an explicit action.
    #[default]
    User,
    /// Created by an `Auto_Registration` rule.
    AutoRegistered,
}

impl RegistrationProvenance {
    /// The design's provenance label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::AutoRegistered => "auto-registered",
        }
    }

    /// Parses a provenance label.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "user" => Some(Self::User),
            "auto-registered" => Some(Self::AutoRegistered),
            _ => None,
        }
    }
}

impl fmt::Display for RegistrationProvenance {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One committed change. `previous` and `new` are JSON values so the same
/// revision shape works for strings, numbers, statuses, and associations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    /// RFC 3339 change time supplied by the caller's clock.
    pub at: String,
    /// The value that was current before this change.
    pub previous: Value,
    /// The value committed by this change.
    pub new: Value,
    /// Optional user-entered correction reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Provenance of the change when it belongs to a registration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<RegistrationProvenance>,
}

impl Revision {
    /// Creates a revision without a correction reason.
    #[must_use]
    pub fn new(at: impl Into<String>, previous: impl Into<Value>, new: impl Into<Value>) -> Self {
        Self {
            at: at.into(),
            previous: previous.into(),
            new: new.into(),
            reason: None,
            provenance: None,
        }
    }

    /// Attaches a correction reason.
    #[must_use]
    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// Attaches a correction reason when the user supplied one.
    #[must_use]
    pub fn with_optional_reason(mut self, reason: Option<impl Into<String>>) -> Self {
        self.reason = reason.map(Into::into);
        self
    }

    /// Records who made the change.
    #[must_use]
    pub const fn with_provenance(mut self, provenance: RegistrationProvenance) -> Self {
        self.provenance = Some(provenance);
        self
    }
}

/// Where a `Step_Field` value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Provenance {
    /// Entered or explicitly confirmed by the user.
    #[default]
    User,
    /// Derived from `Session_Metadata`.
    Metadata,
    /// Derived from a `Session_Log` observation.
    Log,
    /// Derived from recorded `Pipeline_Evidence`.
    Pipeline,
    /// Derived from the latest current `Checker_Result`.
    Checker,
}

impl Provenance {
    /// The design's source label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Metadata => "metadata",
            Self::Log => "log",
            Self::Pipeline => "pipeline",
            Self::Checker => "checker",
        }
    }

    /// Parses a source label.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "user" => Some(Self::User),
            "metadata" => Some(Self::Metadata),
            "log" => Some(Self::Log),
            "pipeline" => Some(Self::Pipeline),
            "checker" => Some(Self::Checker),
            _ => None,
        }
    }
}

impl fmt::Display for Provenance {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Alias that makes the `Step_Field` role explicit.
pub type FieldProvenance = Provenance;

/// A stable marker reference carried by an [`ObservationReference`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarkerReference {
    /// Marker record sequence number.
    pub seq: u64,
    /// 1-based `Session_Log` line.
    pub line: usize,
    /// Game-produced marker number. The Companion never allocates one.
    pub number: u64,
}

impl MarkerReference {
    /// Creates a marker reference.
    #[must_use]
    pub const fn new(seq: u64, line: usize, number: u64) -> Self {
        Self { seq, line, number }
    }
}

/// One record location inside an [`ObservationReference`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationRecordRef {
    /// Record sequence number.
    pub seq: u64,
    /// 1-based `Session_Log` line.
    pub line: usize,
    /// Record timestamp.
    pub t: String,
    /// Probe-specific snapshot, call, sample, or window identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    /// Selected context values, keyed by their JSON Pointer.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub context: BTreeMap<String, Value>,
}

impl ObservationRecordRef {
    /// Creates a record reference.
    #[must_use]
    pub fn new(seq: u64, line: usize, t: impl Into<String>) -> Self {
        Self {
            seq,
            line,
            t: t.into(),
            id: None,
            context: BTreeMap::new(),
        }
    }

    /// Attaches a Probe-specific stable id.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Value>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Adds one context value.
    #[must_use]
    pub fn with_context(mut self, pointer: impl Into<String>, value: impl Into<Value>) -> Self {
        self.context.insert(pointer.into(), value.into());
        self
    }

    /// Stable id text used for resume deduplication.
    ///
    /// A Probe-specific id wins; otherwise the sequence is the stable fallback.
    #[must_use]
    pub fn stable_id(&self) -> String {
        match &self.id {
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
            None => format!("seq:{}", self.seq),
        }
    }
}

/// The stable join between a `Run_Record` annotation and the `Session_Log`.
///
/// Marker resolution and `Probe_Snapshot` resolution are independent: the
/// optional marker describes the interval context while `records` holds the
/// selected observation(s). No field can synthesize a game-produced number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationReference {
    /// Session id the reference belongs to.
    pub session_id: String,
    /// Checklist-defined selector id.
    pub selector: String,
    /// Probe that produced the observation.
    pub probe: String,
    /// `Session_Log` record kind (`marker`, `observation`, ...).
    pub kind: String,
    /// Selected records in deterministic log order.
    #[serde(default)]
    pub records: Vec<ObservationRecordRef>,
    /// Marker interval context, when the selector uses one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker: Option<MarkerReference>,
    /// True when the observation was read through an unverified `nmspy` layout.
    #[serde(default)]
    pub layout_unverified: bool,
}

impl ObservationReference {
    /// Creates an empty reference for the given identity.
    #[must_use]
    pub fn new(
        session_id: impl Into<String>,
        selector: impl Into<String>,
        probe: impl Into<String>,
        kind: impl Into<String>,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            selector: selector.into(),
            probe: probe.into(),
            kind: kind.into(),
            records: Vec::new(),
            marker: None,
            layout_unverified: false,
        }
    }

    /// Appends one resolved record.
    #[must_use]
    pub fn with_record(mut self, record: ObservationRecordRef) -> Self {
        self.records.push(record);
        self
    }

    /// Attaches Marker interval context.
    #[must_use]
    pub fn with_marker(mut self, marker: MarkerReference) -> Self {
        self.marker = Some(marker);
        self
    }

    /// Marks the referenced observation as layout-unverified.
    #[must_use]
    pub const fn with_layout_unverified(mut self, layout_unverified: bool) -> Self {
        self.layout_unverified = layout_unverified;
        self
    }

    /// True when no record was resolved. The UI shows `none observed`.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Stable deduplication keys for every resolved record.
    ///
    /// Keys use session id, selector, sequence, kind, and stable observation
    /// id, matching the tail's resume/deduplication rule.
    #[must_use]
    pub fn evidence_keys(&self) -> Vec<EvidenceKey> {
        let mut keys: Vec<EvidenceKey> = self
            .records
            .iter()
            .map(|record| EvidenceKey {
                session_id: Some(self.session_id.clone()),
                selector: self.selector.clone(),
                seq: record.seq,
                kind: self.kind.clone(),
                stable_id: Some(record.stable_id()),
            })
            .collect();
        if keys.is_empty()
            && let Some(marker) = &self.marker
        {
            keys.push(EvidenceKey {
                session_id: Some(self.session_id.clone()),
                selector: self.selector.clone(),
                seq: marker.seq,
                kind: self.kind.clone(),
                stable_id: Some(marker.number.to_string()),
            });
        }
        keys
    }

    /// Alias for [`Self::evidence_keys`].
    #[must_use]
    pub fn dedup_keys(&self) -> Vec<EvidenceKey> {
        self.evidence_keys()
    }
}

/// A current or superseded annotation value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnnotationValue {
    /// User-entered label.
    pub label: String,
    /// Confirmed observation reference.
    pub reference: ObservationReference,
}

impl AnnotationValue {
    /// Creates an annotation value.
    #[must_use]
    pub const fn new(label: String, reference: ObservationReference) -> Self {
        Self { label, reference }
    }
}

/// A Marker or `Probe_Snapshot` label.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Annotation {
    /// Stable evidence id, retained across revisions and restarts.
    pub id: EvidenceItemId,
    /// Current label.
    pub label: String,
    /// Current confirmed observation reference.
    pub reference: ObservationReference,
    /// Superseded label/reference pairs, oldest first.
    #[serde(default)]
    pub superseded: Vec<AnnotationValue>,
    /// Complete change history.
    #[serde(default)]
    pub revisions: Vec<Revision>,
    /// Whether this registration was created by the user or `Auto_Registration`.
    #[serde(default)]
    pub provenance: RegistrationProvenance,
    /// `Auto_Registration` rule that created the current registration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

impl Annotation {
    /// Creates an annotation with no revision history.
    #[must_use]
    pub const fn new(id: EvidenceItemId, label: String, reference: ObservationReference) -> Self {
        Self {
            id,
            label,
            reference,
            superseded: Vec::new(),
            revisions: Vec::new(),
            provenance: RegistrationProvenance::User,
            rule: None,
        }
    }

    /// Marks the registration provenance.
    #[must_use]
    pub const fn with_provenance(mut self, provenance: RegistrationProvenance) -> Self {
        self.provenance = provenance;
        self
    }

    /// Records the `Auto_Registration` rule that created this registration.
    #[must_use]
    pub fn with_rule(mut self, rule: impl Into<String>) -> Self {
        self.rule = Some(rule.into());
        self
    }

    /// Replaces the current label and/or reference while retaining both old
    /// values in `superseded` and the revision history.
    pub fn revise(
        &mut self,
        at: impl Into<String>,
        label: String,
        reference: ObservationReference,
        reason: Option<String>,
    ) {
        let previous = AnnotationValue::new(self.label.clone(), self.reference.clone());
        let new = AnnotationValue::new(label.clone(), reference.clone());
        let previous_json = serde_json::to_value(&previous).unwrap_or(Value::Null);
        let new_json = serde_json::to_value(&new).unwrap_or(Value::Null);
        self.revisions
            .push(Revision::new(at, previous_json, new_json).with_optional_reason(reason));
        self.superseded.push(previous);
        self.label = label;
        self.reference = reference;
    }
}

/// A `Step_Field` value with its source provenance and revision history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldValue {
    /// Current value. Invalid user text is retained by the editor; validation
    /// belongs to the field-validation layer, not this data model.
    pub value: Value,
    /// `user`, `metadata`, or `log`.
    pub provenance: Provenance,
    /// Observation reference for `log`-derived values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<ObservationReference>,
    /// True when a log-derived value used an unverified layout.
    #[serde(default, skip_serializing_if = "is_false")]
    pub layout_unverified: bool,
    /// Complete change history, oldest first.
    #[serde(default)]
    pub revisions: Vec<Revision>,
}

impl FieldValue {
    /// Creates a user/metadata value without a revision.
    #[must_use]
    pub const fn new(value: Value, provenance: Provenance) -> Self {
        Self {
            value,
            provenance,
            reference: None,
            layout_unverified: false,
            revisions: Vec::new(),
        }
    }

    /// Creates a value derived from a `Session_Log` observation.
    #[must_use]
    pub fn from_log(value: Value, reference: ObservationReference) -> Self {
        let layout_unverified = reference.layout_unverified;
        Self {
            value,
            provenance: Provenance::Log,
            reference: Some(reference),
            layout_unverified,
            revisions: Vec::new(),
        }
    }

    /// Changes the current value and appends the previous/new pair.
    pub fn set_value(&mut self, at: impl Into<String>, new_value: Value, reason: Option<String>) {
        if self.value == new_value {
            return;
        }
        let previous = std::mem::replace(&mut self.value, new_value.clone());
        self.revisions
            .push(Revision::new(at, previous, new_value).with_optional_reason(reason));
    }
}

/// Where a candidate field value came from. `user` UI values accept only
/// `UserEntry` or `UserConfirmation`; metadata/log sources accept only their
/// declared pointer/selector. `PreviousStep`, `Screenshot`, and unconfirmed
/// suggestions are explicit rejection cases rather than silent prefills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ValueOrigin {
    /// Typed or otherwise entered directly by the user.
    #[default]
    UserEntry,
    /// A displayed value the user explicitly confirmed.
    UserConfirmation,
    /// Read through the field's declared `metadata_pointer`.
    MetadataPointer,
    /// Read through the field's declared selector and `value_pointer`.
    LogObservation,
    /// Read from the recorded `Pipeline_Evidence` named by the field.
    PipelineEvidence,
    /// Read from the latest current `Checker_Result`.
    CheckerResult,
    /// Copied from a previous step; never a valid source for a new UI value.
    PreviousStep,
    /// Read or inferred from a screenshot; never a valid field source.
    Screenshot,
    /// An unconfirmed suggestion; becomes acceptable only after the user
    /// confirms it through [`ValueOrigin::UserConfirmation`].
    Suggestion,
}

impl ValueOrigin {
    /// True for the origins that are explicit user entry or confirmation.
    #[must_use]
    pub const fn is_user_action(self) -> bool {
        matches!(self, Self::UserEntry | Self::UserConfirmation)
    }
}

/// Input to [`validate_field`].
///
/// `text` is always the exact user-visible text and is retained when validation
/// fails. For user-entered values `value` stays `None` and the text is parsed
/// according to the declared type. For metadata/log values the resolver fills
/// `value` with the exact source scalar so its provenance and type are not
/// lost through string conversion.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldInput {
    /// Exact user-visible or source text. Retained on failure.
    pub text: String,
    /// Exact source value for metadata/log inputs; `None` for direct user text.
    pub value: Option<Value>,
    /// Optional explicit unit accompanying the value.
    pub unit: Option<String>,
    /// Declared source provenance.
    pub provenance: Provenance,
    /// How the value reached this field.
    pub origin: ValueOrigin,
    /// True after the user explicitly entered or confirmed a UI value.
    pub user_confirmed: bool,
    /// Observation reference for log-derived values, or an optional user
    /// context reference for a user-entered value.
    pub reference: Option<ObservationReference>,
    /// Layout state for a log-derived value; normalized from `reference`.
    pub layout_unverified: bool,
}

impl FieldInput {
    /// A value the user typed directly.
    #[must_use]
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            value: None,
            unit: None,
            provenance: Provenance::User,
            origin: ValueOrigin::UserEntry,
            user_confirmed: true,
            reference: None,
            layout_unverified: false,
        }
    }

    /// Alias for [`Self::user`].
    #[must_use]
    pub fn user_entry(text: impl Into<String>) -> Self {
        Self::user(text)
    }

    /// A displayed value the user explicitly confirmed.
    #[must_use]
    pub fn user_confirmed(text: impl Into<String>) -> Self {
        Self {
            origin: ValueOrigin::UserConfirmation,
            ..Self::user(text)
        }
    }

    /// Alias for [`Self::user_confirmed`].
    #[must_use]
    pub fn confirmed(text: impl Into<String>) -> Self {
        Self::user_confirmed(text)
    }

    /// A candidate that has not been entered or confirmed by the user.
    #[must_use]
    pub fn unconfirmed(text: impl Into<String>) -> Self {
        Self {
            origin: ValueOrigin::Suggestion,
            user_confirmed: false,
            ..Self::user(text)
        }
    }

    /// A value read from the field's declared metadata pointer.
    #[must_use]
    pub fn metadata(text: impl Into<String>, value: Value) -> Self {
        Self {
            text: text.into(),
            value: Some(value),
            unit: None,
            provenance: Provenance::Metadata,
            origin: ValueOrigin::MetadataPointer,
            user_confirmed: false,
            reference: None,
            layout_unverified: false,
        }
    }

    /// Alias for [`Self::metadata`].
    #[must_use]
    pub fn from_metadata(text: impl Into<String>, value: Value) -> Self {
        Self::metadata(text, value)
    }

    /// A value read from the field's declared log selector/value pointer.
    #[must_use]
    pub fn log(text: impl Into<String>, value: Value, reference: ObservationReference) -> Self {
        let layout_unverified = reference.layout_unverified;
        Self {
            text: text.into(),
            value: Some(value),
            unit: None,
            provenance: Provenance::Log,
            origin: ValueOrigin::LogObservation,
            user_confirmed: false,
            reference: Some(reference),
            layout_unverified,
        }
    }

    /// Alias for [`Self::log`].
    #[must_use]
    pub fn from_log(
        text: impl Into<String>,
        value: Value,
        reference: ObservationReference,
    ) -> Self {
        Self::log(text, value, reference)
    }

    /// A value copied from a previous step; rejected for user UI fields.
    #[must_use]
    pub fn from_previous_step(text: impl Into<String>) -> Self {
        Self::from_forbidden_origin(text, ValueOrigin::PreviousStep)
    }

    /// A value read from a screenshot; rejected for user UI fields.
    #[must_use]
    pub fn from_screenshot(text: impl Into<String>) -> Self {
        Self::from_forbidden_origin(text, ValueOrigin::Screenshot)
    }

    /// A value copied from another step or a screenshot. These are rejected
    /// for user fields; the constructors exist so tests and callers can model
    /// and verify that rejection.
    #[must_use]
    pub fn from_forbidden_origin(text: impl Into<String>, origin: ValueOrigin) -> Self {
        Self {
            text: text.into(),
            value: None,
            unit: None,
            provenance: Provenance::User,
            origin,
            user_confirmed: false,
            reference: None,
            layout_unverified: false,
        }
    }

    /// Supplies the exact source value (metadata/log only).
    #[must_use]
    pub fn with_value(mut self, value: Value) -> Self {
        self.value = Some(value);
        self
    }

    /// Supplies an explicit unit for the declared `unit` check.
    #[must_use]
    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    /// Attaches a user context reference. This never changes provenance.
    #[must_use]
    pub fn with_reference(mut self, reference: ObservationReference) -> Self {
        self.layout_unverified = reference.layout_unverified;
        self.reference = Some(reference);
        self
    }

    /// Overrides the layout-unverified state for the source value.
    #[must_use]
    pub const fn with_layout_unverified(mut self, layout_unverified: bool) -> Self {
        self.layout_unverified = layout_unverified;
        self
    }
}

impl Default for FieldInput {
    fn default() -> Self {
        Self::user("")
    }
}

impl From<&str> for FieldInput {
    fn from(text: &str) -> Self {
        Self::user(text)
    }
}

impl From<String> for FieldInput {
    fn from(text: String) -> Self {
        Self::user(text)
    }
}

impl From<Value> for FieldInput {
    fn from(value: Value) -> Self {
        match value {
            Value::String(text) => Self::user(text),
            other => Self::user(other.to_string()),
        }
    }
}

impl From<&Value> for FieldInput {
    fn from(value: &Value) -> Self {
        Self::from(value.clone())
    }
}

/// Alias for callers that name the input after the field.
pub type FieldValueInput = FieldInput;

/// Machine-readable field validation failure.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldValidationErrorKind {
    /// A required field has no value or only whitespace text.
    Required,
    /// The value does not match the declared field type.
    InvalidType { expected: FieldType },
    /// The value is not one of the declared allowed values.
    NotAllowed { allowed: Vec<String> },
    /// A declared non-empty unit was not supplied.
    MissingUnit { expected: String },
    /// A supplied unit differs from the declared unit.
    UnitMismatch { expected: String, actual: String },
    /// A field without a declared unit received one.
    UnexpectedUnit { actual: String },
    /// A numeric value is below the inclusive minimum.
    BelowMinimum { min: f64 },
    /// A numeric value is above the inclusive maximum.
    AboveMaximum { max: f64 },
    /// A timestamp is not valid RFC 3339.
    InvalidTimestamp,
    /// The value's provenance is not the declared field source.
    WrongSource {
        expected: Provenance,
        actual: Provenance,
    },
    /// The value reached the field through a disallowed origin.
    WrongOrigin {
        expected: FieldSource,
        origin: ValueOrigin,
    },
    /// A `source = "user"` value was not entered or confirmed by the user.
    UserConfirmationRequired,
    /// The field declaration has an invalid pointer/source combination.
    InvalidDeclaration { reason: String },
    /// A declared metadata/log pointer did not resolve to a value.
    MissingSourceValue { pointer: String },
    /// A log-derived value has no observation reference.
    MissingReference { selector: String },
    /// The observation reference belongs to a different selector.
    SelectorMismatch { expected: String, actual: String },
}

impl fmt::Display for FieldValidationErrorKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Required => formatter.write_str("a value is required"),
            Self::InvalidType { expected } => {
                write!(formatter, "expected a {} value", expected.as_str())
            }
            Self::NotAllowed { allowed } => {
                write!(formatter, "value must be one of: {}", allowed.join(", "))
            }
            Self::MissingUnit { expected } => {
                write!(formatter, "unit `{expected}` is required")
            }
            Self::UnitMismatch { expected, actual } => {
                write!(formatter, "unit `{actual}` does not match `{expected}`")
            }
            Self::UnexpectedUnit { actual } => {
                write!(formatter, "unit `{actual}` is not declared for this field")
            }
            Self::BelowMinimum { min } => {
                write!(formatter, "value must be at least {min}")
            }
            Self::AboveMaximum { max } => {
                write!(formatter, "value must be at most {max}")
            }
            Self::InvalidTimestamp => formatter.write_str("timestamp must be RFC 3339"),
            Self::WrongSource { expected, actual } => write!(
                formatter,
                "provenance `{actual}` cannot populate a `{expected}` field"
            ),
            Self::WrongOrigin { expected, origin } => write!(
                formatter,
                "value origin `{origin:?}` cannot populate a `{}` field",
                expected.as_str()
            ),
            Self::UserConfirmationRequired => {
                formatter.write_str("a UI value requires explicit user entry or confirmation")
            }
            Self::InvalidDeclaration { reason } => formatter.write_str(reason),
            Self::MissingSourceValue { pointer } => {
                write!(
                    formatter,
                    "declared pointer `{pointer}` did not resolve to a value"
                )
            }
            Self::MissingReference { selector } => {
                write!(
                    formatter,
                    "selector `{selector}` has no Observation_Reference"
                )
            }
            Self::SelectorMismatch { expected, actual } => write!(
                formatter,
                "reference selector `{actual}` does not match declared selector `{expected}`"
            ),
        }
    }
}

/// One field error with the stable field id and a UI-ready message.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldValidationError {
    /// Stable `Step_Field` id.
    pub field_id: String,
    /// Machine-readable failure.
    pub kind: FieldValidationErrorKind,
    /// Human-readable reason suitable for display beside the field.
    pub message: String,
}

impl FieldValidationError {
    fn new(field_id: &str, kind: FieldValidationErrorKind) -> Self {
        Self {
            field_id: field_id.to_owned(),
            message: format!("{field_id}: {kind}"),
            kind,
        }
    }
}

impl fmt::Display for FieldValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for FieldValidationError {}

/// The complete validation result for one `Step_Field`.
///
/// Invalid text is retained in [`Self::text`]; callers can store
/// [`Self::stored_value`] while displaying [`Self::errors`]. No error mutates
/// the source text or substitutes a value from another source.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldValidation {
    /// Stable field id.
    pub field_id: String,
    /// Display label from the definition.
    pub label: String,
    /// Exact user-visible or source text, retained on failure.
    pub text: String,
    /// Explicit unit supplied by the caller/source.
    pub unit: Option<String>,
    /// Exact metadata/log source value, when one was supplied.
    pub source_value: Option<Value>,
    /// Parsed/normalized value when validation succeeded.
    pub value: Option<Value>,
    /// Distinct user/metadata/log provenance.
    pub provenance: Provenance,
    /// Origin of the candidate.
    pub origin: ValueOrigin,
    /// Source declared by the field, used to decide whether the source value
    /// is safe to persist.
    pub declared_source: FieldSource,
    /// Selector declared by a log field.
    pub declared_selector: Option<String>,
    /// Whether the user explicitly entered or confirmed a UI value.
    pub user_confirmed: bool,
    /// Log observation reference, or user context reference.
    pub reference: Option<ObservationReference>,
    /// Retained layout-unverified state for log-derived values.
    pub layout_unverified: bool,
    /// All validation failures. Empty means valid.
    pub errors: Vec<FieldValidationError>,
}

/// The provenance a declared field source requires.
#[must_use]
fn provenance_for_source(source: &FieldSource) -> Provenance {
    match source {
        FieldSource::User => Provenance::User,
        FieldSource::Metadata => Provenance::Metadata,
        FieldSource::Log => Provenance::Log,
        FieldSource::Pipeline { .. } => Provenance::Pipeline,
        FieldSource::Checker { .. } => Provenance::Checker,
    }
}

impl FieldValidation {
    /// True when the value satisfies the declaration and source rules.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    /// Alias for [`Self::is_valid`].
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.is_valid()
    }

    /// True when at least one validation error was reported.
    #[must_use]
    pub fn is_err(&self) -> bool {
        !self.is_valid()
    }

    /// The first error, if any.
    #[must_use]
    pub fn first_error(&self) -> Option<&FieldValidationError> {
        self.errors.first()
    }

    /// The exact entered/source text.
    #[must_use]
    pub fn raw_text(&self) -> &str {
        &self.text
    }

    /// The value to persist while retaining invalid user text.
    ///
    /// Invalid user text is stored as a JSON string. Metadata/log values keep
    /// their exact source scalar even when it fails the declared type, so the
    /// source evidence is never rewritten.
    #[must_use]
    pub fn stored_value(&self) -> Value {
        if self.source_is_coherent() {
            if let Some(value) = &self.source_value {
                return value.clone();
            }
            if let Some(value) = &self.value {
                return value.clone();
            }
        }
        Value::String(self.text.clone())
    }

    /// Builds the durable value with provenance and revision history.
    #[must_use]
    pub fn into_field_value(self) -> FieldValue {
        let coherent = self.source_is_coherent();
        let fallback_provenance = provenance_for_source(&self.declared_source);
        FieldValue {
            value: self.stored_value(),
            provenance: if coherent {
                self.provenance
            } else {
                fallback_provenance
            },
            reference: if coherent { self.reference } else { None },
            layout_unverified: coherent && self.layout_unverified,
            revisions: Vec::new(),
        }
    }

    /// Alias for callers that name the durable conversion explicitly.
    #[must_use]
    pub fn to_field_value(&self) -> FieldValue {
        self.clone().into_field_value()
    }

    /// True when the value's provenance, origin, and reference all match the
    /// declared source. A rejected cross-source candidate is never stored as
    /// the field's source value.
    #[must_use]
    pub fn source_is_coherent(&self) -> bool {
        let expected = provenance_for_source(&self.declared_source);
        if self.provenance != expected {
            return false;
        }
        match &self.declared_source {
            FieldSource::User => {
                self.origin.is_user_action() && self.user_confirmed && self.source_value.is_none()
            }
            FieldSource::Metadata => {
                self.origin == ValueOrigin::MetadataPointer && self.reference.is_none()
            }
            FieldSource::Log => {
                self.origin == ValueOrigin::LogObservation
                    && self.reference.as_ref().is_some_and(|reference| {
                        self.declared_selector.as_deref() == Some(reference.selector.as_str())
                            && !reference.records.is_empty()
                    })
            }
            FieldSource::Pipeline { .. } => {
                self.origin == ValueOrigin::PipelineEvidence
                    && !self.user_confirmed
                    && self.reference.is_none()
            }
            FieldSource::Checker { .. } => {
                self.origin == ValueOrigin::CheckerResult
                    && !self.user_confirmed
                    && self.reference.is_none()
            }
        }
    }
}

/// Alias for callers that name the validated result after the field.
pub type ValidatedField = FieldValidation;
/// Alias for callers that name the validation error after the field.
pub type FieldValidationFailure = FieldValidationError;

/// Validates a `Step_Field` value without mutating the field or its source.
///
/// The check covers the declared type, required state, allowed values, unit,
/// and inclusive numeric bounds. It also enforces source provenance: user
/// fields require user entry/confirmation and can never be populated from
/// metadata, logs, previous steps, screenshots, or unconfirmed suggestions.
/// Metadata and log fields require their declared pointer/selector and retain
/// the source value, reference, and layout-unverified state.
///
/// Invalid text is preserved in the returned [`FieldValidation::text`].
#[must_use]
pub fn validate_field(field: &StepField, input: impl Into<FieldInput>) -> FieldValidation {
    validate_field_input(field, &input.into())
}

/// Explicit-input form of [`validate_field`].
#[must_use]
pub fn validate_field_input(field: &StepField, input: &FieldInput) -> FieldValidation {
    let mut validation = FieldValidation {
        field_id: field.id.clone(),
        label: field.label.clone(),
        text: input.text.clone(),
        unit: input.unit.clone(),
        source_value: input.value.clone(),
        value: None,
        provenance: input.provenance,
        origin: input.origin,
        declared_source: field.source.clone(),
        declared_selector: field.selector.clone(),
        user_confirmed: input.user_confirmed,
        reference: input.reference.clone(),
        layout_unverified: input.layout_unverified,
        errors: Vec::new(),
    };

    validate_declaration(field, &mut validation);
    validate_provenance(field, input, &mut validation);

    let source_has_value = input.value.as_ref().is_some_and(|value| !value.is_null());
    let blank_user_text = input.value.is_none() && input.text.trim().is_empty();
    if !source_has_value && blank_user_text {
        if field.required {
            push_error(&mut validation, field, FieldValidationErrorKind::Required);
        }
        return validation;
    }

    let normalized = if let Some(source_value) = input.value.as_ref() {
        normalize_source_value(field, source_value, &mut validation)
    } else {
        normalize_user_text(field, &input.text, &mut validation)
    };

    if let Some(value) = &normalized {
        validate_required_text(field, value, &mut validation);
        validate_allowed(field, value, &mut validation);
        validate_unit(field, input, &mut validation);
        validate_bounds(field, value, &mut validation);
        if validation.errors.is_empty() {
            validation.value = Some(value.clone());
        }
    }

    if field.source == FieldSource::Log {
        // The reference is authoritative for layout state; never upgrade it.
        if let Some(reference) = &input.reference {
            validation.layout_unverified = reference.layout_unverified;
        }
    }

    validation
}

/// Alias for callers that name the field validation explicitly.
#[must_use]
pub fn validate_step_field(field: &StepField, input: impl Into<FieldInput>) -> FieldValidation {
    validate_field(field, input)
}

fn push_error(validation: &mut FieldValidation, field: &StepField, kind: FieldValidationErrorKind) {
    validation
        .errors
        .push(FieldValidationError::new(&field.id, kind));
}

#[allow(clippy::too_many_lines)]
fn validate_declaration(field: &StepField, validation: &mut FieldValidation) {
    let invalid = |reason: String, validation: &mut FieldValidation| {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::InvalidDeclaration { reason },
        );
    };
    match &field.source {
        FieldSource::User => {
            if field.metadata_pointer.is_some()
                || field.selector.is_some()
                || field.value_pointer.is_some()
            {
                invalid(
                    "a user field cannot declare metadata_pointer, selector, or value_pointer"
                        .to_owned(),
                    validation,
                );
            }
        }
        FieldSource::Metadata => {
            if field.metadata_pointer.is_none() {
                invalid(
                    "a metadata field requires metadata_pointer".to_owned(),
                    validation,
                );
            }
            if field.selector.is_some() || field.value_pointer.is_some() {
                invalid(
                    "a metadata field cannot declare selector or value_pointer".to_owned(),
                    validation,
                );
            }
        }
        FieldSource::Log => {
            if field.selector.is_none() {
                invalid("a log field requires selector".to_owned(), validation);
            }
            if field.value_pointer.is_none() {
                invalid("a log field requires value_pointer".to_owned(), validation);
            }
            if field.metadata_pointer.is_some() {
                invalid(
                    "a log field cannot declare metadata_pointer".to_owned(),
                    validation,
                );
            }
        }
        FieldSource::Pipeline { pipeline_step, .. } => {
            if field.metadata_pointer.is_some()
                || field.selector.is_some()
                || field.value_pointer.is_some()
            {
                invalid(
                    "a pipeline field cannot declare metadata_pointer, selector, or value_pointer"
                        .to_owned(),
                    validation,
                );
            }
            if pipeline_step.trim().is_empty() {
                invalid(
                    "a pipeline field requires pipeline_step".to_owned(),
                    validation,
                );
            }
        }
        FieldSource::Checker { .. } => {
            if field.metadata_pointer.is_some()
                || field.selector.is_some()
                || field.value_pointer.is_some()
            {
                invalid(
                    "a checker field cannot declare metadata_pointer, selector, or value_pointer"
                        .to_owned(),
                    validation,
                );
            }
        }
    }

    if field.field_type == FieldType::Enum && field.allowed.is_empty() {
        invalid(
            "an enum field requires at least one allowed value".to_owned(),
            validation,
        );
    }
    if field.min.is_some() && !field.field_type.is_numeric() {
        invalid(
            "only integer and number fields may declare min".to_owned(),
            validation,
        );
    }
    if field.max.is_some() && !field.field_type.is_numeric() {
        invalid(
            "only integer and number fields may declare max".to_owned(),
            validation,
        );
    }
    if let (Some(min), Some(max)) = (field.min, field.max)
        && min > max
    {
        invalid(format!("min {min} is greater than max {max}"), validation);
    }
}

fn validate_provenance(field: &StepField, input: &FieldInput, validation: &mut FieldValidation) {
    let expected_provenance = provenance_for_source(&field.source);
    if input.provenance != expected_provenance {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::WrongSource {
                expected: expected_provenance,
                actual: input.provenance,
            },
        );
    }

    match &field.source {
        FieldSource::User => validate_user_provenance(field, input, validation),
        FieldSource::Metadata => validate_metadata_provenance(field, input, validation),
        FieldSource::Log => validate_log_provenance(field, input, validation),
        FieldSource::Pipeline { .. } | FieldSource::Checker { .. } => {
            validate_derived_provenance(field, input, validation);
        }
    }
}

fn validate_user_provenance(
    field: &StepField,
    input: &FieldInput,
    validation: &mut FieldValidation,
) {
    if !input.origin.is_user_action() {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::WrongOrigin {
                expected: field.source.clone(),
                origin: input.origin,
            },
        );
    }
    if !input.user_confirmed {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::UserConfirmationRequired,
        );
    }
    if input.value.is_some() {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::InvalidDeclaration {
                reason: "a user UI value must come from entered text, not a source value"
                    .to_owned(),
            },
        );
    }
}

fn validate_metadata_provenance(
    field: &StepField,
    input: &FieldInput,
    validation: &mut FieldValidation,
) {
    if input.origin != ValueOrigin::MetadataPointer {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::WrongOrigin {
                expected: field.source.clone(),
                origin: input.origin,
            },
        );
    }
    if input.reference.is_some() {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::InvalidDeclaration {
                reason: "metadata values cannot carry a log Observation_Reference".to_owned(),
            },
        );
    }
}

fn validate_log_provenance(
    field: &StepField,
    input: &FieldInput,
    validation: &mut FieldValidation,
) {
    if input.origin != ValueOrigin::LogObservation {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::WrongOrigin {
                expected: field.source.clone(),
                origin: input.origin,
            },
        );
    }
    match (&field.selector, &input.reference) {
        (Some(_), None) => push_error(
            validation,
            field,
            FieldValidationErrorKind::MissingReference {
                selector: field.selector.clone().unwrap_or_default(),
            },
        ),
        (Some(expected), Some(reference)) if reference.selector != *expected => push_error(
            validation,
            field,
            FieldValidationErrorKind::SelectorMismatch {
                expected: expected.clone(),
                actual: reference.selector.clone(),
            },
        ),
        (Some(_), Some(reference)) if reference.records.is_empty() => push_error(
            validation,
            field,
            FieldValidationErrorKind::MissingReference {
                selector: field.selector.clone().unwrap_or_default(),
            },
        ),
        _ => {}
    }
}

/// Validates a schema-2 derived field (`pipeline` or `checker`).
///
/// These fields are filled only by the Workbench from the named recorded
/// evidence. A user origin, a user confirmation, or a log observation
/// reference is never a valid source for them.
fn validate_derived_provenance(
    field: &StepField,
    input: &FieldInput,
    validation: &mut FieldValidation,
) {
    let expected_origin = match &field.source {
        FieldSource::Pipeline { .. } => ValueOrigin::PipelineEvidence,
        FieldSource::Checker { .. } => ValueOrigin::CheckerResult,
        FieldSource::User | FieldSource::Metadata | FieldSource::Log => {
            return;
        }
    };
    if input.origin != expected_origin {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::WrongOrigin {
                expected: field.source.clone(),
                origin: input.origin,
            },
        );
    }
    if input.user_confirmed || input.origin.is_user_action() {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::UserConfirmationRequired,
        );
    }
    if input.reference.is_some() {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::InvalidDeclaration {
                reason: "derived pipeline/checker values cannot carry a log Observation_Reference"
                    .to_owned(),
            },
        );
    }
}

fn normalize_source_value(
    field: &StepField,
    value: &Value,
    validation: &mut FieldValidation,
) -> Option<Value> {
    let valid = match field.field_type {
        FieldType::String | FieldType::Text | FieldType::Enum | FieldType::Timestamp => {
            value.is_string()
        }
        FieldType::Integer => value.as_i64().is_some() || value.as_u64().is_some(),
        FieldType::Number => value.as_f64().is_some_and(f64::is_finite),
        FieldType::Boolean => value.is_boolean(),
    };
    if !valid {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::InvalidType {
                expected: field.field_type,
            },
        );
        return None;
    }
    if field.field_type == FieldType::Timestamp
        && let Some(text) = value.as_str()
        && !is_rfc3339_timestamp(text)
    {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::InvalidTimestamp,
        );
        return None;
    }
    Some(value.clone())
}

fn normalize_user_text(
    field: &StepField,
    text: &str,
    validation: &mut FieldValidation,
) -> Option<Value> {
    let trimmed = text.trim();
    match field.field_type {
        FieldType::String | FieldType::Text | FieldType::Enum => {
            Some(Value::String(text.to_owned()))
        }
        FieldType::Integer => parse_integer(trimmed).or_else(|| {
            push_error(
                validation,
                field,
                FieldValidationErrorKind::InvalidType {
                    expected: FieldType::Integer,
                },
            );
            None
        }),
        FieldType::Number => parse_number(trimmed).or_else(|| {
            push_error(
                validation,
                field,
                FieldValidationErrorKind::InvalidType {
                    expected: FieldType::Number,
                },
            );
            None
        }),
        FieldType::Boolean => match trimmed {
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            _ => {
                push_error(
                    validation,
                    field,
                    FieldValidationErrorKind::InvalidType {
                        expected: FieldType::Boolean,
                    },
                );
                None
            }
        },
        FieldType::Timestamp => {
            if is_rfc3339_timestamp(trimmed) {
                Some(Value::String(trimmed.to_owned()))
            } else {
                push_error(
                    validation,
                    field,
                    FieldValidationErrorKind::InvalidTimestamp,
                );
                None
            }
        }
    }
}

fn parse_integer(text: &str) -> Option<Value> {
    if text.is_empty() {
        return None;
    }
    if let Ok(value) = text.parse::<i64>() {
        return Some(Value::Number(value.into()));
    }
    if let Ok(value) = text.parse::<u64>() {
        return Some(Value::Number(value.into()));
    }
    None
}

fn parse_number(text: &str) -> Option<Value> {
    if text.is_empty() {
        return None;
    }
    if !text.contains(['.', 'e', 'E'])
        && let Some(value) = parse_integer(text)
    {
        return Some(value);
    }
    let value = text.parse::<f64>().ok()?;
    serde_json::Number::from_f64(value).map(Value::Number)
}

fn validate_required_text(field: &StepField, value: &Value, validation: &mut FieldValidation) {
    if field.required
        && field.field_type == FieldType::String
        && value.as_str().is_some_and(|text| text.trim().is_empty())
    {
        push_error(validation, field, FieldValidationErrorKind::Required);
    }
    if field.required
        && field.field_type == FieldType::Text
        && value.as_str().is_some_and(|text| text.trim().is_empty())
    {
        push_error(validation, field, FieldValidationErrorKind::Required);
    }
}

fn validate_allowed(field: &StepField, value: &Value, validation: &mut FieldValidation) {
    if field.allowed.is_empty() {
        return;
    }
    let candidate = value
        .as_str()
        .map_or_else(|| validation.text.clone(), std::borrow::ToOwned::to_owned);
    if !field.allowed.iter().any(|allowed| allowed == &candidate) {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::NotAllowed {
                allowed: field.allowed.clone(),
            },
        );
    }
}

fn validate_unit(field: &StepField, input: &FieldInput, validation: &mut FieldValidation) {
    let declared = field.unit.as_deref().unwrap_or("");
    let supplied = input.unit.as_deref().unwrap_or("");
    match (declared.is_empty(), supplied.is_empty()) {
        (true, false) => push_error(
            validation,
            field,
            FieldValidationErrorKind::UnexpectedUnit {
                actual: supplied.to_owned(),
            },
        ),
        (false, true) => push_error(
            validation,
            field,
            FieldValidationErrorKind::MissingUnit {
                expected: declared.to_owned(),
            },
        ),
        (false, false) if declared != supplied => push_error(
            validation,
            field,
            FieldValidationErrorKind::UnitMismatch {
                expected: declared.to_owned(),
                actual: supplied.to_owned(),
            },
        ),
        _ => {}
    }
}

fn validate_bounds(field: &StepField, value: &Value, validation: &mut FieldValidation) {
    if !field.field_type.is_numeric() {
        return;
    }
    let Some(number) = value.as_f64() else {
        return;
    };
    if let Some(min) = field.min
        && number < min
    {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::BelowMinimum { min },
        );
    }
    if let Some(max) = field.max
        && number > max
    {
        push_error(
            validation,
            field,
            FieldValidationErrorKind::AboveMaximum { max },
        );
    }
}

/// Resolves a `source = "metadata"` field through its one declared pointer.
///
/// The value keeps metadata provenance and is never treated as a user-entered
/// UI value. A field with the wrong source or no resolvable pointer returns a
/// validation error rather than consulting another source.
#[must_use]
pub fn resolve_metadata_field(field: &StepField, metadata: &SessionMetadata) -> FieldValidation {
    let mut input = FieldInput::metadata("", Value::Null);
    if field.source != FieldSource::Metadata {
        return validate_field_input(field, &input);
    }
    let Some(pointer) = field.metadata_pointer.as_deref() else {
        return validate_field_input(field, &input);
    };
    let document = serde_json::to_value(metadata).unwrap_or(Value::Null);
    let Some(value) = document.pointer(pointer) else {
        let mut validation = base_resolution(field, &input);
        push_error(
            &mut validation,
            field,
            FieldValidationErrorKind::MissingSourceValue {
                pointer: pointer.to_owned(),
            },
        );
        return validation;
    };
    input.text = source_text(value);
    input.unit.clone_from(&field.unit);
    input.value = Some(value.clone());
    validate_field_input(field, &input)
}

/// Alias for [`resolve_metadata_field`].
#[must_use]
pub fn metadata_field_value(field: &StepField, metadata: &SessionMetadata) -> FieldValidation {
    resolve_metadata_field(field, metadata)
}

/// Alias for [`resolve_metadata_field`].
#[must_use]
pub fn validate_metadata_field(field: &StepField, metadata: &SessionMetadata) -> FieldValidation {
    resolve_metadata_field(field, metadata)
}

/// Resolves a `source = "log"` field through its declared selector and
/// `value_pointer` on the supplied complete record JSON.
///
/// The reference must name the declared selector. The value and its
/// layout-unverified state stay attached to that reference; a missing pointer
/// returns an error and never falls back to another record or source.
#[must_use]
pub fn resolve_log_field(
    field: &StepField,
    reference: &ObservationReference,
    record: &Value,
) -> FieldValidation {
    if field.source != FieldSource::Log {
        return validate_field_input(field, &FieldInput::log("", Value::Null, reference.clone()));
    }
    let Some(pointer) = field.value_pointer.as_deref() else {
        return validate_field_input(field, &FieldInput::log("", Value::Null, reference.clone()));
    };
    let selector = field.selector.clone().unwrap_or_default();
    if reference.selector != selector {
        return validate_field_input(field, &FieldInput::log("", Value::Null, reference.clone()));
    }
    if reference.records.is_empty() {
        return validate_field_input(field, &FieldInput::log("", Value::Null, reference.clone()));
    }
    let mut input = FieldInput::log("", Value::Null, reference.clone());
    let Some(value) = record.pointer(pointer) else {
        let mut validation = base_resolution(field, &input);
        push_error(
            &mut validation,
            field,
            FieldValidationErrorKind::MissingSourceValue {
                pointer: pointer.to_owned(),
            },
        );
        return validation;
    };
    input.text = source_text(value);
    input.unit.clone_from(&field.unit);
    input.value = Some(value.clone());
    validate_field_input(field, &input)
}

/// Alias for [`resolve_log_field`].
#[must_use]
pub fn log_field_value(
    field: &StepField,
    reference: &ObservationReference,
    record: &Value,
) -> FieldValidation {
    resolve_log_field(field, reference, record)
}

/// Alias for [`resolve_log_field`].
#[must_use]
pub fn validate_log_field(
    field: &StepField,
    reference: &ObservationReference,
    record: &Value,
) -> FieldValidation {
    resolve_log_field(field, reference, record)
}

/// Resolves a log field from a typed `Session_Log` record.
#[must_use]
pub fn resolve_log_field_record(
    field: &StepField,
    reference: &ObservationReference,
    record: &crate::session_log::Record,
) -> FieldValidation {
    let value = serde_json::to_value(record).unwrap_or(Value::Null);
    resolve_log_field(field, reference, &value)
}

fn base_resolution(field: &StepField, input: &FieldInput) -> FieldValidation {
    FieldValidation {
        field_id: field.id.clone(),
        label: field.label.clone(),
        text: input.text.clone(),
        unit: input.unit.clone(),
        source_value: None,
        value: None,
        provenance: input.provenance,
        origin: input.origin,
        declared_source: field.source.clone(),
        declared_selector: field.selector.clone(),
        user_confirmed: input.user_confirmed,
        reference: input.reference.clone(),
        layout_unverified: input.layout_unverified,
        errors: Vec::new(),
    }
}

fn source_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// True when `text` is an RFC 3339 timestamp.
///
/// Accepts the full date/time form with `T`/`t`, optional fractional seconds,
/// and `Z`/`z` or a numeric offset. Calendar dates, time ranges, and offset
/// ranges are checked; a leap-second `60` is accepted as RFC 3339 permits.
#[must_use]
pub fn is_rfc3339_timestamp(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 20 {
        return false;
    }
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return false;
    }
    let Some(year) = parse_digits(&bytes[0..4]) else {
        return false;
    };
    let Some(month) = parse_digits(&bytes[5..7]) else {
        return false;
    };
    let Some(day) = parse_digits(&bytes[8..10]) else {
        return false;
    };
    let Some(hour) = parse_digits(&bytes[11..13]) else {
        return false;
    };
    let Some(minute) = parse_digits(&bytes[14..16]) else {
        return false;
    };
    let Some(second) = parse_digits(&bytes[17..19]) else {
        return false;
    };
    if !valid_date(year, month, day) || hour > 23 || minute > 59 || second > 60 {
        return false;
    }

    let mut index = 19;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let fraction_start = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if index == fraction_start {
            return false;
        }
    }

    match bytes.get(index) {
        Some(b'Z' | b'z') => index == bytes.len() - 1,
        Some(b'+' | b'-') => {
            if bytes.len() != index + 6 || bytes[index + 3] != b':' {
                return false;
            }
            let Some(offset_hour) = parse_digits(&bytes[index + 1..index + 3]) else {
                return false;
            };
            let Some(offset_minute) = parse_digits(&bytes[index + 4..index + 6]) else {
                return false;
            };
            offset_hour <= 23 && offset_minute <= 59
        }
        _ => false,
    }
}

fn parse_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut value = 0_u32;
    for byte in bytes {
        value = value
            .checked_mul(10)?
            .checked_add(u32::from(*byte - b'0'))?;
    }
    Some(value)
}

fn valid_date(year: u32, month: u32, day: u32) -> bool {
    if !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    day <= days
}

/// Supported screenshot container formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenshotFormat {
    Png,
    Jpeg,
}

impl ScreenshotFormat {
    /// Lowercase file-format label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
        }
    }

    /// Parses a lowercase file-format label.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "png" => Some(Self::Png),
            "jpeg" | "jpg" => Some(Self::Jpeg),
            _ => None,
        }
    }

    /// Canonical filename extension used for screenshot evidence.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }
}

/// The kind of folder a watched screenshot came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScreenshotSourceKind {
    /// Steam's per-account `760/remote/275850/screenshots` folder.
    Steam,
    /// The Windows Screenshots known folder.
    WindowsScreenshots,
    /// The Xbox Game Bar Captures known folder (or `Videos\Captures`).
    Captures,
    /// A folder the user added explicitly.
    #[default]
    UserFolder,
}

impl ScreenshotSourceKind {
    /// Stable source label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Steam => "steam",
            Self::WindowsScreenshots => "windows-screenshots",
            Self::Captures => "captures",
            Self::UserFolder => "user-folder",
        }
    }

    /// Parses a source label.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "steam" => Some(Self::Steam),
            "windows-screenshots" => Some(Self::WindowsScreenshots),
            "captures" => Some(Self::Captures),
            "user-folder" => Some(Self::UserFolder),
            _ => None,
        }
    }
}

/// Source metadata for a screenshot imported from a watched folder.
///
/// The original file is never modified or removed; this records where the
/// copied evidence came from and what the tray suggested.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenshotSourceMeta {
    /// Which kind of source folder supplied the image.
    pub kind: ScreenshotSourceKind,
    /// Stable identity of the source folder (its configured path).
    pub folder: String,
    /// Original file name before the evidence copy was named.
    pub original_file_name: String,
    /// RFC 3339 capture time used by the correlation rules.
    pub captured_at: String,
    /// Step suggested from the `Navigation_History`, when one was available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_step: Option<String>,
    /// Screenshot prompt suggested for that step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_prompt_id: Option<String>,
    /// Observation suggested by the capture-time window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_reference: Option<ObservationReference>,
    /// True when the user changed the suggested step, prompt, or observation.
    #[serde(default, skip_serializing_if = "is_false")]
    pub user_changed_suggestion: bool,
}

impl ScreenshotSourceMeta {
    /// Creates source metadata for a watched-folder import.
    #[must_use]
    pub fn new(
        kind: ScreenshotSourceKind,
        folder: impl Into<String>,
        original_file_name: impl Into<String>,
        captured_at: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            folder: folder.into(),
            original_file_name: original_file_name.into(),
            captured_at: captured_at.into(),
            suggested_step: None,
            suggested_prompt_id: None,
            suggested_reference: None,
            user_changed_suggestion: false,
        }
    }
}

/// A screenshot evidence reference. The image itself remains a file beneath
/// the `Session_Directory`; the record only stores its relative path and metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenshotEvidence {
    /// Stable evidence id.
    pub id: EvidenceItemId,
    /// `Session_Directory`-relative path. The original file is never modified.
    pub relative_path: String,
    /// Checklist screenshot prompt id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_id: Option<String>,
    /// Associated Marker or `Probe_Snapshot`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<ObservationReference>,
    /// Optional user caption.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// Source file name, or `clipboard` for an explicit clipboard paste.
    #[serde(default)]
    pub source: String,
    /// Source file modification time when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_modified_at: Option<String>,
    /// RFC 3339 import time.
    pub imported_at: String,
    /// Saved byte length.
    pub byte_length: u64,
    /// Saved image format.
    pub format: ScreenshotFormat,
    /// Association and caption revisions. The image is never deleted.
    #[serde(default)]
    pub revisions: Vec<Revision>,
    /// Watched-folder source metadata. Absent for clipboard and file-picker imports.
    #[serde(
        default,
        alias = "source_meta",
        skip_serializing_if = "Option::is_none"
    )]
    pub screenshot_source: Option<ScreenshotSourceMeta>,
}

impl ScreenshotEvidence {
    /// Creates screenshot evidence with its required durable metadata.
    #[must_use]
    pub fn new(
        id: EvidenceItemId,
        relative_path: String,
        imported_at: String,
        byte_length: u64,
        format: ScreenshotFormat,
    ) -> Self {
        Self {
            id,
            relative_path,
            prompt_id: None,
            reference: None,
            caption: None,
            source: String::new(),
            source_modified_at: None,
            imported_at,
            byte_length,
            format,
            revisions: Vec::new(),
            screenshot_source: None,
        }
    }

    /// Changes the observation association without deleting the image.
    pub fn revise_association(
        &mut self,
        at: impl Into<String>,
        reference: Option<ObservationReference>,
        reason: Option<String>,
    ) {
        let previous = self
            .reference
            .as_ref()
            .and_then(|value| serde_json::to_value(value).ok())
            .unwrap_or(Value::Null);
        let new = reference
            .as_ref()
            .and_then(|value| serde_json::to_value(value).ok())
            .unwrap_or(Value::Null);
        self.revisions
            .push(Revision::new(at, previous, new).with_optional_reason(reason));
        self.reference = reference;
    }

    /// Changes the caption while retaining its history.
    pub fn revise_caption(
        &mut self,
        at: impl Into<String>,
        caption: Option<String>,
        reason: Option<String>,
    ) {
        let previous = self.caption.clone().map_or(Value::Null, Value::String);
        let new = caption.clone().map_or(Value::Null, Value::String);
        self.revisions
            .push(Revision::new(at, previous, new).with_optional_reason(reason));
        self.caption = caption;
    }
}

/// A failed screenshot import. It is not an `Evidence_Item` and never creates
/// a successful screenshot reference, but it stays in the step's evidence-gap
/// summary until a later import for the same prompt succeeds or the user
/// resolves it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenshotFailure {
    /// Stable failure id.
    pub id: EvidenceItemId,
    /// Checklist screenshot prompt id, when the failure came from a prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_id: Option<String>,
    /// RFC 3339 failure time supplied by the caller.
    pub at: String,
    /// Actionable failure reason. The source image is not retained.
    pub reason: String,
    /// Marker or `Probe_Snapshot` the user intended to associate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<ObservationReference>,
    /// Whether the user later resolved or superseded the failure.
    #[serde(default, skip_serializing_if = "is_false")]
    pub resolved: bool,
}

impl ScreenshotFailure {
    /// Creates an unresolved screenshot failure.
    #[must_use]
    pub fn new(id: impl Into<String>, at: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            prompt_id: None,
            at: at.into(),
            reason: reason.into(),
            reference: None,
            resolved: false,
        }
    }

    /// Associates the failure with a screenshot prompt.
    #[must_use]
    pub fn with_prompt(mut self, prompt_id: impl Into<String>) -> Self {
        self.prompt_id = Some(prompt_id.into());
        self
    }

    /// Associates the failure with the intended observation.
    #[must_use]
    pub fn with_reference(mut self, reference: ObservationReference) -> Self {
        self.reference = Some(reference);
        self
    }
}

/// User-selected `Cross_Check` outcome. There is no automatic outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CrossCheckOutcome {
    Match,
    Mismatch,
    Unresolved,
    NotObserved,
}

impl CrossCheckOutcome {
    /// The design's outcome label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Match => "match",
            Self::Mismatch => "mismatch",
            Self::Unresolved => "unresolved",
            Self::NotObserved => "not-observed",
        }
    }

    /// Parses an outcome label.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "match" => Some(Self::Match),
            "mismatch" => Some(Self::Mismatch),
            "unresolved" => Some(Self::Unresolved),
            "not-observed" => Some(Self::NotObserved),
            _ => None,
        }
    }
}

/// A user-recorded comparison between a game UI value and a probe observation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrossCheckRecord {
    /// Stable evidence id.
    pub id: EvidenceItemId,
    /// Checklist `Cross_Check` prompt id.
    pub prompt_id: String,
    /// Exact UI-side wording preserved from the checklist.
    #[serde(default)]
    pub wording: String,
    /// Probe-side inspection wording preserved from the checklist.
    #[serde(default)]
    pub probe_prompt: String,
    /// User-entered game UI value. Never populated from the log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_value: Option<Value>,
    /// Provenance of the UI value. Always `user`; the setter rejects other
    /// origins so a probe/metadata value cannot appear here.
    #[serde(default)]
    pub ui_provenance: Provenance,
    /// Session_Log-derived probe value, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_value: Option<Value>,
    /// Observation reference for the probe value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<ObservationReference>,
    /// User-selected outcome. `None` means not yet compared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<CrossCheckOutcome>,
    /// Discrepancy note containing both values when needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discrepancy_note: Option<String>,
    /// RFC 3339 time of the user's comparison.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at: Option<String>,
    /// Complete change history.
    #[serde(default)]
    pub revisions: Vec<Revision>,
}

impl CrossCheckRecord {
    /// Creates an unresolved, user-unselected `Cross_Check` record.
    #[must_use]
    pub fn new(id: EvidenceItemId, prompt_id: String, wording: String) -> Self {
        Self {
            id,
            prompt_id,
            wording,
            probe_prompt: String::new(),
            ui_value: None,
            ui_provenance: Provenance::User,
            probe_value: None,
            reference: None,
            outcome: None,
            discrepancy_note: None,
            recorded_at: None,
            revisions: Vec::new(),
        }
    }

    /// Creates a record that preserves both prompt wordings. The outcome stays
    /// unset until the user selects it.
    #[must_use]
    pub fn from_prompt(id: EvidenceItemId, prompt: &CrossCheckPrompt) -> Self {
        Self {
            id,
            prompt_id: prompt.id.clone(),
            wording: prompt.ui_prompt.clone(),
            probe_prompt: prompt.probe_prompt.clone(),
            ui_value: None,
            ui_provenance: Provenance::User,
            probe_value: None,
            reference: None,
            outcome: None,
            discrepancy_note: None,
            recorded_at: None,
            revisions: Vec::new(),
        }
    }

    /// Alias for [`Self::from_prompt`].
    #[must_use]
    pub fn new_from_prompt(id: EvidenceItemId, prompt: &CrossCheckPrompt) -> Self {
        Self::from_prompt(id, prompt)
    }

    /// Sets the game UI value from explicit user entry/confirmation.
    ///
    /// Values from metadata, logs, previous steps, screenshots, or an
    /// unconfirmed suggestion are rejected and leave the record unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`CrossCheckError::UiValueNotUser`] when `origin` is not user
    /// entry or confirmation.
    pub fn set_ui_value(
        &mut self,
        at: impl Into<String>,
        value: Value,
        origin: ValueOrigin,
        reason: Option<String>,
    ) -> Result<(), CrossCheckError> {
        if !origin.is_user_action() {
            return Err(CrossCheckError::UiValueNotUser { origin });
        }
        let previous = self.ui_value.clone().unwrap_or(Value::Null);
        self.revisions
            .push(Revision::new(at, previous, value.clone()).with_optional_reason(reason));
        self.ui_value = Some(value);
        self.ui_provenance = Provenance::User;
        Ok(())
    }

    /// Convenience form for a directly entered UI value.
    ///
    /// # Errors
    ///
    /// This form always uses [`ValueOrigin::UserEntry`].
    pub fn set_ui_value_from_user(
        &mut self,
        at: impl Into<String>,
        value: Value,
        reason: Option<String>,
    ) -> Result<(), CrossCheckError> {
        self.set_ui_value(at, value, ValueOrigin::UserEntry, reason)
    }

    /// Sets the probe-side value and its observation reference.
    ///
    /// This never copies the value into `ui_value`, never selects an outcome,
    /// and retains the reference's layout-unverified state.
    ///
    /// # Errors
    ///
    /// Returns [`CrossCheckError::ProbeReferenceRequired`] when `reference` is
    /// empty or the value is JSON null.
    pub fn set_probe_value(
        &mut self,
        at: impl Into<String>,
        value: Value,
        reference: ObservationReference,
        reason: Option<String>,
    ) -> Result<(), CrossCheckError> {
        let at = at.into();
        if value.is_null() {
            return Err(CrossCheckError::ProbeValueMissing);
        }
        if reference.records.is_empty() {
            return Err(CrossCheckError::ProbeReferenceRequired);
        }
        let previous_reference = self
            .reference
            .as_ref()
            .and_then(|item| serde_json::to_value(item).ok())
            .unwrap_or(Value::Null);
        let new_reference = serde_json::to_value(&reference).unwrap_or(Value::Null);
        self.revisions.push(
            Revision::new(at.clone(), previous_reference, new_reference)
                .with_optional_reason(reason.clone()),
        );
        let previous_value = self.probe_value.clone().unwrap_or(Value::Null);
        self.revisions
            .push(Revision::new(at, previous_value, value.clone()).with_optional_reason(reason));
        self.probe_value = Some(value);
        self.reference = Some(reference);
        Ok(())
    }

    /// Resolves the probe value from the prompt's declared selector and
    /// `value_pointer` on a complete `Session_Log` record.
    ///
    /// # Errors
    ///
    /// Returns a selector mismatch or missing pointer without changing the
    /// record, and never falls back to another record or source.
    pub fn set_probe_value_from_record(
        &mut self,
        prompt: &CrossCheckPrompt,
        at: impl Into<String>,
        reference: &ObservationReference,
        record: &Value,
        reason: Option<String>,
    ) -> Result<(), CrossCheckError> {
        if reference.selector != prompt.selector {
            return Err(CrossCheckError::ProbeSelectorMismatch {
                expected: prompt.selector.clone(),
                actual: reference.selector.clone(),
            });
        }
        if reference.records.is_empty() {
            return Err(CrossCheckError::ProbeReferenceRequired);
        }
        let Some(value) = record.pointer(&prompt.value_pointer) else {
            return Err(CrossCheckError::ProbeValueMissingPointer {
                pointer: prompt.value_pointer.clone(),
            });
        };
        self.set_probe_value(at, value.clone(), reference.clone(), reason)
    }

    /// Records or clears the user's discrepancy note without changing the
    /// outcome. The previous note remains in revision history.
    pub fn set_discrepancy_note(
        &mut self,
        at: impl Into<String>,
        note: Option<String>,
        reason: Option<String>,
    ) {
        if self.discrepancy_note == note {
            return;
        }
        let previous = self
            .discrepancy_note
            .clone()
            .map_or(Value::Null, Value::String);
        let new = note.clone().map_or(Value::Null, Value::String);
        self.revisions
            .push(Revision::new(at, previous, new).with_optional_reason(reason));
        self.discrepancy_note = note;
    }

    /// Records the user's explicit outcome only when the prompt offers it.
    ///
    /// The outcome is never inferred from the two values.
    ///
    /// # Errors
    ///
    /// Returns [`CrossCheckError::OutcomeNotAllowed`] when the prompt does not
    /// offer `outcome`.
    pub fn select_outcome(
        &mut self,
        prompt: &CrossCheckPrompt,
        at: impl Into<String>,
        outcome: CrossCheckOutcome,
        reason: Option<String>,
    ) -> Result<(), CrossCheckError> {
        if !prompt
            .outcomes
            .iter()
            .any(|candidate| candidate == outcome.as_str())
        {
            return Err(CrossCheckError::OutcomeNotAllowed {
                outcome,
                allowed: prompt.outcomes.clone(),
            });
        }
        self.set_outcome(at, outcome, reason);
        Ok(())
    }

    /// Records the user's explicit outcome. This never infers an outcome from
    /// the two values.
    pub fn set_outcome(
        &mut self,
        at: impl Into<String>,
        outcome: CrossCheckOutcome,
        reason: Option<String>,
    ) {
        let at = at.into();
        let previous = self.outcome.map_or(Value::Null, |value| {
            Value::String(value.as_str().to_owned())
        });
        let new = Value::String(outcome.as_str().to_owned());
        self.revisions
            .push(Revision::new(at.clone(), previous, new).with_optional_reason(reason));
        self.outcome = Some(outcome);
        self.recorded_at = Some(at);
    }

    /// True when the referenced observation used an unverified layout.
    #[must_use]
    pub fn layout_unverified(&self) -> bool {
        self.reference
            .as_ref()
            .is_some_and(|reference| reference.layout_unverified)
    }

    /// Builds the discrepancy/gap assessment for the prompt.
    ///
    /// This is a read-only report: it never selects or changes the outcome.
    /// Differing values, missing required references, and layout-unverified
    /// observations stay visible even when a user later selects `match`.
    #[must_use]
    pub fn assess(&self, prompt: &CrossCheckPrompt) -> CrossCheckAssessment {
        let values_differ = match (&self.ui_value, &self.probe_value) {
            (Some(ui), Some(probe)) => Some(!json_values_equal(ui, probe)),
            _ => None,
        };
        let has_reference = self
            .reference
            .as_ref()
            .is_some_and(|reference| !reference.records.is_empty());
        let mut gaps = Vec::new();
        if prompt.required_reference && !has_reference {
            gaps.push("required Observation_Reference is missing".to_owned());
        }
        if has_reference && self.probe_value.is_none() {
            gaps.push("probe value is missing for the referenced observation".to_owned());
        }
        if self.layout_unverified() {
            gaps.push("referenced observation used an unverified layout".to_owned());
        }
        if self.ui_value.is_some() && self.ui_provenance != Provenance::User {
            gaps.push("game UI value is not marked as user-entered".to_owned());
        }
        if self.ui_value.is_none() {
            gaps.push("game UI value has not been entered".to_owned());
        }
        let mut discrepancy = None;
        if values_differ == Some(true) {
            discrepancy = Some(format!(
                "UI value {} differs from probe value {}",
                self.ui_value
                    .as_ref()
                    .map_or_else(|| "null".to_owned(), value_text),
                self.probe_value
                    .as_ref()
                    .map_or_else(|| "null".to_owned(), value_text)
            ));
        }
        CrossCheckAssessment {
            prompt_id: self.prompt_id.clone(),
            wording: self.wording.clone(),
            probe_prompt: self.probe_prompt.clone(),
            ui_value: self.ui_value.clone(),
            probe_value: self.probe_value.clone(),
            reference: self.reference.clone(),
            layout_unverified: self.layout_unverified(),
            values_differ,
            outcome: self.outcome,
            discrepancy: discrepancy.clone(),
            gaps: gaps.clone(),
            has_discrepancy: discrepancy.is_some() || !gaps.is_empty(),
            needs_discrepancy_note: (discrepancy.is_some() || !gaps.is_empty())
                && self
                    .discrepancy_note
                    .as_deref()
                    .is_none_or(|note| note.trim().is_empty()),
            discrepancy_note: self.discrepancy_note.clone(),
            recorded_at: self.recorded_at.clone(),
        }
    }

    /// Alias for [`Self::assess`].
    #[must_use]
    pub fn validate(&self, prompt: &CrossCheckPrompt) -> CrossCheckAssessment {
        self.assess(prompt)
    }
}

/// Error returned when a `Cross_Check` value or outcome crosses its source or
/// prompt rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CrossCheckError {
    /// A UI value came from something other than user entry/confirmation.
    UiValueNotUser { origin: ValueOrigin },
    /// A probe value requires a non-empty observation reference.
    ProbeReferenceRequired,
    /// The probe pointer did not resolve on the referenced record.
    ProbeValueMissing,
    /// The declared `value_pointer` did not resolve on the referenced record.
    ProbeValueMissingPointer { pointer: String },
    /// The reference belongs to another selector.
    ProbeSelectorMismatch { expected: String, actual: String },
    /// The prompt does not offer the selected outcome.
    OutcomeNotAllowed {
        outcome: CrossCheckOutcome,
        allowed: Vec<String>,
    },
}

impl fmt::Display for CrossCheckError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UiValueNotUser { origin } => write!(
                formatter,
                "Cross_Check UI value requires user entry or confirmation, not `{origin:?}`"
            ),
            Self::ProbeReferenceRequired => {
                formatter.write_str("Cross_Check probe value requires an Observation_Reference")
            }
            Self::ProbeValueMissing => formatter.write_str("Cross_Check probe value is missing"),
            Self::ProbeValueMissingPointer { pointer } => write!(
                formatter,
                "Cross_Check value_pointer `{pointer}` did not resolve on the referenced record"
            ),
            Self::ProbeSelectorMismatch { expected, actual } => write!(
                formatter,
                "Cross_Check reference selector `{actual}` does not match `{expected}`"
            ),
            Self::OutcomeNotAllowed { outcome, allowed } => write!(
                formatter,
                "Cross_Check outcome `{}` is not offered; choose one of: {}",
                outcome.as_str(),
                allowed.join(", ")
            ),
        }
    }
}

impl std::error::Error for CrossCheckError {}

/// Read-only `Cross_Check` discrepancy state.
///
/// `outcome` is whatever the user selected (or `None`). The assessment never
/// chooses a value for it, even when both values are equal.
#[derive(Debug, Clone, PartialEq)]
pub struct CrossCheckAssessment {
    /// Checklist prompt id.
    pub prompt_id: String,
    /// Exact UI-side wording.
    pub wording: String,
    /// Exact probe-side wording.
    pub probe_prompt: String,
    /// User-entered UI value.
    pub ui_value: Option<Value>,
    /// Log-derived probe value.
    pub probe_value: Option<Value>,
    /// Probe observation reference.
    pub reference: Option<ObservationReference>,
    /// Retained layout-unverified state.
    pub layout_unverified: bool,
    /// `Some(true)`/`Some(false)` when both values exist; `None` otherwise.
    pub values_differ: Option<bool>,
    /// The user-selected outcome, or `None`. Never auto-selected.
    pub outcome: Option<CrossCheckOutcome>,
    /// Human-readable differing-value discrepancy, when applicable.
    pub discrepancy: Option<String>,
    /// Missing reference/value, layout, or UI gaps.
    pub gaps: Vec<String>,
    /// True when a discrepancy or gap must remain visible.
    pub has_discrepancy: bool,
    /// True when a discrepancy/gap has no user note yet.
    pub needs_discrepancy_note: bool,
    /// The user's discrepancy note, if any.
    pub discrepancy_note: Option<String>,
    /// RFC 3339 user comparison time, if the outcome has been selected.
    pub recorded_at: Option<String>,
}

/// Alias for callers that name the assessment as a validation result.
pub type CrossCheckValidation = CrossCheckAssessment;

/// Validates a `Cross_Check` record against its prompt without selecting an
/// outcome.
#[must_use]
pub fn validate_cross_check(
    record: &CrossCheckRecord,
    prompt: &CrossCheckPrompt,
) -> CrossCheckAssessment {
    record.assess(prompt)
}

/// Alias for [`validate_cross_check`].
#[must_use]
pub fn cross_check_assessment(
    record: &CrossCheckRecord,
    prompt: &CrossCheckPrompt,
) -> CrossCheckAssessment {
    record.assess(prompt)
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn json_values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => {
            if let (Some(left), Some(right)) = (left.as_i64(), right.as_i64()) {
                return left == right;
            }
            if let (Some(left), Some(right)) = (left.as_u64(), right.as_u64()) {
                return left == right;
            }
            left.as_f64() == right.as_f64()
        }
        _ => left == right,
    }
}

/// An unexpected observation recorded by the user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anomaly {
    /// Stable evidence id.
    pub id: EvidenceItemId,
    /// RFC 3339 observation time.
    pub at: String,
    /// What was unexpected.
    pub description: String,
    /// Effect on evidence coverage.
    #[serde(default)]
    pub effect_on_coverage: String,
    /// Related Marker/`Probe_Snapshot`, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<ObservationReference>,
    /// Whether the user later resolved the anomaly.
    #[serde(default, skip_serializing_if = "is_false")]
    pub resolved: bool,
    /// Complete change history.
    #[serde(default)]
    pub revisions: Vec<Revision>,
}

impl Anomaly {
    /// Creates an unresolved anomaly.
    #[must_use]
    pub fn new(
        id: EvidenceItemId,
        at: String,
        description: String,
        effect_on_coverage: String,
    ) -> Self {
        Self {
            id,
            at,
            description,
            effect_on_coverage,
            reference: None,
            resolved: false,
            revisions: Vec::new(),
        }
    }
}

/// The kind of expected-versus-observed gap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GapKind {
    MissingMarker,
    MissingObservation,
    MissingField,
    MissingScreenshot,
    MissingCrossCheck,
    NotCovered,
    SessionIntegrity,
    IncompleteSession,
    MissingSessionLog,
    MissingClose,
    SkippedHook,
    LayoutUnverified,
    MarkerSnapshotMismatch,
    ScreenshotFailure,
    PersistenceOrder,
    MissingStep,
    Anomaly,
    Other,
}

impl GapKind {
    /// The design's gap label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MissingMarker => "missing-marker",
            Self::MissingObservation => "missing-observation",
            Self::MissingField => "missing-field",
            Self::MissingScreenshot => "missing-screenshot",
            Self::MissingCrossCheck => "missing-cross-check",
            Self::NotCovered => "not-covered",
            Self::SessionIntegrity => "session-integrity",
            Self::IncompleteSession => "incomplete-session",
            Self::MissingSessionLog => "missing-session-log",
            Self::MissingClose => "missing-close",
            Self::SkippedHook => "skipped-hook",
            Self::LayoutUnverified => "layout-unverified",
            Self::MarkerSnapshotMismatch => "marker-snapshot-mismatch",
            Self::ScreenshotFailure => "screenshot-failure",
            Self::PersistenceOrder => "persistence-order",
            Self::MissingStep => "missing-step",
            Self::Anomaly => "anomaly",
            Self::Other => "other",
        }
    }

    /// Parses a gap label.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "missing-marker" => Some(Self::MissingMarker),
            "missing-observation" => Some(Self::MissingObservation),
            "missing-field" => Some(Self::MissingField),
            "missing-screenshot" => Some(Self::MissingScreenshot),
            "missing-cross-check" => Some(Self::MissingCrossCheck),
            "not-covered" => Some(Self::NotCovered),
            "session-integrity" => Some(Self::SessionIntegrity),
            "incomplete-session" => Some(Self::IncompleteSession),
            "missing-session-log" => Some(Self::MissingSessionLog),
            "missing-close" => Some(Self::MissingClose),
            "skipped-hook" => Some(Self::SkippedHook),
            "layout-unverified" => Some(Self::LayoutUnverified),
            "marker-snapshot-mismatch" => Some(Self::MarkerSnapshotMismatch),
            "screenshot-failure" => Some(Self::ScreenshotFailure),
            "persistence-order" => Some(Self::PersistenceOrder),
            "missing-step" => Some(Self::MissingStep),
            "anomaly" => Some(Self::Anomaly),
            "other" => Some(Self::Other),
            _ => None,
        }
    }
}

/// An expected-versus-observed evidence gap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gap {
    /// Stable evidence id.
    pub id: EvidenceItemId,
    /// Gap category.
    pub kind: GapKind,
    /// What the checklist expected.
    pub expected: String,
    /// What was actually observed, when anything was observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<String>,
    /// Related Marker/`Probe_Snapshot`, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<ObservationReference>,
    /// Optional explanation, including a not-covered reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Whether the user later resolved the gap.
    #[serde(default, skip_serializing_if = "is_false")]
    pub resolved: bool,
    /// Complete change history.
    #[serde(default)]
    pub revisions: Vec<Revision>,
}

impl Gap {
    /// Creates an unresolved gap.
    #[must_use]
    pub const fn new(id: EvidenceItemId, kind: GapKind, expected: String) -> Self {
        Self {
            id,
            kind,
            expected,
            observed: None,
            reference: None,
            note: None,
            resolved: false,
            revisions: Vec::new(),
        }
    }
}

/// User-visible `Completion_Status` for a step or the complete run.
///
/// Run values are `in-progress`, `reopened`, `completed`, and
/// `completed-with-gaps`. Per-step values are `not-started`, `in-progress`,
/// `complete`, `complete-with-gaps`, `not-covered`, and `blocked`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CompletionStatus {
    NotStarted,
    #[default]
    InProgress,
    Reopened,
    Completed,
    CompletedWithGaps,
    Complete,
    CompleteWithGaps,
    NotCovered,
    Blocked,
}

impl CompletionStatus {
    /// The design's status label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotStarted => "not-started",
            Self::InProgress => "in-progress",
            Self::Reopened => "reopened",
            Self::Completed => "completed",
            Self::CompletedWithGaps => "completed-with-gaps",
            Self::Complete => "complete",
            Self::CompleteWithGaps => "complete-with-gaps",
            Self::NotCovered => "not-covered",
            Self::Blocked => "blocked",
        }
    }

    /// Parses a status label.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "not-started" => Some(Self::NotStarted),
            "in-progress" => Some(Self::InProgress),
            "reopened" => Some(Self::Reopened),
            "completed" => Some(Self::Completed),
            "completed-with-gaps" => Some(Self::CompletedWithGaps),
            "complete" => Some(Self::Complete),
            "complete-with-gaps" => Some(Self::CompleteWithGaps),
            "not-covered" => Some(Self::NotCovered),
            "blocked" => Some(Self::Blocked),
            _ => None,
        }
    }

    /// True for statuses that can be selected on a complete run.
    #[must_use]
    pub const fn is_run_status(self) -> bool {
        matches!(
            self,
            Self::InProgress | Self::Reopened | Self::Completed | Self::CompletedWithGaps
        )
    }

    /// True for statuses that can be selected on a checklist step.
    #[must_use]
    pub const fn is_step_status(self) -> bool {
        matches!(
            self,
            Self::NotStarted
                | Self::InProgress
                | Self::Complete
                | Self::CompleteWithGaps
                | Self::NotCovered
                | Self::Blocked
        )
    }

    /// True for a terminal user-selected step status.
    #[must_use]
    pub const fn is_terminal_step(self) -> bool {
        matches!(
            self,
            Self::Complete | Self::CompleteWithGaps | Self::NotCovered
        )
    }

    /// True for a terminal user-selected run status.
    #[must_use]
    pub const fn is_terminal_run(self) -> bool {
        matches!(self, Self::Completed | Self::CompletedWithGaps)
    }
}

impl fmt::Display for CompletionStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Alias for run-level `Completion_Status`.
pub type RunCompletionStatus = CompletionStatus;
/// Alias for step-level `Completion_Status`.
pub type StepCompletionStatus = CompletionStatus;
/// Alias for step-level `Completion_Status`.
pub type StepStatus = CompletionStatus;

/// The user's mark for the separate `probe-check` command.
///
/// The Companion never produces this value automatically and never stores a
/// checker result or `Confidence_Tag` alongside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProbeCheckStatus {
    #[default]
    NotRun,
    Passed,
    Failed,
    NotApplicable,
}

impl ProbeCheckStatus {
    /// The design's status label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotRun => "not-run",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::NotApplicable => "not-applicable",
        }
    }

    /// Parses a status label.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "not-run" => Some(Self::NotRun),
            "passed" => Some(Self::Passed),
            "failed" => Some(Self::Failed),
            "not-applicable" => Some(Self::NotApplicable),
            _ => None,
        }
    }
}

impl fmt::Display for ProbeCheckStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// `Session_Metadata` fields preserved as source evidence.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionMetadataEvidence {
    /// Metadata schema version.
    pub schema: u32,
    /// Session id from `session.json`.
    pub session_id: String,
    /// Hello Games build number, or `Unknown`.
    pub game_build: String,
    /// Installed `nmspy` version.
    pub nmspy: String,
    /// `pyMHF` version.
    pub pymhf: String,
    /// True when `nmspy` does not match the `Game_Build`.
    pub build_mismatch: bool,
    /// Session start time, when the producer recorded it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// Probes loaded into the session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probes: Vec<String>,
    /// Recorded backup directory. Data only; the Companion never opens it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_dir: Option<String>,
    /// Unknown metadata fields, preserved verbatim as source evidence.
    #[serde(flatten)]
    pub unknown: Map<String, Value>,
}

impl SessionMetadataEvidence {
    /// Copies the evidence fields from parsed `Session_Metadata`.
    #[must_use]
    pub fn from_metadata(metadata: &SessionMetadata) -> Self {
        Self {
            schema: metadata.schema,
            session_id: metadata.session_id.clone(),
            game_build: metadata.game_build.clone(),
            nmspy: metadata.nmspy.clone(),
            pymhf: metadata.pymhf.clone(),
            build_mismatch: metadata.build_mismatch,
            started_at: metadata.started_at.clone(),
            probes: metadata.probes.clone(),
            backup_dir: metadata.backup_dir.clone(),
            unknown: metadata.unknown.clone(),
        }
    }
}

/// `Session_Header` fields preserved as source evidence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionHeaderEvidence {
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

impl SessionHeaderEvidence {
    /// Copies the evidence fields from a validated `Session_Header`.
    #[must_use]
    pub fn from_header(header: &SessionHeader) -> Self {
        Self {
            schema: header.schema,
            session_id: header.session_id.clone(),
            game_build: header.game_build.clone(),
            nmspy: header.nmspy.clone(),
            pymhf: header.pymhf.clone(),
            build_mismatch: header.build_mismatch,
            probes: header.probes.clone(),
            started_at: header.started_at.clone(),
        }
    }
}

/// The current `Session_Integrity_State` stored with the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionIntegrityStatus {
    Waiting,
    Live,
    Paused,
    Stale,
    Malformed,
    Truncated,
    Closed,
    HeaderInvalid,
}

impl SessionIntegrityStatus {
    /// The design's state label.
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
            Self::HeaderInvalid => "header-invalid",
        }
    }

    /// Parses a state label.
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
            "header-invalid" => Some(Self::HeaderInvalid),
            _ => None,
        }
    }
}

impl From<TailStatus> for SessionIntegrityStatus {
    fn from(status: TailStatus) -> Self {
        match status {
            TailStatus::Waiting => Self::Waiting,
            TailStatus::Live => Self::Live,
            TailStatus::Paused => Self::Paused,
            TailStatus::Stale => Self::Stale,
            TailStatus::Malformed => Self::Malformed,
            TailStatus::Truncated => Self::Truncated,
            TailStatus::Closed => Self::Closed,
        }
    }
}

/// Alias matching the design's name.
pub type IntegrityStatus = SessionIntegrityStatus;

/// The close evidence retained in `SessionIntegrityState`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntegrityClose {
    /// End time declared by the close record.
    pub ended_at: String,
    /// Observation count declared by the close record.
    pub observation_count: u64,
}

impl IntegrityClose {
    /// Creates close evidence.
    #[must_use]
    pub const fn new(ended_at: String, observation_count: u64) -> Self {
        Self {
            ended_at,
            observation_count,
        }
    }
}

/// The current `Session_Integrity_State` stored with the record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionIntegrityState {
    /// Current tail status, including `header-invalid` when no valid header
    /// could be established.
    pub status: SessionIntegrityStatus,
    /// RFC 3339 last-update time supplied by the app clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_update: Option<String>,
    /// Last observed sequence number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seq: Option<u64>,
    /// Valid closing record, when one was observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close: Option<IntegrityClose>,
    /// Exact integrity counters.
    pub counters: IntegrityCounters,
    /// Byte/line ranges affected by truncation or replacement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub line_ranges: Vec<AffectedLineRange>,
}

impl SessionIntegrityState {
    /// A waiting state with zero counters.
    #[must_use]
    pub fn waiting() -> Self {
        Self {
            status: SessionIntegrityStatus::Waiting,
            last_update: None,
            last_seq: None,
            close: None,
            counters: IntegrityCounters::default(),
            line_ranges: Vec::new(),
        }
    }

    /// Copies the durable subset of the tail's assembled integrity state.
    #[must_use]
    pub fn from_tail(integrity: &IntegrityState) -> Self {
        Self {
            status: SessionIntegrityStatus::from(integrity.status),
            last_update: integrity.last_update.clone(),
            last_seq: integrity.last_seq,
            close: integrity.close.as_ref().map(|close| IntegrityClose {
                ended_at: close.ended_at.clone(),
                observation_count: close.observation_count,
            }),
            counters: integrity.counters,
            line_ranges: integrity.line_ranges.clone(),
        }
    }
}

impl Default for SessionIntegrityState {
    fn default() -> Self {
        Self::waiting()
    }
}

/// Session source evidence retained in the `Run_Record`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionEvidence {
    /// `session.json` evidence, including unknown source fields.
    pub metadata: SessionMetadataEvidence,
    /// `Session_Header` evidence.
    pub header: SessionHeaderEvidence,
    /// Current `SessionIntegrityState`.
    pub integrity: SessionIntegrityState,
}

impl SessionEvidence {
    /// Builds evidence from parsed metadata and header values.
    #[must_use]
    pub fn new(
        metadata: &SessionMetadata,
        header: &SessionHeader,
        integrity: SessionIntegrityState,
    ) -> Self {
        Self {
            metadata: SessionMetadataEvidence::from_metadata(metadata),
            header: SessionHeaderEvidence::from_header(header),
            integrity,
        }
    }
}

/// One checklist step's durable evidence and revision state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepRun {
    /// Stable step id from the checklist definition.
    pub step_id: String,
    /// User-selected per-step status. Readiness is calculated separately.
    pub status: CompletionStatus,
    /// Per-step notes.
    #[serde(default)]
    pub notes: String,
    /// Current `Step_Field` values, keyed by stable field id.
    #[serde(default)]
    pub fields: BTreeMap<String, FieldValue>,
    /// Marker/`Probe_Snapshot` labels.
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    /// Screenshot references.
    #[serde(default)]
    pub screenshots: Vec<ScreenshotEvidence>,
    /// Failed screenshot imports retained for the evidence-gap summary. These
    /// are not `Evidence_Item`s and never represent a successful screenshot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screenshot_failures: Vec<ScreenshotFailure>,
    /// User-recorded `Cross_Check`s.
    #[serde(default)]
    pub cross_checks: Vec<CrossCheckRecord>,
    /// User-recorded anomalies.
    #[serde(default)]
    pub anomalies: Vec<Anomaly>,
    /// Expected-versus-observed gaps.
    #[serde(default)]
    pub gaps: Vec<Gap>,
    /// Reason for a not-covered outcome, when one is allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_covered_reason: Option<String>,
    /// History for status, notes, and not-covered-reason changes.
    #[serde(default)]
    pub revisions: Vec<Revision>,
    /// History of automatic reopen-on-edit status transitions. Kept separate
    /// from the edited item's own revisions so evidence history stays exact.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub status_revisions: Vec<Revision>,
}

impl StepRun {
    /// Creates a not-started step with no evidence.
    #[must_use]
    pub fn new(step_id: impl Into<String>) -> Self {
        Self {
            step_id: step_id.into(),
            status: CompletionStatus::NotStarted,
            notes: String::new(),
            fields: BTreeMap::new(),
            annotations: Vec::new(),
            screenshots: Vec::new(),
            screenshot_failures: Vec::new(),
            cross_checks: Vec::new(),
            anomalies: Vec::new(),
            gaps: Vec::new(),
            not_covered_reason: None,
            revisions: Vec::new(),
            status_revisions: Vec::new(),
        }
    }

    /// Changes the user-selected status and records the previous/new pair.
    pub fn set_status(
        &mut self,
        at: impl Into<String>,
        status: CompletionStatus,
        reason: Option<String>,
    ) {
        if self.status == status {
            return;
        }
        let previous = Value::String(self.status.as_str().to_owned());
        let new = Value::String(status.as_str().to_owned());
        self.revisions
            .push(Revision::new(at, previous, new).with_optional_reason(reason));
        self.status = status;
    }

    /// Changes notes and records the previous/new pair.
    ///
    /// Editing notes on a completed step reopens it and records the prior
    /// terminal status in the step's revision history.
    pub fn set_notes(&mut self, at: impl Into<String>, notes: String, reason: Option<String>) {
        if self.notes == notes {
            return;
        }
        let at = at.into();
        self.reopen_on_edit(at.clone(), reason.clone());
        let previous = Value::String(std::mem::replace(&mut self.notes, notes.clone()));
        self.revisions
            .push(Revision::new(at, previous, Value::String(notes)).with_optional_reason(reason));
    }

    /// Changes the not-covered reason and records the previous/new pair.
    pub fn set_not_covered_reason(
        &mut self,
        at: impl Into<String>,
        reason_text: Option<String>,
        revision_reason: Option<String>,
    ) {
        let at = at.into();
        self.reopen_on_edit(at.clone(), revision_reason.clone());
        let previous = self
            .not_covered_reason
            .clone()
            .map_or(Value::Null, Value::String);
        let new = reason_text.clone().map_or(Value::Null, Value::String);
        self.revisions
            .push(Revision::new(at, previous, new).with_optional_reason(revision_reason));
        self.not_covered_reason = reason_text;
    }

    /// Inserts or updates a `Step_Field` value. Field validation and provenance
    /// enforcement belong to the validation layer; this method only maintains
    /// the durable value and its history.
    pub fn set_field(
        &mut self,
        field_id: impl Into<String>,
        value: Value,
        provenance: Provenance,
        at: impl Into<String>,
        reason: Option<String>,
    ) {
        let field_id = field_id.into();
        let at = at.into();
        let changed = match self.fields.get(&field_id) {
            Some(field) => field.value != value || field.provenance != provenance,
            None => true,
        };
        if !changed {
            return;
        }
        self.reopen_on_edit(at.clone(), reason.clone());
        match self.fields.get_mut(&field_id) {
            Some(field) => {
                if field.value != value {
                    field.set_value(at, value, reason);
                }
                field.provenance = provenance;
            }
            None => {
                self.fields
                    .insert(field_id, FieldValue::new(value, provenance));
            }
        }
    }

    /// Applies a field validation result to the step.
    ///
    /// The value is stored even when invalid so the user's text is retained;
    /// the returned boolean tells the caller whether validation passed. Source
    /// reference and layout-unverified state are kept with the provenance.
    pub fn apply_field_validation(
        &mut self,
        validation: &FieldValidation,
        at: impl Into<String>,
        reason: Option<String>,
    ) -> bool {
        let at = at.into();
        let field_id = validation.field_id.clone();
        let stored = validation.clone().into_field_value();
        let changed = match self.fields.get(&field_id) {
            Some(field) => {
                field.value != stored.value
                    || field.provenance != stored.provenance
                    || field.reference != stored.reference
                    || field.layout_unverified != stored.layout_unverified
            }
            None => true,
        };
        if changed {
            self.reopen_on_edit(at.clone(), reason.clone());
        }
        match self.fields.get_mut(&field_id) {
            Some(field) => {
                field.set_value(at, stored.value, reason);
                field.provenance = stored.provenance;
                field.reference = stored.reference;
                field.layout_unverified = stored.layout_unverified;
            }
            None => {
                self.fields.insert(field_id, stored);
            }
        }
        validation.is_valid()
    }

    /// Alias for [`Self::apply_field_validation`].
    pub fn set_validated_field(
        &mut self,
        validation: &FieldValidation,
        at: impl Into<String>,
        reason: Option<String>,
    ) -> bool {
        self.apply_field_validation(validation, at, reason)
    }

    /// Adds an annotation.
    ///
    /// There is no edit timestamp on an annotation, so callers that need
    /// reopen-on-edit use [`Self::add_annotation_at`].
    pub fn add_annotation(&mut self, annotation: Annotation) {
        self.annotations.push(annotation);
    }

    /// Adds an annotation as an edit at `at`, reopening a completed step.
    pub fn add_annotation_at(&mut self, at: impl Into<String>, annotation: Annotation) {
        self.reopen_on_edit(at, None);
        self.annotations.push(annotation);
    }

    /// Adds screenshot evidence and reopens a completed step.
    pub fn add_screenshot(&mut self, screenshot: ScreenshotEvidence) {
        self.reopen_on_edit(screenshot.imported_at.clone(), None);
        self.screenshots.push(screenshot);
    }

    /// Records a failed screenshot import without creating an `Evidence_Item`.
    pub fn add_screenshot_failure(&mut self, failure: ScreenshotFailure) {
        self.reopen_on_edit(failure.at.clone(), None);
        self.screenshot_failures.push(failure);
    }

    /// Alias for [`Self::add_screenshot_failure`].
    pub fn record_screenshot_failure(&mut self, failure: ScreenshotFailure) {
        self.add_screenshot_failure(failure);
    }

    /// Adds a user-recorded `Cross_Check` and reopens a completed step.
    pub fn add_cross_check(&mut self, cross_check: CrossCheckRecord) {
        if let Some(at) = cross_check.recorded_at.clone() {
            self.reopen_on_edit(at, None);
        }
        self.cross_checks.push(cross_check);
    }

    /// Returns the `Cross_Check` with `prompt_id`, if present.
    #[must_use]
    pub fn cross_check(&self, prompt_id: &str) -> Option<&CrossCheckRecord> {
        self.cross_checks
            .iter()
            .find(|cross_check| cross_check.prompt_id == prompt_id)
    }

    /// Returns the mutable `Cross_Check` with `prompt_id`, if present.
    pub fn cross_check_mut(&mut self, prompt_id: &str) -> Option<&mut CrossCheckRecord> {
        self.cross_checks
            .iter_mut()
            .find(|cross_check| cross_check.prompt_id == prompt_id)
    }

    /// Adds an anomaly and reopens a completed step.
    pub fn add_anomaly(&mut self, anomaly: Anomaly) {
        self.reopen_on_edit(anomaly.at.clone(), None);
        self.anomalies.push(anomaly);
    }

    /// Adds an expected-versus-observed gap.
    pub fn add_gap(&mut self, gap: Gap) {
        self.gaps.push(gap);
    }

    /// Adds a gap as an edit at `at`, reopening a completed step.
    pub fn add_gap_at(&mut self, at: impl Into<String>, gap: Gap) {
        self.reopen_on_edit(at, None);
        self.gaps.push(gap);
    }

    /// Every evidence id in this step, including field ids.
    #[must_use]
    pub fn evidence_items(&self) -> Vec<EvidenceItemRef<'_>> {
        let mut items = Vec::new();
        for field_id in self.fields.keys() {
            items.push(EvidenceItemRef {
                step_id: &self.step_id,
                kind: EvidenceItemKind::Field,
                id: field_id,
            });
        }
        for annotation in &self.annotations {
            items.push(EvidenceItemRef {
                step_id: &self.step_id,
                kind: EvidenceItemKind::Annotation,
                id: &annotation.id,
            });
        }
        for screenshot in &self.screenshots {
            items.push(EvidenceItemRef {
                step_id: &self.step_id,
                kind: EvidenceItemKind::Screenshot,
                id: &screenshot.id,
            });
        }
        for cross_check in &self.cross_checks {
            items.push(EvidenceItemRef {
                step_id: &self.step_id,
                kind: EvidenceItemKind::CrossCheck,
                id: &cross_check.id,
            });
        }
        for anomaly in &self.anomalies {
            items.push(EvidenceItemRef {
                step_id: &self.step_id,
                kind: EvidenceItemKind::Anomaly,
                id: &anomaly.id,
            });
        }
        for gap in &self.gaps {
            items.push(EvidenceItemRef {
                step_id: &self.step_id,
                kind: EvidenceItemKind::Gap,
                id: &gap.id,
            });
        }
        items
    }
}

/// The kind of an ``Evidence_Item``.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EvidenceItemKind {
    Field,
    Annotation,
    Screenshot,
    CrossCheck,
    Anomaly,
    Gap,
}

impl EvidenceItemKind {
    /// The design's evidence label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Field => "field",
            Self::Annotation => "annotation",
            Self::Screenshot => "screenshot",
            Self::CrossCheck => "cross-check",
            Self::Anomaly => "anomaly",
            Self::Gap => "gap",
        }
    }
}

/// A borrowed ``Evidence_Item`` location used for resume/duplication checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvidenceItemRef<'a> {
    /// Step that owns the evidence.
    pub step_id: &'a str,
    /// Evidence category.
    pub kind: EvidenceItemKind,
    /// Stable evidence id (or field id for `Step_Field` values).
    pub id: &'a str,
}

/// Optional window placement persisted with the `Run_Record`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiPlacement {
    /// Monitor name/device string.
    pub monitor: String,
    /// Monitor work area `[x, y, width, height]`.
    pub work_area: [i32; 4],
    /// Window rectangle `[x, y, width, height]`.
    pub rect: [i32; 4],
}

impl UiPlacement {
    /// Creates a placement value.
    #[must_use]
    pub const fn new(monitor: String, work_area: [i32; 4], rect: [i32; 4]) -> Self {
        Self {
            monitor,
            work_area,
            rect,
        }
    }
}

/// Alias matching the design's `ui_placement` field name.
pub type WindowPlacement = UiPlacement;

/// The latest outcome of one `Pipeline_Step` in a `Run_Record` summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PipelineStepSummary {
    /// Stable `Pipeline_Step` name.
    pub step: String,
    /// Latest Attempt outcome label.
    pub outcome: String,
}

/// One user confirmation captured by the guided Pipeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PipelineConfirmation {
    /// Confirmation kind, such as `preflight` or `build-mismatch`.
    pub kind: String,
    /// RFC 3339 confirmation time.
    pub at: String,
    /// Exact text shown to the user.
    #[serde(alias = "confirmation_text")]
    pub text: String,
    /// `Game_Build` shown for a `Build_Mismatch` confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_build: Option<String>,
    /// nmspy version shown for a `Build_Mismatch` confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nmspy: Option<String>,
    /// True when the confirmation authorized `-AllowBuildMismatch`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_build_mismatch: bool,
}

/// Reference to the `Pipeline_Record` copied into the `Run_Directory`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PipelineRecordReference {
    /// `Run_Directory`-relative path of the copied record.
    pub path: String,
    /// Lowercase hex SHA-256 of the copied bytes.
    pub sha256: String,
}

/// Compact Pipeline evidence stored in a schema-2 `Run_Record`.
///
/// The complete `Pipeline_Record` and Attempt output live in the
/// `Run_Directory` `pipeline/` folder; this summary keeps the `Run_Record`
/// readable without duplicating that evidence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PipelineSummary {
    /// The single Probe associated with the Pipeline.
    pub probe: String,
    /// Latest outcome for each attempted `Pipeline_Step`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<PipelineStepSummary>,
    /// Recorded pre-flight and `Build_Mismatch` confirmations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub confirmations: Vec<PipelineConfirmation>,
    /// Copied `Pipeline_Record` path and hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<PipelineRecordReference>,
}

/// One pyMHF log file observed at `Session_End`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PymhfLogFile {
    /// File name inside the `Session_Directory`.
    pub name: String,
    /// Observed byte length.
    pub size: u64,
    /// RFC 3339 modification time.
    pub modified: String,
}

/// The `Game_Launch` record. The Workbench records but never controls the
/// pyMHF process after it starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameLaunchRecord {
    /// Argument list passed to `pymhf.exe`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Directory prepended to `PATH` for the launch.
    pub path_prefix: String,
    /// Working directory for the launch.
    pub working_dir: String,
    /// Operating-system process id.
    pub process_id: u32,
    /// RFC 3339 start time.
    pub started_at: String,
    /// RFC 3339 end time observed by the Workbench, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    /// Exit code observed by the Workbench, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// pyMHF log files observed at `Session_End`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pymhf_logs: Vec<PymhfLogFile>,
}

/// Why the Workbench treated a `Probe_Session` as ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionEndCause {
    /// A valid close record was read from the `Session_Log`.
    CloseRecord,
    /// The `Game_Launch` exited and the `Session_Log` stayed idle for 5 seconds.
    #[serde(alias = "process-exit", alias = "idle")]
    ProcessExitIdle,
}

impl SessionEndCause {
    /// Stable cause label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CloseRecord => "close-record",
            Self::ProcessExitIdle => "process-exit-idle",
        }
    }
}

/// The recorded `Session_End` time and cause.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionEnd {
    /// RFC 3339 time at which `Session_End` was detected.
    #[serde(alias = "ended_at")]
    pub at: String,
    /// Detection cause.
    pub cause: SessionEndCause,
}

/// What caused a `Probe_Output_Checker` run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckerTrigger {
    /// Automatic run after `Session_End`.
    SessionEnd,
    /// Explicit user action.
    OnDemand,
    /// Automatic run when attaching to an already-closed session.
    Attach,
}

impl CheckerTrigger {
    /// Stable trigger label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SessionEnd => "session-end",
            Self::OnDemand => "on-demand",
            Self::Attach => "attach",
        }
    }
}

/// Parsed `probe-check --format json` report.
///
/// Unknown future report fields are preserved in `unknown` so a checker
/// upgrade does not make the `Run_Record` unreadable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckerReport {
    /// True when the `Session_Log` is structurally valid.
    pub valid: bool,
    /// Total parsed records.
    #[serde(default)]
    pub records: u64,
    /// Record counts keyed by Probe.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub by_probe: BTreeMap<String, u64>,
    /// Record counts keyed by record kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub by_kind: BTreeMap<String, u64>,
    /// Records whose kind is `error`.
    #[serde(default)]
    pub errors: u64,
    /// Records whose kind is `anomaly`.
    #[serde(default)]
    pub anomalies: u64,
    /// Records whose layout was unverified.
    #[serde(default)]
    pub layout_unverified: u64,
    /// Records whose kind is `skipped-hook`.
    #[serde(default)]
    pub skipped_hooks: u64,
    /// Dropped-record count.
    #[serde(default)]
    pub dropped_records: u64,
    /// Structural validation issues.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub validation_errors: Vec<Value>,
    /// True when no valid close record was found.
    #[serde(default)]
    pub truncated: bool,
    /// Last valid sequence when truncated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seq: Option<u64>,
    /// Future report fields preserved verbatim.
    #[serde(flatten)]
    pub unknown: Map<String, Value>,
}

/// One `Probe_Output_Checker` run stored in a schema-2 `Run_Record`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckerResult {
    /// What triggered the run.
    pub trigger: CheckerTrigger,
    /// Argument list passed to the checker.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// RFC 3339 start time.
    pub started_at: String,
    /// RFC 3339 end time.
    pub ended_at: String,
    /// Checker process exit code.
    pub exit_code: i32,
    /// `Session_Log` byte length when the run started.
    pub log_length: u64,
    /// Lowercase hex SHA-256 of the `Session_Log` when the run started.
    pub log_sha256: String,
    /// Parsed report, or `None` when stdout was not probe-check JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<CheckerReport>,
    /// Run-relative reference to the complete stdout.
    #[serde(default)]
    pub raw_stdout_ref: String,
    /// Run-relative reference to the complete stderr.
    #[serde(default)]
    pub raw_stderr_ref: String,
}

/// A registrable observation that could not be assigned automatically.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingObservation {
    /// The unassigned game-produced observation.
    pub reference: ObservationReference,
    /// Why no unique registration target was available.
    pub reason: String,
    /// First later step that declares the selector with a free slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_step: Option<String>,
    /// True when the record was read during catch-up, not live.
    #[serde(default)]
    pub backlog: bool,
}

impl PendingObservation {
    /// Creates a `Pending_Observation`.
    #[must_use]
    pub fn new(
        reference: ObservationReference,
        reason: impl Into<String>,
        suggested_step: Option<String>,
        backlog: bool,
    ) -> Self {
        Self {
            reference,
            reason: reason.into(),
            suggested_step,
            backlog,
        }
    }
}

/// One explicit `Current_Step` navigation entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavigationEntry {
    /// RFC 3339 time of the user's navigation.
    pub at: String,
    /// Step that became current.
    pub step_id: String,
}

impl NavigationEntry {
    /// Creates a navigation entry.
    #[must_use]
    pub fn new(at: impl Into<String>, step_id: impl Into<String>) -> Self {
        Self {
            at: at.into(),
            step_id: step_id.into(),
        }
    }
}

/// The user-marked probe-check status preserved from a schema-1 record.
///
/// This is legacy evidence only. It is never converted into a
/// [`CheckerResult`], because the status was not produced by the checker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyProbeCheck {
    /// The user's mark from the schema-1 record.
    pub status: ProbeCheckStatus,
    /// The user's schema-1 status history.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revisions: Vec<Revision>,
}

/// Provenance of a schema-1 to schema-2 migration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRecordMigration {
    /// Source schema version (always 1).
    pub from_schema: u32,
    /// Destination schema version (always [`RUN_RECORD_SCHEMA`]).
    pub to_schema: u32,
    /// RFC 3339 time of the migration, taken from the record's `updated_at`
    /// because this module reads no clock.
    pub migrated_at: String,
    /// Name of the byte-identical schema-1 copy.
    pub copy_file: String,
    /// Lowercase hex SHA-256 of the preserved schema-1 bytes.
    pub copy_sha256: String,
    /// Human-readable migration note.
    pub note: String,
}

/// Result of [`migrate_from_schema_1`].
#[derive(Debug, Clone, PartialEq)]
pub struct Schema1Migration {
    /// The new schema-2 record.
    pub record: RunRecord,
    /// File name for the preserved copy: [`RUN_RECORD_SCHEMA_1_FILE`].
    pub copy_file_name: String,
    /// Byte-identical original schema-1 bytes.
    pub copy_bytes: Vec<u8>,
    /// Lowercase hex SHA-256 of `copy_bytes`.
    pub copy_sha256: String,
}

/// A record whose declared schema this build does not understand.
///
/// It is retained read-only so the caller can show the schema and preserve the
/// original bytes without interpreting unknown fields as a `Run_Record`.
#[derive(Debug, Clone, PartialEq)]
pub struct UnknownSchemaRunRecord {
    /// Declared schema value.
    pub schema: u32,
    /// Complete original JSON text, preserved byte-for-byte as text.
    pub raw_json: String,
    /// Parsed JSON value for read-only display.
    pub value: Value,
}

impl UnknownSchemaRunRecord {
    /// Recorded run id, when the unknown document carries one.
    #[must_use]
    pub fn run_id(&self) -> Option<&str> {
        self.value.get("run_id").and_then(Value::as_str)
    }

    /// Recorded session id, when the unknown document carries one.
    #[must_use]
    pub fn session_id(&self) -> Option<&str> {
        self.value.get("session_id").and_then(Value::as_str)
    }
}

/// How a stored `Run_Record` may be opened.
#[derive(Debug, Clone, PartialEq)]
pub enum RunRecordOpen {
    /// Schema 2: normal read-write resume.
    ReadWrite(RunRecord),
    /// Schema 1: read-write only after the user confirms migration.
    MigrationRequired(RunRecord),
    /// Unknown schema: read-only, with the declared schema value.
    ReadOnly(UnknownSchemaRunRecord),
}

impl RunRecordOpen {
    /// Declared schema of the opened record.
    #[must_use]
    pub const fn schema(&self) -> u32 {
        match self {
            Self::ReadWrite(record) | Self::MigrationRequired(record) => record.schema,
            Self::ReadOnly(record) => record.schema,
        }
    }

    /// True when the record must not be written.
    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        matches!(self, Self::ReadOnly(_))
    }

    /// True when the user must confirm a schema-1 migration before writing.
    #[must_use]
    pub const fn requires_migration(&self) -> bool {
        matches!(self, Self::MigrationRequired(_))
    }
}

/// Opens `Run_Record` JSON with the required schema policy.
///
/// Schema 2 opens read-write, schema 1 opens as migration-required, and any
/// other declared schema opens read-only. Malformed JSON and documents without
/// a declared schema remain errors.
pub fn open_run_record(text: &str) -> Result<RunRecordOpen, RunRecordError> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| RunRecordError::InvalidJson(error.to_string()))?;
    let schema = value
        .get("schema")
        .and_then(Value::as_u64)
        .and_then(|schema| u32::try_from(schema).ok());
    let Some(schema) = schema else {
        return Err(RunRecordError::UnsupportedSchema {
            found: 0,
            expected: RUN_RECORD_SCHEMA,
        });
    };
    match schema {
        RUN_RECORD_SCHEMA => RunRecord::from_json_value(value).map(RunRecordOpen::ReadWrite),
        1 => RunRecord::from_json_value(value).map(RunRecordOpen::MigrationRequired),
        other => Ok(RunRecordOpen::ReadOnly(UnknownSchemaRunRecord {
            schema: other,
            raw_json: text.to_owned(),
            value,
        })),
    }
}

/// The Companion's only durable state.
///
/// Serializing and parsing this value is the complete round trip used by the
/// store and resume logic. Unknown top-level fields are rejected so the record
/// cannot silently grow a `Confidence_Tag`, `Fact_Entry`, or automatic checker
/// result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRecord {
    /// Run-record schema version; always [`RUN_RECORD_SCHEMA`] for new records.
    pub schema: u32,
    /// Stable run id.
    pub run_id: String,
    /// Session id assigned by the `Probe_Runner`.
    pub session_id: String,
    /// `Session_Directory`-relative `Session_Log` path.
    pub session_log: String,
    /// Checklist name/version/schema/content hash.
    pub checklist: DefinitionId,
    /// Applicable Probe selected for this run.
    pub probe: String,
    /// Companion application version.
    pub companion_version: String,
    /// RFC 3339 creation time.
    pub created_at: String,
    /// RFC 3339 last committed update time.
    pub updated_at: String,
    /// Last explicitly selected step id.
    pub current_step: String,
    /// Legacy user-marked status of the separate `probe-check` command.
    ///
    /// Schema 2 keeps the field for backwards-compatible reading; the
    /// authoritative checker evidence is [`Self::checker_results`]. New records
    /// leave this at `not-run`.
    #[serde(default)]
    pub probe_check: ProbeCheckStatus,
    /// User-selected run `Completion_Status`.
    pub completion: CompletionStatus,
    /// `Session_Metadata`, `Session_Header`, and integrity evidence.
    pub session_evidence: SessionEvidence,
    /// One `StepRun` per definition step.
    #[serde(default)]
    pub steps: Vec<StepRun>,
    /// A prior run superseded by this one, when the checklist version changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_run_id: Option<String>,
    /// Optional second-monitor window placement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_placement: Option<UiPlacement>,
    /// Run-level `Completion_Status` history.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub completion_revisions: Vec<Revision>,
    /// History of user-marked `probe-check` status changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probe_check_revisions: Vec<Revision>,
    /// Guided Pipeline summary and copied `Pipeline_Record` reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<PipelineSummary>,
    /// The single pyMHF `Game_Launch`, when one was started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_launch: Option<GameLaunchRecord>,
    /// `Session_End` time and cause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_end: Option<SessionEnd>,
    /// Recorded `Probe_Output_Checker` results.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checker_results: Vec<CheckerResult>,
    /// Registrable observations awaiting a user assignment.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_observations: Vec<PendingObservation>,
    /// Registration revisions removed by undo or a Marker cascade, retained
    /// so a resumed run keeps the complete registration history.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superseded_registrations: Vec<crate::workbench_registration::SupersededRegistration>,
    /// Explicit `Current_Step` navigation history.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub navigation_history: Vec<NavigationEntry>,
    /// User-marked probe-check status preserved from a schema-1 record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_probe_check: Option<LegacyProbeCheck>,
    /// Schema-1 migration provenance, when this record was migrated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migration: Option<RunRecordMigration>,
}

impl RunRecord {
    /// Creates an in-progress record with the current schema and default
    /// session-log/evidence values. The caller fills in evidence and steps.
    #[must_use]
    pub fn new(
        run_id: impl Into<String>,
        session_id: impl Into<String>,
        checklist: DefinitionId,
        probe: impl Into<String>,
        companion_version: impl Into<String>,
        created_at: impl Into<String>,
    ) -> Self {
        let created_at = created_at.into();
        Self {
            schema: RUN_RECORD_SCHEMA,
            run_id: run_id.into(),
            session_id: session_id.into(),
            session_log: DEFAULT_SESSION_LOG.to_owned(),
            checklist,
            probe: probe.into(),
            companion_version: companion_version.into(),
            updated_at: created_at.clone(),
            created_at,
            current_step: String::new(),
            probe_check: ProbeCheckStatus::NotRun,
            completion: CompletionStatus::InProgress,
            session_evidence: SessionEvidence::default(),
            steps: Vec::new(),
            supersedes_run_id: None,
            ui_placement: None,
            completion_revisions: Vec::new(),
            probe_check_revisions: Vec::new(),
            pipeline: None,
            game_launch: None,
            session_end: None,
            checker_results: Vec::new(),
            pending_observations: Vec::new(),
            superseded_registrations: Vec::new(),
            navigation_history: Vec::new(),
            legacy_probe_check: None,
            migration: None,
        }
    }

    /// Parses `Run_Record` JSON with the schema policy in [`open_run_record`].
    pub fn open(text: &str) -> Result<RunRecordOpen, RunRecordError> {
        open_run_record(text)
    }

    /// Migrates a schema-1 record, preserving the original bytes for the
    /// required `run-record.schema-1.json` copy.
    pub fn migrate_from_schema_1(
        self,
        original_bytes: &[u8],
    ) -> Result<Schema1Migration, RunRecordError> {
        migrate_from_schema_1(self, original_bytes)
    }

    /// Parses `Run_Record` JSON and rejects unsupported schemas or forbidden
    /// `Confidence_Tag`/`Fact_Entry`/automatic-checker claims.
    pub fn parse(text: &str) -> Result<Self, RunRecordError> {
        let value: Value = serde_json::from_str(text)
            .map_err(|error| RunRecordError::InvalidJson(error.to_string()))?;
        Self::from_json_value(value)
    }

    /// Alias for [`Self::parse`].
    pub fn from_json(text: &str) -> Result<Self, RunRecordError> {
        Self::parse(text)
    }

    /// Validates an already-parsed JSON value and deserializes it.
    pub fn from_json_value(value: Value) -> Result<Self, RunRecordError> {
        if let Some(key) = find_forbidden_claim_key(&value) {
            return Err(RunRecordError::ForbiddenClaim {
                key: key.to_owned(),
            });
        }
        let Some(found) = value
            .get("schema")
            .and_then(Value::as_u64)
            .and_then(|schema| u32::try_from(schema).ok())
        else {
            return Err(RunRecordError::UnsupportedSchema {
                found: 0,
                expected: RUN_RECORD_SCHEMA,
            });
        };
        if !READABLE_RUN_RECORD_SCHEMAS.contains(&found) {
            return Err(RunRecordError::UnsupportedSchema {
                found,
                expected: RUN_RECORD_SCHEMA,
            });
        }
        serde_json::from_value(value)
            .map_err(|error| RunRecordError::InvalidJson(error.to_string()))
    }

    /// Serializes the complete record as JSON.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Sets the `Session_Directory`-relative `Session_Log` path.
    #[must_use]
    pub fn with_session_log(mut self, session_log: impl Into<String>) -> Self {
        self.session_log = session_log.into();
        self
    }

    /// Replaces the session evidence.
    #[must_use]
    pub fn with_session_evidence(mut self, session_evidence: SessionEvidence) -> Self {
        self.session_evidence = session_evidence;
        self
    }

    /// Sets the last explicitly selected step.
    #[must_use]
    pub fn with_current_step(mut self, step_id: impl Into<String>) -> Self {
        self.current_step = step_id.into();
        self
    }

    /// Sets optional window placement.
    #[must_use]
    pub fn with_ui_placement(mut self, placement: UiPlacement) -> Self {
        self.ui_placement = Some(placement);
        self
    }

    /// Records the prior run superseded by this one.
    #[must_use]
    pub fn with_supersedes(mut self, run_id: impl Into<String>) -> Self {
        self.supersedes_run_id = Some(run_id.into());
        self
    }

    /// Updates the committed update time.
    pub fn touch(&mut self, updated_at: impl Into<String>) {
        self.updated_at = updated_at.into();
    }

    /// Returns the step with `step_id`, if present.
    #[must_use]
    pub fn step(&self, step_id: &str) -> Option<&StepRun> {
        self.steps.iter().find(|step| step.step_id == step_id)
    }

    /// Returns the mutable step with `step_id`, if present.
    #[must_use]
    pub fn step_mut(&mut self, step_id: &str) -> Option<&mut StepRun> {
        self.steps.iter_mut().find(|step| step.step_id == step_id)
    }

    /// Returns the step, appending a not-started `StepRun` when absent.
    ///
    /// This supports one `StepRun` per definition step without replacing any
    /// existing evidence.
    pub fn ensure_step(&mut self, step_id: &str) -> &mut StepRun {
        if let Some(index) = self.steps.iter().position(|step| step.step_id == step_id) {
            return &mut self.steps[index];
        }
        self.steps.push(StepRun::new(step_id));
        let last = self.steps.len() - 1;
        &mut self.steps[last]
    }

    /// Explicit user navigation; log activity never calls this.
    pub fn set_current_step(&mut self, step_id: impl Into<String>) {
        self.current_step = step_id.into();
    }

    /// Changes the run `Completion_Status` and retains its history.
    pub fn set_completion(
        &mut self,
        at: impl Into<String>,
        completion: CompletionStatus,
        reason: Option<String>,
    ) {
        if self.completion == completion {
            return;
        }
        let previous = Value::String(self.completion.as_str().to_owned());
        let new = Value::String(completion.as_str().to_owned());
        self.completion_revisions
            .push(Revision::new(at, previous, new).with_optional_reason(reason));
        self.completion = completion;
    }

    /// Records the user's mark for the separate `probe-check` command.
    pub fn set_probe_check(
        &mut self,
        at: impl Into<String>,
        status: ProbeCheckStatus,
        reason: Option<String>,
    ) {
        if self.probe_check == status {
            return;
        }
        let previous = Value::String(self.probe_check.as_str().to_owned());
        let new = Value::String(status.as_str().to_owned());
        self.probe_check_revisions
            .push(Revision::new(at, previous, new).with_optional_reason(reason));
        self.probe_check = status;
    }

    /// Every evidence item in the record.
    #[must_use]
    pub fn evidence_items(&self) -> Vec<EvidenceItemRef<'_>> {
        self.steps
            .iter()
            .flat_map(StepRun::evidence_items)
            .collect()
    }

    /// Composite `step/kind/id` keys for duplicate detection.
    #[must_use]
    pub fn evidence_keys(&self) -> Vec<String> {
        self.evidence_items()
            .into_iter()
            .map(|item| format!("{}/{}/{}", item.step_id, item.kind.as_str(), item.id))
            .collect()
    }

    /// True when two evidence items share the same step, kind, and stable id.
    #[must_use]
    pub fn has_duplicate_evidence_ids(&self) -> bool {
        let mut seen = BTreeSet::new();
        !self.evidence_keys().into_iter().all(|key| seen.insert(key))
    }

    /// True when every stored `session_log`/screenshot reference is relative.
    #[must_use]
    pub fn has_relative_references(&self) -> bool {
        if !is_session_relative_reference(&self.session_log) {
            return false;
        }
        self.steps.iter().all(|step| {
            step.screenshots
                .iter()
                .all(|screenshot| is_session_relative_reference(&screenshot.relative_path))
        })
    }
}

/// Migrates a schema-1 record to schema 2 without discarding its legacy
/// user-marked probe-check status.
///
/// The returned [`Schema1Migration`] carries the original bytes so the caller
/// can write them to [`RUN_RECORD_SCHEMA_1_FILE`] before replacing the current
/// record. The status becomes [`LegacyProbeCheck`] data and is never converted
/// into a [`CheckerResult`].
pub fn migrate_from_schema_1(
    record: RunRecord,
    original_bytes: &[u8],
) -> Result<Schema1Migration, RunRecordError> {
    if record.schema != 1 {
        return Err(RunRecordError::UnsupportedSchema {
            found: record.schema,
            expected: 1,
        });
    }
    let copy_sha256 = crate::companion_checklist::sha256_hex(original_bytes);
    let migrated_at = if record.updated_at.is_empty() {
        record.created_at.clone()
    } else {
        record.updated_at.clone()
    };
    let mut migrated = record;
    migrated.schema = RUN_RECORD_SCHEMA;
    migrated.legacy_probe_check = Some(LegacyProbeCheck {
        status: migrated.probe_check,
        revisions: std::mem::take(&mut migrated.probe_check_revisions),
    });
    migrated.probe_check = ProbeCheckStatus::NotRun;
    migrated.checker_results.clear();
    migrated.migration = Some(RunRecordMigration {
        from_schema: 1,
        to_schema: RUN_RECORD_SCHEMA,
        migrated_at,
        copy_file: RUN_RECORD_SCHEMA_1_FILE.to_owned(),
        copy_sha256: copy_sha256.clone(),
        note: format!(
            "migrated from Run_Record schema 1; the original bytes are preserved in {RUN_RECORD_SCHEMA_1_FILE} (SHA-256 {copy_sha256})"
        ),
    });
    Ok(Schema1Migration {
        record: migrated,
        copy_file_name: RUN_RECORD_SCHEMA_1_FILE.to_owned(),
        copy_bytes: original_bytes.to_vec(),
        copy_sha256,
    })
}

// ---------------------------------------------------------------------------
// Evidence readiness, gap summary, and explicit completion
// ---------------------------------------------------------------------------

const fn default_true() -> bool {
    true
}

/// One expected-versus-observed gap used by readiness and the completion
/// summary.
///
/// `required` distinguishes a gap that blocks plain `completed` from an
/// informational limitation. A required gap still permits an explicit
/// `completed-with-gaps` outcome with a reason.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceGap {
    /// Gap category.
    pub kind: GapKind,
    /// Affected checklist step, or `None` for a session-level gap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    /// What the checklist or session required.
    pub expected: String,
    /// What was actually observed, when anything was observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<String>,
    /// Related Marker/`Probe_Snapshot`, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<ObservationReference>,
    /// User-supplied gap/not-covered reason, when one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Whether this gap blocks plain `completed`.
    #[serde(default = "default_true")]
    pub required: bool,
}

impl EvidenceGap {
    /// Creates a required gap with no step context.
    #[must_use]
    pub fn new(kind: GapKind, expected: impl Into<String>) -> Self {
        Self {
            kind,
            step_id: None,
            expected: expected.into(),
            observed: None,
            reference: None,
            reason: None,
            required: true,
        }
    }

    /// Creates a required gap for `step_id`.
    #[must_use]
    pub fn for_step(
        step_id: impl Into<String>,
        kind: GapKind,
        expected: impl Into<String>,
    ) -> Self {
        Self {
            step_id: Some(step_id.into()),
            ..Self::new(kind, expected)
        }
    }

    /// Marks the gap as informational rather than completion-blocking.
    #[must_use]
    pub const fn informational(mut self) -> Self {
        self.required = false;
        self
    }

    /// Sets the observed state.
    #[must_use]
    pub fn with_observed(mut self, observed: impl Into<String>) -> Self {
        self.observed = Some(observed.into());
        self
    }

    /// Attaches the related observation.
    #[must_use]
    pub fn with_reference(mut self, reference: ObservationReference) -> Self {
        self.reference = Some(reference);
        self
    }

    /// Attaches the user's reason.
    #[must_use]
    pub fn with_reason(mut self, reason: Option<String>) -> Self {
        self.reason = reason;
        self
    }
}

/// A consolidated expected-versus-observed gap summary.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GapSummary {
    /// Every gap, including informational limitations.
    pub gaps: Vec<EvidenceGap>,
}

impl GapSummary {
    /// Creates a summary from `gaps`.
    #[must_use]
    pub const fn new(gaps: Vec<EvidenceGap>) -> Self {
        Self { gaps }
    }

    /// True when the summary contains no gaps.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.gaps.is_empty()
    }

    /// Number of gaps.
    #[must_use]
    pub fn len(&self) -> usize {
        self.gaps.len()
    }

    /// Iterates over every gap.
    pub fn iter(&self) -> std::slice::Iter<'_, EvidenceGap> {
        self.gaps.iter()
    }

    /// True when any completion-blocking gap remains.
    #[must_use]
    pub fn has_required_gaps(&self) -> bool {
        self.gaps.iter().any(|gap| gap.required)
    }

    /// Completion-blocking gaps.
    #[must_use]
    pub fn required_gaps(&self) -> Vec<&EvidenceGap> {
        self.gaps.iter().filter(|gap| gap.required).collect()
    }

    /// Gaps affecting `step_id`.
    #[must_use]
    pub fn for_step(&self, step_id: &str) -> Vec<&EvidenceGap> {
        self.gaps
            .iter()
            .filter(|gap| gap.step_id.as_deref() == Some(step_id))
            .collect()
    }

    /// Gaps of one category.
    #[must_use]
    pub fn of_kind(&self, kind: GapKind) -> Vec<&EvidenceGap> {
        self.gaps.iter().filter(|gap| gap.kind == kind).collect()
    }

    /// Consumes the summary into its gaps.
    #[must_use]
    pub fn into_gaps(self) -> Vec<EvidenceGap> {
        self.gaps
    }
}

impl std::ops::Deref for GapSummary {
    type Target = [EvidenceGap];

    fn deref(&self) -> &Self::Target {
        &self.gaps
    }
}

impl AsRef<[EvidenceGap]> for GapSummary {
    fn as_ref(&self) -> &[EvidenceGap] {
        &self.gaps
    }
}

impl From<Vec<EvidenceGap>> for GapSummary {
    fn from(gaps: Vec<EvidenceGap>) -> Self {
        Self { gaps }
    }
}

impl From<GapSummary> for Vec<EvidenceGap> {
    fn from(summary: GapSummary) -> Self {
        summary.gaps
    }
}

impl IntoIterator for GapSummary {
    type Item = EvidenceGap;
    type IntoIter = std::vec::IntoIter<EvidenceGap>;

    fn into_iter(self) -> Self::IntoIter {
        self.gaps.into_iter()
    }
}

impl<'a> IntoIterator for &'a GapSummary {
    type Item = &'a EvidenceGap;
    type IntoIter = std::slice::Iter<'a, EvidenceGap>;

    fn into_iter(self) -> Self::IntoIter {
        self.gaps.iter()
    }
}

/// Evidence readiness for one checklist step, calculated independently of the
/// user-selected `Completion_Status`.
#[derive(Debug, Clone, PartialEq)]
pub struct StepReadiness {
    /// Stable step id.
    pub step_id: String,
    /// The user-selected status. Readiness does not depend on this value.
    pub status: CompletionStatus,
    /// True when no completion-blocking gap remains.
    pub ready: bool,
    /// Every gap, including informational ones.
    pub gaps: Vec<EvidenceGap>,
    /// Required Marker count from the step's policy.
    pub required_markers: u32,
    /// Distinct Marker observations present in the step's evidence.
    pub observed_markers: u32,
    /// Required Markers still absent.
    pub missing_markers: u32,
    /// Selectors whose required observation count is not met.
    pub missing_observations: Vec<String>,
    /// Required field ids that are absent or invalid.
    pub missing_fields: Vec<String>,
    /// Required screenshot prompt ids without a successful screenshot.
    pub missing_screenshots: Vec<String>,
    /// Required `Cross_Check` prompt ids without a complete comparison.
    pub missing_cross_checks: Vec<String>,
    /// Number of unresolved user-recorded anomalies.
    pub unresolved_anomalies: usize,
}

impl StepReadiness {
    /// True when no completion-blocking gap remains.
    #[must_use]
    pub const fn is_ready(&self) -> bool {
        self.ready
    }

    /// Alias for [`Self::is_ready`].
    #[must_use]
    pub const fn ready(&self) -> bool {
        self.ready
    }

    /// True when the user selected a terminal step status.
    #[must_use]
    pub const fn is_terminal(&self) -> bool {
        self.status.is_terminal_step()
    }

    /// True when any gap, including an informational one, is present.
    #[must_use]
    pub fn has_gaps(&self) -> bool {
        !self.gaps.is_empty()
    }

    /// Completion-blocking gaps.
    #[must_use]
    pub fn required_gaps(&self) -> Vec<&EvidenceGap> {
        self.gaps.iter().filter(|gap| gap.required).collect()
    }

    /// The consolidated gap summary for this step.
    #[must_use]
    pub fn gap_summary(&self) -> GapSummary {
        GapSummary::new(self.gaps.clone())
    }
}

/// Evidence readiness for the complete run, calculated independently of the
/// user-selected run `Completion_Status`.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools)]
pub struct RunReadiness {
    /// True when no completion-blocking evidence gap remains. This does not
    /// require the user to have selected a terminal status.
    pub ready: bool,
    /// Every gap, including informational ones.
    pub gaps: Vec<EvidenceGap>,
    /// Per-step readiness in checklist order.
    pub steps: Vec<StepReadiness>,
    /// True when every definition step has a terminal user-selected status.
    pub all_steps_terminal: bool,
    /// Definition steps that are missing or not terminal.
    pub incomplete_steps: Vec<String>,
    /// True when the final persistence phases were recorded in order.
    pub persistence_order_valid: bool,
    /// True when the session log is closed without a required session gap.
    pub session_complete: bool,
    /// Persistence-order deviations, kept separate from evidence readiness.
    pub order_gaps: Vec<EvidenceGap>,
}

impl RunReadiness {
    /// True when no completion-blocking evidence gap remains.
    #[must_use]
    pub const fn is_ready(&self) -> bool {
        self.ready
    }

    /// Alias for [`Self::is_ready`].
    #[must_use]
    pub const fn ready(&self) -> bool {
        self.ready
    }

    /// True when the user has selected a terminal status for every step.
    #[must_use]
    pub const fn all_steps_terminal(&self) -> bool {
        self.all_steps_terminal
    }

    /// Completion-blocking gaps.
    #[must_use]
    pub fn required_gaps(&self) -> Vec<&EvidenceGap> {
        self.gaps.iter().filter(|gap| gap.required).collect()
    }

    /// The consolidated run gap summary.
    #[must_use]
    pub fn gap_summary(&self) -> GapSummary {
        GapSummary::new(self.gaps.clone())
    }
}

/// What the Companion may offer for run completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompletionOffer {
    /// At least one required step has no terminal user-selected status.
    NotReady,
    /// Every step is terminal and no completion-blocking gap remains.
    Completed,
    /// Every step is terminal, but required gaps need a gap reason.
    CompletedWithGaps,
}

impl CompletionOffer {
    /// The corresponding user-visible run status, if a completion can be
    /// offered.
    #[must_use]
    pub const fn status(self) -> Option<CompletionStatus> {
        match self {
            Self::NotReady => None,
            Self::Completed => Some(CompletionStatus::Completed),
            Self::CompletedWithGaps => Some(CompletionStatus::CompletedWithGaps),
        }
    }

    /// True when a completion action can be offered.
    #[must_use]
    pub const fn is_ready(self) -> bool {
        !matches!(self, Self::NotReady)
    }

    /// True when plain `completed` is allowed.
    #[must_use]
    pub const fn allows_completed(self) -> bool {
        matches!(self, Self::Completed)
    }

    /// True when `completed-with-gaps` is allowed.
    #[must_use]
    pub const fn allows_completed_with_gaps(self) -> bool {
        matches!(self, Self::CompletedWithGaps)
    }

    /// Alias for [`Self::allows_completed`].
    #[must_use]
    pub const fn is_completed(self) -> bool {
        self.allows_completed()
    }

    /// Alias for [`Self::allows_completed_with_gaps`].
    #[must_use]
    pub const fn is_completed_with_gaps(self) -> bool {
        self.allows_completed_with_gaps()
    }
}

impl PartialEq<CompletionStatus> for CompletionOffer {
    fn eq(&self, other: &CompletionStatus) -> bool {
        self.status() == Some(*other)
    }
}

impl PartialEq<CompletionOffer> for CompletionStatus {
    fn eq(&self, other: &CompletionOffer) -> bool {
        other.status() == Some(*self)
    }
}

/// A persistence-order deviation found in an already recorded run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistenceOrderViolation {
    /// The later step that was recorded too early.
    pub step_id: String,
    /// Phase of the later step.
    pub phase: Phase,
    /// The earlier step whose outcome was not recorded first.
    pub previous_step_id: String,
    /// Phase of the earlier step.
    pub previous_phase: Phase,
    /// Human-readable explanation.
    pub reason: String,
}

/// Why an explicit completion action was refused.
#[derive(Debug, Clone, PartialEq)]
pub enum CompletionError {
    /// The step is not part of the checklist definition.
    StepNotFound { step_id: String },
    /// A run completion action received a per-step status.
    InvalidRunStatus { status: CompletionStatus },
    /// A step completion action received a run-level or unsupported status.
    InvalidStepStatus { status: CompletionStatus },
    /// At least one definition step has no terminal user-selected status.
    StepsNotTerminal { step_ids: Vec<String> },
    /// Plain `completed` was requested while required gaps remain.
    GapsRemain { gaps: Vec<EvidenceGap> },
    /// `completed-with-gaps`/`complete-with-gaps` needs a non-empty reason.
    GapReasonRequired { step_id: Option<String> },
    /// `completed-with-gaps` was requested although no required gap remains.
    NoGapsForCompletedWithGaps { step_id: Option<String> },
    /// The step's definition does not allow a not-covered outcome.
    NotCoveredNotAllowed { step_id: String },
    /// A not-covered outcome has no non-empty reason.
    NotCoveredReasonRequired { step_id: String },
    /// A later persistence phase was completed before an earlier one.
    PersistenceOrder {
        step_id: String,
        missing_previous: Vec<String>,
    },
}

impl CompletionError {
    /// The gaps that blocked completion, when this is [`Self::GapsRemain`].
    #[must_use]
    pub fn gaps(&self) -> &[EvidenceGap] {
        match self {
            Self::GapsRemain { gaps } => gaps,
            _ => &[],
        }
    }
}

impl fmt::Display for CompletionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StepNotFound { step_id } => {
                write!(formatter, "checklist step `{step_id}` was not found")
            }
            Self::InvalidRunStatus { status } => {
                write!(formatter, "`{status}` is not a run completion status")
            }
            Self::InvalidStepStatus { status } => {
                write!(formatter, "`{status}` is not a step completion status")
            }
            Self::StepsNotTerminal { step_ids } => write!(
                formatter,
                "steps require an explicit terminal status: {}",
                step_ids.join(", ")
            ),
            Self::GapsRemain { gaps } => write!(
                formatter,
                "required evidence gaps remain: {}",
                gaps.iter()
                    .map(|gap| gap.expected.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            Self::GapReasonRequired { step_id } => match step_id {
                Some(step_id) => write!(
                    formatter,
                    "step `{step_id}` requires a non-empty complete-with-gaps reason"
                ),
                None => formatter.write_str("completed-with-gaps requires a non-empty gap reason"),
            },
            Self::NoGapsForCompletedWithGaps { step_id } => match step_id {
                Some(step_id) => write!(
                    formatter,
                    "step `{step_id}` has no required gap; use complete instead"
                ),
                None => formatter.write_str("the run has no required gap; use completed instead"),
            },
            Self::NotCoveredNotAllowed { step_id } => write!(
                formatter,
                "step `{step_id}` does not allow a not-covered outcome"
            ),
            Self::NotCoveredReasonRequired { step_id } => write!(
                formatter,
                "step `{step_id}` requires a non-empty not-covered reason"
            ),
            Self::PersistenceOrder {
                step_id,
                missing_previous,
            } => write!(
                formatter,
                "step `{step_id}` must follow persistence outcomes: {}",
                missing_previous.join(", ")
            ),
        }
    }
}

impl std::error::Error for CompletionError {}

fn toml_id_matches(expected: &toml::Value, actual: &Value) -> bool {
    serde_json::to_value(expected).is_ok_and(|expected| json_values_equal(&expected, actual))
}

fn is_marker_reference(reference: &ObservationReference) -> bool {
    reference.kind == "marker" || reference.selector == "marker"
}

fn marker_observation_count(step: &StepRun) -> u32 {
    let mut seen = BTreeSet::new();
    for annotation in &step.annotations {
        let reference = &annotation.reference;
        if !is_marker_reference(reference) {
            continue;
        }
        for record in &reference.records {
            seen.insert((reference.session_id.clone(), record.seq));
        }
    }
    u32::try_from(seen.len()).unwrap_or(u32::MAX)
}

/// Returns `(matching record count, expected-id mismatch)` for one required
/// `ObservationSpec`.
fn observation_count(step: &StepRun, spec: &ObservationSpec) -> (u32, bool) {
    let mut seen = BTreeSet::new();
    let mut mismatch = false;
    for annotation in &step.annotations {
        let reference = &annotation.reference;
        if reference.selector != spec.selector {
            continue;
        }
        for record in &reference.records {
            if let Some(expected_id) = &spec.expected_id {
                let matches = record
                    .id
                    .as_ref()
                    .is_some_and(|actual| toml_id_matches(expected_id, actual));
                if !matches {
                    mismatch = true;
                    continue;
                }
            }
            seen.insert((reference.session_id.clone(), record.seq, record.stable_id()));
        }
    }
    (u32::try_from(seen.len()).unwrap_or(u32::MAX), mismatch)
}

fn field_value_present(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        _ => true,
    }
}

fn expected_provenance(source: &FieldSource) -> Provenance {
    provenance_for_source(source)
}

fn required_field_gap(
    step: &ChecklistStep,
    run_step: &StepRun,
    field_id: &str,
) -> Option<EvidenceGap> {
    let Some(field) = step.fields.iter().find(|field| field.id == field_id) else {
        return Some(EvidenceGap::for_step(
            &step.id,
            GapKind::MissingField,
            format!("declared Step_Field `{field_id}`"),
        ));
    };
    let expected = format!("required Step_Field `{field_id}`");
    let Some(stored) = run_step.fields.get(field_id) else {
        return Some(EvidenceGap::for_step(
            &step.id,
            GapKind::MissingField,
            expected,
        ));
    };
    let expected_provenance = expected_provenance(&field.source);
    if stored.provenance != expected_provenance {
        return Some(
            EvidenceGap::for_step(&step.id, GapKind::MissingField, expected).with_observed(
                format!(
                    "value has `{}` provenance, expected `{expected_provenance}`",
                    stored.provenance
                ),
            ),
        );
    }
    if !field_value_present(&stored.value) {
        return Some(
            EvidenceGap::for_step(&step.id, GapKind::MissingField, expected)
                .with_observed("field is empty"),
        );
    }

    let text = value_text(&stored.value);
    let mut input = match &field.source {
        FieldSource::User => FieldInput::user(text),
        FieldSource::Metadata => {
            let mut input = FieldInput::metadata(text, stored.value.clone());
            input.reference.clone_from(&stored.reference);
            input
        }
        FieldSource::Log => FieldInput {
            text,
            value: Some(stored.value.clone()),
            unit: None,
            provenance: stored.provenance,
            origin: ValueOrigin::LogObservation,
            user_confirmed: false,
            reference: stored.reference.clone(),
            layout_unverified: stored.layout_unverified,
        },
        FieldSource::Pipeline { .. } => FieldInput {
            text,
            value: Some(stored.value.clone()),
            unit: None,
            provenance: stored.provenance,
            origin: ValueOrigin::PipelineEvidence,
            user_confirmed: false,
            reference: None,
            layout_unverified: false,
        },
        FieldSource::Checker { .. } => FieldInput {
            text,
            value: Some(stored.value.clone()),
            unit: None,
            provenance: stored.provenance,
            origin: ValueOrigin::CheckerResult,
            user_confirmed: false,
            reference: None,
            layout_unverified: false,
        },
    };
    // The durable value does not store the display unit. The declared unit is
    // part of the field contract, so revalidation treats it as supplied.
    input.unit.clone_from(&field.unit);
    let validation = validate_field_input(field, &input);
    if validation.is_valid() {
        if field.source == FieldSource::Log && stored.layout_unverified {
            return Some(
                EvidenceGap::for_step(
                    &step.id,
                    GapKind::LayoutUnverified,
                    format!("Step_Field `{field_id}` must use a verified layout"),
                )
                .with_observed("value was read through an unverified layout"),
            );
        }
        None
    } else {
        let observed = validation
            .errors
            .iter()
            .map(|error| error.message.clone())
            .collect::<Vec<_>>()
            .join("; ");
        Some(
            EvidenceGap::for_step(&step.id, GapKind::MissingField, expected)
                .with_observed(observed),
        )
    }
}

fn successful_screenshot<'a>(
    run_step: &'a StepRun,
    prompt_id: &str,
) -> Option<&'a ScreenshotEvidence> {
    run_step
        .screenshots
        .iter()
        .find(|screenshot| screenshot.prompt_id.as_deref() == Some(prompt_id))
}

fn required_screenshot_gap(
    step: &ChecklistStep,
    run_step: &StepRun,
    prompt: &ScreenshotPrompt,
) -> Option<EvidenceGap> {
    let expected = format!("required screenshot `{}`", prompt.id);
    if let Some(screenshot) = successful_screenshot(run_step, &prompt.id) {
        let associated = screenshot.reference.as_ref().is_some_and(|reference| {
            reference.selector == prompt.association && !reference.records.is_empty()
        });
        return if associated {
            None
        } else {
            Some(
                EvidenceGap::for_step(&step.id, GapKind::MissingScreenshot, expected)
                    .with_observed(format!(
                        "saved screenshot is not associated with `{}`",
                        prompt.association
                    )),
            )
        };
    }
    if let Some(failure) = run_step.screenshot_failures.iter().find(|failure| {
        failure.prompt_id.as_deref() == Some(prompt.id.as_str()) && !failure.resolved
    }) {
        let mut gap = EvidenceGap::for_step(&step.id, GapKind::ScreenshotFailure, expected)
            .with_observed(failure.reason.clone());
        gap.reference.clone_from(&failure.reference);
        return Some(gap);
    }
    Some(EvidenceGap::for_step(
        &step.id,
        GapKind::MissingScreenshot,
        expected,
    ))
}

fn cross_check_gaps(
    step: &ChecklistStep,
    run_step: &StepRun,
    prompt: &CrossCheckPrompt,
) -> Vec<EvidenceGap> {
    let mut gaps = Vec::new();
    let expected = format!("completed Cross_Check `{}`", prompt.id);
    let Some(record) = run_step.cross_check(&prompt.id) else {
        gaps.push(EvidenceGap::for_step(
            &step.id,
            GapKind::MissingCrossCheck,
            expected,
        ));
        return gaps;
    };

    let mut missing = Vec::new();
    if record
        .ui_value
        .as_ref()
        .is_none_or(|value| !field_value_present(value))
    {
        missing.push("game UI value");
    }
    if record.ui_provenance != Provenance::User {
        missing.push("user-entered UI provenance");
    }
    if record.outcome.is_none() {
        missing.push("user-selected outcome");
    }
    if prompt.required_reference {
        match &record.reference {
            None => missing.push("Observation_Reference"),
            Some(reference) if reference.records.is_empty() => {
                missing.push("Observation_Reference records");
            }
            Some(reference) if reference.selector != prompt.selector => {
                missing.push("Observation_Reference for the declared selector");
            }
            Some(_) => {}
        }
    }
    if !missing.is_empty() {
        gaps.push(
            EvidenceGap::for_step(&step.id, GapKind::MissingCrossCheck, expected)
                .with_observed(format!("missing {}", missing.join(", "))),
        );
    }
    if record.layout_unverified() {
        gaps.push(
            EvidenceGap::for_step(
                &step.id,
                GapKind::LayoutUnverified,
                format!(
                    "Cross_Check `{}` must not rely on an unverified layout",
                    prompt.id
                ),
            )
            .with_observed("referenced observation used an unverified layout"),
        );
    }
    gaps
}

fn anomaly_gap_kind(description: &str) -> GapKind {
    let lower = description.to_ascii_lowercase();
    let mentions_marker_snapshot = lower.contains("marker") && lower.contains("snapshot");
    let mismatch = lower.contains("mismatch")
        || lower.contains("disagree")
        || lower.contains("out of order")
        || lower.contains("out-of-order")
        || lower.contains("inconsistent");
    if mentions_marker_snapshot && mismatch {
        return GapKind::MarkerSnapshotMismatch;
    }
    if lower.contains("persistence") && (lower.contains("order") || lower.contains("sequence")) {
        return GapKind::PersistenceOrder;
    }
    if lower.contains("screenshot")
        && (lower.contains("fail") || lower.contains("error") || lower.contains("could not"))
    {
        return GapKind::ScreenshotFailure;
    }
    GapKind::Anomaly
}

fn anomaly_gap(step_id: &str, anomaly: &Anomaly) -> EvidenceGap {
    let kind = anomaly_gap_kind(&anomaly.description);
    let observed = if anomaly.effect_on_coverage.trim().is_empty() {
        anomaly.description.clone()
    } else {
        format!(
            "{} (effect on coverage: {})",
            anomaly.description, anomaly.effect_on_coverage
        )
    };
    let mut gap = EvidenceGap::for_step(step_id, kind, format!("resolve anomaly `{}`", anomaly.id))
        .with_observed(observed);
    gap.reference.clone_from(&anomaly.reference);
    gap
}

fn stored_gap(step_id: &str, gap: &Gap) -> EvidenceGap {
    let mut evidence = EvidenceGap::for_step(step_id, gap.kind, gap.expected.clone());
    evidence.observed.clone_from(&gap.observed);
    evidence.reference.clone_from(&gap.reference);
    evidence.reason.clone_from(&gap.note);
    evidence
}

fn dedup_gaps(gaps: Vec<EvidenceGap>) -> Vec<EvidenceGap> {
    let mut seen = BTreeSet::new();
    gaps.into_iter()
        .filter(|gap| {
            seen.insert(format!(
                "{}|{}|{}|{}",
                gap.step_id.as_deref().unwrap_or(""),
                gap.kind.as_str(),
                gap.expected,
                gap.required
            ))
        })
        .collect()
}

fn counters_nonzero(counters: &IntegrityCounters) -> bool {
    counters.errors > 0
        || counters.anomalies > 0
        || counters.layout_unverified > 0
        || counters.skipped_hooks > 0
        || counters.dropped > 0
        || counters.malformed > 0
        || counters.out_of_order > 0
}

#[allow(clippy::too_many_lines)]
fn session_evidence_gaps(evidence: &SessionEvidence) -> Vec<EvidenceGap> {
    let integrity = &evidence.integrity;
    let counters = &integrity.counters;
    let log_present = integrity.status != SessionIntegrityStatus::Waiting
        || integrity.last_seq.is_some()
        || integrity.close.is_some()
        || counters_nonzero(counters);
    let mut gaps = Vec::new();

    if !log_present {
        gaps.push(
            EvidenceGap::new(
                GapKind::IncompleteSession,
                "a readable Session_Log with a valid Session_Header",
            )
            .with_observed("no Session_Log header or records are available"),
        );
        gaps.push(
            EvidenceGap::new(
                GapKind::MissingSessionLog,
                "session.jsonl exists and contains the Probe_Runner header",
            )
            .with_observed("Session_Log is absent or has no valid header"),
        );
        return gaps;
    }

    if integrity.close.is_none() {
        gaps.push(
            EvidenceGap::new(
                GapKind::MissingClose,
                "a valid closing record in Session_Log",
            )
            .with_observed("Session_Log is open or incomplete"),
        );
    }
    if matches!(
        integrity.status,
        SessionIntegrityStatus::Malformed
            | SessionIntegrityStatus::Truncated
            | SessionIntegrityStatus::HeaderInvalid
    ) {
        gaps.push(
            EvidenceGap::new(
                GapKind::SessionIntegrity,
                "a readable, continuous Session_Log",
            )
            .with_observed(format!(
                "integrity state is `{}`",
                integrity.status.as_str()
            )),
        );
    }
    if counters.skipped_hooks > 0 {
        gaps.push(
            EvidenceGap::new(
                GapKind::SkippedHook,
                "every required hook installed and observing",
            )
            .with_observed(format!("{} skipped-hook record(s)", counters.skipped_hooks)),
        );
    }
    if counters.layout_unverified > 0 {
        gaps.push(
            EvidenceGap::new(
                GapKind::LayoutUnverified,
                "observations read through a verified nmspy layout",
            )
            .with_observed(format!(
                "{} layout-unverified record(s)",
                counters.layout_unverified
            )),
        );
    }
    if counters.errors > 0 {
        gaps.push(
            EvidenceGap::new(GapKind::SessionIntegrity, "no probe error records")
                .with_observed(format!("{} error record(s)", counters.errors)),
        );
    }
    if counters.anomalies > 0 {
        gaps.push(
            EvidenceGap::new(GapKind::Anomaly, "no unresolved probe anomalies")
                .with_observed(format!("{} anomaly record(s)", counters.anomalies)),
        );
    }
    if counters.dropped > 0 {
        gaps.push(
            EvidenceGap::new(GapKind::SessionIntegrity, "no dropped records")
                .with_observed(format!("{} dropped record(s)", counters.dropped)),
        );
    }
    if counters.malformed > 0 {
        gaps.push(
            EvidenceGap::new(
                GapKind::SessionIntegrity,
                "every Session_Log line parses with required fields",
            )
            .with_observed(format!("{} malformed line(s)", counters.malformed)),
        );
    }
    if counters.out_of_order > 0 {
        gaps.push(
            EvidenceGap::new(
                GapKind::SessionIntegrity,
                "strictly increasing Session_Log sequence numbers",
            )
            .with_observed(format!("{} out-of-order record(s)", counters.out_of_order)),
        );
    }
    if !integrity.line_ranges.is_empty() {
        gaps.push(
            EvidenceGap::new(
                GapKind::SessionIntegrity,
                "a continuous Session_Log without truncation or replacement",
            )
            .with_observed(format!(
                "{} affected line range(s)",
                integrity.line_ranges.len()
            )),
        );
    }
    gaps
}

fn phase_rank(phase: Phase) -> u8 {
    match phase {
        Phase::Preflight => 0,
        Phase::Procedure => 1,
        Phase::PersistenceSave => 2,
        Phase::PersistenceReload => 3,
        Phase::PersistenceDump => 4,
        Phase::PersistenceCompare => 5,
    }
}

#[allow(clippy::too_many_lines)]
fn step_readiness_impl(step: &ChecklistStep, run_step: &StepRun) -> StepReadiness {
    let policy = step.evidence_policy();
    let mut gaps = Vec::new();

    let observed_markers = marker_observation_count(run_step);
    let missing_markers = policy.required_markers.saturating_sub(observed_markers);
    if missing_markers > 0 {
        gaps.push(
            EvidenceGap::for_step(
                &step.id,
                GapKind::MissingMarker,
                format!("{} Marker observation(s)", policy.required_markers),
            )
            .with_observed(format!("{observed_markers} Marker observation(s)")),
        );
    }

    let mut missing_observations = Vec::new();
    for spec in &policy.observations {
        if spec.min_count == 0 {
            continue;
        }
        let (observed, mismatch) = observation_count(run_step, spec);
        if observed < spec.min_count {
            missing_observations.push(spec.selector.clone());
            gaps.push(
                EvidenceGap::for_step(
                    &step.id,
                    GapKind::MissingObservation,
                    format!(
                        "{} record(s) from selector `{}`",
                        spec.min_count, spec.selector
                    ),
                )
                .with_observed(format!("{observed} matching record(s)")),
            );
        }
        if mismatch {
            gaps.push(
                EvidenceGap::for_step(
                    &step.id,
                    GapKind::MarkerSnapshotMismatch,
                    format!(
                        "selector `{}` must resolve the declared observation id",
                        spec.selector
                    ),
                )
                .with_observed("an observation id disagrees with the checklist"),
            );
        }
    }

    let mut missing_fields = Vec::new();
    for field_id in &policy.required_fields {
        if let Some(gap) = required_field_gap(step, run_step, field_id) {
            missing_fields.push(field_id.clone());
            gaps.push(gap);
        }
    }

    let mut missing_screenshots = Vec::new();
    for prompt in &step.screenshots {
        if !prompt.required {
            continue;
        }
        if let Some(gap) = required_screenshot_gap(step, run_step, prompt) {
            missing_screenshots.push(prompt.id.clone());
            gaps.push(gap);
        }
    }

    let mut missing_cross_checks = Vec::new();
    for prompt in &step.cross_checks {
        if !prompt.required_reference {
            continue;
        }
        let cross_gaps = cross_check_gaps(step, run_step, prompt);
        if cross_gaps
            .iter()
            .any(|gap| gap.kind == GapKind::MissingCrossCheck)
        {
            missing_cross_checks.push(prompt.id.clone());
        }
        gaps.extend(cross_gaps);
    }

    let mut unresolved_anomalies = 0;
    for anomaly in &run_step.anomalies {
        if !anomaly.resolved {
            unresolved_anomalies += 1;
            gaps.push(anomaly_gap(&step.id, anomaly));
        }
    }
    for stored in &run_step.gaps {
        if !stored.resolved {
            gaps.push(stored_gap(&step.id, stored));
        }
    }

    // Optional screenshot failures and failures without a prompt stay visible
    // as informational gaps; they do not block plain `completed` unless the
    // checklist marked the prompt required.
    for failure in &run_step.screenshot_failures {
        if failure.resolved {
            continue;
        }
        let Some(prompt_id) = failure.prompt_id.as_deref() else {
            gaps.push(
                EvidenceGap::for_step(
                    &step.id,
                    GapKind::ScreenshotFailure,
                    "screenshot failure is resolved or retried",
                )
                .with_observed(failure.reason.clone())
                .informational(),
            );
            continue;
        };
        if successful_screenshot(run_step, prompt_id).is_some() {
            continue;
        }
        let is_required = step
            .screenshots
            .iter()
            .any(|prompt| prompt.id == prompt_id && prompt.required);
        if is_required {
            continue; // already reported by required_screenshot_gap
        }
        let mut gap = EvidenceGap::for_step(
            &step.id,
            GapKind::ScreenshotFailure,
            format!("optional screenshot `{prompt_id}` can be captured or ignored"),
        )
        .with_observed(failure.reason.clone())
        .informational();
        gap.reference.clone_from(&failure.reference);
        gaps.push(gap);
    }

    let gaps = dedup_gaps(gaps);
    let ready = !gaps.iter().any(|gap| gap.required);
    StepReadiness {
        step_id: step.id.clone(),
        status: run_step.status,
        ready,
        gaps,
        required_markers: policy.required_markers,
        observed_markers,
        missing_markers,
        missing_observations,
        missing_fields,
        missing_screenshots,
        missing_cross_checks,
        unresolved_anomalies,
    }
}

fn run_readiness_impl(definition: &ChecklistDefinition, record: &RunRecord) -> RunReadiness {
    let mut steps = Vec::new();
    let mut incomplete_steps = Vec::new();
    let mut all_steps_terminal = true;

    for step in &definition.steps {
        if let Some(run_step) = record.step(&step.id) {
            let readiness = step_readiness_impl(step, run_step);
            if !run_step.status.is_terminal_step() {
                all_steps_terminal = false;
                incomplete_steps.push(step.id.clone());
            }
            steps.push(readiness);
        } else {
            let empty = StepRun::new(step.id.clone());
            let mut readiness = step_readiness_impl(step, &empty);
            readiness.gaps.insert(
                0,
                EvidenceGap::for_step(
                    &step.id,
                    GapKind::MissingStep,
                    "a StepRun for this checklist step",
                ),
            );
            readiness.ready = false;
            all_steps_terminal = false;
            incomplete_steps.push(step.id.clone());
            steps.push(readiness);
        }
    }

    let session_gaps = session_evidence_gaps(&record.session_evidence);
    let session_complete = !session_gaps.iter().any(|gap| gap.required);
    let mut evidence_gaps: Vec<EvidenceGap> = steps
        .iter()
        .flat_map(|step| step.gaps.iter().cloned())
        .collect();
    evidence_gaps.extend(session_gaps);
    let ready = !evidence_gaps.iter().any(|gap| gap.required);

    let violations = persistence_order_violations(record, definition);
    let persistence_order_valid = violations.is_empty();
    let order_gaps: Vec<EvidenceGap> = violations
        .iter()
        .map(|violation| {
            EvidenceGap::for_step(
                &violation.step_id,
                GapKind::PersistenceOrder,
                "save -> reload -> dump -> compare outcomes recorded in order",
            )
            .with_observed(violation.reason.clone())
        })
        .collect();

    let mut gaps = evidence_gaps;
    gaps.extend(order_gaps.iter().cloned());
    let gaps = dedup_gaps(gaps);
    RunReadiness {
        ready,
        gaps,
        steps,
        all_steps_terminal,
        incomplete_steps,
        persistence_order_valid,
        session_complete,
        order_gaps,
    }
}

/// Arguments accepted by [`readiness`]. Both `(step, step_run)` and
/// `(step_run, step)` are supported, as are `(record, definition)` and
/// `(definition, record)`.
pub trait ReadinessArgs<Other> {
    /// The readiness report produced by the pair.
    type Output;

    /// Evaluates the pair.
    fn evaluate(self, other: Other) -> Self::Output;
}

impl<'a> ReadinessArgs<&'a StepRun> for &'a ChecklistStep {
    type Output = StepReadiness;

    fn evaluate(self, other: &'a StepRun) -> Self::Output {
        step_readiness_impl(self, other)
    }
}

impl<'a> ReadinessArgs<&'a ChecklistStep> for &'a StepRun {
    type Output = StepReadiness;

    fn evaluate(self, other: &'a ChecklistStep) -> Self::Output {
        step_readiness_impl(other, self)
    }
}

impl<'a> ReadinessArgs<&'a RunRecord> for &'a ChecklistDefinition {
    type Output = RunReadiness;

    fn evaluate(self, other: &'a RunRecord) -> Self::Output {
        run_readiness_impl(self, other)
    }
}

impl<'a> ReadinessArgs<&'a ChecklistDefinition> for &'a RunRecord {
    type Output = RunReadiness;

    fn evaluate(self, other: &'a ChecklistDefinition) -> Self::Output {
        run_readiness_impl(other, self)
    }
}

/// Calculates step or run readiness from the checklist's declared policy.
///
/// The result never depends on the user-selected `Completion_Status`.
#[must_use]
pub fn readiness<A, B>(subject: A, evidence: B) -> A::Output
where
    A: ReadinessArgs<B>,
{
    subject.evaluate(evidence)
}

/// Calculates readiness for one checklist step.
#[must_use]
pub fn step_readiness(step: &ChecklistStep, run_step: &StepRun) -> StepReadiness {
    step_readiness_impl(step, run_step)
}

/// Calculates readiness for a complete run.
#[must_use]
pub fn run_readiness(record: &RunRecord, definition: &ChecklistDefinition) -> RunReadiness {
    run_readiness_impl(definition, record)
}

/// Returns the consolidated gap summary for a run.
#[must_use]
pub fn gap_summary(record: &RunRecord, definition: &ChecklistDefinition) -> GapSummary {
    run_readiness_impl(definition, record).gap_summary()
}

/// Returns the run's current completion offering.
#[must_use]
pub fn completion_offer(record: &RunRecord, definition: &ChecklistDefinition) -> CompletionOffer {
    let readiness = run_readiness_impl(definition, record);
    if !readiness.all_steps_terminal {
        CompletionOffer::NotReady
    } else if readiness.ready && readiness.persistence_order_valid {
        CompletionOffer::Completed
    } else {
        CompletionOffer::CompletedWithGaps
    }
}

/// Returns every persistence-order deviation in the recorded run.
#[must_use]
pub fn persistence_order_violations(
    record: &RunRecord,
    definition: &ChecklistDefinition,
) -> Vec<PersistenceOrderViolation> {
    let mut persistence_steps: Vec<&ChecklistStep> = definition
        .steps
        .iter()
        .filter(|step| step.phase.is_persistence())
        .collect();
    persistence_steps.sort_by_key(|step| step.order);

    let mut violations = Vec::new();
    for (index, earlier) in persistence_steps.iter().enumerate() {
        let Some(earlier_run) = record.step(&earlier.id) else {
            continue;
        };
        if !earlier_run.status.is_terminal_step() {
            continue;
        }
        for later in &persistence_steps[index + 1..] {
            if phase_rank(later.phase) <= phase_rank(earlier.phase) {
                continue;
            }
            let Some(later_run) = record.step(&later.id) else {
                continue;
            };
            if !later_run.status.is_terminal_step() {
                continue;
            }
            if let (Some(earlier_at), Some(later_at)) = (
                earlier_run.terminal_recorded_at(),
                later_run.terminal_recorded_at(),
            ) && later_at < earlier_at
            {
                violations.push(PersistenceOrderViolation {
                    step_id: later.id.clone(),
                    phase: later.phase,
                    previous_step_id: earlier.id.clone(),
                    previous_phase: earlier.phase,
                    reason: format!(
                        "`{}` was recorded at {later_at} before `{}` at {earlier_at}",
                        later.id, earlier.id
                    ),
                });
            }
        }
    }

    // A later phase recorded while an earlier phase is not terminal is a
    // structural deviation even when no timestamps are available.
    for later in &persistence_steps {
        let Some(later_run) = record.step(&later.id) else {
            continue;
        };
        if !later_run.status.is_terminal_step() {
            continue;
        }
        for earlier in &persistence_steps {
            if phase_rank(earlier.phase) >= phase_rank(later.phase) {
                continue;
            }
            let earlier_terminal = record
                .step(&earlier.id)
                .is_some_and(|step| step.status.is_terminal_step());
            if !earlier_terminal {
                violations.push(PersistenceOrderViolation {
                    step_id: later.id.clone(),
                    phase: later.phase,
                    previous_step_id: earlier.id.clone(),
                    previous_phase: earlier.phase,
                    reason: format!(
                        "`{}` is terminal while earlier `{}` is not",
                        later.id, earlier.id
                    ),
                });
            }
        }
    }

    let mut seen = BTreeSet::new();
    violations.retain(|violation| {
        seen.insert(format!(
            "{}|{}|{}",
            violation.step_id, violation.previous_step_id, violation.reason
        ))
    });
    violations
}

/// True when the final persistence outcomes were recorded in
/// save -> reload -> dump -> compare order.
#[must_use]
pub fn persistence_order_holds(record: &RunRecord, definition: &ChecklistDefinition) -> bool {
    persistence_order_violations(record, definition).is_empty()
}

fn recorded_before(candidate: &str, reference: &str) -> bool {
    if candidate.is_empty() || reference.is_empty() {
        return false;
    }
    candidate < reference
}

fn persistence_action_order(
    record: &RunRecord,
    definition: &ChecklistDefinition,
    step: &ChecklistStep,
    at: &str,
) -> Result<(), CompletionError> {
    if !step.phase.is_persistence() {
        return Ok(());
    }
    let rank = phase_rank(step.phase);
    let mut missing_previous = Vec::new();
    for earlier in definition
        .steps
        .iter()
        .filter(|candidate| candidate.phase.is_persistence() && phase_rank(candidate.phase) < rank)
    {
        match record.step(&earlier.id) {
            Some(run_step) if run_step.status.is_terminal_step() => {
                if let Some(previous_at) = run_step.terminal_recorded_at()
                    && recorded_before(at, previous_at)
                {
                    missing_previous
                        .push(format!("{} (recorded after {})", earlier.id, previous_at));
                }
            }
            _ => missing_previous.push(earlier.id.clone()),
        }
    }
    if missing_previous.is_empty() {
        Ok(())
    } else {
        Err(CompletionError::PersistenceOrder {
            step_id: step.id.clone(),
            missing_previous,
        })
    }
}

impl StepRun {
    /// Calculates this step's evidence readiness from its checklist policy.
    #[must_use]
    pub fn readiness(&self, step: &ChecklistStep) -> StepReadiness {
        step_readiness_impl(step, self)
    }

    /// The time at which the current terminal status was recorded, when the
    /// status change has revision history.
    #[must_use]
    pub fn terminal_recorded_at(&self) -> Option<&str> {
        if !self.status.is_terminal_step() {
            return None;
        }
        let status = self.status.as_str();
        self.revisions.iter().rev().find_map(|revision| {
            (revision.new.as_str() == Some(status)).then_some(revision.at.as_str())
        })
    }

    /// Reopens a completed step as an edit, retaining the prior status in
    /// `status_revisions`. Returns true when the status changed.
    ///
    /// A `not-covered` outcome is a terminal gap rather than a completed
    /// step; changing its reason does not reopen it.
    pub fn reopen_on_edit(&mut self, at: impl Into<String>, reason: Option<String>) -> bool {
        if !matches!(
            self.status,
            CompletionStatus::Complete | CompletionStatus::CompleteWithGaps
        ) {
            return false;
        }
        let previous = Value::String(self.status.as_str().to_owned());
        let new = Value::String(CompletionStatus::InProgress.as_str().to_owned());
        self.status_revisions
            .push(Revision::new(at, previous, new).with_optional_reason(reason));
        self.status = CompletionStatus::InProgress;
        true
    }

    /// Alias for [`Self::reopen_on_edit`].
    pub fn reopen_if_completed(&mut self, at: impl Into<String>, reason: Option<String>) -> bool {
        self.reopen_on_edit(at, reason)
    }

    /// True when the current terminal status carries its required reason.
    #[must_use]
    pub fn has_completion_reason(&self) -> bool {
        match self.status {
            CompletionStatus::NotCovered => self
                .not_covered_reason
                .as_deref()
                .is_some_and(|reason| !reason.trim().is_empty()),
            CompletionStatus::CompleteWithGaps => self
                .revisions
                .iter()
                .rev()
                .find(|revision| revision.new.as_str() == Some("complete-with-gaps"))
                .and_then(|revision| revision.reason.as_deref())
                .is_some_and(|reason| !reason.trim().is_empty()),
            _ => true,
        }
    }

    /// Marks the step `complete` after an explicit user action.
    ///
    /// Plain completion is refused while a required gap remains; the caller
    /// must either supply the evidence or use [`Self::complete_with_gaps`].
    ///
    /// # Errors
    ///
    /// Returns [`CompletionError::GapsRemain`] when required evidence is
    /// missing or an unresolved anomaly remains.
    pub fn complete(
        &mut self,
        step: &ChecklistStep,
        at: impl Into<String>,
        reason: Option<String>,
    ) -> Result<CompletionStatus, CompletionError> {
        self.complete_as(step, at, CompletionStatus::Complete, reason)
    }

    /// Marks the step `complete-with-gaps` with an explicit reason.
    ///
    /// # Errors
    ///
    /// Returns [`CompletionError::GapReasonRequired`] when `reason` is empty,
    /// or [`CompletionError::NoGapsForCompletedWithGaps`] when the step is
    /// actually ready for plain completion.
    pub fn complete_with_gaps(
        &mut self,
        step: &ChecklistStep,
        at: impl Into<String>,
        reason: Option<String>,
    ) -> Result<CompletionStatus, CompletionError> {
        self.complete_as(step, at, CompletionStatus::CompleteWithGaps, reason)
    }

    /// Explicit user completion action for `complete`, `complete-with-gaps`,
    /// or `not-covered`.
    ///
    /// # Errors
    ///
    /// Returns [`CompletionError`] when the requested status is not a valid
    /// step outcome, the evidence does not permit it, a required gap reason is
    /// missing, or the step does not allow a not-covered outcome.
    pub fn complete_as(
        &mut self,
        step: &ChecklistStep,
        at: impl Into<String>,
        status: CompletionStatus,
        reason: Option<String>,
    ) -> Result<CompletionStatus, CompletionError> {
        let at = at.into();
        match status {
            CompletionStatus::Complete => {
                let mut candidate = self.clone();
                candidate.resolve_not_covered_gaps(&at, reason.as_deref());
                let readiness = step_readiness_impl(step, &candidate);
                if !readiness.ready {
                    let gaps = readiness
                        .gaps
                        .into_iter()
                        .filter(|gap| gap.required)
                        .collect();
                    return Err(CompletionError::GapsRemain { gaps });
                }
                self.resolve_not_covered_gaps(&at, reason.as_deref());
                self.set_status(at, CompletionStatus::Complete, reason);
            }
            CompletionStatus::CompleteWithGaps => {
                let readiness = step_readiness_impl(step, self);
                if readiness.ready {
                    return Err(CompletionError::NoGapsForCompletedWithGaps {
                        step_id: Some(step.id.clone()),
                    });
                }
                if reason.as_deref().is_none_or(|text| text.trim().is_empty()) {
                    return Err(CompletionError::GapReasonRequired {
                        step_id: Some(step.id.clone()),
                    });
                }
                self.set_status(at, CompletionStatus::CompleteWithGaps, reason);
            }
            CompletionStatus::NotCovered => {
                self.mark_not_covered(step, at, reason)?;
            }
            _ => {
                return Err(CompletionError::InvalidStepStatus { status });
            }
        }
        Ok(self.status)
    }

    /// Records an explicit not-covered outcome and its mandatory reason.
    ///
    /// The outcome remains a gap even when the reason is present.
    ///
    /// # Errors
    ///
    /// Returns [`CompletionError::NotCoveredNotAllowed`] when the checklist
    /// does not permit the outcome, or
    /// [`CompletionError::NotCoveredReasonRequired`] when `reason` is empty.
    pub fn mark_not_covered(
        &mut self,
        step: &ChecklistStep,
        at: impl Into<String>,
        reason: Option<String>,
    ) -> Result<CompletionStatus, CompletionError> {
        if !step.allow_not_covered {
            return Err(CompletionError::NotCoveredNotAllowed {
                step_id: step.id.clone(),
            });
        }
        let Some(reason) = reason.filter(|text| !text.trim().is_empty()) else {
            return Err(CompletionError::NotCoveredReasonRequired {
                step_id: step.id.clone(),
            });
        };
        let at = at.into();
        self.set_not_covered_reason(
            at.clone(),
            Some(reason.clone()),
            Some("not-covered outcome".to_owned()),
        );

        if let Some(gap) = self
            .gaps
            .iter_mut()
            .find(|gap| gap.kind == GapKind::NotCovered && !gap.resolved)
        {
            if gap.note.as_deref() != Some(reason.as_str()) {
                let previous = gap.note.clone().map_or(Value::Null, Value::String);
                gap.revisions.push(Revision::new(
                    at.clone(),
                    previous,
                    Value::String(reason.clone()),
                ));
                gap.note = Some(reason.clone());
            }
        } else {
            let id = next_evidence_id(GAP_ID_PREFIX, self.gaps.iter().map(|gap| gap.id.as_str()));
            let mut gap = Gap::new(
                id,
                GapKind::NotCovered,
                "a covered observation, or a not-covered outcome with a reason".to_owned(),
            );
            gap.note = Some(reason.clone());
            self.gaps.push(gap);
        }

        self.set_status(at, CompletionStatus::NotCovered, Some(reason));
        Ok(self.status)
    }

    fn resolve_not_covered_gaps(&mut self, at: &str, reason: Option<&str>) {
        for gap in &mut self.gaps {
            if gap.kind == GapKind::NotCovered && !gap.resolved {
                gap.resolved = true;
                let mut revision = Revision::new(at, Value::Bool(false), Value::Bool(true));
                if let Some(reason) = reason {
                    revision = revision.with_reason(reason.to_owned());
                }
                gap.revisions.push(revision);
            }
        }
    }
}

impl RunRecord {
    /// Calculates per-step and run readiness from the checklist policy.
    #[must_use]
    pub fn readiness(&self, definition: &ChecklistDefinition) -> RunReadiness {
        run_readiness_impl(definition, self)
    }

    /// Returns the consolidated gap summary.
    #[must_use]
    pub fn gap_summary(&self, definition: &ChecklistDefinition) -> GapSummary {
        run_readiness_impl(definition, self).gap_summary()
    }

    /// Returns the run's current completion offering.
    #[must_use]
    pub fn completion_offer(&self, definition: &ChecklistDefinition) -> CompletionOffer {
        completion_offer(self, definition)
    }

    /// True when the final persistence phases were recorded in order.
    #[must_use]
    pub fn persistence_order_holds(&self, definition: &ChecklistDefinition) -> bool {
        persistence_order_holds(self, definition)
    }

    /// Returns every persistence-order deviation.
    #[must_use]
    pub fn persistence_order_violations(
        &self,
        definition: &ChecklistDefinition,
    ) -> Vec<PersistenceOrderViolation> {
        persistence_order_violations(self, definition)
    }

    /// Records persistence-order deviations as anomalies on the affected
    /// steps. Returns the number of new anomalies.
    pub fn record_persistence_order_anomalies(
        &mut self,
        definition: &ChecklistDefinition,
        at: impl Into<String>,
    ) -> usize {
        let at = at.into();
        let violations = persistence_order_violations(self, definition);
        let mut added = 0;
        for violation in violations {
            let description = format!("persistence order deviation: {}", violation.reason);
            let already_recorded = self.step(&violation.step_id).is_some_and(|step| {
                step.anomalies
                    .iter()
                    .any(|anomaly| anomaly.description == description && !anomaly.resolved)
            });
            if already_recorded {
                continue;
            }
            let id = next_evidence_id(
                ANOMALY_ID_PREFIX,
                self.step(&violation.step_id)
                    .into_iter()
                    .flat_map(|step| step.anomalies.iter().map(|anomaly| anomaly.id.as_str())),
            );
            self.ensure_step(&violation.step_id)
                .add_anomaly(Anomaly::new(
                    id,
                    at.clone(),
                    description,
                    "the final save -> reload -> dump -> compare sequence is not in order"
                        .to_owned(),
                ));
            added += 1;
        }
        added
    }

    /// Explicit user completion action for one step.
    ///
    /// This is the only API that applies the persistence phase order across
    /// steps. Navigation, focus, and log activity never call it.
    ///
    /// # Errors
    ///
    /// Returns [`CompletionError`] when the step is unknown, the status is not
    /// a step outcome, evidence does not permit the requested outcome, a gap
    /// reason is required, or a later persistence phase precedes an earlier
    /// one.
    pub fn complete_step(
        &mut self,
        definition: &ChecklistDefinition,
        step_id: &str,
        at: impl Into<String>,
        status: CompletionStatus,
        reason: Option<String>,
    ) -> Result<CompletionStatus, CompletionError> {
        let at = at.into();
        let step_definition = definition
            .steps
            .iter()
            .find(|step| step.id == step_id)
            .ok_or_else(|| CompletionError::StepNotFound {
                step_id: step_id.to_owned(),
            })?;
        if self.step(step_id).is_none() {
            return Err(CompletionError::StepNotFound {
                step_id: step_id.to_owned(),
            });
        }
        if status.is_terminal_step()
            && let Err(error) = persistence_action_order(self, definition, step_definition, &at)
        {
            if let CompletionError::PersistenceOrder {
                missing_previous, ..
            } = &error
            {
                let description = format!(
                    "persistence order deviation: `{step_id}` recorded before {}",
                    missing_previous.join(", ")
                );
                let already_recorded = self.step(step_id).is_some_and(|step| {
                    step.anomalies
                        .iter()
                        .any(|anomaly| anomaly.description == description && !anomaly.resolved)
                });
                if !already_recorded {
                    let id = next_evidence_id(
                        ANOMALY_ID_PREFIX,
                        self.step(step_id).into_iter().flat_map(|step| {
                            step.anomalies.iter().map(|anomaly| anomaly.id.as_str())
                        }),
                    );
                    self.ensure_step(step_id).add_anomaly(Anomaly::new(
                        id,
                        at.clone(),
                        description,
                        "the final save -> reload -> dump -> compare sequence is not in order"
                            .to_owned(),
                    ));
                }
            }
            return Err(error);
        }

        let result = self
            .step_mut(step_id)
            .ok_or_else(|| CompletionError::StepNotFound {
                step_id: step_id.to_owned(),
            })?
            .complete_as(step_definition, at.clone(), status, reason.clone());
        if result.is_ok() {
            self.reopen_on_edit(at, reason);
        }
        result
    }

    /// Marks a step `complete` after an explicit user action.
    ///
    /// # Errors
    ///
    /// See [`Self::complete_step`].
    pub fn complete_step_completed(
        &mut self,
        definition: &ChecklistDefinition,
        step_id: &str,
        at: impl Into<String>,
        reason: Option<String>,
    ) -> Result<CompletionStatus, CompletionError> {
        self.complete_step(definition, step_id, at, CompletionStatus::Complete, reason)
    }

    /// Marks a step `complete-with-gaps` with an explicit reason.
    ///
    /// # Errors
    ///
    /// See [`Self::complete_step`].
    pub fn complete_step_with_gaps(
        &mut self,
        definition: &ChecklistDefinition,
        step_id: &str,
        at: impl Into<String>,
        reason: Option<String>,
    ) -> Result<CompletionStatus, CompletionError> {
        self.complete_step(
            definition,
            step_id,
            at,
            CompletionStatus::CompleteWithGaps,
            reason,
        )
    }

    /// Records a not-covered outcome for a step.
    ///
    /// # Errors
    ///
    /// See [`Self::complete_step`].
    pub fn mark_step_not_covered(
        &mut self,
        definition: &ChecklistDefinition,
        step_id: &str,
        at: impl Into<String>,
        reason: Option<String>,
    ) -> Result<CompletionStatus, CompletionError> {
        self.complete_step(
            definition,
            step_id,
            at,
            CompletionStatus::NotCovered,
            reason,
        )
    }

    /// Records a screenshot failure against a step without creating an
    /// `Evidence_Item`.
    ///
    /// # Errors
    ///
    /// Returns [`CompletionError::StepNotFound`] when the step is absent.
    pub fn record_screenshot_failure(
        &mut self,
        step_id: &str,
        failure: ScreenshotFailure,
    ) -> Result<(), CompletionError> {
        let step = self
            .step_mut(step_id)
            .ok_or_else(|| CompletionError::StepNotFound {
                step_id: step_id.to_owned(),
            })?;
        step.add_screenshot_failure(failure);
        Ok(())
    }

    /// Explicit run completion action.
    ///
    /// `completed` is offered only when every step is terminal and no required
    /// gap remains. `completed-with-gaps` is offered only when a required gap
    /// remains and the caller supplies a non-empty reason.
    ///
    /// # Errors
    ///
    /// Returns [`CompletionError`] when a step is not terminal, the requested
    /// status is not a run outcome, a required gap blocks `completed`, the
    /// gap reason is empty, or a not-covered step lacks its reason.
    pub fn complete_run(
        &mut self,
        definition: &ChecklistDefinition,
        at: impl Into<String>,
        status: CompletionStatus,
        reason: Option<String>,
    ) -> Result<CompletionStatus, CompletionError> {
        if !matches!(
            status,
            CompletionStatus::Completed | CompletionStatus::CompletedWithGaps
        ) {
            return Err(CompletionError::InvalidRunStatus { status });
        }
        let readiness = run_readiness_impl(definition, self);
        if !readiness.all_steps_terminal {
            return Err(CompletionError::StepsNotTerminal {
                step_ids: readiness.incomplete_steps,
            });
        }
        for step in &definition.steps {
            if let Some(run_step) = self.step(&step.id)
                && run_step.status == CompletionStatus::NotCovered
                && run_step
                    .not_covered_reason
                    .as_deref()
                    .is_none_or(|text| text.trim().is_empty())
            {
                return Err(CompletionError::NotCoveredReasonRequired {
                    step_id: step.id.clone(),
                });
            }
        }

        match status {
            CompletionStatus::Completed => {
                if !readiness.ready || !readiness.persistence_order_valid {
                    let gaps = readiness
                        .gaps
                        .into_iter()
                        .filter(|gap| gap.required)
                        .collect();
                    return Err(CompletionError::GapsRemain { gaps });
                }
                self.set_completion(at, CompletionStatus::Completed, reason);
            }
            CompletionStatus::CompletedWithGaps => {
                if readiness.ready && readiness.persistence_order_valid {
                    return Err(CompletionError::NoGapsForCompletedWithGaps { step_id: None });
                }
                if reason.as_deref().is_none_or(|text| text.trim().is_empty()) {
                    return Err(CompletionError::GapReasonRequired { step_id: None });
                }
                self.set_completion(at, CompletionStatus::CompletedWithGaps, reason);
            }
            _ => unreachable!("run status checked above"),
        }
        Ok(self.completion)
    }

    /// Marks the run `completed` after an explicit user action.
    ///
    /// # Errors
    ///
    /// See [`Self::complete_run`].
    pub fn complete(
        &mut self,
        definition: &ChecklistDefinition,
        at: impl Into<String>,
        reason: Option<String>,
    ) -> Result<CompletionStatus, CompletionError> {
        self.complete_run(definition, at, CompletionStatus::Completed, reason)
    }

    /// Marks the run `completed-with-gaps` with an explicit reason.
    ///
    /// # Errors
    ///
    /// See [`Self::complete_run`].
    pub fn complete_with_gaps(
        &mut self,
        definition: &ChecklistDefinition,
        at: impl Into<String>,
        reason: Option<String>,
    ) -> Result<CompletionStatus, CompletionError> {
        self.complete_run(definition, at, CompletionStatus::CompletedWithGaps, reason)
    }

    /// Reopens a completed run as an edit, retaining the prior status in
    /// `completion_revisions`. Returns true when the status changed.
    pub fn reopen_on_edit(&mut self, at: impl Into<String>, reason: Option<String>) -> bool {
        if !self.completion.is_terminal_run() {
            return false;
        }
        self.set_completion(at, CompletionStatus::Reopened, reason);
        true
    }

    /// Alias for [`Self::reopen_on_edit`].
    pub fn reopen_if_completed(&mut self, at: impl Into<String>, reason: Option<String>) -> bool {
        self.reopen_on_edit(at, reason)
    }

    /// Applies an edit to a step, reopening both the step and the run when
    /// they were completed.
    ///
    /// # Errors
    ///
    /// Returns [`CompletionError::StepNotFound`] when the step is absent.
    pub fn edit_step_at<R>(
        &mut self,
        step_id: &str,
        at: impl Into<String>,
        reason: Option<String>,
        edit: impl FnOnce(&mut StepRun) -> R,
    ) -> Result<R, CompletionError> {
        let at = at.into();
        let step = self
            .step_mut(step_id)
            .ok_or_else(|| CompletionError::StepNotFound {
                step_id: step_id.to_owned(),
            })?;
        step.reopen_on_edit(at.clone(), reason.clone());
        let result = edit(step);
        self.reopen_on_edit(at, reason);
        Ok(result)
    }
}

/// The four pure stages of an atomic `Run_Record` replacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WriteStage {
    /// Serialize the complete new record.
    Serialize,
    /// Write `run-record.json.tmp`.
    Write,
    /// Flush and `sync_all` the temp file.
    Flush,
    /// Atomically replace `run-record.json`.
    Replace,
}

impl WriteStage {
    /// Every stage, in execution order.
    pub const ALL: [Self; 4] = [Self::Serialize, Self::Write, Self::Flush, Self::Replace];

    /// The design's stage label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Serialize => "serialize",
            Self::Write => "write",
            Self::Flush => "flush",
            Self::Replace => "replace",
        }
    }

    /// The next stage, or `None` after a successful replace.
    #[must_use]
    pub const fn next(self) -> Option<Self> {
        match self {
            Self::Serialize => Some(Self::Write),
            Self::Write => Some(Self::Flush),
            Self::Flush => Some(Self::Replace),
            Self::Replace => None,
        }
    }
}

/// Alias matching the design's atomic-write wording.
pub type AtomicWriteStage = WriteStage;

/// Whether the user-visible latest change is durable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SaveStatus {
    /// The complete new record is current.
    Saved,
    /// The old record is still current; the in-memory new value must be retried.
    Unsaved,
}

impl SaveStatus {
    /// The status label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Saved => "saved",
            Self::Unsaved => "unsaved",
        }
    }
}

/// Which complete value is current after a transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CurrentRecordSource {
    /// The complete previous record (or absence when there was none).
    Old,
    /// The complete new record.
    New,
}

/// The state of the atomic temp file after a transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TempFileState {
    /// Serialization failed before a temp file was created.
    Absent,
    /// The temp write failed and may contain partial bytes.
    Partial,
    /// A complete temp file remains as interrupted evidence.
    Complete,
    /// A successful replace removed the temp file.
    Removed,
}

impl TempFileState {
    /// True when a `.tmp` file must be preserved for recovery.
    #[must_use]
    pub const fn is_preserved(self) -> bool {
        matches!(self, Self::Partial | Self::Complete)
    }
}

/// A pure atomic-write attempt: an old complete record, a new complete record,
/// and an optional injected failure stage.
#[derive(Debug, Clone, PartialEq)]
pub struct WriteTransaction {
    old: Option<RunRecord>,
    new: RunRecord,
    fail_at: Option<WriteStage>,
}

impl WriteTransaction {
    /// Creates a transaction that will succeed unless a failure is injected.
    #[must_use]
    pub fn new(old: impl Into<Option<RunRecord>>, new: RunRecord) -> Self {
        Self {
            old: old.into(),
            new,
            fail_at: None,
        }
    }

    /// Injects a failure at `stage`.
    #[must_use]
    pub const fn fail_at(mut self, stage: WriteStage) -> Self {
        self.fail_at = Some(stage);
        self
    }

    /// Alias for [`Self::fail_at`].
    #[must_use]
    pub const fn failing_at(self, stage: WriteStage) -> Self {
        self.fail_at(stage)
    }

    /// Runs the pure stage model and returns the old/new outcome.
    #[must_use]
    pub fn commit(&self) -> WriteOutcome {
        let (current_source, save_status, temp_file) = match self.fail_at {
            None => (
                CurrentRecordSource::New,
                SaveStatus::Saved,
                TempFileState::Removed,
            ),
            Some(WriteStage::Serialize) => (
                CurrentRecordSource::Old,
                SaveStatus::Unsaved,
                TempFileState::Absent,
            ),
            Some(WriteStage::Write) => (
                CurrentRecordSource::Old,
                SaveStatus::Unsaved,
                TempFileState::Partial,
            ),
            Some(WriteStage::Flush | WriteStage::Replace) => (
                CurrentRecordSource::Old,
                SaveStatus::Unsaved,
                TempFileState::Complete,
            ),
        };
        WriteOutcome {
            old: self.old.clone(),
            new: self.new.clone(),
            current_source,
            save_status,
            failed_stage: self.fail_at,
            temp_file,
        }
    }

    /// Alias for [`Self::commit`].
    #[must_use]
    pub fn outcome(&self) -> WriteOutcome {
        self.commit()
    }

    /// Simulates a transaction without constructing the builder explicitly.
    #[must_use]
    pub fn simulate(
        old: impl Into<Option<RunRecord>>,
        new: RunRecord,
        fail_at: Option<WriteStage>,
    ) -> WriteOutcome {
        let mut transaction = Self::new(old, new);
        if let Some(stage) = fail_at {
            transaction = transaction.fail_at(stage);
        }
        transaction.commit()
    }
}

/// The old/new result of a pure atomic write.
#[derive(Debug, Clone, PartialEq)]
pub struct WriteOutcome {
    /// The complete previous record, if any.
    pub old: Option<RunRecord>,
    /// The complete new record (also the in-memory value on failure).
    pub new: RunRecord,
    /// Which value is current.
    pub current_source: CurrentRecordSource,
    /// Whether the new value is durable.
    pub save_status: SaveStatus,
    /// Injected failure stage, if any.
    pub failed_stage: Option<WriteStage>,
    /// Temp-file state after the attempt.
    pub temp_file: TempFileState,
}

impl WriteOutcome {
    /// The complete record currently on disk.
    #[must_use]
    pub const fn current_record(&self) -> Option<&RunRecord> {
        match self.current_source {
            CurrentRecordSource::Old => self.old.as_ref(),
            CurrentRecordSource::New => Some(&self.new),
        }
    }

    /// Alias for [`Self::current_record`].
    #[must_use]
    pub const fn current(&self) -> Option<&RunRecord> {
        self.current_record()
    }

    /// The in-memory value to retry when the save is unsaved.
    #[must_use]
    pub const fn in_memory(&self) -> &RunRecord {
        &self.new
    }

    /// True when the complete new record is durable.
    #[must_use]
    pub const fn is_saved(&self) -> bool {
        matches!(self.save_status, SaveStatus::Saved)
    }

    /// True when the latest change is not durable.
    #[must_use]
    pub const fn is_unsaved(&self) -> bool {
        matches!(self.save_status, SaveStatus::Unsaved)
    }

    /// True when an interrupted temp file must be preserved.
    #[must_use]
    pub const fn temp_preserved(&self) -> bool {
        self.temp_file.is_preserved()
    }

    /// True when the current record is the complete old value.
    #[must_use]
    pub const fn kept_old(&self) -> bool {
        matches!(self.current_source, CurrentRecordSource::Old)
    }

    /// True when the current record is the complete new value.
    #[must_use]
    pub const fn replaced_with_new(&self) -> bool {
        matches!(self.current_source, CurrentRecordSource::New)
    }
}

/// What kind of damaged artifact a recovery preserves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PreservedFileKind {
    /// A malformed or partially written current `run-record.json`.
    MalformedRecord,
    /// A leftover `run-record.json.tmp` from an interrupted write.
    InterruptedTemp,
}

impl PreservedFileKind {
    /// The artifact label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MalformedRecord => "malformed-record",
            Self::InterruptedTemp => "interrupted-temp",
        }
    }
}

/// A damaged file preserved before any recovery write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreservedFile {
    /// Why the file is preserved.
    pub kind: PreservedFileKind,
    /// Original `Session_Directory`-relative path.
    pub original_path: String,
    /// Preserved `Session_Directory`-relative path. It may equal the original
    /// path when the app leaves the damaged file in place.
    pub preserved_path: String,
}

impl PreservedFile {
    /// Creates a preserved-file record.
    #[must_use]
    pub fn new(
        kind: PreservedFileKind,
        original_path: impl Into<String>,
        preserved_path: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            original_path: original_path.into(),
            preserved_path: preserved_path.into(),
        }
    }
}

/// A recoverable line range reported before confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoverableRange {
    /// First 1-based recoverable line.
    pub start_line: usize,
    /// Last 1-based recoverable line, inclusive.
    pub end_line: usize,
    /// Human-readable explanation.
    pub reason: String,
}

impl RecoverableRange {
    /// Creates an inclusive recoverable line range.
    #[must_use]
    pub fn new(start_line: usize, end_line: usize, reason: impl Into<String>) -> Self {
        Self {
            start_line,
            end_line: end_line.max(start_line),
            reason: reason.into(),
        }
    }
}

/// Confirmation state for recovery writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecoveryConfirmation {
    /// No damaged file was found.
    NotRequired,
    /// A recovery record must not be written yet.
    Required,
    /// The user explicitly authorized a recovery record.
    Confirmed,
    /// The user declined; existing damaged files remain preserved and no
    /// recovery record is written.
    Declined,
}

/// Error returned when a recovery record is requested without confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryError {
    /// No malformed current file or leftover temp file needs recovery.
    NoRecoveryNeeded,
    /// The user has not confirmed the recovery write.
    ConfirmationRequired,
    /// The user declined the recovery write.
    Declined,
}

impl fmt::Display for RecoveryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRecoveryNeeded => formatter.write_str("no `Run_Record` recovery is needed"),
            Self::ConfirmationRequired => {
                formatter.write_str("user confirmation is required before a recovery record")
            }
            Self::Declined => formatter.write_str("the user declined the recovery record"),
        }
    }
}

impl std::error::Error for RecoveryError {}

/// A pure recovery plan for malformed current records and leftover temp files.
///
/// The plan never deletes a damaged artifact. A recovery record is authorized
/// only after [`Self::confirm`] and only when at least one artifact was
/// preserved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryPlan {
    /// Damaged files to preserve before any write.
    pub preserved_files: Vec<PreservedFile>,
    /// Recoverable range reported to the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recoverable_range: Option<RecoverableRange>,
    /// Confirmation state.
    pub confirmation: RecoveryConfirmation,
}

impl RecoveryPlan {
    /// A plan with no damaged artifacts.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            preserved_files: Vec::new(),
            recoverable_range: None,
            confirmation: RecoveryConfirmation::NotRequired,
        }
    }

    /// Creates a plan requiring confirmation when any artifact is preserved.
    #[must_use]
    pub fn new(
        preserved_files: Vec<PreservedFile>,
        recoverable_range: Option<RecoverableRange>,
    ) -> Self {
        let confirmation = if preserved_files.is_empty() {
            RecoveryConfirmation::NotRequired
        } else {
            RecoveryConfirmation::Required
        };
        Self {
            preserved_files,
            recoverable_range,
            confirmation,
        }
    }

    /// Preserves a malformed current record and reports its recoverable range.
    #[must_use]
    pub fn for_malformed(
        original_path: impl Into<String>,
        preserved_path: impl Into<String>,
        recoverable_range: Option<RecoverableRange>,
    ) -> Self {
        Self::new(
            vec![PreservedFile::new(
                PreservedFileKind::MalformedRecord,
                original_path,
                preserved_path,
            )],
            recoverable_range,
        )
    }

    /// Adds a leftover temp file as interrupted evidence.
    #[must_use]
    pub fn preserving_temp(
        mut self,
        original_path: impl Into<String>,
        preserved_path: impl Into<String>,
    ) -> Self {
        if self.preserved_files.is_empty() {
            self.confirmation = RecoveryConfirmation::Required;
        }
        self.preserved_files.push(PreservedFile::new(
            PreservedFileKind::InterruptedTemp,
            original_path,
            preserved_path,
        ));
        self
    }

    /// Attaches a recoverable range.
    #[must_use]
    pub fn with_recoverable_range(mut self, range: RecoverableRange) -> Self {
        self.recoverable_range = Some(range);
        self
    }

    /// True when at least one damaged artifact exists.
    #[must_use]
    pub fn has_preserved_files(&self) -> bool {
        !self.preserved_files.is_empty()
    }

    /// True when a recovery record must wait for user confirmation.
    #[must_use]
    pub const fn requires_confirmation(&self) -> bool {
        matches!(self.confirmation, RecoveryConfirmation::Required)
    }

    /// Records explicit user confirmation.
    pub fn confirm(&mut self) {
        if self.has_preserved_files() {
            self.confirmation = RecoveryConfirmation::Confirmed;
        }
    }

    /// Records that the user declined the recovery write.
    pub fn decline(&mut self) {
        if self.has_preserved_files() {
            self.confirmation = RecoveryConfirmation::Declined;
        }
    }

    /// True only when a recovery record may be written.
    #[must_use]
    pub const fn can_create_recovery_record(&self) -> bool {
        matches!(self.confirmation, RecoveryConfirmation::Confirmed)
    }

    /// Authorizes a recovery record after confirmation.
    ///
    /// The damaged artifacts stay preserved; only the new recovery record is
    /// written by the store.
    pub fn authorize(&self, recovery_record: RunRecord) -> Result<RecoveryWrite, RecoveryError> {
        if self.preserved_files.is_empty() {
            return Err(RecoveryError::NoRecoveryNeeded);
        }
        match self.confirmation {
            RecoveryConfirmation::Required | RecoveryConfirmation::NotRequired => {
                Err(RecoveryError::ConfirmationRequired)
            }
            RecoveryConfirmation::Declined => Err(RecoveryError::Declined),
            RecoveryConfirmation::Confirmed => Ok(RecoveryWrite {
                record: recovery_record,
                preserved_files: self.preserved_files.clone(),
            }),
        }
    }

    /// Returns the preserved artifact of `kind`, when present.
    #[must_use]
    pub fn preserved(&self, kind: PreservedFileKind) -> Option<&PreservedFile> {
        self.preserved_files.iter().find(|file| file.kind == kind)
    }
}

/// An authorized recovery write. The store writes `record` and leaves every
/// `preserved_files` entry untouched.
#[derive(Debug, Clone, PartialEq)]
pub struct RecoveryWrite {
    /// The new recovery record.
    pub record: RunRecord,
    /// Damaged artifacts that must remain preserved.
    pub preserved_files: Vec<PreservedFile>,
}

// serde's `skip_serializing_if` passes the field by reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(value: &bool) -> bool {
    !*value
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::companion_checklist::CROSS_CHECK_OUTCOMES;

    fn definition_id() -> DefinitionId {
        DefinitionId {
            name: "inventory_layout".to_owned(),
            version: 1,
            schema: 1,
            sha256: "abc123".to_owned(),
        }
    }

    fn reference() -> ObservationReference {
        ObservationReference::new(
            "20261206T150000Z-3fa2",
            "inventory_snapshot",
            "inventory_layout",
            "observation",
        )
        .with_record(ObservationRecordRef::new(42, 43, "2026-12-06T15:02:03.456Z").with_id(3_u64))
        .with_marker(MarkerReference::new(40, 41, 4))
    }

    fn sample_record() -> RunRecord {
        let mut step = StepRun::new("stable-world-baseline");
        step.status = CompletionStatus::InProgress;
        step.set_field(
            "exosuit.columns",
            json!(10),
            Provenance::User,
            "2026-12-06T15:12:00Z",
            None,
        );
        step.set_field(
            "session.game-build",
            json!("187408"),
            Provenance::Metadata,
            "2026-12-06T15:12:00Z",
            None,
        );
        step.add_annotation(Annotation::new(
            "a-1".to_owned(),
            "Stable-world F6".to_owned(),
            reference(),
        ));
        let mut record = RunRecord::new(
            "20261206T151000.123Z-1234-0",
            "20261206T150000Z-3fa2",
            definition_id(),
            "inventory_layout",
            "0.1.0",
            "2026-12-06T15:10:00.123Z",
        );
        record.current_step = step.step_id.clone();
        record.steps.push(step);
        record.session_evidence.metadata.game_build = "187408".to_owned();
        record.session_evidence.metadata.nmspy = "187080.0".to_owned();
        record.session_evidence.metadata.pymhf = "0.2.5".to_owned();
        record.session_evidence.metadata.build_mismatch = true;
        record.session_evidence.metadata.backup_dir =
            Some("C:\\Users\\tester\\NMS-Save-Backups\\NMS-1".to_owned());
        record.session_evidence.header.session_id = "20261206T150000Z-3fa2".to_owned();
        record.session_evidence.header.started_at = "2026-12-06T15:00:00Z".to_owned();
        record
    }

    #[allow(clippy::too_many_lines)]
    fn schema_2_record() -> RunRecord {
        let mut record = sample_record();
        record.pipeline = Some(PipelineSummary {
            probe: "inventory_layout".to_owned(),
            steps: vec![
                PipelineStepSummary {
                    step: "check".to_owned(),
                    outcome: "passed".to_owned(),
                },
                PipelineStepSummary {
                    step: "real-run".to_owned(),
                    outcome: "passed".to_owned(),
                },
            ],
            confirmations: vec![
                PipelineConfirmation {
                    kind: "preflight".to_owned(),
                    at: "2026-12-06T15:05:00Z".to_owned(),
                    text: "NMS is closed and the Test_Save is identified.".to_owned(),
                    game_build: None,
                    nmspy: None,
                    allow_build_mismatch: false,
                },
                PipelineConfirmation {
                    kind: "build-mismatch".to_owned(),
                    at: "2026-12-06T15:06:00Z".to_owned(),
                    text: "Continue with layout_unverified records.".to_owned(),
                    game_build: Some("187408".to_owned()),
                    nmspy: Some("187080.0".to_owned()),
                    allow_build_mismatch: true,
                },
            ],
            record: Some(PipelineRecordReference {
                path: "pipeline/pipeline-record.json".to_owned(),
                sha256: "a".repeat(64),
            }),
        });
        record.game_launch = Some(GameLaunchRecord {
            args: vec![
                "run".to_owned(),
                "C:\\Repos\\ISS\\probes\\output\\session\\mods".to_owned(),
            ],
            path_prefix: "C:\\Repos\\ISS\\probes\\.venv\\Scripts".to_owned(),
            working_dir: "C:\\Repos\\ISS".to_owned(),
            process_id: 12345,
            started_at: "2026-12-06T15:11:00.000Z".to_owned(),
            ended_at: Some("2026-12-06T15:40:12.000Z".to_owned()),
            exit_code: Some(0),
            pymhf_logs: vec![PymhfLogFile {
                name: "pymhf.log".to_owned(),
                size: 10240,
                modified: "2026-12-06T15:40:11Z".to_owned(),
            }],
        });
        record.session_end = Some(SessionEnd {
            at: "2026-12-06T15:40:17Z".to_owned(),
            cause: SessionEndCause::ProcessExitIdle,
        });
        record.checker_results.push(CheckerResult {
            trigger: CheckerTrigger::SessionEnd,
            args: vec![
                "probe-check".to_owned(),
                "probes/output/20261206T150000Z-3fa2/session.jsonl".to_owned(),
                "--format".to_owned(),
                "json".to_owned(),
            ],
            started_at: "2026-12-06T15:40:20Z".to_owned(),
            ended_at: "2026-12-06T15:40:21Z".to_owned(),
            exit_code: 0,
            log_length: 83213,
            log_sha256: "b".repeat(64),
            report: Some(CheckerReport {
                valid: true,
                records: 412,
                errors: 0,
                anomalies: 0,
                layout_unverified: 3,
                skipped_hooks: 0,
                ..CheckerReport::default()
            }),
            raw_stdout_ref: "pipeline/checker-1.stdout.txt".to_owned(),
            raw_stderr_ref: "pipeline/checker-1.stderr.txt".to_owned(),
        });
        record.steps[0].annotations[0].provenance = RegistrationProvenance::AutoRegistered;
        record.steps[0].annotations[0].rule = Some("marker-slot".to_owned());
        record.pending_observations.push(PendingObservation::new(
            reference(),
            "no unique registration target",
            Some("capture-baseline".to_owned()),
            false,
        ));
        record.navigation_history.push(NavigationEntry::new(
            "2026-12-06T15:12:00Z",
            "stable-world-baseline",
        ));
        let mut screenshot = ScreenshotEvidence::new(
            "s-1".to_owned(),
            "companion/20261206T151000.123Z-1234-0/screenshots/s-1.png".to_owned(),
            "2026-12-06T15:13:00Z".to_owned(),
            2048,
            ScreenshotFormat::Png,
        );
        screenshot.screenshot_source = Some(ScreenshotSourceMeta {
            kind: ScreenshotSourceKind::Steam,
            folder: "C:\\Steam\\userdata\\1\\760\\remote\\275850\\screenshots".to_owned(),
            original_file_name: "screenshot.png".to_owned(),
            captured_at: "2026-12-06T15:12:58Z".to_owned(),
            suggested_step: Some("stable-world-baseline".to_owned()),
            suggested_prompt_id: Some("baseline-grid".to_owned()),
            suggested_reference: Some(reference()),
            user_changed_suggestion: false,
        });
        record.steps[0].screenshots.push(screenshot);
        record
    }

    #[test]
    fn run_record_round_trip_preserves_evidence_and_has_no_claims() {
        let record = sample_record();
        let json = record.to_json().expect("serializes");
        let parsed = RunRecord::parse(&json).expect("parses");
        assert_eq!(parsed, record);
        assert_eq!(parsed.session_log, "session.jsonl");
        assert_eq!(parsed.probe_check, ProbeCheckStatus::NotRun);
        assert_eq!(parsed.completion, CompletionStatus::InProgress);
        assert_eq!(parsed.steps[0].annotations[0].id, "a-1");
        assert_eq!(
            parsed.steps[0].fields["exosuit.columns"].provenance,
            Provenance::User
        );
        assert_eq!(
            parsed.steps[0].fields["session.game-build"].provenance,
            Provenance::Metadata
        );
        let value: Value = serde_json::from_str(&json).expect("valid JSON");
        assert!(find_forbidden_claim_key(&value).is_none());
        assert!(!json.contains("Confidence_Tag"));
        assert!(!json.contains("Fact_Entry"));
    }

    #[test]
    fn schema_2_record_round_trips_all_workbench_evidence() {
        let record = schema_2_record();
        assert_eq!(record.schema, RUN_RECORD_SCHEMA);
        let json = record.to_json().expect("schema-2 record serializes");
        let value: Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(value["schema"], json!(RUN_RECORD_SCHEMA));
        assert_eq!(
            value["pipeline"]["record"]["path"],
            "pipeline/pipeline-record.json"
        );
        assert_eq!(value["game_launch"]["process_id"], json!(12345));
        assert_eq!(value["session_end"]["cause"], "process-exit-idle");
        assert_eq!(value["checker_results"][0]["report"]["valid"], true);
        assert_eq!(
            value["steps"][0]["annotations"][0]["provenance"],
            "auto-registered"
        );
        assert_eq!(value["steps"][0]["annotations"][0]["rule"], "marker-slot");
        assert_eq!(
            value["steps"][0]["screenshots"][0]["screenshot_source"]["kind"],
            "steam"
        );
        assert_eq!(value["probe_check"], "not-run");
        assert!(find_forbidden_claim_key(&value).is_none());

        let parsed = RunRecord::parse(&json).expect("schema-2 record parses");
        assert_eq!(parsed, record);
        assert_eq!(
            open_run_record(&json).expect("opens"),
            RunRecordOpen::ReadWrite(record)
        );
    }

    #[test]
    fn schema_1_record_is_readable_and_requires_migration() {
        let mut record = sample_record();
        record.schema = 1;
        record.probe_check = ProbeCheckStatus::Failed;
        record.probe_check_revisions.push(Revision::new(
            "2026-12-06T15:20:00Z",
            "not-run",
            "failed",
        ));
        let json = record.to_json().expect("schema-1 record serializes");
        let parsed = RunRecord::parse(&json).expect("schema 1 remains readable");
        assert_eq!(parsed.schema, 1);
        assert_eq!(parsed.probe_check, ProbeCheckStatus::Failed);
        let opened = open_run_record(&json).expect("schema 1 opens");
        assert!(opened.requires_migration());
        assert!(!opened.is_read_only());
        assert!(matches!(opened, RunRecordOpen::MigrationRequired(_)));
    }

    #[test]
    fn schema_1_migration_preserves_bytes_and_legacy_probe_check() {
        let mut record = sample_record();
        record.schema = 1;
        record.probe_check = ProbeCheckStatus::Failed;
        record.probe_check_revisions.push(Revision::new(
            "2026-12-06T15:20:00Z",
            "not-run",
            "failed",
        ));
        let original = serde_json::to_vec(&record).expect("schema-1 bytes");
        let migration = migrate_from_schema_1(record, &original).expect("schema-1 record migrates");
        assert_eq!(migration.copy_file_name, RUN_RECORD_SCHEMA_1_FILE);
        assert_eq!(migration.copy_bytes, original);
        assert_eq!(
            migration.copy_sha256,
            crate::companion_checklist::sha256_hex(&original)
        );
        let migrated = migration.record;
        assert_eq!(migrated.schema, RUN_RECORD_SCHEMA);
        let legacy = migrated
            .legacy_probe_check
            .as_ref()
            .expect("legacy status is retained");
        assert_eq!(legacy.status, ProbeCheckStatus::Failed);
        assert_eq!(legacy.revisions.len(), 1);
        assert_eq!(migrated.checker_results, Vec::new());
        assert_eq!(migrated.probe_check, ProbeCheckStatus::NotRun);
        let note = migrated.migration.as_ref().expect("migration note");
        assert_eq!(note.from_schema, 1);
        assert_eq!(note.to_schema, RUN_RECORD_SCHEMA);
        assert_eq!(note.copy_file, RUN_RECORD_SCHEMA_1_FILE);
        assert_eq!(note.copy_sha256, migration.copy_sha256);
        let json = migrated.to_json().expect("migrated record serializes");
        assert_eq!(
            RunRecord::parse(&json).expect("migrated record parses"),
            migrated
        );

        let error = migrate_from_schema_1(migrated, b"{}").expect_err("schema 2 is not schema 1");
        assert_eq!(
            error,
            RunRecordError::UnsupportedSchema {
                found: RUN_RECORD_SCHEMA,
                expected: 1
            }
        );
    }

    #[test]
    fn unknown_schema_opens_read_only_and_preserves_the_json() {
        let json = r#"{"schema":3,"run_id":"run-1","session_id":"session-1","future":{"x":1}}"#;
        let opened = open_run_record(json).expect("unknown schema opens read-only");
        assert!(opened.is_read_only());
        assert_eq!(opened.schema(), 3);
        match &opened {
            RunRecordOpen::ReadOnly(record) => {
                assert_eq!(record.schema, 3);
                assert_eq!(record.raw_json, json);
                assert_eq!(record.run_id(), Some("run-1"));
                assert_eq!(record.session_id(), Some("session-1"));
            }
            other => panic!("expected read-only unknown schema, got {other:?}"),
        }
        assert_eq!(
            RunRecord::parse(json).expect_err("unknown schema is not writable"),
            RunRecordError::UnsupportedSchema {
                found: 3,
                expected: RUN_RECORD_SCHEMA
            }
        );
    }

    #[test]
    fn run_record_rejects_unsupported_schema_and_forbidden_claims() {
        let mut value = serde_json::to_value(sample_record()).expect("serializes");
        value["schema"] = json!(3);
        let error = RunRecord::from_json_value(value).expect_err("schema must fail");
        assert_eq!(
            error,
            RunRecordError::UnsupportedSchema {
                found: 3,
                expected: RUN_RECORD_SCHEMA
            }
        );

        let mut value = serde_json::to_value(sample_record()).expect("serializes");
        value["fact_entry"] = json!({"claim": "confirmed"});
        let error = RunRecord::from_json_value(value).expect_err("claim must fail");
        assert_eq!(
            error,
            RunRecordError::ForbiddenClaim {
                key: "fact_entry".to_owned()
            }
        );

        let mut value = serde_json::to_value(sample_record()).expect("serializes");
        value["steps"][0]["confidence_tag"] = json!("Confirmed");
        let error = RunRecord::from_json_value(value).expect_err("nested claim must fail");
        assert_eq!(
            error,
            RunRecordError::ForbiddenClaim {
                key: "confidence_tag".to_owned()
            }
        );
    }

    #[test]
    fn stable_evidence_ids_are_unique_and_references_deduplicate() {
        let mut record = sample_record();
        let mut second = record.steps[0].annotations[0].clone();
        second.id = next_evidence_id(
            ANNOTATION_ID_PREFIX,
            record.steps[0]
                .annotations
                .iter()
                .map(|annotation| annotation.id.as_str()),
        );
        assert_eq!(second.id, "a-2");
        second.label = "Corrected".to_owned();
        record.steps[0].add_annotation(second);
        assert!(!record.has_duplicate_evidence_ids());
        assert_eq!(record.evidence_items().len(), 4);

        let keys = record.steps[0].annotations[0].reference.evidence_keys();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].session_id.as_deref(), Some("20261206T150000Z-3fa2"));
        assert_eq!(keys[0].selector, "inventory_snapshot");
        assert_eq!(keys[0].seq, 42);
        assert_eq!(keys[0].stable_id.as_deref(), Some("3"));
    }

    #[test]
    fn revisions_keep_current_values_separate_from_history() {
        let mut step = sample_record().steps.remove(0);
        step.set_field(
            "exosuit.columns",
            json!(12),
            Provenance::User,
            "2026-12-06T15:20:00Z",
            Some("recount".to_owned()),
        );
        let field = &step.fields["exosuit.columns"];
        assert_eq!(field.value, json!(12));
        assert_eq!(field.revisions.len(), 1);
        assert_eq!(field.revisions[0].previous, json!(10));
        assert_eq!(field.revisions[0].new, json!(12));
        assert_eq!(field.revisions[0].reason.as_deref(), Some("recount"));

        let old_reference = step.annotations[0].reference.clone();
        let mut new_reference = reference();
        new_reference.records[0].seq = 44;
        step.annotations[0].revise(
            "2026-12-06T15:21:00Z",
            "Stable-world F6 corrected".to_owned(),
            new_reference.clone(),
            Some("wrong snapshot".to_owned()),
        );
        let annotation = &step.annotations[0];
        assert_eq!(annotation.label, "Stable-world F6 corrected");
        assert_eq!(annotation.reference, new_reference);
        assert_eq!(annotation.superseded.len(), 1);
        assert_eq!(annotation.superseded[0].reference, old_reference);
        assert_eq!(annotation.revisions.len(), 1);

        step.set_status(
            "2026-12-06T15:22:00Z",
            CompletionStatus::CompleteWithGaps,
            Some("missing optional screenshot".to_owned()),
        );
        assert_eq!(step.status, CompletionStatus::CompleteWithGaps);
        assert_eq!(step.revisions.len(), 1);
        assert_eq!(step.revisions[0].previous, json!("in-progress"));
        assert_eq!(step.revisions[0].new, json!("complete-with-gaps"));
    }

    #[test]
    fn write_transaction_keeps_complete_old_or_new_record_at_every_stage() {
        let old = sample_record();
        let mut new = old.clone();
        new.touch("2026-12-06T15:30:00Z");
        new.steps[0].notes = "new note".to_owned();

        let success = WriteTransaction::new(Some(old.clone()), new.clone()).commit();
        assert!(success.is_saved());
        assert!(success.replaced_with_new());
        assert_eq!(success.current_record(), Some(&new));
        assert_eq!(success.temp_file, TempFileState::Removed);
        assert!(!success.temp_preserved());

        for stage in WriteStage::ALL {
            let outcome = WriteTransaction::simulate(Some(old.clone()), new.clone(), Some(stage));
            assert!(outcome.is_unsaved(), "{stage:?} must be unsaved");
            assert!(outcome.kept_old(), "{stage:?} must keep old current");
            assert_eq!(outcome.current_record(), Some(&old));
            assert_eq!(outcome.in_memory(), &new);
            assert_eq!(outcome.failed_stage, Some(stage));
            match stage {
                WriteStage::Serialize => {
                    assert_eq!(outcome.temp_file, TempFileState::Absent);
                    assert!(!outcome.temp_preserved());
                }
                WriteStage::Write => {
                    assert_eq!(outcome.temp_file, TempFileState::Partial);
                    assert!(outcome.temp_preserved());
                }
                WriteStage::Flush | WriteStage::Replace => {
                    assert_eq!(outcome.temp_file, TempFileState::Complete);
                    assert!(outcome.temp_preserved());
                }
            }
        }
    }

    #[test]
    fn write_transaction_without_old_record_never_invents_one() {
        let new = sample_record();
        let outcome = WriteTransaction::simulate(None, new.clone(), Some(WriteStage::Replace));
        assert!(outcome.is_unsaved());
        assert!(outcome.current_record().is_none());
        assert_eq!(outcome.in_memory(), &new);
        assert!(outcome.temp_preserved());
    }

    #[test]
    fn recovery_plan_requires_confirmation_and_preserves_artifacts() {
        let range = RecoverableRange::new(1, 2, "prefix parses");
        let mut plan = RecoveryPlan::for_malformed(
            RUN_RECORD_FILE,
            "run-record.json.corrupt-1",
            Some(range.clone()),
        )
        .preserving_temp(RUN_RECORD_TEMP_FILE, "run-record.json.tmp");

        assert!(plan.has_preserved_files());
        assert!(plan.requires_confirmation());
        assert!(!plan.can_create_recovery_record());
        assert_eq!(plan.recoverable_range, Some(range));
        assert_eq!(
            plan.preserved(PreservedFileKind::MalformedRecord)
                .map(|file| file.preserved_path.as_str()),
            Some("run-record.json.corrupt-1")
        );
        assert_eq!(
            plan.preserved(PreservedFileKind::InterruptedTemp)
                .map(|file| file.original_path.as_str()),
            Some(RUN_RECORD_TEMP_FILE)
        );
        assert_eq!(
            plan.authorize(sample_record()).expect_err("must confirm"),
            RecoveryError::ConfirmationRequired
        );

        plan.confirm();
        assert!(plan.can_create_recovery_record());
        let write = plan
            .authorize(sample_record())
            .expect("confirmed recovery is authorized");
        assert_eq!(write.preserved_files.len(), 2);

        let mut declined = RecoveryPlan::for_malformed("a", "b", None);
        declined.decline();
        assert_eq!(
            declined.authorize(sample_record()).expect_err("declined"),
            RecoveryError::Declined
        );
        assert_eq!(
            RecoveryPlan::none()
                .authorize(sample_record())
                .expect_err("nothing to recover"),
            RecoveryError::NoRecoveryNeeded
        );
    }

    #[test]
    fn session_relative_references_and_statuses_are_exact() {
        assert!(is_session_relative_reference("session.jsonl"));
        assert!(is_session_relative_reference(
            "companion/run-1/screenshots/image.png"
        ));
        assert!(!is_session_relative_reference("../session.jsonl"));
        assert!(!is_session_relative_reference("/absolute/session.jsonl"));
        assert!(!is_session_relative_reference("C:/session.jsonl"));
        assert!(!is_session_relative_reference(""));

        for status in [
            ProbeCheckStatus::NotRun,
            ProbeCheckStatus::Passed,
            ProbeCheckStatus::Failed,
            ProbeCheckStatus::NotApplicable,
        ] {
            assert_eq!(ProbeCheckStatus::parse(status.as_str()), Some(status));
        }
        for status in [
            CompletionStatus::NotStarted,
            CompletionStatus::InProgress,
            CompletionStatus::Reopened,
            CompletionStatus::Completed,
            CompletionStatus::CompletedWithGaps,
            CompletionStatus::Complete,
            CompletionStatus::CompleteWithGaps,
            CompletionStatus::NotCovered,
            CompletionStatus::Blocked,
        ] {
            assert_eq!(CompletionStatus::parse(status.as_str()), Some(status));
        }
    }

    fn test_field(field_type: FieldType, source: FieldSource) -> StepField {
        StepField {
            id: "test.field".to_owned(),
            label: "Test field".to_owned(),
            field_type,
            required: true,
            source,
            help: String::new(),
            unit: None,
            allowed: Vec::new(),
            min: None,
            max: None,
            metadata_pointer: None,
            selector: None,
            value_pointer: None,
        }
    }

    fn test_prompt() -> CrossCheckPrompt {
        CrossCheckPrompt {
            id: "capacity-check".to_owned(),
            ui_prompt: "Read the exosuit capacity shown by the game UI.".to_owned(),
            probe_prompt: "Inspect the F6 store capacity value.".to_owned(),
            selector: "inventory_snapshot".to_owned(),
            value_pointer: "/data/capacity".to_owned(),
            required_reference: true,
            outcomes: CROSS_CHECK_OUTCOMES
                .iter()
                .map(|outcome| (*outcome).to_owned())
                .collect(),
        }
    }

    fn test_metadata() -> SessionMetadata {
        SessionMetadata::parse(
            r#"{
                "schema": 1,
                "session_id": "20261206T150000Z-3fa2",
                "game_build": "187408",
                "nmspy": "187080.0",
                "pymhf": "0.2.5",
                "build_mismatch": true,
                "probes": ["inventory_layout"]
            }"#,
        )
        .expect("metadata parses")
    }

    #[test]
    fn field_validation_covers_types_and_retains_invalid_text() {
        let string = test_field(FieldType::String, FieldSource::User);
        let valid = validate_field(&string, "hello");
        assert!(valid.is_valid());
        assert_eq!(valid.value, Some(json!("hello")));
        assert_eq!(valid.raw_text(), "hello");

        let text = test_field(FieldType::Text, FieldSource::User);
        assert!(validate_field(&text, "long notes").is_valid());

        let integer = test_field(FieldType::Integer, FieldSource::User);
        let valid = validate_field(&integer, "10");
        assert!(valid.is_valid());
        assert_eq!(valid.value, Some(json!(10)));
        let invalid = validate_field(&integer, "10.5");
        assert!(!invalid.is_valid());
        assert_eq!(invalid.text, "10.5");
        assert_eq!(invalid.value, None);
        assert_eq!(invalid.stored_value(), json!("10.5"));
        assert!(invalid.errors.iter().any(|error| matches!(
            error.kind,
            FieldValidationErrorKind::InvalidType {
                expected: FieldType::Integer
            }
        )));

        let number = test_field(FieldType::Number, FieldSource::User);
        assert_eq!(validate_field(&number, "1.5").value, Some(json!(1.5)));
        assert_eq!(validate_field(&number, "10").value, Some(json!(10)));

        let boolean = test_field(FieldType::Boolean, FieldSource::User);
        assert_eq!(validate_field(&boolean, "true").value, Some(json!(true)));
        assert_eq!(validate_field(&boolean, "false").value, Some(json!(false)));
        assert!(!validate_field(&boolean, "yes").is_valid());

        let mut enumeration = test_field(FieldType::Enum, FieldSource::User);
        enumeration.allowed = vec!["pass".to_owned(), "fail".to_owned()];
        assert!(validate_field(&enumeration, "pass").is_valid());
        let invalid = validate_field(&enumeration, "unknown");
        assert!(
            invalid
                .errors
                .iter()
                .any(|error| matches!(error.kind, FieldValidationErrorKind::NotAllowed { .. }))
        );
        assert_eq!(invalid.text, "unknown");

        let timestamp = test_field(FieldType::Timestamp, FieldSource::User);
        assert!(validate_field(&timestamp, "2026-12-06T15:02:03.456Z").is_valid());
        assert!(validate_field(&timestamp, "2026-12-06T15:02:03+01:30").is_valid());
        assert!(!validate_field(&timestamp, "2026-13-01T00:00:00Z").is_valid());
        assert!(!validate_field(&timestamp, "not-a-time").is_valid());
        assert!(!is_rfc3339_timestamp("2026-02-29T23:59:60Z"));
        assert!(is_rfc3339_timestamp("2024-02-29T23:59:59Z"));
    }

    #[test]
    fn field_validation_enforces_required_units_and_bounds() {
        let mut required = test_field(FieldType::String, FieldSource::User);
        assert!(
            validate_field(&required, "   ")
                .errors
                .iter()
                .any(|error| { matches!(error.kind, FieldValidationErrorKind::Required) })
        );
        required.required = false;
        assert!(validate_field(&required, "   ").is_valid());

        let mut integer = test_field(FieldType::Integer, FieldSource::User);
        integer.min = Some(1.0);
        integer.max = Some(20.0);
        integer.unit = Some("slots".to_owned());
        assert!(
            validate_field(&integer, "1").errors.iter().any(|error| {
                matches!(error.kind, FieldValidationErrorKind::MissingUnit { .. })
            })
        );
        assert!(validate_field(&integer, FieldInput::user("1").with_unit("slots")).is_valid());
        assert!(validate_field(&integer, FieldInput::user("20").with_unit("slots")).is_valid());
        assert!(
            validate_field(&integer, FieldInput::user("0").with_unit("slots"))
                .errors
                .iter()
                .any(|error| matches!(error.kind, FieldValidationErrorKind::BelowMinimum { .. }))
        );
        assert!(
            validate_field(&integer, FieldInput::user("21").with_unit("slots"))
                .errors
                .iter()
                .any(|error| matches!(error.kind, FieldValidationErrorKind::AboveMaximum { .. }))
        );
        assert!(
            validate_field(&integer, FieldInput::user("1").with_unit("items"))
                .errors
                .iter()
                .any(|error| matches!(error.kind, FieldValidationErrorKind::UnitMismatch { .. }))
        );

        let mut no_unit = test_field(FieldType::Integer, FieldSource::User);
        no_unit.unit = None;
        assert!(
            validate_field(&no_unit, FieldInput::user("1").with_unit("slots"))
                .errors
                .iter()
                .any(|error| matches!(error.kind, FieldValidationErrorKind::UnexpectedUnit { .. }))
        );
    }

    #[test]
    fn field_validation_never_crosses_user_metadata_and_log_sources() {
        let user = test_field(FieldType::String, FieldSource::User);
        let metadata = test_field(FieldType::String, FieldSource::Metadata);
        let log = test_field(FieldType::Integer, FieldSource::Log);

        let from_metadata = validate_field(
            &user,
            FieldInput::metadata("game UI", json!("metadata value")),
        );
        assert!(!from_metadata.is_valid());
        assert!(from_metadata.errors.iter().any(|error| matches!(
            error.kind,
            FieldValidationErrorKind::WrongSource { .. }
                | FieldValidationErrorKind::WrongOrigin { .. }
        )));
        assert_eq!(from_metadata.stored_value(), json!("game UI"));
        let stored = from_metadata.clone().into_field_value();
        assert!(stored.reference.is_none());
        assert_eq!(stored.provenance, Provenance::User);

        let from_log = validate_field(
            &user,
            FieldInput::log("game UI", json!("log value"), reference()),
        );
        assert!(!from_log.is_valid());
        assert_eq!(from_log.stored_value(), json!("game UI"));
        let stored = from_log.clone().into_field_value();
        assert!(stored.reference.is_none());
        assert_eq!(stored.provenance, Provenance::User);

        for origin in [
            ValueOrigin::PreviousStep,
            ValueOrigin::Screenshot,
            ValueOrigin::Suggestion,
        ] {
            let validation =
                validate_field(&user, FieldInput::from_forbidden_origin("typed", origin));
            assert!(!validation.is_valid(), "{origin:?} must be rejected");
            assert_eq!(validation.text, "typed");
            assert!(validation.errors.iter().any(|error| {
                matches!(
                    error.kind,
                    FieldValidationErrorKind::WrongOrigin { .. }
                        | FieldValidationErrorKind::UserConfirmationRequired
                )
            }));
        }

        let unconfirmed = FieldInput {
            user_confirmed: false,
            ..FieldInput::user("typed")
        };
        assert!(
            validate_field(&user, unconfirmed)
                .errors
                .iter()
                .any(|error| matches!(
                    error.kind,
                    FieldValidationErrorKind::UserConfirmationRequired
                ))
        );

        let mut metadata = metadata;
        metadata.metadata_pointer = Some("/game_build".to_owned());
        assert!(!validate_field(&metadata, FieldInput::user("187408")).is_valid());

        let mut log = log;
        log.selector = Some("inventory_snapshot".to_owned());
        log.value_pointer = Some("/data/capacity".to_owned());
        assert!(validate_field(&log, FieldInput::log("48", json!(48), reference())).is_valid());
        assert!(!validate_field(&log, FieldInput::user("48")).is_valid());
    }

    #[test]
    fn metadata_and_log_resolvers_use_only_their_declared_pointer_or_selector() {
        let mut metadata_field = test_field(FieldType::String, FieldSource::Metadata);
        metadata_field.metadata_pointer = Some("/game_build".to_owned());
        let metadata = test_metadata();
        let resolved = resolve_metadata_field(&metadata_field, &metadata);
        assert!(resolved.is_valid());
        assert_eq!(resolved.value, Some(json!("187408")));
        assert_eq!(resolved.provenance, Provenance::Metadata);
        assert_eq!(resolved.text, "187408");
        assert!(resolved.reference.is_none());

        metadata_field.metadata_pointer = Some("/does_not_exist".to_owned());
        let missing = resolve_metadata_field(&metadata_field, &metadata);
        assert!(missing.errors.iter().any(|error| matches!(
            error.kind,
            FieldValidationErrorKind::MissingSourceValue { .. }
        )));
        assert_eq!(missing.provenance, Provenance::Metadata);

        let mut log_field = test_field(FieldType::Integer, FieldSource::Log);
        log_field.selector = Some("inventory_snapshot".to_owned());
        log_field.value_pointer = Some("/data/capacity".to_owned());
        let mut log_reference = reference();
        log_reference.layout_unverified = true;
        let record = json!({"seq": 42, "data": {"capacity": 48}});
        let resolved = resolve_log_field(&log_field, &log_reference, &record);
        assert!(resolved.is_valid());
        assert_eq!(resolved.value, Some(json!(48)));
        assert_eq!(resolved.provenance, Provenance::Log);
        assert!(resolved.layout_unverified);
        assert_eq!(
            resolved
                .reference
                .as_ref()
                .map(|item| item.selector.as_str()),
            Some("inventory_snapshot")
        );

        let mut wrong_reference = log_reference.clone();
        wrong_reference.selector = "other_selector".to_owned();
        let rejected = resolve_log_field(&log_field, &wrong_reference, &record);
        assert!(rejected.errors.iter().any(|error| matches!(
            error.kind,
            FieldValidationErrorKind::SelectorMismatch { .. }
        )));
        assert_eq!(rejected.value, None);

        let missing = resolve_log_field(&log_field, &log_reference, &json!({"data": {}}));
        assert!(missing.errors.iter().any(|error| matches!(
            error.kind,
            FieldValidationErrorKind::MissingSourceValue { .. }
        )));

        let mut empty_reference = log_reference.clone();
        empty_reference.records.clear();
        let no_observation = resolve_log_field(&log_field, &empty_reference, &record);
        assert!(no_observation.errors.iter().any(|error| matches!(
            error.kind,
            FieldValidationErrorKind::MissingReference { .. }
        )));
        assert!(!no_observation.source_is_coherent());
    }

    #[test]
    fn applying_validation_keeps_invalid_text_and_provenance() {
        let mut step = StepRun::new("step");
        let field = test_field(FieldType::Integer, FieldSource::User);
        let invalid = validate_field(&field, "not-a-number");
        assert!(!step.apply_field_validation(&invalid, "2026-12-06T15:00:00Z", None));
        let stored = &step.fields["test.field"];
        assert_eq!(stored.value, json!("not-a-number"));
        assert_eq!(stored.provenance, Provenance::User);

        let valid = validate_field(&field, "12");
        assert!(step.apply_field_validation(
            &valid,
            "2026-12-06T15:01:00Z",
            Some("recount".to_owned())
        ));
        let stored = &step.fields["test.field"];
        assert_eq!(stored.value, json!(12));
        assert_eq!(stored.revisions.len(), 1);
        assert_eq!(stored.revisions[0].previous, json!("not-a-number"));
        assert_eq!(stored.revisions[0].new, json!(12));
    }

    #[test]
    fn cross_check_preserves_prompt_values_and_never_selects_an_outcome() {
        let prompt = test_prompt();
        let mut record = CrossCheckRecord::from_prompt("cc-1".to_owned(), &prompt);
        assert_eq!(record.wording, prompt.ui_prompt);
        assert_eq!(record.probe_prompt, prompt.probe_prompt);
        assert_eq!(record.outcome, None);
        assert_eq!(record.recorded_at, None);

        record
            .set_ui_value_from_user("2026-12-06T15:00:00Z", json!(48), None)
            .expect("user UI value");
        let mut reference = reference();
        reference.records = vec![ObservationRecordRef::new(
            42,
            43,
            "2026-12-06T15:02:03.456Z",
        )];
        let log = json!({"seq": 42, "data": {"capacity": 48}});
        record
            .set_probe_value_from_record(&prompt, "2026-12-06T15:01:00Z", &reference, &log, None)
            .expect("probe value");
        assert_eq!(record.ui_value, Some(json!(48)));
        assert_eq!(record.probe_value, Some(json!(48)));
        assert_eq!(
            record.revisions.last().map(|revision| &revision.new),
            Some(&json!(48))
        );
        assert_eq!(record.outcome, None, "equal values must not auto-match");

        let assessment = record.assess(&prompt);
        assert_eq!(assessment.values_differ, Some(false));
        assert!(!assessment.has_discrepancy);
        assert_eq!(assessment.outcome, None);

        record
            .select_outcome(
                &prompt,
                "2026-12-06T15:02:00Z",
                CrossCheckOutcome::Match,
                None,
            )
            .expect("offered outcome");
        assert_eq!(record.outcome, Some(CrossCheckOutcome::Match));
        assert_eq!(record.recorded_at.as_deref(), Some("2026-12-06T15:02:00Z"));

        let rejected = record.set_ui_value(
            "2026-12-06T15:03:00Z",
            json!(99),
            ValueOrigin::LogObservation,
            None,
        );
        assert_eq!(
            rejected,
            Err(CrossCheckError::UiValueNotUser {
                origin: ValueOrigin::LogObservation
            })
        );
        assert_eq!(record.ui_value, Some(json!(48)));
    }

    #[test]
    fn cross_check_discrepancies_stay_visible_without_an_automatic_outcome() {
        let prompt = test_prompt();
        let mut record = CrossCheckRecord::from_prompt("cc-2".to_owned(), &prompt);
        record
            .set_ui_value_from_user("2026-12-06T15:00:00Z", json!(48), None)
            .expect("user UI value");
        let mut reference = reference();
        reference.layout_unverified = true;
        let log = json!({"seq": 42, "data": {"capacity": 49}});
        record
            .set_probe_value_from_record(&prompt, "2026-12-06T15:01:00Z", &reference, &log, None)
            .expect("probe value");
        assert_eq!(record.outcome, None);

        let assessment = record.assess(&prompt);
        assert_eq!(assessment.values_differ, Some(true));
        assert!(assessment.has_discrepancy);
        assert!(assessment.layout_unverified);
        assert!(assessment.needs_discrepancy_note);
        assert!(
            assessment
                .discrepancy
                .as_deref()
                .is_some_and(|text| text.contains("48") && text.contains("49"))
        );
        assert_eq!(record.outcome, None);

        record.set_discrepancy_note(
            "2026-12-06T15:02:00Z",
            Some("UI 48, probe 49; layout unverified.".to_owned()),
            None,
        );
        assert!(!record.assess(&prompt).needs_discrepancy_note);
        record
            .select_outcome(
                &prompt,
                "2026-12-06T15:03:00Z",
                CrossCheckOutcome::Mismatch,
                None,
            )
            .expect("offered outcome");
        assert_eq!(record.outcome, Some(CrossCheckOutcome::Mismatch));
        assert!(record.assess(&prompt).has_discrepancy);
    }

    #[test]
    fn cross_check_missing_reference_remains_a_gap() {
        let prompt = test_prompt();
        let mut record = CrossCheckRecord::from_prompt("cc-3".to_owned(), &prompt);
        record
            .set_ui_value_from_user("2026-12-06T15:00:00Z", json!("48"), None)
            .expect("user UI value");
        let assessment = record.assess(&prompt);
        assert!(assessment.has_discrepancy);
        assert!(
            assessment
                .gaps
                .iter()
                .any(|gap| gap.contains("Observation_Reference"))
        );
        assert_eq!(record.outcome, None);

        let mut wrong_reference = reference();
        wrong_reference.selector = "other".to_owned();
        let error = record
            .set_probe_value_from_record(
                &prompt,
                "2026-12-06T15:01:00Z",
                &wrong_reference,
                &json!({"data": {"capacity": 48}}),
                None,
            )
            .expect_err("selector must match");
        assert!(matches!(
            error,
            CrossCheckError::ProbeSelectorMismatch { .. }
        ));
        assert_eq!(record.probe_value, None);
    }

    // ---- Task 8.1: readiness, gap summary, and completion ----

    fn readiness_step_definition() -> ChecklistStep {
        ChecklistStep {
            id: "stable-world-baseline".to_owned(),
            order: 10,
            phase: Phase::Procedure,
            title: "Stable-world baseline".to_owned(),
            instruction: "Capture the baseline.".to_owned(),
            next_action: "Confirm the marker and snapshot.".to_owned(),
            expected: vec!["One marker and snapshot".to_owned()],
            source: "docs/testing/probe-sessions.md#test".to_owned(),
            required_markers: 1,
            observations: vec![ObservationSpec {
                selector: "inventory_snapshot".to_owned(),
                min_count: 1,
                expected_id: None,
            }],
            fields: vec![StepField {
                id: "exosuit.columns".to_owned(),
                label: "Visible columns".to_owned(),
                field_type: FieldType::Integer,
                required: true,
                source: FieldSource::User,
                help: "Read the visible columns.".to_owned(),
                unit: Some("slots".to_owned()),
                allowed: Vec::new(),
                min: Some(1.0),
                max: Some(20.0),
                metadata_pointer: None,
                selector: None,
                value_pointer: None,
            }],
            screenshots: vec![ScreenshotPrompt {
                id: "stable-world-grid".to_owned(),
                prompt: "Capture the grid.".to_owned(),
                association: "inventory_snapshot".to_owned(),
                required: true,
            }],
            cross_checks: vec![test_prompt()],
            allow_not_covered: true,
        }
    }

    fn readiness_definition(steps: Vec<ChecklistStep>) -> ChecklistDefinition {
        ChecklistDefinition {
            schema: 1,
            name: "readiness-test".to_owned(),
            version: 1,
            title: "Readiness test".to_owned(),
            probes: vec!["inventory_layout".to_owned()],
            source: "docs/testing/probe-sessions.md#test".to_owned(),
            selectors: BTreeMap::new(),
            steps,
        }
    }

    fn marker_annotation_reference() -> ObservationReference {
        ObservationReference::new(
            "20261206T150000Z-3fa2",
            "marker",
            "inventory_layout",
            "marker",
        )
        .with_record(ObservationRecordRef::new(1, 1, "2026-12-06T15:01:00Z").with_id(1_u64))
    }

    fn ready_step_run() -> StepRun {
        let step = readiness_step_definition();
        let mut run = StepRun::new(step.id.clone());
        run.status = CompletionStatus::InProgress;
        run.add_annotation(Annotation::new(
            "a-marker".to_owned(),
            "Marker 1".to_owned(),
            marker_annotation_reference(),
        ));
        run.add_annotation(Annotation::new(
            "a-snapshot".to_owned(),
            "Snapshot 3".to_owned(),
            reference(),
        ));
        run.set_field(
            "exosuit.columns",
            json!(10),
            Provenance::User,
            "2026-12-06T15:02:00Z",
            None,
        );
        let mut screenshot = ScreenshotEvidence::new(
            "s-1".to_owned(),
            "companion/run/screenshots/grid.png".to_owned(),
            "2026-12-06T15:03:00Z".to_owned(),
            1_024,
            ScreenshotFormat::Png,
        );
        screenshot.prompt_id = Some("stable-world-grid".to_owned());
        screenshot.reference = Some(reference());
        run.add_screenshot(screenshot);
        let mut cross_check =
            CrossCheckRecord::from_prompt("cc-1".to_owned(), &step.cross_checks[0]);
        cross_check.ui_value = Some(json!(48));
        cross_check.reference = Some(reference());
        cross_check.outcome = Some(CrossCheckOutcome::Match);
        cross_check.recorded_at = Some("2026-12-06T15:04:00Z".to_owned());
        run.add_cross_check(cross_check);
        run
    }

    fn closed_session_evidence() -> SessionEvidence {
        let mut evidence = SessionEvidence::default();
        evidence.metadata.session_id = "20261206T150000Z-3fa2".to_owned();
        evidence.header.session_id = "20261206T150000Z-3fa2".to_owned();
        evidence.integrity = SessionIntegrityState {
            status: SessionIntegrityStatus::Closed,
            last_update: Some("2026-12-06T15:30:00Z".to_owned()),
            last_seq: Some(10),
            close: Some(IntegrityClose::new("2026-12-06T15:30:00Z".to_owned(), 3)),
            counters: IntegrityCounters::default(),
            line_ranges: Vec::new(),
        };
        evidence
    }

    fn record_for(definition: &ChecklistDefinition) -> RunRecord {
        let mut record = RunRecord::new(
            "run-1",
            "20261206T150000Z-3fa2",
            DefinitionId {
                name: definition.name.clone(),
                version: definition.version,
                schema: definition.schema,
                sha256: "test".to_owned(),
            },
            "inventory_layout",
            "0.1.0",
            "2026-12-06T15:10:00Z",
        );
        record.session_evidence = closed_session_evidence();
        record
    }

    #[test]
    fn readiness_uses_declared_policy_not_user_status() {
        let step = readiness_step_definition();
        let mut run = ready_step_run();
        for status in [
            CompletionStatus::NotStarted,
            CompletionStatus::InProgress,
            CompletionStatus::Complete,
            CompletionStatus::CompleteWithGaps,
            CompletionStatus::NotCovered,
            CompletionStatus::Blocked,
        ] {
            run.status = status;
            assert!(
                run.readiness(&step).ready,
                "status {status} changed evidence readiness"
            );
        }
        run.status = CompletionStatus::Complete;
        run.fields.remove("exosuit.columns");
        let readiness = run.readiness(&step);
        assert!(!readiness.ready);
        assert_eq!(readiness.missing_fields, vec!["exosuit.columns"]);
        assert!(
            readiness
                .gaps
                .iter()
                .any(|gap| gap.kind == GapKind::MissingField)
        );
    }

    #[test]
    fn empty_step_names_every_required_evidence_gap() {
        let step = readiness_step_definition();
        let run = StepRun::new(step.id.clone());
        let readiness = step_readiness(&step, &run);
        assert!(!readiness.ready);
        assert_eq!(readiness.missing_markers, 1);
        assert!(
            readiness
                .missing_observations
                .contains(&"inventory_snapshot".to_owned())
        );
        assert!(
            readiness
                .missing_fields
                .contains(&"exosuit.columns".to_owned())
        );
        assert!(
            readiness
                .missing_screenshots
                .contains(&"stable-world-grid".to_owned())
        );
        assert!(
            readiness
                .missing_cross_checks
                .contains(&"capacity-check".to_owned())
        );
    }

    #[test]
    fn explicit_completion_requires_evidence_or_a_gap_reason() {
        let step = readiness_step_definition();
        let mut run = StepRun::new(step.id.clone());
        assert!(matches!(
            run.complete(&step, "2026-12-06T16:00:00Z", None),
            Err(CompletionError::GapsRemain { .. })
        ));
        assert_eq!(run.status, CompletionStatus::NotStarted);
        assert!(matches!(
            run.complete_with_gaps(&step, "2026-12-06T16:00:00Z", None),
            Err(CompletionError::GapReasonRequired { .. })
        ));
        assert_eq!(
            run.complete_with_gaps(
                &step,
                "2026-12-06T16:00:01Z",
                Some("game state unavailable".to_owned())
            )
            .expect("complete with gaps"),
            CompletionStatus::CompleteWithGaps
        );
        assert!(run.has_completion_reason());

        let mut ready = ready_step_run();
        assert!(matches!(
            ready.complete_with_gaps(&step, "2026-12-06T16:00:02Z", Some("not needed".to_owned())),
            Err(CompletionError::NoGapsForCompletedWithGaps { .. })
        ));
        assert_eq!(
            ready
                .complete(&step, "2026-12-06T16:00:03Z", None)
                .expect("complete"),
            CompletionStatus::Complete
        );
    }

    #[test]
    fn not_covered_requires_reason_and_remains_a_gap() {
        let mut step = readiness_step_definition();
        let mut run = StepRun::new(step.id.clone());
        assert!(matches!(
            run.mark_not_covered(&step, "2026-12-06T16:00:00Z", None),
            Err(CompletionError::NotCoveredReasonRequired { .. })
        ));
        assert_eq!(
            run.mark_not_covered(
                &step,
                "2026-12-06T16:00:01Z",
                Some("required starting state unavailable".to_owned())
            )
            .expect("not covered"),
            CompletionStatus::NotCovered
        );
        let readiness = run.readiness(&step);
        assert!(!readiness.ready);
        assert!(readiness.gaps.iter().any(|gap| {
            gap.kind == GapKind::NotCovered
                && gap.reason.as_deref() == Some("required starting state unavailable")
        }));

        step.allow_not_covered = false;
        let mut other = StepRun::new(step.id.clone());
        assert!(matches!(
            other.mark_not_covered(&step, "2026-12-06T16:00:02Z", Some("reason".to_owned())),
            Err(CompletionError::NotCoveredNotAllowed { .. })
        ));
    }

    #[test]
    fn editing_completed_step_reopens_with_prior_status_history() {
        let step = readiness_step_definition();
        let mut run = ready_step_run();
        run.complete(&step, "2026-12-06T16:00:00Z", None)
            .expect("complete");
        run.set_notes(
            "2026-12-06T16:00:01Z",
            "corrected note".to_owned(),
            Some("recheck".to_owned()),
        );
        assert_eq!(run.status, CompletionStatus::InProgress);
        assert_eq!(run.notes, "corrected note");
        assert_eq!(run.status_revisions.len(), 1);
        assert_eq!(
            run.status_revisions[0].previous,
            json!(CompletionStatus::Complete.as_str())
        );
        assert_eq!(
            run.status_revisions[0].new,
            json!(CompletionStatus::InProgress.as_str())
        );
        assert_eq!(run.status_revisions[0].reason.as_deref(), Some("recheck"));
    }

    #[test]
    fn persistence_completion_requires_save_reload_dump_compare_order() {
        let phases = [
            ("save", Phase::PersistenceSave),
            ("reload", Phase::PersistenceReload),
            ("dump", Phase::PersistenceDump),
            ("compare", Phase::PersistenceCompare),
        ];
        let steps: Vec<ChecklistStep> = phases
            .iter()
            .enumerate()
            .map(|(index, (id, phase))| ChecklistStep {
                id: (*id).to_owned(),
                order: 900 + u32::try_from(index).unwrap() * 10,
                phase: *phase,
                title: (*id).to_owned(),
                instruction: String::new(),
                next_action: String::new(),
                expected: Vec::new(),
                source: "docs/testing/probe-sessions.md#persistence".to_owned(),
                required_markers: 0,
                observations: Vec::new(),
                fields: Vec::new(),
                screenshots: Vec::new(),
                cross_checks: Vec::new(),
                allow_not_covered: false,
            })
            .collect();
        let definition = readiness_definition(steps);
        let mut record = record_for(&definition);
        for step in &definition.steps {
            record.ensure_step(&step.id);
        }

        let error = record
            .complete_step(
                &definition,
                "reload",
                "2026-12-06T16:00:00Z",
                CompletionStatus::Complete,
                None,
            )
            .expect_err("reload must wait for save");
        assert!(matches!(error, CompletionError::PersistenceOrder { .. }));
        assert!(
            record
                .step("reload")
                .expect("reload step")
                .anomalies
                .iter()
                .any(|anomaly| anomaly.description.contains("persistence order"))
        );
        // The deviation stays visible as an anomaly; resolving it is required
        // before the corrected sequence can be completed plainly.
        record.step_mut("reload").expect("reload step").anomalies[0].resolved = true;

        for (index, (id, _)) in phases.iter().enumerate() {
            let at = format!("2026-12-06T16:00:0{}Z", index + 1);
            record
                .complete_step(&definition, id, &at, CompletionStatus::Complete, None)
                .expect("ordered persistence completion");
        }
        assert!(record.persistence_order_holds(&definition));

        record
            .edit_step_at("save", "2026-12-06T16:01:00Z", None, |step| {
                step.set_notes("2026-12-06T16:01:00Z", "edited".to_owned(), None);
            })
            .expect("edit completed step");
        assert_eq!(
            record.step("save").expect("save step").status,
            CompletionStatus::InProgress
        );
        assert!(!record.persistence_order_holds(&definition));
        assert_eq!(
            record.record_persistence_order_anomalies(&definition, "2026-12-06T16:02:00Z"),
            3
        );
    }

    #[test]
    fn run_completion_offers_completed_or_completed_with_gaps() {
        let step = readiness_step_definition();
        let definition = readiness_definition(vec![step.clone()]);
        let mut record = record_for(&definition);
        let mut run_step = ready_step_run();
        run_step.status = CompletionStatus::Complete;
        record.steps.push(run_step);
        assert_eq!(
            record.completion_offer(&definition),
            CompletionOffer::Completed
        );
        assert_eq!(
            record
                .complete_run(
                    &definition,
                    "2026-12-06T16:00:00Z",
                    CompletionStatus::Completed,
                    None
                )
                .expect("completed"),
            CompletionStatus::Completed
        );
        assert_eq!(record.completion, CompletionStatus::Completed);

        let mut gapped = record_for(&definition);
        let mut run_step = ready_step_run();
        run_step.fields.remove("exosuit.columns");
        run_step.status = CompletionStatus::CompleteWithGaps;
        gapped.steps.push(run_step);
        assert_eq!(
            gapped.completion_offer(&definition),
            CompletionOffer::CompletedWithGaps
        );
        assert!(matches!(
            gapped.complete_run(
                &definition,
                "2026-12-06T16:01:00Z",
                CompletionStatus::CompletedWithGaps,
                None
            ),
            Err(CompletionError::GapReasonRequired { .. })
        ));
        assert_eq!(
            gapped
                .complete_run(
                    &definition,
                    "2026-12-06T16:01:01Z",
                    CompletionStatus::CompletedWithGaps,
                    Some("field unavailable".to_owned())
                )
                .expect("completed with gaps"),
            CompletionStatus::CompletedWithGaps
        );

        let mut incomplete = record_for(&definition);
        incomplete.steps.push(StepRun::new(step.id.clone()));
        assert_eq!(
            incomplete.completion_offer(&definition),
            CompletionOffer::NotReady
        );
    }

    #[test]
    fn gap_summary_includes_session_and_evidence_limitations() {
        let step = readiness_step_definition();
        let definition = readiness_definition(vec![step.clone()]);
        let mut record = record_for(&definition);
        let mut run_step = ready_step_run();
        run_step.status = CompletionStatus::InProgress;
        run_step.add_anomaly(Anomaly::new(
            "x-1".to_owned(),
            "2026-12-06T16:00:00Z".to_owned(),
            "marker/snapshot mismatch: marker 2 precedes snapshot 2".to_owned(),
            "snapshot association is unresolved".to_owned(),
        ));
        run_step.screenshots.clear();
        run_step.add_screenshot_failure(
            ScreenshotFailure::new("sf-1", "2026-12-06T16:00:01Z", "PNG decode failed")
                .with_prompt("stable-world-grid"),
        );
        record.steps.push(run_step);
        record.session_evidence.integrity.status = SessionIntegrityStatus::Live;
        record.session_evidence.integrity.close = None;
        record.session_evidence.integrity.counters.skipped_hooks = 2;
        record.session_evidence.integrity.counters.layout_unverified = 1;
        let summary = record.gap_summary(&definition);
        assert!(summary.iter().any(|gap| gap.kind == GapKind::MissingClose));
        assert!(summary.iter().any(|gap| gap.kind == GapKind::SkippedHook));
        assert!(
            summary
                .iter()
                .any(|gap| gap.kind == GapKind::LayoutUnverified)
        );
        assert!(
            summary
                .iter()
                .any(|gap| gap.kind == GapKind::MarkerSnapshotMismatch)
        );
        assert!(
            summary
                .iter()
                .any(|gap| gap.kind == GapKind::ScreenshotFailure)
        );
    }

    // ---- Task 8.6: boundary unit tests ----

    #[test]
    fn required_blank_strings_are_rejected_without_discarding_text() {
        for field_type in [FieldType::String, FieldType::Text] {
            let mut field = test_field(field_type, FieldSource::User);
            for text in ["", " ", " \t\r\n "] {
                let validation = validate_field(&field, text);
                assert!(!validation.is_valid(), "{field_type:?} {text:?}");
                assert_eq!(validation.text, text);
                assert_eq!(validation.value, None);
                assert_eq!(validation.stored_value(), json!(text));
                assert_eq!(validation.errors.len(), 1);
                assert!(matches!(
                    validation.errors[0].kind,
                    FieldValidationErrorKind::Required
                ));
            }

            field.required = false;
            for text in ["", " ", " \t\r\n "] {
                let validation = validate_field(&field, text);
                assert!(validation.is_valid(), "{field_type:?} {text:?}");
                assert_eq!(validation.text, text);
                assert_eq!(validation.value, None);
            }
        }
    }

    #[test]
    fn numeric_bounds_accept_inclusive_edges_and_reject_just_outside_values() {
        let mut integer = test_field(FieldType::Integer, FieldSource::User);
        integer.min = Some(1.0);
        integer.max = Some(20.0);
        for (text, expected) in [("1", 1_i64), ("20", 20_i64)] {
            let validation = validate_field(&integer, text);
            assert!(validation.is_valid(), "{text}");
            assert_eq!(validation.value, Some(json!(expected)));
        }
        let below = validate_field(&integer, "0");
        assert_eq!(below.text, "0");
        assert!(below.errors.iter().any(|error| matches!(
            error.kind,
            FieldValidationErrorKind::BelowMinimum { min }
                if min.to_bits() == 1.0_f64.to_bits()
        )));
        let above = validate_field(&integer, "21");
        assert_eq!(above.text, "21");
        assert!(above.errors.iter().any(|error| matches!(
            error.kind,
            FieldValidationErrorKind::AboveMaximum { max }
                if max.to_bits() == 20.0_f64.to_bits()
        )));

        let mut number = test_field(FieldType::Number, FieldSource::User);
        number.min = Some(-1.5);
        number.max = Some(2.5);
        for (text, expected) in [("-1.5", -1.5_f64), ("2.5", 2.5_f64)] {
            let validation = validate_field(&number, text);
            assert!(validation.is_valid(), "{text}");
            assert_eq!(validation.value, Some(json!(expected)));
        }
        let below = validate_field(&number, "-1.5001");
        assert!(below.errors.iter().any(|error| matches!(
            error.kind,
            FieldValidationErrorKind::BelowMinimum { min }
                if min.to_bits() == (-1.5_f64).to_bits()
        )));
        let above = validate_field(&number, "2.5001");
        assert!(above.errors.iter().any(|error| matches!(
            error.kind,
            FieldValidationErrorKind::AboveMaximum { max }
                if max.to_bits() == 2.5_f64.to_bits()
        )));
    }

    #[test]
    fn enum_accepts_only_exact_allowed_values() {
        let mut field = test_field(FieldType::Enum, FieldSource::User);
        field.allowed = vec!["alpha".to_owned(), "beta".to_owned(), "a b".to_owned()];

        for allowed in ["alpha", "beta", "a b"] {
            let validation = validate_field(&field, allowed);
            assert!(validation.is_valid(), "{allowed}");
            assert_eq!(validation.value, Some(json!(allowed)));
        }
        for rejected in ["Alpha", "alpha ", " alpha", "delta"] {
            let validation = validate_field(&field, rejected);
            assert!(!validation.is_valid(), "{rejected}");
            assert_eq!(validation.text, rejected);
            assert!(
                validation
                    .errors
                    .iter()
                    .any(|error| matches!(error.kind, FieldValidationErrorKind::NotAllowed { .. }))
            );
        }
        let blank = validate_field(&field, " \t");
        assert!(
            blank
                .errors
                .iter()
                .any(|error| matches!(error.kind, FieldValidationErrorKind::Required))
        );
    }

    #[test]
    fn units_must_match_the_declared_unit_exactly() {
        let mut field = test_field(FieldType::Integer, FieldSource::User);
        field.unit = Some("slots".to_owned());
        assert!(validate_field(&field, FieldInput::user("1").with_unit("slots")).is_valid());

        for supplied in ["items", "Slots", "slots ", " slots"] {
            let validation = validate_field(&field, FieldInput::user("1").with_unit(supplied));
            assert_eq!(validation.text, "1");
            assert!(validation.errors.iter().any(|error| matches!(
                &error.kind,
                FieldValidationErrorKind::UnitMismatch { expected, actual }
                    if expected == "slots" && actual == supplied
            )));
        }
        for supplied in [None, Some("")] {
            let mut input = FieldInput::user("1");
            input.unit = supplied.map(str::to_owned);
            let validation = validate_field(&field, input);
            assert!(validation.errors.iter().any(|error| matches!(
                &error.kind,
                FieldValidationErrorKind::MissingUnit { expected } if expected == "slots"
            )));
        }

        field.unit = None;
        let validation = validate_field(&field, FieldInput::user("1").with_unit("slots"));
        assert!(validation.errors.iter().any(|error| matches!(
            &error.kind,
            FieldValidationErrorKind::UnexpectedUnit { actual } if actual == "slots"
        )));
    }

    #[test]
    fn timestamp_boundaries_accept_rfc3339_and_reject_invalid_values() {
        let field = test_field(FieldType::Timestamp, FieldSource::User);
        for valid in [
            "2026-12-06T15:02:03Z",
            "2026-12-06T15:02:03.456Z",
            "2026-12-06t15:02:03z",
            "2026-12-06T15:02:03+01:30",
            "2024-02-29T23:59:59Z",
            "2016-12-31T23:59:60Z",
        ] {
            let validation = validate_field(&field, valid);
            assert!(validation.is_valid(), "{valid}");
            assert_eq!(validation.value, Some(json!(valid)));
        }
        for invalid in [
            "2026-12-06",
            "2026-12-06T15:02:03",
            "2026-02-29T23:59:59Z",
            "2026-13-01T00:00:00Z",
            "2026-12-06T24:00:00Z",
            "2026-12-06T15:02:03+24:00",
            "not-a-time",
        ] {
            let validation = validate_field(&field, invalid);
            assert!(!validation.is_valid(), "{invalid}");
            assert_eq!(validation.text, invalid);
            assert!(
                validation
                    .errors
                    .iter()
                    .any(|error| matches!(error.kind, FieldValidationErrorKind::InvalidTimestamp))
            );
        }
    }

    #[test]
    fn required_evidence_present_only_as_empty_values_blocks_completion() {
        let step = readiness_step_definition();
        let mut run = StepRun::new(step.id.clone());
        run.status = CompletionStatus::InProgress;

        let mut marker = marker_annotation_reference();
        marker.records.clear();
        run.add_annotation(Annotation::new(
            "a-empty-marker".to_owned(),
            "Empty marker".to_owned(),
            marker,
        ));
        let mut snapshot = reference();
        snapshot.records.clear();
        run.add_annotation(Annotation::new(
            "a-empty-snapshot".to_owned(),
            "Empty snapshot".to_owned(),
            snapshot,
        ));
        run.set_field(
            "exosuit.columns",
            json!(" \t"),
            Provenance::User,
            "2026-12-06T15:02:00Z",
            None,
        );
        let mut screenshot = ScreenshotEvidence::new(
            "s-empty".to_owned(),
            "companion/run/screenshots/empty.png".to_owned(),
            "2026-12-06T15:03:00Z".to_owned(),
            1_024,
            ScreenshotFormat::Png,
        );
        screenshot.prompt_id = Some("stable-world-grid".to_owned());
        let mut empty_reference = reference();
        empty_reference.records.clear();
        screenshot.reference = Some(empty_reference.clone());
        run.add_screenshot(screenshot);
        let mut cross_check =
            CrossCheckRecord::from_prompt("cc-empty".to_owned(), &step.cross_checks[0]);
        cross_check.ui_value = Some(json!("   "));
        cross_check.reference = Some(empty_reference);
        cross_check.outcome = Some(CrossCheckOutcome::Match);
        cross_check.recorded_at = Some("2026-12-06T15:04:00Z".to_owned());
        run.add_cross_check(cross_check);

        let readiness = run.readiness(&step);
        assert!(!readiness.ready);
        assert_eq!(readiness.missing_markers, 1);
        assert_eq!(
            readiness.missing_observations,
            vec!["inventory_snapshot".to_owned()]
        );
        assert_eq!(readiness.missing_fields, vec!["exosuit.columns".to_owned()]);
        assert_eq!(
            readiness.missing_screenshots,
            vec!["stable-world-grid".to_owned()]
        );
        assert_eq!(
            readiness.missing_cross_checks,
            vec!["capacity-check".to_owned()]
        );
        assert!(matches!(
            run.complete(&step, "2026-12-06T16:00:00Z", None),
            Err(CompletionError::GapsRemain { .. })
        ));
    }

    fn boundary_persistence_definition() -> ChecklistDefinition {
        let phases = [
            ("save", Phase::PersistenceSave),
            ("reload", Phase::PersistenceReload),
            ("dump", Phase::PersistenceDump),
            ("compare", Phase::PersistenceCompare),
        ];
        let steps = phases
            .iter()
            .enumerate()
            .map(|(index, (id, phase))| ChecklistStep {
                id: (*id).to_owned(),
                order: 900 + u32::try_from(index).unwrap() * 10,
                phase: *phase,
                title: (*id).to_owned(),
                instruction: String::new(),
                next_action: String::new(),
                expected: Vec::new(),
                source: "docs/testing/probe-sessions.md#persistence".to_owned(),
                required_markers: 0,
                observations: Vec::new(),
                fields: Vec::new(),
                screenshots: Vec::new(),
                cross_checks: Vec::new(),
                allow_not_covered: false,
            })
            .collect();
        readiness_definition(steps)
    }

    #[test]
    fn persistence_order_checks_every_save_reload_dump_compare_permutation() {
        const PERMUTATIONS: [[usize; 4]; 24] = [
            [0, 1, 2, 3],
            [0, 1, 3, 2],
            [0, 2, 1, 3],
            [0, 2, 3, 1],
            [0, 3, 1, 2],
            [0, 3, 2, 1],
            [1, 0, 2, 3],
            [1, 0, 3, 2],
            [1, 2, 0, 3],
            [1, 2, 3, 0],
            [1, 3, 0, 2],
            [1, 3, 2, 0],
            [2, 0, 1, 3],
            [2, 0, 3, 1],
            [2, 1, 0, 3],
            [2, 1, 3, 0],
            [2, 3, 0, 1],
            [2, 3, 1, 0],
            [3, 0, 1, 2],
            [3, 0, 2, 1],
            [3, 1, 0, 2],
            [3, 1, 2, 0],
            [3, 2, 0, 1],
            [3, 2, 1, 0],
        ];
        const STEP_IDS: [&str; 4] = ["save", "reload", "dump", "compare"];

        for permutation in PERMUTATIONS {
            let definition = boundary_persistence_definition();
            let mut record = record_for(&definition);
            for step in &definition.steps {
                record.ensure_step(&step.id);
            }
            let mut order_errors = 0;
            let mut completed = 0;
            for (position, phase_index) in permutation.iter().copied().enumerate() {
                let at = format!("2026-12-06T16:00:{:02}Z", position + 1);
                match record.complete_step(
                    &definition,
                    STEP_IDS[phase_index],
                    &at,
                    CompletionStatus::Complete,
                    None,
                ) {
                    Ok(CompletionStatus::Complete) => completed += 1,
                    Ok(status) => panic!("{permutation:?}: unexpected status {status}"),
                    Err(CompletionError::PersistenceOrder { .. }) => order_errors += 1,
                    Err(error) => panic!("{permutation:?}: unexpected error {error:?}"),
                }
            }

            if permutation == [0, 1, 2, 3] {
                assert_eq!(order_errors, 0);
                assert_eq!(completed, 4);
                assert!(record.persistence_order_holds(&definition));
                assert_eq!(
                    record.completion_offer(&definition),
                    CompletionOffer::Completed
                );
            } else {
                assert!(order_errors > 0, "{permutation:?} must be rejected");
                assert!(completed < 4, "{permutation:?} must not fully complete");
                assert_eq!(
                    record.completion_offer(&definition),
                    CompletionOffer::NotReady
                );
                assert!(record.steps.iter().any(|step| {
                    step.anomalies
                        .iter()
                        .any(|anomaly| anomaly.description.contains("persistence order deviation"))
                }));
            }
        }
    }

    #[test]
    fn completed_step_edits_reopen_with_prior_status_history() {
        for status in [
            CompletionStatus::Complete,
            CompletionStatus::CompleteWithGaps,
        ] {
            let mut run = ready_step_run();
            run.set_status("2026-12-06T16:00:00Z", status, Some("done".to_owned()));
            run.set_notes(
                "2026-12-06T16:00:01Z",
                "corrected note".to_owned(),
                Some("recheck".to_owned()),
            );
            assert_eq!(run.status, CompletionStatus::InProgress);
            let revision = run.status_revisions.last().expect("reopen revision");
            assert_eq!(revision.previous, json!(status.as_str()));
            assert_eq!(revision.new, json!(CompletionStatus::InProgress.as_str()));
            assert_eq!(revision.reason.as_deref(), Some("recheck"));
        }
    }

    #[test]
    fn completed_run_edits_reopen_with_prior_status_history() {
        let definition = readiness_definition(vec![readiness_step_definition()]);
        for run_status in [
            CompletionStatus::Completed,
            CompletionStatus::CompletedWithGaps,
        ] {
            let mut record = record_for(&definition);
            let mut run_step = ready_step_run();
            let prior_step_status = if run_status == CompletionStatus::Completed {
                run_step.status = CompletionStatus::Complete;
                record.steps.push(run_step);
                record
                    .complete(&definition, "2026-12-06T16:00:00Z", None)
                    .expect("completed run");
                CompletionStatus::Complete
            } else {
                run_step.fields.remove("exosuit.columns");
                run_step.status = CompletionStatus::CompleteWithGaps;
                record.steps.push(run_step);
                record
                    .complete_run(
                        &definition,
                        "2026-12-06T16:00:00Z",
                        CompletionStatus::CompletedWithGaps,
                        Some("field unavailable".to_owned()),
                    )
                    .expect("completed-with-gaps run");
                CompletionStatus::CompleteWithGaps
            };
            assert_eq!(record.completion, run_status);

            record
                .edit_step_at(
                    "stable-world-baseline",
                    "2026-12-06T16:00:01Z",
                    Some("recheck evidence".to_owned()),
                    |step| {
                        step.set_notes(
                            "2026-12-06T16:00:01Z",
                            "corrected note".to_owned(),
                            Some("recheck evidence".to_owned()),
                        );
                    },
                )
                .expect("edit completed step");

            let step = record.step("stable-world-baseline").expect("step");
            assert_eq!(step.status, CompletionStatus::InProgress);
            let step_revision = step.status_revisions.last().expect("step reopen");
            assert_eq!(step_revision.previous, json!(prior_step_status.as_str()));
            assert_eq!(
                step_revision.new,
                json!(CompletionStatus::InProgress.as_str())
            );
            assert_eq!(step_revision.reason.as_deref(), Some("recheck evidence"));

            assert_eq!(record.completion, CompletionStatus::Reopened);
            let run_revision = record
                .completion_revisions
                .last()
                .expect("run reopen revision");
            assert_eq!(run_revision.previous, json!(run_status.as_str()));
            assert_eq!(run_revision.new, json!(CompletionStatus::Reopened.as_str()));
            assert_eq!(run_revision.reason.as_deref(), Some("recheck evidence"));
            assert_eq!(
                record.completion_offer(&definition),
                CompletionOffer::NotReady
            );
        }
    }

    #[test]
    fn gap_outcomes_require_a_non_empty_reason_and_retain_it() {
        let step = readiness_step_definition();
        let empty_reasons = [None, Some(String::new()), Some(" \t\r\n ".to_owned())];

        for reason in empty_reasons.clone() {
            let mut run = StepRun::new(step.id.clone());
            assert!(matches!(
                run.complete_with_gaps(&step, "2026-12-06T16:00:00Z", reason),
                Err(CompletionError::GapReasonRequired { step_id: Some(_) })
            ));
            assert_eq!(run.status, CompletionStatus::NotStarted);
        }
        let mut run = StepRun::new(step.id.clone());
        assert_eq!(
            run.complete_with_gaps(
                &step,
                "2026-12-06T16:00:01Z",
                Some("game state unavailable".to_owned())
            )
            .expect("complete with gaps"),
            CompletionStatus::CompleteWithGaps
        );
        assert!(run.has_completion_reason());
        assert_eq!(
            run.revisions
                .last()
                .and_then(|revision| revision.reason.as_deref()),
            Some("game state unavailable")
        );

        for reason in empty_reasons {
            let mut run = StepRun::new(step.id.clone());
            assert!(matches!(
                run.mark_not_covered(&step, "2026-12-06T16:00:02Z", reason),
                Err(CompletionError::NotCoveredReasonRequired { .. })
            ));
            assert_eq!(run.status, CompletionStatus::NotStarted);
        }
        let mut run = StepRun::new(step.id.clone());
        assert_eq!(
            run.mark_not_covered(
                &step,
                "2026-12-06T16:00:03Z",
                Some("required starting state unavailable".to_owned())
            )
            .expect("not covered"),
            CompletionStatus::NotCovered
        );
        assert!(run.has_completion_reason());
        assert!(run.gaps.iter().any(|gap| {
            gap.kind == GapKind::NotCovered
                && gap.note.as_deref() == Some("required starting state unavailable")
        }));

        let definition = readiness_definition(vec![readiness_step_definition()]);
        let mut record = record_for(&definition);
        let mut run_step = ready_step_run();
        run_step.fields.remove("exosuit.columns");
        run_step.status = CompletionStatus::CompleteWithGaps;
        record.steps.push(run_step);
        for reason in [None, Some(String::new()), Some(" \t\r\n ".to_owned())] {
            assert!(matches!(
                record.complete_run(
                    &definition,
                    "2026-12-06T16:01:00Z",
                    CompletionStatus::CompletedWithGaps,
                    reason
                ),
                Err(CompletionError::GapReasonRequired { step_id: None })
            ));
            assert_eq!(record.completion, CompletionStatus::InProgress);
        }
        assert_eq!(
            record
                .complete_run(
                    &definition,
                    "2026-12-06T16:01:01Z",
                    CompletionStatus::CompletedWithGaps,
                    Some("field unavailable".to_owned())
                )
                .expect("completed with gaps"),
            CompletionStatus::CompletedWithGaps
        );
        assert_eq!(
            record
                .completion_revisions
                .last()
                .and_then(|revision| revision.reason.as_deref()),
            Some("field unavailable")
        );
    }
}
