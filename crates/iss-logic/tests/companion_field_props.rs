// Feature: probe-session-companion, Property 12: Field validation and provenance never cross sources
//! Property 12: Field validation and provenance never cross sources
//!
//! **Validates: Requirements 3.4, 3.5, 9.1, 9.2, 9.3, 9.4, 9.5, 9.7, 12.2, 12.3, 12.5**
//!
//! Generated `Step_Field` declarations cover every field type, required state,
//! allowed value set, unit, and numeric bound. Generated inputs cover direct
//! user entry, explicit user confirmation, metadata pointers, log observations,
//! previous-step/screenshot/suggestion origins, and unconfirmed values.
//!
//! The independent reference below re-implements the declared validation rules
//! (type parsing, required state, allowed values, exact units, inclusive bounds,
//! and source provenance) rather than calling the production helpers. Production
//! results are compared against it for every generated case. Separate scenarios
//! exercise metadata/log pointer resolution, source isolation, and the distinct
//! user/probe sides of a `Cross_Check`.

use iss_logic::companion_checklist::{FieldSource, FieldType, StepField};
use iss_logic::companion_run::{
    CompletionStatus, CrossCheckError, CrossCheckRecord, FieldInput, FieldValidationErrorKind,
    FieldValue, Gap, GapKind, MarkerReference, ObservationRecordRef, ObservationReference,
    Provenance, StepRun, ValueOrigin, resolve_log_field, resolve_metadata_field, validate_field,
};
use iss_logic::companion_session::{SESSION_METADATA_SCHEMA, SessionMetadata};
use proptest::prelude::*;
use serde_json::{Map, Value, json};

const CASES: u32 = 256;
const SESSION_ID: &str = "20261206T150000Z-3fa2";
const PROBE: &str = "inventory_layout";
const SELECTOR: &str = "inventory_snapshot";
const AT: &str = "2026-12-06T15:02:03.456Z";

fn field_type() -> impl Strategy<Value = FieldType> {
    prop::sample::select(&[
        FieldType::String,
        FieldType::Text,
        FieldType::Integer,
        FieldType::Number,
        FieldType::Boolean,
        FieldType::Enum,
        FieldType::Timestamp,
    ])
}

fn field_source() -> impl Strategy<Value = FieldSource> {
    prop::sample::select(&[FieldSource::User, FieldSource::Metadata, FieldSource::Log])
}

fn provenance() -> impl Strategy<Value = Provenance> {
    prop::sample::select(&[Provenance::User, Provenance::Metadata, Provenance::Log])
}

fn identifier() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_.-]{0,20}"
}

fn label_text() -> impl Strategy<Value = String> {
    "[A-Za-z0-9 _.,:/+-]{1,40}"
}

fn help_text() -> impl Strategy<Value = String> {
    "[A-Za-z0-9 _.,:/+-]{0,60}"
}

fn pointer() -> impl Strategy<Value = String> {
    prop::sample::select(&[
        "/session_id",
        "/started_at",
        "/game_build",
        "/nmspy",
        "/pymhf",
        "/build_mismatch",
        "/probes",
        "/backup_dir",
        "/data/capacity",
        "/data/value",
        "/data/name",
        "/data/count",
        "/seq",
        "/probe",
        "/does_not_exist",
    ])
    .prop_map(str::to_owned)
}

fn unit_declaration() -> impl Strategy<Value = Option<String>> {
    prop_oneof![
        3 => Just(None),
        1 => Just(Some(String::new())),
        2 => Just(Some("slots".to_owned())),
        1 => Just(Some("items".to_owned())),
        1 => Just(Some("count".to_owned())),
    ]
}

fn input_unit(declared: Option<String>) -> impl Strategy<Value = Option<String>> {
    let declared = declared.unwrap_or_default();
    prop_oneof![
        3 => Just(None),
        2 => Just(Some(declared)),
        1 => Just(Some(String::new())),
        1 => Just(Some("slots".to_owned())),
        1 => Just(Some("items".to_owned())),
        1 => Just(Some("slots ".to_owned())),
    ]
}

fn allowed_pool() -> impl Strategy<Value = Vec<String>> {
    prop::collection::btree_set(
        prop::sample::select(&["alpha", "beta", "pass", "fail", "unknown", "", "a b"])
            .prop_map(str::to_owned),
        1..=4,
    )
    .prop_map(|values| values.into_iter().collect())
}

fn allowed_for(field_type: FieldType) -> BoxedStrategy<Vec<String>> {
    match field_type {
        FieldType::Enum => allowed_pool().boxed(),
        _ => prop_oneof![
            4 => Just(Vec::new()),
            1 => allowed_pool(),
        ]
        .boxed(),
    }
}

fn bounds_for(field_type: FieldType) -> BoxedStrategy<(Option<f64>, Option<f64>)> {
    if !field_type.is_numeric() {
        return Just((None, None)).boxed();
    }
    (prop::option::of(-50i32..=50), prop::option::of(-50i32..=50))
        .prop_map(|(first, second)| {
            let first = first.map(f64::from);
            let second = second.map(f64::from);
            match (first, second) {
                (Some(min), Some(max)) if min > max => (Some(max), Some(min)),
                bounds => bounds,
            }
        })
        .boxed()
}

fn pointer_plan(
    source: &FieldSource,
) -> BoxedStrategy<(Option<String>, Option<String>, Option<String>)> {
    match source {
        FieldSource::User => Just((None, None, None)).boxed(),
        FieldSource::Metadata => pointer()
            .prop_map(|pointer| (Some(pointer), None, None))
            .boxed(),
        FieldSource::Log => (
            prop::sample::select(&[SELECTOR, "reach_sample", "other_selector"])
                .prop_map(str::to_owned),
            pointer(),
        )
            .prop_map(|(selector, pointer)| (None, Some(selector), Some(pointer)))
            .boxed(),
        FieldSource::Pipeline { .. } | FieldSource::Checker { .. } => {
            Just((None, None, None)).boxed()
        }
    }
}

fn field_definition() -> impl Strategy<Value = StepField> {
    (field_type(), field_source()).prop_flat_map(|(field_type, source)| {
        (
            identifier(),
            label_text(),
            any::<bool>(),
            help_text(),
            unit_declaration(),
            allowed_for(field_type),
            bounds_for(field_type),
            pointer_plan(&source),
        )
            .prop_map(
                move |(
                    id,
                    label,
                    required,
                    help,
                    unit,
                    allowed,
                    (min, max),
                    (metadata_pointer, selector, value_pointer),
                )| StepField {
                    id,
                    label,
                    field_type,
                    required,
                    source: source.clone(),
                    help,
                    unit,
                    allowed,
                    min,
                    max,
                    metadata_pointer,
                    selector,
                    value_pointer,
                },
            )
    })
}

fn typed_text(field_type: FieldType) -> BoxedStrategy<String> {
    match field_type {
        FieldType::String | FieldType::Text => prop_oneof![
            Just(String::new()),
            Just("   ".to_owned()),
            Just("hello".to_owned()),
            Just("alpha".to_owned()),
            Just(" a ".to_owned()),
            Just("line\nbreak".to_owned()),
            "[A-Za-z0-9 _.,:/+-]{0,24}",
        ]
        .boxed(),
        FieldType::Integer => prop_oneof![
            Just(String::new()),
            Just("   ".to_owned()),
            Just("0".to_owned()),
            Just("1".to_owned()),
            Just("-1".to_owned()),
            Just("10".to_owned()),
            Just("20".to_owned()),
            Just("21".to_owned()),
            Just("-100".to_owned()),
            Just("10.5".to_owned()),
            Just("+5".to_owned()),
            Just(" 7 ".to_owned()),
            Just("007".to_owned()),
            Just("18446744073709551615".to_owned()),
            Just("999999999999999999999".to_owned()),
            Just("abc".to_owned()),
            "[0-9A-Za-z +.-]{0,24}",
        ]
        .boxed(),
        FieldType::Number => prop_oneof![
            Just(String::new()),
            Just("   ".to_owned()),
            Just("0".to_owned()),
            Just("1".to_owned()),
            Just("1.5".to_owned()),
            Just("-2.25".to_owned()),
            Just("1e3".to_owned()),
            Just("1e999".to_owned()),
            Just("NaN".to_owned()),
            Just("inf".to_owned()),
            Just(" 4.5 ".to_owned()),
            Just("3.0".to_owned()),
            Just("abc".to_owned()),
            "[0-9A-Za-z +.-]{0,24}",
        ]
        .boxed(),
        FieldType::Boolean => prop_oneof![
            Just(String::new()),
            Just("   ".to_owned()),
            Just("true".to_owned()),
            Just("false".to_owned()),
            Just(" true ".to_owned()),
            Just("True".to_owned()),
            Just("yes".to_owned()),
            Just("0".to_owned()),
        ]
        .boxed(),
        FieldType::Enum => prop_oneof![
            Just(String::new()),
            Just("   ".to_owned()),
            Just("alpha".to_owned()),
            Just("beta".to_owned()),
            Just("pass".to_owned()),
            Just("unknown".to_owned()),
            Just(" a ".to_owned()),
            "[A-Za-z0-9 _.,:/+-]{0,24}",
        ]
        .boxed(),
        FieldType::Timestamp => prop_oneof![
            Just(String::new()),
            Just("   ".to_owned()),
            Just("2026-12-06T15:02:03.456Z".to_owned()),
            Just("2026-12-06T15:02:03+01:30".to_owned()),
            Just("2024-02-29T23:59:59Z".to_owned()),
            Just("2026-02-29T23:59:60Z".to_owned()),
            Just("2026-13-01T00:00:00Z".to_owned()),
            Just("2026-12-06t15:02:03z".to_owned()),
            Just("not-a-time".to_owned()),
            "[0-9A-Za-z:+. -]{0,32}",
        ]
        .boxed(),
    }
}

fn arbitrary_text() -> impl Strategy<Value = String> {
    "[\x20-\x7e]{0,32}"
}

fn text_for(field: &StepField) -> BoxedStrategy<String> {
    let typed = typed_text(field.field_type);
    if field.allowed.is_empty() {
        return prop_oneof![
            8 => typed,
            1 => arbitrary_text(),
        ]
        .boxed();
    }
    prop_oneof![
        6 => typed,
        3 => prop::sample::select(field.allowed.clone()),
        1 => arbitrary_text(),
    ]
    .boxed()
}

fn json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        2 => Just(Value::Null),
        2 => any::<bool>().prop_map(Value::Bool),
        3 => any::<i64>().prop_map(Value::from),
        2 => any::<u64>().prop_map(Value::from),
        2 => (-100_000i32..=100_000).prop_map(|value| json!(f64::from(value) / 16.0)),
        3 => "[\x20-\x7e]{0,24}".prop_map(Value::String),
    ];
    leaf.prop_recursive(2, 12, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..3).prop_map(Value::Array),
            prop::collection::btree_map("[a-z][a-z0-9_]{0,6}", inner, 0..3)
                .prop_map(|entries| Value::Object(entries.into_iter().collect()),),
        ]
    })
}

fn timestamp() -> impl Strategy<Value = String> {
    (0u32..24, 0u32..60, 0u32..60, 0u32..1_000).prop_map(|(hour, minute, second, millis)| {
        format!("2026-12-06T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
    })
}

fn observation_record_ref() -> impl Strategy<Value = ObservationRecordRef> {
    (
        0u64..100,
        1usize..200,
        timestamp(),
        prop::option::of(0u64..20),
        prop::collection::btree_map(pointer(), json_value(), 0..2),
    )
        .prop_map(|(seq, line, t, id, context)| {
            let mut record = ObservationRecordRef::new(seq, line, t);
            if let Some(id) = id {
                record = record.with_id(id);
            }
            for (pointer, value) in context {
                record = record.with_context(pointer, value);
            }
            record
        })
}

fn reference_with(
    selector: String,
    records: Vec<ObservationRecordRef>,
    layout_unverified: bool,
    marker: bool,
) -> ObservationReference {
    let mut reference = ObservationReference::new(SESSION_ID, selector, PROBE, "observation")
        .with_layout_unverified(layout_unverified);
    for record in records {
        reference = reference.with_record(record);
    }
    if marker {
        reference = reference.with_marker(MarkerReference::new(40, 41, 4));
    }
    reference
}

fn reference_for(field: &StepField) -> BoxedStrategy<Option<ObservationReference>> {
    let matching = field
        .selector
        .clone()
        .unwrap_or_else(|| SELECTOR.to_owned());
    let matching_records = (
        prop::collection::vec(observation_record_ref(), 1..=2),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map({
            let matching = matching.clone();
            move |(records, layout_unverified, marker)| {
                Some(reference_with(
                    matching.clone(),
                    records,
                    layout_unverified,
                    marker,
                ))
            }
        });
    let empty_records = any::<bool>().prop_map({
        let matching = matching.clone();
        move |layout_unverified| {
            Some(reference_with(
                matching.clone(),
                Vec::new(),
                layout_unverified,
                false,
            ))
        }
    });
    let wrong_selector = (
        prop::collection::vec(observation_record_ref(), 1..=2),
        any::<bool>(),
    )
        .prop_map(|(records, layout_unverified)| {
            Some(reference_with(
                "different_selector".to_owned(),
                records,
                layout_unverified,
                false,
            ))
        });
    prop_oneof![
        2 => Just(None),
        4 => matching_records,
        1 => empty_records,
        1 => wrong_selector,
    ]
    .boxed()
}

fn value_origin() -> impl Strategy<Value = ValueOrigin> {
    prop::sample::select(&[
        ValueOrigin::UserEntry,
        ValueOrigin::UserConfirmation,
        ValueOrigin::MetadataPointer,
        ValueOrigin::LogObservation,
        ValueOrigin::PreviousStep,
        ValueOrigin::Screenshot,
        ValueOrigin::Suggestion,
    ])
}

fn field_input_for(field: &StepField) -> impl Strategy<Value = FieldInput> + use<> {
    (
        text_for(field),
        prop::option::of(json_value()),
        input_unit(field.unit.clone()),
        provenance(),
        value_origin(),
        any::<bool>(),
        reference_for(field),
        any::<bool>(),
    )
        .prop_map(
            |(
                text,
                value,
                unit,
                provenance,
                origin,
                user_confirmed,
                reference,
                layout_unverified,
            )| {
                FieldInput {
                    text,
                    value,
                    unit,
                    provenance,
                    origin,
                    user_confirmed,
                    reference,
                    layout_unverified,
                }
            },
        )
}

fn field_scenario() -> impl Strategy<Value = (StepField, FieldInput)> {
    field_definition().prop_flat_map(|field| {
        let input = field_input_for(&field);
        (Just(field), input)
    })
}

// ---------------------------------------------------------------------------
// Independent validation reference
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum RefIssue {
    Required,
    InvalidType {
        expected: &'static str,
    },
    NotAllowed {
        allowed: Vec<String>,
    },
    MissingUnit {
        expected: String,
    },
    UnitMismatch {
        expected: String,
        actual: String,
    },
    UnexpectedUnit {
        actual: String,
    },
    BelowMinimum {
        min_bits: u64,
    },
    AboveMaximum {
        max_bits: u64,
    },
    InvalidTimestamp,
    WrongSource {
        expected: &'static str,
        actual: &'static str,
    },
    WrongOrigin,
    UserConfirmationRequired,
    InvalidDeclaration,
    MissingSourceValue {
        pointer: String,
    },
    MissingReference,
    SelectorMismatch {
        expected: String,
        actual: String,
    },
}

#[derive(Debug, Clone)]
struct ReferenceValidation {
    issues: Vec<RefIssue>,
    value: Option<Value>,
    layout_unverified: bool,
}

fn expected_provenance(source: &FieldSource) -> Provenance {
    match source {
        FieldSource::User => Provenance::User,
        FieldSource::Metadata => Provenance::Metadata,
        FieldSource::Log => Provenance::Log,
        FieldSource::Pipeline { .. } => Provenance::Pipeline,
        FieldSource::Checker { .. } => Provenance::Checker,
    }
}

fn reference_declaration(field: &StepField, issues: &mut Vec<RefIssue>) {
    match &field.source {
        FieldSource::User | FieldSource::Checker { .. } => {
            if field.metadata_pointer.is_some()
                || field.selector.is_some()
                || field.value_pointer.is_some()
            {
                issues.push(RefIssue::InvalidDeclaration);
            }
        }
        FieldSource::Metadata => {
            if field.metadata_pointer.is_none() {
                issues.push(RefIssue::InvalidDeclaration);
            }
            if field.selector.is_some() || field.value_pointer.is_some() {
                issues.push(RefIssue::InvalidDeclaration);
            }
        }
        FieldSource::Log => {
            if field.selector.is_none() {
                issues.push(RefIssue::InvalidDeclaration);
            }
            if field.value_pointer.is_none() {
                issues.push(RefIssue::InvalidDeclaration);
            }
            if field.metadata_pointer.is_some() {
                issues.push(RefIssue::InvalidDeclaration);
            }
        }
        FieldSource::Pipeline { pipeline_step, .. } => {
            if field.metadata_pointer.is_some()
                || field.selector.is_some()
                || field.value_pointer.is_some()
                || pipeline_step.trim().is_empty()
            {
                issues.push(RefIssue::InvalidDeclaration);
            }
        }
    }
    if field.field_type == FieldType::Enum && field.allowed.is_empty() {
        issues.push(RefIssue::InvalidDeclaration);
    }
    if field.min.is_some() && !field.field_type.is_numeric() {
        issues.push(RefIssue::InvalidDeclaration);
    }
    if field.max.is_some() && !field.field_type.is_numeric() {
        issues.push(RefIssue::InvalidDeclaration);
    }
    if let (Some(min), Some(max)) = (field.min, field.max)
        && min > max
    {
        issues.push(RefIssue::InvalidDeclaration);
    }
}

fn reference_provenance(field: &StepField, input: &FieldInput, issues: &mut Vec<RefIssue>) {
    let expected = expected_provenance(&field.source);
    if input.provenance != expected {
        issues.push(RefIssue::WrongSource {
            expected: expected.as_str(),
            actual: input.provenance.as_str(),
        });
    }
    match &field.source {
        FieldSource::User => {
            if !input.origin.is_user_action() {
                issues.push(RefIssue::WrongOrigin);
            }
            if !input.user_confirmed {
                issues.push(RefIssue::UserConfirmationRequired);
            }
            if input.value.is_some() {
                issues.push(RefIssue::InvalidDeclaration);
            }
        }
        FieldSource::Metadata => {
            if input.origin != ValueOrigin::MetadataPointer {
                issues.push(RefIssue::WrongOrigin);
            }
            if input.reference.is_some() {
                issues.push(RefIssue::InvalidDeclaration);
            }
        }
        FieldSource::Log => {
            if input.origin != ValueOrigin::LogObservation {
                issues.push(RefIssue::WrongOrigin);
            }
            match (&field.selector, &input.reference) {
                (Some(_), None) => issues.push(RefIssue::MissingReference),
                (Some(expected), Some(reference)) if reference.selector != *expected => {
                    issues.push(RefIssue::SelectorMismatch {
                        expected: expected.clone(),
                        actual: reference.selector.clone(),
                    });
                }
                (Some(_), Some(reference)) if reference.records.is_empty() => {
                    issues.push(RefIssue::MissingReference);
                }
                _ => {}
            }
        }
        FieldSource::Pipeline { .. } => {
            if input.origin != ValueOrigin::PipelineEvidence {
                issues.push(RefIssue::WrongOrigin);
            }
            if input.user_confirmed || input.reference.is_some() {
                issues.push(RefIssue::InvalidDeclaration);
            }
        }
        FieldSource::Checker { .. } => {
            if input.origin != ValueOrigin::CheckerResult {
                issues.push(RefIssue::WrongOrigin);
            }
            if input.user_confirmed || input.reference.is_some() {
                issues.push(RefIssue::InvalidDeclaration);
            }
        }
    }
}

fn reference_integer(text: &str) -> Option<Value> {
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

fn reference_number(text: &str) -> Option<Value> {
    if text.is_empty() {
        return None;
    }
    if !text.contains(['.', 'e', 'E'])
        && let Some(value) = reference_integer(text)
    {
        return Some(value);
    }
    let value = text.parse::<f64>().ok()?;
    serde_json::Number::from_f64(value).map(Value::Number)
}

fn reference_timestamp(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return false;
    }
    let number = |slice: &[u8]| -> Option<u32> {
        if slice.is_empty() || !slice.iter().all(u8::is_ascii_digit) {
            return None;
        }
        slice.iter().try_fold(0u32, |value, digit| {
            value.checked_mul(10)?.checked_add(u32::from(*digit - b'0'))
        })
    };
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        number(&bytes[0..4]),
        number(&bytes[5..7]),
        number(&bytes[8..10]),
        number(&bytes[11..13]),
        number(&bytes[14..16]),
        number(&bytes[17..19]),
    ) else {
        return false;
    };
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let month_days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 if leap => Some(29),
        2 => Some(28),
        _ => None,
    };
    if !month_days.is_some_and(|days| (1..=days).contains(&day))
        || hour > 23
        || minute > 59
        || second > 60
    {
        return false;
    }
    let mut index = 19;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let start = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if index == start {
            return false;
        }
    }
    match bytes.get(index) {
        Some(b'Z' | b'z') => index == bytes.len() - 1,
        Some(b'+' | b'-') => {
            if bytes.len() != index + 6 || bytes[index + 3] != b':' {
                return false;
            }
            let offset_hour = number(&bytes[index + 1..index + 3]);
            let offset_minute = number(&bytes[index + 4..index + 6]);
            matches!((offset_hour, offset_minute), (Some(hour), Some(minute)) if hour <= 23 && minute <= 59)
        }
        _ => false,
    }
}

fn reference_source_value(
    field: &StepField,
    value: &Value,
    issues: &mut Vec<RefIssue>,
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
        issues.push(RefIssue::InvalidType {
            expected: field.field_type.as_str(),
        });
        return None;
    }
    if field.field_type == FieldType::Timestamp
        && let Some(text) = value.as_str()
        && !reference_timestamp(text)
    {
        issues.push(RefIssue::InvalidTimestamp);
        return None;
    }
    Some(value.clone())
}

fn reference_user_text(field: &StepField, text: &str, issues: &mut Vec<RefIssue>) -> Option<Value> {
    let trimmed = text.trim();
    match field.field_type {
        FieldType::String | FieldType::Text | FieldType::Enum => {
            Some(Value::String(text.to_owned()))
        }
        FieldType::Integer => reference_integer(trimmed).or_else(|| {
            issues.push(RefIssue::InvalidType {
                expected: field.field_type.as_str(),
            });
            None
        }),
        FieldType::Number => reference_number(trimmed).or_else(|| {
            issues.push(RefIssue::InvalidType {
                expected: field.field_type.as_str(),
            });
            None
        }),
        FieldType::Boolean => match trimmed {
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            _ => {
                issues.push(RefIssue::InvalidType {
                    expected: field.field_type.as_str(),
                });
                None
            }
        },
        FieldType::Timestamp => {
            if reference_timestamp(trimmed) {
                Some(Value::String(trimmed.to_owned()))
            } else {
                issues.push(RefIssue::InvalidTimestamp);
                None
            }
        }
    }
}

fn reference_unit(field: &StepField, input: &FieldInput, issues: &mut Vec<RefIssue>) {
    let declared = field.unit.as_deref().unwrap_or("");
    let supplied = input.unit.as_deref().unwrap_or("");
    match (declared.is_empty(), supplied.is_empty()) {
        (true, false) => issues.push(RefIssue::UnexpectedUnit {
            actual: supplied.to_owned(),
        }),
        (false, true) => issues.push(RefIssue::MissingUnit {
            expected: declared.to_owned(),
        }),
        (false, false) if declared != supplied => issues.push(RefIssue::UnitMismatch {
            expected: declared.to_owned(),
            actual: supplied.to_owned(),
        }),
        _ => {}
    }
}

fn reference_layout(field: &StepField, input: &FieldInput) -> bool {
    if field.source == FieldSource::Log
        && let Some(reference) = &input.reference
    {
        return reference.layout_unverified;
    }
    input.layout_unverified
}

fn reference_source_coherent(field: &StepField, input: &FieldInput) -> bool {
    if input.provenance != expected_provenance(&field.source) {
        return false;
    }
    match &field.source {
        FieldSource::User => {
            input.origin.is_user_action() && input.user_confirmed && input.value.is_none()
        }
        FieldSource::Metadata => {
            input.origin == ValueOrigin::MetadataPointer && input.reference.is_none()
        }
        FieldSource::Log => {
            input.origin == ValueOrigin::LogObservation
                && input.reference.as_ref().is_some_and(|reference| {
                    field.selector.as_deref() == Some(reference.selector.as_str())
                        && !reference.records.is_empty()
                })
        }
        FieldSource::Pipeline { .. } => {
            input.origin == ValueOrigin::PipelineEvidence
                && !input.user_confirmed
                && input.reference.is_none()
        }
        FieldSource::Checker { .. } => {
            input.origin == ValueOrigin::CheckerResult
                && !input.user_confirmed
                && input.reference.is_none()
        }
    }
}

fn reference_stored_value(
    field: &StepField,
    input: &FieldInput,
    validation: &ReferenceValidation,
) -> Value {
    if reference_source_coherent(field, input) {
        if let Some(value) = &input.value {
            return value.clone();
        }
        if let Some(value) = &validation.value {
            return value.clone();
        }
    }
    Value::String(input.text.clone())
}

fn reference_validate(field: &StepField, input: &FieldInput) -> ReferenceValidation {
    let mut issues = Vec::new();
    reference_declaration(field, &mut issues);
    reference_provenance(field, input, &mut issues);

    let source_has_value = input.value.as_ref().is_some_and(|value| !value.is_null());
    let blank_user_text = input.value.is_none() && input.text.trim().is_empty();
    if !source_has_value && blank_user_text {
        if field.required {
            issues.push(RefIssue::Required);
        }
        return ReferenceValidation {
            issues,
            value: None,
            layout_unverified: input.layout_unverified,
        };
    }

    let normalized = match &input.value {
        Some(value) => reference_source_value(field, value, &mut issues),
        None => reference_user_text(field, &input.text, &mut issues),
    };
    let mut value = None;
    if let Some(normalized_value) = &normalized {
        if field.required
            && matches!(field.field_type, FieldType::String | FieldType::Text)
            && normalized_value
                .as_str()
                .is_some_and(|text| text.trim().is_empty())
        {
            issues.push(RefIssue::Required);
        }
        if !field.allowed.is_empty() {
            let candidate = normalized_value
                .as_str()
                .map_or_else(|| input.text.clone(), str::to_owned);
            if !field.allowed.iter().any(|allowed| allowed == &candidate) {
                issues.push(RefIssue::NotAllowed {
                    allowed: field.allowed.clone(),
                });
            }
        }
        reference_unit(field, input, &mut issues);
        if field.field_type.is_numeric()
            && let Some(number) = normalized_value.as_f64()
        {
            if let Some(min) = field.min
                && number < min
            {
                issues.push(RefIssue::BelowMinimum {
                    min_bits: min.to_bits(),
                });
            }
            if let Some(max) = field.max
                && number > max
            {
                issues.push(RefIssue::AboveMaximum {
                    max_bits: max.to_bits(),
                });
            }
        }
        if issues.is_empty() {
            value = Some(normalized_value.clone());
        }
    }
    ReferenceValidation {
        issues,
        value,
        layout_unverified: reference_layout(field, input),
    }
}

fn reference_issue(kind: &FieldValidationErrorKind) -> RefIssue {
    match kind {
        FieldValidationErrorKind::Required => RefIssue::Required,
        FieldValidationErrorKind::InvalidType { expected } => RefIssue::InvalidType {
            expected: expected.as_str(),
        },
        FieldValidationErrorKind::NotAllowed { allowed } => RefIssue::NotAllowed {
            allowed: allowed.clone(),
        },
        FieldValidationErrorKind::MissingUnit { expected } => RefIssue::MissingUnit {
            expected: expected.clone(),
        },
        FieldValidationErrorKind::UnitMismatch { expected, actual } => RefIssue::UnitMismatch {
            expected: expected.clone(),
            actual: actual.clone(),
        },
        FieldValidationErrorKind::UnexpectedUnit { actual } => RefIssue::UnexpectedUnit {
            actual: actual.clone(),
        },
        FieldValidationErrorKind::BelowMinimum { min } => RefIssue::BelowMinimum {
            min_bits: min.to_bits(),
        },
        FieldValidationErrorKind::AboveMaximum { max } => RefIssue::AboveMaximum {
            max_bits: max.to_bits(),
        },
        FieldValidationErrorKind::InvalidTimestamp => RefIssue::InvalidTimestamp,
        FieldValidationErrorKind::WrongSource { expected, actual } => RefIssue::WrongSource {
            expected: expected.as_str(),
            actual: actual.as_str(),
        },
        FieldValidationErrorKind::WrongOrigin { .. } => RefIssue::WrongOrigin,
        FieldValidationErrorKind::UserConfirmationRequired => RefIssue::UserConfirmationRequired,
        FieldValidationErrorKind::InvalidDeclaration { .. } => RefIssue::InvalidDeclaration,
        FieldValidationErrorKind::MissingSourceValue { pointer } => RefIssue::MissingSourceValue {
            pointer: pointer.clone(),
        },
        FieldValidationErrorKind::MissingReference { .. } => RefIssue::MissingReference,
        FieldValidationErrorKind::SelectorMismatch { expected, actual } => {
            RefIssue::SelectorMismatch {
                expected: expected.clone(),
                actual: actual.clone(),
            }
        }
    }
}

fn source_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn valid_user_text(field: &StepField) -> Option<String> {
    if !field.allowed.is_empty() {
        for candidate in &field.allowed {
            let mut input = FieldInput::user(candidate.clone());
            if let Some(unit) = &field.unit {
                input = input.with_unit(unit.clone());
            }
            if validate_field(field, input).is_valid() {
                return Some(candidate.clone());
            }
        }
        return None;
    }
    let text = match field.field_type {
        FieldType::String | FieldType::Text => "observed".to_owned(),
        FieldType::Integer | FieldType::Number => {
            let mut candidates = vec!["0".to_owned(), "1".to_owned(), "-1".to_owned()];
            if let Some(min) = field.min {
                candidates.push(format!("{}", min.ceil()));
            }
            if let Some(max) = field.max {
                candidates.push(format!("{}", max.floor()));
            }
            candidates.into_iter().find(|candidate| {
                let mut input = FieldInput::user(candidate.clone());
                if let Some(unit) = &field.unit {
                    input = input.with_unit(unit.clone());
                }
                validate_field(field, input).is_valid()
            })?
        }
        FieldType::Boolean => "true".to_owned(),
        FieldType::Enum => return None,
        FieldType::Timestamp => "2026-12-06T15:02:03.456Z".to_owned(),
    };
    let mut input = FieldInput::user(text.clone());
    if let Some(unit) = &field.unit {
        input = input.with_unit(unit.clone());
    }
    validate_field(field, input).is_valid().then_some(text)
}

// ---------------------------------------------------------------------------
// Metadata and log resolution scenarios
// ---------------------------------------------------------------------------

fn metadata() -> impl Strategy<Value = SessionMetadata> {
    (
        identifier(),
        prop::option::of(timestamp()),
        "[A-Za-z0-9_.+-][A-Za-z0-9 _.+-]{0,23}",
        "[0-9A-Za-z.+-]{0,16}",
        "[0-9A-Za-z.+-]{0,16}",
        any::<bool>(),
        prop::collection::vec(identifier(), 0..=3),
        prop::option::of("[A-Za-z0-9 _.:/\\+-]{0,40}"),
    )
        .prop_map(
            |(
                session_id,
                started_at,
                game_build,
                nmspy,
                pymhf,
                build_mismatch,
                probes,
                backup_dir,
            )| SessionMetadata {
                schema: SESSION_METADATA_SCHEMA,
                session_id,
                started_at,
                game_build,
                nmspy,
                pymhf,
                build_mismatch,
                probes,
                backup_dir,
                eligibility: None,
                unknown: Map::new(),
            },
        )
}

fn metadata_field_for(pointer: String) -> impl Strategy<Value = StepField> {
    (
        identifier(),
        label_text(),
        field_type(),
        any::<bool>(),
        unit_declaration(),
        allowed_for(FieldType::Enum),
    )
        .prop_map(
            move |(id, label, field_type, required, unit, enum_allowed)| {
                let allowed = if field_type == FieldType::Enum {
                    enum_allowed
                } else {
                    Vec::new()
                };
                StepField {
                    id,
                    label,
                    field_type,
                    required,
                    source: FieldSource::Metadata,
                    help: String::new(),
                    unit,
                    allowed,
                    min: None,
                    max: None,
                    metadata_pointer: Some(pointer.clone()),
                    selector: None,
                    value_pointer: None,
                }
            },
        )
}

fn metadata_scenario() -> impl Strategy<Value = (SessionMetadata, StepField)> {
    (metadata(), pointer()).prop_flat_map(|(metadata, pointer)| {
        let field = metadata_field_for(pointer);
        (Just(metadata), field)
    })
}

fn log_record() -> impl Strategy<Value = Value> {
    (
        json_value(),
        json_value(),
        json_value(),
        json_value(),
        0u64..100,
    )
        .prop_map(|(capacity, value, name, count, seq)| {
            json!({
                "seq": seq,
                "probe": PROBE,
                "data": {
                    "capacity": capacity,
                    "value": value,
                    "name": name,
                    "count": count,
                }
            })
        })
}

#[derive(Debug, Clone)]
struct LogScenario {
    field: StepField,
    reference: ObservationReference,
    record: Value,
}

fn log_scenario() -> impl Strategy<Value = LogScenario> {
    (
        identifier(),
        field_type(),
        any::<bool>(),
        unit_declaration(),
        pointer(),
        prop::sample::select(&[SELECTOR, "reach_sample", "other_selector"]).prop_map(str::to_owned),
        prop::collection::vec(observation_record_ref(), 0..=2),
        any::<bool>(),
        log_record(),
    )
        .prop_map(
            |(
                id,
                field_type,
                required,
                unit,
                pointer,
                selector,
                records,
                layout_unverified,
                record,
            )| {
                let field = StepField {
                    id,
                    label: "Log value".to_owned(),
                    field_type,
                    required,
                    source: FieldSource::Log,
                    help: String::new(),
                    unit,
                    allowed: if field_type == FieldType::Enum {
                        vec!["alpha".to_owned(), "beta".to_owned()]
                    } else {
                        Vec::new()
                    },
                    min: None,
                    max: None,
                    metadata_pointer: None,
                    selector: Some(SELECTOR.to_owned()),
                    value_pointer: Some(pointer),
                };
                let reference = reference_with(selector, records, layout_unverified, false);
                LogScenario {
                    field,
                    reference,
                    record,
                }
            },
        )
}

fn distinct_metadata_field() -> StepField {
    StepField {
        id: "session.game-build".to_owned(),
        label: "Game_Build".to_owned(),
        field_type: FieldType::String,
        required: true,
        source: FieldSource::Metadata,
        help: String::new(),
        unit: None,
        allowed: Vec::new(),
        min: None,
        max: None,
        metadata_pointer: Some("/game_build".to_owned()),
        selector: None,
        value_pointer: None,
    }
}

fn distinct_log_field() -> StepField {
    StepField {
        id: "exosuit.capacity".to_owned(),
        label: "Exosuit capacity".to_owned(),
        field_type: FieldType::Integer,
        required: true,
        source: FieldSource::Log,
        help: String::new(),
        unit: Some("slots".to_owned()),
        allowed: Vec::new(),
        min: Some(1.0),
        max: Some(100.0),
        metadata_pointer: None,
        selector: Some(SELECTOR.to_owned()),
        value_pointer: Some("/data/capacity".to_owned()),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 3.4, 3.5, 9.1, 9.2, 9.3, 9.4, 9.5, 9.7, 12.2, 12.3, 12.5**
    ///
    /// For every generated declaration/input pair, production validation agrees
    /// with the independent reference on every error, the normalized value, and
    /// the source state. Invalid text is retained exactly, and the durable
    /// `FieldValue` keeps the declared source/provenance and any log reference.
    #[test]
    fn field_validation_matches_independent_reference(
        (field, input) in field_scenario(),
    ) {
        let validation = validate_field(&field, input.clone());
        let reference = reference_validate(&field, &input);

        let mut expected_issues = reference.issues.clone();
        expected_issues.sort();
        let mut actual_issues: Vec<RefIssue> = validation
            .errors
            .iter()
            .map(|error| reference_issue(&error.kind))
            .collect();
        actual_issues.sort();
        prop_assert_eq!(actual_issues, expected_issues);
        prop_assert_eq!(validation.is_valid(), reference.issues.is_empty());
        prop_assert_eq!(validation.errors.is_empty(), reference.issues.is_empty());
        prop_assert_eq!(&validation.value, &reference.value);
        prop_assert_eq!(&validation.text, &input.text, "entered text must be retained");
        prop_assert_eq!(validation.raw_text(), input.text.as_str());
        prop_assert_eq!(&validation.unit, &input.unit);
        prop_assert_eq!(&validation.source_value, &input.value);
        prop_assert_eq!(validation.provenance, input.provenance);
        prop_assert_eq!(validation.origin, input.origin);
        prop_assert_eq!(validation.user_confirmed, input.user_confirmed);
        prop_assert_eq!(&validation.reference, &input.reference);
        prop_assert_eq!(validation.layout_unverified, reference.layout_unverified);
        prop_assert_eq!(&validation.declared_source, &field.source);
        prop_assert_eq!(&validation.declared_selector, &field.selector);

        // The durable conversion follows the same source-coherence rule and
        // never silently substitutes another source's value.
        let coherent = reference_source_coherent(&field, &input);
        prop_assert_eq!(validation.source_is_coherent(), coherent);
        let expected_stored = reference_stored_value(&field, &input, &reference);
        prop_assert_eq!(validation.stored_value(), expected_stored.clone());

        let expected_field_value = FieldValue {
            value: expected_stored,
            provenance: if coherent {
                input.provenance
            } else {
                expected_provenance(&field.source)
            },
            reference: if coherent { input.reference.clone() } else { None },
            layout_unverified: coherent && reference.layout_unverified,
            revisions: Vec::new(),
        };
        prop_assert_eq!(validation.clone().into_field_value(), expected_field_value);
        prop_assert_eq!(validation.to_field_value(), validation.clone().into_field_value());

        for error in &validation.errors {
            prop_assert_eq!(error.field_id.as_str(), field.id.as_str());
            prop_assert!(error.message.contains(&field.id));
        }
    }

    /// **Validates: Requirements 3.4, 3.5, 9.1, 9.2, 9.3, 9.4, 9.5, 9.7, 12.2, 12.3, 12.5**
    ///
    /// A `user` UI value can only be entered or explicitly confirmed by the
    /// user. Metadata, log, previous-step, screenshot, and unconfirmed
    /// candidates are rejected while the visible text is retained as user data.
    #[test]
    fn user_values_reject_non_user_sources_and_keep_text(
        field in field_definition(),
        text in arbitrary_text(),
        value in json_value(),
        layout_unverified in any::<bool>(),
    ) {
        let user_field = StepField {
            source: FieldSource::User,
            metadata_pointer: None,
            selector: None,
            value_pointer: None,
            ..field
        };
        let reference = reference_with(
            SELECTOR.to_owned(),
            vec![ObservationRecordRef::new(42, 43, AT)],
            layout_unverified,
            false,
        );
        let candidates = vec![
            FieldInput::metadata(text.clone(), value.clone()),
            FieldInput::log(text.clone(), value.clone(), reference),
            FieldInput::from_previous_step(text.clone()),
            FieldInput::from_screenshot(text.clone()),
            FieldInput::unconfirmed(text.clone()),
            FieldInput {
                user_confirmed: false,
                ..FieldInput::user(text.clone())
            },
            FieldInput::user(text.clone()).with_value(value),
        ];

        for input in candidates {
            let validation = validate_field(&user_field, input);
            prop_assert!(!validation.is_valid(), "non-user origin must not populate a UI field");
            prop_assert_eq!(&validation.text, &text);
            prop_assert_eq!(validation.stored_value(), Value::String(text.clone()));
            prop_assert!(!validation.source_is_coherent());
            let stored = validation.into_field_value();
            prop_assert_eq!(stored.provenance, Provenance::User);
            prop_assert!(stored.reference.is_none());
            prop_assert!(!stored.layout_unverified);
            prop_assert_eq!(stored.value, Value::String(text.clone()));
        }
    }

    /// **Validates: Requirements 3.4, 3.5, 9.1, 9.2, 9.3, 9.4, 9.5, 9.7, 12.2, 12.3, 12.5**
    ///
    /// A valid value for every field type is accepted through either direct
    /// user entry or explicit user confirmation; an unconfirmed suggestion is
    /// rejected and retains the entered text.
    #[test]
    fn user_confirmation_is_sufficient_for_every_type(
        field in field_definition(),
    ) {
        let mut user_field = StepField {
            source: FieldSource::User,
            metadata_pointer: None,
            selector: None,
            value_pointer: None,
            ..field
        };
        if user_field.field_type != FieldType::Enum {
            user_field.allowed.clear();
        }
        let Some(text) = valid_user_text(&user_field) else {
            return Ok(());
        };
        let mut confirmed = FieldInput::user_confirmed(text.clone());
        if let Some(unit) = &user_field.unit {
            confirmed = confirmed.with_unit(unit.clone());
        }
        let validation = validate_field(&user_field, confirmed);
        prop_assert!(validation.is_valid(), "user confirmation must be accepted: {:?}", validation.errors);
        prop_assert_eq!(validation.provenance, Provenance::User);
        prop_assert_eq!(validation.origin, ValueOrigin::UserConfirmation);
        prop_assert!(validation.user_confirmed);
        prop_assert!(validation.source_is_coherent());
        prop_assert_eq!(validation.into_field_value().provenance, Provenance::User);

        let mut unconfirmed = FieldInput::unconfirmed(text.clone());
        if let Some(unit) = &user_field.unit {
            unconfirmed = unconfirmed.with_unit(unit.clone());
        }
        let rejected = validate_field(&user_field, unconfirmed);
        prop_assert!(!rejected.is_valid());
        let has_confirmation_error = rejected.errors.iter().any(|error| matches!(
            error.kind,
            FieldValidationErrorKind::UserConfirmationRequired
                | FieldValidationErrorKind::WrongOrigin { .. }
        ));
        prop_assert!(has_confirmation_error);
        prop_assert_eq!(&rejected.text, &text);
        prop_assert_eq!(rejected.stored_value(), Value::String(text));
    }

    /// **Validates: Requirements 3.4, 3.5, 9.1, 9.2, 9.3, 9.4, 9.5, 9.7, 12.2, 12.3, 12.5**
    ///
    /// Metadata resolution uses only the field's declared pointer and keeps
    /// metadata provenance. Missing pointers produce no substitute value.
    #[test]
    fn metadata_resolution_uses_only_the_declared_pointer(
        (metadata, field) in metadata_scenario(),
    ) {
        let document = serde_json::to_value(&metadata).expect("metadata serializes");
        let pointer = field.metadata_pointer.clone().expect("metadata pointer");
        let expected = document.pointer(&pointer).cloned();
        let validation = resolve_metadata_field(&field, &metadata);

        prop_assert_eq!(validation.provenance, Provenance::Metadata);
        prop_assert_eq!(validation.origin, ValueOrigin::MetadataPointer);
        prop_assert!(validation.reference.is_none());
        prop_assert_eq!(validation.source_is_coherent(), true);

        if let Some(expected) = expected {
            prop_assert_eq!(&validation.unit, &field.unit);
            prop_assert_eq!(validation.source_value.as_ref(), Some(&expected));
            prop_assert_eq!(&validation.text, &source_text(&expected));
            prop_assert_eq!(validation.stored_value(), expected.clone());
            let stored = validation.into_field_value();
            prop_assert_eq!(stored.provenance, Provenance::Metadata);
            prop_assert!(stored.reference.is_none());
            prop_assert_eq!(stored.value, expected);
        } else {
            let missing_source = validation.errors.iter().any(|error| matches!(
                error.kind,
                FieldValidationErrorKind::MissingSourceValue { .. }
            ));
            prop_assert!(missing_source);
            prop_assert!(validation.source_value.is_none());
            prop_assert!(validation.value.is_none());
            prop_assert!(validation.unit.is_none());
            prop_assert_eq!(validation.stored_value(), Value::String(String::new()));
        }
    }

    /// **Validates: Requirements 3.4, 3.5, 9.1, 9.2, 9.3, 9.4, 9.5, 9.7, 12.2, 12.3, 12.5**
    ///
    /// The metadata resolver cannot populate a user or log field from
    /// `Session_Metadata`.
    #[test]
    fn metadata_resolution_cannot_cross_sources(
        metadata in metadata(),
        source in prop::sample::select(&[FieldSource::User, FieldSource::Log]),
    ) {
        let field = StepField {
            id: "cross-source".to_owned(),
            label: "Cross source".to_owned(),
            field_type: FieldType::String,
            required: false,
            source: source.clone(),
            help: String::new(),
            unit: None,
            allowed: Vec::new(),
            min: None,
            max: None,
            metadata_pointer: None,
            selector: (source == FieldSource::Log).then(|| SELECTOR.to_owned()),
            value_pointer: (source == FieldSource::Log).then(|| "/data/value".to_owned()),
        };
        let validation = resolve_metadata_field(&field, &metadata);
        prop_assert!(!validation.is_valid());
        prop_assert!(validation.value.is_none());
        prop_assert!(validation.text.is_empty(), "metadata text must not leak into a foreign field");
        prop_assert_eq!(validation.stored_value(), Value::String(String::new()));
        let stored = validation.into_field_value();
        prop_assert_eq!(stored.provenance, expected_provenance(&source));
        prop_assert!(stored.reference.is_none());
        prop_assert_eq!(stored.value, Value::String(String::new()));
    }

    /// **Validates: Requirements 3.4, 3.5, 9.1, 9.2, 9.3, 9.4, 9.5, 9.7, 12.2, 12.3, 12.5**
    ///
    /// Log resolution uses only the declared selector and value pointer. The
    /// observation reference and layout-unverified state stay attached.
    #[test]
    fn log_resolution_uses_only_the_declared_selector_and_pointer(
        scenario in log_scenario(),
    ) {
        let LogScenario { field, reference, record } = scenario;
        let pointer = field.value_pointer.clone().expect("log pointer");
        let expected = record.pointer(&pointer).cloned();
        let validation = resolve_log_field(&field, &reference, &record);

        prop_assert_eq!(validation.provenance, Provenance::Log);
        prop_assert_eq!(validation.origin, ValueOrigin::LogObservation);
        prop_assert_eq!(validation.layout_unverified, reference.layout_unverified);
        prop_assert_eq!(&validation.reference, &Some(reference.clone()));

        if reference.selector != field.selector.clone().unwrap_or_default() {
            let selector_mismatch = validation.errors.iter().any(|error| matches!(
                error.kind,
                FieldValidationErrorKind::SelectorMismatch { .. }
            ));
            prop_assert!(selector_mismatch);
            prop_assert!(validation.value.is_none());
            prop_assert_eq!(validation.stored_value(), Value::String(String::new()));
            prop_assert!(!validation.source_is_coherent());
        } else if reference.records.is_empty() {
            let missing_reference = validation.errors.iter().any(|error| matches!(
                error.kind,
                FieldValidationErrorKind::MissingReference { .. }
            ));
            prop_assert!(missing_reference);
            prop_assert!(validation.value.is_none());
            prop_assert!(!validation.source_is_coherent());
        } else if let Some(expected) = expected {
            prop_assert_eq!(validation.source_value.as_ref(), Some(&expected));
            prop_assert_eq!(&validation.text, &source_text(&expected));
            prop_assert_eq!(&validation.unit, &field.unit);
            prop_assert!(validation.source_is_coherent());
            prop_assert_eq!(validation.stored_value(), expected.clone());
            let stored = validation.into_field_value();
            prop_assert_eq!(stored.provenance, Provenance::Log);
            prop_assert_eq!(stored.layout_unverified, reference.layout_unverified);
            prop_assert_eq!(stored.reference, Some(reference));
            prop_assert_eq!(stored.value, expected);
        } else {
            let missing_source = validation.errors.iter().any(|error| matches!(
                error.kind,
                FieldValidationErrorKind::MissingSourceValue { .. }
            ));
            prop_assert!(missing_source);
            prop_assert!(validation.source_value.is_none());
            prop_assert!(validation.value.is_none());
            prop_assert_eq!(validation.stored_value(), Value::String(String::new()));
            prop_assert!(validation.source_is_coherent());
        }
    }

    /// **Validates: Requirements 3.4, 3.5, 9.1, 9.2, 9.3, 9.4, 9.5, 9.7, 12.2, 12.3, 12.5**
    ///
    /// The log resolver cannot populate a user or metadata field from a
    /// `Session_Log` observation.
    #[test]
    fn log_resolution_cannot_cross_sources(
        source in prop::sample::select(&[FieldSource::User, FieldSource::Metadata]),
        layout_unverified in any::<bool>(),
    ) {
        let field = StepField {
            id: "cross-source".to_owned(),
            label: "Cross source".to_owned(),
            field_type: FieldType::String,
            required: false,
            source: source.clone(),
            help: String::new(),
            unit: None,
            allowed: Vec::new(),
            min: None,
            max: None,
            metadata_pointer: (source == FieldSource::Metadata).then(|| "/game_build".to_owned()),
            selector: None,
            value_pointer: None,
        };
        let reference = reference_with(
            SELECTOR.to_owned(),
            vec![ObservationRecordRef::new(42, 43, AT)],
            layout_unverified,
            false,
        );
        let record = json!({"data": {"value": "log value"}});
        let validation = resolve_log_field(&field, &reference, &record);
        prop_assert!(!validation.is_valid());
        prop_assert!(validation.value.is_none());
        prop_assert!(validation.text.is_empty(), "log text must not leak into a foreign field");
        prop_assert_eq!(validation.stored_value(), Value::String(String::new()));
        let stored = validation.into_field_value();
        prop_assert_eq!(stored.provenance, expected_provenance(&source));
        prop_assert!(stored.reference.is_none());
        prop_assert!(!stored.layout_unverified);
    }

    /// **Validates: Requirements 3.4, 3.5, 9.1, 9.2, 9.3, 9.4, 9.5, 9.7, 12.2, 12.3, 12.5**
    ///
    /// Expected user, metadata, and log values keep distinct provenance in a
    /// `StepRun`. A `Cross_Check` keeps its user-entered UI value separate from
    /// the log-derived probe value, rejects non-user UI sources, and leaves the
    /// outcome unselected until the user chooses it.
    #[test]
    fn expected_user_metadata_log_and_unresolved_values_stay_distinct(
        metadata in metadata(),
        user_text in "[A-Za-z0-9_.,:/+-][A-Za-z0-9 _.,:/+-]{0,31}",
        ui_value in any::<i64>(),
        capacity in 1i64..=100,
        layout_unverified in any::<bool>(),
    ) {
        let user_field = StepField {
            id: "exosuit.note".to_owned(),
            label: "User note".to_owned(),
            field_type: FieldType::String,
            required: true,
            source: FieldSource::User,
            help: String::new(),
            unit: None,
            allowed: Vec::new(),
            min: None,
            max: None,
            metadata_pointer: None,
            selector: None,
            value_pointer: None,
        };
        let metadata_validation = resolve_metadata_field(&distinct_metadata_field(), &metadata);
        prop_assert!(metadata_validation.is_valid());
        let reference = reference_with(
            SELECTOR.to_owned(),
            vec![ObservationRecordRef::new(42, 43, AT)],
            layout_unverified,
            true,
        );
        let record = json!({"data": {"capacity": capacity}});
        let log_validation = resolve_log_field(&distinct_log_field(), &reference, &record);
        prop_assert!(log_validation.is_valid(), "log value should validate: {:?}", log_validation.errors);
        let user_validation = validate_field(&user_field, FieldInput::user(user_text.clone()));
        prop_assert!(user_validation.is_valid());

        let mut step = StepRun::new("stable-world");
        prop_assert!(step.apply_field_validation(&user_validation, AT, None));
        prop_assert!(step.apply_field_validation(&metadata_validation, AT, None));
        prop_assert!(step.apply_field_validation(&log_validation, AT, None));
        prop_assert_eq!(step.fields.len(), 3);

        let user_stored = &step.fields["exosuit.note"];
        prop_assert_eq!(user_stored.provenance, Provenance::User);
        prop_assert!(user_stored.reference.is_none());
        prop_assert_eq!(&user_stored.value, &Value::String(user_text));

        let metadata_stored = &step.fields["session.game-build"];
        prop_assert_eq!(metadata_stored.provenance, Provenance::Metadata);
        prop_assert!(metadata_stored.reference.is_none());
        prop_assert_eq!(&metadata_stored.value, &Value::String(metadata.game_build.clone()));

        let log_stored = &step.fields["exosuit.capacity"];
        prop_assert_eq!(log_stored.provenance, Provenance::Log);
        prop_assert_eq!(&log_stored.value, &json!(capacity));
        prop_assert_eq!(log_stored.layout_unverified, layout_unverified);
        prop_assert_eq!(log_stored.reference.as_ref(), Some(&reference));

        // The Cross_Check UI side is user data; the probe side is log data.
        let prompt = iss_logic::companion_checklist::CrossCheckPrompt {
            id: "capacity".to_owned(),
            ui_prompt: "Read the capacity in the game UI.".to_owned(),
            probe_prompt: "Inspect the F6 capacity.".to_owned(),
            selector: SELECTOR.to_owned(),
            value_pointer: "/data/capacity".to_owned(),
            required_reference: true,
            outcomes: vec![
                "match".to_owned(),
                "mismatch".to_owned(),
                "unresolved".to_owned(),
                "not-observed".to_owned(),
            ],
        };
        let mut cross_check = CrossCheckRecord::from_prompt("cc-1".to_owned(), &prompt);
        cross_check
            .set_ui_value_from_user(AT, json!(ui_value), None)
            .expect("user UI value");
        cross_check
            .set_probe_value_from_record(&prompt, AT, &reference, &record, None)
            .expect("probe value");
        prop_assert_eq!(&cross_check.ui_value, &Some(json!(ui_value)));
        prop_assert_eq!(cross_check.ui_provenance, Provenance::User);
        prop_assert_eq!(&cross_check.probe_value, &Some(json!(capacity)));
        prop_assert_eq!(cross_check.reference.as_ref(), Some(&reference));
        prop_assert_eq!(cross_check.outcome, None);
        prop_assert_eq!(cross_check.assess(&prompt).outcome, None);

        let rejected = cross_check.set_ui_value(
            AT,
            json!(capacity),
            ValueOrigin::LogObservation,
            None,
        );
        prop_assert_eq!(
            rejected,
            Err(CrossCheckError::UiValueNotUser {
                origin: ValueOrigin::LogObservation
            })
        );
        prop_assert_eq!(&cross_check.ui_value, &Some(json!(ui_value)));
        prop_assert_eq!(cross_check.outcome, None);

        // A not-covered outcome stays a distinct gap, never a successful one.
        let mut gap_step = StepRun::new("unreachable");
        gap_step.set_status(AT, CompletionStatus::NotCovered, None);
        gap_step.set_not_covered_reason(
            AT,
            Some("required starting state unavailable".to_owned()),
            None,
        );
        gap_step.add_gap(Gap::new(
            "g-1".to_owned(),
            GapKind::NotCovered,
            "a reachable storage container".to_owned(),
        ));
        prop_assert_eq!(gap_step.status, CompletionStatus::NotCovered);
        prop_assert_ne!(gap_step.status, CompletionStatus::Complete);
        prop_assert_eq!(
            gap_step.not_covered_reason.as_deref(),
            Some("required starting state unavailable")
        );
        let has_not_covered_gap = gap_step
            .gaps
            .iter()
            .any(|gap| gap.kind == GapKind::NotCovered && !gap.resolved);
        prop_assert!(has_not_covered_gap);
    }
}
