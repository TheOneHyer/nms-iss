// Feature: probe-session-companion, Property 1: Checklist definition round trip and whole rejection
//! Property test for the schema-1 `Checklist_Definition` TOML round trip and
//! all-or-nothing rejection.
//!
//! Valid definitions are generated as model values, rendered by the real TOML
//! serializer, and loaded by the real parser. Rejection cases apply one invalid
//! mutation to a valid definition and assert that loading returns no partial
//! definition and reports the file, definition name, and offending field.

use iss_logic::companion_checklist::{
    CROSS_CHECK_OUTCOMES, ChecklistDefinition, ChecklistStep, CrossCheckPrompt,
    DefinitionErrorKind, DefinitionId, FieldSource, FieldType, MatchRule, ObservationSpec, Phase,
    RECORD_KINDS, SCHEMA_VERSION, ScreenshotPrompt, Selector, SelectorGroup, StepField,
    parse_definition, sha256_hex, to_toml_definition,
};
use iss_logic::companion_run::RunRecord;
use proptest::prelude::*;

const FILE: &str = "generated/probe-checklist.toml";
const RUN_ID: &str = "20261207T000000Z-0001";
const SESSION_ID: &str = "20261207T000000Z-0001";
const CREATED_AT: &str = "2026-12-07T00:00:00Z";

/// A nonempty, single-line text value that survives TOML serialization.
fn text() -> impl Strategy<Value = String> {
    "[A-Za-z0-9][A-Za-z0-9 _.()/:+@#=-]{0,64}"
}

/// A stable id used for definitions, steps, fields, selectors, and prompts.
fn identifier() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_.-]{0,20}"
}

fn probe_name() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_]{0,16}"
}

/// A valid nonempty RFC 6901 JSON Pointer.
fn pointer() -> impl Strategy<Value = String> {
    "/[a-z][a-z0-9_/-]{0,24}"
}

/// A scalar literal accepted by selector match rules and expected ids.
fn literal() -> impl Strategy<Value = toml::Value> {
    prop_oneof![
        text().prop_map(toml::Value::String),
        any::<i64>().prop_map(toml::Value::Integer),
        any::<bool>().prop_map(toml::Value::Boolean),
        (-1_000_000i32..=1_000_000).prop_map(|value| toml::Value::Float(f64::from(value) / 4.0)),
    ]
}

/// Exactly one of `equals` or `exists = true`.
fn match_value() -> impl Strategy<Value = (Option<toml::Value>, Option<bool>)> {
    prop_oneof![
        literal().prop_map(|value| (Some(value), None)),
        Just((None, Some(true))),
    ]
}

fn probe_list() -> impl Strategy<Value = Vec<String>> {
    prop::collection::btree_set(probe_name(), 1..=3).prop_map(|probes| probes.into_iter().collect())
}

fn selector_body(probes: Vec<String>) -> impl Strategy<Value = Selector> {
    (
        text(),
        prop::sample::select(&RECORD_KINDS).prop_map(str::to_owned),
        prop::option::of(prop::sample::select(probes)),
        prop::sample::select(&[
            SelectorGroup::None,
            SelectorGroup::MarkerInterval,
            SelectorGroup::Field,
        ]),
        prop::option::of(pointer()),
        prop::collection::btree_set(pointer(), 0..=3)
            .prop_map(|pointers| pointers.into_iter().collect::<Vec<_>>()),
        pointer(),
        prop::collection::btree_map(pointer(), match_value(), 0..=3),
    )
        .prop_map(
            |(label, kind, probe, group, id_pointer, context_pointers, field_pointer, matches)| {
                let group_pointer = match group {
                    SelectorGroup::Field => Some(field_pointer),
                    SelectorGroup::None | SelectorGroup::MarkerInterval => None,
                };
                let matches = matches
                    .into_iter()
                    .map(|(pointer, (equals, exists))| MatchRule {
                        pointer,
                        equals,
                        exists,
                    })
                    .collect();
                Selector {
                    label,
                    kind,
                    probe,
                    group,
                    id_pointer,
                    context_pointers,
                    group_pointer,
                    matches,
                    annotation: None,
                }
            },
        )
}

fn field_body(selector_ids: Vec<String>) -> impl Strategy<Value = StepField> {
    (
        text(),
        prop::sample::select(&[
            FieldType::String,
            FieldType::Text,
            FieldType::Integer,
            FieldType::Number,
            FieldType::Boolean,
            FieldType::Enum,
            FieldType::Timestamp,
        ]),
        any::<bool>(),
        prop::sample::select(&[FieldSource::User, FieldSource::Metadata, FieldSource::Log]),
        text(),
        prop::option::of(text()),
        prop::collection::btree_set(text(), 1..=4),
        prop::option::of(-1_000i32..=1_000),
        prop::option::of(-1_000i32..=1_000),
        pointer(),
        prop::sample::select(selector_ids),
        pointer(),
    )
        .prop_map(
            |(
                label,
                field_type,
                required,
                source,
                help,
                unit,
                allowed_values,
                min_candidate,
                max_candidate,
                metadata_pointer,
                selector,
                value_pointer,
            )| {
                let allowed = if field_type == FieldType::Enum {
                    allowed_values.into_iter().collect()
                } else {
                    Vec::new()
                };
                let (min, max) = if field_type.is_numeric() {
                    match (min_candidate, max_candidate) {
                        (Some(a), Some(b)) if a > b => (Some(f64::from(b)), Some(f64::from(a))),
                        (min, max) => (min.map(f64::from), max.map(f64::from)),
                    }
                } else {
                    (None, None)
                };
                let (metadata_pointer, selector, value_pointer) = match &source {
                    FieldSource::User => (None, None, None),
                    FieldSource::Metadata => (Some(metadata_pointer), None, None),
                    FieldSource::Log => (None, Some(selector), Some(value_pointer)),
                    FieldSource::Pipeline { .. } | FieldSource::Checker { .. } => {
                        (None, None, None)
                    }
                };
                StepField {
                    id: String::new(),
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
                }
            },
        )
}

fn observation_body(selector_ids: Vec<String>) -> impl Strategy<Value = ObservationSpec> {
    (
        prop::sample::select(selector_ids),
        0u32..=3,
        prop::option::of(literal()),
    )
        .prop_map(|(selector, min_count, expected_id)| ObservationSpec {
            selector,
            min_count,
            expected_id,
        })
}

fn screenshot_body(selector_ids: Vec<String>) -> impl Strategy<Value = ScreenshotPrompt> {
    (text(), prop::sample::select(selector_ids), any::<bool>()).prop_map(
        |(prompt, association, required)| ScreenshotPrompt {
            id: String::new(),
            prompt,
            association,
            required,
        },
    )
}

fn cross_check_body(selector_ids: Vec<String>) -> impl Strategy<Value = CrossCheckPrompt> {
    (
        text(),
        text(),
        prop::sample::select(selector_ids),
        pointer(),
        any::<bool>(),
        0usize..CROSS_CHECK_OUTCOMES.len(),
    )
        .prop_map(
            |(ui_prompt, probe_prompt, selector, value_pointer, required_reference, rotation)| {
                let mut outcomes: Vec<String> = CROSS_CHECK_OUTCOMES
                    .iter()
                    .map(|outcome| (*outcome).to_owned())
                    .collect();
                outcomes.rotate_left(rotation);
                CrossCheckPrompt {
                    id: String::new(),
                    ui_prompt,
                    probe_prompt,
                    selector,
                    value_pointer,
                    required_reference,
                    outcomes,
                }
            },
        )
}

fn phase() -> impl Strategy<Value = Phase> {
    prop::sample::select(&[
        Phase::Preflight,
        Phase::Procedure,
        Phase::PersistenceSave,
        Phase::PersistenceReload,
        Phase::PersistenceDump,
        Phase::PersistenceCompare,
    ])
}

#[derive(Debug, Clone)]
struct StepBody {
    phase: Phase,
    title: String,
    instruction: String,
    next_action: String,
    source: String,
    expected: Vec<String>,
    required_markers: u32,
    observations: Vec<ObservationSpec>,
    fields: Vec<StepField>,
    screenshots: Vec<ScreenshotPrompt>,
    cross_checks: Vec<CrossCheckPrompt>,
    allow_not_covered: bool,
}

impl StepBody {
    fn into_step(self, id: String, order: u32) -> ChecklistStep {
        ChecklistStep {
            id,
            order,
            phase: self.phase,
            title: self.title,
            instruction: self.instruction,
            next_action: self.next_action,
            source: self.source,
            expected: self.expected,
            required_markers: self.required_markers,
            observations: self.observations,
            fields: self.fields,
            screenshots: self.screenshots,
            cross_checks: self.cross_checks,
            allow_not_covered: self.allow_not_covered,
        }
    }
}

fn step_body(selector_ids: Vec<String>) -> impl Strategy<Value = StepBody> {
    (
        phase(),
        text(),
        text(),
        text(),
        text(),
        prop::collection::vec(text(), 0..=3),
        0u32..=3,
        prop::collection::vec(observation_body(selector_ids.clone()), 1..=2),
        prop::collection::btree_map(identifier(), field_body(selector_ids.clone()), 2..=3)
            .prop_map(|fields| {
                fields
                    .into_iter()
                    .map(|(id, mut field)| {
                        field.id = id;
                        field
                    })
                    .collect::<Vec<_>>()
            }),
        prop::collection::btree_map(identifier(), screenshot_body(selector_ids.clone()), 0..=2)
            .prop_map(|screenshots| {
                screenshots
                    .into_iter()
                    .map(|(id, mut screenshot)| {
                        screenshot.id = id;
                        screenshot
                    })
                    .collect::<Vec<_>>()
            }),
        prop::collection::btree_map(identifier(), cross_check_body(selector_ids), 0..=2).prop_map(
            |cross_checks| {
                cross_checks
                    .into_iter()
                    .map(|(id, mut cross_check)| {
                        cross_check.id = id;
                        cross_check
                    })
                    .collect::<Vec<_>>()
            },
        ),
        any::<bool>(),
    )
        .prop_map(
            |(
                phase,
                title,
                instruction,
                next_action,
                source,
                expected,
                required_markers,
                observations,
                fields,
                screenshots,
                cross_checks,
                allow_not_covered,
            )| StepBody {
                phase,
                title,
                instruction,
                next_action,
                source,
                expected,
                required_markers,
                observations,
                fields,
                screenshots,
                cross_checks,
                allow_not_covered,
            },
        )
}

/// A valid schema-1 definition with at least one selector, two steps, and two
/// fields per step, so every rejection mutation has a target.
fn definition_strategy() -> impl Strategy<Value = ChecklistDefinition> {
    (identifier(), 1u32..=1_000, text(), probe_list(), text())
        .prop_flat_map(|(name, version, title, probes, source)| {
            let selectors =
                prop::collection::btree_map(identifier(), selector_body(probes.clone()), 1..=3);
            (Just((name, version, title, probes, source)), selectors)
        })
        .prop_flat_map(|((name, version, title, probes, source), selectors)| {
            let selector_ids: Vec<String> = selectors.keys().cloned().collect();
            let steps = prop::collection::btree_map(identifier(), step_body(selector_ids), 2..=4)
                .prop_map(|steps| {
                    steps
                        .into_iter()
                        .enumerate()
                        .map(|(index, (id, body))| {
                            body.into_step(id, u32::try_from(index + 1).unwrap_or(u32::MAX) * 10)
                        })
                        .collect::<Vec<_>>()
                });
            (
                Just((name, version, title, probes, source, selectors)),
                steps,
            )
        })
        .prop_map(
            |((name, version, title, probes, source, selectors), steps)| ChecklistDefinition {
                schema: SCHEMA_VERSION,
                name,
                version,
                title,
                probes,
                source,
                selectors,
                steps,
            },
        )
}

#[derive(Debug, Clone, Copy)]
enum Rejection {
    UnsupportedSchema,
    DuplicateStepId,
    DuplicateFieldId,
    MissingStepProperty,
    InvalidPhase,
    InvalidSelectorKind,
    InvalidSelectorPointer,
    UnknownSelectorReference,
    MalformedField,
    MalformedToml,
}

fn rejection() -> impl Strategy<Value = Rejection> {
    prop::sample::select(&[
        Rejection::UnsupportedSchema,
        Rejection::DuplicateStepId,
        Rejection::DuplicateFieldId,
        Rejection::MissingStepProperty,
        Rejection::InvalidPhase,
        Rejection::InvalidSelectorKind,
        Rejection::InvalidSelectorPointer,
        Rejection::UnknownSelectorReference,
        Rejection::MalformedField,
        Rejection::MalformedToml,
    ])
}

fn serialized(definition: &ChecklistDefinition) -> String {
    to_toml_definition(definition).expect("generated definition serializes")
}

fn toml_value(definition: &ChecklistDefinition) -> toml::Value {
    toml::from_str(&serialized(definition)).expect("serialized definition is a TOML value")
}

fn first_selector_id(definition: &ChecklistDefinition) -> String {
    definition
        .selectors
        .keys()
        .next()
        .expect("at least one selector")
        .clone()
}

fn first_step_mut(value: &mut toml::Value) -> &mut toml::map::Map<String, toml::Value> {
    value
        .get_mut("steps")
        .and_then(toml::Value::as_array_mut)
        .and_then(|steps| steps.first_mut())
        .and_then(toml::Value::as_table_mut)
        .expect("first step is a table")
}

/// The offending field the loader should report for each rejection.
fn expected_field(definition: &ChecklistDefinition, rejection: Rejection) -> String {
    match rejection {
        Rejection::UnsupportedSchema => "schema".to_owned(),
        Rejection::DuplicateStepId => "steps[1].id".to_owned(),
        Rejection::DuplicateFieldId => "steps[0].fields[1].id".to_owned(),
        Rejection::MissingStepProperty => "steps[0].title".to_owned(),
        Rejection::InvalidPhase => "phase".to_owned(),
        Rejection::InvalidSelectorKind => {
            format!("selectors.{}.kind", first_selector_id(definition))
        }
        Rejection::InvalidSelectorPointer => {
            format!("selectors.{}.id_pointer", first_selector_id(definition))
        }
        Rejection::UnknownSelectorReference => "steps[0].observations[0].selector".to_owned(),
        Rejection::MalformedField => "order".to_owned(),
        Rejection::MalformedToml => String::new(),
    }
}

/// Applies the generated rejection to a valid definition and returns TOML
/// that must be rejected as a whole.
fn rejected_toml(definition: &ChecklistDefinition, rejection: Rejection) -> String {
    let mut changed = definition.clone();
    match rejection {
        Rejection::UnsupportedSchema => {
            changed.schema = SCHEMA_VERSION + 1;
            serialized(&changed)
        }
        Rejection::DuplicateStepId => {
            let id = changed.steps[0].id.clone();
            changed.steps[1].id = id;
            serialized(&changed)
        }
        Rejection::DuplicateFieldId => {
            let id = changed.steps[0].fields[0].id.clone();
            changed.steps[0].fields[1].id = id;
            serialized(&changed)
        }
        Rejection::MissingStepProperty => {
            let mut value = toml_value(&changed);
            first_step_mut(&mut value).remove("title");
            toml::to_string(&value).expect("mutated TOML value serializes")
        }
        Rejection::InvalidPhase => {
            let mut value = toml_value(&changed);
            first_step_mut(&mut value)
                .insert("phase".to_owned(), toml::Value::String("bogus".to_owned()));
            toml::to_string(&value).expect("mutated TOML value serializes")
        }
        Rejection::InvalidSelectorKind => {
            let id = first_selector_id(&changed);
            changed
                .selectors
                .get_mut(&id)
                .expect("selector exists")
                .kind = String::from("not-a-record-kind");
            serialized(&changed)
        }
        Rejection::InvalidSelectorPointer => {
            let id = first_selector_id(&changed);
            changed
                .selectors
                .get_mut(&id)
                .expect("selector exists")
                .id_pointer = Some(String::from("data/no-leading-slash"));
            serialized(&changed)
        }
        Rejection::UnknownSelectorReference => {
            changed.steps[0].observations[0].selector = String::from("missing selector!");
            serialized(&changed)
        }
        Rejection::MalformedField => {
            let mut value = toml_value(&changed);
            first_step_mut(&mut value).insert(
                "order".to_owned(),
                toml::Value::Array(vec![toml::Value::Integer(1)]),
            );
            toml::to_string(&value).expect("mutated TOML value serializes")
        }
        Rejection::MalformedToml => {
            let mut text = serialized(&changed);
            text.push_str("\n[[[this is not valid TOML");
            text
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 3.1, 3.2, 3.3, 3.4, 3.6, 3.7, 3.9, 3.11, 10.6**
    ///
    /// A valid definition rendered as TOML and parsed again is unchanged,
    /// including its selectors, steps, fields, prompts, and evidence policy.
    /// Its `DefinitionId` and SHA-256 are stable over the exact file bytes.
    #[test]
    fn checklist_definition_round_trips_through_toml(
        definition in definition_strategy(),
    ) {
        let rendered = serialized(&definition);
        let reparsed = parse_definition(FILE, &rendered)
            .expect("generated schema-1 definition is valid");

        prop_assert_eq!(&reparsed, &definition);
        prop_assert_eq!(reparsed.schema, SCHEMA_VERSION);
        prop_assert_eq!(&reparsed.name, &definition.name);
        prop_assert_eq!(reparsed.version, definition.version);
        prop_assert_eq!(&reparsed.probes, &definition.probes);
        prop_assert_eq!(&reparsed.selectors, &definition.selectors);
        prop_assert_eq!(reparsed.steps.len(), definition.steps.len());

        for (actual, expected) in reparsed.steps.iter().zip(&definition.steps) {
            prop_assert_eq!(actual, expected);
            prop_assert_eq!(
                actual.evidence_policy(),
                expected.evidence_policy(),
                "completion policy must survive the round trip"
            );
        }

        // The serializer is deterministic, so the re-rendered bytes and the
        // identity derived from them are stable.
        let rendered_again = serialized(&reparsed);
        prop_assert_eq!(&rendered_again, &rendered);

        let id = DefinitionId::from_definition(&definition, rendered.as_bytes());
        let reparsed_id = DefinitionId::from_definition(&reparsed, rendered_again.as_bytes());
        prop_assert_eq!(&reparsed_id, &id);
        prop_assert!(id.matches(&reparsed_id));
        prop_assert_eq!(&id.name, &definition.name);
        prop_assert_eq!(id.version, definition.version);
        prop_assert_eq!(id.schema, SCHEMA_VERSION);
        prop_assert_eq!(id.sha256.len(), 64);
        prop_assert_eq!(&id.sha256, &sha256_hex(rendered.as_bytes()));
        prop_assert_eq!(&definition.id(rendered.as_bytes()), &id);
    }

    /// **Validates: Requirements 3.1, 3.2, 3.3, 3.4, 3.6, 3.7, 3.9, 3.11, 10.6**
    ///
    /// A definition with an unsupported schema, duplicate step/field id,
    /// missing required property, invalid selector, invalid phase, or malformed
    /// field/TOML is rejected as a whole with file, name, and field context.
    #[test]
    fn invalid_checklist_definition_is_rejected_whole(
        definition in definition_strategy(),
        rejection in rejection(),
    ) {
        // The mutation must be the only reason the definition is rejected.
        prop_assert!(parse_definition(FILE, serialized(&definition)).is_ok());

        let text = rejected_toml(&definition, rejection);
        let expected_name = definition.name.clone();
        let expected_field = expected_field(&definition, rejection);
        let result = parse_definition(FILE, &text);
        let Err(error) = result else {
            panic!("invalid definition must not yield a partial value");
        };

        prop_assert_eq!(error.file(), FILE);
        prop_assert!(
            error.to_string().contains(FILE),
            "error must name the definition location: {error}"
        );

        let is_malformed_toml = matches!(rejection, Rejection::MalformedToml);
        if is_malformed_toml {
            // A syntax failure cannot read the name from the document, but the
            // whole definition is still rejected with the file context.
            let is_toml_error = matches!(error.kind(), DefinitionErrorKind::Toml { .. });
            prop_assert!(is_toml_error);
            prop_assert!(error.to_string().contains("<unknown>"));
            prop_assert!(
                !error.field().is_empty(),
                "malformed TOML must still carry field/location context: {error}"
            );
            return Ok(());
        }

        prop_assert_eq!(error.name(), expected_name);
        prop_assert!(
            !error.field().is_empty(),
            "error must identify the offending field: {error}"
        );
        prop_assert!(
            error.field().contains(&expected_field),
            "expected field containing {expected_field:?}, got {:?} in {error}",
            error.field()
        );

        let kind_matches = match rejection {
            Rejection::UnsupportedSchema => matches!(
                error.kind(),
                DefinitionErrorKind::UnsupportedSchema { found }
                    if *found == SCHEMA_VERSION + 1
            ),
            Rejection::DuplicateStepId => {
                matches!(error.kind(), DefinitionErrorKind::DuplicateStepId { .. })
            }
            Rejection::DuplicateFieldId => {
                matches!(error.kind(), DefinitionErrorKind::DuplicateFieldId { .. })
            }
            Rejection::MissingStepProperty
            | Rejection::InvalidPhase
            | Rejection::MalformedField => {
                matches!(error.kind(), DefinitionErrorKind::Toml { .. })
            }
            Rejection::InvalidSelectorKind => {
                matches!(error.kind(), DefinitionErrorKind::InvalidSelector { .. })
            }
            Rejection::InvalidSelectorPointer => {
                matches!(error.kind(), DefinitionErrorKind::InvalidPointer { .. })
            }
            Rejection::UnknownSelectorReference => {
                matches!(error.kind(), DefinitionErrorKind::UnknownSelector { .. })
            }
            Rejection::MalformedToml => unreachable!("handled above"),
        };
        prop_assert!(kind_matches, "unexpected rejection kind: {error}");
    }

    /// **Validates: Requirements 3.1, 3.2, 3.3, 3.4, 3.6, 3.7, 3.9, 3.11, 10.6**
    ///
    /// Resuming an old Run_Record is allowed only when the checklist name,
    /// version, schema, and content hash all match the stored identity.
    #[test]
    fn checklist_resume_requires_complete_identity_match(
        definition in definition_strategy(),
    ) {
        let rendered = serialized(&definition);
        let id = DefinitionId::from_definition(&definition, rendered.as_bytes());
        let record = RunRecord::new(
            RUN_ID,
            SESSION_ID,
            id.clone(),
            definition.probes[0].clone(),
            "0.1.0",
            CREATED_AT,
        );
        prop_assert!(record.checklist.matches(&id));

        let mut renamed = definition.clone();
        renamed.name = format!("{}-renamed", definition.name);
        let renamed_id =
            DefinitionId::from_definition(&renamed, serialized(&renamed).as_bytes());
        prop_assert!(!record.checklist.matches(&renamed_id));

        let mut versioned = definition.clone();
        versioned.version += 1;
        let versioned_id =
            DefinitionId::from_definition(&versioned, serialized(&versioned).as_bytes());
        prop_assert!(!record.checklist.matches(&versioned_id));

        let schema_changed = DefinitionId {
            schema: id.schema + 1,
            ..id.clone()
        };
        prop_assert!(!record.checklist.matches(&schema_changed));

        // Same name/version/schema but different content is not resumable.
        let mut changed_bytes = rendered.into_bytes();
        changed_bytes.push(b'\n');
        let content_changed = DefinitionId::from_definition(&definition, &changed_bytes);
        prop_assert_eq!(&content_changed.name, &id.name);
        prop_assert_eq!(content_changed.version, id.version);
        prop_assert_eq!(content_changed.schema, id.schema);
        prop_assert_ne!(&content_changed.sha256, &id.sha256);
        prop_assert!(!record.checklist.matches(&content_changed));
    }
}
