//! Schema-1 and schema-2 `Checklist_Definition` TOML model, validation, and
//! identity.
//!
//! A `Checklist_Definition` is versioned data that describes one reusable
//! manual checklist: its applicable Probes, source reference, observation
//! selectors, and ordered steps. This module parses the TOML shape defined by
//! the design, validates the whole definition, and produces the
//! [`DefinitionId`] used to keep existing `Run_Records` tied to their original
//! checklist. It performs no I/O: the caller supplies the definition text and
//! the exact file bytes used for the content hash.
//!
//! Schema 1 keeps the `user`, `metadata`, and `log` field sources. Schema 2
//! adds the derived `pipeline` and `checker` sources. The stored TOML shape is
//! flat: `source = "pipeline"` with `pipeline_step` and `value_pointer`, and
//! `source = "checker"` with `value_pointer`. The public [`FieldSource`] keeps
//! those pointers in its data-carrying variants so a derived field always
//! travels with its source coordinates.
//!
//! Loading is all-or-nothing. Any unsupported schema, duplicate id or order,
//! missing required property, invalid phase/field/selector, bad source anchor,
//! or unresolved selector reference rejects the whole definition with its
//! file, name, and offending field. No partially valid definition is returned.

// Definition errors carry the file, definition name, and field needed for a
// useful diagnostic. Loading a checklist is a cold path, so the larger `Err`
// variant is preferable to boxing it and complicating every caller.
#![allow(clippy::result_large_err)]

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The current `Checklist_Definition` schema version this module writes.
pub const SCHEMA_VERSION: u32 = 2;
/// The original `Checklist_Definition` schema, still accepted on read.
pub const SCHEMA_VERSION_1: u32 = 1;
/// The `Checklist_Definition` schema with derived `pipeline`/`checker` fields.
pub const SCHEMA_VERSION_2: u32 = 2;
/// Every schema version the parser accepts.
pub const SUPPORTED_SCHEMA_VERSIONS: [u32; 2] = [SCHEMA_VERSION_1, SCHEMA_VERSION_2];

/// True when `schema` is a readable `Checklist_Definition` schema.
#[must_use]
pub const fn is_supported_schema(schema: u32) -> bool {
    schema == SCHEMA_VERSION_1 || schema == SCHEMA_VERSION_2
}

/// `Session_Log` record kinds a selector may name.
///
/// These are the `kind` values emitted by [`crate::session_log::RecordBody`].
pub const RECORD_KINDS: [&str; 10] = [
    "header",
    "observation",
    "marker",
    "anomaly",
    "error",
    "exception",
    "skipped-hook",
    "overlap",
    "dropped",
    "close",
];

/// The comparison choices a `Cross_Check` prompt must offer.
pub const CROSS_CHECK_OUTCOMES: [&str; 4] = ["match", "mismatch", "unresolved", "not-observed"];

/// One parsed `Checklist_Definition`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChecklistDefinition {
    /// Schema version: [`SCHEMA_VERSION_1`] or [`SCHEMA_VERSION_2`].
    pub schema: u32,
    /// Stable checklist name, for example `inventory_layout`.
    pub name: String,
    /// Monotonic checklist version. Version changes preserve old `Run_Records`.
    pub version: u32,
    /// Human-readable title.
    pub title: String,
    /// Probe names this definition applies to.
    pub probes: Vec<String>,
    /// Source anchor in the authoritative Markdown procedure.
    pub source: String,
    /// Named observation selectors, keyed by stable selector id.
    #[serde(default)]
    pub selectors: BTreeMap<String, Selector>,
    /// Ordered steps. Valid definitions have unique ids and orders, ascending
    /// by `order`.
    pub steps: Vec<ChecklistStep>,
}

/// A constrained record selector.
///
/// A selector only reads RFC 6901 JSON Pointer values and compares them with
/// literal scalars or existence. It cannot execute code. The map key is the
/// stable selector id referenced by steps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Selector {
    /// Human-readable label shown in the UI.
    pub label: String,
    /// A `Session_Log` record kind from [`RECORD_KINDS`].
    pub kind: String,
    /// Optional Probe name; when present it must be one of `probes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<String>,
    /// How matching records are grouped.
    #[serde(default)]
    pub group: SelectorGroup,
    /// Pointer to the Probe-specific snapshot, call, sample, or window id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_pointer: Option<String>,
    /// Pointers copied into the observation context.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context_pointers: Vec<String>,
    /// Pointer to the grouping value; required for [`SelectorGroup::Field`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_pointer: Option<String>,
    /// All-of literal match rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<MatchRule>,
    /// Optional app-local annotation action/binding declared by the
    /// checklist. Absence does not hide the default Marker or primary
    /// `Probe_Snapshot` actions; it only means no override was declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotation: Option<SelectorAnnotation>,
}

/// How a selector resolves records.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SelectorGroup {
    /// Resolve one record.
    #[default]
    None,
    /// Resolve all matching records in the latest/selected Marker interval.
    MarkerInterval,
    /// Group matching records by the value at `group_pointer`.
    Field,
}

impl SelectorGroup {
    /// Returns the TOML spelling of this grouping mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::MarkerInterval => "marker-interval",
            Self::Field => "field",
        }
    }
}

/// The observation role exposed by an app-local annotation action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AnnotationActionKind {
    /// A game-produced F8 Marker.
    Marker,
    /// A game-produced `Probe_Snapshot` or other declared observation.
    ProbeSnapshot,
}

impl AnnotationActionKind {
    /// Returns the TOML spelling of this action kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Marker => "marker",
            Self::ProbeSnapshot => "probe-snapshot",
        }
    }
}

/// A function key that can be bound to an app-local annotation action.
///
/// Schema 1 accepts F1 through F24. Bindings are data: the Companion reads
/// them only while its own window has keyboard focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnnotationKey {
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    F16,
    F17,
    F18,
    F19,
    F20,
    F21,
    F22,
    F23,
    F24,
}

impl AnnotationKey {
    /// Parses `F1` through `F24`. Other keys are not annotation bindings.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let digits = value.strip_prefix('F')?;
        if digits.is_empty()
            || !digits.bytes().all(|byte| byte.is_ascii_digit())
            || (digits.len() > 1 && digits.starts_with('0'))
        {
            return None;
        }
        Self::from_number(digits.parse().ok()?)
    }

    /// Returns the key for a 1-based function-key number in `1..=24`.
    #[must_use]
    pub const fn from_number(number: u8) -> Option<Self> {
        Some(match number {
            1 => Self::F1,
            2 => Self::F2,
            3 => Self::F3,
            4 => Self::F4,
            5 => Self::F5,
            6 => Self::F6,
            7 => Self::F7,
            8 => Self::F8,
            9 => Self::F9,
            10 => Self::F10,
            11 => Self::F11,
            12 => Self::F12,
            13 => Self::F13,
            14 => Self::F14,
            15 => Self::F15,
            16 => Self::F16,
            17 => Self::F17,
            18 => Self::F18,
            19 => Self::F19,
            20 => Self::F20,
            21 => Self::F21,
            22 => Self::F22,
            23 => Self::F23,
            24 => Self::F24,
            _ => return None,
        })
    }

    /// Returns the 1-based function-key number.
    #[must_use]
    pub const fn number(self) -> u8 {
        match self {
            Self::F1 => 1,
            Self::F2 => 2,
            Self::F3 => 3,
            Self::F4 => 4,
            Self::F5 => 5,
            Self::F6 => 6,
            Self::F7 => 7,
            Self::F8 => 8,
            Self::F9 => 9,
            Self::F10 => 10,
            Self::F11 => 11,
            Self::F12 => 12,
            Self::F13 => 13,
            Self::F14 => 14,
            Self::F15 => 15,
            Self::F16 => 16,
            Self::F17 => 17,
            Self::F18 => 18,
            Self::F19 => 19,
            Self::F20 => 20,
            Self::F21 => 21,
            Self::F22 => 22,
            Self::F23 => 23,
            Self::F24 => 24,
        }
    }

    /// Returns the stable `F<n>` spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F3 => "F3",
            Self::F4 => "F4",
            Self::F5 => "F5",
            Self::F6 => "F6",
            Self::F7 => "F7",
            Self::F8 => "F8",
            Self::F9 => "F9",
            Self::F10 => "F10",
            Self::F11 => "F11",
            Self::F12 => "F12",
            Self::F13 => "F13",
            Self::F14 => "F14",
            Self::F15 => "F15",
            Self::F16 => "F16",
            Self::F17 => "F17",
            Self::F18 => "F18",
            Self::F19 => "F19",
            Self::F20 => "F20",
            Self::F21 => "F21",
            Self::F22 => "F22",
            Self::F23 => "F23",
            Self::F24 => "F24",
        }
    }

    /// Display label used by the annotation UI.
    #[must_use]
    pub fn label(self) -> String {
        self.as_str().to_owned()
    }
}

impl fmt::Display for AnnotationKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Serialize for AnnotationKey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for AnnotationKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unsupported annotation key `{value}`; expected F1 through F24"
            ))
        })
    }
}

/// Optional generic annotation action declared by a selector.
///
/// This is deliberately Probe-agnostic: any selector can expose a Marker or
/// `Probe_Snapshot` action, mark itself as the primary snapshot, or declare an
/// app-local function-key binding. A non-primary action without a binding
/// remains available as a button.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectorAnnotation {
    /// Observation role to annotate.
    pub action: AnnotationActionKind,
    /// True for the checklist's primary `Probe_Snapshot` action.
    #[serde(default, skip_serializing_if = "is_false")]
    pub primary: bool,
    /// Optional app-local function key. Defaults are derived from the action
    /// role: F8 for Marker and F6 for the primary `Probe_Snapshot`.
    #[serde(default, alias = "key", skip_serializing_if = "Option::is_none")]
    pub binding: Option<AnnotationKey>,
    /// Optional accessible action label override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// One all-of selector match rule: `pointer` plus exactly one of `equals` or
/// `exists = true`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchRule {
    /// RFC 6901 JSON Pointer into the complete record.
    pub pointer: String,
    /// Literal scalar equality.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<toml::Value>,
    /// Existence check. Only `true` is meaningful.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exists: Option<bool>,
}

/// The phase a step belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// Safety, `Test_Save`, and pre-flight work.
    Preflight,
    /// Probe-specific procedure.
    Procedure,
    /// Final save.
    PersistenceSave,
    /// Final reload.
    PersistenceReload,
    /// Final dump.
    PersistenceDump,
    /// Final comparison.
    PersistenceCompare,
}

impl Phase {
    /// Returns the TOML spelling of this phase.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preflight => "preflight",
            Self::Procedure => "procedure",
            Self::PersistenceSave => "persistence-save",
            Self::PersistenceReload => "persistence-reload",
            Self::PersistenceDump => "persistence-dump",
            Self::PersistenceCompare => "persistence-compare",
        }
    }

    /// True for the four final persistence phases.
    #[must_use]
    pub const fn is_persistence(self) -> bool {
        matches!(
            self,
            Self::PersistenceSave
                | Self::PersistenceReload
                | Self::PersistenceDump
                | Self::PersistenceCompare
        )
    }
}

/// One ordered checklist step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChecklistStep {
    /// Stable step id, unique within the definition.
    pub id: String,
    /// Unique order value; steps are ordered ascending by this value.
    pub order: u32,
    /// Procedure phase.
    pub phase: Phase,
    /// Human-readable title.
    pub title: String,
    /// Full instruction text.
    pub instruction: String,
    /// The next action the tester must take.
    pub next_action: String,
    /// Source anchor in the authoritative Markdown procedure.
    pub source: String,
    /// Expected observations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected: Vec<String>,
    /// Number of Marker observations required by this step.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub required_markers: u32,
    /// `Probe_Snapshot` requirements.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub observations: Vec<ObservationSpec>,
    /// Values the tester enters or confirms.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<StepField>,
    /// Screenshot prompts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screenshots: Vec<ScreenshotPrompt>,
    /// `Cross_Check` prompts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cross_checks: Vec<CrossCheckPrompt>,
    /// Whether the step may record an explicit not-covered gap.
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_not_covered: bool,
}

impl ChecklistStep {
    /// Returns the evidence policy derived from this step's declarations.
    ///
    /// Required fields, screenshots, and `Cross_Checks` are those explicitly
    /// marked required; observations with `min_count = 0` remain optional.
    #[must_use]
    pub fn evidence_policy(&self) -> EvidencePolicy {
        EvidencePolicy {
            required_markers: self.required_markers,
            observations: self.observations.clone(),
            required_fields: self
                .fields
                .iter()
                .filter(|field| field.required)
                .map(|field| field.id.clone())
                .collect(),
            required_screenshots: self
                .screenshots
                .iter()
                .filter(|screenshot| screenshot.required)
                .map(|screenshot| screenshot.id.clone())
                .collect(),
            required_cross_checks: self
                .cross_checks
                .iter()
                .filter(|cross_check| cross_check.required_reference)
                .map(|cross_check| cross_check.id.clone())
                .collect(),
            allow_not_covered: self.allow_not_covered,
        }
    }
}

/// A required or optional `Probe_Snapshot` expectation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObservationSpec {
    /// Selector id from the definition's selector map.
    pub selector: String,
    /// Minimum number of matching records. `0` makes the expectation optional.
    pub min_count: u32,
    /// Optional expected Probe-specific id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_id: Option<toml::Value>,
}

/// A value declared by a step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StepFieldRepr", into = "StepFieldRepr")]
pub struct StepField {
    /// Stable field id, unique within the step.
    pub id: String,
    /// Human-readable label.
    pub label: String,
    /// Declared data type.
    #[serde(rename = "type")]
    pub field_type: FieldType,
    /// Whether the field is required for evidence readiness.
    pub required: bool,
    /// Where the value comes from.
    pub source: FieldSource,
    /// Help text shown next to the field.
    pub help: String,
    /// Optional unit display text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// Allowed values; required and non-empty for `enum` fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed: Vec<String>,
    /// Inclusive lower bound for `integer`/`number` fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// Inclusive upper bound for `integer`/`number` fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Metadata pointer for `source = "metadata"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata_pointer: Option<String>,
    /// Selector id for `source = "log"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    /// Value pointer for `source = "log"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_pointer: Option<String>,
}

/// The data type of a [`StepField`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldType {
    String,
    Text,
    Integer,
    Number,
    Boolean,
    Enum,
    Timestamp,
}

impl FieldType {
    /// Returns the TOML spelling of this field type.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Text => "text",
            Self::Integer => "integer",
            Self::Number => "number",
            Self::Boolean => "boolean",
            Self::Enum => "enum",
            Self::Timestamp => "timestamp",
        }
    }

    /// True for the numeric types that may declare `min`/`max`.
    #[must_use]
    pub const fn is_numeric(self) -> bool {
        matches!(self, Self::Integer | Self::Number)
    }
}

/// Where a [`StepField`] value comes from.
///
/// `Pipeline` and `Checker` are derived, non-editable sources introduced by
/// schema 2. Their source coordinates travel inside the variant; the TOML
/// representation stays flat (`source = "pipeline"` plus `pipeline_step` and
/// `value_pointer`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldSource {
    /// Entered or explicitly confirmed by the user. Never auto-populated.
    User,
    /// Derived from `Session_Metadata` through `metadata_pointer`.
    Metadata,
    /// Derived from a `Session_Log` observation through `selector` and
    /// `value_pointer`.
    Log,
    /// Derived from recorded `Pipeline_Evidence` for one pipeline step.
    Pipeline {
        /// Pipeline step whose recorded evidence supplies the value.
        pipeline_step: String,
        /// RFC 6901 JSON Pointer into that step's recorded evidence.
        value_pointer: String,
    },
    /// Derived from the latest current `Checker_Result`.
    Checker {
        /// RFC 6901 JSON Pointer into the recorded probe-check report.
        value_pointer: String,
    },
}

impl FieldSource {
    /// Returns the TOML spelling of this source.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Metadata => "metadata",
            Self::Log => "log",
            Self::Pipeline { .. } => "pipeline",
            Self::Checker { .. } => "checker",
        }
    }

    /// True for sources the Workbench derives from recorded evidence. Derived
    /// fields are never user-editable and never auto-populate a `user` field.
    #[must_use]
    pub const fn is_derived(&self) -> bool {
        !matches!(self, Self::User)
    }

    /// True when the user may enter or confirm this field directly.
    #[must_use]
    pub const fn is_user_editable(&self) -> bool {
        matches!(self, Self::User)
    }

    /// True for the schema-2-only source variants.
    #[must_use]
    pub const fn requires_schema_2(&self) -> bool {
        matches!(self, Self::Pipeline { .. } | Self::Checker { .. })
    }
}

/// Flat TOML shape of a [`StepField`].
///
/// Keeping this separate from the public data-carrying [`FieldSource`] lets
/// schema-2 definitions use `source = "pipeline"` with sibling
/// `pipeline_step`/`value_pointer` keys while the model keeps the pointers in
/// the variant. `pipeline_step` is rejected for every other source during
/// conversion.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StepFieldRepr {
    id: String,
    label: String,
    #[serde(rename = "type")]
    field_type: FieldType,
    required: bool,
    source: FieldSourceTag,
    help: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    allowed: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    metadata_pointer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value_pointer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pipeline_step: Option<String>,
}

/// The `source` spelling in the flat TOML shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum FieldSourceTag {
    User,
    Metadata,
    Log,
    Pipeline,
    Checker,
}

impl From<StepField> for StepFieldRepr {
    fn from(field: StepField) -> Self {
        let StepField {
            id,
            label,
            field_type,
            required,
            source,
            help,
            unit,
            allowed,
            min,
            max,
            metadata_pointer,
            selector,
            value_pointer,
        } = field;

        let mut pipeline_step = None;
        let mut value_pointer = value_pointer;
        let source = match source {
            FieldSource::User => FieldSourceTag::User,
            FieldSource::Metadata => FieldSourceTag::Metadata,
            FieldSource::Log => FieldSourceTag::Log,
            FieldSource::Pipeline {
                pipeline_step: step,
                value_pointer: pointer,
            } => {
                pipeline_step = Some(step);
                value_pointer = Some(pointer);
                FieldSourceTag::Pipeline
            }
            FieldSource::Checker {
                value_pointer: pointer,
            } => {
                value_pointer = Some(pointer);
                FieldSourceTag::Checker
            }
        };

        Self {
            id,
            label,
            field_type,
            required,
            source,
            help,
            unit,
            allowed,
            min,
            max,
            metadata_pointer,
            selector,
            value_pointer,
            pipeline_step,
        }
    }
}

impl TryFrom<StepFieldRepr> for StepField {
    type Error = String;

    fn try_from(repr: StepFieldRepr) -> Result<Self, Self::Error> {
        let StepFieldRepr {
            id,
            label,
            field_type,
            required,
            source,
            help,
            unit,
            allowed,
            min,
            max,
            metadata_pointer,
            selector,
            value_pointer,
            pipeline_step,
        } = repr;

        if source != FieldSourceTag::Pipeline && pipeline_step.is_some() {
            return Err("pipeline_step is only valid with source = \"pipeline\"".to_owned());
        }

        let mut field_value_pointer = value_pointer;
        let source = match source {
            FieldSourceTag::User => FieldSource::User,
            FieldSourceTag::Metadata => FieldSource::Metadata,
            FieldSourceTag::Log => FieldSource::Log,
            FieldSourceTag::Pipeline => {
                let pipeline_step = pipeline_step.ok_or_else(|| {
                    "missing field `pipeline_step` for a pipeline source".to_owned()
                })?;
                let value_pointer = field_value_pointer.take().ok_or_else(|| {
                    "missing field `value_pointer` for a pipeline source".to_owned()
                })?;
                FieldSource::Pipeline {
                    pipeline_step,
                    value_pointer,
                }
            }
            FieldSourceTag::Checker => {
                let value_pointer = field_value_pointer.take().ok_or_else(|| {
                    "missing field `value_pointer` for a checker source".to_owned()
                })?;
                FieldSource::Checker { value_pointer }
            }
        };

        Ok(Self {
            id,
            label,
            field_type,
            required,
            source,
            help,
            unit,
            allowed,
            min,
            max,
            metadata_pointer,
            selector,
            value_pointer: field_value_pointer,
        })
    }
}

/// A screenshot prompt attached to a step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenshotPrompt {
    /// Stable screenshot prompt id, unique within the step.
    pub id: String,
    /// Instruction shown before capturing/importing.
    pub prompt: String,
    /// Selector id the screenshot must be associated with.
    pub association: String,
    /// Whether this screenshot is required for evidence readiness.
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
}

/// A `Cross_Check` prompt attached to a step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossCheckPrompt {
    /// Stable `Cross_Check` id, unique within the step.
    pub id: String,
    /// Exact game UI value to observe.
    pub ui_prompt: String,
    /// Relevant probe record or field to inspect.
    pub probe_prompt: String,
    /// Selector id for the required observation.
    pub selector: String,
    /// Pointer to the probe value.
    pub value_pointer: String,
    /// Whether an `Observation_Reference` is required.
    #[serde(default, skip_serializing_if = "is_false")]
    pub required_reference: bool,
    /// Comparison choices offered to the user.
    pub outcomes: Vec<String>,
}

/// The required/optional evidence policy derived from a [`ChecklistStep`].
#[derive(Debug, Clone, PartialEq)]
pub struct EvidencePolicy {
    /// Required Marker count.
    pub required_markers: u32,
    /// `Probe_Snapshot` requirements, including their `min_count`.
    pub observations: Vec<ObservationSpec>,
    /// Ids of required user/metadata/log fields.
    pub required_fields: Vec<String>,
    /// Ids of required screenshot prompts.
    pub required_screenshots: Vec<String>,
    /// Ids of `Cross_Checks` requiring an `Observation_Reference`.
    pub required_cross_checks: Vec<String>,
    /// Whether an explicit not-covered gap is allowed.
    pub allow_not_covered: bool,
}

/// The identity of a loaded checklist definition.
///
/// The hash is SHA-256 over the exact file bytes, so a version change or a
/// content change both prevent silent reinterpretation of old `Run_Records`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefinitionId {
    /// Checklist name.
    pub name: String,
    /// Checklist version.
    pub version: u32,
    /// Schema version.
    pub schema: u32,
    /// Lowercase hex SHA-256 of the exact file bytes.
    pub sha256: String,
}

impl DefinitionId {
    /// Builds the identity for `definition` from the exact file `source` bytes.
    #[must_use]
    pub fn from_definition(definition: &ChecklistDefinition, source: impl AsRef<[u8]>) -> Self {
        Self {
            name: definition.name.clone(),
            version: definition.version,
            schema: definition.schema,
            sha256: sha256_hex(source.as_ref()),
        }
    }

    /// True when name, version, schema, and content hash all match.
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        self == other
    }
}

impl ChecklistDefinition {
    /// Returns this definition's identity for the exact file `source` bytes.
    #[must_use]
    pub fn id(&self, source: impl AsRef<[u8]>) -> DefinitionId {
        DefinitionId::from_definition(self, source)
    }
}

/// Why a definition was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefinitionErrorKind {
    /// TOML syntax or shape error.
    Toml { message: String },
    /// The definition bytes are not UTF-8.
    Utf8,
    /// The definition declares a schema outside [`SUPPORTED_SCHEMA_VERSIONS`].
    UnsupportedSchema { found: u32 },
    /// A required property is absent.
    MissingProperty { property: String },
    /// A required property is present but empty/whitespace.
    EmptyProperty,
    /// Two steps share an id.
    DuplicateStepId { id: String },
    /// Two steps share an order value.
    DuplicateStepOrder { order: u32 },
    /// Two fields in one step share an id.
    DuplicateFieldId { step: String, id: String },
    /// Two selectors share an id.
    DuplicateSelectorId { id: String },
    /// Two prompts in one step share an id.
    DuplicatePromptId { step: String, id: String },
    /// A step references a selector that is not defined.
    UnknownSelector { selector: String },
    /// A JSON Pointer is not RFC 6901 syntax.
    InvalidPointer { pointer: String, reason: String },
    /// A selector's configuration is invalid.
    InvalidSelector { selector: String, reason: String },
    /// Numeric bounds do not form a usable interval.
    InvalidBounds { reason: String },
    /// Any other invalid property value.
    InvalidValue { reason: String },
}

impl fmt::Display for DefinitionErrorKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Toml { message } => write!(formatter, "invalid TOML: {message}")?,
            Self::Utf8 => formatter.write_str("the definition is not valid UTF-8")?,
            Self::UnsupportedSchema { found } => write!(
                formatter,
                "unsupported schema {found}, expected 1 or {SCHEMA_VERSION}"
            )?,
            Self::MissingProperty { property } => {
                write!(formatter, "missing required property `{property}`")?;
            }
            Self::EmptyProperty => formatter.write_str("required property is empty")?,
            Self::DuplicateStepId { id } => write!(formatter, "duplicate step id `{id}`")?,
            Self::DuplicateStepOrder { order } => {
                write!(formatter, "duplicate step order {order}")?;
            }
            Self::DuplicateFieldId { step, id } => {
                write!(formatter, "step `{step}` has duplicate field id `{id}`")?;
            }
            Self::DuplicateSelectorId { id } => {
                write!(formatter, "duplicate selector id `{id}`")?;
            }
            Self::DuplicatePromptId { step, id } => {
                write!(formatter, "step `{step}` has duplicate prompt id `{id}`")?;
            }
            Self::UnknownSelector { selector } => {
                write!(formatter, "unknown selector `{selector}`")?;
            }
            Self::InvalidPointer { pointer, reason } => {
                write!(formatter, "invalid JSON Pointer `{pointer}`: {reason}")?;
            }
            Self::InvalidSelector { selector, reason } => {
                write!(formatter, "invalid selector `{selector}`: {reason}")?;
            }
            Self::InvalidBounds { reason } => {
                write!(formatter, "invalid bounds: {reason}")?;
            }
            Self::InvalidValue { reason } => formatter.write_str(reason)?,
        }
        Ok(())
    }
}

/// A rejected definition: the file, definition name, and offending field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionError {
    /// File the definition was loaded from.
    pub file: String,
    /// Definition name, or `<unknown>` when it could not be read.
    pub name: String,
    /// Dotted path to the offending field.
    pub field: String,
    /// Machine-readable rejection reason.
    pub kind: DefinitionErrorKind,
}

impl DefinitionError {
    fn new(
        file: impl Into<String>,
        name: impl Into<String>,
        field: impl Into<String>,
        kind: DefinitionErrorKind,
    ) -> Self {
        Self {
            file: file.into(),
            name: name.into(),
            field: field.into(),
            kind,
        }
    }

    /// Returns the file the definition was loaded from.
    #[must_use]
    pub fn file(&self) -> &str {
        &self.file
    }

    /// Returns the definition name, or `<unknown>`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the dotted path to the offending field.
    #[must_use]
    pub fn field(&self) -> &str {
        &self.field
    }

    /// Returns the machine-readable rejection reason.
    #[must_use]
    pub const fn kind(&self) -> &DefinitionErrorKind {
        &self.kind
    }
}

impl fmt::Display for DefinitionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: {}: [{}] {}",
            self.file, self.name, self.field, self.kind
        )
    }
}

impl std::error::Error for DefinitionError {}

// serde's `skip_serializing_if` passes the field by reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_zero(value: &u32) -> bool {
    *value == 0
}

// serde's `skip_serializing_if` passes the field by reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(value: &bool) -> bool {
    !*value
}

/// Rejects schema-incompatible or incomplete field-source declarations in the
/// raw TOML before the model conversion.
///
/// This gives schema-1 rejection and missing schema-2 pointers precise field
/// paths; the public [`FieldSource`] variants always carry their pointers, so
/// a missing pointer cannot be represented after conversion.
fn validate_raw_schema_sources(
    file: &str,
    name: &str,
    value: &toml::Value,
) -> Result<(), DefinitionError> {
    let schema = value
        .get("schema")
        .and_then(toml::Value::as_integer)
        .unwrap_or(i64::from(SCHEMA_VERSION));
    let Some(steps) = value.get("steps").and_then(toml::Value::as_array) else {
        return Ok(());
    };

    for (step_index, step) in steps.iter().enumerate() {
        let Some(fields) = step.get("fields").and_then(toml::Value::as_array) else {
            continue;
        };
        for (field_index, field) in fields.iter().enumerate() {
            let Some(source) = field.get("source").and_then(toml::Value::as_str) else {
                continue;
            };
            let path = format!("steps[{step_index}].fields[{field_index}]");
            let field_id = field
                .get("id")
                .and_then(toml::Value::as_str)
                .unwrap_or("<unknown>");

            if schema == i64::from(SCHEMA_VERSION_1) && matches!(source, "pipeline" | "checker") {
                return Err(fail(
                    file,
                    name,
                    format!("{path}.source"),
                    DefinitionErrorKind::InvalidValue {
                        reason: format!(
                            "field `{field_id}` uses source `{source}`, which requires schema 2"
                        ),
                    },
                ));
            }

            if source != "pipeline" && field.get("pipeline_step").is_some() {
                return Err(fail(
                    file,
                    name,
                    format!("{path}.pipeline_step"),
                    DefinitionErrorKind::InvalidValue {
                        reason: format!(
                            "field `{field_id}` may declare pipeline_step only with source = \"pipeline\""
                        ),
                    },
                ));
            }

            if source == "pipeline" {
                for property in ["pipeline_step", "value_pointer"] {
                    match field.get(property) {
                        None => {
                            return Err(fail(
                                file,
                                name,
                                format!("{path}.{property}"),
                                DefinitionErrorKind::MissingProperty {
                                    property: property.to_owned(),
                                },
                            ));
                        }
                        Some(value) if !value.is_str() => {
                            return Err(fail(
                                file,
                                name,
                                format!("{path}.{property}"),
                                DefinitionErrorKind::InvalidValue {
                                    reason: format!("`{property}` must be a string"),
                                },
                            ));
                        }
                        Some(_) => {}
                    }
                }
            } else if source == "checker" {
                match field.get("value_pointer") {
                    None => {
                        return Err(fail(
                            file,
                            name,
                            format!("{path}.value_pointer"),
                            DefinitionErrorKind::MissingProperty {
                                property: "value_pointer".to_owned(),
                            },
                        ));
                    }
                    Some(value) if !value.is_str() => {
                        return Err(fail(
                            file,
                            name,
                            format!("{path}.value_pointer"),
                            DefinitionErrorKind::InvalidValue {
                                reason: "`value_pointer` must be a string".to_owned(),
                            },
                        ));
                    }
                    Some(_) => {}
                }
            }
        }
    }

    Ok(())
}

/// Parses and validates a schema-1 or schema-2 definition from `source` bytes.
///
/// `source` may be a `&str` or the exact file bytes. The bytes are only used
/// for UTF-8 decoding here; pass the same bytes to [`DefinitionId`] for the
/// content hash. The whole definition is rejected on any error.
///
/// # Errors
///
/// Returns a [`DefinitionError`] naming the file, definition name, and
/// offending field. No partially valid definition is returned.
pub fn parse_definition(
    file: &str,
    source: impl AsRef<[u8]>,
) -> Result<ChecklistDefinition, DefinitionError> {
    let bytes = source.as_ref();
    let text = std::str::from_utf8(bytes)
        .map_err(|_| DefinitionError::new(file, "<unknown>", "", DefinitionErrorKind::Utf8))?;

    let value: toml::Value =
        toml::from_str(text).map_err(|error| toml_error(file, text, None, &error))?;
    let name = value
        .get("name")
        .and_then(toml::Value::as_str)
        .unwrap_or("<unknown>");

    if let Some(found) = value.get("schema").and_then(toml::Value::as_integer) {
        let supported = u32::try_from(found).is_ok_and(is_supported_schema);
        if !supported {
            return Err(DefinitionError::new(
                file,
                name,
                "schema",
                DefinitionErrorKind::UnsupportedSchema {
                    found: u32::try_from(found).unwrap_or(u32::MAX),
                },
            ));
        }
    }

    validate_raw_schema_sources(file, name, &value)?;

    let definition: ChecklistDefinition =
        toml::from_str(text).map_err(|error| toml_error(file, text, Some(name), &error))?;
    validate_definition(&definition, file)?;
    Ok(definition)
}

/// Validates a parsed definition and rejects it as a whole on any error.
///
/// This checks the schema, required properties, unique and ascending step
/// order, unique step/field/selector/prompt ids, source anchors, phases,
/// field types/sources/bounds, selector configuration, and every selector
/// reference made by a step.
///
/// # Errors
///
/// Returns a [`DefinitionError`] naming the file, definition name, and
/// offending field.
#[allow(clippy::too_many_lines)]
pub fn validate_definition(
    definition: &ChecklistDefinition,
    file: &str,
) -> Result<(), DefinitionError> {
    let name = definition.name.as_str();
    if !is_supported_schema(definition.schema) {
        return Err(fail(
            file,
            name,
            "schema",
            DefinitionErrorKind::UnsupportedSchema {
                found: definition.schema,
            },
        ));
    }
    if name.trim().is_empty() {
        return Err(fail(
            file,
            "<unknown>",
            "name",
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if definition.title.trim().is_empty() {
        return Err(fail(
            file,
            name,
            "title",
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if definition.probes.is_empty() {
        return Err(fail(
            file,
            name,
            "probes",
            DefinitionErrorKind::InvalidValue {
                reason: "at least one applicable Probe is required".to_owned(),
            },
        ));
    }
    let mut probes = HashSet::new();
    for (index, probe) in definition.probes.iter().enumerate() {
        let field = format!("probes[{index}]");
        if probe.trim().is_empty() {
            return Err(fail(file, name, field, DefinitionErrorKind::EmptyProperty));
        }
        if !probes.insert(probe.as_str()) {
            return Err(fail(
                file,
                name,
                field,
                DefinitionErrorKind::InvalidValue {
                    reason: format!("duplicate Probe `{probe}`"),
                },
            ));
        }
    }
    if definition.source.trim().is_empty() {
        return Err(fail(
            file,
            name,
            "source",
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if definition.steps.is_empty() {
        return Err(fail(
            file,
            name,
            "steps",
            DefinitionErrorKind::InvalidValue {
                reason: "at least one Checklist_Step is required".to_owned(),
            },
        ));
    }

    for (id, selector) in &definition.selectors {
        validate_selector(file, name, id, selector)?;
    }

    let mut step_ids = HashSet::new();
    let mut orders = BTreeSet::new();
    let mut previous_order: Option<u32> = None;
    for (index, step) in definition.steps.iter().enumerate() {
        let path = format!("steps[{index}]");
        validate_step(
            file,
            name,
            &path,
            step,
            &definition.selectors,
            definition.schema,
        )?;

        if !step_ids.insert(step.id.as_str()) {
            return Err(fail(
                file,
                name,
                format!("{path}.id"),
                DefinitionErrorKind::DuplicateStepId {
                    id: step.id.clone(),
                },
            ));
        }
        if !orders.insert(step.order) {
            return Err(fail(
                file,
                name,
                format!("{path}.order"),
                DefinitionErrorKind::DuplicateStepOrder { order: step.order },
            ));
        }
        if let Some(previous) = previous_order
            && step.order < previous
        {
            return Err(fail(
                file,
                name,
                format!("{path}.order"),
                DefinitionErrorKind::InvalidValue {
                    reason: format!(
                        "steps must be ordered by ascending order; {previous} precedes {}",
                        step.order
                    ),
                },
            ));
        }
        previous_order = Some(step.order);
    }

    Ok(())
}

/// Serializes a definition in the schema-1 or schema-2 TOML shape.
///
/// # Errors
///
/// Returns the TOML serializer error.
pub fn to_toml_definition(definition: &ChecklistDefinition) -> Result<String, toml::ser::Error> {
    toml::to_string(definition)
}

/// Lowercase hex SHA-256 of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn fail(
    file: &str,
    name: &str,
    field: impl Into<String>,
    kind: DefinitionErrorKind,
) -> DefinitionError {
    DefinitionError::new(file, name, field, kind)
}

#[allow(clippy::too_many_lines)]
fn validate_selector(
    file: &str,
    name: &str,
    id: &str,
    selector: &Selector,
) -> Result<(), DefinitionError> {
    let path = format!("selectors.{id}");
    if id.trim().is_empty() {
        return Err(fail(
            file,
            name,
            "selectors",
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if selector.label.trim().is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.label"),
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if !RECORD_KINDS.contains(&selector.kind.as_str()) {
        return Err(fail(
            file,
            name,
            format!("{path}.kind"),
            DefinitionErrorKind::InvalidSelector {
                selector: id.to_owned(),
                reason: format!("unsupported record kind `{}`", selector.kind),
            },
        ));
    }
    if let Some(probe) = &selector.probe
        && probe.trim().is_empty()
    {
        return Err(fail(
            file,
            name,
            format!("{path}.probe"),
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if let Some(pointer) = &selector.id_pointer {
        validate_pointer(file, name, &format!("{path}.id_pointer"), pointer)?;
    }
    let mut context_pointers = HashSet::new();
    for (index, pointer) in selector.context_pointers.iter().enumerate() {
        let field = format!("{path}.context_pointers[{index}]");
        validate_pointer(file, name, &field, pointer)?;
        if !context_pointers.insert(pointer.as_str()) {
            return Err(fail(
                file,
                name,
                field,
                DefinitionErrorKind::InvalidSelector {
                    selector: id.to_owned(),
                    reason: format!("duplicate context pointer `{pointer}`"),
                },
            ));
        }
    }

    match selector.group {
        SelectorGroup::Field => {
            let pointer = selector.group_pointer.as_deref().ok_or_else(|| {
                fail(
                    file,
                    name,
                    format!("{path}.group_pointer"),
                    DefinitionErrorKind::MissingProperty {
                        property: "group_pointer".to_owned(),
                    },
                )
            })?;
            validate_pointer(file, name, &format!("{path}.group_pointer"), pointer)?;
        }
        SelectorGroup::None | SelectorGroup::MarkerInterval => {
            if selector.group_pointer.is_some() {
                return Err(fail(
                    file,
                    name,
                    format!("{path}.group_pointer"),
                    DefinitionErrorKind::InvalidSelector {
                        selector: id.to_owned(),
                        reason: "group_pointer is only valid with group = \"field\"".to_owned(),
                    },
                ));
            }
        }
    }

    let mut match_pointers = HashSet::new();
    for (index, rule) in selector.matches.iter().enumerate() {
        let field = format!("{path}.matches[{index}]");
        validate_pointer(file, name, &format!("{field}.pointer"), &rule.pointer)?;
        if !match_pointers.insert(rule.pointer.as_str()) {
            return Err(fail(
                file,
                name,
                format!("{field}.pointer"),
                DefinitionErrorKind::InvalidSelector {
                    selector: id.to_owned(),
                    reason: format!("duplicate match pointer `{}`", rule.pointer),
                },
            ));
        }
        match (&rule.equals, rule.exists) {
            (Some(_), Some(_)) => {
                return Err(fail(
                    file,
                    name,
                    field,
                    DefinitionErrorKind::InvalidSelector {
                        selector: id.to_owned(),
                        reason: "exactly one of `equals` or `exists = true` is required".to_owned(),
                    },
                ));
            }
            (Some(value), None) => validate_literal(file, name, &field, id, value)?,
            (None, Some(true)) => {}
            (None, Some(false)) => {
                return Err(fail(
                    file,
                    name,
                    field,
                    DefinitionErrorKind::InvalidSelector {
                        selector: id.to_owned(),
                        reason: "`exists` must be true when present".to_owned(),
                    },
                ));
            }
            (None, None) => {
                return Err(fail(
                    file,
                    name,
                    field,
                    DefinitionErrorKind::InvalidSelector {
                        selector: id.to_owned(),
                        reason: "one of `equals` or `exists = true` is required".to_owned(),
                    },
                ));
            }
        }
    }

    if let Some(annotation) = &selector.annotation {
        if annotation
            .label
            .as_ref()
            .is_some_and(|label| label.trim().is_empty())
        {
            return Err(fail(
                file,
                name,
                format!("{path}.annotation.label"),
                DefinitionErrorKind::EmptyProperty,
            ));
        }
        if annotation.primary && annotation.action != AnnotationActionKind::ProbeSnapshot {
            return Err(fail(
                file,
                name,
                format!("{path}.annotation.primary"),
                DefinitionErrorKind::InvalidValue {
                    reason: "only a Probe_Snapshot action can be primary".to_owned(),
                },
            ));
        }
    }

    Ok(())
}

fn validate_literal(
    file: &str,
    name: &str,
    field: &str,
    selector: &str,
    value: &toml::Value,
) -> Result<(), DefinitionError> {
    let invalid = |reason: String| {
        fail(
            file,
            name,
            field,
            DefinitionErrorKind::InvalidSelector {
                selector: selector.to_owned(),
                reason,
            },
        )
    };
    match value {
        toml::Value::String(_) | toml::Value::Integer(_) | toml::Value::Boolean(_) => Ok(()),
        toml::Value::Float(value) if value.is_finite() => Ok(()),
        toml::Value::Float(_) => Err(invalid("literal must be finite".to_owned())),
        toml::Value::Datetime(_) | toml::Value::Array(_) | toml::Value::Table(_) => Err(invalid(
            "literal must be a string, integer, float, or boolean".to_owned(),
        )),
    }
}

#[allow(clippy::too_many_lines)]
fn validate_step(
    file: &str,
    name: &str,
    path: &str,
    step: &ChecklistStep,
    selectors: &BTreeMap<String, Selector>,
    schema: u32,
) -> Result<(), DefinitionError> {
    if step.id.trim().is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.id"),
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if step.title.trim().is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.title"),
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if step.instruction.trim().is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.instruction"),
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if step.next_action.trim().is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.next_action"),
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if step.source.trim().is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.source"),
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    let mut field_ids = HashSet::new();
    for (index, field) in step.fields.iter().enumerate() {
        let field_path = format!("{path}.fields[{index}]");
        validate_field(file, name, &field_path, field, selectors, schema)?;
        if !field_ids.insert(field.id.as_str()) {
            return Err(fail(
                file,
                name,
                format!("{field_path}.id"),
                DefinitionErrorKind::DuplicateFieldId {
                    step: step.id.clone(),
                    id: field.id.clone(),
                },
            ));
        }
    }

    for (index, observation) in step.observations.iter().enumerate() {
        let observation_path = format!("{path}.observations[{index}]");
        validate_selector_reference(
            file,
            name,
            &format!("{observation_path}.selector"),
            &observation.selector,
            selectors,
        )?;
        if let Some(expected_id) = &observation.expected_id {
            validate_literal(
                file,
                name,
                &format!("{observation_path}.expected_id"),
                &observation.selector,
                expected_id,
            )?;
        }
    }

    let mut screenshot_ids = HashSet::new();
    for (index, screenshot) in step.screenshots.iter().enumerate() {
        let screenshot_path = format!("{path}.screenshots[{index}]");
        if screenshot.id.trim().is_empty() {
            return Err(fail(
                file,
                name,
                format!("{screenshot_path}.id"),
                DefinitionErrorKind::EmptyProperty,
            ));
        }
        if screenshot.prompt.trim().is_empty() {
            return Err(fail(
                file,
                name,
                format!("{screenshot_path}.prompt"),
                DefinitionErrorKind::EmptyProperty,
            ));
        }
        validate_selector_reference(
            file,
            name,
            &format!("{screenshot_path}.association"),
            &screenshot.association,
            selectors,
        )?;
        if !screenshot_ids.insert(screenshot.id.as_str()) {
            return Err(fail(
                file,
                name,
                format!("{screenshot_path}.id"),
                DefinitionErrorKind::DuplicatePromptId {
                    step: step.id.clone(),
                    id: screenshot.id.clone(),
                },
            ));
        }
    }

    let mut cross_check_ids = HashSet::new();
    for (index, cross_check) in step.cross_checks.iter().enumerate() {
        let cross_check_path = format!("{path}.cross_checks[{index}]");
        validate_cross_check(file, name, &cross_check_path, step, cross_check, selectors)?;
        if !cross_check_ids.insert(cross_check.id.as_str()) {
            return Err(fail(
                file,
                name,
                format!("{cross_check_path}.id"),
                DefinitionErrorKind::DuplicatePromptId {
                    step: step.id.clone(),
                    id: cross_check.id.clone(),
                },
            ));
        }
    }

    Ok(())
}

#[allow(clippy::too_many_lines)]
fn validate_field(
    file: &str,
    name: &str,
    path: &str,
    field: &StepField,
    selectors: &BTreeMap<String, Selector>,
    schema: u32,
) -> Result<(), DefinitionError> {
    if field.id.trim().is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.id"),
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if field.label.trim().is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.label"),
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if schema == SCHEMA_VERSION_1 && field.source.requires_schema_2() {
        return Err(fail(
            file,
            name,
            format!("{path}.source"),
            DefinitionErrorKind::InvalidValue {
                reason: format!(
                    "field `{}` uses source `{}`, which requires schema 2",
                    field.id,
                    field.source.as_str()
                ),
            },
        ));
    }
    match &field.source {
        FieldSource::User => {
            if field.metadata_pointer.is_some()
                || field.selector.is_some()
                || field.value_pointer.is_some()
            {
                return Err(fail(
                    file,
                    name,
                    path,
                    DefinitionErrorKind::InvalidValue {
                        reason: "a user field cannot declare metadata_pointer, selector, or value_pointer"
                            .to_owned(),
                    },
                ));
            }
        }
        FieldSource::Metadata => {
            let pointer = field.metadata_pointer.as_deref().ok_or_else(|| {
                fail(
                    file,
                    name,
                    format!("{path}.metadata_pointer"),
                    DefinitionErrorKind::MissingProperty {
                        property: "metadata_pointer".to_owned(),
                    },
                )
            })?;
            validate_pointer(file, name, &format!("{path}.metadata_pointer"), pointer)?;
            if field.selector.is_some() || field.value_pointer.is_some() {
                return Err(fail(
                    file,
                    name,
                    path,
                    DefinitionErrorKind::InvalidValue {
                        reason: "a metadata field cannot declare selector or value_pointer"
                            .to_owned(),
                    },
                ));
            }
        }
        FieldSource::Log => {
            let selector = field.selector.as_deref().ok_or_else(|| {
                fail(
                    file,
                    name,
                    format!("{path}.selector"),
                    DefinitionErrorKind::MissingProperty {
                        property: "selector".to_owned(),
                    },
                )
            })?;
            validate_selector_reference(
                file,
                name,
                &format!("{path}.selector"),
                selector,
                selectors,
            )?;
            let pointer = field.value_pointer.as_deref().ok_or_else(|| {
                fail(
                    file,
                    name,
                    format!("{path}.value_pointer"),
                    DefinitionErrorKind::MissingProperty {
                        property: "value_pointer".to_owned(),
                    },
                )
            })?;
            validate_pointer(file, name, &format!("{path}.value_pointer"), pointer)?;
            if field.metadata_pointer.is_some() {
                return Err(fail(
                    file,
                    name,
                    path,
                    DefinitionErrorKind::InvalidValue {
                        reason: "a log field cannot declare metadata_pointer".to_owned(),
                    },
                ));
            }
        }
        FieldSource::Pipeline {
            pipeline_step,
            value_pointer,
        } => {
            if field.metadata_pointer.is_some()
                || field.selector.is_some()
                || field.value_pointer.is_some()
            {
                return Err(fail(
                    file,
                    name,
                    path,
                    DefinitionErrorKind::InvalidValue {
                        reason: "a pipeline field cannot declare metadata_pointer, selector, or a separate value_pointer"
                            .to_owned(),
                    },
                ));
            }
            if pipeline_step.trim().is_empty() {
                return Err(fail(
                    file,
                    name,
                    format!("{path}.pipeline_step"),
                    DefinitionErrorKind::EmptyProperty,
                ));
            }
            validate_pointer(file, name, &format!("{path}.value_pointer"), value_pointer)?;
        }
        FieldSource::Checker { value_pointer } => {
            if field.metadata_pointer.is_some()
                || field.selector.is_some()
                || field.value_pointer.is_some()
            {
                return Err(fail(
                    file,
                    name,
                    path,
                    DefinitionErrorKind::InvalidValue {
                        reason: "a checker field cannot declare metadata_pointer, selector, or a separate value_pointer"
                            .to_owned(),
                    },
                ));
            }
            validate_pointer(file, name, &format!("{path}.value_pointer"), value_pointer)?;
        }
    }

    if field.field_type == FieldType::Enum && field.allowed.is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.allowed"),
            DefinitionErrorKind::InvalidValue {
                reason: "an enum field requires at least one allowed value".to_owned(),
            },
        ));
    }
    let mut allowed = HashSet::new();
    for (index, value) in field.allowed.iter().enumerate() {
        let field_path = format!("{path}.allowed[{index}]");
        if !allowed.insert(value.as_str()) {
            return Err(fail(
                file,
                name,
                field_path,
                DefinitionErrorKind::InvalidValue {
                    reason: format!("duplicate allowed value `{value}`"),
                },
            ));
        }
    }

    if field.min.is_some() && !field.field_type.is_numeric() {
        return Err(fail(
            file,
            name,
            format!("{path}.min"),
            DefinitionErrorKind::InvalidValue {
                reason: "only integer and number fields may declare min".to_owned(),
            },
        ));
    }
    if field.max.is_some() && !field.field_type.is_numeric() {
        return Err(fail(
            file,
            name,
            format!("{path}.max"),
            DefinitionErrorKind::InvalidValue {
                reason: "only integer and number fields may declare max".to_owned(),
            },
        ));
    }
    if let Some(min) = field.min
        && !min.is_finite()
    {
        return Err(fail(
            file,
            name,
            format!("{path}.min"),
            DefinitionErrorKind::InvalidBounds {
                reason: "min must be finite".to_owned(),
            },
        ));
    }
    if let Some(max) = field.max
        && !max.is_finite()
    {
        return Err(fail(
            file,
            name,
            format!("{path}.max"),
            DefinitionErrorKind::InvalidBounds {
                reason: "max must be finite".to_owned(),
            },
        ));
    }
    if let (Some(min), Some(max)) = (field.min, field.max)
        && min > max
    {
        return Err(fail(
            file,
            name,
            format!("{path}.min"),
            DefinitionErrorKind::InvalidBounds {
                reason: format!("min {min} is greater than max {max}"),
            },
        ));
    }

    Ok(())
}

fn validate_cross_check(
    file: &str,
    name: &str,
    path: &str,
    step: &ChecklistStep,
    cross_check: &CrossCheckPrompt,
    selectors: &BTreeMap<String, Selector>,
) -> Result<(), DefinitionError> {
    if cross_check.id.trim().is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.id"),
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if cross_check.ui_prompt.trim().is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.ui_prompt"),
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    if cross_check.probe_prompt.trim().is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.probe_prompt"),
            DefinitionErrorKind::EmptyProperty,
        ));
    }
    validate_selector_reference(
        file,
        name,
        &format!("{path}.selector"),
        &cross_check.selector,
        selectors,
    )?;
    validate_pointer(
        file,
        name,
        &format!("{path}.value_pointer"),
        &cross_check.value_pointer,
    )?;

    if cross_check.outcomes.is_empty() {
        return Err(fail(
            file,
            name,
            format!("{path}.outcomes"),
            DefinitionErrorKind::InvalidValue {
                reason: "a `Cross_Check` requires comparison outcomes".to_owned(),
            },
        ));
    }
    let mut outcomes = BTreeSet::new();
    for (index, outcome) in cross_check.outcomes.iter().enumerate() {
        let field = format!("{path}.outcomes[{index}]");
        if !CROSS_CHECK_OUTCOMES.contains(&outcome.as_str()) {
            return Err(fail(
                file,
                name,
                field,
                DefinitionErrorKind::InvalidValue {
                    reason: format!("unsupported `Cross_Check` outcome `{outcome}`"),
                },
            ));
        }
        if !outcomes.insert(outcome.as_str()) {
            return Err(fail(
                file,
                name,
                field,
                DefinitionErrorKind::InvalidValue {
                    reason: format!("duplicate `Cross_Check` outcome `{outcome}`"),
                },
            ));
        }
    }
    if outcomes.len() != CROSS_CHECK_OUTCOMES.len() {
        return Err(fail(
            file,
            name,
            format!("{path}.outcomes"),
            DefinitionErrorKind::InvalidValue {
                reason: format!(
                    "step `{}` must offer all of {}",
                    step.id,
                    CROSS_CHECK_OUTCOMES.join(", ")
                ),
            },
        ));
    }
    Ok(())
}

fn validate_selector_reference(
    file: &str,
    name: &str,
    field: &str,
    selector: &str,
    selectors: &BTreeMap<String, Selector>,
) -> Result<(), DefinitionError> {
    if selector.is_empty() {
        return Err(fail(file, name, field, DefinitionErrorKind::EmptyProperty));
    }
    if !selectors.contains_key(selector) {
        return Err(fail(
            file,
            name,
            field,
            DefinitionErrorKind::UnknownSelector {
                selector: selector.to_owned(),
            },
        ));
    }
    Ok(())
}

fn validate_pointer(
    file: &str,
    name: &str,
    field: &str,
    pointer: &str,
) -> Result<(), DefinitionError> {
    if pointer.is_empty() {
        return Ok(());
    }
    if !pointer.starts_with('/') {
        return Err(fail(
            file,
            name,
            field,
            DefinitionErrorKind::InvalidPointer {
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
                    return Err(fail(
                        file,
                        name,
                        field,
                        DefinitionErrorKind::InvalidPointer {
                            pointer: pointer.to_owned(),
                            reason: "`~` must be escaped as `~0` or `~1`".to_owned(),
                        },
                    ));
                }
            },
            character if character <= '\u{1f}' || character == '\u{7f}' => {
                return Err(fail(
                    file,
                    name,
                    field,
                    DefinitionErrorKind::InvalidPointer {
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

fn toml_error(
    file: &str,
    source: &str,
    name: Option<&str>,
    error: &toml::de::Error,
) -> DefinitionError {
    let field = error_field(source, error);
    DefinitionError::new(
        file,
        name.unwrap_or("<unknown>"),
        field,
        DefinitionErrorKind::Toml {
            message: error.message().to_owned(),
        },
    )
}

fn error_field(source: &str, error: &toml::de::Error) -> String {
    let missing = extract_delimited(error.message(), "missing field `", '`');
    let offset = error.span().map_or(source.len(), |span| span.start);
    let (context, key) = context_at(source, offset);

    match missing {
        Some(property) => join_field(&context, &property),
        None => match key {
            Some(key) => join_field(&context, &key),
            None => context,
        },
    }
}

fn extract_delimited(message: &str, prefix: &str, terminator: char) -> Option<String> {
    let start = message.find(prefix)? + prefix.len();
    let rest = &message[start..];
    let end = rest.find(terminator)?;
    Some(rest[..end].to_owned())
}

fn join_field(context: &str, field: &str) -> String {
    if context.is_empty() {
        field.to_owned()
    } else if field.is_empty() {
        context.to_owned()
    } else {
        format!("{context}.{field}")
    }
}

/// Returns the table context at `offset` and the key on the offset's line.
fn context_at(source: &str, offset: usize) -> (String, Option<String>) {
    let mut arrays: BTreeMap<String, usize> = BTreeMap::new();
    let mut stack: Vec<(String, usize)> = Vec::new();
    let mut context = String::new();
    let mut key = None;
    let mut line_start = 0;

    for line in source.split_inclusive('\n') {
        let line_end = line_start + line.len();
        if line_start > offset {
            break;
        }
        let trimmed = line.trim();
        if trimmed.starts_with("[[") && trimmed.ends_with("]]") {
            let name = trimmed
                .trim_start_matches("[[")
                .trim_end_matches("]]")
                .trim();
            let index = *arrays.entry(name.to_owned()).or_insert(0);
            arrays.insert(name.to_owned(), index + 1);
            pop_to_parent(&mut stack, name);
            stack.push((name.to_owned(), index));
            context = stack_context(&stack);
            key = None;
        } else if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let name = trimmed.trim_start_matches('[').trim_end_matches(']').trim();
            stack.clear();
            name.clone_into(&mut context);
            key = None;
        } else if offset < line_end
            && let Some((candidate, _)) = trimmed.split_once('=')
        {
            key = Some(candidate.trim().to_owned());
        }
        line_start = line_end;
    }

    (context, key)
}

fn pop_to_parent(stack: &mut Vec<(String, usize)>, name: &str) {
    while let Some((parent, _)) = stack.last() {
        if name == parent || name.starts_with(&format!("{parent}.")) {
            break;
        }
        stack.pop();
    }
    if let Some((parent, _)) = stack.last()
        && name == parent
    {
        stack.pop();
    }
}

fn stack_context(stack: &[(String, usize)]) -> String {
    let mut out = String::new();
    for (name, index) in stack {
        if !out.is_empty() {
            out.push('.');
        }
        out.push_str(name);
        out.push('[');
        out.push_str(&index.to_string());
        out.push(']');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"
schema = 1
name = "test_probe"
version = 1
title = "Test Probe"
probes = ["test_probe"]
source = "docs/testing/probe-sessions.md#test-probe"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.snapshot]
label = "F6 snapshot"
kind = "observation"
probe = "test_probe"
group = "none"
id_pointer = "/data/snapshot"
context_pointers = ["/data/snapshot"]

[[selectors.snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[[steps]]
id = "step-one"
order = 10
phase = "procedure"
title = "Do the thing"
instruction = "Press F8 and then F6 in game."
next_action = "Annotate the marker and snapshot."
expected = ["A marker", "One snapshot"]
required_markers = 1
source = "docs/testing/probe-sessions.md#test-probe"
allow_not_covered = true

[[steps.observations]]
selector = "snapshot"
min_count = 1

[[steps.fields]]
id = "ui.value"
label = "UI value"
type = "string"
required = true
source = "user"
help = "Read this from the game UI."

[[steps.screenshots]]
id = "shot"
prompt = "Capture the grid."
association = "snapshot"
required = false

[[steps.cross_checks]]
id = "check"
ui_prompt = "Read the UI capacity."
probe_prompt = "Inspect the snapshot capacity."
selector = "snapshot"
value_pointer = "/data/capacity"
required_reference = true
outcomes = ["match", "mismatch", "unresolved", "not-observed"]
"#;

    fn parse(text: &str) -> Result<ChecklistDefinition, DefinitionError> {
        parse_definition("test.toml", text)
    }

    fn parse_ok(text: &str) -> ChecklistDefinition {
        parse(text).expect("definition should be valid")
    }

    #[test]
    fn parses_the_design_shape() {
        let definition = parse_ok(EXAMPLE);
        assert_eq!(definition.schema, 1);
        assert_eq!(definition.name, "test_probe");
        assert_eq!(definition.version, 1);
        assert_eq!(definition.probes, ["test_probe"]);
        assert_eq!(definition.selectors.len(), 2);
        assert_eq!(definition.steps.len(), 1);

        let step = &definition.steps[0];
        assert_eq!(step.phase, Phase::Procedure);
        assert_eq!(step.required_markers, 1);
        assert!(step.allow_not_covered);
        assert_eq!(step.observations[0].selector, "snapshot");
        assert_eq!(step.fields[0].field_type, FieldType::String);
        assert_eq!(step.fields[0].source, FieldSource::User);
        assert_eq!(step.screenshots[0].association, "snapshot");
        assert_eq!(step.cross_checks[0].outcomes.len(), 4);

        let policy = step.evidence_policy();
        assert_eq!(policy.required_markers, 1);
        assert_eq!(policy.required_fields, ["ui.value"]);
        assert_eq!(policy.required_screenshots, Vec::<String>::new());
        assert_eq!(policy.required_cross_checks, ["check"]);
        assert!(policy.allow_not_covered);
    }

    #[test]
    fn round_trips_through_toml() {
        let definition = parse_ok(EXAMPLE);
        let rendered = to_toml_definition(&definition).expect("serialize");
        let reparsed = parse_ok(&rendered);
        assert_eq!(reparsed, definition);
    }

    #[test]
    fn definition_id_hashes_exact_bytes() {
        let definition = parse_ok(EXAMPLE);
        let id = DefinitionId::from_definition(&definition, EXAMPLE);
        assert_eq!(id.name, "test_probe");
        assert_eq!(id.version, 1);
        assert_eq!(id.schema, 1);
        assert_eq!(id.sha256.len(), 64);
        assert_eq!(id, definition.id(EXAMPLE));
        assert!(id.matches(&definition.id(EXAMPLE)));

        let changed = EXAMPLE.replace("Test Probe", "Test Probe 2");
        assert_ne!(id.sha256, definition.id(&changed).sha256);
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn rejects_unsupported_schema() {
        let text = EXAMPLE.replace("schema = 1", "schema = 3");
        let error = parse(&text).expect_err("schema 3 must be rejected");
        assert_eq!(error.file, "test.toml");
        assert_eq!(error.name, "test_probe");
        assert_eq!(error.field, "schema");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::UnsupportedSchema { found: 3 }
        ));
    }

    #[test]
    fn accepts_schema_2_derived_sources_and_round_trips_the_flat_toml_shape() {
        let text = EXAMPLE.replace("schema = 1", "schema = 2");
        let text = format!(
            r#"{text}
[[steps.fields]]
id = "checks.dev-check"
label = "./dev check result"
type = "enum"
required = true
source = "pipeline"
pipeline_step = "check"
value_pointer = "/outcome"
allowed = ["passed", "failed"]
help = "Filled from the recorded ./dev check attempt; not user-entered."

[[steps.fields]]
id = "probe-check.valid"
label = "probe-check valid"
type = "boolean"
required = true
source = "checker"
value_pointer = "/report/valid"
help = "Filled from the recorded probe-check result; not user-entered."
"#
        );

        let definition = parse_ok(&text);
        assert_eq!(definition.schema, SCHEMA_VERSION_2);
        let fields = &definition.steps[0].fields;
        assert_eq!(fields.len(), 3);

        let pipeline = &fields[1];
        assert_eq!(
            pipeline.source,
            FieldSource::Pipeline {
                pipeline_step: "check".to_owned(),
                value_pointer: "/outcome".to_owned(),
            }
        );
        assert!(pipeline.source.is_derived());
        assert!(!pipeline.source.is_user_editable());
        assert!(pipeline.source.requires_schema_2());
        assert_eq!(pipeline.metadata_pointer, None);
        assert_eq!(pipeline.selector, None);
        assert_eq!(pipeline.value_pointer, None);

        let checker = &fields[2];
        assert_eq!(
            checker.source,
            FieldSource::Checker {
                value_pointer: "/report/valid".to_owned(),
            }
        );
        assert!(checker.source.is_derived());
        assert!(!checker.source.is_user_editable());
        assert_eq!(checker.value_pointer, None);

        let rendered = to_toml_definition(&definition).expect("serialize schema 2");
        assert!(rendered.contains("source = \"pipeline\""));
        assert!(rendered.contains("pipeline_step = \"check\""));
        assert!(rendered.contains("source = \"checker\""));
        assert_eq!(parse_ok(&rendered), definition);
    }

    #[test]
    fn rejects_pipeline_and_checker_sources_under_schema_1() {
        let cases = [
            (
                "checks.dev-check",
                r#"[[steps.fields]]
id = "checks.dev-check"
label = "./dev check result"
type = "string"
required = true
source = "pipeline"
pipeline_step = "check"
value_pointer = "/outcome"
help = "Derived."
"#,
            ),
            (
                "probe-check.valid",
                r#"[[steps.fields]]
id = "probe-check.valid"
label = "probe-check valid"
type = "boolean"
required = true
source = "checker"
value_pointer = "/report/valid"
help = "Derived."
"#,
            ),
        ];

        for (field_id, field) in cases {
            let text = format!("{EXAMPLE}\n{field}");
            let error = parse(&text).expect_err("schema 1 must reject derived sources");
            assert_eq!(error.field, "steps[0].fields[1].source");
            assert!(matches!(
                error.kind,
                DefinitionErrorKind::InvalidValue { .. }
            ));
            assert!(
                error.to_string().contains(field_id),
                "error must name the field: {error}"
            );
        }

        // The source rejection wins over the pointer requirements so a
        // schema-1 definition can never smuggle in a derived source.
        let text = format!(
            "{EXAMPLE}\n[[steps.fields]]\nid = \"derived\"\nlabel = \"Derived\"\ntype = \"string\"\nrequired = true\nsource = \"pipeline\"\nhelp = \"Derived.\"\n"
        );
        let error = parse(&text).expect_err("schema 1 must reject the source first");
        assert_eq!(error.field, "steps[0].fields[1].source");
    }

    #[test]
    fn rejects_schema_2_derived_sources_with_missing_or_invalid_pointers() {
        let base = EXAMPLE.replace("schema = 1", "schema = 2");

        let missing_pipeline = format!(
            "{base}\n[[steps.fields]]\nid = \"pipeline.missing\"\nlabel = \"Pipeline\"\ntype = \"string\"\nrequired = true\nsource = \"pipeline\"\npipeline_step = \"check\"\nhelp = \"Derived.\"\n"
        );
        let error = parse(&missing_pipeline).expect_err("missing pipeline value_pointer");
        assert_eq!(error.field, "steps[0].fields[1].value_pointer");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::MissingProperty { .. }
        ));

        let missing_step = format!(
            "{base}\n[[steps.fields]]\nid = \"pipeline.step\"\nlabel = \"Pipeline\"\ntype = \"string\"\nrequired = true\nsource = \"pipeline\"\nvalue_pointer = \"/outcome\"\nhelp = \"Derived.\"\n"
        );
        let error = parse(&missing_step).expect_err("missing pipeline_step");
        assert_eq!(error.field, "steps[0].fields[1].pipeline_step");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::MissingProperty { .. }
        ));

        let missing_checker = format!(
            "{base}\n[[steps.fields]]\nid = \"checker.missing\"\nlabel = \"Checker\"\ntype = \"boolean\"\nrequired = true\nsource = \"checker\"\nhelp = \"Derived.\"\n"
        );
        let error = parse(&missing_checker).expect_err("missing checker value_pointer");
        assert_eq!(error.field, "steps[0].fields[1].value_pointer");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::MissingProperty { .. }
        ));

        let invalid_pointer = format!(
            "{base}\n[[steps.fields]]\nid = \"checker.pointer\"\nlabel = \"Checker\"\ntype = \"boolean\"\nrequired = true\nsource = \"checker\"\nvalue_pointer = \"valid\"\nhelp = \"Derived.\"\n"
        );
        let error = parse(&invalid_pointer).expect_err("invalid checker pointer");
        assert_eq!(error.field, "steps[0].fields[1].value_pointer");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::InvalidPointer { .. }
        ));
    }

    #[test]
    fn rejects_duplicate_step_ids_and_orders() {
        let duplicate_id = format!(
            "{EXAMPLE}\n[[steps]]\nid = \"step-one\"\norder = 20\nphase = \"procedure\"\ntitle = \"T\"\ninstruction = \"I\"\nnext_action = \"N\"\nsource = \"s\"\n"
        );
        let error = parse(&duplicate_id).expect_err("duplicate step id");
        assert_eq!(error.field, "steps[1].id");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::DuplicateStepId { .. }
        ));

        let duplicate_order = format!(
            "{EXAMPLE}\n[[steps]]\nid = \"step-two\"\norder = 10\nphase = \"procedure\"\ntitle = \"T\"\ninstruction = \"I\"\nnext_action = \"N\"\nsource = \"s\"\n"
        );
        let error = parse(&duplicate_order).expect_err("duplicate step order");
        assert_eq!(error.field, "steps[1].order");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::DuplicateStepOrder { order: 10 }
        ));
    }

    #[test]
    fn rejects_out_of_order_steps() {
        let text = EXAMPLE.replace("order = 10", "order = 20");
        let text = format!(
            "{text}\n[[steps]]\nid = \"step-two\"\norder = 10\nphase = \"procedure\"\ntitle = \"T\"\ninstruction = \"I\"\nnext_action = \"N\"\nsource = \"s\"\n"
        );
        let error = parse(&text).expect_err("descending step order");
        assert_eq!(error.field, "steps[1].order");
    }

    #[test]
    fn rejects_duplicate_field_ids() {
        let text = format!(
            "{EXAMPLE}\n[[steps.fields]]\nid = \"ui.value\"\nlabel = \"Other\"\ntype = \"string\"\nrequired = false\nsource = \"user\"\nhelp = \"h\"\n"
        );
        let error = parse(&text).expect_err("duplicate field id");
        assert_eq!(error.field, "steps[0].fields[1].id");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::DuplicateFieldId { .. }
        ));
    }

    #[test]
    fn rejects_unknown_selector_references() {
        let text = EXAMPLE.replace("selector = \"snapshot\"", "selector = \"missing\"");
        let error = parse(&text).expect_err("unknown selector");
        assert!(error.field.starts_with("steps[0]."));
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::UnknownSelector { .. }
        ));
    }

    #[test]
    fn rejects_invalid_phase_and_field_type_and_source() {
        let text = EXAMPLE.replace("phase = \"procedure\"", "phase = \"bogus\"");
        let error = parse(&text).expect_err("invalid phase");
        assert_eq!(error.name, "test_probe");
        assert!(error.field.contains("phase"));

        let text = EXAMPLE.replace("type = \"string\"", "type = \"blob\"");
        let error = parse(&text).expect_err("invalid field type");
        assert!(error.field.contains("type"));

        let text = EXAMPLE.replace("source = \"user\"", "source = \"probe\"");
        let error = parse(&text).expect_err("invalid field source");
        assert!(error.field.contains("source"));
    }

    #[test]
    fn rejects_missing_required_step_property() {
        let text = EXAMPLE.replace("title = \"Do the thing\"\n", "");
        let error = parse(&text).expect_err("missing title");
        assert_eq!(error.name, "test_probe");
        assert_eq!(error.field, "steps[0].title");
    }

    #[test]
    fn rejects_invalid_bounds_and_enum_without_allowed_values() {
        let text = EXAMPLE.replace("type = \"string\"", "type = \"integer\"\nmin = 5\nmax = 1");
        let error = parse(&text).expect_err("min greater than max");
        assert_eq!(error.field, "steps[0].fields[0].min");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::InvalidBounds { .. }
        ));

        let text = EXAMPLE.replace("type = \"string\"", "type = \"enum\"");
        let error = parse(&text).expect_err("enum without allowed");
        assert!(error.field.ends_with(".allowed"));
    }

    #[test]
    fn rejects_bad_selector_pointers_and_match_rules() {
        let text = EXAMPLE.replace("pointer = \"/data/record\"", "pointer = \"data/record\"");
        let error = parse(&text).expect_err("invalid pointer");
        assert!(error.field.contains("pointer"));

        let text = EXAMPLE.replace(
            "equals = \"snapshot-complete\"",
            "equals = \"snapshot-complete\"\nexists = true",
        );
        let error = parse(&text).expect_err("equals plus exists");
        assert!(error.field.contains("matches"));

        let text = format!(
            "{EXAMPLE}\n[[selectors.snapshot.matches]]\npointer = \"/data/record\"\nexists = true\n"
        );
        let error = parse(&text).expect_err("duplicate match pointer");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::InvalidSelector { .. }
        ));
    }

    #[test]
    fn rejects_source_mismatches() {
        let text = EXAMPLE.replace(
            "source = \"user\"",
            "source = \"metadata\"\nmetadata_pointer = \"/game_build\"",
        );
        let text = text.replace(
            "metadata_pointer = \"/game_build\"",
            "metadata_pointer = \"/game_build\"\nselector = \"snapshot\"",
        );
        let error = parse(&text).expect_err("metadata field with selector");
        assert!(error.field.starts_with("steps[0].fields[0]"));

        let text = EXAMPLE.replace("source = \"user\"", "source = \"log\"");
        let error = parse(&text).expect_err("log field without selector");
        assert!(error.field.ends_with(".selector"));
    }

    #[test]
    fn rejects_bad_pointer_escapes() {
        let text = EXAMPLE.replace("id_pointer = \"/data/number\"", "id_pointer = \"/data/~2\"");
        let error = parse(&text).expect_err("bad escape");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::InvalidPointer { .. }
        ));
    }

    /// The concrete schema-1 shape shown in the design, with required
    /// properties elided by the design and the truncated final persistence
    /// step completed so the example is loadable.
    const DESIGN_EXAMPLE: &str = r#"
schema = 1
name = "inventory_layout"
version = 1
title = "Inventory layout"
probes = ["inventory_layout"]
source = "docs/testing/probe-sessions.md#1-inventory_layout"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.inventory_snapshot]
label = "F6 inventory snapshot"
kind = "observation"
probe = "inventory_layout"
group = "none"
id_pointer = "/data/snapshot"
context_pointers = ["/data/snapshot"]

[[selectors.inventory_snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[[steps]]
id = "preflight-test-save"
order = 10
phase = "preflight"
title = "Identify the Test_Save and verified backup"
instruction = "Follow test-save.md. Record the account folder, slot marker, file pairs, and verified backup."
next_action = "Record the test-save mapping and backup directory, or stop."
expected = ["A dedicated Test_Save marker", "A verified pre-session backup"]
required_markers = 0
source = "docs/testing/probe-sessions.md#common-pre-flight"

[[steps.fields]]
id = "test-save.account"
label = "Test_Save account folder"
type = "string"
required = true
source = "user"
help = "The st_* folder; this is user-observed, not read from the saves."

[[steps.fields]]
id = "session.game-build"
label = "Game_Build"
type = "string"
required = true
source = "metadata"
metadata_pointer = "/game_build"
help = "Read Game_Build from the session metadata."

[[steps]]
id = "stable-world-baseline"
order = 40
phase = "procedure"
title = "Capture the stable-world baseline"
instruction = "Press F8 in game, load only the recorded Test_Save, wait for stability, press F8 and then F6 in game. Alt+Tab to the Companion to annotate."
next_action = "Confirm the marker and F6 snapshot references, then enter the visible UI values."
expected = ["A new marker after the loaded world is stable", "One F6 snapshot with a snapshot number"]
required_markers = 1
source = "docs/testing/probe-sessions.md#1-inventory_layout"
allow_not_covered = true

[[steps.observations]]
selector = "inventory_snapshot"
min_count = 1

[[steps.fields]]
id = "exosuit.columns"
label = "Visible exosuit columns"
type = "integer"
unit = "slots"
required = true
source = "user"
min = 1
max = 20
help = "Read the visible column count from the game UI."

[[steps.screenshots]]
id = "stable-world-grid"
prompt = "Capture the stable-world exosuit grid with the game's screenshot or clipboard mechanism."
association = "inventory_snapshot"
required = false

[[steps.cross_checks]]
id = "stable-world-capacity"
ui_prompt = "Read the exosuit capacity shown by the game UI."
probe_prompt = "Inspect the F6 store capacity value for the same marker interval."
selector = "inventory_snapshot"
value_pointer = "/data/capacity"
required_reference = true
outcomes = ["match", "mismatch", "unresolved", "not-observed"]

[[steps]]
id = "persistence-save"
order = 900
phase = "persistence-save"
title = "Save and exit"
instruction = "Save the Test_Save, wait for the save to finish, and exit cleanly."
next_action = "Continue to the reload step only after the save is complete."
expected = ["A clean save and exit"]
source = "docs/testing/probe-sessions.md#common-final-persistence"
"#;

    #[test]
    fn parses_the_design_example_toml_shape() {
        let definition = parse_ok(DESIGN_EXAMPLE);

        assert_eq!(definition.schema, SCHEMA_VERSION_1);
        assert_eq!(definition.name, "inventory_layout");
        assert_eq!(definition.version, 1);
        assert_eq!(definition.title, "Inventory layout");
        assert_eq!(definition.probes, ["inventory_layout"]);
        assert_eq!(
            definition.source,
            "docs/testing/probe-sessions.md#1-inventory_layout"
        );

        let marker = &definition.selectors["marker"];
        assert_eq!(marker.kind, "marker");
        assert_eq!(marker.group, SelectorGroup::None);
        assert_eq!(marker.id_pointer.as_deref(), Some("/data/number"));

        let snapshot = &definition.selectors["inventory_snapshot"];
        assert_eq!(snapshot.label, "F6 inventory snapshot");
        assert_eq!(snapshot.probe.as_deref(), Some("inventory_layout"));
        assert_eq!(snapshot.group, SelectorGroup::None);
        assert_eq!(snapshot.id_pointer.as_deref(), Some("/data/snapshot"));
        assert_eq!(snapshot.context_pointers, ["/data/snapshot"]);
        assert_eq!(snapshot.matches.len(), 1);
        assert_eq!(snapshot.matches[0].pointer, "/data/record");
        assert_eq!(
            snapshot.matches[0].equals,
            Some(toml::Value::String("snapshot-complete".to_owned()))
        );
        assert_eq!(snapshot.matches[0].exists, None);

        assert_eq!(definition.steps.len(), 3);
        let preflight = &definition.steps[0];
        assert_eq!(preflight.id, "preflight-test-save");
        assert_eq!(preflight.order, 10);
        assert_eq!(preflight.phase, Phase::Preflight);
        assert_eq!(preflight.required_markers, 0);
        assert_eq!(preflight.fields.len(), 2);
        assert_eq!(preflight.fields[0].id, "test-save.account");
        assert_eq!(preflight.fields[0].source, FieldSource::User);
        assert_eq!(preflight.fields[1].id, "session.game-build");
        assert_eq!(preflight.fields[1].source, FieldSource::Metadata);
        assert_eq!(
            preflight.fields[1].metadata_pointer.as_deref(),
            Some("/game_build")
        );
        assert_eq!(
            preflight.evidence_policy().required_fields,
            ["test-save.account", "session.game-build"]
        );

        let baseline = &definition.steps[1];
        assert_eq!(baseline.id, "stable-world-baseline");
        assert_eq!(baseline.order, 40);
        assert_eq!(baseline.phase, Phase::Procedure);
        assert_eq!(baseline.required_markers, 1);
        assert!(baseline.allow_not_covered);
        assert_eq!(baseline.observations[0].selector, "inventory_snapshot");
        assert_eq!(baseline.observations[0].min_count, 1);
        assert_eq!(baseline.fields[0].id, "exosuit.columns");
        assert_eq!(baseline.fields[0].field_type, FieldType::Integer);
        assert_eq!(baseline.fields[0].unit.as_deref(), Some("slots"));
        assert_eq!(baseline.fields[0].min, Some(1.0));
        assert_eq!(baseline.fields[0].max, Some(20.0));
        assert_eq!(baseline.screenshots[0].association, "inventory_snapshot");
        assert!(!baseline.screenshots[0].required);
        assert_eq!(baseline.cross_checks[0].id, "stable-world-capacity");
        assert_eq!(
            baseline.cross_checks[0].outcomes,
            CROSS_CHECK_OUTCOMES
                .iter()
                .map(|outcome| (*outcome).to_owned())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            baseline.evidence_policy().required_cross_checks,
            ["stable-world-capacity"]
        );

        assert_eq!(definition.steps[2].phase, Phase::PersistenceSave);
        assert_eq!(definition.steps[2].order, 900);
        assert_eq!(
            parse_ok(&to_toml_definition(&definition).expect("design example serializes")),
            definition
        );
    }

    fn all_field_types_definition() -> ChecklistDefinition {
        let text = format!(
            r#"{EXAMPLE}

[[steps.fields]]
id = "notes"
label = "Notes"
type = "text"
required = false
source = "user"
help = "Additional user observations."

[[steps.fields]]
id = "stack.count"
label = "Observed stack count"
type = "integer"
unit = "items"
required = true
source = "user"
help = "Enter the count shown by the game."
min = 0
max = 120

[[steps.fields]]
id = "capacity.ratio"
label = "Probe capacity ratio"
type = "number"
required = true
source = "log"
help = "Read the ratio from the selected observation."
selector = "snapshot"
value_pointer = "/data/ratio"

[[steps.fields]]
id = "build.mismatch"
label = "Build_Mismatch"
type = "boolean"
required = true
source = "metadata"
help = "Read from the session metadata."
metadata_pointer = "/build_mismatch"

[[steps.fields]]
id = "size.class"
label = "Size class"
type = "enum"
required = false
source = "user"
help = "Choose the observed size class."
allowed = ["small", "large"]

[[steps.fields]]
id = "observed.at"
label = "Observation timestamp"
type = "timestamp"
required = true
source = "log"
help = "Read the timestamp from the selected observation."
selector = "snapshot"
value_pointer = "/data/timestamp"
"#
        );
        parse_ok(&text)
    }

    #[test]
    fn parses_all_field_types_and_user_metadata_and_log_sources() {
        let definition = all_field_types_definition();
        let fields = &definition.steps[0].fields;

        assert_eq!(fields.len(), 7);
        assert_eq!(
            fields
                .iter()
                .map(|field| field.field_type)
                .collect::<Vec<_>>(),
            [
                FieldType::String,
                FieldType::Text,
                FieldType::Integer,
                FieldType::Number,
                FieldType::Boolean,
                FieldType::Enum,
                FieldType::Timestamp,
            ]
        );
        assert_eq!(
            fields
                .iter()
                .map(|field| field.source.clone())
                .collect::<Vec<_>>(),
            [
                FieldSource::User,
                FieldSource::User,
                FieldSource::User,
                FieldSource::Log,
                FieldSource::Metadata,
                FieldSource::User,
                FieldSource::Log,
            ]
        );

        assert_eq!(fields[0].field_type, FieldType::String);
        assert_eq!(fields[0].source, FieldSource::User);
        assert_eq!(fields[1].field_type, FieldType::Text);
        assert!(!fields[1].required);
        assert_eq!(fields[2].unit.as_deref(), Some("items"));
        assert_eq!(fields[2].min, Some(0.0));
        assert_eq!(fields[2].max, Some(120.0));
        assert_eq!(fields[3].selector.as_deref(), Some("snapshot"));
        assert_eq!(fields[3].value_pointer.as_deref(), Some("/data/ratio"));
        assert_eq!(fields[3].metadata_pointer, None);
        assert_eq!(
            fields[4].metadata_pointer.as_deref(),
            Some("/build_mismatch")
        );
        assert_eq!(fields[4].selector, None);
        assert_eq!(fields[5].allowed, ["small", "large"]);
        assert_eq!(fields[6].selector.as_deref(), Some("snapshot"));
        assert_eq!(fields[6].value_pointer.as_deref(), Some("/data/timestamp"));

        assert_eq!(
            definition.steps[0].evidence_policy().required_fields,
            [
                "ui.value",
                "stack.count",
                "capacity.ratio",
                "build.mismatch",
                "observed.at"
            ]
        );
    }

    fn assert_invalid_pointer(definition: &ChecklistDefinition, expected_field: &str) {
        let error = validate_definition(definition, "test.toml").expect_err("invalid pointer");
        assert_eq!(error.field, expected_field);
        assert!(
            matches!(&error.kind, DefinitionErrorKind::InvalidPointer { .. }),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn rejects_invalid_rfc6901_pointers_in_every_pointer_property() {
        let base = all_field_types_definition();

        let mut id_pointer = base.clone();
        id_pointer
            .selectors
            .get_mut("snapshot")
            .expect("snapshot selector")
            .id_pointer = Some("data/snapshot".to_owned());
        assert_invalid_pointer(&id_pointer, "selectors.snapshot.id_pointer");

        let mut context_pointer = base.clone();
        context_pointer
            .selectors
            .get_mut("snapshot")
            .expect("snapshot selector")
            .context_pointers[0] = "/data/~2".to_owned();
        assert_invalid_pointer(&context_pointer, "selectors.snapshot.context_pointers[0]");

        let mut group_pointer = base.clone();
        let selector = group_pointer
            .selectors
            .get_mut("snapshot")
            .expect("snapshot selector");
        selector.group = SelectorGroup::Field;
        selector.group_pointer = Some("data/window".to_owned());
        assert_invalid_pointer(&group_pointer, "selectors.snapshot.group_pointer");

        let mut match_pointer = base.clone();
        match_pointer
            .selectors
            .get_mut("snapshot")
            .expect("snapshot selector")
            .matches[0]
            .pointer = "data/record".to_owned();
        assert_invalid_pointer(&match_pointer, "selectors.snapshot.matches[0].pointer");

        let mut metadata_pointer = base.clone();
        metadata_pointer.steps[0].fields[4].metadata_pointer = Some("build_mismatch".to_owned());
        assert_invalid_pointer(&metadata_pointer, "steps[0].fields[4].metadata_pointer");

        let mut value_pointer = base.clone();
        value_pointer.steps[0].fields[3].value_pointer = Some("data/ratio".to_owned());
        assert_invalid_pointer(&value_pointer, "steps[0].fields[3].value_pointer");

        let mut cross_check_pointer = base;
        cross_check_pointer.steps[0].cross_checks[0].value_pointer = "data/capacity".to_owned();
        assert_invalid_pointer(
            &cross_check_pointer,
            "steps[0].cross_checks[0].value_pointer",
        );
    }

    #[test]
    fn every_selector_reference_is_resolved_against_the_definition() {
        let base = all_field_types_definition();

        let mut observation = base.clone();
        observation.steps[0].observations[0].selector = "missing".to_owned();
        let error =
            validate_definition(&observation, "test.toml").expect_err("unknown observation");
        assert_eq!(error.field, "steps[0].observations[0].selector");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::UnknownSelector { ref selector } if selector == "missing"
        ));

        let mut screenshot = base.clone();
        screenshot.steps[0].screenshots[0].association = "missing".to_owned();
        let error = validate_definition(&screenshot, "test.toml").expect_err("unknown association");
        assert_eq!(error.field, "steps[0].screenshots[0].association");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::UnknownSelector { ref selector } if selector == "missing"
        ));

        let mut cross_check = base.clone();
        cross_check.steps[0].cross_checks[0].selector = "missing".to_owned();
        let error =
            validate_definition(&cross_check, "test.toml").expect_err("unknown cross-check");
        assert_eq!(error.field, "steps[0].cross_checks[0].selector");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::UnknownSelector { ref selector } if selector == "missing"
        ));

        let mut log_field = base;
        log_field.steps[0].fields[3].selector = Some("missing".to_owned());
        let error = validate_definition(&log_field, "test.toml").expect_err("unknown log selector");
        assert_eq!(error.field, "steps[0].fields[3].selector");
        assert!(matches!(
            error.kind,
            DefinitionErrorKind::UnknownSelector { ref selector } if selector == "missing"
        ));
    }

    #[test]
    fn unsupported_record_kind_is_rejected_with_selector_context() {
        let mut definition = parse_ok(EXAMPLE);
        definition
            .selectors
            .get_mut("snapshot")
            .expect("snapshot selector")
            .kind = "telemetry".to_owned();

        let error = validate_definition(&definition, "test.toml").expect_err("unsupported kind");
        assert_eq!(error.field, "selectors.snapshot.kind");
        match error.kind {
            DefinitionErrorKind::InvalidSelector { selector, reason } => {
                assert_eq!(selector, "snapshot");
                assert!(reason.contains("unsupported record kind `telemetry`"));
            }
            other => panic!("expected invalid selector, got {other:?}"),
        }
    }
}
