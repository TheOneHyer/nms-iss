// Feature: probe-session-companion, Property 10: Revision history is complete and resume does not duplicate evidence
//! Property 10: Revision history is complete and resume does not duplicate evidence
//!
//! **Validates: Requirements 9.6, 10.1, 10.2, 10.3, 10.4, 10.5, 11.8, 17.8**
//!
//! Generated runs contain annotation, note, field, status, screenshot, and
//! `Cross_Check` state. Every generated edit records the previous value, new
//! value, change time, and optional reason in the owning item's revision
//! history, while current values stay separate from superseded values.
//!
//! Serializing and parsing the complete record simulates a restart. The
//! resumed record must preserve every `Evidence_Item` id and
//! `Observation_Reference`. A small independent resume-merge reference model
//! then replays already-seen and new evidence: stable ids and the production
//! `ObservationReference::evidence_keys` are the identity inputs, and replay
//! must be idempotent. This models resume without depending on the
//! `iss-companion` store or performing I/O.

use std::collections::{BTreeMap, BTreeSet};

use iss_logic::companion_checklist::DefinitionId;
use iss_logic::companion_run::{
    Annotation, AnnotationValue, CompletionStatus, CrossCheckOutcome, CrossCheckRecord, FieldValue,
    MarkerReference, ObservationRecordRef, ObservationReference, Provenance, Revision, RunRecord,
    ScreenshotEvidence, ScreenshotFormat, StepRun,
};
use iss_logic::companion_tail::EvidenceKey;
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;
use serde_json::{Value, json};

const CASES: u32 = 256;
const SESSION_ID: &str = "20261206T150000Z-3fa2";
const RUN_ID: &str = "20261206T151000.123Z-1234-0";
const PROBE: &str = "inventory_layout";
const SELECTOR: &str = "inventory_snapshot";
const STEP_ID: &str = "stable-world-baseline";
const PRIMARY_FIELD: &str = "exosuit.columns";
const SECONDARY_FIELD: &str = "exosuit.rows";
const PRIMARY_ANNOTATION: &str = "a-1";
const SECONDARY_ANNOTATION: &str = "a-2";
const PRIMARY_SCREENSHOT: &str = "s-1";
const SECONDARY_SCREENSHOT: &str = "s-2";
const PRIMARY_SCREENSHOT_PATH: &str = "screenshots/primary.png";
const SECONDARY_SCREENSHOT_PATH: &str = "screenshots/secondary.png";
const CROSS_CHECK_ID: &str = "cc-1";
const CROSS_CHECK_PROMPT: &str = "stable-world-capacity";
const IMPORTED_AT: &str = "2026-12-06T15:10:00Z";

#[derive(Debug, Clone)]
struct ReferenceSpec {
    seq: u64,
    id: u64,
    marker: bool,
    layout_unverified: bool,
}

impl ReferenceSpec {
    fn to_reference(&self) -> ObservationReference {
        let line = usize::try_from(self.seq)
            .unwrap_or(usize::MAX)
            .saturating_add(1);
        let record = ObservationRecordRef::new(
            self.seq,
            line,
            format!(
                "2026-12-06T15:02:{:02}.{:03}Z",
                self.seq % 60,
                self.id % 1_000
            ),
        )
        .with_id(self.id)
        .with_context("/data/snapshot", self.id);
        let reference = ObservationReference::new(SESSION_ID, SELECTOR, PROBE, "observation")
            .with_record(record)
            .with_layout_unverified(self.layout_unverified);
        if !self.marker {
            return reference;
        }
        reference.with_marker(MarkerReference::new(
            self.seq.saturating_sub(1),
            line.saturating_sub(1),
            self.id,
        ))
    }
}

#[derive(Debug, Clone)]
struct CrossCheckSpec {
    reference: ReferenceSpec,
    ui_value: Value,
    probe_value: Value,
    outcome: CrossCheckOutcome,
    note: Option<String>,
}

#[derive(Debug, Clone)]
struct InitialSpec {
    note: String,
    primary_field: Value,
    secondary_field: Value,
    primary_annotation_label: String,
    primary_annotation_reference: ReferenceSpec,
    secondary_annotation_label: String,
    secondary_annotation_reference: ReferenceSpec,
    screenshot_reference: ReferenceSpec,
    secondary_screenshot_reference: ReferenceSpec,
    cross_check: CrossCheckSpec,
}

#[derive(Debug, Clone)]
struct RunSpec {
    initial: InitialSpec,
    edits: Vec<EditSpec>,
}

#[derive(Debug, Clone)]
struct EditSpec {
    body: EditBody,
    reason: Option<String>,
}

#[derive(Debug, Clone)]
enum EditBody {
    Annotation {
        label: String,
        reference: ReferenceSpec,
    },
    Notes {
        notes: String,
    },
    Field {
        value: Value,
    },
    StepStatus {
        status: CompletionStatus,
    },
    ScreenshotAssociation {
        reference: Option<ReferenceSpec>,
    },
    CrossCheckUi {
        value: Value,
    },
    CrossCheckProbe {
        value: Value,
        reference: ReferenceSpec,
    },
    CrossCheckNote {
        note: Option<String>,
    },
    CrossCheckOutcome {
        outcome: CrossCheckOutcome,
    },
    RunCompletion {
        status: CompletionStatus,
    },
}

fn short_text() -> impl Strategy<Value = String> {
    "[a-z0-9 _-]{0,24}"
}

fn field_value() -> impl Strategy<Value = Value> {
    prop_oneof![
        any::<i64>().prop_map(Value::from),
        "[a-z0-9 ]{0,16}".prop_map(Value::String),
        any::<bool>().prop_map(Value::Bool),
    ]
}

fn reference_spec() -> impl Strategy<Value = ReferenceSpec> {
    (
        1_u64..=1_000_000,
        0_u64..=1_000_000,
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(|(seq, id, marker, layout_unverified)| ReferenceSpec {
            seq,
            id,
            marker,
            layout_unverified,
        })
}

fn step_status() -> impl Strategy<Value = CompletionStatus> {
    prop::sample::select(&[
        CompletionStatus::NotStarted,
        CompletionStatus::InProgress,
        CompletionStatus::Complete,
        CompletionStatus::CompleteWithGaps,
        CompletionStatus::NotCovered,
        CompletionStatus::Blocked,
    ])
}

fn run_status() -> impl Strategy<Value = CompletionStatus> {
    prop::sample::select(&[
        CompletionStatus::InProgress,
        CompletionStatus::Reopened,
        CompletionStatus::Completed,
        CompletionStatus::CompletedWithGaps,
    ])
}

fn cross_check_outcome() -> impl Strategy<Value = CrossCheckOutcome> {
    prop::sample::select(&[
        CrossCheckOutcome::Match,
        CrossCheckOutcome::Mismatch,
        CrossCheckOutcome::Unresolved,
        CrossCheckOutcome::NotObserved,
    ])
}

fn edit_spec(body: impl Strategy<Value = EditBody>) -> impl Strategy<Value = EditSpec> {
    (body, prop::option::of(short_text())).prop_map(|(body, reason)| EditSpec { body, reason })
}

fn annotation_edit() -> impl Strategy<Value = EditSpec> {
    edit_spec(
        (short_text(), reference_spec())
            .prop_map(|(label, reference)| EditBody::Annotation { label, reference }),
    )
}

fn notes_edit() -> impl Strategy<Value = EditSpec> {
    edit_spec(short_text().prop_map(|notes| EditBody::Notes { notes }))
}

fn field_edit() -> impl Strategy<Value = EditSpec> {
    edit_spec(field_value().prop_map(|value| EditBody::Field { value }))
}

fn step_status_edit() -> impl Strategy<Value = EditSpec> {
    edit_spec(step_status().prop_map(|status| EditBody::StepStatus { status }))
}

fn screenshot_association_edit() -> impl Strategy<Value = EditSpec> {
    edit_spec(
        prop::option::of(reference_spec())
            .prop_map(|reference| EditBody::ScreenshotAssociation { reference }),
    )
}

fn cross_check_ui_edit() -> impl Strategy<Value = EditSpec> {
    edit_spec(field_value().prop_map(|value| EditBody::CrossCheckUi { value }))
}

fn cross_check_probe_edit() -> impl Strategy<Value = EditSpec> {
    edit_spec(
        (field_value(), reference_spec())
            .prop_map(|(value, reference)| EditBody::CrossCheckProbe { value, reference }),
    )
}

fn cross_check_note_edit() -> impl Strategy<Value = EditSpec> {
    edit_spec(prop::option::of(short_text()).prop_map(|note| EditBody::CrossCheckNote { note }))
}

fn cross_check_outcome_edit() -> impl Strategy<Value = EditSpec> {
    edit_spec(cross_check_outcome().prop_map(|outcome| EditBody::CrossCheckOutcome { outcome }))
}

fn run_completion_edit() -> impl Strategy<Value = EditSpec> {
    edit_spec(run_status().prop_map(|status| EditBody::RunCompletion { status }))
}

fn any_edit() -> impl Strategy<Value = EditSpec> {
    prop_oneof![
        annotation_edit(),
        notes_edit(),
        field_edit(),
        step_status_edit(),
        screenshot_association_edit(),
        cross_check_ui_edit(),
        cross_check_probe_edit(),
        cross_check_note_edit(),
        cross_check_outcome_edit(),
        run_completion_edit(),
    ]
}

/// Every edit category is guaranteed to occur at least once per case; extra
/// generated edits vary the order and length of the histories.
fn edit_sequence() -> impl Strategy<Value = Vec<EditSpec>> {
    (
        annotation_edit(),
        notes_edit(),
        field_edit(),
        step_status_edit(),
        screenshot_association_edit(),
        cross_check_ui_edit(),
        cross_check_probe_edit(),
        cross_check_note_edit(),
        cross_check_outcome_edit(),
        run_completion_edit(),
        prop::collection::vec(any_edit(), 0..=6),
    )
        .prop_map(
            |(
                annotation,
                notes,
                field,
                step_status,
                screenshot,
                ui,
                probe,
                note,
                outcome,
                run,
                extra,
            )| {
                let mut edits = vec![
                    annotation,
                    notes,
                    field,
                    step_status,
                    screenshot,
                    ui,
                    probe,
                    note,
                    outcome,
                    run,
                ];
                edits.extend(extra);
                edits
            },
        )
}

fn cross_check_spec() -> impl Strategy<Value = CrossCheckSpec> {
    (
        reference_spec(),
        field_value(),
        field_value(),
        cross_check_outcome(),
        prop::option::of(short_text()),
    )
        .prop_map(
            |(reference, ui_value, probe_value, outcome, note)| CrossCheckSpec {
                reference,
                ui_value,
                probe_value,
                outcome,
                note,
            },
        )
}

fn run_spec() -> impl Strategy<Value = RunSpec> {
    (
        short_text(),
        field_value(),
        field_value(),
        short_text(),
        reference_spec(),
        short_text(),
        reference_spec(),
        reference_spec(),
        reference_spec(),
        cross_check_spec(),
        edit_sequence(),
    )
        .prop_map(
            |(
                note,
                primary_field,
                secondary_field,
                primary_annotation_label,
                primary_annotation_reference,
                secondary_annotation_label,
                secondary_annotation_reference,
                screenshot_reference,
                secondary_screenshot_reference,
                cross_check,
                edits,
            )| RunSpec {
                initial: InitialSpec {
                    note,
                    primary_field,
                    secondary_field,
                    primary_annotation_label,
                    primary_annotation_reference,
                    secondary_annotation_label,
                    secondary_annotation_reference,
                    screenshot_reference,
                    secondary_screenshot_reference,
                    cross_check,
                },
                edits,
            },
        )
}

fn definition_id() -> DefinitionId {
    DefinitionId {
        name: "inventory_layout".to_owned(),
        version: 1,
        schema: 1,
        sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
    }
}

fn build_record(spec: &RunSpec) -> RunRecord {
    let initial = &spec.initial;
    let mut step = StepRun::new(STEP_ID);
    step.status = CompletionStatus::InProgress;
    step.notes.clone_from(&initial.note);
    step.fields.insert(
        PRIMARY_FIELD.to_owned(),
        FieldValue::new(initial.primary_field.clone(), Provenance::User),
    );
    step.fields.insert(
        SECONDARY_FIELD.to_owned(),
        FieldValue::new(initial.secondary_field.clone(), Provenance::User),
    );
    step.annotations.push(Annotation::new(
        PRIMARY_ANNOTATION.to_owned(),
        format!("primary-{}", initial.primary_annotation_label),
        initial.primary_annotation_reference.to_reference(),
    ));
    step.annotations.push(Annotation::new(
        SECONDARY_ANNOTATION.to_owned(),
        format!("secondary-{}", initial.secondary_annotation_label),
        initial.secondary_annotation_reference.to_reference(),
    ));

    let mut primary_screenshot = ScreenshotEvidence::new(
        PRIMARY_SCREENSHOT.to_owned(),
        PRIMARY_SCREENSHOT_PATH.to_owned(),
        IMPORTED_AT.to_owned(),
        4_096,
        ScreenshotFormat::Png,
    );
    primary_screenshot.prompt_id = Some("stable-world-grid".to_owned());
    primary_screenshot.reference = Some(initial.screenshot_reference.to_reference());
    primary_screenshot.caption = Some("primary grid".to_owned());
    "clipboard".clone_into(&mut primary_screenshot.source);
    step.screenshots.push(primary_screenshot);

    let mut secondary_screenshot = ScreenshotEvidence::new(
        SECONDARY_SCREENSHOT.to_owned(),
        SECONDARY_SCREENSHOT_PATH.to_owned(),
        IMPORTED_AT.to_owned(),
        8_192,
        ScreenshotFormat::Jpeg,
    );
    secondary_screenshot.prompt_id = Some("stable-world-grid".to_owned());
    secondary_screenshot.reference = Some(initial.secondary_screenshot_reference.to_reference());
    "game-screenshot.jpg".clone_into(&mut secondary_screenshot.source);
    step.screenshots.push(secondary_screenshot);

    let mut cross_check = CrossCheckRecord::new(
        CROSS_CHECK_ID.to_owned(),
        CROSS_CHECK_PROMPT.to_owned(),
        "Read the exosuit capacity shown by the game UI.".to_owned(),
    );
    "Inspect the F6 store capacity value for the same marker interval."
        .clone_into(&mut cross_check.probe_prompt);
    cross_check.ui_value = Some(initial.cross_check.ui_value.clone());
    cross_check.probe_value = Some(initial.cross_check.probe_value.clone());
    cross_check.reference = Some(initial.cross_check.reference.to_reference());
    cross_check.outcome = Some(initial.cross_check.outcome);
    cross_check
        .discrepancy_note
        .clone_from(&initial.cross_check.note);
    cross_check.recorded_at = Some(IMPORTED_AT.to_owned());
    step.cross_checks.push(cross_check);

    let mut record = RunRecord::new(
        RUN_ID,
        SESSION_ID,
        definition_id(),
        PROBE,
        "0.1.0",
        "2026-12-06T15:10:00.123Z",
    );
    STEP_ID.clone_into(&mut record.current_step);
    record.steps.push(step);
    record
}

fn step_revision_key(step_id: &str) -> String {
    format!("step:{step_id}")
}

fn field_revision_key(step_id: &str, field_id: &str) -> String {
    format!("field:{step_id}/{field_id}")
}

fn annotation_revision_key(id: &str) -> String {
    format!("annotation:{id}")
}

fn screenshot_revision_key(id: &str) -> String {
    format!("screenshot:{id}")
}

fn cross_check_revision_key(id: &str) -> String {
    format!("cross-check:{id}")
}

fn completion_revision_key() -> String {
    "run:completion".to_owned()
}

fn probe_check_revision_key() -> String {
    "run:probe-check".to_owned()
}

/// All revision vectors in the record, keyed by stable item identity.
fn revision_map(record: &RunRecord) -> BTreeMap<String, Vec<Revision>> {
    let mut map = BTreeMap::new();
    for step in &record.steps {
        map.insert(step_revision_key(&step.step_id), step.revisions.clone());
        for (field_id, field) in &step.fields {
            map.insert(
                field_revision_key(&step.step_id, field_id),
                field.revisions.clone(),
            );
        }
        for annotation in &step.annotations {
            map.insert(
                annotation_revision_key(&annotation.id),
                annotation.revisions.clone(),
            );
        }
        for screenshot in &step.screenshots {
            map.insert(
                screenshot_revision_key(&screenshot.id),
                screenshot.revisions.clone(),
            );
        }
        for cross_check in &step.cross_checks {
            map.insert(
                cross_check_revision_key(&cross_check.id),
                cross_check.revisions.clone(),
            );
        }
    }
    map.insert(
        completion_revision_key(),
        record.completion_revisions.clone(),
    );
    map.insert(
        probe_check_revision_key(),
        record.probe_check_revisions.clone(),
    );
    map
}

fn expected_revision(at: &str, previous: Value, new: Value, reason: Option<&str>) -> Revision {
    Revision::new(at, previous, new).with_optional_reason(reason.map(str::to_owned))
}

fn json_value<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("revision value serializes")
}

fn distinct_text(current: &str, candidate: String) -> String {
    if current == candidate {
        format!("{candidate} (changed)")
    } else {
        candidate
    }
}

fn distinct_value(current: &Value, candidate: Value) -> Value {
    if current == &candidate {
        Value::String(format!("{candidate} (changed)"))
    } else {
        candidate
    }
}

fn distinct_note(current: Option<&String>, candidate: Option<String>) -> Option<String> {
    if current != candidate.as_ref() {
        return candidate;
    }
    match current {
        Some(note) => Some(format!("{note} (changed)")),
        None => Some("new discrepancy note".to_owned()),
    }
}

fn distinct_step_status(
    current: CompletionStatus,
    candidate: CompletionStatus,
) -> CompletionStatus {
    if current != candidate {
        return candidate;
    }
    if current == CompletionStatus::Complete {
        CompletionStatus::InProgress
    } else {
        CompletionStatus::Complete
    }
}

fn distinct_run_status(current: CompletionStatus, candidate: CompletionStatus) -> CompletionStatus {
    if current != candidate {
        return candidate;
    }
    if current == CompletionStatus::Reopened {
        CompletionStatus::Completed
    } else {
        CompletionStatus::Reopened
    }
}

fn distinct_outcome(
    current: Option<CrossCheckOutcome>,
    candidate: CrossCheckOutcome,
) -> CrossCheckOutcome {
    if current != Some(candidate) {
        return candidate;
    }
    match candidate {
        CrossCheckOutcome::Match => CrossCheckOutcome::Mismatch,
        CrossCheckOutcome::Mismatch => CrossCheckOutcome::Unresolved,
        CrossCheckOutcome::Unresolved => CrossCheckOutcome::NotObserved,
        CrossCheckOutcome::NotObserved => CrossCheckOutcome::Match,
    }
}

fn assert_only_revision_change(
    before: &BTreeMap<String, Vec<Revision>>,
    after: &BTreeMap<String, Vec<Revision>>,
    changed_key: &str,
    expected_new: &[Revision],
    edit_index: usize,
) -> Result<(), TestCaseError> {
    prop_assert_eq!(
        before.keys().collect::<BTreeSet<_>>(),
        after.keys().collect::<BTreeSet<_>>(),
        "edit {} changed the set of revision owners",
        edit_index
    );
    for (key, previous) in before {
        let actual = &after[key];
        if key != changed_key {
            prop_assert_eq!(
                actual,
                previous,
                "edit {} unexpectedly changed {}",
                edit_index,
                key
            );
            continue;
        }
        let mut expected = previous.clone();
        expected.extend(expected_new.iter().cloned());
        prop_assert_eq!(
            actual,
            &expected,
            "edit {} has an incomplete or reordered history for {}",
            edit_index,
            key
        );
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn apply_edit(
    record: &mut RunRecord,
    edit: &EditSpec,
    edit_index: usize,
) -> Result<(), TestCaseError> {
    let at = format!(
        "2026-12-06T16:{:02}:{:02}Z",
        (edit_index / 60) % 60,
        edit_index % 60
    );
    let before = revision_map(record);
    let (changed_key, expected_new) = match &edit.body {
        EditBody::Annotation { label, reference } => {
            let annotation = &mut record.steps[0].annotations[0];
            let previous =
                AnnotationValue::new(annotation.label.clone(), annotation.reference.clone());
            let new_label = format!("edited-{label}");
            let new_reference = reference.to_reference();
            let new_value = AnnotationValue::new(new_label.clone(), new_reference.clone());
            annotation.revise(
                at.clone(),
                new_label.clone(),
                new_reference.clone(),
                edit.reason.clone(),
            );
            prop_assert_eq!(&annotation.label, &new_label);
            prop_assert_eq!(&annotation.reference, &new_reference);
            prop_assert_eq!(annotation.superseded.last(), Some(&previous));
            (
                annotation_revision_key(PRIMARY_ANNOTATION),
                vec![expected_revision(
                    &at,
                    json_value(&previous),
                    json_value(&new_value),
                    edit.reason.as_deref(),
                )],
            )
        }
        EditBody::Notes { notes } => {
            let step = &mut record.steps[0];
            let previous = step.notes.clone();
            let new_notes = distinct_text(&step.notes, format!("edited-{notes}"));
            step.set_notes(at.clone(), new_notes.clone(), edit.reason.clone());
            prop_assert_eq!(&step.notes, &new_notes);
            (
                step_revision_key(STEP_ID),
                vec![expected_revision(
                    &at,
                    Value::String(previous),
                    Value::String(new_notes),
                    edit.reason.as_deref(),
                )],
            )
        }
        EditBody::Field { value } => {
            let step = &mut record.steps[0];
            let previous = step.fields[PRIMARY_FIELD].value.clone();
            let new_value = distinct_value(&previous, value.clone());
            step.set_field(
                PRIMARY_FIELD,
                new_value.clone(),
                Provenance::User,
                at.clone(),
                edit.reason.clone(),
            );
            prop_assert_eq!(&step.fields[PRIMARY_FIELD].value, &new_value);
            (
                field_revision_key(STEP_ID, PRIMARY_FIELD),
                vec![expected_revision(
                    &at,
                    previous,
                    new_value,
                    edit.reason.as_deref(),
                )],
            )
        }
        EditBody::StepStatus { status } => {
            let step = &mut record.steps[0];
            let previous = step.status;
            let new_status = distinct_step_status(previous, *status);
            step.set_status(at.clone(), new_status, edit.reason.clone());
            prop_assert_eq!(step.status, new_status);
            (
                step_revision_key(STEP_ID),
                vec![expected_revision(
                    &at,
                    json!(previous.as_str()),
                    json!(new_status.as_str()),
                    edit.reason.as_deref(),
                )],
            )
        }
        EditBody::ScreenshotAssociation { reference } => {
            let screenshot = &mut record.steps[0].screenshots[0];
            let path_before = screenshot.relative_path.clone();
            let previous = screenshot
                .reference
                .as_ref()
                .map_or(Value::Null, json_value);
            let new_reference = reference.as_ref().map(ReferenceSpec::to_reference);
            let new = new_reference.as_ref().map_or(Value::Null, json_value);
            screenshot.revise_association(at.clone(), new_reference.clone(), edit.reason.clone());
            prop_assert_eq!(&screenshot.reference, &new_reference);
            prop_assert_eq!(&screenshot.relative_path, &path_before);
            (
                screenshot_revision_key(PRIMARY_SCREENSHOT),
                vec![expected_revision(
                    &at,
                    previous,
                    new,
                    edit.reason.as_deref(),
                )],
            )
        }
        EditBody::CrossCheckUi { value } => {
            let cross_check = &mut record.steps[0].cross_checks[0];
            let outcome_before = cross_check.outcome;
            let previous = cross_check.ui_value.clone().unwrap_or(Value::Null);
            let new_value = distinct_value(
                cross_check.ui_value.as_ref().unwrap_or(&Value::Null),
                value.clone(),
            );
            let result = cross_check.set_ui_value_from_user(
                at.clone(),
                new_value.clone(),
                edit.reason.clone(),
            );
            prop_assert!(result.is_ok(), "user UI value was rejected: {result:?}");
            prop_assert_eq!(cross_check.ui_value.as_ref(), Some(&new_value));
            prop_assert_eq!(cross_check.outcome, outcome_before);
            (
                cross_check_revision_key(CROSS_CHECK_ID),
                vec![expected_revision(
                    &at,
                    previous,
                    new_value,
                    edit.reason.as_deref(),
                )],
            )
        }
        EditBody::CrossCheckProbe { value, reference } => {
            let cross_check = &mut record.steps[0].cross_checks[0];
            let outcome_before = cross_check.outcome;
            let ui_before = cross_check.ui_value.clone();
            let previous_reference = cross_check
                .reference
                .as_ref()
                .map_or(Value::Null, json_value);
            let previous_value = cross_check.probe_value.clone().unwrap_or(Value::Null);
            let new_reference = reference.to_reference();
            let new_value = distinct_value(
                cross_check.probe_value.as_ref().unwrap_or(&Value::Null),
                value.clone(),
            );
            let expected = vec![
                expected_revision(
                    &at,
                    previous_reference,
                    json_value(&new_reference),
                    edit.reason.as_deref(),
                ),
                expected_revision(
                    &at,
                    previous_value,
                    new_value.clone(),
                    edit.reason.as_deref(),
                ),
            ];
            let result = cross_check.set_probe_value(
                at.clone(),
                new_value.clone(),
                new_reference.clone(),
                edit.reason.clone(),
            );
            prop_assert!(result.is_ok(), "probe value was rejected: {result:?}");
            prop_assert_eq!(cross_check.probe_value.as_ref(), Some(&new_value));
            prop_assert_eq!(cross_check.reference.as_ref(), Some(&new_reference));
            prop_assert_eq!(&cross_check.ui_value, &ui_before);
            prop_assert_eq!(cross_check.outcome, outcome_before);
            (cross_check_revision_key(CROSS_CHECK_ID), expected)
        }
        EditBody::CrossCheckNote { note } => {
            let cross_check = &mut record.steps[0].cross_checks[0];
            let previous = cross_check
                .discrepancy_note
                .clone()
                .map_or(Value::Null, Value::String);
            let new_note = distinct_note(cross_check.discrepancy_note.as_ref(), note.clone());
            cross_check.set_discrepancy_note(at.clone(), new_note.clone(), edit.reason.clone());
            prop_assert_eq!(&cross_check.discrepancy_note, &new_note);
            let new = new_note.map_or(Value::Null, Value::String);
            (
                cross_check_revision_key(CROSS_CHECK_ID),
                vec![expected_revision(
                    &at,
                    previous,
                    new,
                    edit.reason.as_deref(),
                )],
            )
        }
        EditBody::CrossCheckOutcome { outcome } => {
            let cross_check = &mut record.steps[0].cross_checks[0];
            let previous = cross_check.outcome.map_or(Value::Null, |value| {
                Value::String(value.as_str().to_owned())
            });
            let new_outcome = distinct_outcome(cross_check.outcome, *outcome);
            cross_check.set_outcome(at.clone(), new_outcome, edit.reason.clone());
            prop_assert_eq!(cross_check.outcome, Some(new_outcome));
            (
                cross_check_revision_key(CROSS_CHECK_ID),
                vec![expected_revision(
                    &at,
                    previous,
                    Value::String(new_outcome.as_str().to_owned()),
                    edit.reason.as_deref(),
                )],
            )
        }
        EditBody::RunCompletion { status } => {
            let previous = record.completion;
            let new_status = distinct_run_status(previous, *status);
            record.set_completion(at.clone(), new_status, edit.reason.clone());
            prop_assert_eq!(record.completion, new_status);
            (
                completion_revision_key(),
                vec![expected_revision(
                    &at,
                    json!(previous.as_str()),
                    json!(new_status.as_str()),
                    edit.reason.as_deref(),
                )],
            )
        }
    };
    let after = revision_map(record);
    assert_only_revision_change(&before, &after, &changed_key, &expected_new, edit_index)
}

fn observation_equivalent(left: &ObservationReference, right: &ObservationReference) -> bool {
    if left == right {
        return true;
    }
    let left_keys = left.evidence_keys();
    let right_keys = right.evidence_keys();
    !left_keys.is_empty() && left_keys == right_keys
}

/// Independent reference model of the design's resume dedupe rule. It uses
/// the production stable ids and `ObservationReference::evidence_keys`; the
/// app's `run_store` applies the same identity contract.
fn append_annotation_resume(step: &mut StepRun, annotation: Annotation) -> bool {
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

fn append_screenshot_resume(step: &mut StepRun, screenshot: ScreenshotEvidence) -> bool {
    if step.screenshots.iter().any(|existing| {
        existing.id == screenshot.id || existing.relative_path == screenshot.relative_path
    }) {
        return false;
    }
    step.screenshots.push(screenshot);
    true
}

fn append_cross_check_resume(step: &mut StepRun, cross_check: CrossCheckRecord) -> bool {
    if step.cross_checks.iter().any(|existing| {
        existing.id == cross_check.id || existing.prompt_id == cross_check.prompt_id
    }) {
        return false;
    }
    step.cross_checks.push(cross_check);
    true
}

fn append_field_resume(step: &mut StepRun, field_id: &str, field: FieldValue) -> bool {
    if step.fields.contains_key(field_id) {
        return false;
    }
    step.fields.insert(field_id.to_owned(), field);
    true
}

fn annotation_snapshot(record: &RunRecord) -> Vec<(String, String, Vec<EvidenceKey>)> {
    record
        .steps
        .iter()
        .flat_map(|step| &step.annotations)
        .map(|annotation| {
            (
                annotation.id.clone(),
                annotation.label.clone(),
                annotation.reference.evidence_keys(),
            )
        })
        .collect()
}

fn screenshot_snapshot(record: &RunRecord) -> Vec<(String, String, Option<Vec<EvidenceKey>>)> {
    record
        .steps
        .iter()
        .flat_map(|step| &step.screenshots)
        .map(|screenshot| {
            (
                screenshot.id.clone(),
                screenshot.relative_path.clone(),
                screenshot
                    .reference
                    .as_ref()
                    .map(ObservationReference::evidence_keys),
            )
        })
        .collect()
}

fn assert_screenshots_present(record: &RunRecord) -> Result<(), TestCaseError> {
    let step = &record.steps[0];
    prop_assert!(
        step.screenshots
            .iter()
            .any(|screenshot| screenshot.relative_path == PRIMARY_SCREENSHOT_PATH)
    );
    prop_assert!(
        step.screenshots
            .iter()
            .any(|screenshot| screenshot.relative_path == PRIMARY_SCREENSHOT_PATH)
    );
    prop_assert!(
        step.screenshots
            .iter()
            .any(|screenshot| screenshot.relative_path == SECONDARY_SCREENSHOT_PATH)
    );
    Ok(())
}

fn assert_revision_times_are_ordered(record: &RunRecord) -> Result<(), TestCaseError> {
    for revisions in revision_map(record).values() {
        for pair in revisions.windows(2) {
            prop_assert!(
                pair[0].at <= pair[1].at,
                "revision times are out of order: {} then {}",
                pair[0].at,
                pair[1].at
            );
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 9.6, 10.1, 10.2, 10.3, 10.4, 10.5, 11.8, 17.8**
    #[allow(clippy::too_many_lines)]
    #[test]
    fn revision_history_is_complete_and_resume_does_not_duplicate_evidence(
        spec in run_spec(),
    ) {
        let mut record = build_record(&spec);
        prop_assert!(!record.has_duplicate_evidence_ids());
        prop_assert!(record.has_relative_references());

        for (index, edit) in spec.edits.iter().enumerate() {
            apply_edit(&mut record, edit, index)?;
            assert_screenshots_present(&record)?;
            prop_assert_eq!(record.steps[0].screenshots.len(), 2);
            prop_assert!(!record.has_duplicate_evidence_ids());
            assert_revision_times_are_ordered(&record)?;
        }

        // Every edit category was generated and committed.
        let revisions = revision_map(&record);
        for key in [
            step_revision_key(STEP_ID),
            field_revision_key(STEP_ID, PRIMARY_FIELD),
            annotation_revision_key(PRIMARY_ANNOTATION),
            screenshot_revision_key(PRIMARY_SCREENSHOT),
            cross_check_revision_key(CROSS_CHECK_ID),
            completion_revision_key(),
        ] {
            prop_assert!(
                !revisions[&key].is_empty(),
                "expected committed revisions for {key}"
            );
        }

        let before_restart = record.clone();
        let evidence_before = record.evidence_keys();
        let annotations_before = annotation_snapshot(&record);
        let screenshots_before = screenshot_snapshot(&record);

        // Simulate an app restart through the complete durable JSON record.
        let json = record.to_json().expect("generated record serializes");
        let mut resumed = RunRecord::parse(&json).expect("serialized record parses");
        prop_assert_eq!(&resumed, &before_restart);
        prop_assert_eq!(resumed.evidence_keys(), evidence_before);
        prop_assert_eq!(annotation_snapshot(&resumed), annotations_before);
        prop_assert_eq!(screenshot_snapshot(&resumed), screenshots_before);
        prop_assert!(!resumed.has_duplicate_evidence_ids());
        prop_assert!(resumed.has_relative_references());
        assert_screenshots_present(&resumed)?;
        prop_assert_eq!(resumed.steps[0].screenshots.len(), 2);

        // Replaying an already-seen annotation with the same stable id or the
        // same label and Observation_Reference must not add it again.
        let mut same_observation_reference = resumed.steps[0].annotations[0].reference.clone();
        same_observation_reference.marker = None;
        same_observation_reference.layout_unverified =
            !same_observation_reference.layout_unverified;
        let same_id = Annotation::new(
            PRIMARY_ANNOTATION.to_owned(),
            "replayed by stable id".to_owned(),
            ReferenceSpec {
                seq: 1_000_001,
                id: 1_000_001,
                marker: true,
                layout_unverified: false,
            }
            .to_reference(),
        );
        let same_observation = Annotation::new(
            "a-replay-same-observation".to_owned(),
            resumed.steps[0].annotations[0].label.clone(),
            same_observation_reference,
        );
        let distinct_on_same_observation = Annotation::new(
            "a-replay-distinct-label".to_owned(),
            "a genuinely different label".to_owned(),
            resumed.steps[0].annotations[0].reference.clone(),
        );
        let other_observation = Annotation::new(
            "a-replay-other-observation".to_owned(),
            resumed.steps[0].annotations[0].label.clone(),
            ReferenceSpec {
                seq: 1_000_002,
                id: 1_000_002,
                marker: true,
                layout_unverified: false,
            }
            .to_reference(),
        );

        let step = &mut resumed.steps[0];
        let annotation_count = step.annotations.len();
        prop_assert!(!append_annotation_resume(step, same_id.clone()));
        prop_assert!(!append_annotation_resume(step, same_observation.clone()));
        prop_assert!(append_annotation_resume(
            step,
            distinct_on_same_observation.clone()
        ));
        prop_assert!(append_annotation_resume(step, other_observation.clone()));
        prop_assert_eq!(step.annotations.len(), annotation_count + 2);
        prop_assert!(!append_annotation_resume(
            step,
            distinct_on_same_observation.clone()
        ));
        prop_assert!(!append_annotation_resume(step, other_observation.clone()));
        prop_assert_eq!(step.annotations.len(), annotation_count + 2);

        // Screenshot identity is the stable id or relative evidence path. A
        // replayed file reference never replaces or removes the saved image.
        let mut same_screenshot_path = resumed.steps[0].screenshots[0].clone();
        same_screenshot_path.id = "s-replay-same-path".to_owned();
        same_screenshot_path.caption = Some("replayed caption".to_owned());
        let mut same_screenshot_id = resumed.steps[0].screenshots[0].clone();
        same_screenshot_id.relative_path = "screenshots/replayed-other.png".to_owned();
        let mut new_screenshot = ScreenshotEvidence::new(
            "s-replay-new".to_owned(),
            "screenshots/replayed-new.png".to_owned(),
            IMPORTED_AT.to_owned(),
            1_024,
            ScreenshotFormat::Png,
        );
        new_screenshot.reference = Some(ReferenceSpec {
            seq: 1_000_003,
            id: 1_000_003,
            marker: false,
            layout_unverified: false,
        }.to_reference());
        let step = &mut resumed.steps[0];
        let screenshot_count = step.screenshots.len();
        prop_assert!(!append_screenshot_resume(step, same_screenshot_path));
        prop_assert!(!append_screenshot_resume(step, same_screenshot_id));
        prop_assert!(append_screenshot_resume(step, new_screenshot.clone()));
        prop_assert!(!append_screenshot_resume(step, new_screenshot));
        prop_assert_eq!(step.screenshots.len(), screenshot_count + 1);

        // Cross_Check identity is the stable id or prompt id.
        let existing_cross_check = resumed.steps[0].cross_checks[0].clone();
        let mut new_cross_check = CrossCheckRecord::new(
            "cc-replay-new".to_owned(),
            "replayed-prompt".to_owned(),
            "A different prompt.".to_owned(),
        );
        new_cross_check.ui_value = Some(json!("user value"));
        let mut same_cross_check_prompt = existing_cross_check.clone();
        same_cross_check_prompt.id = "cc-replay-same-prompt".to_owned();
        let mut same_cross_check_id = existing_cross_check;
        same_cross_check_id.prompt_id = "replayed-prompt".to_owned();
        let step = &mut resumed.steps[0];
        let cross_check_count = step.cross_checks.len();
        prop_assert!(!append_cross_check_resume(step, same_cross_check_id));
        prop_assert!(!append_cross_check_resume(
            step,
            same_cross_check_prompt.clone()
        ));
        prop_assert!(append_cross_check_resume(
            step,
            new_cross_check.clone()
        ));
        prop_assert!(!append_cross_check_resume(
            step,
            same_cross_check_prompt
        ));
        prop_assert_eq!(step.cross_checks.len(), cross_check_count + 1);
        prop_assert!(append_field_resume(
            step,
            "new-field",
            FieldValue::new(json!("new"), Provenance::User)
        ));
        prop_assert!(!append_field_resume(
            step,
            "new-field",
            FieldValue::new(json!("duplicate"), Provenance::User)
        ));
        prop_assert!(!append_field_resume(
            step,
            PRIMARY_FIELD,
            FieldValue::new(json!("duplicate"), Provenance::User)
        ));

        // A second serialization/parse and replay is idempotent: the new
        // evidence survives and no candidate is appended twice.
        let second_restart = RunRecord::parse(&resumed.to_json().expect("resume record serializes"))
            .expect("resume record parses");
        prop_assert_eq!(&second_restart, &resumed);
        prop_assert!(!second_restart.has_duplicate_evidence_ids());
        prop_assert!(second_restart.has_relative_references());
        assert_screenshots_present(&second_restart)?;
        prop_assert!(second_restart.steps[0]
            .screenshots
            .iter()
            .any(|screenshot| screenshot.id == "s-replay-new"));

        let mut replayed_again = second_restart;
        let step = &mut replayed_again.steps[0];
        prop_assert!(!append_annotation_resume(step, same_id));
        prop_assert!(!append_annotation_resume(step, same_observation));
        prop_assert!(!append_annotation_resume(step, distinct_on_same_observation));
        prop_assert!(!append_annotation_resume(step, other_observation));
        let count_after_replay = step.annotations.len();
        prop_assert_eq!(count_after_replay, annotation_count + 2);
    }
}
// Feature: probe-session-companion, Property 11: Run_Record round trip and recovery preserve durable evidence
/// Property 11: `Run_Record` round trip and recovery preserve durable evidence
///
/// **Validates: Requirements 10.7, 10.8, 10.9, 13.1, 13.2, 13.3, 13.4, 13.5, 13.6, 13.7, 13.8, 13.9, 17.9**
///
/// Complete records are generated with session metadata, header, and integrity
/// evidence; per-step provenance and revisions; annotations; screenshots;
/// `Cross_Check`s; anomalies; gaps; `ProbeCheckStatus`; and `ui_placement`.
/// JSON serialization and parsing must preserve every durable field while
/// keeping `Confidence_Tag`, `Fact_Entry`, and automatic checker results out of
/// the document. `WriteTransaction` covers every atomic stage, and
/// `RecoveryPlan` covers malformed current files, interrupted temp files, and
/// the required user confirmation.
mod property_11 {
    use std::collections::BTreeMap;

    use iss_logic::companion_checklist::DefinitionId;
    use iss_logic::companion_run::{
        Anomaly, CompletionStatus, CrossCheckOutcome, CrossCheckRecord, CurrentRecordSource,
        FieldValue, Gap, GapKind, IntegrityClose, MarkerReference, ObservationRecordRef,
        ObservationReference, PreservedFileKind, ProbeCheckStatus, Provenance, RecoverableRange,
        RecoveryConfirmation, RecoveryError, RecoveryPlan, Revision, RunRecord, SaveStatus,
        ScreenshotEvidence, ScreenshotFormat, SessionEvidence, SessionHeaderEvidence,
        SessionIntegrityState, SessionIntegrityStatus, SessionMetadataEvidence, StepRun,
        TempFileState, UiPlacement, WriteOutcome, WriteStage, WriteTransaction,
        find_forbidden_claim_key,
    };
    use iss_logic::companion_tail::{AffectedLineRange, IntegrityCounters};
    use proptest::prelude::*;
    use proptest::test_runner::TestCaseError;
    use serde_json::{Map, Value};

    const CASES: u32 = 256;
    const RUN_RECORD_FILE: &str = "run-record.json";
    const RUN_RECORD_TEMP_FILE: &str = "run-record.json.tmp";
    const RUN_RECORD_SCHEMA: u32 = 2;

    fn short_text() -> impl Strategy<Value = String> {
        "[a-z0-9 _-]{0,24}"
    }

    fn non_empty_text() -> impl Strategy<Value = String> {
        "[a-z0-9 _-]{1,24}"
    }

    fn scalar_value() -> impl Strategy<Value = Value> {
        prop_oneof![
            any::<i64>().prop_map(Value::from),
            any::<u64>().prop_map(Value::from),
            short_text().prop_map(Value::String),
            any::<bool>().prop_map(Value::Bool),
        ]
    }

    fn timestamp() -> impl Strategy<Value = String> {
        (0_u32..60, 0_u32..60, 0_u32..1_000).prop_map(|(minute, second, millis)| {
            format!("2026-12-06T16:{minute:02}:{second:02}.{millis:03}Z")
        })
    }

    fn sha256() -> impl Strategy<Value = String> {
        prop::collection::vec(prop::sample::select(b"0123456789abcdef".to_vec()), 64)
            .prop_map(|bytes| bytes.into_iter().map(char::from).collect())
    }

    fn session_id() -> impl Strategy<Value = String> {
        (0_u32..1_000_000, 0_u32..1_000)
            .prop_map(|(sequence, millis)| format!("20261206T1500{millis:03}Z-{sequence:06x}"))
    }

    fn run_id() -> impl Strategy<Value = String> {
        (0_u32..1_000_000, 0_u32..1_000)
            .prop_map(|(sequence, millis)| format!("20261206T1510{millis:03}Z-{sequence:06x}-0"))
    }

    fn probe_name() -> impl Strategy<Value = String> {
        prop::sample::select(vec![
            "inventory_layout",
            "reach_watch",
            "take_trace",
            "picker_scroll",
            "item_names",
            "entry_points",
        ])
        .prop_map(str::to_owned)
    }

    fn session_log_path() -> impl Strategy<Value = String> {
        prop::sample::select(vec![
            "session.jsonl",
            "session-2.jsonl",
            "logs/session.jsonl",
        ])
        .prop_map(str::to_owned)
    }

    fn definition_id() -> impl Strategy<Value = DefinitionId> {
        (probe_name(), 1_u32..=3, sha256()).prop_map(|(name, version, sha256)| DefinitionId {
            name,
            version,
            schema: 1,
            sha256,
        })
    }

    fn run_status() -> impl Strategy<Value = CompletionStatus> {
        prop::sample::select(vec![
            CompletionStatus::InProgress,
            CompletionStatus::Reopened,
            CompletionStatus::Completed,
            CompletionStatus::CompletedWithGaps,
        ])
    }

    fn step_status() -> impl Strategy<Value = CompletionStatus> {
        prop::sample::select(vec![
            CompletionStatus::NotStarted,
            CompletionStatus::InProgress,
            CompletionStatus::Complete,
            CompletionStatus::CompleteWithGaps,
            CompletionStatus::NotCovered,
            CompletionStatus::Blocked,
        ])
    }

    fn probe_check_status() -> impl Strategy<Value = ProbeCheckStatus> {
        prop::sample::select(vec![
            ProbeCheckStatus::NotRun,
            ProbeCheckStatus::Passed,
            ProbeCheckStatus::Failed,
            ProbeCheckStatus::NotApplicable,
        ])
    }

    fn cross_check_outcome() -> impl Strategy<Value = CrossCheckOutcome> {
        prop::sample::select(vec![
            CrossCheckOutcome::Match,
            CrossCheckOutcome::Mismatch,
            CrossCheckOutcome::Unresolved,
            CrossCheckOutcome::NotObserved,
        ])
    }

    fn gap_kind() -> impl Strategy<Value = GapKind> {
        prop::sample::select(vec![
            GapKind::MissingMarker,
            GapKind::MissingObservation,
            GapKind::MissingField,
            GapKind::MissingScreenshot,
            GapKind::MissingCrossCheck,
            GapKind::NotCovered,
            GapKind::SessionIntegrity,
            GapKind::Anomaly,
            GapKind::Other,
        ])
    }

    fn integrity_status() -> impl Strategy<Value = SessionIntegrityStatus> {
        prop::sample::select(vec![
            SessionIntegrityStatus::Waiting,
            SessionIntegrityStatus::Live,
            SessionIntegrityStatus::Paused,
            SessionIntegrityStatus::Stale,
            SessionIntegrityStatus::Malformed,
            SessionIntegrityStatus::Truncated,
            SessionIntegrityStatus::Closed,
            SessionIntegrityStatus::HeaderInvalid,
        ])
    }

    fn provenance() -> impl Strategy<Value = Provenance> {
        prop::sample::select(vec![
            Provenance::User,
            Provenance::Metadata,
            Provenance::Log,
            Provenance::Pipeline,
            Provenance::Checker,
        ])
    }

    fn revision() -> impl Strategy<Value = Revision> {
        (
            timestamp(),
            scalar_value(),
            scalar_value(),
            prop::option::of(short_text()),
        )
            .prop_map(|(at, previous, new, reason)| Revision {
                at,
                previous,
                new,
                reason,
                provenance: None,
            })
    }

    fn revisions() -> impl Strategy<Value = Vec<Revision>> {
        prop::collection::vec(revision(), 1..=3)
    }

    fn completion_revisions() -> impl Strategy<Value = Vec<Revision>> {
        prop::collection::vec(
            (
                timestamp(),
                run_status(),
                run_status(),
                prop::option::of(short_text()),
            )
                .prop_map(|(at, previous, new, reason)| {
                    Revision::new(at, previous.as_str(), new.as_str()).with_optional_reason(reason)
                }),
            1..=3,
        )
    }

    fn probe_check_revisions() -> impl Strategy<Value = Vec<Revision>> {
        prop::collection::vec(
            (
                timestamp(),
                probe_check_status(),
                probe_check_status(),
                prop::option::of(short_text()),
            )
                .prop_map(|(at, previous, new, reason)| {
                    Revision::new(at, previous.as_str(), new.as_str()).with_optional_reason(reason)
                }),
            1..=3,
        )
    }

    fn record_ref() -> impl Strategy<Value = ObservationRecordRef> {
        (
            1_u64..1_000_000,
            0_u64..1_000_000,
            timestamp(),
            any::<bool>(),
            scalar_value(),
        )
            .prop_map(|(seq, id, at, has_id, context)| {
                let line = usize::try_from(seq).unwrap_or(usize::MAX).saturating_add(1);
                let mut record = ObservationRecordRef::new(seq, line, at);
                if has_id {
                    record = record.with_id(id);
                }
                record.with_context("/data/snapshot", context)
            })
    }

    fn observation_reference() -> impl Strategy<Value = ObservationReference> {
        (
            prop::collection::vec(record_ref(), 1..=3),
            prop::option::of(any::<u64>()),
            any::<bool>(),
            prop::sample::select(vec!["inventory_snapshot", "reach_sample", "picker_window"]),
            prop::sample::select(vec!["observation", "marker"]),
            probe_name(),
            session_id(),
            0_u64..1_000_000,
        )
            .prop_map(
                |(
                    records,
                    marker_number,
                    layout_unverified,
                    selector,
                    kind,
                    probe,
                    session_id,
                    marker_seed,
                )| {
                    let mut reference =
                        ObservationReference::new(session_id, selector, probe, kind)
                            .with_layout_unverified(layout_unverified);
                    reference.records = records;
                    if let Some(number) = marker_number {
                        let (seq, line) = reference
                            .records
                            .first()
                            .map_or((marker_seed, 1), |record| {
                                (record.seq.saturating_sub(1), record.line.saturating_sub(1))
                            });
                        reference = reference.with_marker(MarkerReference::new(seq, line, number));
                    }
                    reference
                },
            )
    }

    fn field_value() -> impl Strategy<Value = FieldValue> {
        (
            scalar_value(),
            provenance(),
            observation_reference(),
            revisions(),
        )
            .prop_map(|(value, provenance, reference, revisions)| {
                let (reference, layout_unverified) = match provenance {
                    Provenance::Log => {
                        let layout_unverified = reference.layout_unverified;
                        (Some(reference), layout_unverified)
                    }
                    Provenance::User
                    | Provenance::Metadata
                    | Provenance::Pipeline
                    | Provenance::Checker => (None, false),
                };
                FieldValue {
                    value,
                    provenance,
                    reference,
                    layout_unverified,
                    revisions,
                }
            })
    }

    fn annotation_value() -> impl Strategy<Value = iss_logic::companion_run::AnnotationValue> {
        (non_empty_text(), observation_reference()).prop_map(|(label, reference)| {
            iss_logic::companion_run::AnnotationValue::new(label, reference)
        })
    }

    fn annotation() -> impl Strategy<Value = iss_logic::companion_run::Annotation> {
        (
            non_empty_text(),
            observation_reference(),
            prop::collection::vec(annotation_value(), 0..=2),
            revisions(),
        )
            .prop_map(|(label, reference, superseded, revisions)| {
                iss_logic::companion_run::Annotation {
                    id: "a-0".to_owned(),
                    label,
                    reference,
                    superseded,
                    revisions,
                    provenance: iss_logic::companion_run::RegistrationProvenance::User,
                    rule: None,
                }
            })
    }

    fn screenshot() -> impl Strategy<Value = ScreenshotEvidence> {
        (
            prop::sample::select(vec![ScreenshotFormat::Png, ScreenshotFormat::Jpeg]),
            1_u64..=26_214_400,
            non_empty_text(),
            prop::option::of(non_empty_text()),
            prop::option::of(short_text()),
            prop::option::of(timestamp()),
            timestamp(),
            prop::option::of(observation_reference()),
            revisions(),
        )
            .prop_map(
                |(
                    format,
                    byte_length,
                    source,
                    prompt_id,
                    caption,
                    source_modified_at,
                    imported_at,
                    reference,
                    revisions,
                )| {
                    let mut screenshot = ScreenshotEvidence::new(
                        "s-0".to_owned(),
                        "screenshots/shot-0.png".to_owned(),
                        imported_at,
                        byte_length,
                        format,
                    );
                    screenshot.prompt_id = prompt_id;
                    screenshot.caption = caption;
                    screenshot.source = source;
                    screenshot.source_modified_at = source_modified_at;
                    screenshot.reference = reference;
                    screenshot.revisions = revisions;
                    screenshot
                },
            )
    }

    fn cross_check() -> impl Strategy<Value = CrossCheckRecord> {
        (
            (
                non_empty_text(),
                non_empty_text(),
                non_empty_text(),
                prop::option::of(scalar_value()),
                prop::option::of(scalar_value()),
            ),
            (
                prop::option::of(observation_reference()),
                prop::option::of(cross_check_outcome()),
                prop::option::of(short_text()),
                prop::option::of(timestamp()),
                revisions(),
            ),
        )
            .prop_map(
                |(
                    (prompt_id, wording, probe_prompt, ui_value, probe_value),
                    (reference, outcome, discrepancy_note, recorded_at, revisions),
                )| CrossCheckRecord {
                    id: "cc-0".to_owned(),
                    prompt_id,
                    wording,
                    probe_prompt,
                    ui_value,
                    ui_provenance: Provenance::User,
                    probe_value,
                    reference,
                    outcome,
                    discrepancy_note,
                    recorded_at,
                    revisions,
                },
            )
    }

    fn anomaly() -> impl Strategy<Value = Anomaly> {
        (
            timestamp(),
            non_empty_text(),
            non_empty_text(),
            prop::option::of(observation_reference()),
            any::<bool>(),
            revisions(),
        )
            .prop_map(
                |(at, description, effect_on_coverage, reference, resolved, revisions)| Anomaly {
                    id: "x-0".to_owned(),
                    at,
                    description,
                    effect_on_coverage,
                    reference,
                    resolved,
                    revisions,
                },
            )
    }

    fn gap() -> impl Strategy<Value = Gap> {
        (
            (
                gap_kind(),
                non_empty_text(),
                prop::option::of(short_text()),
                prop::option::of(observation_reference()),
            ),
            (prop::option::of(short_text()), any::<bool>(), revisions()),
        )
            .prop_map(
                |((kind, expected, observed, reference), (note, resolved, revisions))| Gap {
                    id: "g-0".to_owned(),
                    kind,
                    expected,
                    observed,
                    reference,
                    note,
                    resolved,
                    revisions,
                },
            )
    }

    #[derive(Debug, Clone)]
    struct StepSpec {
        status: CompletionStatus,
        notes: String,
        not_covered_reason: Option<String>,
        revisions: Vec<Revision>,
        fields: Vec<FieldValue>,
        annotations: Vec<iss_logic::companion_run::Annotation>,
        screenshots: Vec<ScreenshotEvidence>,
        cross_checks: Vec<CrossCheckRecord>,
        anomalies: Vec<Anomaly>,
        gaps: Vec<Gap>,
    }

    impl StepSpec {
        fn build(&self, index: usize) -> StepRun {
            let mut step = StepRun::new(format!("step-{index}"));
            step.status = self.status;
            step.notes.clone_from(&self.notes);
            step.not_covered_reason.clone_from(&self.not_covered_reason);
            step.revisions.clone_from(&self.revisions);
            step.fields = self
                .fields
                .iter()
                .enumerate()
                .map(|(field_index, field)| (format!("field-{index}-{field_index}"), field.clone()))
                .collect::<BTreeMap<_, _>>();
            step.annotations = self
                .annotations
                .iter()
                .enumerate()
                .map(|(item_index, annotation)| {
                    let mut annotation = annotation.clone();
                    annotation.id = format!("a-{index}-{item_index}");
                    annotation
                })
                .collect();
            step.screenshots = self
                .screenshots
                .iter()
                .enumerate()
                .map(|(item_index, screenshot)| {
                    let mut screenshot = screenshot.clone();
                    screenshot.id = format!("s-{index}-{item_index}");
                    screenshot.relative_path = format!("screenshots/step-{index}-{item_index}.png");
                    screenshot
                })
                .collect();
            step.cross_checks = self
                .cross_checks
                .iter()
                .enumerate()
                .map(|(item_index, cross_check)| {
                    let mut cross_check = cross_check.clone();
                    cross_check.id = format!("cc-{index}-{item_index}");
                    cross_check
                })
                .collect();
            step.anomalies = self
                .anomalies
                .iter()
                .enumerate()
                .map(|(item_index, anomaly)| {
                    let mut anomaly = anomaly.clone();
                    anomaly.id = format!("x-{index}-{item_index}");
                    anomaly
                })
                .collect();
            step.gaps = self
                .gaps
                .iter()
                .enumerate()
                .map(|(item_index, gap)| {
                    let mut gap = gap.clone();
                    gap.id = format!("g-{index}-{item_index}");
                    gap
                })
                .collect();
            step
        }
    }

    fn step_spec() -> impl Strategy<Value = StepSpec> {
        (
            (
                step_status(),
                short_text(),
                prop::option::of(short_text()),
                revisions(),
            ),
            (
                prop::collection::vec(field_value(), 1..=2),
                prop::collection::vec(annotation(), 1..=2),
                prop::collection::vec(screenshot(), 1..=2),
                prop::collection::vec(cross_check(), 1..=2),
                prop::collection::vec(anomaly(), 1..=2),
                prop::collection::vec(gap(), 1..=2),
            ),
        )
            .prop_map(
                |(
                    (status, notes, not_covered_reason, revisions),
                    (fields, annotations, screenshots, cross_checks, anomalies, gaps),
                )| StepSpec {
                    status,
                    notes,
                    not_covered_reason,
                    revisions,
                    fields,
                    annotations,
                    screenshots,
                    cross_checks,
                    anomalies,
                    gaps,
                },
            )
    }

    fn integrity_counters() -> impl Strategy<Value = IntegrityCounters> {
        (
            0_u64..50,
            0_u64..50,
            0_u64..50,
            0_u64..50,
            0_u64..50,
            0_u64..50,
            0_u64..50,
        )
            .prop_map(
                |(
                    errors,
                    anomalies,
                    layout_unverified,
                    skipped_hooks,
                    dropped,
                    malformed,
                    out_of_order,
                )| IntegrityCounters {
                    errors,
                    anomalies,
                    layout_unverified,
                    skipped_hooks,
                    dropped,
                    malformed,
                    out_of_order,
                },
            )
    }

    fn affected_line_range() -> impl Strategy<Value = AffectedLineRange> {
        (1_usize..100, 1_usize..100, non_empty_text()).prop_map(|(start_line, end_line, reason)| {
            AffectedLineRange::new(start_line, end_line, reason)
        })
    }

    fn integrity() -> impl Strategy<Value = SessionIntegrityState> {
        (
            integrity_status(),
            prop::option::of(timestamp()),
            prop::option::of(any::<u64>()),
            prop::option::of((timestamp(), any::<u64>())),
            integrity_counters(),
            prop::collection::vec(affected_line_range(), 0..=2),
        )
            .prop_map(
                |(status, last_update, last_seq, close, counters, line_ranges)| {
                    SessionIntegrityState {
                        status,
                        last_update,
                        last_seq,
                        close: close.map(|(ended_at, observation_count)| {
                            IntegrityClose::new(ended_at, observation_count)
                        }),
                        counters,
                        line_ranges,
                    }
                },
            )
    }

    fn safe_unknown_metadata() -> impl Strategy<Value = Map<String, Value>> {
        prop::collection::vec((0_u32..10_000, scalar_value()), 0..=3).prop_map(|entries| {
            let mut map = Map::new();
            for (sequence, value) in entries {
                map.insert(format!("x-source-{sequence}"), value);
            }
            map
        })
    }

    fn metadata_evidence() -> impl Strategy<Value = SessionMetadataEvidence> {
        (
            (
                1_u32..3,
                session_id(),
                non_empty_text(),
                non_empty_text(),
                non_empty_text(),
                any::<bool>(),
            ),
            (
                prop::option::of(timestamp()),
                prop::collection::vec(non_empty_text(), 0..=3),
                prop::option::of(non_empty_text()),
                safe_unknown_metadata(),
            ),
        )
            .prop_map(
                |(
                    (schema, session_id, game_build, nmspy, pymhf, build_mismatch),
                    (started_at, probes, backup_dir, unknown),
                )| SessionMetadataEvidence {
                    schema,
                    session_id,
                    game_build,
                    nmspy,
                    pymhf,
                    build_mismatch,
                    started_at,
                    probes,
                    backup_dir,
                    unknown,
                },
            )
    }

    fn header_evidence() -> impl Strategy<Value = SessionHeaderEvidence> {
        (
            1_u32..3,
            session_id(),
            non_empty_text(),
            non_empty_text(),
            non_empty_text(),
            any::<bool>(),
            prop::collection::vec(non_empty_text(), 0..=3),
            timestamp(),
        )
            .prop_map(
                |(
                    schema,
                    session_id,
                    game_build,
                    nmspy,
                    pymhf,
                    build_mismatch,
                    probes,
                    started_at,
                )| SessionHeaderEvidence {
                    schema,
                    session_id,
                    game_build,
                    nmspy,
                    pymhf,
                    build_mismatch,
                    probes,
                    started_at,
                },
            )
    }

    fn session_evidence() -> impl Strategy<Value = SessionEvidence> {
        (metadata_evidence(), header_evidence(), integrity()).prop_map(
            |(metadata, header, integrity)| SessionEvidence {
                metadata,
                header,
                integrity,
            },
        )
    }

    fn ui_placement() -> impl Strategy<Value = UiPlacement> {
        (
            non_empty_text(),
            any::<i32>(),
            any::<i32>(),
            1_i32..4_000,
            1_i32..4_000,
            any::<i32>(),
            any::<i32>(),
            1_i32..2_000,
            1_i32..2_000,
        )
            .prop_map(
                |(monitor, x, y, width, height, rect_x, rect_y, rect_width, rect_height)| {
                    UiPlacement::new(
                        monitor,
                        [x, y, width, height],
                        [rect_x, rect_y, rect_width, rect_height],
                    )
                },
            )
    }

    #[derive(Debug, Clone)]
    struct RecordSpec {
        run_id: String,
        session_id: String,
        checklist: DefinitionId,
        probe: String,
        companion_version: String,
        session_log: String,
        created_at: String,
        updated_at: String,
        supersedes_run_id: Option<String>,
        probe_check: ProbeCheckStatus,
        completion: CompletionStatus,
        current_step_index: usize,
        ui_placement: UiPlacement,
        completion_revisions: Vec<Revision>,
        probe_check_revisions: Vec<Revision>,
        session_evidence: SessionEvidence,
        steps: Vec<StepSpec>,
    }

    impl RecordSpec {
        fn build(&self) -> RunRecord {
            let mut record = RunRecord::new(
                self.run_id.clone(),
                self.session_id.clone(),
                self.checklist.clone(),
                self.probe.clone(),
                self.companion_version.clone(),
                self.created_at.clone(),
            );
            record.session_log.clone_from(&self.session_log);
            record.updated_at.clone_from(&self.updated_at);
            record.probe_check = self.probe_check;
            record.completion = self.completion;
            record.session_evidence = self.session_evidence.clone();
            record.steps = self
                .steps
                .iter()
                .enumerate()
                .map(|(index, step)| step.build(index))
                .collect();
            record.current_step = format!("step-{}", self.current_step_index % self.steps.len());
            record.supersedes_run_id.clone_from(&self.supersedes_run_id);
            record.ui_placement = Some(self.ui_placement.clone());
            record
                .completion_revisions
                .clone_from(&self.completion_revisions);
            record
                .probe_check_revisions
                .clone_from(&self.probe_check_revisions);
            record
        }
    }

    fn record_spec() -> impl Strategy<Value = RecordSpec> {
        (
            (
                run_id(),
                session_id(),
                definition_id(),
                probe_name(),
                non_empty_text(),
                session_log_path(),
            ),
            (timestamp(), timestamp(), prop::option::of(run_id())),
            (
                probe_check_status(),
                run_status(),
                0_usize..3,
                ui_placement(),
                completion_revisions(),
                probe_check_revisions(),
            ),
            session_evidence(),
            prop::collection::vec(step_spec(), 1..=3),
        )
            .prop_map(
                |(
                    (run_id, session_id, checklist, probe, companion_version, session_log),
                    (created_at, updated_at, supersedes_run_id),
                    (
                        probe_check,
                        completion,
                        current_step_index,
                        ui_placement,
                        completion_revisions,
                        probe_check_revisions,
                    ),
                    session_evidence,
                    steps,
                )| RecordSpec {
                    run_id,
                    session_id,
                    checklist,
                    probe,
                    companion_version,
                    session_log,
                    created_at,
                    updated_at,
                    supersedes_run_id,
                    probe_check,
                    completion,
                    current_step_index,
                    ui_placement,
                    completion_revisions,
                    probe_check_revisions,
                    session_evidence,
                    steps,
                },
            )
    }

    fn assert_write_outcome(
        outcome: &WriteOutcome,
        old: Option<&RunRecord>,
        new: &RunRecord,
        fail_at: Option<WriteStage>,
    ) -> Result<(), TestCaseError> {
        prop_assert_eq!(outcome.old.as_ref(), old);
        prop_assert_eq!(&outcome.new, new);
        prop_assert_eq!(outcome.failed_stage, fail_at);
        match fail_at {
            None => {
                prop_assert!(outcome.is_saved());
                prop_assert!(!outcome.is_unsaved());
                prop_assert!(outcome.replaced_with_new());
                prop_assert!(!outcome.kept_old());
                prop_assert_eq!(outcome.current_record(), Some(new));
                prop_assert_eq!(outcome.current_source, CurrentRecordSource::New);
                prop_assert_eq!(outcome.save_status, SaveStatus::Saved);
                prop_assert_eq!(outcome.temp_file, TempFileState::Removed);
                prop_assert!(!outcome.temp_preserved());
            }
            Some(stage) => {
                prop_assert!(outcome.is_unsaved());
                prop_assert!(!outcome.is_saved());
                prop_assert!(!outcome.replaced_with_new());
                prop_assert!(outcome.kept_old());
                prop_assert_eq!(outcome.current_record(), old);
                prop_assert_eq!(outcome.current_source, CurrentRecordSource::Old);
                prop_assert_eq!(outcome.save_status, SaveStatus::Unsaved);
                prop_assert_eq!(outcome.in_memory(), new);
                match stage {
                    WriteStage::Serialize => {
                        prop_assert_eq!(outcome.temp_file, TempFileState::Absent);
                        prop_assert!(!outcome.temp_preserved());
                    }
                    WriteStage::Write => {
                        prop_assert_eq!(outcome.temp_file, TempFileState::Partial);
                        prop_assert!(outcome.temp_preserved());
                    }
                    WriteStage::Flush | WriteStage::Replace => {
                        prop_assert_eq!(outcome.temp_file, TempFileState::Complete);
                        prop_assert!(outcome.temp_preserved());
                    }
                }
            }
        }
        if let Some(current) = outcome.current_record() {
            prop_assert!(
                Some(current) == old || current == new,
                "current record is neither the complete old nor complete new value"
            );
        }
        Ok(())
    }

    #[derive(Debug, Clone, Copy)]
    enum RecoveryAction {
        Leave,
        Confirm,
        Decline,
    }

    fn recovery_action() -> impl Strategy<Value = RecoveryAction> {
        prop::sample::select(vec![
            RecoveryAction::Leave,
            RecoveryAction::Confirm,
            RecoveryAction::Decline,
        ])
    }

    #[derive(Debug, Clone)]
    struct RecoveryCase {
        malformed: bool,
        interrupted_temp: bool,
        suffix: u32,
        range: (usize, usize, String),
        recovery_record: RecordSpec,
        action: RecoveryAction,
    }

    impl RecoveryCase {
        fn plan(&self) -> (RecoveryPlan, Option<RecoverableRange>) {
            let expected_range = if self.malformed {
                Some(RecoverableRange::new(
                    self.range.0,
                    self.range.1,
                    self.range.2.clone(),
                ))
            } else {
                None
            };
            let mut plan = RecoveryPlan::none();
            if self.malformed {
                plan = RecoveryPlan::for_malformed(
                    RUN_RECORD_FILE,
                    format!("run-record.json.corrupt-{}", self.suffix),
                    expected_range.clone(),
                );
            }
            if self.interrupted_temp {
                plan = plan.preserving_temp(
                    RUN_RECORD_TEMP_FILE,
                    format!("run-record.json.tmp.preserved-{}", self.suffix),
                );
            }
            (plan, expected_range)
        }
    }

    fn recovery_case() -> impl Strategy<Value = RecoveryCase> {
        (
            any::<bool>(),
            any::<bool>(),
            any::<u32>(),
            (1_usize..50, 1_usize..50, non_empty_text()),
            record_spec(),
            recovery_action(),
        )
            .prop_map(
                |(malformed, interrupted_temp, suffix, range, recovery_record, action)| {
                    RecoveryCase {
                        malformed,
                        interrupted_temp,
                        suffix,
                        range,
                        recovery_record,
                        action,
                    }
                },
            )
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(CASES))]

        /// **Validates: Requirements 10.7, 10.8, 10.9, 13.1, 13.2, 13.3, 13.4, 13.5, 13.6, 13.7, 13.8, 13.9, 17.9**
        #[allow(clippy::too_many_lines)]
        #[test]
        fn run_record_round_trip_preserves_durable_evidence(spec in record_spec()) {
            let record = spec.build();
            prop_assert!(!record.has_duplicate_evidence_ids());
            prop_assert!(record.has_relative_references());

            let json = record.to_json().expect("complete record serializes");
            let value: Value = serde_json::from_str(&json).expect("serialized record is JSON");
            prop_assert!(
                find_forbidden_claim_key(&value).is_none(),
                "forbidden claim key in {json}"
            );

            let parsed = RunRecord::parse(&json).expect("complete record parses");
            prop_assert_eq!(&parsed, &record);
            prop_assert_eq!(parsed.schema, RUN_RECORD_SCHEMA);
            prop_assert_eq!(&parsed.run_id, &record.run_id);
            prop_assert_eq!(&parsed.session_id, &record.session_id);
            prop_assert_eq!(&parsed.checklist, &record.checklist);
            prop_assert_eq!(&parsed.session_log, &record.session_log);
            prop_assert_eq!(&parsed.session_evidence.metadata, &record.session_evidence.metadata);
            prop_assert_eq!(&parsed.session_evidence.header, &record.session_evidence.header);
            prop_assert_eq!(&parsed.session_evidence.integrity, &record.session_evidence.integrity);
            prop_assert_eq!(&parsed.steps, &record.steps);
            prop_assert_eq!(parsed.probe_check, record.probe_check);
            prop_assert_eq!(parsed.completion, record.completion);
            prop_assert_eq!(&parsed.ui_placement, &record.ui_placement);

            for (before, after) in record.steps.iter().zip(&parsed.steps) {
                prop_assert_eq!(&after.step_id, &before.step_id);
                prop_assert_eq!(after.status, before.status);
                prop_assert_eq!(&after.notes, &before.notes);
                prop_assert_eq!(&after.anomalies, &before.anomalies);
                prop_assert_eq!(&after.gaps, &before.gaps);
                prop_assert_eq!(&after.cross_checks, &before.cross_checks);
                for (field_id, field) in &before.fields {
                    prop_assert_eq!(after.fields[field_id].provenance, field.provenance);
                    prop_assert_eq!(&after.fields[field_id].reference, &field.reference);
                }
                for (left, right) in before.screenshots.iter().zip(&after.screenshots) {
                    prop_assert_eq!(&left.relative_path, &right.relative_path);
                    prop_assert!(iss_logic::companion_run::is_session_relative_reference(
                        &right.relative_path
                    ));
                }
            }

            // The only probe-check state is the user's mark. There is no
            // automatic checker result, Confidence_Tag, or Fact_Entry.
            prop_assert_eq!(
                value.get("probe_check").and_then(Value::as_str),
                Some(record.probe_check.as_str())
            );
            prop_assert!(!json.contains("Confidence_Tag"));
            prop_assert!(!json.contains("Fact_Entry"));
            prop_assert!(!json.contains("probe_check_result"));
            prop_assert!(!json.contains("checker_result"));
            prop_assert!(!json.contains("automatic_outcome"));
            for revision in &parsed.probe_check_revisions {
                for value in [&revision.previous, &revision.new] {
                    prop_assert!(
                        value
                            .as_str()
                            .and_then(ProbeCheckStatus::parse)
                            .is_some(),
                        "probe-check history is not a user-marked status: {value}"
                    );
                }
            }

            let reparsed = RunRecord::parse(
                &parsed.to_json().expect("parsed record serializes again"),
            )
            .expect("second serialization parses");
            prop_assert_eq!(&reparsed, &parsed);
        }

        /// **Validates: Requirements 10.7, 10.8, 10.9, 13.1, 13.2, 13.3, 13.4, 13.5, 13.6, 13.7, 13.8, 13.9, 17.9**
        #[test]
        fn write_transactions_keep_complete_old_or_new_evidence(
            old_spec in prop::option::of(record_spec()),
            new_spec in record_spec(),
            fail_at in prop::option::of(prop::sample::select(WriteStage::ALL.to_vec())),
        ) {
            let old = old_spec.map(|spec| spec.build());
            let new = new_spec.build();

            let success = WriteTransaction::new(old.clone(), new.clone()).commit();
            assert_write_outcome(&success, old.as_ref(), &new, None)?;

            for stage in WriteStage::ALL {
                let outcome = WriteTransaction::simulate(old.clone(), new.clone(), Some(stage));
                assert_write_outcome(&outcome, old.as_ref(), &new, Some(stage))?;
            }

            let selected = WriteTransaction::simulate(old.clone(), new.clone(), fail_at);
            assert_write_outcome(&selected, old.as_ref(), &new, fail_at)?;
        }

        /// **Validates: Requirements 10.7, 10.8, 10.9, 13.1, 13.2, 13.3, 13.4, 13.5, 13.6, 13.7, 13.8, 13.9, 17.9**
        #[allow(clippy::too_many_lines)]
        #[test]
        fn recovery_plans_preserve_damage_and_require_confirmation(
            case in recovery_case(),
        ) {
            let (mut plan, expected_range) = case.plan();
            let recovery_record = case.recovery_record.build();
            let expected_count = usize::from(case.malformed) + usize::from(case.interrupted_temp);
            let preserved_snapshot = plan.preserved_files.clone();

            prop_assert_eq!(plan.preserved_files.len(), expected_count);
            prop_assert_eq!(&plan.recoverable_range, &expected_range);

            if case.malformed {
                let file = plan
                    .preserved(PreservedFileKind::MalformedRecord)
                    .expect("malformed current artifact is preserved");
                prop_assert_eq!(file.original_path.as_str(), RUN_RECORD_FILE);
                prop_assert_eq!(
                    &file.preserved_path,
                    &format!("run-record.json.corrupt-{}", case.suffix)
                );
            } else {
                prop_assert!(plan.preserved(PreservedFileKind::MalformedRecord).is_none());
            }
            if case.interrupted_temp {
                let file = plan
                    .preserved(PreservedFileKind::InterruptedTemp)
                    .expect("interrupted temp artifact is preserved");
                prop_assert_eq!(file.original_path.as_str(), RUN_RECORD_TEMP_FILE);
                prop_assert_eq!(
                    &file.preserved_path,
                    &format!("run-record.json.tmp.preserved-{}", case.suffix)
                );
            } else {
                prop_assert!(plan.preserved(PreservedFileKind::InterruptedTemp).is_none());
            }

            // The reported range is exactly the normalized input range; no
            // range is invented when only an interrupted temp file exists.
            if let Some(range) = &plan.recoverable_range {
                prop_assert!(range.start_line >= 1);
                prop_assert!(range.end_line >= range.start_line);
                prop_assert_eq!(range.start_line, case.range.0);
                prop_assert_eq!(range.end_line, case.range.1.max(case.range.0));
                prop_assert_eq!(&range.reason, &case.range.2);
            } else {
                prop_assert!(!case.malformed);
            }

            if expected_count == 0 {
                prop_assert_eq!(plan.confirmation, RecoveryConfirmation::NotRequired);
                prop_assert!(!plan.requires_confirmation());
                prop_assert!(!plan.can_create_recovery_record());
                prop_assert_eq!(
                    plan.authorize(recovery_record.clone()),
                    Err(RecoveryError::NoRecoveryNeeded)
                );
            } else {
                prop_assert_eq!(plan.confirmation, RecoveryConfirmation::Required);
                prop_assert!(plan.requires_confirmation());
                prop_assert!(!plan.can_create_recovery_record());
                prop_assert_eq!(
                    plan.authorize(recovery_record.clone()),
                    Err(RecoveryError::ConfirmationRequired)
                );
            }

            match case.action {
                RecoveryAction::Leave => {
                    prop_assert_eq!(&plan.preserved_files, &preserved_snapshot);
                }
                RecoveryAction::Confirm => {
                    plan.confirm();
                    prop_assert_eq!(&plan.preserved_files, &preserved_snapshot);
                    if expected_count == 0 {
                        prop_assert_eq!(
                            plan.confirmation,
                            RecoveryConfirmation::NotRequired
                        );
                        prop_assert!(!plan.can_create_recovery_record());
                        prop_assert_eq!(
                            plan.authorize(recovery_record.clone()),
                            Err(RecoveryError::NoRecoveryNeeded)
                        );
                    } else {
                        prop_assert_eq!(plan.confirmation, RecoveryConfirmation::Confirmed);
                        prop_assert!(plan.can_create_recovery_record());
                        let write = plan
                            .authorize(recovery_record.clone())
                            .expect("confirmed recovery is authorized");
                        prop_assert_eq!(&write.record, &recovery_record);
                        prop_assert_eq!(&write.preserved_files, &preserved_snapshot);
                        let parsed = RunRecord::parse(
                            &write
                                .record
                                .to_json()
                                .expect("recovery record serializes"),
                        )
                        .expect("recovery record parses");
                        prop_assert_eq!(&parsed, &write.record);
                    }
                }
                RecoveryAction::Decline => {
                    plan.decline();
                    prop_assert_eq!(&plan.preserved_files, &preserved_snapshot);
                    if expected_count == 0 {
                        prop_assert_eq!(
                            plan.confirmation,
                            RecoveryConfirmation::NotRequired
                        );
                        prop_assert_eq!(
                            plan.authorize(recovery_record.clone()),
                            Err(RecoveryError::NoRecoveryNeeded)
                        );
                    } else {
                        prop_assert_eq!(plan.confirmation, RecoveryConfirmation::Declined);
                        prop_assert!(!plan.can_create_recovery_record());
                        prop_assert_eq!(
                            plan.authorize(recovery_record.clone()),
                            Err(RecoveryError::Declined)
                        );
                    }
                }
            }

            // No path creates a recovery write without explicit confirmation.
            if plan.confirmation != RecoveryConfirmation::Confirmed {
                prop_assert!(!plan.can_create_recovery_record());
            }
            prop_assert_eq!(&plan.preserved_files, &preserved_snapshot);
        }
    }
}
