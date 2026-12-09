// Feature: probe-workbench, Property 15: Checklist schema 2 round trip and source rejection
//! Property 15: schema-2 `Checklist_Definition` round trip and schema-1
//! derived-source rejection.
//!
//! Valid schema-2 definitions are generated with `user`, `metadata`, `log`,
//! `pipeline`, and `checker` fields. Printing to TOML and parsing must preserve
//! the complete definition and the derived, non-editable provenance of the two
//! schema-2 sources. A schema-1 copy declaring either derived source must be
//! rejected as a whole, with the offending field path and field id.

use std::collections::BTreeMap;

use iss_logic::companion_checklist::{
    ChecklistDefinition, ChecklistStep, DefinitionErrorKind, FieldSource, FieldType, Phase,
    SCHEMA_VERSION_1, SCHEMA_VERSION_2, Selector, SelectorGroup, StepField, parse_definition,
    to_toml_definition,
};
use proptest::prelude::*;

const FILE: &str = "generated/workbench-checklist.toml";
const CASES: u32 = 256;
const SELECTOR_ID: &str = "snapshot";
const USER_FIELD: usize = 0;
const PIPELINE_FIELD: usize = 3;
const CHECKER_FIELD: usize = 4;

/// Nonempty single-line text that survives TOML serialization unchanged.
fn text() -> impl Strategy<Value = String> {
    "[A-Za-z0-9][A-Za-z0-9 _.()/:+@#=-]{0,48}"
}

/// A stable identifier for names, Probe names, and field ids.
fn identifier() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_.-]{0,20}"
}

/// A valid non-empty RFC 6901 JSON Pointer.
fn pointer() -> impl Strategy<Value = String> {
    "/[a-z][a-z0-9_/-]{0,24}"
}

fn probe_list() -> impl Strategy<Value = Vec<String>> {
    prop::collection::btree_set(identifier(), 1..=3).prop_map(|probes| probes.into_iter().collect())
}

fn pipeline_step() -> impl Strategy<Value = String> {
    prop::sample::select(&["check", "test-probes", "dry-run", "real-run", "probe-check"])
        .prop_map(str::to_owned)
}

fn user_field() -> impl Strategy<Value = StepField> {
    (identifier(), text(), any::<bool>(), text()).prop_map(|(id, label, required, help)| {
        StepField {
            id: format!("user-{id}"),
            label,
            field_type: FieldType::String,
            required,
            source: FieldSource::User,
            help,
            unit: None,
            allowed: Vec::new(),
            min: None,
            max: None,
            metadata_pointer: None,
            selector: None,
            value_pointer: None,
        }
    })
}

fn metadata_field() -> impl Strategy<Value = StepField> {
    (identifier(), text(), any::<bool>(), text(), pointer()).prop_map(
        |(id, label, required, help, metadata_pointer)| StepField {
            id: format!("metadata-{id}"),
            label,
            field_type: FieldType::String,
            required,
            source: FieldSource::Metadata,
            help,
            unit: None,
            allowed: Vec::new(),
            min: None,
            max: None,
            metadata_pointer: Some(metadata_pointer),
            selector: None,
            value_pointer: None,
        },
    )
}

fn log_field() -> impl Strategy<Value = StepField> {
    (identifier(), text(), any::<bool>(), text(), pointer()).prop_map(
        |(id, label, required, help, value_pointer)| StepField {
            id: format!("log-{id}"),
            label,
            field_type: FieldType::Integer,
            required,
            source: FieldSource::Log,
            help,
            unit: None,
            allowed: Vec::new(),
            min: None,
            max: None,
            metadata_pointer: None,
            selector: Some(SELECTOR_ID.to_owned()),
            value_pointer: Some(value_pointer),
        },
    )
}

fn pipeline_field() -> impl Strategy<Value = StepField> {
    (
        identifier(),
        text(),
        any::<bool>(),
        text(),
        pipeline_step(),
        pointer(),
    )
        .prop_map(
            |(id, label, required, help, pipeline_step, value_pointer)| StepField {
                id: format!("pipeline-{id}"),
                label,
                field_type: FieldType::Enum,
                required,
                source: FieldSource::Pipeline {
                    pipeline_step,
                    value_pointer,
                },
                help,
                unit: None,
                allowed: vec!["passed".to_owned(), "failed".to_owned()],
                min: None,
                max: None,
                metadata_pointer: None,
                selector: None,
                value_pointer: None,
            },
        )
}

fn checker_field() -> impl Strategy<Value = StepField> {
    (identifier(), text(), any::<bool>(), text(), pointer()).prop_map(
        |(id, label, required, help, value_pointer)| StepField {
            id: format!("checker-{id}"),
            label,
            field_type: FieldType::Boolean,
            required,
            source: FieldSource::Checker { value_pointer },
            help,
            unit: None,
            allowed: Vec::new(),
            min: None,
            max: None,
            metadata_pointer: None,
            selector: None,
            value_pointer: None,
        },
    )
}

/// The fields are stored in a fixed order so rejection paths are exact.
fn fields() -> impl Strategy<Value = Vec<StepField>> {
    (
        user_field(),
        metadata_field(),
        log_field(),
        pipeline_field(),
        checker_field(),
    )
        .prop_map(|(user, metadata, log, pipeline, checker)| {
            vec![user, metadata, log, pipeline, checker]
        })
}

fn schema_2_definition() -> impl Strategy<Value = ChecklistDefinition> {
    (
        identifier(),
        1u32..=1_000,
        text(),
        probe_list(),
        text(),
        fields(),
    )
        .prop_map(|(name, version, title, probes, source, fields)| {
            let selector = Selector {
                label: "Snapshot completion".to_owned(),
                kind: "observation".to_owned(),
                probe: Some(probes[0].clone()),
                group: SelectorGroup::None,
                id_pointer: Some("/data/snapshot".to_owned()),
                context_pointers: Vec::new(),
                group_pointer: None,
                matches: Vec::new(),
                annotation: None,
            };
            ChecklistDefinition {
                schema: SCHEMA_VERSION_2,
                name,
                version,
                title,
                probes,
                source,
                selectors: BTreeMap::from([(SELECTOR_ID.to_owned(), selector)]),
                steps: vec![ChecklistStep {
                    id: "capture-baseline".to_owned(),
                    order: 100,
                    phase: Phase::Procedure,
                    title: "Capture the baseline".to_owned(),
                    instruction: "Record the generated baseline evidence.".to_owned(),
                    next_action: "Review the recorded evidence.".to_owned(),
                    source: "docs/testing/probe-sessions.md#future-probe".to_owned(),
                    expected: Vec::new(),
                    required_markers: 0,
                    observations: Vec::new(),
                    fields,
                    screenshots: Vec::new(),
                    cross_checks: Vec::new(),
                    allow_not_covered: false,
                }],
            }
        })
}

fn serialized(definition: &ChecklistDefinition) -> String {
    to_toml_definition(definition).expect("generated definition serializes")
}

/// Build a schema-1 definition with one original field and one derived field
/// at index 1, so each schema-2 source is rejected independently.
fn schema_1_with_derived_field(
    definition: &ChecklistDefinition,
    derived_index: usize,
) -> (ChecklistDefinition, StepField) {
    let mut rejected = definition.clone();
    rejected.schema = SCHEMA_VERSION_1;
    let derived = rejected.steps[0].fields[derived_index].clone();
    rejected.steps[0].fields = vec![
        rejected.steps[0].fields[USER_FIELD].clone(),
        derived.clone(),
    ];
    (rejected, derived)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 22.1, 22.3, 22.4, 22.5**
    #[test]
    fn checklist_schema_2_round_trips_and_schema_1_rejects_derived_sources(
        definition in schema_2_definition(),
    ) {
        // Requirement 22.1 and 22.4: every schema-2 definition, including both
        // derived sources, survives a real TOML print/parse round trip.
        let rendered = serialized(&definition);
        let reparsed = parse_definition(FILE, &rendered)
            .expect("generated schema-2 definition is valid");

        prop_assert_eq!(&reparsed, &definition);
        prop_assert_eq!(reparsed.schema, SCHEMA_VERSION_2);
        prop_assert!(rendered.contains("source = \"pipeline\""));
        prop_assert!(rendered.contains("pipeline_step = "));
        prop_assert!(rendered.contains("source = \"checker\""));

        let pipeline = &reparsed.steps[0].fields[PIPELINE_FIELD];
        let is_pipeline = matches!(
            &pipeline.source,
            FieldSource::Pipeline { pipeline_step, value_pointer }
                if !pipeline_step.is_empty() && !value_pointer.is_empty()
        );
        prop_assert!(is_pipeline);
        let checker = &reparsed.steps[0].fields[CHECKER_FIELD];
        let is_checker = matches!(
            &checker.source,
            FieldSource::Checker { value_pointer } if !value_pointer.is_empty()
        );
        prop_assert!(is_checker);

        // Requirement 22.5: both derived fields remain derived and cannot be
        // treated as user-editable or user-entered values after reparsing.
        let derived: Vec<&StepField> = reparsed.steps[0]
            .fields
            .iter()
            .filter(|field| field.source.requires_schema_2())
            .collect();
        prop_assert_eq!(derived.len(), 2);
        for field in derived {
            prop_assert!(field.source.is_derived());
            prop_assert!(!field.source.is_user_editable());
            prop_assert!(field.source.requires_schema_2());
            prop_assert!(field.metadata_pointer.is_none());
            prop_assert!(field.selector.is_none());
            prop_assert!(field.value_pointer.is_none());
        }

        let rendered_again = serialized(&reparsed);
        prop_assert_eq!(&rendered_again, &rendered);

        // Requirement 22.3: each derived source is independently rejected
        // under schema 1, naming the field and the source that requires v2.
        for derived_index in [PIPELINE_FIELD, CHECKER_FIELD] {
            let (rejected, field) = schema_1_with_derived_field(&definition, derived_index);
            let rejected_toml = serialized(&rejected);
            let error = parse_definition(FILE, &rejected_toml)
                .expect_err("schema-1 derived source must be rejected");
            prop_assert_eq!(error.file(), FILE);
            prop_assert_eq!(error.name(), rejected.name.as_str());
            prop_assert_eq!(error.field(), "steps[0].fields[1].source");

            let DefinitionErrorKind::InvalidValue { reason } = error.kind() else {
                return Err(TestCaseError::fail(format!(
                    "unexpected schema-1 rejection kind: {error}"
                )));
            };
            prop_assert!(reason.contains(&field.id), "reason was {reason:?}");
            prop_assert!(
                reason.contains(field.source.as_str()),
                "reason was {reason:?}"
            );
            prop_assert!(
                reason.contains("requires schema 2"),
                "reason was {reason:?}"
            );
            prop_assert!(
                error.to_string().contains(&field.id),
                "error must name the field: {error}"
            );
        }
    }
}
