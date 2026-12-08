//! Constrained `Session_Log` selectors and stable observation references.
//!
//! A [`Selector`] is data from a schema-1 `Checklist_Definition`: a record
//! kind, an optional Probe, all-of JSON Pointer match rules, an optional stable
//! id pointer, context pointers, and one grouping mode. This module evaluates
//! that data without a script, regular-expression, `JSONPath`, or I/O layer.
//!
//! Resolution is deterministic:
//!
//! - `none` returns the latest matching record as a one-record group;
//! - `marker-interval` returns the matching records after the latest Marker,
//!   or after an explicitly selected Marker, as one ordered group;
//! - `field` groups matching records by the scalar at `group_pointer`, ordered
//!   by Probe (when the selector does not constrain it) and then group value.
//!
//! The complete [`ObservationReference`] adds the caller-supplied Session id
//! and stable selector id to a resolved group. No reference is created when no
//! record matches; this module never invents a Marker or `Probe_Snapshot` id.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};
use toml::Value as TomlValue;

use crate::companion_checklist::{ChecklistStep, ObservationSpec};
pub use crate::companion_checklist::{MatchRule, RECORD_KINDS, Selector, SelectorGroup};
use crate::session_log::{Record, RecordBody};

/// The stable, serializable join between a `Run_Record` and `Session_Log`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObservationReference {
    /// Session id from the attached `Session_Metadata`/header.
    pub session_id: String,
    /// Stable selector key from the checklist's selector map.
    pub selector: String,
    /// Probe that produced the referenced records.
    pub probe: String,
    /// `Session_Log` record kind shared by the referenced records.
    pub kind: String,
    /// Ordered record references. A `none` group has one; intervals and field
    /// groups may have many.
    pub records: Vec<ObservationRecord>,
    /// Marker associated with the observation, when one is available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker: Option<MarkerReference>,
    /// True when any referenced observation was read through an unverified
    /// `nmspy` layout during a build mismatch.
    pub layout_unverified: bool,
}

/// One record inside an [`ObservationReference`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObservationRecord {
    /// Strictly increasing `Session_Log` sequence number.
    pub seq: u64,
    /// 1-based line number in the supplied record sequence.
    pub line: usize,
    /// RFC 3339 timestamp from the record.
    pub t: String,
    /// Probe-specific snapshot, call, sample, or window id from `id_pointer`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    /// Scalar values copied from the declared context pointers. Keys are the
    /// exact pointer strings.
    pub context: BTreeMap<String, Value>,
}

impl ObservationRecord {
    /// Alias for callers that name the sequence explicitly.
    #[must_use]
    pub const fn sequence(&self) -> u64 {
        self.seq
    }

    /// Alias for callers that name the timestamp explicitly.
    #[must_use]
    pub fn timestamp(&self) -> &str {
        &self.t
    }

    /// Alias for the probe-specific stable id.
    #[must_use]
    pub const fn stable_id(&self) -> Option<&Value> {
        self.id.as_ref()
    }
}

/// The Marker associated with an [`ObservationReference`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerReference {
    pub seq: u64,
    pub line: usize,
    pub number: u64,
}

impl MarkerReference {
    /// Creates a Marker reference.
    #[must_use]
    pub const fn new(seq: u64, line: usize, number: u64) -> Self {
        Self { seq, line, number }
    }

    /// Extracts the stable Marker reference from a `marker` record.
    #[must_use]
    pub fn from_record(record: &Record, line: usize) -> Option<Self> {
        match &record.body {
            RecordBody::Marker { data } => Some(Self {
                seq: record.seq,
                line,
                number: data.number,
            }),
            _ => None,
        }
    }

    /// Alias for the Marker number.
    #[must_use]
    pub const fn stable_id(&self) -> u64 {
        self.number
    }
}

/// A matched record plus the id/context values declared by its selector.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedRecord {
    pub seq: u64,
    pub line: usize,
    pub t: String,
    pub probe: String,
    pub kind: String,
    pub id: Option<Value>,
    pub context: BTreeMap<String, Value>,
    pub layout_unverified: bool,
    /// The complete source record, retained so callers can inspect fields that
    /// were not copied into `id` or `context`.
    pub record: Record,
}

impl ResolvedRecord {
    /// Alias for callers that name the sequence explicitly.
    #[must_use]
    pub const fn sequence(&self) -> u64 {
        self.seq
    }

    /// Alias for callers that name the timestamp explicitly.
    #[must_use]
    pub fn timestamp(&self) -> &str {
        &self.t
    }

    /// Alias for the probe-specific stable id.
    #[must_use]
    pub const fn stable_id(&self) -> Option<&Value> {
        self.id.as_ref()
    }
}

/// One deterministic selector result. `none` produces one-record groups,
/// `marker-interval` produces at most one group, and `field` produces one
/// group per distinct grouping value.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedGroup {
    pub records: Vec<ResolvedRecord>,
    /// The scalar grouping value for `field` groups.
    pub group_value: Option<Value>,
    /// Marker associated with the group, when one is available.
    pub marker: Option<MarkerReference>,
    pub probe: String,
    pub kind: String,
    pub layout_unverified: bool,
}

impl ResolvedGroup {
    /// Builds the serializable reference for this resolved group.
    ///
    /// `selector_id` is the stable key in the checklist's selector map, not the
    /// human-readable selector label.
    #[must_use]
    pub fn reference(&self, session_id: &str, selector_id: &str) -> ObservationReference {
        ObservationReference {
            session_id: session_id.to_owned(),
            selector: selector_id.to_owned(),
            probe: self.probe.clone(),
            kind: self.kind.clone(),
            records: self
                .records
                .iter()
                .map(|record| ObservationRecord {
                    seq: record.seq,
                    line: record.line,
                    t: record.t.clone(),
                    id: record.id.clone(),
                    context: record.context.clone(),
                })
                .collect(),
            marker: self.marker.clone(),
            layout_unverified: self.layout_unverified,
        }
    }

    /// Alias for [`Self::reference`].
    #[must_use]
    pub fn observation_reference(
        &self,
        session_id: &str,
        selector_id: &str,
    ) -> ObservationReference {
        self.reference(session_id, selector_id)
    }

    /// True when this group contains no record.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Number of records in this group.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }
}

/// Convenience alias for callers that use the design's `Observation_Reference`
/// wording for an individual resolved record.
pub type ReferenceRecord = ObservationRecord;
/// Convenience alias for callers that use the design's shorter marker name.
pub type ObservationMarker = MarkerReference;
/// Convenience alias for a group of resolved records.
pub type ResolutionGroup = ResolvedGroup;

/// Caller-supplied identity used to turn a resolved group into an
/// [`ObservationReference`].
#[derive(Debug, Clone, Copy)]
pub struct ReferenceContext<'a> {
    pub session_id: &'a str,
    /// Stable key from the checklist's selector map.
    pub selector_id: &'a str,
    pub selector: &'a Selector,
}

impl<'a> ReferenceContext<'a> {
    #[must_use]
    pub const fn new(session_id: &'a str, selector_id: &'a str, selector: &'a Selector) -> Self {
        Self {
            session_id,
            selector_id,
            selector,
        }
    }
}

/// Which Marker starts a `marker-interval` resolution.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MarkerSelection {
    /// The latest Marker in the selector's Probe scope.
    #[default]
    Latest,
    /// The latest Marker with this sequence number.
    Sequence(u64),
    /// The latest Marker with this user-visible Marker number.
    Number(u64),
}

/// Alias for callers that use `Selector` wording for Marker selection.
pub type MarkerSelector = MarkerSelection;

/// Machine-readable reason a selector was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectorErrorKind {
    EmptySelectorId,
    EmptyLabel,
    UnsupportedKind { kind: String },
    EmptyProbe,
    InvalidPointer { pointer: String, reason: String },
    DuplicateContextPointer { pointer: String },
    MissingGroupPointer,
    UnexpectedGroupPointer,
    DuplicateMatchPointer { pointer: String },
    InvalidMatch { reason: String },
}

impl fmt::Display for SelectorErrorKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySelectorId => formatter.write_str("selector id is empty"),
            Self::EmptyLabel => formatter.write_str("label is empty"),
            Self::UnsupportedKind { kind } => {
                write!(formatter, "unsupported record kind `{kind}`")
            }
            Self::EmptyProbe => formatter.write_str("probe is empty"),
            Self::InvalidPointer { pointer, reason } => {
                write!(formatter, "invalid JSON Pointer `{pointer}`: {reason}")
            }
            Self::DuplicateContextPointer { pointer } => {
                write!(formatter, "duplicate context pointer `{pointer}`")
            }
            Self::MissingGroupPointer => {
                formatter.write_str("group_pointer is required for group = \"field\"")
            }
            Self::UnexpectedGroupPointer => {
                formatter.write_str("group_pointer is only valid with group = \"field\"")
            }
            Self::DuplicateMatchPointer { pointer } => {
                write!(formatter, "duplicate match pointer `{pointer}`")
            }
            Self::InvalidMatch { reason } => formatter.write_str(reason),
        }
    }
}

/// A selector validation failure with the stable selector id and field path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectorError {
    pub selector: String,
    pub field: String,
    pub kind: SelectorErrorKind,
}

impl SelectorError {
    fn new(selector: impl Into<String>, field: impl Into<String>, kind: SelectorErrorKind) -> Self {
        Self {
            selector: selector.into(),
            field: field.into(),
            kind,
        }
    }
}

impl fmt::Display for SelectorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.selector.is_empty() {
            write!(formatter, "[{}] {}", self.field, self.kind)
        } else {
            write!(
                formatter,
                "selector `{}` [{}] {}",
                self.selector, self.field, self.kind
            )
        }
    }
}

impl std::error::Error for SelectorError {}

/// Alias matching the design's selector-validation wording.
pub type SelectorValidationError = SelectorError;
/// Alias matching the design's selector-validation wording.
pub type SelectorValidationErrorKind = SelectorErrorKind;

/// Validates a selector whose stable map key is not available.
///
/// # Errors
///
/// Returns the first pointer, kind, match-rule, or grouping violation.
pub fn validate_selector(selector: &Selector) -> Result<(), SelectorError> {
    validate_named_selector("", selector)
}

/// Validates a selector with its stable map key.
///
/// The rules mirror schema-1 definition loading: RFC 6901 pointers, supported
/// `Session_Log` kinds, finite scalar literals, exactly one of `equals` or
/// `exists = true`, unique match/context pointers, and a `group_pointer` only
/// for `field` grouping.
///
/// # Errors
///
/// Returns the first validation failure with its field path.
#[allow(clippy::too_many_lines)]
pub fn validate_named_selector(
    selector_id: &str,
    selector: &Selector,
) -> Result<(), SelectorError> {
    if selector_id.trim().is_empty() && !selector_id.is_empty() {
        return Err(SelectorError::new(
            selector_id,
            "",
            SelectorErrorKind::EmptySelectorId,
        ));
    }
    if selector.label.trim().is_empty() {
        return Err(SelectorError::new(
            selector_id,
            "label",
            SelectorErrorKind::EmptyLabel,
        ));
    }
    if !RECORD_KINDS.contains(&selector.kind.as_str()) {
        return Err(SelectorError::new(
            selector_id,
            "kind",
            SelectorErrorKind::UnsupportedKind {
                kind: selector.kind.clone(),
            },
        ));
    }
    if let Some(probe) = &selector.probe
        && probe.trim().is_empty()
    {
        return Err(SelectorError::new(
            selector_id,
            "probe",
            SelectorErrorKind::EmptyProbe,
        ));
    }
    if let Some(pointer) = &selector.id_pointer {
        validate_pointer_field(selector_id, "id_pointer", pointer)?;
    }

    let mut context_pointers = std::collections::BTreeSet::new();
    for (index, pointer) in selector.context_pointers.iter().enumerate() {
        let field = format!("context_pointers[{index}]");
        validate_pointer_field(selector_id, &field, pointer)?;
        if !context_pointers.insert(pointer.as_str()) {
            return Err(SelectorError::new(
                selector_id,
                field,
                SelectorErrorKind::DuplicateContextPointer {
                    pointer: pointer.clone(),
                },
            ));
        }
    }

    match selector.group {
        SelectorGroup::Field => {
            let pointer = selector.group_pointer.as_deref().ok_or_else(|| {
                SelectorError::new(
                    selector_id,
                    "group_pointer",
                    SelectorErrorKind::MissingGroupPointer,
                )
            })?;
            validate_pointer_field(selector_id, "group_pointer", pointer)?;
        }
        SelectorGroup::None | SelectorGroup::MarkerInterval => {
            if selector.group_pointer.is_some() {
                return Err(SelectorError::new(
                    selector_id,
                    "group_pointer",
                    SelectorErrorKind::UnexpectedGroupPointer,
                ));
            }
        }
    }

    let mut match_pointers = std::collections::BTreeSet::new();
    for (index, rule) in selector.matches.iter().enumerate() {
        let field = format!("matches[{index}]");
        validate_pointer_field(selector_id, &format!("{field}.pointer"), &rule.pointer)?;
        if !match_pointers.insert(rule.pointer.as_str()) {
            return Err(SelectorError::new(
                selector_id,
                format!("{field}.pointer"),
                SelectorErrorKind::DuplicateMatchPointer {
                    pointer: rule.pointer.clone(),
                },
            ));
        }
        match (&rule.equals, rule.exists) {
            (Some(_), Some(_)) => {
                return Err(SelectorError::new(
                    selector_id,
                    field,
                    SelectorErrorKind::InvalidMatch {
                        reason: "exactly one of `equals` or `exists = true` is required".to_owned(),
                    },
                ));
            }
            (Some(literal), None) => validate_literal(selector_id, &field, literal)?,
            (None, Some(true)) => {}
            (None, Some(false)) => {
                return Err(SelectorError::new(
                    selector_id,
                    field,
                    SelectorErrorKind::InvalidMatch {
                        reason: "`exists` must be true when present".to_owned(),
                    },
                ));
            }
            (None, None) => {
                return Err(SelectorError::new(
                    selector_id,
                    field,
                    SelectorErrorKind::InvalidMatch {
                        reason: "one of `equals` or `exists = true` is required".to_owned(),
                    },
                ));
            }
        }
    }

    Ok(())
}

/// Alias for callers that name the stable selector key as an id.
///
/// # Errors
///
/// Returns the same validation error as [`validate_named_selector`].
pub fn validate_selector_id(selector_id: &str, selector: &Selector) -> Result<(), SelectorError> {
    validate_named_selector(selector_id, selector)
}

/// Validates one RFC 6901 JSON Pointer.
///
/// The empty pointer is valid and addresses the complete document. A non-empty
/// pointer must start with `/`; every `~` must be escaped as `~0` or `~1`.
///
/// # Errors
///
/// Returns the invalid pointer and its syntax reason.
pub fn validate_pointer(pointer: &str) -> Result<(), SelectorError> {
    validate_pointer_field("", "pointer", pointer)
}

fn validate_pointer_field(
    selector_id: &str,
    field: &str,
    pointer: &str,
) -> Result<(), SelectorError> {
    if pointer.is_empty() {
        return Ok(());
    }
    if !pointer.starts_with('/') {
        return Err(SelectorError::new(
            selector_id,
            field,
            SelectorErrorKind::InvalidPointer {
                pointer: pointer.to_owned(),
                reason: "a non-empty JSON Pointer must start with `/`".to_owned(),
            },
        ));
    }
    let mut chars = pointer.chars();
    while let Some(character) = chars.next() {
        match character {
            '~' => match chars.next() {
                Some('0' | '1') => {}
                _ => {
                    return Err(SelectorError::new(
                        selector_id,
                        field,
                        SelectorErrorKind::InvalidPointer {
                            pointer: pointer.to_owned(),
                            reason: "`~` must be escaped as `~0` or `~1`".to_owned(),
                        },
                    ));
                }
            },
            character if character <= '\u{1f}' || character == '\u{7f}' => {
                return Err(SelectorError::new(
                    selector_id,
                    field,
                    SelectorErrorKind::InvalidPointer {
                        pointer: pointer.to_owned(),
                        reason: "control characters are not allowed".to_owned(),
                    },
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate_literal(
    selector_id: &str,
    field: &str,
    literal: &TomlValue,
) -> Result<(), SelectorError> {
    let valid = match literal {
        TomlValue::String(_) | TomlValue::Integer(_) | TomlValue::Boolean(_) => true,
        TomlValue::Float(value) => value.is_finite(),
        TomlValue::Datetime(_) | TomlValue::Array(_) | TomlValue::Table(_) => false,
    };
    if valid {
        Ok(())
    } else {
        Err(SelectorError::new(
            selector_id,
            field,
            SelectorErrorKind::InvalidMatch {
                reason: "literal must be a finite string, integer, float, or boolean".to_owned(),
            },
        ))
    }
}

/// Returns every record that satisfies the selector's kind, Probe, and match
/// rules, without applying its grouping mode.
///
/// Line numbers are 1-based positions in the supplied record slice. Selector
/// ids and contexts are extracted according to the selector's pointers.
#[must_use]
pub fn matching_records(records: &[Record], selector: &Selector) -> Vec<ResolvedRecord> {
    if validate_selector(selector).is_err() {
        return Vec::new();
    }
    matching_records_unchecked(records, selector)
}

/// Alias for callers that want to emphasize that grouping is not applied.
#[must_use]
pub fn resolve_all(records: &[Record], selector: &Selector) -> Vec<ResolvedRecord> {
    matching_records(records, selector)
}

/// Resolves a selector into its deterministic groups.
///
/// - `none`: the latest matching record as a one-record group.
/// - `marker-interval`: one group containing every match after the latest
///   Marker in scope, or an empty vector when no Marker exists.
/// - `field`: one group per distinct scalar `group_pointer` value, ordered by
///   Probe when the selector leaves it unconstrained and then by value.
///
/// Records that lack a scalar `field` grouping value are not placed in a
/// group. No group is returned for an empty match set.
#[must_use]
pub fn resolve(records: &[Record], selector: &Selector) -> Vec<ResolvedGroup> {
    resolve_with_marker(records, selector, MarkerSelection::Latest)
}

/// Resolves a selector with an explicit Marker for `marker-interval` grouping.
/// The Marker selection is ignored by `none` and `field` modes.
#[must_use]
pub fn resolve_with_marker(
    records: &[Record],
    selector: &Selector,
    marker: MarkerSelection,
) -> Vec<ResolvedGroup> {
    if validate_selector(selector).is_err() {
        return Vec::new();
    }

    match selector.group {
        SelectorGroup::None => latest_none_group(records, selector).into_iter().collect(),
        SelectorGroup::MarkerInterval => marker_interval_group(records, selector, marker)
            .into_iter()
            .collect(),
        SelectorGroup::Field => field_groups(records, selector),
    }
}

/// Returns the latest record or group selected by the selector.
///
/// For `field` grouping this is the group containing the latest matching
/// record, not necessarily the greatest group value.
#[must_use]
pub fn latest(records: &[Record], selector: &Selector) -> Option<ResolvedGroup> {
    latest_with_marker(records, selector, MarkerSelection::Latest)
}

/// Latest-group form of [`resolve_with_marker`].
#[must_use]
pub fn latest_with_marker(
    records: &[Record],
    selector: &Selector,
    marker: MarkerSelection,
) -> Option<ResolvedGroup> {
    if validate_selector(selector).is_err() {
        return None;
    }
    match selector.group {
        SelectorGroup::None | SelectorGroup::MarkerInterval => {
            resolve_with_marker(records, selector, marker).pop()
        }
        SelectorGroup::Field => resolve_with_marker(records, selector, marker)
            .into_iter()
            .max_by_key(group_order_key),
    }
}

/// Resolves the latest/selected Marker interval directly.
///
/// This is useful for callers that already know the selector uses
/// `marker-interval`; it does not apply the selector's configured grouping
/// mode. The selected Marker is an exclusive lower bound.
#[must_use]
pub fn resolve_marker_interval(
    records: &[Record],
    selector: &Selector,
    marker: MarkerSelection,
) -> Option<ResolvedGroup> {
    if validate_selector(selector).is_err() {
        return None;
    }
    marker_interval_group(records, selector, marker)
}

/// Latest Marker interval for `selector`.
#[must_use]
pub fn latest_marker_interval(records: &[Record], selector: &Selector) -> Option<ResolvedGroup> {
    resolve_marker_interval(records, selector, MarkerSelection::Latest)
}

/// Builds complete references for every group selected by `selector`.
#[must_use]
pub fn resolve_references(
    records: &[Record],
    session_id: &str,
    selector_id: &str,
    selector: &Selector,
) -> Vec<ObservationReference> {
    resolve(records, selector)
        .iter()
        .map(|group| group.reference(session_id, selector_id))
        .collect()
}

/// Builds complete references using an explicit Marker selection.
#[must_use]
pub fn resolve_references_with_marker(
    records: &[Record],
    session_id: &str,
    selector_id: &str,
    selector: &Selector,
    marker: MarkerSelection,
) -> Vec<ObservationReference> {
    resolve_with_marker(records, selector, marker)
        .iter()
        .map(|group| group.reference(session_id, selector_id))
        .collect()
}

/// Builds the latest complete [`ObservationReference`], if any record matches.
#[must_use]
pub fn latest_reference(
    records: &[Record],
    session_id: &str,
    selector_id: &str,
    selector: &Selector,
) -> Option<ObservationReference> {
    latest(records, selector).map(|group| group.reference(session_id, selector_id))
}

/// Builds the latest complete reference with an explicit Marker selection.
#[must_use]
pub fn latest_reference_with_marker(
    records: &[Record],
    session_id: &str,
    selector_id: &str,
    selector: &Selector,
    marker: MarkerSelection,
) -> Option<ObservationReference> {
    latest_with_marker(records, selector, marker)
        .map(|group| group.reference(session_id, selector_id))
}

/// Context-based form of [`resolve_references`].
#[must_use]
pub fn resolve_with_context(
    records: &[Record],
    context: ReferenceContext<'_>,
) -> Vec<ObservationReference> {
    resolve_references(
        records,
        context.session_id,
        context.selector_id,
        context.selector,
    )
}

/// Context-based form of [`latest_reference`].
#[must_use]
pub fn latest_with_context(
    records: &[Record],
    context: ReferenceContext<'_>,
) -> Option<ObservationReference> {
    latest_reference(
        records,
        context.session_id,
        context.selector_id,
        context.selector,
    )
}

/// Returns true when `record` satisfies the selector's kind, Probe, and
/// all-of match rules. Grouping is not considered.
#[must_use]
pub fn record_matches(record: &Record, selector: &Selector) -> bool {
    if validate_selector(selector).is_err() {
        return false;
    }
    let Some(value) = record_json(record) else {
        return false;
    };
    record_value_matches(record, &value, selector)
}

/// Alias for [`record_matches`].
#[must_use]
pub fn matches_selector(record: &Record, selector: &Selector) -> bool {
    record_matches(record, selector)
}

/// Compares a JSON scalar with a TOML literal using the selector's literal
/// equality rules. Arrays, objects, and type mismatches never match.
#[must_use]
pub fn literal_matches(value: &Value, literal: &TomlValue) -> bool {
    match literal {
        TomlValue::String(expected) => value.as_str() == Some(expected.as_str()),
        TomlValue::Integer(expected) => value.as_i64() == Some(*expected),
        TomlValue::Float(expected) => {
            expected.is_finite()
                && value
                    .as_number()
                    .is_some_and(|number| number.is_f64() && number.as_f64() == Some(*expected))
        }
        TomlValue::Boolean(expected) => value.as_bool() == Some(*expected),
        TomlValue::Datetime(_) | TomlValue::Array(_) | TomlValue::Table(_) => false,
    }
}

fn matching_records_unchecked(records: &[Record], selector: &Selector) -> Vec<ResolvedRecord> {
    records
        .iter()
        .enumerate()
        .filter_map(|(index, record)| {
            let value = record_json(record)?;
            if !record_value_matches(record, &value, selector) {
                return None;
            }
            Some(resolved_record(index + 1, record, &value, selector))
        })
        .collect()
}

fn latest_none_group(records: &[Record], selector: &Selector) -> Option<ResolvedGroup> {
    let latest = matching_records_unchecked(records, selector)
        .into_iter()
        .max_by_key(|record| (record.seq, record.line))?;
    Some(build_group(
        records,
        selector,
        vec![latest],
        None,
        None,
        None,
    ))
}

fn marker_interval_group(
    records: &[Record],
    selector: &Selector,
    selection: MarkerSelection,
) -> Option<ResolvedGroup> {
    let marker_index = find_marker(records, selector.probe.as_deref(), selection)?;
    marker_interval_group_at(records, selector, marker_index)
}

fn marker_interval_group_at(
    records: &[Record],
    selector: &Selector,
    marker_index: usize,
) -> Option<ResolvedGroup> {
    let marker_record = records.get(marker_index)?;
    let marker = MarkerReference::from_record(marker_record, marker_index + 1)?;
    let marker_probe = selector
        .probe
        .clone()
        .unwrap_or_else(|| marker_record.probe.clone());

    let selected = matching_records_unchecked(records, selector)
        .into_iter()
        .filter(|candidate| {
            candidate.line > marker_index + 1
                && (selector.probe.is_some() || candidate.probe == marker_probe)
        })
        .collect::<Vec<_>>();
    if selected.is_empty() {
        return None;
    }

    Some(build_group(
        records,
        selector,
        selected,
        None,
        Some(marker),
        Some(marker_probe),
    ))
}

fn field_groups(records: &[Record], selector: &Selector) -> Vec<ResolvedGroup> {
    let Some(group_pointer) = selector.group_pointer.as_deref() else {
        return Vec::new();
    };

    // Keep the Probe in the key when the selector does not constrain it, so a
    // reference never merges records from different Probes.
    let mut grouped: BTreeMap<(String, GroupKey), Vec<ResolvedRecord>> = BTreeMap::new();
    for (index, record) in records.iter().enumerate() {
        let Some(value) = record_json(record) else {
            continue;
        };
        if !record_value_matches(record, &value, selector) {
            continue;
        }
        let Some(group_value) = value.pointer(group_pointer).and_then(GroupKey::from_value) else {
            continue;
        };
        let probe = if selector.probe.is_some() {
            String::new()
        } else {
            record.probe.clone()
        };
        grouped
            .entry((probe, group_value))
            .or_default()
            .push(resolved_record(index + 1, record, &value, selector));
    }

    grouped
        .into_iter()
        .map(|((probe, group), group_records)| {
            let probe_hint = if selector.probe.is_none() {
                Some(probe)
            } else {
                None
            };
            build_group(
                records,
                selector,
                group_records,
                Some(group.to_value()),
                None,
                probe_hint,
            )
        })
        .collect()
}

fn build_group(
    all_records: &[Record],
    selector: &Selector,
    records: Vec<ResolvedRecord>,
    group_value: Option<Value>,
    marker_hint: Option<MarkerReference>,
    probe_hint: Option<String>,
) -> ResolvedGroup {
    let probe = selector
        .probe
        .clone()
        .or(probe_hint)
        .or_else(|| records.first().map(|record| record.probe.clone()))
        .unwrap_or_default();
    let kind = selector.kind.clone();
    let layout_unverified = records.iter().any(|record| record.layout_unverified);
    let marker = marker_hint.or_else(|| {
        let last = records.last()?;
        if let Some(marker) = MarkerReference::from_record(&last.record, last.line) {
            return Some(marker);
        }
        let marker_index = latest_marker_before(all_records, last.seq, Some(&probe))?;
        MarkerReference::from_record(&all_records[marker_index], marker_index + 1)
    });

    ResolvedGroup {
        records,
        group_value,
        marker,
        probe,
        kind,
        layout_unverified,
    }
}

fn latest_marker_before(records: &[Record], seq: u64, probe: Option<&str>) -> Option<usize> {
    records
        .iter()
        .enumerate()
        .filter(|(_, record)| record.seq < seq)
        .filter(|(_, record)| probe.is_none_or(|probe| record.probe == probe))
        .filter(|(_, record)| matches!(record.body, RecordBody::Marker { .. }))
        .max_by_key(|(index, record)| (record.seq, *index))
        .map(|(index, _)| index)
}

fn find_marker(
    records: &[Record],
    probe: Option<&str>,
    selection: MarkerSelection,
) -> Option<usize> {
    records
        .iter()
        .enumerate()
        .filter(|(_, record)| probe.is_none_or(|probe| record.probe == probe))
        .filter(|(_, record)| matches!(record.body, RecordBody::Marker { .. }))
        .filter(|(_, record)| match selection {
            MarkerSelection::Latest => true,
            MarkerSelection::Sequence(seq) => record.seq == seq,
            MarkerSelection::Number(number) => {
                matches!(&record.body, RecordBody::Marker { data } if data.number == number)
            }
        })
        .max_by_key(|(index, record)| (record.seq, *index))
        .map(|(index, _)| index)
}

fn group_order_key(group: &ResolvedGroup) -> (u64, usize) {
    group
        .records
        .iter()
        .map(|record| (record.seq, record.line))
        .max()
        .unwrap_or((0, 0))
}

fn resolved_record(
    line: usize,
    record: &Record,
    value: &Value,
    selector: &Selector,
) -> ResolvedRecord {
    let id = selector
        .id_pointer
        .as_deref()
        .and_then(|pointer| value.pointer(pointer))
        .filter(|value| is_scalar(value))
        .cloned();
    let mut context = BTreeMap::new();
    for pointer in &selector.context_pointers {
        if let Some(value) = value.pointer(pointer)
            && is_scalar(value)
        {
            context.insert(pointer.clone(), value.clone());
        }
    }
    let layout_unverified = matches!(
        &record.body,
        RecordBody::Observation {
            layout_unverified: Some(true),
            ..
        }
    );

    ResolvedRecord {
        seq: record.seq,
        line,
        t: record.t.clone(),
        probe: record.probe.clone(),
        kind: record.body.kind_name().to_owned(),
        id,
        context,
        layout_unverified,
        record: record.clone(),
    }
}

fn record_json(record: &Record) -> Option<Value> {
    serde_json::to_value(record).ok()
}

fn record_value_matches(record: &Record, value: &Value, selector: &Selector) -> bool {
    if record.body.kind_name() != selector.kind {
        return false;
    }
    if let Some(probe) = &selector.probe
        && record.probe != *probe
    {
        return false;
    }
    selector.matches.iter().all(|rule| {
        let Some(value) = value.pointer(&rule.pointer) else {
            return false;
        };
        match (&rule.equals, rule.exists) {
            (Some(literal), None) => literal_matches(value, literal),
            (None, Some(true)) => true,
            _ => false,
        }
    })
}

const fn is_scalar(value: &Value) -> bool {
    matches!(
        value,
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)
    )
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum GroupKey {
    Null,
    Bool(bool),
    Number(NumberKey),
    String(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum NumberKey {
    Negative(i64),
    Positive(u64),
    Float(u64),
}

impl GroupKey {
    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Null => Some(Self::Null),
            Value::Bool(value) => Some(Self::Bool(*value)),
            Value::String(value) => Some(Self::String(value.clone())),
            Value::Number(number) => Some(Self::Number(NumberKey::from_number(number))),
            Value::Array(_) | Value::Object(_) => None,
        }
    }

    fn to_value(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(value) => Value::Bool(*value),
            Self::String(value) => Value::String(value.clone()),
            Self::Number(NumberKey::Negative(value)) => Value::Number((*value).into()),
            Self::Number(NumberKey::Positive(value)) => Value::Number((*value).into()),
            Self::Number(NumberKey::Float(bits)) => {
                Number::from_f64(f64::from_bits(*bits)).map_or(Value::Null, Value::Number)
            }
        }
    }
}

impl NumberKey {
    fn from_number(number: &Number) -> Self {
        if let Some(value) = number.as_i64()
            && value < 0
        {
            return Self::Negative(value);
        }
        if let Some(value) = number.as_u64() {
            return Self::Positive(value);
        }
        let value = number.as_f64().unwrap_or(0.0);
        let normalized = if value == 0.0 { 0.0 } else { value };
        Self::Float(normalized.to_bits())
    }
}

/// Extracts the session id from the first valid-looking header in `records`.
///
/// Resolution itself does not guess an id: callers pass it explicitly to the
/// reference builders. This helper is convenient for records that include the
/// `Session_Header`.
#[must_use]
pub fn session_id(records: &[Record]) -> Option<&str> {
    records.iter().find_map(|record| match &record.body {
        RecordBody::Header { session_id, .. } => Some(session_id.as_str()),
        _ => None,
    })
}

/// Returns the id/context map keys as a plain JSON object, useful for callers
/// that persist context directly.
#[must_use]
pub fn context_object(context: &BTreeMap<String, Value>) -> Map<String, Value> {
    context
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

// ---------------------------------------------------------------------------
// Observation resolution (Requirement 7.2, 7.4-7.8 and 15.4)
// ---------------------------------------------------------------------------

/// The exact user-facing text used when no game-produced observation exists.
///
/// No API in this section allocates, increments, or reserves a Marker or
/// `Probe_Snapshot` number. A number comes only from an existing record.
pub const NONE_OBSERVED: &str = "none observed";

/// An observed value or the explicit absence of one.
///
/// This is the preferred return type for UI-facing latest-observation calls:
/// it makes `none observed` a first-class result instead of inviting callers to
/// invent a placeholder number.
#[derive(Debug, Clone, PartialEq)]
pub enum ObservationAvailability<T> {
    Observed(T),
    NoneObserved,
}

impl<T> ObservationAvailability<T> {
    /// Creates the explicit absence value.
    #[must_use]
    pub const fn none_observed() -> Self {
        Self::NoneObserved
    }

    /// True when no record was observed.
    #[must_use]
    pub const fn is_none_observed(&self) -> bool {
        matches!(self, Self::NoneObserved)
    }

    /// True when a record was observed.
    #[must_use]
    pub const fn is_observed(&self) -> bool {
        matches!(self, Self::Observed(_))
    }

    /// Borrows the observed value, if any.
    #[must_use]
    pub const fn as_observed(&self) -> Option<&T> {
        match self {
            Self::Observed(value) => Some(value),
            Self::NoneObserved => None,
        }
    }

    /// Converts to the observed value without synthesizing a placeholder.
    #[must_use]
    pub fn into_option(self) -> Option<T> {
        match self {
            Self::Observed(value) => Some(value),
            Self::NoneObserved => None,
        }
    }

    /// Text for the availability state. Absence is exactly `none observed`.
    #[must_use]
    pub const fn status_text(&self) -> &'static str {
        match self {
            Self::Observed(_) => "observed",
            Self::NoneObserved => NONE_OBSERVED,
        }
    }
}

impl<T> fmt::Display for ObservationAvailability<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.status_text())
    }
}

impl<T> From<Option<T>> for ObservationAvailability<T> {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::NoneObserved, Self::Observed)
    }
}

/// A Marker observed in the `Session_Log`, with the display fields needed by
/// the latest-Marker view and marker/snapshot mismatch checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerObservation {
    pub seq: u64,
    pub line: usize,
    pub t: String,
    pub probe: String,
    /// Always `marker`; retained so a caller cannot confuse this with a
    /// `Probe_Snapshot`.
    pub kind: String,
    pub number: u64,
}

impl MarkerObservation {
    fn from_record(record: &Record, line: usize) -> Option<Self> {
        match &record.body {
            RecordBody::Marker { data } => Some(Self {
                seq: record.seq,
                line,
                t: record.t.clone(),
                probe: record.probe.clone(),
                kind: record.body.kind_name().to_owned(),
                number: data.number,
            }),
            _ => None,
        }
    }

    /// Stable sequence/line/number reference used by interval context.
    #[must_use]
    pub const fn reference(&self) -> MarkerReference {
        MarkerReference::new(self.seq, self.line, self.number)
    }

    /// Alias for [`Self::reference`].
    #[must_use]
    pub const fn marker_reference(&self) -> MarkerReference {
        self.reference()
    }

    /// Alias for callers that name the sequence explicitly.
    #[must_use]
    pub const fn sequence(&self) -> u64 {
        self.seq
    }

    /// Alias for callers that name the timestamp explicitly.
    #[must_use]
    pub fn timestamp(&self) -> &str {
        &self.t
    }

    /// Alias for the game-produced Marker number.
    #[must_use]
    pub const fn stable_id(&self) -> u64 {
        self.number
    }
}

impl PartialEq<MarkerReference> for MarkerObservation {
    fn eq(&self, other: &MarkerReference) -> bool {
        self.seq == other.seq && self.line == other.line && self.number == other.number
    }
}

impl PartialEq<MarkerObservation> for MarkerReference {
    fn eq(&self, other: &MarkerObservation) -> bool {
        other == self
    }
}

/// Resolves the latest Marker independently of any `Probe_Snapshot`.
///
/// `probe` limits the Marker scope when supplied. No Marker means `None`; no
/// number is generated.
#[must_use]
pub fn latest_marker(records: &[Record], probe: Option<&str>) -> Option<MarkerObservation> {
    let index = find_marker(records, probe, MarkerSelection::Latest)?;
    MarkerObservation::from_record(records.get(index)?, index + 1)
}

/// Latest-Marker reference without the timestamp/Probe display fields.
#[must_use]
pub fn latest_marker_reference(records: &[Record], probe: Option<&str>) -> Option<MarkerReference> {
    latest_marker(records, probe).map(|marker| marker.reference())
}

/// UI-facing latest Marker with an explicit `none observed` state.
#[must_use]
pub fn latest_marker_availability(
    records: &[Record],
    probe: Option<&str>,
) -> ObservationAvailability<MarkerObservation> {
    latest_marker(records, probe).into()
}

/// Resolves the latest `Probe_Snapshot` using the active step's selector.
///
/// This call is independent of [`latest_marker`]. For `none` and `field`
/// selectors it does not require a Marker at all. A `marker-interval` selector
/// keeps its declared interval semantics, so its sequence is only defined
/// when a Marker exists.
#[must_use]
pub fn latest_snapshot(records: &[Record], selector: &Selector) -> Option<ResolvedGroup> {
    latest(records, selector)
}

/// Alias for [`latest_snapshot`] using the design's `Probe_Snapshot` term.
#[must_use]
pub fn latest_probe_snapshot(records: &[Record], selector: &Selector) -> Option<ResolvedGroup> {
    latest_snapshot(records, selector)
}

/// Latest snapshot reference, when the selector matched a record.
#[must_use]
pub fn latest_snapshot_reference(
    records: &[Record],
    session_id: &str,
    selector_id: &str,
    selector: &Selector,
) -> Option<ObservationReference> {
    latest_snapshot(records, selector).map(|group| group.reference(session_id, selector_id))
}

/// UI-facing latest snapshot with an explicit `none observed` state.
#[must_use]
pub fn latest_snapshot_availability(
    records: &[Record],
    selector: &Selector,
) -> ObservationAvailability<ResolvedGroup> {
    latest_snapshot(records, selector).into()
}

/// The latest Marker and latest `Probe_Snapshot`, resolved independently.
#[derive(Debug, Clone, PartialEq)]
pub struct LatestObservations {
    pub marker: ObservationAvailability<MarkerObservation>,
    pub snapshot: ObservationAvailability<ResolvedGroup>,
}

/// Resolves both latest observations without one gating the other.
#[must_use]
pub fn latest_observations(
    records: &[Record],
    marker_probe: Option<&str>,
    snapshot_selector: &Selector,
) -> LatestObservations {
    LatestObservations {
        marker: latest_marker_availability(records, marker_probe),
        snapshot: latest_snapshot_availability(records, snapshot_selector),
    }
}

/// The result of checking a checklist expected id against observed ids.
#[derive(Debug, Clone, PartialEq)]
pub enum ExpectedIdCheck {
    /// The step did not declare an expected id.
    NotDeclared,
    /// At least one observed id equals the expected id.
    Match,
    /// An id was expected but no record exposed one.
    MissingObservedId,
    /// Observed ids exist but none equals the expected id.
    Mismatch { expected: Value, observed: Value },
}

impl ExpectedIdCheck {
    /// True when no expectation exists or the expectation is satisfied.
    #[must_use]
    pub const fn is_satisfied(&self) -> bool {
        matches!(self, Self::NotDeclared | Self::Match)
    }

    /// True when an expected id was present but did not match.
    #[must_use]
    pub const fn is_mismatch(&self) -> bool {
        matches!(self, Self::Mismatch { .. })
    }

    /// Stable text for callers that do not need the payload.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::NotDeclared => "not-declared",
            Self::Match => "match",
            Self::MissingObservedId => "missing-observed-id",
            Self::Mismatch { .. } => "mismatch",
        }
    }
}

/// A checklist expectation, kept separate from user-entered `Step_Field`s.
///
/// This type intentionally has no user-field value, provenance, or UI state.
/// Expected observations must never auto-fill a user UI field.
#[derive(Debug, Clone, PartialEq)]
pub struct ExpectedObservation {
    /// Stable selector id from the step's `ObservationSpec`.
    pub selector: String,
    /// Minimum number of matching records required by the checklist.
    pub min_count: u32,
    /// Expected Probe-specific id converted from the TOML literal.
    pub expected_id: Option<Value>,
}

impl ExpectedObservation {
    /// Copies only checklist expectations; no observed/user value is included.
    #[must_use]
    pub fn from_spec(spec: &ObservationSpec) -> Self {
        Self {
            selector: spec.selector.clone(),
            min_count: spec.min_count,
            expected_id: spec.expected_id.as_ref().and_then(toml_literal_to_json),
        }
    }

    /// True when the step declared an expected id.
    #[must_use]
    pub const fn has_expected_id(&self) -> bool {
        self.expected_id.is_some()
    }

    /// Checks the expectation against one candidate group.
    #[must_use]
    pub fn check_group(&self, group: &ResolvedGroup) -> ExpectedIdCheck {
        expected_id_check_for_group(group, self.expected_id.as_ref())
    }
}

/// Returns all expectations declared by a step, in declaration order.
#[must_use]
pub fn expected_observations(step: &ChecklistStep) -> Vec<ExpectedObservation> {
    step.observations
        .iter()
        .map(ExpectedObservation::from_spec)
        .collect()
}

/// Converts a TOML expected-id literal to its JSON comparison value.
fn toml_literal_to_json(literal: &TomlValue) -> Option<Value> {
    match literal {
        TomlValue::String(value) => Some(Value::String(value.clone())),
        TomlValue::Integer(value) => Some(Value::Number((*value).into())),
        TomlValue::Float(value) => {
            if value.is_finite() {
                Number::from_f64(*value).map(Value::Number)
            } else {
                None
            }
        }
        TomlValue::Boolean(value) => Some(Value::Bool(*value)),
        TomlValue::Datetime(_) | TomlValue::Array(_) | TomlValue::Table(_) => None,
    }
}

/// Scalar equality between an observed JSON id and a TOML-derived expected id.
fn expected_json_matches(observed: &Value, expected: &Value) -> bool {
    match expected {
        Value::String(expected) => observed.as_str() == Some(expected.as_str()),
        Value::Bool(expected) => observed.as_bool() == Some(*expected),
        Value::Number(expected) => {
            if expected.is_f64() {
                matches!(
                    observed,
                    Value::Number(number)
                        if number.is_f64() && number.as_f64() == expected.as_f64()
                )
            } else {
                expected
                    .as_i64()
                    .is_some_and(|expected| observed.as_i64() == Some(expected))
            }
        }
        Value::Null | Value::Array(_) | Value::Object(_) => false,
    }
}

/// Checks a candidate group's observed ids against the expected id.
///
/// A group satisfies an expected id when any member carries that id. This
/// matches a marker-interval sequence containing the expected sample/call,
/// while a `none` group contains exactly one record and therefore one id.
#[must_use]
pub fn expected_id_check_for_group(
    group: &ResolvedGroup,
    expected_id: Option<&Value>,
) -> ExpectedIdCheck {
    let Some(expected) = expected_id else {
        return ExpectedIdCheck::NotDeclared;
    };

    let mut first_observed = None;
    for record in &group.records {
        let Some(observed) = record.id.as_ref() else {
            continue;
        };
        if first_observed.is_none() {
            first_observed = Some(observed);
        }
        if expected_json_matches(observed, expected) {
            return ExpectedIdCheck::Match;
        }
    }

    match first_observed {
        None => ExpectedIdCheck::MissingObservedId,
        Some(observed) => ExpectedIdCheck::Mismatch {
            expected: expected.clone(),
            observed: observed.clone(),
        },
    }
}

/// Convenience form that reads the expected id from a checklist literal.
#[must_use]
pub fn expected_id_check(
    observed: Option<&Value>,
    expected: Option<&TomlValue>,
) -> ExpectedIdCheck {
    let Some(expected) = expected.and_then(toml_literal_to_json) else {
        return ExpectedIdCheck::NotDeclared;
    };
    match observed {
        None => ExpectedIdCheck::MissingObservedId,
        Some(observed) if expected_json_matches(observed, &expected) => ExpectedIdCheck::Match,
        Some(observed) => ExpectedIdCheck::Mismatch {
            expected,
            observed: observed.clone(),
        },
    }
}

/// True when an observed id satisfies an optional TOML expected-id literal.
#[must_use]
pub fn expected_id_matches(observed: Option<&Value>, expected: &TomlValue) -> bool {
    matches!(
        expected_id_check(observed, Some(expected)),
        ExpectedIdCheck::Match
    )
}

/// All matching targets for a step, before any caller choice.
///
/// - `none`: every matching record is a separate one-record candidate;
/// - `marker-interval`: the selected/current Marker's sequence is the single
///   candidate (or no candidate when the interval has no match);
/// - `field`: every group is a candidate.
///
/// When `expected_id` is supplied, only candidates that contain that id are
/// retained. The function never collapses an ambiguous result to one target.
#[must_use]
pub fn plausible_candidates(
    records: &[Record],
    selector: &Selector,
    expected_id: Option<&TomlValue>,
    marker: MarkerSelection,
) -> Vec<ResolvedGroup> {
    if validate_selector(selector).is_err() {
        return Vec::new();
    }

    let expected = expected_id.and_then(toml_literal_to_json);
    let candidates = match selector.group {
        SelectorGroup::None => matching_records_unchecked(records, selector)
            .into_iter()
            .map(|record| build_group(records, selector, vec![record], None, None, None))
            .collect(),
        SelectorGroup::MarkerInterval => marker_interval_group(records, selector, marker)
            .into_iter()
            .collect(),
        SelectorGroup::Field => field_groups(records, selector),
    };

    candidates
        .into_iter()
        .filter(|group| {
            !group.is_empty()
                && expected_id_check_for_group(group, expected.as_ref()).is_satisfied()
        })
        .collect()
}

/// Plausible candidates for one `ObservationSpec`.
#[must_use]
pub fn plausible_candidates_for_spec(
    records: &[Record],
    spec: &ObservationSpec,
    selector: &Selector,
    marker: MarkerSelection,
) -> Vec<ResolvedGroup> {
    plausible_candidates(records, selector, spec.expected_id.as_ref(), marker)
}

/// Plausible candidates as complete `Observation_Reference`s.
#[must_use]
pub fn plausible_candidate_references(
    records: &[Record],
    session_id: &str,
    selector_id: &str,
    selector: &Selector,
    expected_id: Option<&TomlValue>,
    marker: MarkerSelection,
) -> Vec<ObservationReference> {
    plausible_candidates(records, selector, expected_id, marker)
        .iter()
        .map(|group| group.reference(session_id, selector_id))
        .collect()
}

/// The caller-facing resolution of plausible targets.
///
/// Multiple targets remain [`CandidateResolution::Ambiguous`]; this type has
/// no "pick the first" operation.
#[derive(Debug, Clone, PartialEq)]
pub enum CandidateResolution {
    NoneObserved,
    Unique(ResolvedGroup),
    Ambiguous(Vec<ResolvedGroup>),
}

/// Alias matching the requirement's "plausible target" wording.
pub type PlausibleResolution = CandidateResolution;

impl CandidateResolution {
    /// Builds a resolution without silently choosing among multiple targets.
    #[must_use]
    pub fn from_candidates(candidates: Vec<ResolvedGroup>) -> Self {
        let mut candidates = candidates
            .into_iter()
            .filter(|candidate| !candidate.is_empty())
            .collect::<Vec<_>>();
        match candidates.len() {
            0 => Self::NoneObserved,
            1 => Self::Unique(candidates.pop().unwrap_or_else(|| unreachable!())),
            _ => Self::Ambiguous(candidates),
        }
    }

    /// All candidates, including every member of an ambiguous result.
    #[must_use]
    pub fn candidates(&self) -> &[ResolvedGroup] {
        match self {
            Self::NoneObserved => &[],
            Self::Unique(group) => std::slice::from_ref(group),
            Self::Ambiguous(groups) => groups,
        }
    }

    /// True when no target was observed.
    #[must_use]
    pub const fn is_none_observed(&self) -> bool {
        matches!(self, Self::NoneObserved)
    }

    /// True when caller selection or an unresolved association is required.
    #[must_use]
    pub const fn is_ambiguous(&self) -> bool {
        matches!(self, Self::Ambiguous(_))
    }

    /// Returns the only target when there is exactly one.
    #[must_use]
    pub fn into_unique(self) -> Option<ResolvedGroup> {
        match self {
            Self::Unique(group) => Some(group),
            Self::NoneObserved | Self::Ambiguous(_) => None,
        }
    }

    /// Text that keeps `none observed` distinct from ambiguity.
    #[must_use]
    pub const fn status_text(&self) -> &'static str {
        match self {
            Self::NoneObserved => NONE_OBSERVED,
            Self::Unique(_) => "observed",
            Self::Ambiguous(_) => "multiple plausible targets",
        }
    }
}

impl fmt::Display for CandidateResolution {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.status_text())
    }
}

/// Resolves plausible targets for one selector/expectation pair.
#[must_use]
pub fn resolve_plausible_candidates(
    records: &[Record],
    selector: &Selector,
    expected_id: Option<&TomlValue>,
    marker: MarkerSelection,
) -> CandidateResolution {
    CandidateResolution::from_candidates(plausible_candidates(
        records,
        selector,
        expected_id,
        marker,
    ))
}

/// Per-step candidate list. `expected` carries checklist values only; it is
/// deliberately separate from the user-entered `Step_Field` model.
#[derive(Debug, Clone, PartialEq)]
pub struct StepObservationCandidates {
    pub step_id: String,
    pub expected: ExpectedObservation,
    pub selector_label: String,
    /// False when a definition references a selector id that is not present.
    pub selector_found: bool,
    pub candidates: Vec<ResolvedGroup>,
}

impl StepObservationCandidates {
    /// Caller-facing resolution for this expectation.
    #[must_use]
    pub fn resolution(&self) -> CandidateResolution {
        CandidateResolution::from_candidates(self.candidates.clone())
    }

    /// All candidates with complete references.
    #[must_use]
    pub fn references(&self, session_id: &str) -> Vec<ObservationReference> {
        self.candidates
            .iter()
            .map(|group| group.reference(session_id, &self.expected.selector))
            .collect()
    }

    /// Expected-id checks for every candidate, in candidate order.
    #[must_use]
    pub fn expected_id_checks(&self) -> Vec<ExpectedIdCheck> {
        self.candidates
            .iter()
            .map(|group| self.expected.check_group(group))
            .collect()
    }

    /// True when this expectation has no observed target.
    #[must_use]
    pub fn is_none_observed(&self) -> bool {
        self.candidates.is_empty()
    }
}

/// Resolves every observation expectation declared by `step`.
///
/// Missing selector ids produce an explicit empty candidate list rather than a
/// substitute selector. The result contains no user field values.
#[must_use]
pub fn plausible_for_step(
    records: &[Record],
    step: &ChecklistStep,
    selectors: &BTreeMap<String, Selector>,
    marker: MarkerSelection,
) -> Vec<StepObservationCandidates> {
    step.observations
        .iter()
        .map(|spec| {
            let selector = selectors.get(&spec.selector);
            StepObservationCandidates {
                step_id: step.id.clone(),
                expected: ExpectedObservation::from_spec(spec),
                selector_label: selector
                    .map_or_else(String::new, |selector| selector.label.clone()),
                selector_found: selector.is_some(),
                candidates: selector.map_or_else(Vec::new, |selector| {
                    plausible_candidates_for_spec(records, spec, selector, marker)
                }),
            }
        })
        .collect()
}

/// Returns one ordered marker-interval sequence per in-scope Marker.
///
/// Each sequence uses the same exclusive lower bound as
/// [`resolve_marker_interval`] and keeps the selected Marker attached. Empty
/// intervals are omitted. This is useful for reviewing candidate intervals
/// without silently selecting one.
#[must_use]
pub fn marker_interval_sequences(records: &[Record], selector: &Selector) -> Vec<ResolvedGroup> {
    if validate_selector(selector).is_err() {
        return Vec::new();
    }
    records
        .iter()
        .enumerate()
        .filter(|(_, record)| matches!(record.body, RecordBody::Marker { .. }))
        .filter(|(_, record)| {
            selector
                .probe
                .as_ref()
                .is_none_or(|probe| record.probe == *probe)
        })
        .filter_map(|(index, _)| marker_interval_group_at(records, selector, index))
        .collect()
}

/// Alias for [`resolve_marker_interval`] using the sequence wording.
#[must_use]
pub fn marker_interval_sequence(
    records: &[Record],
    selector: &Selector,
    marker: MarkerSelection,
) -> Option<ResolvedGroup> {
    resolve_marker_interval(records, selector, marker)
}

/// The kind of marker/snapshot mismatch retained as an anomaly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ObservationAnomalyKind {
    /// The Marker is not before the snapshot in sequence order.
    MarkerSnapshotOrder,
    /// Sequence order and timestamp order disagree about which came first.
    MarkerSnapshotTimestamp,
    /// Records inside a snapshot sequence are not in log/timestamp order.
    SnapshotOrder,
    /// The checklist expected an id that no candidate carries.
    ExpectedIdMismatch,
    /// The checklist expected an id but the candidate exposes no id.
    ExpectedIdMissing,
}

impl ObservationAnomalyKind {
    /// Stable machine-readable text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MarkerSnapshotOrder => "marker-snapshot-order",
            Self::MarkerSnapshotTimestamp => "marker-snapshot-timestamp",
            Self::SnapshotOrder => "snapshot-order",
            Self::ExpectedIdMismatch => "expected-id-mismatch",
            Self::ExpectedIdMissing => "expected-id-missing",
        }
    }
}

/// An observation anomaly that retains both Marker and snapshot references.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObservationAnomaly {
    pub kind: ObservationAnomalyKind,
    pub description: String,
    /// Marker side of the mismatch, when a Marker was part of the check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker: Option<MarkerReference>,
    /// Snapshot side of the mismatch, with its original records preserved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<ObservationReference>,
}

impl ObservationAnomaly {
    /// True when both references are present, as required for marker/snapshot
    /// order and timestamp mismatches.
    #[must_use]
    pub const fn has_both_references(&self) -> bool {
        self.marker.is_some() && self.snapshot.is_some()
    }
}

/// A parsed RFC 3339 timestamp used only for ordering comparisons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct TimestampKey {
    epoch_seconds: i64,
    nanos: u32,
}

fn parse_decimal(value: &str, range: std::ops::Range<usize>) -> Option<u32> {
    let text = value.get(range)?;
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let adjusted_year = year - i64::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let month_prime = i64::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Parses the RFC 3339 shape emitted by Probe logs. Returns `None` for a
/// value this module cannot compare safely; callers then skip timestamp
/// anomaly detection rather than guessing.
fn parse_timestamp_key(value: &str) -> Option<TimestampKey> {
    let bytes = value.as_bytes();
    if bytes.len() < 20
        || bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || !matches!(bytes.get(10).copied(), Some(b'T' | b't' | b' '))
        || bytes.get(13) != Some(&b':')
        || bytes.get(16) != Some(&b':')
    {
        return None;
    }

    let year = i64::from(parse_decimal(value, 0..4)?);
    let month = parse_decimal(value, 5..7)?;
    let day = parse_decimal(value, 8..10)?;
    let hour = parse_decimal(value, 11..13)?;
    let minute = parse_decimal(value, 14..16)?;
    let second = parse_decimal(value, 17..19)?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }

    let mut index = 19;
    let mut nanos = 0_u32;
    if bytes.get(index).copied() == Some(b'.') {
        index += 1;
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == start {
            return None;
        }
        let fraction = value.get(start..index)?;
        let used = fraction.len().min(9);
        for digit in fraction.bytes().take(used) {
            nanos = nanos
                .checked_mul(10)?
                .checked_add(u32::from(digit - b'0'))?;
        }
        for _ in used..9 {
            nanos = nanos.checked_mul(10)?;
        }
    }

    let offset_seconds = match bytes.get(index).copied()? {
        b'Z' | b'z' => {
            index += 1;
            0_i64
        }
        sign @ (b'+' | b'-') => {
            if bytes.get(index + 3) != Some(&b':') {
                return None;
            }
            let offset_hour = parse_decimal(value, index + 1..index + 3)?;
            let offset_minute = parse_decimal(value, index + 4..index + 6)?;
            if offset_hour > 23 || offset_minute > 59 {
                return None;
            }
            index += 6;
            let magnitude = i64::from(offset_hour) * 3600 + i64::from(offset_minute) * 60;
            if sign == b'+' { magnitude } else { -magnitude }
        }
        _ => return None,
    };
    if index != bytes.len() {
        return None;
    }

    let local_seconds = days_from_civil(year, month, day)
        .checked_mul(86_400)?
        .checked_add(i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second))?;
    Some(TimestampKey {
        epoch_seconds: local_seconds.checked_sub(offset_seconds)?,
        nanos,
    })
}

fn timestamp_order(left: &str, right: &str) -> Option<std::cmp::Ordering> {
    Some(parse_timestamp_key(left)?.cmp(&parse_timestamp_key(right)?))
}

fn snapshot_order_anomaly(snapshot: &ObservationReference) -> Option<ObservationAnomaly> {
    let mut sequence_break = false;
    let mut timestamp_break = false;
    for pair in snapshot.records.windows(2) {
        let [previous, current] = pair else {
            continue;
        };
        if previous.seq >= current.seq {
            sequence_break = true;
        }
        if timestamp_order(&previous.t, &current.t)
            .is_some_and(|ordering| ordering == std::cmp::Ordering::Greater)
        {
            timestamp_break = true;
        }
    }
    if !sequence_break && !timestamp_break {
        return None;
    }

    let detail = match (sequence_break, timestamp_break) {
        (true, true) => "sequence and timestamp order disagree",
        (true, false) => "sequence numbers are not increasing",
        (false, true) => "timestamps are not increasing",
        (false, false) => unreachable!("returned above"),
    };
    Some(ObservationAnomaly {
        kind: ObservationAnomalyKind::SnapshotOrder,
        description: format!("Probe_Snapshot records are out of order: {detail}"),
        marker: snapshot.marker.clone(),
        snapshot: Some(snapshot.clone()),
    })
}

/// Detects marker/snapshot order and timestamp mismatches while retaining
/// both references and all original snapshot records.
///
/// The Marker is expected to precede the snapshot record. A Marker sequence at
/// or after the snapshot is an order anomaly. A timestamp anomaly is recorded
/// when timestamp order disagrees with sequence order in either direction.
/// Internal snapshot sequence/timestamp breaks are reported with the
/// snapshot's Marker context when available.
#[must_use]
pub fn marker_snapshot_anomalies(
    marker: &MarkerObservation,
    snapshot: &ObservationReference,
) -> Vec<ObservationAnomaly> {
    let mut anomalies = Vec::new();
    let marker_reference = marker.reference();

    if let Some(record) = snapshot
        .records
        .iter()
        .find(|record| marker.seq >= record.seq)
    {
        anomalies.push(ObservationAnomaly {
            kind: ObservationAnomalyKind::MarkerSnapshotOrder,
            description: format!(
                "Marker {} (seq {}) must precede Probe_Snapshot record seq {}",
                marker.number, marker.seq, record.seq
            ),
            marker: Some(marker_reference.clone()),
            snapshot: Some(snapshot.clone()),
        });
    }

    if let Some(record) = snapshot.records.iter().find(|record| {
        // The Marker must precede the snapshot. A timestamp anomaly exists
        // when the timestamp order disagrees with the sequence order in
        // either direction.
        match timestamp_order(&marker.t, &record.t) {
            Some(std::cmp::Ordering::Greater) => marker.seq < record.seq,
            Some(std::cmp::Ordering::Less) => marker.seq > record.seq,
            Some(std::cmp::Ordering::Equal) | None => false,
        }
    }) {
        anomalies.push(ObservationAnomaly {
            kind: ObservationAnomalyKind::MarkerSnapshotTimestamp,
            description: format!(
                "Marker {} timestamp {} is later than Probe_Snapshot record seq {} timestamp {}",
                marker.number, marker.t, record.seq, record.t
            ),
            marker: Some(marker_reference),
            snapshot: Some(snapshot.clone()),
        });
    }

    if let Some(anomaly) = snapshot_order_anomaly(snapshot) {
        anomalies.push(anomaly);
    }

    anomalies
}

/// Convenience form for a resolved group.
#[must_use]
pub fn marker_snapshot_anomalies_for_group(
    marker: &MarkerObservation,
    group: &ResolvedGroup,
    session_id: &str,
    selector_id: &str,
) -> Vec<ObservationAnomaly> {
    marker_snapshot_anomalies(marker, &group.reference(session_id, selector_id))
}

/// Creates an expected-id mismatch anomaly while retaining both references.
#[must_use]
pub fn expected_id_anomaly(
    expected: &ExpectedObservation,
    snapshot: &ObservationReference,
) -> Option<ObservationAnomaly> {
    let expected_id = expected.expected_id.as_ref()?;
    let mut first_observed = None;
    for record in &snapshot.records {
        let Some(observed) = record.id.as_ref() else {
            continue;
        };
        if first_observed.is_none() {
            first_observed = Some(observed);
        }
        if expected_json_matches(observed, expected_id) {
            return None;
        }
    }

    let (kind, description) = match first_observed {
        Some(observed) => (
            ObservationAnomalyKind::ExpectedIdMismatch,
            format!(
                "Selector `{}` expected id {expected_id}, observed {observed}",
                expected.selector
            ),
        ),
        None => (
            ObservationAnomalyKind::ExpectedIdMissing,
            format!(
                "Selector `{}` expected id {expected_id}, but no observed id is available",
                expected.selector
            ),
        ),
    };
    Some(ObservationAnomaly {
        kind,
        description,
        marker: snapshot.marker.clone(),
        snapshot: Some(snapshot.clone()),
    })
}

/// A label that was successfully associated with an observed target.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelAssociation {
    pub label: String,
    pub reference: ObservationReference,
}

/// Why a typed label could not be associated with an observation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelAssociationFailure {
    /// No `Marker/Probe_Snapshot` was observed. No number is allocated.
    NoneObserved,
    /// More than one plausible target requires an explicit caller choice.
    AmbiguousCandidates { count: usize },
    /// The selected target is absent from the `Session_Log`.
    MissingTarget,
}

impl fmt::Display for LabelAssociationFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoneObserved => {
                formatter.write_str("none observed; no game-produced observation is available")
            }
            Self::AmbiguousCandidates { count } => write!(
                formatter,
                "{count} plausible targets require a choice or unresolved association"
            ),
            Self::MissingTarget => {
                formatter.write_str("the referenced observation is absent from the Session_Log")
            }
        }
    }
}

/// A rejected association that retains the user's typed label for correction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelAssociationError {
    pub label: String,
    pub failure: LabelAssociationFailure,
}

impl LabelAssociationError {
    #[must_use]
    fn new(label: &str, failure: LabelAssociationFailure) -> Self {
        Self {
            label: label.to_owned(),
            failure,
        }
    }

    /// The retained text the UI must keep editable.
    #[must_use]
    pub fn retained_label(&self) -> &str {
        &self.label
    }

    /// Consumes the error and returns the retained text.
    #[must_use]
    pub fn into_label(self) -> String {
        self.label
    }

    /// Records an unresolved association with the candidate references shown
    /// to the user, without choosing one.
    #[must_use]
    pub fn into_unresolved(self, candidates: Vec<ObservationReference>) -> UnresolvedAssociation {
        UnresolvedAssociation {
            label: self.label,
            reason: self.failure,
            candidates,
        }
    }
}

impl fmt::Display for LabelAssociationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "cannot associate label `{}`: {}",
            self.label, self.failure
        )
    }
}

impl std::error::Error for LabelAssociationError {}

/// A label whose association the user deliberately left unresolved.
#[derive(Debug, Clone, PartialEq)]
pub struct UnresolvedAssociation {
    pub label: String,
    pub reason: LabelAssociationFailure,
    pub candidates: Vec<ObservationReference>,
}

/// Creates an unresolved association without choosing a candidate.
#[must_use]
pub fn unresolved_association(
    label: &str,
    reason: LabelAssociationFailure,
    candidates: Vec<ObservationReference>,
) -> UnresolvedAssociation {
    UnresolvedAssociation {
        label: label.to_owned(),
        reason,
        candidates,
    }
}

fn association_for_group(
    label: &str,
    group: &ResolvedGroup,
    session_id: &str,
    selector_id: &str,
) -> Result<LabelAssociation, LabelAssociationError> {
    if group.is_empty() {
        return Err(LabelAssociationError::new(
            label,
            LabelAssociationFailure::MissingTarget,
        ));
    }
    Ok(LabelAssociation {
        label: label.to_owned(),
        reference: group.reference(session_id, selector_id),
    })
}

/// Associates a typed label with the unique plausible target.
///
/// A `none observed` or ambiguous result is rejected, and the error retains
/// the typed label. Callers must use [`associate_candidate_index`] for an
/// explicit choice from an ambiguous candidate list.
///
/// # Errors
///
/// Returns [`LabelAssociationFailure::NoneObserved`] or
/// [`LabelAssociationFailure::AmbiguousCandidates`] without choosing.
pub fn associate_label(
    label: &str,
    resolution: &CandidateResolution,
    session_id: &str,
    selector_id: &str,
) -> Result<LabelAssociation, LabelAssociationError> {
    match resolution {
        CandidateResolution::NoneObserved => Err(LabelAssociationError::new(
            label,
            LabelAssociationFailure::NoneObserved,
        )),
        CandidateResolution::Ambiguous(candidates) => Err(LabelAssociationError::new(
            label,
            LabelAssociationFailure::AmbiguousCandidates {
                count: candidates.len(),
            },
        )),
        CandidateResolution::Unique(group) => {
            association_for_group(label, group, session_id, selector_id)
        }
    }
}

/// Associates a typed label with an explicit candidate index.
///
/// # Errors
///
/// Rejects an absent index, an empty target, or `none observed` while
/// retaining the typed label.
pub fn associate_candidate_index(
    label: &str,
    resolution: &CandidateResolution,
    index: usize,
    session_id: &str,
    selector_id: &str,
) -> Result<LabelAssociation, LabelAssociationError> {
    if resolution.is_none_observed() {
        return Err(LabelAssociationError::new(
            label,
            LabelAssociationFailure::NoneObserved,
        ));
    }
    let Some(group) = resolution.candidates().get(index) else {
        return Err(LabelAssociationError::new(
            label,
            LabelAssociationFailure::MissingTarget,
        ));
    };
    association_for_group(label, group, session_id, selector_id)
}

/// Associates a typed label with a directly resolved target, if present.
///
/// # Errors
///
/// Rejects an absent or empty target while retaining the typed label.
pub fn associate_label_target(
    label: &str,
    target: Option<&ResolvedGroup>,
    session_id: &str,
    selector_id: &str,
) -> Result<LabelAssociation, LabelAssociationError> {
    match target {
        Some(group) => association_for_group(label, group, session_id, selector_id),
        None => Err(LabelAssociationError::new(
            label,
            LabelAssociationFailure::MissingTarget,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_log::MarkerData;
    use serde_json::json;

    const SESSION: &str = "20261206T150000Z-3fa2";
    const T: &str = "2026-12-06T15:00:00Z";

    fn header() -> Record {
        Record {
            seq: 0,
            t: T.to_owned(),
            probe: "session".to_owned(),
            body: RecordBody::Header {
                schema: 1,
                session_id: SESSION.to_owned(),
                game_build: "187408".to_owned(),
                nmspy: "187080.0".to_owned(),
                pymhf: "0.2.5".to_owned(),
                build_mismatch: false,
                probes: vec!["inventory_layout".to_owned()],
                started_at: T.to_owned(),
            },
        }
    }

    fn marker(seq: u64, probe: &str, number: u64) -> Record {
        Record {
            seq,
            t: T.to_owned(),
            probe: probe.to_owned(),
            body: RecordBody::Marker {
                data: MarkerData { number },
            },
        }
    }

    #[allow(clippy::needless_pass_by_value)]
    fn observation(seq: u64, probe: &str, data: Value, layout_unverified: bool) -> Record {
        Record {
            seq,
            t: T.to_owned(),
            probe: probe.to_owned(),
            body: RecordBody::Observation {
                data: data.as_object().expect("object data").clone(),
                layout_unverified: Some(layout_unverified),
                thread: None,
                on_game_thread: None,
                marker: None,
            },
        }
    }

    fn selector(kind: &str, group: SelectorGroup) -> Selector {
        Selector {
            label: "Test selector".to_owned(),
            kind: kind.to_owned(),
            probe: None,
            group,
            id_pointer: None,
            context_pointers: Vec::new(),
            group_pointer: None,
            matches: Vec::new(),
            annotation: None,
        }
    }

    fn equals(pointer: &str, value: toml::Value) -> MatchRule {
        MatchRule {
            pointer: pointer.to_owned(),
            equals: Some(value),
            exists: None,
        }
    }

    fn exists(pointer: &str) -> MatchRule {
        MatchRule {
            pointer: pointer.to_owned(),
            equals: None,
            exists: Some(true),
        }
    }

    #[test]
    fn pointer_validation_accepts_rfc6901_and_rejects_bad_escapes() {
        assert!(validate_pointer("").is_ok());
        assert!(validate_pointer("/data/snapshot").is_ok());
        assert!(validate_pointer("/a~0b/~1c").is_ok());

        assert!(matches!(
            validate_pointer("data/snapshot"),
            Err(SelectorError {
                kind: SelectorErrorKind::InvalidPointer { .. },
                ..
            })
        ));
        assert!(validate_pointer("/a~2b").is_err());
        assert!(validate_pointer("/bad\npointer").is_err());
    }

    #[test]
    fn selector_validation_enforces_kind_pointers_and_grouping() {
        let mut invalid_kind = selector("telemetry", SelectorGroup::None);
        assert!(matches!(
            validate_selector(&invalid_kind),
            Err(SelectorError {
                kind: SelectorErrorKind::UnsupportedKind { .. },
                ..
            })
        ));

        let mut missing_group = selector("observation", SelectorGroup::Field);
        assert!(matches!(
            validate_selector(&missing_group),
            Err(SelectorError {
                kind: SelectorErrorKind::MissingGroupPointer,
                ..
            })
        ));

        let mut unexpected_group = selector("observation", SelectorGroup::None);
        unexpected_group.group_pointer = Some("/data/window".to_owned());
        assert!(matches!(
            validate_selector(&unexpected_group),
            Err(SelectorError {
                kind: SelectorErrorKind::UnexpectedGroupPointer,
                ..
            })
        ));

        let mut duplicate_context = selector("observation", SelectorGroup::None);
        duplicate_context.context_pointers = vec!["/data/a".to_owned(), "/data/a".to_owned()];
        assert!(matches!(
            validate_selector(&duplicate_context),
            Err(SelectorError {
                kind: SelectorErrorKind::DuplicateContextPointer { .. },
                ..
            })
        ));

        let mut duplicate_match = selector("observation", SelectorGroup::None);
        duplicate_match.matches = vec![
            equals("/data/record", toml::Value::String("sample".to_owned())),
            exists("/data/record"),
        ];
        assert!(matches!(
            validate_selector(&duplicate_match),
            Err(SelectorError {
                kind: SelectorErrorKind::DuplicateMatchPointer { .. },
                ..
            })
        ));

        let mut both = selector("observation", SelectorGroup::None);
        both.matches = vec![MatchRule {
            pointer: "/data/record".to_owned(),
            equals: Some(toml::Value::String("sample".to_owned())),
            exists: Some(true),
        }];
        assert!(matches!(
            validate_selector(&both),
            Err(SelectorError {
                kind: SelectorErrorKind::InvalidMatch { .. },
                ..
            })
        ));

        let mut not_exists = selector("observation", SelectorGroup::None);
        not_exists.matches = vec![MatchRule {
            pointer: "/data/record".to_owned(),
            equals: None,
            exists: Some(false),
        }];
        assert!(validate_selector(&not_exists).is_err());

        let mut non_scalar = selector("observation", SelectorGroup::None);
        non_scalar.matches = vec![MatchRule {
            pointer: "/data/record".to_owned(),
            equals: Some(toml::Value::Array(vec![toml::Value::Integer(1)])),
            exists: None,
        }];
        assert!(validate_selector(&non_scalar).is_err());

        invalid_kind = selector("observation", SelectorGroup::None);
        invalid_kind.id_pointer = Some("data/id".to_owned());
        assert!(matches!(
            validate_selector(&invalid_kind),
            Err(SelectorError {
                kind: SelectorErrorKind::InvalidPointer { .. },
                ..
            })
        ));

        missing_group = selector("observation", SelectorGroup::None);
        missing_group.context_pointers = vec!["/data/id".to_owned()];
        missing_group.matches = vec![exists("/data/id")];
        assert!(validate_selector(&missing_group).is_ok());
    }

    #[test]
    fn literal_equality_is_scalar_and_type_exact() {
        assert!(literal_matches(
            &json!("sample"),
            &toml::Value::String("sample".to_owned())
        ));
        assert!(literal_matches(&json!(7), &toml::Value::Integer(7)));
        assert!(literal_matches(&json!(1.5), &toml::Value::Float(1.5)));
        assert!(literal_matches(&json!(true), &toml::Value::Boolean(true)));

        assert!(!literal_matches(
            &json!(1),
            &toml::Value::String("1".to_owned())
        ));
        assert!(!literal_matches(&json!(1), &toml::Value::Float(1.0)));
        assert!(!literal_matches(&json!(1.0), &toml::Value::Integer(1)));
        assert!(!literal_matches(
            &json!([1]),
            &toml::Value::Array(vec![toml::Value::Integer(1)])
        ));
        assert!(!literal_matches(
            &json!({"a": 1}),
            &toml::Value::Table(toml::map::Map::new())
        ));
    }

    #[test]
    fn none_resolves_latest_record_and_complete_reference() {
        let records = vec![
            header(),
            observation(
                1,
                "inventory_layout",
                json!({"record": "snapshot-complete", "snapshot": 1}),
                false,
            ),
            marker(2, "inventory_layout", 7),
            observation(
                3,
                "inventory_layout",
                json!({"record": "snapshot-complete", "snapshot": 2}),
                false,
            ),
        ];
        let mut selector = selector("observation", SelectorGroup::None);
        selector.probe = Some("inventory_layout".to_owned());
        selector.id_pointer = Some("/data/snapshot".to_owned());
        selector.context_pointers = vec!["/data/record".to_owned(), "/data/snapshot".to_owned()];
        selector.matches = vec![equals(
            "/data/record",
            toml::Value::String("snapshot-complete".to_owned()),
        )];

        let groups = resolve(&records, &selector);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].records.len(), 1);
        assert_eq!(groups[0].records[0].seq, 3);
        assert_eq!(groups[0].records[0].line, 4);
        assert_eq!(groups[0].records[0].t, T);
        assert_eq!(groups[0].records[0].id, Some(json!(2)));
        assert_eq!(
            groups[0].records[0].context.get("/data/record"),
            Some(&json!("snapshot-complete"))
        );

        let reference = latest_reference(&records, SESSION, "inventory_snapshot", &selector)
            .expect("latest reference");
        assert_eq!(reference.session_id, SESSION);
        assert_eq!(reference.selector, "inventory_snapshot");
        assert_eq!(reference.probe, "inventory_layout");
        assert_eq!(reference.kind, "observation");
        assert_eq!(reference.records.len(), 1);
        assert_eq!(reference.records[0].seq, 3);
        assert_eq!(reference.records[0].line, 4);
        assert_eq!(reference.records[0].t, T);
        assert_eq!(reference.records[0].id, Some(json!(2)));
        assert_eq!(reference.marker, Some(MarkerReference::new(2, 3, 7)));
        assert!(!reference.layout_unverified);
    }

    #[test]
    fn marker_interval_uses_latest_or_selected_marker() {
        let records = vec![
            header(),
            marker(1, "reach_watch", 1),
            observation(2, "reach_watch", json!({"record": "sample", "n": 1}), false),
            observation(3, "reach_watch", json!({"record": "sample", "n": 2}), false),
            marker(4, "reach_watch", 2),
            observation(5, "reach_watch", json!({"record": "sample", "n": 3}), false),
        ];
        let mut selector = selector("observation", SelectorGroup::MarkerInterval);
        selector.probe = Some("reach_watch".to_owned());
        selector.matches = vec![equals(
            "/data/record",
            toml::Value::String("sample".to_owned()),
        )];

        let latest = latest(&records, &selector).expect("latest interval");
        assert_eq!(
            latest
                .records
                .iter()
                .map(|record| record.seq)
                .collect::<Vec<_>>(),
            [5]
        );
        assert_eq!(latest.marker, Some(MarkerReference::new(4, 5, 2)));

        let first = resolve_with_marker(&records, &selector, MarkerSelection::Sequence(1));
        assert_eq!(first.len(), 1);
        assert_eq!(
            first[0]
                .records
                .iter()
                .map(|record| record.seq)
                .collect::<Vec<_>>(),
            [2, 3, 5]
        );
        assert_eq!(first[0].marker, Some(MarkerReference::new(1, 2, 1)));

        let by_number = resolve_with_marker(&records, &selector, MarkerSelection::Number(1));
        assert_eq!(by_number, first);

        let reference = latest_reference_with_marker(
            &records,
            SESSION,
            "reach_samples",
            &selector,
            MarkerSelection::Number(1),
        )
        .expect("reference for first interval");
        assert_eq!(
            reference
                .records
                .iter()
                .map(|record| record.seq)
                .collect::<Vec<_>>(),
            [2, 3, 5]
        );
        assert_eq!(reference.marker, Some(MarkerReference::new(1, 2, 1)));
    }

    #[test]
    fn marker_interval_needs_a_marker_and_a_later_match() {
        let mut selector = selector("observation", SelectorGroup::MarkerInterval);
        selector.matches = vec![equals(
            "/data/record",
            toml::Value::String("sample".to_owned()),
        )];
        let no_markers = vec![
            header(),
            observation(1, "reach_watch", json!({"record": "sample"}), false),
        ];
        assert_eq!(resolve(&no_markers, &selector).len(), 0);
        assert!(latest(&no_markers, &selector).is_none());

        let no_later_match = vec![
            header(),
            marker(1, "reach_watch", 1),
            observation(2, "reach_watch", json!({"record": "other"}), false),
        ];
        assert_eq!(resolve(&no_later_match, &selector).len(), 0);
    }

    #[test]
    fn field_grouping_is_deterministic_and_skips_non_scalars() {
        let records = vec![
            header(),
            marker(1, "entry_points", 1),
            observation(2, "entry_points", json!({"window": 2}), false),
            observation(3, "entry_points", json!({"window": 1}), false),
            observation(4, "entry_points", json!({"window": 2}), false),
            observation(5, "entry_points", json!({"window": "x"}), false),
            observation(6, "entry_points", json!({"other": true}), false),
            observation(7, "entry_points", json!({"window": {"n": 3}}), false),
        ];
        let mut selector = selector("observation", SelectorGroup::Field);
        selector.probe = Some("entry_points".to_owned());
        selector.group_pointer = Some("/data/window".to_owned());

        let groups = resolve(&records, &selector);
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].group_value, Some(json!(1)));
        assert_eq!(
            groups[0]
                .records
                .iter()
                .map(|record| record.seq)
                .collect::<Vec<_>>(),
            [3]
        );
        assert_eq!(groups[1].group_value, Some(json!(2)));
        assert_eq!(
            groups[1]
                .records
                .iter()
                .map(|record| record.seq)
                .collect::<Vec<_>>(),
            [2, 4]
        );
        assert_eq!(groups[2].group_value, Some(json!("x")));
        assert_eq!(
            groups[2]
                .records
                .iter()
                .map(|record| record.seq)
                .collect::<Vec<_>>(),
            [5]
        );
        for group in &groups {
            assert_eq!(group.marker, Some(MarkerReference::new(1, 2, 1)));
        }

        let latest = latest(&records, &selector).expect("latest field group");
        assert_eq!(latest.group_value, Some(json!("x")));

        let references = resolve_references(&records, SESSION, "windows", &selector);
        assert_eq!(references.len(), 3);
        assert_eq!(references[0].selector, "windows");
        assert_eq!(references[0].probe, "entry_points");
        assert_eq!(references[0].records[0].seq, 3);
        assert_eq!(references[0].marker, Some(MarkerReference::new(1, 2, 1)));
    }

    #[test]
    fn field_groups_do_not_merge_probes_when_selector_is_unconstrained() {
        let records = vec![
            header(),
            observation(1, "probe_a", json!({"window": 1}), false),
            observation(2, "probe_b", json!({"window": 1}), false),
        ];
        let mut selector = selector("observation", SelectorGroup::Field);
        selector.group_pointer = Some("/data/window".to_owned());

        let references = resolve_references(&records, SESSION, "windows", &selector);
        assert_eq!(references.len(), 2);
        assert_eq!(references[0].probe, "probe_a");
        assert_eq!(references[1].probe, "probe_b");
        assert_eq!(references[0].records[0].seq, 1);
        assert_eq!(references[1].records[0].seq, 2);
    }

    #[test]
    fn layout_unverified_is_true_when_any_grouped_record_is_unverified() {
        let records = vec![
            header(),
            marker(1, "inventory_layout", 1),
            observation(2, "inventory_layout", json!({"snapshot": 1}), false),
            observation(3, "inventory_layout", json!({"snapshot": 2}), true),
        ];
        let mut selector = selector("observation", SelectorGroup::MarkerInterval);
        selector.probe = Some("inventory_layout".to_owned());

        let reference =
            latest_reference(&records, SESSION, "inventory_snapshot", &selector).expect("group");
        assert_eq!(reference.records.len(), 2);
        assert!(reference.layout_unverified);
        assert_eq!(reference.probe, "inventory_layout");
        assert_eq!(reference.kind, "observation");
    }

    #[test]
    fn session_id_is_taken_from_the_header_without_guessing() {
        let records = vec![header(), marker(1, "inventory_layout", 1)];
        assert_eq!(session_id(&records), Some(SESSION));
        assert_eq!(session_id(&records[1..]), None);
    }

    #[test]
    fn invalid_selectors_resolve_to_no_records() {
        let records = vec![
            header(),
            observation(1, "inventory_layout", json!({"snapshot": 1}), false),
        ];
        let mut selector = selector("observation", SelectorGroup::None);
        selector.matches = vec![MatchRule {
            pointer: "/data/snapshot".to_owned(),
            equals: None,
            exists: None,
        }];
        assert_eq!(resolve(&records, &selector).len(), 0);
        assert!(!record_matches(&records[1], &selector));
    }

    fn snapshot_selector(group: SelectorGroup) -> Selector {
        let mut selector = selector("observation", group);
        selector.probe = Some("inventory_layout".to_owned());
        selector.id_pointer = Some("/data/snapshot".to_owned());
        selector.matches = vec![equals(
            "/data/record",
            toml::Value::String("snapshot-complete".to_owned()),
        )];
        selector
    }

    fn snapshot_observation(seq: u64, snapshot: u64) -> Record {
        observation(
            seq,
            "inventory_layout",
            json!({"record": "snapshot-complete", "snapshot": snapshot}),
            false,
        )
    }

    #[test]
    fn latest_marker_and_snapshot_resolve_independently() {
        let snapshot_selector = snapshot_selector(SelectorGroup::None);
        let marker_only = vec![header(), marker(1, "inventory_layout", 7)];
        let latest =
            latest_observations(&marker_only, Some("inventory_layout"), &snapshot_selector);
        assert!(matches!(
            latest.marker,
            ObservationAvailability::Observed(MarkerObservation { number: 7, .. })
        ));
        assert_eq!(latest.snapshot, ObservationAvailability::NoneObserved);
        assert_eq!(latest.snapshot.status_text(), "none observed");
        assert_eq!(
            latest_marker_reference(&marker_only, Some("inventory_layout")),
            Some(MarkerReference::new(1, 2, 7))
        );
        assert_eq!(
            latest_marker(&marker_only, Some("inventory_layout")).expect("marker"),
            MarkerReference::new(1, 2, 7)
        );
        assert!(latest_snapshot(&marker_only, &snapshot_selector).is_none());

        let snapshot_only = vec![header(), snapshot_observation(1, 3)];
        let latest =
            latest_observations(&snapshot_only, Some("inventory_layout"), &snapshot_selector);
        assert_eq!(latest.marker, ObservationAvailability::NoneObserved);
        let group = latest.snapshot.into_option().expect("snapshot exists");
        assert_eq!(group.records.len(), 1);
        assert_eq!(group.records[0].id, Some(json!(3)));
        assert_eq!(
            latest_snapshot_reference(&snapshot_only, SESSION, "snap", &snapshot_selector)
                .expect("reference")
                .records[0]
                .id,
            Some(json!(3))
        );
    }

    #[test]
    fn plausible_candidates_keep_ambiguity_and_filter_expected_ids() {
        let records = vec![
            header(),
            snapshot_observation(1, 1),
            marker(2, "inventory_layout", 1),
            snapshot_observation(3, 2),
            snapshot_observation(4, 2),
        ];
        let selector = snapshot_selector(SelectorGroup::None);

        let all = plausible_candidates(&records, &selector, None, MarkerSelection::Latest);
        assert_eq!(all.len(), 3);
        assert!(matches!(
            resolve_plausible_candidates(&records, &selector, None, MarkerSelection::Latest),
            CandidateResolution::Ambiguous(candidates) if candidates.len() == 3
        ));

        let expected_two = toml::Value::Integer(2);
        let two = plausible_candidates(
            &records,
            &selector,
            Some(&expected_two),
            MarkerSelection::Latest,
        );
        assert_eq!(two.len(), 2);
        assert!(
            two.iter()
                .all(|group| group.records[0].id == Some(json!(2)))
        );
        assert!(matches!(
            resolve_plausible_candidates(
                &records,
                &selector,
                Some(&expected_two),
                MarkerSelection::Latest,
            ),
            CandidateResolution::Ambiguous(candidates) if candidates.len() == 2
        ));

        let expected_one = toml::Value::Integer(1);
        assert!(matches!(
            resolve_plausible_candidates(
                &records,
                &selector,
                Some(&expected_one),
                MarkerSelection::Latest,
            ),
            CandidateResolution::Unique(group) if group.records[0].id == Some(json!(1))
        ));

        let expected_nine = toml::Value::Integer(9);
        let none = resolve_plausible_candidates(
            &records,
            &selector,
            Some(&expected_nine),
            MarkerSelection::Latest,
        );
        assert_eq!(none, CandidateResolution::NoneObserved);
        assert_eq!(none.status_text(), "none observed");
        assert_eq!(
            plausible_candidate_references(
                &records,
                SESSION,
                "snap",
                &selector,
                Some(&expected_nine),
                MarkerSelection::Latest
            )
            .len(),
            0
        );
    }

    #[test]
    fn marker_interval_sequences_keep_each_markers_sequence() {
        let records = vec![
            header(),
            marker(1, "reach_watch", 1),
            observation(
                2,
                "reach_watch",
                json!({"record": "sample", "sample_index": 1}),
                false,
            ),
            marker(3, "reach_watch", 2),
            observation(
                4,
                "reach_watch",
                json!({"record": "sample", "sample_index": 2}),
                false,
            ),
            marker(5, "other_probe", 9),
            observation(
                6,
                "other_probe",
                json!({"record": "sample", "sample_index": 9}),
                false,
            ),
        ];
        let mut selector = selector("observation", SelectorGroup::MarkerInterval);
        selector.probe = Some("reach_watch".to_owned());
        selector.id_pointer = Some("/data/sample_index".to_owned());
        selector.matches = vec![equals(
            "/data/record",
            toml::Value::String("sample".to_owned()),
        )];

        let sequences = marker_interval_sequences(&records, &selector);
        assert_eq!(sequences.len(), 2);
        assert_eq!(sequences[0].marker, Some(MarkerReference::new(1, 2, 1)));
        assert_eq!(
            sequences[0]
                .records
                .iter()
                .map(|record| record.seq)
                .collect::<Vec<_>>(),
            [2, 4]
        );
        assert_eq!(sequences[1].marker, Some(MarkerReference::new(3, 4, 2)));
        assert_eq!(
            sequences[1]
                .records
                .iter()
                .map(|record| record.seq)
                .collect::<Vec<_>>(),
            [4]
        );
        assert_eq!(
            marker_interval_sequence(&records, &selector, MarkerSelection::Sequence(1)),
            Some(sequences[0].clone())
        );

        let expected_two = toml::Value::Integer(2);
        let candidates = plausible_candidates(
            &records,
            &selector,
            Some(&expected_two),
            MarkerSelection::Latest,
        );
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].marker, Some(MarkerReference::new(3, 4, 2)));
        assert_eq!(candidates[0].records[0].id, Some(json!(2)));
    }

    #[test]
    fn expected_id_checks_and_expectations_stay_separate_from_user_fields() {
        let expected = ExpectedObservation {
            selector: "snap".to_owned(),
            min_count: 1,
            expected_id: Some(json!(3)),
        };
        let matching = snapshot_observation(1, 3);
        let group = ResolvedGroup {
            records: vec![resolved_record(
                1,
                &matching,
                &serde_json::to_value(&matching).expect("json"),
                &snapshot_selector(SelectorGroup::None),
            )],
            group_value: None,
            marker: None,
            probe: "inventory_layout".to_owned(),
            kind: "observation".to_owned(),
            layout_unverified: false,
        };
        assert_eq!(expected.check_group(&group), ExpectedIdCheck::Match);
        assert!(ExpectedIdCheck::NotDeclared.is_satisfied());

        let missing_id = ResolvedGroup {
            records: vec![ResolvedRecord {
                id: None,
                ..group.records[0].clone()
            }],
            ..group.clone()
        };
        assert_eq!(
            expected.check_group(&missing_id),
            ExpectedIdCheck::MissingObservedId
        );

        let mismatched = ResolvedGroup {
            records: vec![ResolvedRecord {
                id: Some(json!(4)),
                ..group.records[0].clone()
            }],
            ..group
        };
        assert_eq!(
            expected.check_group(&mismatched),
            ExpectedIdCheck::Mismatch {
                expected: json!(3),
                observed: json!(4),
            }
        );
        assert!(expected_id_matches(
            Some(&json!(3)),
            &toml::Value::Integer(3)
        ));
        assert!(!expected_id_matches(
            Some(&json!(3)),
            &toml::Value::Integer(4)
        ));

        let step = ChecklistStep {
            id: "step".to_owned(),
            order: 1,
            phase: crate::companion_checklist::Phase::Procedure,
            title: "Step".to_owned(),
            instruction: "Do the step.".to_owned(),
            next_action: "Continue.".to_owned(),
            source: "docs/testing/probe-sessions.md#x".to_owned(),
            expected: vec!["A snapshot id 3".to_owned()],
            required_markers: 1,
            observations: vec![ObservationSpec {
                selector: "snap".to_owned(),
                min_count: 1,
                expected_id: Some(toml::Value::Integer(3)),
            }],
            fields: vec![crate::companion_checklist::StepField {
                id: "ui-value".to_owned(),
                label: "User-observed UI value".to_owned(),
                field_type: crate::companion_checklist::FieldType::String,
                required: true,
                source: crate::companion_checklist::FieldSource::User,
                help: "Read this from the game UI.".to_owned(),
                unit: None,
                allowed: Vec::new(),
                min: None,
                max: None,
                metadata_pointer: None,
                selector: None,
                value_pointer: None,
            }],
            screenshots: Vec::new(),
            cross_checks: Vec::new(),
            allow_not_covered: false,
        };
        let expectations = expected_observations(&step);
        assert_eq!(expectations.len(), 1);
        assert_eq!(expectations[0].selector, "snap");
        assert_eq!(expectations[0].min_count, 1);
        assert_eq!(expectations[0].expected_id, Some(json!(3)));
        // The expectation model carries no user-field value to auto-fill.
        assert_eq!(step.fields[0].id, "ui-value");
    }

    #[test]
    fn absent_and_ambiguous_labels_are_rejected_with_text_retained() {
        let selector = snapshot_selector(SelectorGroup::None);
        let resolution = CandidateResolution::NoneObserved;
        let error = associate_label("typed label", &resolution, SESSION, "snap")
            .expect_err("none observed must be rejected");
        assert_eq!(error.retained_label(), "typed label");
        assert_eq!(error.failure, LabelAssociationFailure::NoneObserved);
        assert_eq!(error.into_label(), "typed label");

        let direct = associate_label_target("typed label", None, SESSION, "snap")
            .expect_err("absent target must be rejected");
        assert_eq!(direct.label, "typed label");
        assert_eq!(direct.failure, LabelAssociationFailure::MissingTarget);

        let records = vec![
            header(),
            snapshot_observation(1, 1),
            snapshot_observation(2, 2),
        ];
        let candidates = plausible_candidates(&records, &selector, None, MarkerSelection::Latest);
        let ambiguous = CandidateResolution::Ambiguous(candidates);
        let error = associate_label("keep me", &ambiguous, SESSION, "snap")
            .expect_err("ambiguous targets must not be silently chosen");
        assert_eq!(
            error.failure,
            LabelAssociationFailure::AmbiguousCandidates { count: 2 }
        );
        let references = ambiguous
            .candidates()
            .iter()
            .map(|group| group.reference(SESSION, "snap"))
            .collect::<Vec<_>>();
        let unresolved = error.into_unresolved(references.clone());
        assert_eq!(unresolved.label, "keep me");
        assert_eq!(unresolved.candidates, references);

        let selected = associate_candidate_index("keep me", &ambiguous, 1, SESSION, "snap")
            .expect("explicit caller choice");
        assert_eq!(selected.label, "keep me");
        assert_eq!(selected.reference.records[0].seq, 2);
        assert!(associate_candidate_index("keep me", &ambiguous, 9, SESSION, "snap").is_err());
    }

    #[test]
    fn marker_snapshot_anomalies_retain_both_references() {
        let records = vec![
            header(),
            marker(1, "inventory_layout", 4),
            snapshot_observation(3, 3),
        ];
        let selector = snapshot_selector(SelectorGroup::None);
        let group = latest_snapshot(&records, &selector).expect("snapshot");
        let reference = group.reference(SESSION, "snap");

        let late_marker = MarkerObservation {
            seq: 5,
            line: 6,
            t: "2026-12-06T15:00:00.000Z".to_owned(),
            probe: "inventory_layout".to_owned(),
            kind: "marker".to_owned(),
            number: 4,
        };
        let order = marker_snapshot_anomalies(&late_marker, &reference);
        assert_eq!(order.len(), 1);
        assert_eq!(order[0].kind, ObservationAnomalyKind::MarkerSnapshotOrder);
        assert!(order[0].has_both_references());
        assert_eq!(order[0].marker, Some(MarkerReference::new(5, 6, 4)));
        assert_eq!(order[0].snapshot, Some(reference.clone()));

        let mut inconsistent = late_marker.clone();
        inconsistent.t = "2026-12-06T14:59:59.000Z".to_owned();
        let both = marker_snapshot_anomalies(&inconsistent, &reference);
        assert_eq!(both.len(), 2);
        assert!(both.iter().any(|anomaly| {
            anomaly.kind == ObservationAnomalyKind::MarkerSnapshotOrder
                && anomaly.has_both_references()
        }));
        assert!(both.iter().any(|anomaly| {
            anomaly.kind == ObservationAnomalyKind::MarkerSnapshotTimestamp
                && anomaly.has_both_references()
        }));

        let mut timestamp_marker = late_marker.clone();
        timestamp_marker.seq = 2;
        timestamp_marker.line = 3;
        timestamp_marker.t = "2026-12-06T15:00:02.000Z".to_owned();
        let mut timestamp_reference = reference.clone();
        timestamp_reference.records[0].t = "2026-12-06T15:00:01.000Z".to_owned();
        let timestamp = marker_snapshot_anomalies(&timestamp_marker, &timestamp_reference);
        assert_eq!(timestamp.len(), 1);
        assert_eq!(
            timestamp[0].kind,
            ObservationAnomalyKind::MarkerSnapshotTimestamp
        );
        assert!(timestamp[0].has_both_references());

        let expected = ExpectedObservation {
            selector: "snap".to_owned(),
            min_count: 1,
            expected_id: Some(json!(7)),
        };
        let mismatch = expected_id_anomaly(&expected, &reference).expect("expected id mismatch");
        assert_eq!(mismatch.kind, ObservationAnomalyKind::ExpectedIdMismatch);
        assert!(mismatch.has_both_references());
        assert_eq!(mismatch.snapshot, Some(reference));

        // The anomaly functions never mutate or replace the source records.
        assert_eq!(records[2].body.kind_name(), "observation");
        assert_eq!(records[1].body.kind_name(), "marker");
    }

    #[test]
    fn timestamp_ordering_handles_fraction_widths_and_offsets() {
        assert_eq!(
            timestamp_order("2026-12-06T15:00:00.4Z", "2026-12-06T15:00:00.45Z"),
            Some(std::cmp::Ordering::Less)
        );
        assert_eq!(
            timestamp_order("2026-12-06T15:00:00+01:00", "2026-12-06T14:00:00Z"),
            Some(std::cmp::Ordering::Equal)
        );
        assert_eq!(timestamp_order("not-a-time", "2026-12-06T14:00:00Z"), None);
    }

    #[test]
    fn selector_pointer_fields_reject_invalid_rfc6901_syntax() {
        let mut id_pointer = selector("observation", SelectorGroup::None);
        id_pointer.id_pointer = Some("data/snapshot".to_owned());

        let mut context_pointer = selector("observation", SelectorGroup::None);
        context_pointer.context_pointers = vec!["/data/~2".to_owned()];

        let mut group_pointer = selector("observation", SelectorGroup::Field);
        group_pointer.group_pointer = Some("data/window".to_owned());

        let mut match_pointer = selector("observation", SelectorGroup::None);
        match_pointer.matches = vec![equals(
            "data/record",
            toml::Value::String("sample".to_owned()),
        )];

        let cases = [
            ("id_pointer", id_pointer),
            ("context_pointers[0]", context_pointer),
            ("group_pointer", group_pointer),
            ("matches[0].pointer", match_pointer),
        ];
        for (expected_field, selector) in cases {
            let error = validate_named_selector("concrete", &selector)
                .expect_err("invalid pointer must be rejected");
            assert_eq!(error.selector, "concrete");
            assert_eq!(error.field, expected_field);
            assert!(
                matches!(&error.kind, SelectorErrorKind::InvalidPointer { .. }),
                "unexpected error: {error}"
            );
        }
    }

    #[test]
    fn unsupported_kind_and_duplicate_match_rules_have_exact_errors() {
        let unsupported = selector("telemetry", SelectorGroup::None);
        let error = validate_named_selector("telemetry", &unsupported)
            .expect_err("unsupported record kind");
        assert_eq!(error.selector, "telemetry");
        assert_eq!(error.field, "kind");
        match error.kind {
            SelectorErrorKind::UnsupportedKind { kind } => assert_eq!(kind, "telemetry"),
            other => panic!("expected unsupported kind, got {other:?}"),
        }

        let mut duplicate = selector("observation", SelectorGroup::None);
        duplicate.matches = vec![
            equals(
                "/data/record",
                toml::Value::String("snapshot-complete".to_owned()),
            ),
            exists("/data/record"),
        ];
        let error =
            validate_named_selector("snapshot", &duplicate).expect_err("duplicate match pointer");
        assert_eq!(error.selector, "snapshot");
        assert_eq!(error.field, "matches[1].pointer");
        match error.kind {
            SelectorErrorKind::DuplicateMatchPointer { pointer } => {
                assert_eq!(pointer, "/data/record");
            }
            other => panic!("expected duplicate match pointer, got {other:?}"),
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn parsed_definition_supports_none_marker_interval_and_field_grouping() {
        use crate::companion_checklist::parse_definition;

        let definition = parse_definition(
            "grouping.toml",
            r#"
schema = 1
name = "group_probe"
version = 1
title = "Grouping"
probes = ["group_probe", "other_probe"]
source = "docs/testing/probe-sessions.md#grouping"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.interval]
label = "Samples in the marker interval"
kind = "observation"
probe = "group_probe"
group = "marker-interval"
id_pointer = "/data/sample"

[[selectors.interval.matches]]
pointer = "/data/record"
equals = "sample"

[selectors.field]
label = "Samples by window"
kind = "observation"
probe = "group_probe"
group = "field"
group_pointer = "/data/window"
id_pointer = "/data/sample"

[[selectors.field.matches]]
pointer = "/data/record"
equals = "sample"

[[steps]]
id = "observe"
order = 10
phase = "procedure"
title = "Observe"
instruction = "Observe the samples."
next_action = "Annotate the samples."
source = "docs/testing/probe-sessions.md#grouping"
"#,
        )
        .expect("grouping definition is valid");

        for (id, expected_group) in [
            ("marker", SelectorGroup::None),
            ("interval", SelectorGroup::MarkerInterval),
            ("field", SelectorGroup::Field),
        ] {
            let selector = &definition.selectors[id];
            assert_eq!(selector.group, expected_group);
            assert!(
                validate_named_selector(id, selector).is_ok(),
                "{id}: {:?}",
                validate_named_selector(id, selector).err()
            );
        }

        let records = vec![
            header(),
            marker(1, "group_probe", 1),
            observation(
                2,
                "group_probe",
                json!({"record": "sample", "window": 2, "sample": 1}),
                false,
            ),
            marker(3, "group_probe", 2),
            observation(
                4,
                "group_probe",
                json!({"record": "sample", "window": 1, "sample": 2}),
                false,
            ),
            observation(
                5,
                "group_probe",
                json!({"record": "sample", "window": 2, "sample": 3}),
                false,
            ),
            observation(
                6,
                "other_probe",
                json!({"record": "sample", "window": 1, "sample": 9}),
                false,
            ),
        ];

        let marker_groups = resolve(&records, &definition.selectors["marker"]);
        assert_eq!(marker_groups.len(), 1);
        assert_eq!(marker_groups[0].records.len(), 1);
        assert_eq!(marker_groups[0].records[0].seq, 3);
        assert_eq!(marker_groups[0].records[0].id, Some(json!(2)));

        let interval =
            latest(&records, &definition.selectors["interval"]).expect("latest marker interval");
        assert_eq!(interval.marker, Some(MarkerReference::new(3, 4, 2)));
        assert_eq!(
            interval
                .records
                .iter()
                .map(|record| record.seq)
                .collect::<Vec<_>>(),
            [4, 5]
        );
        assert_eq!(
            interval
                .records
                .iter()
                .map(|record| record.id.clone())
                .collect::<Vec<_>>(),
            [Some(json!(2)), Some(json!(3))]
        );

        let fields = resolve(&records, &definition.selectors["field"]);
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].group_value, Some(json!(1)));
        assert_eq!(
            fields[0]
                .records
                .iter()
                .map(|record| record.seq)
                .collect::<Vec<_>>(),
            [4]
        );
        assert_eq!(fields[1].group_value, Some(json!(2)));
        assert_eq!(
            fields[1]
                .records
                .iter()
                .map(|record| record.seq)
                .collect::<Vec<_>>(),
            [2, 5]
        );
        assert_eq!(fields[1].marker, Some(MarkerReference::new(3, 4, 2)));
        assert!(
            fields.iter().all(|group| group
                .records
                .iter()
                .all(|record| record.probe == "group_probe")),
            "the selector's Probe constraint must exclude other_probe"
        );
    }
}
