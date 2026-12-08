// Feature: probe-session-companion, Property 14: Cross_Check outcomes are user-selected and discrepancies stay visible
//! Property 14: `Cross_Check` outcomes are user-selected and discrepancies stay visible
//!
//! **Validates: Requirements 12.1, 12.4, 12.6, 12.7, 13.6, 13.8**
//!
//! Generated `Cross_Check` scenarios vary the exact prompt wording, user UI
//! value, probe value/reference, layout-unverified state, discrepancy note,
//! and user-selected outcome. They exercise only the pure `iss-logic` model:
//! no I/O, game, GUI, or mocking is involved.
//!
//! Equal values, unequal values, a later contradicting `Session_Log` value, and
//! a missing or layout-unverified observation must never select an outcome.
//! The user's explicit choice is the only outcome source. Current assessments,
//! revision history, and a serialized/reloaded `Run_Record` must all retain
//! the wording, values, references, timestamp, and visible discrepancy, while
//! the serialized record contains no automatic checker, `Confidence_Tag`, or
//! `Fact_Entry` claim.

use iss_logic::companion_checklist::{CROSS_CHECK_OUTCOMES, CrossCheckPrompt};
use iss_logic::companion_run::{
    CrossCheckError, CrossCheckOutcome, CrossCheckRecord, MarkerReference, ObservationRecordRef,
    ObservationReference, ProbeCheckStatus, Provenance, RunRecord, StepRun, ValueOrigin,
    find_forbidden_claim_key, validate_cross_check,
};
use proptest::prelude::*;
use serde_json::Value;

const CASES: u32 = 256;
const SESSION_ID: &str = "20261206T150000Z-3fa2";
const RUN_ID: &str = "20261206T151000.123Z-1234-0";
const PROBE: &str = "inventory_layout";
const STEP_ID: &str = "stable-world-baseline";
const SELECTOR: &str = "inventory_snapshot";
const AT_UI: &str = "2026-12-06T15:00:00Z";
const AT_PROBE: &str = "2026-12-06T15:01:00Z";
const AT_OUTCOME: &str = "2026-12-06T15:02:00Z";
const AT_LATER: &str = "2026-12-06T15:03:00Z";
const AT_NOTE: &str = "2026-12-06T15:04:00Z";

#[derive(Debug, Clone)]
struct ReferencePlan {
    present: bool,
    reference: ObservationReference,
}

#[derive(Debug, Clone)]
struct Scenario {
    prompt: CrossCheckPrompt,
    ui_value: Value,
    initial_probe_value: Value,
    later_probe_value: Value,
    origin: ValueOrigin,
    initial_reference: Option<ObservationReference>,
    later_reference: ObservationReference,
    outcome: CrossCheckOutcome,
    note: String,
}

impl Scenario {
    fn discrepancy_note(&self) -> String {
        format!(
            "{} | UI {} | probe {}",
            self.note,
            value_label(&self.ui_value),
            value_label(&self.later_probe_value)
        )
    }
}

fn value_label(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn scalar_value() -> impl Strategy<Value = Value> {
    prop_oneof![
        any::<i64>().prop_map(Value::from),
        "[a-z0-9 ]{0,16}".prop_map(Value::String),
        any::<bool>().prop_map(Value::Bool),
    ]
}

fn different_value(value: &Value) -> Value {
    match value {
        Value::Bool(boolean) => Value::Bool(!boolean),
        Value::Number(number) => {
            let value = number.as_i64().unwrap_or(0);
            Value::from(value.checked_add(1).unwrap_or_else(|| value - 1))
        }
        Value::String(text) => Value::String(format!("{text} (later)")),
        _ => Value::String("later".to_owned()),
    }
}

/// Half the cases use equal UI/probe values; the other half deliberately use
/// unequal values. In both, the later observation is always different.
fn value_pair() -> impl Strategy<Value = (Value, Value)> {
    (scalar_value(), scalar_value(), any::<bool>()).prop_map(|(first, second, equal)| {
        if equal {
            (first.clone(), first)
        } else if first == second {
            let different = different_value(&first);
            (first, different)
        } else {
            (first, second)
        }
    })
}

fn identifier() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_.-]{0,24}"
}

fn wording() -> impl Strategy<Value = String> {
    "[A-Za-z0-9 ?.,:/+()-]{1,80}"
}

fn prompt_strategy() -> impl Strategy<Value = CrossCheckPrompt> {
    (
        identifier(),
        wording(),
        wording(),
        identifier(),
        prop::sample::select(&["/data/capacity", "/data/value", "/data/count"]),
        any::<bool>(),
    )
        .prop_map(
            |(id, ui_prompt, probe_prompt, selector, value_pointer, required_reference)| {
                CrossCheckPrompt {
                    id,
                    ui_prompt,
                    probe_prompt,
                    selector,
                    value_pointer: (*value_pointer).to_owned(),
                    required_reference,
                    outcomes: CROSS_CHECK_OUTCOMES
                        .iter()
                        .map(|outcome| (*outcome).to_owned())
                        .collect(),
                }
            },
        )
}

fn observation_record() -> impl Strategy<Value = ObservationRecordRef> {
    (1u64..1_000_000, 0u64..1_000_000, any::<bool>()).prop_map(|(seq, id, with_id)| {
        let mut record = ObservationRecordRef::new(
            seq,
            usize::try_from(seq).unwrap_or(usize::MAX).saturating_add(1),
            format!("2026-12-06T15:02:{:02}.{:03}Z", seq % 60, id % 1_000),
        )
        .with_context("/data/snapshot", id);
        if with_id {
            record = record.with_id(id);
        }
        record
    })
}

fn reference_plan() -> impl Strategy<Value = ReferencePlan> {
    (
        any::<bool>(),
        any::<bool>(),
        prop::collection::vec(observation_record(), 1..=3),
        any::<bool>(),
        0u64..1_000_000,
    )
        .prop_map(
            |(present, layout_unverified, records, has_marker, marker_number)| {
                let mut reference =
                    ObservationReference::new(SESSION_ID, SELECTOR, PROBE, "observation")
                        .with_layout_unverified(layout_unverified);
                for record in records {
                    reference = reference.with_record(record);
                }
                if has_marker {
                    let marker_seq = reference.records[0].seq.saturating_sub(1);
                    let marker_line = reference.records[0].line.saturating_sub(1);
                    reference = reference.with_marker(MarkerReference::new(
                        marker_seq,
                        marker_line,
                        marker_number,
                    ));
                }
                ReferencePlan { present, reference }
            },
        )
}

fn outcome() -> impl Strategy<Value = CrossCheckOutcome> {
    prop::sample::select(&[
        CrossCheckOutcome::Match,
        CrossCheckOutcome::Mismatch,
        CrossCheckOutcome::Unresolved,
        CrossCheckOutcome::NotObserved,
    ])
}

fn origin() -> impl Strategy<Value = ValueOrigin> {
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

fn note_text() -> impl Strategy<Value = String> {
    "[A-Za-z0-9 .,;:/()+-]{1,48}"
}

fn scenario() -> impl Strategy<Value = Scenario> {
    (
        prompt_strategy(),
        value_pair(),
        origin(),
        reference_plan(),
        reference_plan(),
        outcome(),
        note_text(),
    )
        .prop_map(
            |(prompt, (ui_value, initial_probe_value), origin, initial, later, outcome, note)| {
                let later_probe_value = different_value(&ui_value);
                let mut later_reference = later.reference;
                later_reference.selector.clone_from(&prompt.selector);
                let initial_reference = if initial.present {
                    let mut reference = initial.reference;
                    reference.selector.clone_from(&prompt.selector);
                    Some(reference)
                } else {
                    None
                };
                Scenario {
                    prompt,
                    ui_value,
                    initial_probe_value,
                    later_probe_value,
                    origin,
                    initial_reference,
                    later_reference,
                    outcome,
                    note,
                }
            },
        )
}

fn new_record(scenario: &Scenario, id: &str) -> CrossCheckRecord {
    let mut record = CrossCheckRecord::from_prompt(id.to_owned(), &scenario.prompt);
    record
        .set_ui_value_from_user(AT_UI, scenario.ui_value.clone(), None)
        .expect("explicit user entry must be accepted");
    if let Some(reference) = &scenario.initial_reference {
        record
            .set_probe_value(
                AT_PROBE,
                scenario.initial_probe_value.clone(),
                reference.clone(),
                None,
            )
            .expect("a non-empty reference must be accepted");
    }
    record
}

fn check_origin_gate(scenario: &Scenario) {
    let mut record = CrossCheckRecord::from_prompt("cc-origin".to_owned(), &scenario.prompt);
    let result = record.set_ui_value(AT_UI, scenario.ui_value.clone(), scenario.origin, None);
    if scenario.origin.is_user_action() {
        assert!(result.is_ok());
        assert_eq!(record.ui_value, Some(scenario.ui_value.clone()));
        assert_eq!(record.ui_provenance, Provenance::User);
    } else {
        assert_eq!(
            result,
            Err(CrossCheckError::UiValueNotUser {
                origin: scenario.origin
            })
        );
        assert_eq!(record.ui_value, None);
        assert_eq!(record.ui_provenance, Provenance::User);
        assert_eq!(record.revisions, []);
    }
}

fn check_preselection(scenario: &Scenario, record: &CrossCheckRecord) {
    assert_eq!(record.wording, scenario.prompt.ui_prompt);
    assert_eq!(record.probe_prompt, scenario.prompt.probe_prompt);
    assert_eq!(record.ui_value, Some(scenario.ui_value.clone()));
    assert_eq!(record.ui_provenance, Provenance::User);
    assert_eq!(record.outcome, None);
    assert_eq!(record.recorded_at, None);

    let assessment = validate_cross_check(record, &scenario.prompt);
    assert_eq!(assessment.outcome, None, "values must never auto-select");
    assert_eq!(assessment.wording, scenario.prompt.ui_prompt);
    assert_eq!(assessment.probe_prompt, scenario.prompt.probe_prompt);
    assert_eq!(assessment.ui_value, Some(scenario.ui_value.clone()));

    if let Some(reference) = &scenario.initial_reference {
        assert_eq!(assessment.reference, Some(reference.clone()));
        assert_eq!(
            assessment.probe_value,
            Some(scenario.initial_probe_value.clone())
        );
        let expected_difference = scenario.initial_probe_value != scenario.ui_value;
        assert_eq!(assessment.values_differ, Some(expected_difference));
        assert_eq!(assessment.layout_unverified, reference.layout_unverified);
        if expected_difference {
            assert!(assessment.has_discrepancy);
            let discrepancy = assessment.discrepancy.as_deref().unwrap_or_default();
            assert!(discrepancy.contains(&value_label(&scenario.ui_value)));
            assert!(discrepancy.contains(&value_label(&scenario.initial_probe_value)));
        }
        if reference.layout_unverified {
            assert!(
                assessment
                    .gaps
                    .iter()
                    .any(|gap| gap.contains("unverified layout"))
            );
        }
    } else {
        assert_eq!(assessment.reference, None);
        assert_eq!(assessment.probe_value, None);
        assert_eq!(assessment.values_differ, None);
        if scenario.prompt.required_reference {
            assert!(assessment.has_discrepancy);
            assert!(
                assessment
                    .gaps
                    .iter()
                    .any(|gap| gap.contains("Observation_Reference"))
            );
        }
    }
}

fn select_outcome(scenario: &Scenario, record: &mut CrossCheckRecord) {
    record
        .select_outcome(&scenario.prompt, AT_OUTCOME, scenario.outcome, None)
        .expect("the prompt offers every generated outcome");
    assert_eq!(record.outcome, Some(scenario.outcome));
    assert_eq!(record.recorded_at.as_deref(), Some(AT_OUTCOME));
}

fn supply_later_observation(scenario: &Scenario, record: &mut CrossCheckRecord) {
    record
        .set_probe_value(
            AT_LATER,
            scenario.later_probe_value.clone(),
            scenario.later_reference.clone(),
            Some("later Session_Log observation".to_owned()),
        )
        .expect("the later observation is valid");
    assert_eq!(
        record.ui_value,
        Some(scenario.ui_value.clone()),
        "a later log value must not replace the user's UI value"
    );
    assert_eq!(
        record.outcome,
        Some(scenario.outcome),
        "a later log value must not change the user's outcome"
    );
    assert_eq!(record.recorded_at.as_deref(), Some(AT_OUTCOME));
}

fn record_discrepancy_note(scenario: &Scenario, record: &mut CrossCheckRecord) -> String {
    let note = scenario.discrepancy_note();
    record.set_discrepancy_note(AT_NOTE, Some(note.clone()), None);
    assert_eq!(record.discrepancy_note, Some(note.clone()));
    assert_eq!(record.outcome, Some(scenario.outcome));
    assert_eq!(record.recorded_at.as_deref(), Some(AT_OUTCOME));
    note
}

fn check_current_assessment(scenario: &Scenario, record: &CrossCheckRecord, note: &str) {
    let assessment = validate_cross_check(record, &scenario.prompt);
    assert_eq!(assessment.prompt_id, scenario.prompt.id);
    assert_eq!(assessment.wording, scenario.prompt.ui_prompt);
    assert_eq!(assessment.probe_prompt, scenario.prompt.probe_prompt);
    assert_eq!(assessment.ui_value, Some(scenario.ui_value.clone()));
    assert_eq!(
        assessment.probe_value,
        Some(scenario.later_probe_value.clone())
    );
    assert_eq!(assessment.reference, Some(scenario.later_reference.clone()));
    assert_eq!(
        assessment.layout_unverified,
        scenario.later_reference.layout_unverified
    );
    assert_eq!(assessment.outcome, Some(scenario.outcome));
    assert_eq!(assessment.recorded_at.as_deref(), Some(AT_OUTCOME));
    assert_eq!(assessment.discrepancy_note.as_deref(), Some(note));
    assert_eq!(assessment.values_differ, Some(true));
    assert!(assessment.has_discrepancy);
    assert!(!assessment.needs_discrepancy_note);

    let discrepancy = assessment.discrepancy.as_deref().unwrap_or_default();
    assert!(discrepancy.contains(&value_label(&scenario.ui_value)));
    assert!(discrepancy.contains(&value_label(&scenario.later_probe_value)));
    assert!(note.contains(&value_label(&scenario.ui_value)));
    assert!(note.contains(&value_label(&scenario.later_probe_value)));
    if scenario.later_reference.layout_unverified {
        assert!(
            assessment
                .gaps
                .iter()
                .any(|gap| gap.contains("unverified layout"))
        );
    }
}

fn check_revisions(scenario: &Scenario, record: &CrossCheckRecord, note: &str) {
    let revisions = &record.revisions;
    let has_initial = scenario.initial_reference.is_some();
    let (initial_reference_index, initial_value_index, outcome_index, later_reference_index) =
        if has_initial {
            (Some(1), Some(2), 3, 4)
        } else {
            (None, None, 1, 2)
        };
    assert_eq!(revisions.len(), later_reference_index + 3);

    assert_eq!(revisions[0].at, AT_UI);
    assert_eq!(revisions[0].previous, Value::Null);
    assert_eq!(revisions[0].new, scenario.ui_value);

    if let (Some(reference_index), Some(value_index), Some(initial_reference)) = (
        initial_reference_index,
        initial_value_index,
        &scenario.initial_reference,
    ) {
        assert_eq!(revisions[reference_index].at, AT_PROBE);
        assert_eq!(revisions[reference_index].previous, Value::Null);
        assert_eq!(
            revisions[reference_index].new,
            serde_json::to_value(initial_reference).expect("reference must serialize")
        );
        assert_eq!(revisions[value_index].at, AT_PROBE);
        assert_eq!(revisions[value_index].previous, Value::Null);
        assert_eq!(revisions[value_index].new, scenario.initial_probe_value);
    }

    assert_eq!(revisions[outcome_index].at, AT_OUTCOME);
    assert_eq!(revisions[outcome_index].previous, Value::Null);
    assert_eq!(
        revisions[outcome_index].new,
        Value::String(scenario.outcome.as_str().to_owned())
    );

    let later_value_index = later_reference_index + 1;
    let note_index = later_reference_index + 2;
    assert_eq!(revisions[later_reference_index].at, AT_LATER);
    assert_eq!(
        revisions[later_reference_index].new,
        serde_json::to_value(&scenario.later_reference).expect("reference must serialize")
    );
    assert_eq!(revisions[later_value_index].at, AT_LATER);
    assert_eq!(revisions[later_value_index].new, scenario.later_probe_value);
    assert_eq!(
        revisions[later_value_index].previous,
        if has_initial {
            scenario.initial_probe_value.clone()
        } else {
            Value::Null
        }
    );
    assert_eq!(revisions[note_index].at, AT_NOTE);
    assert_eq!(revisions[note_index].previous, Value::Null);
    assert_eq!(revisions[note_index].new, Value::String(note.to_owned()));
}

fn check_run_record_round_trip(scenario: &Scenario, record: CrossCheckRecord) {
    let checklist = iss_logic::companion_checklist::DefinitionId {
        name: PROBE.to_owned(),
        version: 1,
        schema: 1,
        sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
    };
    let mut run = RunRecord::new(
        RUN_ID,
        SESSION_ID,
        checklist,
        PROBE,
        "0.1.0",
        "2026-12-06T15:10:00.123Z",
    );
    STEP_ID.clone_into(&mut run.current_step);
    let mut step = StepRun::new(STEP_ID);
    step.add_cross_check(record);
    run.steps.push(step);

    assert_eq!(run.probe_check, ProbeCheckStatus::NotRun);
    let serialized_text = run.to_json().expect("run record must serialize");
    let serialized: Value = serde_json::from_str(&serialized_text).expect("valid JSON");
    assert_eq!(
        find_forbidden_claim_key(&serialized),
        None,
        "Cross_Check data must not grow an automatic claim"
    );
    let parsed = RunRecord::parse(&serialized_text).expect("serialized record must parse");
    assert_eq!(parsed, run);

    let stored = parsed
        .step(STEP_ID)
        .and_then(|step| step.cross_check(&scenario.prompt.id))
        .expect("Cross_Check must survive the round trip");
    assert_eq!(stored.wording, scenario.prompt.ui_prompt);
    assert_eq!(stored.probe_prompt, scenario.prompt.probe_prompt);
    assert_eq!(stored.ui_value, Some(scenario.ui_value.clone()));
    assert_eq!(stored.probe_value, Some(scenario.later_probe_value.clone()));
    assert_eq!(stored.reference, Some(scenario.later_reference.clone()));
    assert_eq!(stored.outcome, Some(scenario.outcome));
    assert_eq!(stored.discrepancy_note, Some(scenario.discrepancy_note()));
    assert_eq!(stored.recorded_at.as_deref(), Some(AT_OUTCOME));
    assert_eq!(stored, &run.steps[0].cross_checks[0]);
    assert!(stored.assess(&scenario.prompt).has_discrepancy);
    assert_eq!(
        stored.assess(&scenario.prompt).outcome,
        Some(scenario.outcome)
    );
}

fn verify_scenario(scenario: &Scenario) {
    check_origin_gate(scenario);
    let mut record = new_record(scenario, "cc-generated");
    check_preselection(scenario, &record);
    select_outcome(scenario, &mut record);
    supply_later_observation(scenario, &mut record);
    let note = record_discrepancy_note(scenario, &mut record);
    check_current_assessment(scenario, &record, &note);
    check_revisions(scenario, &record, &note);
    check_run_record_round_trip(scenario, record);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    #[test]
    fn property_14_cross_check_outcomes_are_user_selected_and_discrepancies_stay_visible(
        scenario in scenario(),
    ) {
        verify_scenario(&scenario);
    }
}
