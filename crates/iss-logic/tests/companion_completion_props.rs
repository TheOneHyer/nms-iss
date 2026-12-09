// Feature: probe-session-companion, Property 13: Evidence readiness and completion follow declared policy
//! Property 13: Evidence readiness and completion follow declared policy
//!
//! **Validates: Requirements 5.4, 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8**
//!
//! Generated checklist policies and run states vary required/optional Markers,
//! `Probe_Snapshots`, `Step_Fields`, screenshots, and `Cross_Checks`, together with
//! anomalies, not-covered outcomes, session-integrity failures, and user
//! status edits. Readiness is checked against an independent expectation
//! derived from the generated policy, never from the production gap code.
//!
//! The properties assert that:
//! - readiness is derived from declared evidence independently of the
//!   user-selected `Completion_Status`;
//! - navigation, focus-like actions, elapsed time, and log activity never mark
//!   a step complete or advance the run;
//! - plain `completed` is offered only when every required policy item is
//!   satisfied, and `completed-with-gaps` requires an explicit reason;
//! - the final persistence outcomes pass only in save -> reload -> dump ->
//!   compare order, and deviations stay visible as anomalies/gaps;
//! - editing a completed step or run reopens it with the prior status in
//!   history.
//!
//! No I/O, mocks, Windows, game, or GUI dependencies are used.

use std::collections::{BTreeMap, BTreeSet};

use iss_logic::companion_checklist::{
    ChecklistDefinition, ChecklistStep, CrossCheckPrompt, DefinitionId, FieldSource, FieldType,
    ObservationSpec, Phase, ScreenshotPrompt, StepField,
};
use iss_logic::companion_run::{
    AffectedLineRange, Annotation, Anomaly, CompletionError, CompletionOffer, CompletionStatus,
    CrossCheckOutcome, CrossCheckRecord, EvidenceGap, FieldValue, Gap, GapKind, IntegrityClose,
    IntegrityCounters, ObservationRecordRef, ObservationReference, ProbeCheckStatus, Provenance,
    RunRecord, ScreenshotEvidence, ScreenshotFailure, ScreenshotFormat, SessionEvidence,
    SessionIntegrityState, SessionIntegrityStatus, StepRun,
};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;
use serde_json::{Value, json};

const CASES: u32 = 256;
const SESSION_ID: &str = "20261206T150000Z-3fa2";
const RUN_ID: &str = "20261206T151000.123Z-1234-0";
const PROBE: &str = "inventory_layout";
const STEP_ID: &str = "stable-world-baseline";
const LOG_SELECTOR: &str = "snapshot_a";
const AT: &str = "2026-12-06T15:02:03.456Z";
const LATER: &str = "2026-12-06T16:00:00Z";
const SELECTORS: [&str; 2] = ["snapshot_a", "snapshot_b"];
const STEP_STATUSES: [CompletionStatus; 6] = [
    CompletionStatus::NotStarted,
    CompletionStatus::InProgress,
    CompletionStatus::Complete,
    CompletionStatus::CompleteWithGaps,
    CompletionStatus::NotCovered,
    CompletionStatus::Blocked,
];
const RUN_STEP_STATUSES: [CompletionStatus; 5] = [
    CompletionStatus::NotStarted,
    CompletionStatus::InProgress,
    CompletionStatus::Complete,
    CompletionStatus::CompleteWithGaps,
    CompletionStatus::Blocked,
];

// ---------------------------------------------------------------------------
// Generated policy/evidence model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    Integer,
    Enum,
    String,
    Boolean,
}

impl FieldKind {
    const fn field_type(self) -> FieldType {
        match self {
            Self::Integer => FieldType::Integer,
            Self::Enum => FieldType::Enum,
            Self::String => FieldType::String,
            Self::Boolean => FieldType::Boolean,
        }
    }

    fn valid_value(self) -> Value {
        match self {
            Self::Integer => json!(7),
            Self::Enum => json!("alpha"),
            Self::String => json!("observed"),
            Self::Boolean => json!(true),
        }
    }

    fn empty_value() -> Value {
        json!("")
    }

    fn invalid_value(self) -> Value {
        match self {
            Self::Integer => json!(99),
            Self::Enum => json!("gamma"),
            Self::String => json!(""),
            Self::Boolean => json!("yes"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldState {
    Missing,
    Valid,
    Empty,
    Invalid,
    WrongProvenance,
    LayoutUnverified,
}

#[derive(Debug, Clone)]
struct FieldPolicy {
    id: String,
    kind: FieldKind,
    required: bool,
    source: FieldSource,
    state: FieldState,
}

#[derive(Debug, Clone)]
struct ObsPolicy {
    selector: String,
    min_count: u32,
    expected_id: bool,
    matching: u32,
    mismatch: bool,
}

#[derive(Debug, Clone, Copy)]
enum ShotState {
    Missing,
    Success { associated: bool },
    Failure { resolved: bool },
    SuccessAndFailure { associated: bool },
}

#[derive(Debug, Clone)]
struct ShotPolicy {
    id: String,
    association: String,
    required: bool,
    state: ShotState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefState {
    Absent,
    NoReference,
    Empty,
    WrongSelector,
    Correct,
}

#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
struct CrossState {
    ui: bool,
    user_provenance: bool,
    outcome: bool,
    reference: RefState,
    layout_unverified: bool,
}

#[derive(Debug, Clone)]
struct CrossPolicy {
    id: String,
    selector: String,
    required_reference: bool,
    state: CrossState,
}

#[derive(Debug, Clone, Copy)]
enum AnomalyKind {
    MarkerMismatch,
    Persistence,
    ScreenshotFailure,
    Generic,
}

impl AnomalyKind {
    const fn description(self) -> &'static str {
        match self {
            Self::MarkerMismatch => "marker/snapshot mismatch: marker 2 and snapshot 2 disagree",
            Self::Persistence => "persistence order deviation: compare recorded before dump",
            Self::ScreenshotFailure => "screenshot failed to save",
            Self::Generic => "unexpected probe value",
        }
    }

    const fn gap_kind(self) -> GapKind {
        match self {
            Self::MarkerMismatch => GapKind::MarkerSnapshotMismatch,
            Self::Persistence => GapKind::PersistenceOrder,
            Self::ScreenshotFailure => GapKind::ScreenshotFailure,
            Self::Generic => GapKind::Anomaly,
        }
    }
}

#[derive(Debug, Clone)]
struct AnomalySpec {
    id: String,
    kind: AnomalyKind,
    resolved: bool,
}

#[derive(Debug, Clone)]
struct StoredGapSpec {
    id: String,
    kind: GapKind,
    resolved: bool,
}

#[derive(Debug, Clone)]
struct StepSpec {
    required_markers: u32,
    observed_markers: u32,
    observations: Vec<ObsPolicy>,
    fields: Vec<FieldPolicy>,
    screenshots: Vec<ShotPolicy>,
    cross_checks: Vec<CrossPolicy>,
    anomalies: Vec<AnomalySpec>,
    stored_gaps: Vec<StoredGapSpec>,
    allow_not_covered: bool,
}

#[derive(Debug, Clone)]
struct SessionSpec {
    status: SessionIntegrityStatus,
    last_seq: Option<u64>,
    close: Option<(String, u64)>,
    counters: IntegrityCounters,
    line_ranges: Vec<AffectedLineRange>,
}

#[derive(Debug, Clone, Default)]
struct ExpectedStep {
    ready: bool,
    observed_markers: u32,
    missing_markers: u32,
    missing_observations: Vec<String>,
    missing_fields: Vec<String>,
    missing_screenshots: Vec<String>,
    missing_cross_checks: Vec<String>,
    unresolved_anomalies: usize,
    required_kinds: BTreeSet<&'static str>,
    informational_kinds: BTreeSet<&'static str>,
}

#[derive(Debug, Clone, Default)]
struct ExpectedSession {
    ready: bool,
    kinds: BTreeSet<&'static str>,
}

// ---------------------------------------------------------------------------
// Strategies
// ---------------------------------------------------------------------------

fn field_kind() -> impl Strategy<Value = FieldKind> {
    prop::sample::select(&[
        FieldKind::Integer,
        FieldKind::Enum,
        FieldKind::String,
        FieldKind::Boolean,
    ])
}

fn field_source() -> impl Strategy<Value = FieldSource> {
    prop::sample::select(&[FieldSource::User, FieldSource::Metadata, FieldSource::Log])
}

fn field_state(kind: FieldKind, source: &FieldSource) -> impl Strategy<Value = FieldState> + use<> {
    let mut states = vec![
        FieldState::Missing,
        FieldState::Valid,
        FieldState::Empty,
        FieldState::WrongProvenance,
    ];
    if kind != FieldKind::String {
        states.push(FieldState::Invalid);
    }
    if source == &FieldSource::Log {
        states.push(FieldState::LayoutUnverified);
    }
    prop::sample::select(states)
}

fn field_seed() -> impl Strategy<Value = (FieldKind, FieldSource, bool, FieldState)> {
    (field_kind(), field_source(), any::<bool>()).prop_flat_map(|(kind, source, required)| {
        field_state(kind, &source).prop_map(move |state| (kind, source.clone(), required, state))
    })
}

fn observation_seed() -> impl Strategy<Value = (u32, bool, u32, bool)> {
    (0_u32..=2, any::<bool>(), 0_u32..=3, any::<bool>())
}

fn shot_state() -> impl Strategy<Value = ShotState> {
    prop_oneof![
        Just(ShotState::Missing),
        any::<bool>().prop_map(|associated| ShotState::Success { associated }),
        any::<bool>().prop_map(|resolved| ShotState::Failure { resolved }),
        any::<bool>().prop_map(|associated| ShotState::SuccessAndFailure { associated }),
    ]
}

fn shot_seed() -> impl Strategy<Value = (usize, bool, ShotState)> {
    (0_usize..3, any::<bool>(), shot_state())
}

fn ref_state() -> impl Strategy<Value = RefState> {
    prop::sample::select(&[
        RefState::Absent,
        RefState::NoReference,
        RefState::Empty,
        RefState::WrongSelector,
        RefState::Correct,
    ])
}

fn cross_state() -> impl Strategy<Value = CrossState> {
    (
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        ref_state(),
        any::<bool>(),
    )
        .prop_map(
            |(ui, user_provenance, outcome, reference, layout_unverified)| CrossState {
                ui,
                user_provenance,
                outcome,
                reference,
                layout_unverified,
            },
        )
}

fn cross_seed() -> impl Strategy<Value = (usize, bool, CrossState)> {
    (0_usize..2, any::<bool>(), cross_state())
}

fn anomaly_kind() -> impl Strategy<Value = AnomalyKind> {
    prop::sample::select(&[
        AnomalyKind::MarkerMismatch,
        AnomalyKind::Persistence,
        AnomalyKind::ScreenshotFailure,
        AnomalyKind::Generic,
    ])
}

fn anomaly_seed() -> impl Strategy<Value = (AnomalyKind, bool)> {
    (anomaly_kind(), any::<bool>())
}

fn stored_gap_kind() -> impl Strategy<Value = GapKind> {
    prop::sample::select(&[
        GapKind::Anomaly,
        GapKind::SessionIntegrity,
        GapKind::Other,
        GapKind::MissingField,
    ])
}

fn stored_gap_seed() -> impl Strategy<Value = (GapKind, bool)> {
    (stored_gap_kind(), any::<bool>())
}

#[allow(clippy::type_complexity)]
fn step_spec_inner() -> impl Strategy<Value = StepSpec> {
    let policy = (
        0_u32..=2,
        0_u32..=3,
        prop::collection::vec(observation_seed(), 0..=2),
        prop::collection::vec(field_seed(), 0..=3),
        any::<bool>(),
    );
    let evidence = (
        prop::collection::vec(shot_seed(), 0..=2),
        prop::collection::vec(cross_seed(), 0..=2),
        prop::collection::vec(anomaly_seed(), 0..=2),
        prop::collection::vec(stored_gap_seed(), 0..=2),
    );
    (policy, evidence).prop_map(
        |(
            (required_markers, observed_markers, observation_seeds, field_seeds, allow_not_covered),
            (shot_seeds, cross_seeds, anomaly_seeds, stored_gap_seeds),
        )| {
            let observations = observation_seeds
                .into_iter()
                .enumerate()
                .map(
                    |(index, (min_count, expected_id, matching, mismatch))| ObsPolicy {
                        selector: SELECTORS[index].to_owned(),
                        min_count,
                        expected_id,
                        matching,
                        mismatch,
                    },
                )
                .collect();
            let fields = field_seeds
                .into_iter()
                .enumerate()
                .map(|(index, (kind, source, required, state))| FieldPolicy {
                    id: format!("field-{index}"),
                    kind,
                    required,
                    source,
                    state,
                })
                .collect();
            let screenshots = shot_seeds
                .into_iter()
                .enumerate()
                .map(|(index, (association, required, state))| ShotPolicy {
                    id: format!("shot-{index}"),
                    association: if association < SELECTORS.len() {
                        SELECTORS[association].to_owned()
                    } else {
                        "other".to_owned()
                    },
                    required,
                    state,
                })
                .collect();
            let cross_checks = cross_seeds
                .into_iter()
                .enumerate()
                .map(
                    |(index, (selector, required_reference, state))| CrossPolicy {
                        id: format!("cc-{index}"),
                        selector: SELECTORS[selector].to_owned(),
                        required_reference,
                        state,
                    },
                )
                .collect();
            let anomalies = anomaly_seeds
                .into_iter()
                .enumerate()
                .map(|(index, (kind, resolved))| AnomalySpec {
                    id: format!("anomaly-{index}"),
                    kind,
                    resolved,
                })
                .collect();
            let stored_gaps = stored_gap_seeds
                .into_iter()
                .enumerate()
                .map(|(index, (kind, resolved))| StoredGapSpec {
                    id: format!("gap-{index}"),
                    kind,
                    resolved,
                })
                .collect();
            StepSpec {
                required_markers,
                observed_markers,
                observations,
                fields,
                screenshots,
                cross_checks,
                anomalies,
                stored_gaps,
                allow_not_covered,
            }
        },
    )
}

fn step_spec() -> impl Strategy<Value = StepSpec> {
    step_spec_inner()
}

fn ready_step_spec() -> StepSpec {
    StepSpec {
        required_markers: 0,
        observed_markers: 0,
        observations: Vec::new(),
        fields: Vec::new(),
        screenshots: Vec::new(),
        cross_checks: Vec::new(),
        anomalies: Vec::new(),
        stored_gaps: Vec::new(),
        allow_not_covered: false,
    }
}

fn gapped_step_spec() -> StepSpec {
    StepSpec {
        fields: vec![FieldPolicy {
            id: "field-0".to_owned(),
            kind: FieldKind::String,
            required: true,
            source: FieldSource::User,
            state: FieldState::Missing,
        }],
        ..ready_step_spec()
    }
}

fn step_status() -> impl Strategy<Value = CompletionStatus> {
    prop::sample::select(&STEP_STATUSES)
}

fn run_step_status() -> impl Strategy<Value = CompletionStatus> {
    prop::sample::select(&RUN_STEP_STATUSES)
}

fn integrity_status() -> impl Strategy<Value = SessionIntegrityStatus> {
    prop::sample::select(&[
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

fn integrity_counters() -> impl Strategy<Value = IntegrityCounters> {
    (
        0_u64..=3,
        0_u64..=3,
        0_u64..=3,
        0_u64..=3,
        0_u64..=3,
        0_u64..=3,
        0_u64..=3,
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
            )| {
                IntegrityCounters {
                    errors,
                    anomalies,
                    layout_unverified,
                    skipped_hooks,
                    dropped,
                    malformed,
                    out_of_order,
                }
            },
        )
}

fn affected_line_range() -> impl Strategy<Value = AffectedLineRange> {
    (1_usize..20, 1_usize..20)
        .prop_map(|(start, end)| AffectedLineRange::new(start, end, "truncation"))
}

fn session_spec() -> impl Strategy<Value = SessionSpec> {
    (
        integrity_status(),
        prop::option::of(0_u64..10),
        prop::option::of(0_u64..20),
        integrity_counters(),
        prop::collection::vec(affected_line_range(), 0..=2),
    )
        .prop_map(
            |(status, last_seq, close, counters, line_ranges)| SessionSpec {
                status,
                last_seq,
                close: close.map(|count| (AT.to_owned(), count)),
                counters,
                line_ranges,
            },
        )
}

fn closed_session_spec() -> SessionSpec {
    SessionSpec {
        status: SessionIntegrityStatus::Closed,
        last_seq: Some(10),
        close: Some((AT.to_owned(), 4)),
        counters: IntegrityCounters::default(),
        line_ranges: Vec::new(),
    }
}

fn permutation(values: Vec<usize>) -> impl Strategy<Value = Vec<usize>> {
    Just(values).prop_shuffle()
}

// ---------------------------------------------------------------------------
// Builders
// ---------------------------------------------------------------------------

fn record_reference(
    selector: &str,
    seq: u64,
    id: i64,
    layout_unverified: bool,
) -> ObservationReference {
    let line = usize::try_from(seq).unwrap_or(usize::MAX).saturating_add(1);
    ObservationReference::new(SESSION_ID, selector, PROBE, "observation")
        .with_record(ObservationRecordRef::new(seq, line, AT).with_id(json!(id)))
        .with_layout_unverified(layout_unverified)
}

fn marker_reference(seq: u64) -> ObservationReference {
    let line = usize::try_from(seq).unwrap_or(usize::MAX).saturating_add(1);
    ObservationReference::new(SESSION_ID, "marker", PROBE, "marker")
        .with_record(ObservationRecordRef::new(seq, line, AT).with_id(json!(seq)))
}

fn build_field(policy: &FieldPolicy) -> StepField {
    StepField {
        id: policy.id.clone(),
        label: format!("Field {}", policy.id),
        field_type: policy.kind.field_type(),
        required: policy.required,
        source: policy.source.clone(),
        help: "Read the value.".to_owned(),
        unit: (policy.kind == FieldKind::Integer).then(|| "slots".to_owned()),
        allowed: if policy.kind == FieldKind::Enum {
            vec!["alpha".to_owned(), "beta".to_owned()]
        } else {
            Vec::new()
        },
        min: (policy.kind == FieldKind::Integer).then_some(1.0),
        max: (policy.kind == FieldKind::Integer).then_some(20.0),
        metadata_pointer: (policy.source == FieldSource::Metadata)
            .then(|| "/game_build".to_owned()),
        selector: (policy.source == FieldSource::Log).then(|| LOG_SELECTOR.to_owned()),
        value_pointer: (policy.source == FieldSource::Log).then(|| "/data/value".to_owned()),
    }
}

fn insert_field(run: &mut StepRun, policy: &FieldPolicy, seq: &mut u64) {
    if policy.state == FieldState::Missing {
        return;
    }
    let value = match policy.state {
        FieldState::Missing => return,
        FieldState::Valid | FieldState::LayoutUnverified | FieldState::WrongProvenance => {
            policy.kind.valid_value()
        }
        FieldState::Empty => FieldKind::empty_value(),
        FieldState::Invalid => policy.kind.invalid_value(),
    };
    let mut stored = match &policy.source {
        FieldSource::User => FieldValue::new(value, Provenance::User),
        FieldSource::Metadata => FieldValue::new(value, Provenance::Metadata),
        FieldSource::Log => {
            let layout_unverified = policy.state == FieldState::LayoutUnverified;
            let reference = record_reference(LOG_SELECTOR, *seq, 7, layout_unverified);
            *seq += 1;
            FieldValue::from_log(value, reference)
        }
        FieldSource::Pipeline { .. } => FieldValue::new(value, Provenance::Pipeline),
        FieldSource::Checker { .. } => FieldValue::new(value, Provenance::Checker),
    };
    if policy.state == FieldState::WrongProvenance {
        stored.provenance = match &policy.source {
            FieldSource::User => Provenance::Metadata,
            FieldSource::Metadata | FieldSource::Log => Provenance::User,
            FieldSource::Pipeline { .. } => Provenance::Checker,
            FieldSource::Checker { .. } => Provenance::Pipeline,
        };
    }
    run.fields.insert(policy.id.clone(), stored);
}

fn insert_screenshot(run: &mut StepRun, policy: &ShotPolicy, seq: &mut u64) {
    let success = matches!(
        policy.state,
        ShotState::Success { .. } | ShotState::SuccessAndFailure { .. }
    );
    if success {
        let associated = matches!(
            policy.state,
            ShotState::Success { associated: true }
                | ShotState::SuccessAndFailure { associated: true }
        );
        let mut screenshot = ScreenshotEvidence::new(
            policy.id.clone(),
            format!("screenshots/{}.png", policy.id),
            AT.to_owned(),
            1_024,
            ScreenshotFormat::Png,
        );
        screenshot.prompt_id = Some(policy.id.clone());
        let selector = if associated {
            policy.association.as_str()
        } else {
            "unassociated"
        };
        screenshot.reference = Some(record_reference(selector, *seq, 7, false));
        *seq += 1;
        run.screenshots.push(screenshot);
    }
    let failed = matches!(
        policy.state,
        ShotState::Failure { .. } | ShotState::SuccessAndFailure { .. }
    );
    if failed {
        let resolved = matches!(policy.state, ShotState::Failure { resolved: true });
        let mut failure =
            ScreenshotFailure::new(format!("{}-failure", policy.id), AT, "PNG decode failed")
                .with_prompt(policy.id.clone());
        failure.resolved = resolved;
        run.screenshot_failures.push(failure);
    }
}

fn insert_cross_check(run: &mut StepRun, policy: &CrossPolicy, seq: &mut u64) {
    if policy.state.reference == RefState::Absent {
        return;
    }
    let mut record = CrossCheckRecord::new(
        policy.id.clone(),
        policy.id.clone(),
        "Read the game UI value.".to_owned(),
    );
    "Inspect the probe value.".clone_into(&mut record.probe_prompt);
    if policy.state.ui {
        record.ui_value = Some(json!(5));
    }
    if !policy.state.user_provenance {
        record.ui_provenance = Provenance::Metadata;
    }
    if policy.state.outcome {
        record.outcome = Some(CrossCheckOutcome::Match);
    }
    record.reference = match policy.state.reference {
        RefState::Absent | RefState::NoReference => None,
        RefState::Empty => Some(
            ObservationReference::new(SESSION_ID, policy.selector.clone(), PROBE, "observation")
                .with_layout_unverified(policy.state.layout_unverified),
        ),
        RefState::WrongSelector => {
            let reference = record_reference("other", *seq, 7, policy.state.layout_unverified);
            *seq += 1;
            Some(reference)
        }
        RefState::Correct => {
            let reference =
                record_reference(&policy.selector, *seq, 7, policy.state.layout_unverified);
            *seq += 1;
            Some(reference)
        }
    };
    record.recorded_at = Some(AT.to_owned());
    run.cross_checks.push(record);
}

#[allow(clippy::too_many_lines)]
fn build_step(spec: &StepSpec) -> (ChecklistStep, StepRun) {
    let mut step = ChecklistStep {
        id: STEP_ID.to_owned(),
        order: 10,
        phase: Phase::Procedure,
        title: "Stable-world baseline".to_owned(),
        instruction: "Capture the baseline.".to_owned(),
        next_action: "Confirm the evidence.".to_owned(),
        expected: vec!["Required evidence is present.".to_owned()],
        source: "docs/testing/probe-sessions.md#test".to_owned(),
        required_markers: spec.required_markers,
        observations: Vec::new(),
        fields: Vec::new(),
        screenshots: Vec::new(),
        cross_checks: Vec::new(),
        allow_not_covered: spec.allow_not_covered,
    };
    let mut run = StepRun::new(STEP_ID);
    let mut seq = 1_000_u64;

    for marker in 0..spec.observed_markers {
        let marker_seq = u64::from(marker) + 1;
        run.annotations.push(Annotation::new(
            format!("marker-{marker_seq}"),
            format!("Marker {marker_seq}"),
            marker_reference(marker_seq),
        ));
    }

    for policy in &spec.observations {
        step.observations.push(ObservationSpec {
            selector: policy.selector.clone(),
            min_count: policy.min_count,
            expected_id: policy.expected_id.then_some(toml::Value::Integer(7)),
        });
        if policy.min_count == 0 {
            continue;
        }
        for _ in 0..policy.matching {
            run.annotations.push(Annotation::new(
                format!("snapshot-{seq}"),
                "Snapshot".to_owned(),
                record_reference(&policy.selector, seq, 7, false),
            ));
            seq += 1;
        }
        if policy.mismatch {
            let id = if policy.expected_id { 99 } else { 7 };
            run.annotations.push(Annotation::new(
                format!("snapshot-{seq}"),
                "Snapshot".to_owned(),
                record_reference(&policy.selector, seq, id, false),
            ));
            seq += 1;
        }
    }

    for policy in &spec.fields {
        step.fields.push(build_field(policy));
        insert_field(&mut run, policy, &mut seq);
    }

    for policy in &spec.screenshots {
        step.screenshots.push(ScreenshotPrompt {
            id: policy.id.clone(),
            prompt: "Capture the grid.".to_owned(),
            association: policy.association.clone(),
            required: policy.required,
        });
        insert_screenshot(&mut run, policy, &mut seq);
    }

    for policy in &spec.cross_checks {
        step.cross_checks.push(CrossCheckPrompt {
            id: policy.id.clone(),
            ui_prompt: "Read the game UI value.".to_owned(),
            probe_prompt: "Inspect the probe value.".to_owned(),
            selector: policy.selector.clone(),
            value_pointer: "/data/value".to_owned(),
            required_reference: policy.required_reference,
            outcomes: vec![
                "match".to_owned(),
                "mismatch".to_owned(),
                "unresolved".to_owned(),
                "not-observed".to_owned(),
            ],
        });
        insert_cross_check(&mut run, policy, &mut seq);
    }

    for policy in &spec.anomalies {
        let mut anomaly = Anomaly::new(
            policy.id.clone(),
            AT.to_owned(),
            policy.kind.description().to_owned(),
            "evidence coverage is affected".to_owned(),
        );
        anomaly.resolved = policy.resolved;
        run.anomalies.push(anomaly);
    }

    for policy in &spec.stored_gaps {
        let mut gap = Gap::new(
            policy.id.clone(),
            policy.kind,
            "a recorded expectation".to_owned(),
        );
        gap.resolved = policy.resolved;
        run.gaps.push(gap);
    }

    (step, run)
}

fn build_definition(step: ChecklistStep) -> ChecklistDefinition {
    ChecklistDefinition {
        schema: 1,
        name: "completion-test".to_owned(),
        version: 1,
        title: "Completion test".to_owned(),
        probes: vec![PROBE.to_owned()],
        source: "docs/testing/probe-sessions.md#test".to_owned(),
        selectors: BTreeMap::new(),
        steps: vec![step],
    }
}

fn definition_id(definition: &ChecklistDefinition) -> DefinitionId {
    DefinitionId {
        name: definition.name.clone(),
        version: definition.version,
        schema: definition.schema,
        sha256: "test".to_owned(),
    }
}

fn build_session_evidence(spec: &SessionSpec) -> SessionEvidence {
    let mut evidence = SessionEvidence::default();
    SESSION_ID.clone_into(&mut evidence.metadata.session_id);
    SESSION_ID.clone_into(&mut evidence.header.session_id);
    evidence.integrity = SessionIntegrityState {
        status: spec.status,
        last_update: Some(AT.to_owned()),
        last_seq: spec.last_seq,
        close: spec
            .close
            .as_ref()
            .map(|(ended_at, count)| IntegrityClose::new(ended_at.clone(), *count)),
        counters: spec.counters,
        line_ranges: spec.line_ranges.clone(),
    };
    evidence
}

fn build_record(
    definition: &ChecklistDefinition,
    run: StepRun,
    session_evidence: SessionEvidence,
) -> RunRecord {
    let mut record = RunRecord::new(
        RUN_ID,
        SESSION_ID,
        definition_id(definition),
        PROBE,
        "0.1.0",
        AT,
    );
    record.session_evidence = session_evidence;
    STEP_ID.clone_into(&mut record.current_step);
    record.steps.push(run);
    record
}

fn persistence_definition() -> ChecklistDefinition {
    let steps = [
        ("save", Phase::PersistenceSave),
        ("reload", Phase::PersistenceReload),
        ("dump", Phase::PersistenceDump),
        ("compare", Phase::PersistenceCompare),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (id, phase))| ChecklistStep {
        id: id.to_owned(),
        order: 900 + u32::try_from(index).unwrap_or(u32::MAX) * 10,
        phase,
        title: id.to_owned(),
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
    ChecklistDefinition {
        schema: 1,
        name: "persistence-test".to_owned(),
        version: 1,
        title: "Persistence test".to_owned(),
        probes: vec![PROBE.to_owned()],
        source: "docs/testing/probe-sessions.md#persistence".to_owned(),
        selectors: BTreeMap::new(),
        steps,
    }
}

fn persistence_record(definition: &ChecklistDefinition) -> RunRecord {
    let mut record = RunRecord::new(
        RUN_ID,
        SESSION_ID,
        definition_id(definition),
        PROBE,
        "0.1.0",
        AT,
    );
    record.session_evidence = build_session_evidence(&closed_session_spec());
    "save".clone_into(&mut record.current_step);
    for step in &definition.steps {
        record.ensure_step(&step.id);
    }
    record
}

// ---------------------------------------------------------------------------
// Independent expectations
// ---------------------------------------------------------------------------

fn counters_nonzero(counters: &IntegrityCounters) -> bool {
    counters.errors > 0
        || counters.anomalies > 0
        || counters.layout_unverified > 0
        || counters.skipped_hooks > 0
        || counters.dropped > 0
        || counters.malformed > 0
        || counters.out_of_order > 0
}

fn expected_field_gap(policy: &FieldPolicy) -> Option<GapKind> {
    if !policy.required {
        return None;
    }
    match policy.state {
        FieldState::Valid => None,
        FieldState::LayoutUnverified => Some(GapKind::LayoutUnverified),
        FieldState::Missing
        | FieldState::Empty
        | FieldState::Invalid
        | FieldState::WrongProvenance => Some(GapKind::MissingField),
    }
}

fn expected_screenshot(policy: &ShotPolicy) -> (Option<GapKind>, bool) {
    match (policy.required, policy.state) {
        (
            true,
            ShotState::Missing
            | ShotState::Failure { resolved: true }
            | ShotState::Success { associated: false }
            | ShotState::SuccessAndFailure { associated: false },
        ) => (Some(GapKind::MissingScreenshot), false),
        (true, ShotState::Failure { resolved: false }) => (Some(GapKind::ScreenshotFailure), false),
        (false, ShotState::Failure { resolved: false }) => (Some(GapKind::ScreenshotFailure), true),
        _ => (None, false),
    }
}

fn expected_cross_check(policy: &CrossPolicy) -> (bool, bool) {
    if !policy.required_reference {
        return (false, false);
    }
    let reference_missing = matches!(
        policy.state.reference,
        RefState::Absent | RefState::NoReference | RefState::Empty | RefState::WrongSelector
    );
    let missing = reference_missing
        || !policy.state.ui
        || !policy.state.user_provenance
        || !policy.state.outcome;
    let layout_unverified = policy.state.layout_unverified
        && !matches!(
            policy.state.reference,
            RefState::Absent | RefState::NoReference
        );
    (missing, layout_unverified)
}

fn expected_step(spec: &StepSpec) -> ExpectedStep {
    let mut expected = ExpectedStep {
        ready: true,
        observed_markers: spec.observed_markers,
        ..ExpectedStep::default()
    };
    expected.missing_markers = spec.required_markers.saturating_sub(spec.observed_markers);
    if expected.missing_markers > 0 {
        expected
            .required_kinds
            .insert(GapKind::MissingMarker.as_str());
    }

    for policy in &spec.observations {
        if policy.min_count == 0 {
            continue;
        }
        let extra_matching = u32::from(policy.mismatch && !policy.expected_id);
        let observed = policy.matching.saturating_add(extra_matching);
        if observed < policy.min_count {
            expected.missing_observations.push(policy.selector.clone());
            expected
                .required_kinds
                .insert(GapKind::MissingObservation.as_str());
        }
        if policy.mismatch && policy.expected_id {
            expected
                .required_kinds
                .insert(GapKind::MarkerSnapshotMismatch.as_str());
        }
    }

    for policy in &spec.fields {
        if let Some(kind) = expected_field_gap(policy) {
            expected.missing_fields.push(policy.id.clone());
            expected.required_kinds.insert(kind.as_str());
        }
    }

    for policy in &spec.screenshots {
        let (kind, informational) = expected_screenshot(policy);
        if let Some(kind) = kind {
            if informational {
                expected.informational_kinds.insert(kind.as_str());
            } else {
                expected.missing_screenshots.push(policy.id.clone());
                expected.required_kinds.insert(kind.as_str());
            }
        }
    }

    for policy in &spec.cross_checks {
        let (missing, layout_unverified) = expected_cross_check(policy);
        if missing {
            expected.missing_cross_checks.push(policy.id.clone());
            expected
                .required_kinds
                .insert(GapKind::MissingCrossCheck.as_str());
        }
        if layout_unverified {
            expected
                .required_kinds
                .insert(GapKind::LayoutUnverified.as_str());
        }
    }

    for anomaly in &spec.anomalies {
        if !anomaly.resolved {
            expected.unresolved_anomalies += 1;
            expected
                .required_kinds
                .insert(anomaly.kind.gap_kind().as_str());
        }
    }

    for gap in &spec.stored_gaps {
        if !gap.resolved {
            expected.required_kinds.insert(gap.kind.as_str());
        }
    }

    expected.ready = expected.required_kinds.is_empty();
    expected
}

fn expected_session(spec: &SessionSpec) -> ExpectedSession {
    let log_present = spec.status != SessionIntegrityStatus::Waiting
        || spec.last_seq.is_some()
        || spec.close.is_some()
        || counters_nonzero(&spec.counters);
    let mut kinds = BTreeSet::new();
    if log_present {
        if spec.close.is_none() {
            kinds.insert(GapKind::MissingClose.as_str());
        }
        if matches!(
            spec.status,
            SessionIntegrityStatus::Malformed
                | SessionIntegrityStatus::Truncated
                | SessionIntegrityStatus::HeaderInvalid
        ) {
            kinds.insert(GapKind::SessionIntegrity.as_str());
        }
        if spec.counters.skipped_hooks > 0 {
            kinds.insert(GapKind::SkippedHook.as_str());
        }
        if spec.counters.layout_unverified > 0 {
            kinds.insert(GapKind::LayoutUnverified.as_str());
        }
        if spec.counters.errors > 0
            || spec.counters.dropped > 0
            || spec.counters.malformed > 0
            || spec.counters.out_of_order > 0
            || !spec.line_ranges.is_empty()
        {
            kinds.insert(GapKind::SessionIntegrity.as_str());
        }
        if spec.counters.anomalies > 0 {
            kinds.insert(GapKind::Anomaly.as_str());
        }
    } else {
        kinds.insert(GapKind::IncompleteSession.as_str());
        kinds.insert(GapKind::MissingSessionLog.as_str());
    }
    ExpectedSession {
        ready: kinds.is_empty(),
        kinds,
    }
}

fn required_kinds(gaps: &[EvidenceGap]) -> BTreeSet<&'static str> {
    gaps.iter()
        .filter(|gap| gap.required)
        .map(|gap| gap.kind.as_str())
        .collect()
}

fn informational_kinds(gaps: &[EvidenceGap]) -> BTreeSet<&'static str> {
    gaps.iter()
        .filter(|gap| !gap.required)
        .map(|gap| gap.kind.as_str())
        .collect()
}

// `prop_assert!` stringifies its tokens as a format string, so struct-variant
// patterns containing `{ .. }` cannot be used directly inside it. These
// predicates keep the checks readable without that macro limitation.
fn error_matches(
    result: &Result<CompletionStatus, CompletionError>,
    predicate: impl Fn(&CompletionError) -> bool,
) -> bool {
    matches!(result, Err(error) if predicate(error))
}

fn is_steps_not_terminal(result: &Result<CompletionStatus, CompletionError>) -> bool {
    error_matches(result, |error| {
        matches!(error, CompletionError::StepsNotTerminal { .. })
    })
}

fn is_gap_reason_required(result: &Result<CompletionStatus, CompletionError>) -> bool {
    error_matches(result, |error| {
        matches!(error, CompletionError::GapReasonRequired { .. })
    })
}

fn is_no_gaps_for_completed_with_gaps(result: &Result<CompletionStatus, CompletionError>) -> bool {
    error_matches(result, |error| {
        matches!(error, CompletionError::NoGapsForCompletedWithGaps { .. })
    })
}

fn is_invalid_step_status(result: &Result<CompletionStatus, CompletionError>) -> bool {
    error_matches(result, |error| {
        matches!(error, CompletionError::InvalidStepStatus { .. })
    })
}

fn is_gaps_remain(result: &Result<CompletionStatus, CompletionError>) -> bool {
    error_matches(result, |error| {
        matches!(error, CompletionError::GapsRemain { .. })
    })
}

fn is_not_covered_not_allowed(result: &Result<CompletionStatus, CompletionError>) -> bool {
    error_matches(result, |error| {
        matches!(error, CompletionError::NotCoveredNotAllowed { .. })
    })
}

fn is_not_covered_reason_required(result: &Result<CompletionStatus, CompletionError>) -> bool {
    error_matches(result, |error| {
        matches!(error, CompletionError::NotCoveredReasonRequired { .. })
    })
}

// ---------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 5.4, 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8**
    #[test]
    fn step_readiness_matches_declared_policy_and_ignores_user_status(
        spec in step_spec(),
        status in step_status(),
    ) {
        let (step, mut run) = build_step(&spec);
        run.status = status;
        let expected = expected_step(&spec);
        let baseline = run.readiness(&step);

        prop_assert_eq!(baseline.status, status);
        prop_assert_eq!(baseline.ready, expected.ready, "readiness {:?}", baseline.gaps);
        prop_assert_eq!(baseline.observed_markers, expected.observed_markers);
        prop_assert_eq!(baseline.missing_markers, expected.missing_markers);
        prop_assert_eq!(
            &baseline.missing_observations,
            &expected.missing_observations
        );
        prop_assert_eq!(&baseline.missing_fields, &expected.missing_fields);
        prop_assert_eq!(&baseline.missing_screenshots, &expected.missing_screenshots);
        prop_assert_eq!(
            &baseline.missing_cross_checks,
            &expected.missing_cross_checks
        );
        prop_assert_eq!(baseline.unresolved_anomalies, expected.unresolved_anomalies);
        prop_assert_eq!(required_kinds(&baseline.gaps), expected.required_kinds);
        prop_assert_eq!(
            informational_kinds(&baseline.gaps),
            expected.informational_kinds
        );
        prop_assert_eq!(
            baseline.gaps.iter().any(|gap| gap.required),
            !expected.ready
        );

        // The user-selected status is a separate field; it never changes the
        // evidence-derived result.
        for other in STEP_STATUSES {
            run.status = other;
            let actual = run.readiness(&step);
            prop_assert_eq!(actual.status, other);
            prop_assert_eq!(actual.ready, baseline.ready);
            prop_assert_eq!(&actual.gaps, &baseline.gaps);
            prop_assert_eq!(actual.missing_markers, baseline.missing_markers);
            prop_assert_eq!(&actual.missing_observations, &baseline.missing_observations);
            prop_assert_eq!(&actual.missing_fields, &baseline.missing_fields);
            prop_assert_eq!(&actual.missing_screenshots, &baseline.missing_screenshots);
            prop_assert_eq!(&actual.missing_cross_checks, &baseline.missing_cross_checks);
            prop_assert_eq!(actual.unresolved_anomalies, baseline.unresolved_anomalies);
        }
    }

    /// **Validates: Requirements 5.4, 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8**
    #[test]
    fn navigation_and_log_activity_never_complete_or_advance(
        spec in step_spec(),
        status in step_status(),
    ) {
        let (step, mut run) = build_step(&spec);
        run.status = status;
        let definition = build_definition(step);
        let mut record = build_record(
            &definition,
            run,
            build_session_evidence(&closed_session_spec()),
        );
        let before_status = record.steps[0].status;
        let before_completion = record.completion;
        let before_annotations = record.steps[0].annotations.len();

        // Explicit user navigation, a clock update, a user-marked probe-check
        // status, and log-derived annotation activity are all non-completing.
        record.set_current_step("some-other-step");
        record.touch(LATER);
        record.set_probe_check(LATER, ProbeCheckStatus::Passed, None);
        record
            .step_mut(STEP_ID)
            .expect("step")
            .add_annotation(Annotation::new(
                "log-activity".to_owned(),
                "New log evidence".to_owned(),
                record_reference(LOG_SELECTOR, 9_999, 7, false),
            ));

        prop_assert_eq!(record.current_step.as_str(), "some-other-step");
        prop_assert_eq!(record.steps[0].status, before_status);
        prop_assert_eq!(record.completion, before_completion);
        prop_assert_eq!(record.probe_check, ProbeCheckStatus::Passed);
        prop_assert_eq!(record.steps[0].annotations.len(), before_annotations + 1);

        let offer = record.completion_offer(&definition);
        prop_assert_eq!(record.completion_offer(&definition), offer);
        prop_assert_eq!(
            record.completion,
            before_completion,
            "reading completion_offer must not commit it"
        );
        if !status.is_terminal_step() {
            prop_assert_eq!(offer, CompletionOffer::NotReady);
        }
    }

    /// **Validates: Requirements 5.4, 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8**
    #[test]
    fn step_completion_requires_readiness_or_gap_reason(spec in step_spec()) {
        let (step, run) = build_step(&spec);
        let expected = expected_step(&spec);

        let mut plain = run.clone();
        let plain_result = plain.complete(&step, LATER, None);
        if expected.ready {
            prop_assert_eq!(plain_result, Ok(CompletionStatus::Complete));
            prop_assert_eq!(plain.status, CompletionStatus::Complete);
            prop_assert_eq!(
                plain.revisions.last().and_then(|revision| revision.new.as_str()),
                Some("complete")
            );
        } else {
            match plain_result {
                Err(CompletionError::GapsRemain { gaps }) => {
                    prop_assert!(!gaps.is_empty());
                    prop_assert!(gaps.iter().all(|gap| gap.required));
                    prop_assert_eq!(required_kinds(&gaps), expected.required_kinds);
                }
                other => {
                    return Err(TestCaseError::fail(format!(
                        "expected GapsRemain, got {other:?}"
                    )));
                }
            }
            prop_assert_eq!(plain.status, run.status);
        }

        let mut without_reason = run.clone();
        let without_reason_result = without_reason.complete_with_gaps(&step, LATER, None);
        if expected.ready {
            prop_assert!(is_no_gaps_for_completed_with_gaps(&without_reason_result));
        } else {
            prop_assert!(is_gap_reason_required(&without_reason_result));
        }
        prop_assert_eq!(without_reason.status, run.status);

        let mut blank = run.clone();
        let blank_result = blank.complete_with_gaps(&step, LATER, Some("   ".to_owned()));
        if expected.ready {
            prop_assert!(is_no_gaps_for_completed_with_gaps(&blank_result));
        } else {
            prop_assert!(is_gap_reason_required(&blank_result));
        }
        prop_assert_eq!(blank.status, run.status);

        let mut with_reason = run.clone();
        let with_reason_result =
            with_reason.complete_with_gaps(&step, LATER, Some("state unavailable".to_owned()));
        if expected.ready {
            prop_assert!(is_no_gaps_for_completed_with_gaps(&with_reason_result));
            prop_assert_eq!(with_reason.status, run.status);
        } else {
            prop_assert_eq!(
                with_reason_result,
                Ok(CompletionStatus::CompleteWithGaps)
            );
            prop_assert_eq!(with_reason.status, CompletionStatus::CompleteWithGaps);
            prop_assert!(with_reason.has_completion_reason());
            prop_assert_eq!(
                with_reason
                    .revisions
                    .last()
                    .and_then(|revision| revision.reason.as_deref()),
                Some("state unavailable")
            );
        }

        let mut invalid = run;
        let invalid_result =
            invalid.complete_as(&step, LATER, CompletionStatus::Blocked, None);
        prop_assert!(is_invalid_step_status(&invalid_result));
    }

    /// **Validates: Requirements 5.4, 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8**
    #[test]
    fn run_completion_offer_and_reason_follow_policy(
        spec in step_spec(),
        status in run_step_status(),
        session in session_spec(),
    ) {
        let (step, mut run) = build_step(&spec);
        run.status = status;
        let definition = build_definition(step);
        let record = build_record(&definition, run, build_session_evidence(&session));
        let expected = expected_step(&spec);
        let session_expected = expected_session(&session);
        let run_ready = expected.ready && session_expected.ready;
        let all_terminal = status.is_terminal_step();
        let expected_offer = if !all_terminal {
            CompletionOffer::NotReady
        } else if run_ready {
            CompletionOffer::Completed
        } else {
            CompletionOffer::CompletedWithGaps
        };

        prop_assert_eq!(record.completion_offer(&definition), expected_offer);
        prop_assert_eq!(record.completion, CompletionStatus::InProgress);

        let mut plain = record.clone();
        let plain_result =
            plain.complete_run(&definition, LATER, CompletionStatus::Completed, None);
        if !all_terminal {
            prop_assert!(is_steps_not_terminal(&plain_result));
            prop_assert_eq!(plain.completion, CompletionStatus::InProgress);
        } else if run_ready {
            prop_assert_eq!(plain_result, Ok(CompletionStatus::Completed));
            prop_assert_eq!(plain.completion, CompletionStatus::Completed);
        } else {
            match plain_result {
                Err(CompletionError::GapsRemain { gaps }) => {
                    prop_assert!(!gaps.is_empty());
                    let mut expected_kinds = expected.required_kinds.clone();
                    expected_kinds.extend(session_expected.kinds.iter().copied());
                    prop_assert_eq!(required_kinds(&gaps), expected_kinds);
                }
                other => {
                    return Err(TestCaseError::fail(format!(
                        "expected GapsRemain, got {other:?}"
                    )));
                }
            }
            prop_assert_eq!(plain.completion, CompletionStatus::InProgress);
        }

        let mut gapped = record;
        let no_reason = gapped.complete_run(
            &definition,
            LATER,
            CompletionStatus::CompletedWithGaps,
            None,
        );
        if !all_terminal {
            prop_assert!(is_steps_not_terminal(&no_reason));
        } else if run_ready {
            prop_assert!(is_no_gaps_for_completed_with_gaps(&no_reason));
        } else {
            prop_assert!(is_gap_reason_required(&no_reason));
            let blank = gapped.complete_run(
                &definition,
                LATER,
                CompletionStatus::CompletedWithGaps,
                Some("  ".to_owned()),
            );
            prop_assert!(is_gap_reason_required(&blank));
            let with_reason = gapped.complete_run(
                &definition,
                LATER,
                CompletionStatus::CompletedWithGaps,
                Some("evidence unavailable".to_owned()),
            );
            prop_assert_eq!(with_reason, Ok(CompletionStatus::CompletedWithGaps));
            prop_assert_eq!(gapped.completion, CompletionStatus::CompletedWithGaps);
            prop_assert_eq!(
                gapped
                    .completion_revisions
                    .last()
                    .and_then(|revision| revision.reason.as_deref()),
                Some("evidence unavailable")
            );
        }
    }

    /// **Validates: Requirements 5.4, 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8**
    #[test]
    fn persistence_completion_actions_enforce_save_reload_dump_compare_order(
        order in permutation(vec![0, 1, 2, 3]),
    ) {
        let definition = persistence_definition();
        let mut record = persistence_record(&definition);
        let ids = ["save", "reload", "dump", "compare"];

        for (attempt, index) in order.into_iter().enumerate() {
            let at = format!("2026-12-06T16:00:{attempt:02}Z");
            let before: Vec<bool> = ids
                .iter()
                .map(|id| {
                    record
                        .step(id)
                        .expect("persistence step")
                        .status
                        .is_terminal_step()
                })
                .collect();
            let result = record.complete_step(
                &definition,
                ids[index],
                &at,
                CompletionStatus::Complete,
                None,
            );
            match result {
                Ok(CompletionStatus::Complete) => {
                    for earlier in 0..index {
                        prop_assert!(
                            before[earlier],
                            "{} completed before {}",
                            ids[index],
                            ids[earlier]
                        );
                    }
                }
                Err(CompletionError::PersistenceOrder {
                    step_id,
                    missing_previous,
                }) => {
                    prop_assert_eq!(step_id, ids[index]);
                    prop_assert!(!missing_previous.is_empty());
                    prop_assert!(
                        (0..index).any(|earlier| !before[earlier]),
                        "{} was rejected with an earlier phase already terminal",
                        ids[index]
                    );
                    let step = record.step(ids[index]).expect("persistence step");
                    prop_assert!(!step.status.is_terminal_step());
                    prop_assert!(
                        step.anomalies
                            .iter()
                            .any(|anomaly| anomaly.description.contains("persistence order"))
                    );
                }
                other => {
                    return Err(TestCaseError::fail(format!(
                        "unexpected completion result for {}: {other:?}",
                        ids[index]
                    )));
                }
            }
        }

        // Successful explicit completions can only produce a terminal prefix.
        for later in 0..ids.len() {
            let terminal = record
                .step(ids[later])
                .expect("persistence step")
                .status
                .is_terminal_step();
            if terminal {
                for earlier in 0..later {
                    prop_assert!(
                        record
                            .step(ids[earlier])
                            .expect("persistence step")
                            .status
                            .is_terminal_step(),
                        "{} is terminal while {} is not",
                        ids[later],
                        ids[earlier]
                    );
                }
            }
        }
        prop_assert!(record.persistence_order_holds(&definition));
    }

    /// **Validates: Requirements 5.4, 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8**
    #[test]
    #[allow(clippy::too_many_lines)]
    fn persistence_order_state_matches_prefix_and_time_order(
        terminal in (any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>()),
        times in (0_u8..5, 0_u8..5, 0_u8..5, 0_u8..5),
    ) {
        let definition = persistence_definition();
        let mut record = persistence_record(&definition);
        let ids = ["save", "reload", "dump", "compare"];
        let terminal = [terminal.0, terminal.1, terminal.2, terminal.3];
        let times = [times.0, times.1, times.2, times.3];

        for index in 0..ids.len() {
            if terminal[index] {
                let at = format!("2026-12-06T16:00:{:02}Z", times[index]);
                record
                    .step_mut(ids[index])
                    .expect("persistence step")
                    .set_status(at, CompletionStatus::Complete, None);
            }
        }

        let mut prefix_ok = true;
        for later in 1..ids.len() {
            if terminal[later] && (0..later).any(|earlier| !terminal[earlier]) {
                prefix_ok = false;
            }
        }
        let mut times_ok = true;
        for earlier in 0..ids.len() {
            for later in earlier + 1..ids.len() {
                if terminal[earlier] && terminal[later] && times[later] < times[earlier] {
                    times_ok = false;
                }
            }
        }
        let valid = prefix_ok && times_ok;
        let all_terminal = terminal.iter().all(|value| *value);

        prop_assert_eq!(record.persistence_order_holds(&definition), valid);
        let readiness = record.readiness(&definition);
        prop_assert_eq!(readiness.persistence_order_valid, valid);
        prop_assert_eq!(readiness.order_gaps.is_empty(), valid);
        // Order is reported separately from evidence readiness.
        prop_assert!(readiness.ready);
        let expected_offer = if !all_terminal {
            CompletionOffer::NotReady
        } else if valid {
            CompletionOffer::Completed
        } else {
            CompletionOffer::CompletedWithGaps
        };
        prop_assert_eq!(record.completion_offer(&definition), expected_offer);

        let mut plain = record.clone();
        let plain_result =
            plain.complete_run(&definition, LATER, CompletionStatus::Completed, None);
        if !all_terminal {
            prop_assert!(is_steps_not_terminal(&plain_result));
        } else if valid {
            prop_assert_eq!(plain_result, Ok(CompletionStatus::Completed));
        } else {
            match plain_result {
                Err(CompletionError::GapsRemain { gaps }) => {
                    prop_assert!(gaps.iter().any(|gap| gap.kind == GapKind::PersistenceOrder));
                }
                other => {
                    return Err(TestCaseError::fail(format!(
                        "expected persistence GapsRemain, got {other:?}"
                    )));
                }
            }
        }

        let mut gapped = record.clone();
        let gapped_result = gapped.complete_run(
            &definition,
            LATER,
            CompletionStatus::CompletedWithGaps,
            Some("order deviation".to_owned()),
        );
        if !all_terminal {
            prop_assert!(is_steps_not_terminal(&gapped_result));
        } else if valid {
            prop_assert!(is_no_gaps_for_completed_with_gaps(&gapped_result));
        } else {
            prop_assert_eq!(gapped_result, Ok(CompletionStatus::CompletedWithGaps));
        }

        let violations = record.persistence_order_violations(&definition);
        prop_assert_eq!(violations.is_empty(), valid);
        let mut with_anomalies = record;
        let added = with_anomalies.record_persistence_order_anomalies(&definition, LATER);
        prop_assert_eq!(added, violations.len());
        if !valid {
            let summary = with_anomalies.gap_summary(&definition);
            prop_assert!(
                summary
                    .iter()
                    .any(|gap| gap.kind == GapKind::PersistenceOrder)
            );
        }
    }

    /// **Validates: Requirements 5.4, 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8**
    #[test]
    fn session_gap_summary_reports_incomplete_and_integrity_states(session in session_spec()) {
        let expected = expected_session(&session);
        let (step, mut run) = build_step(&ready_step_spec());
        run.status = CompletionStatus::Complete;
        let definition = build_definition(step);
        let record = build_record(&definition, run, build_session_evidence(&session));

        let readiness = record.readiness(&definition);
        prop_assert_eq!(readiness.session_complete, expected.ready);
        prop_assert_eq!(required_kinds(&readiness.gaps), expected.kinds.clone());
        prop_assert_eq!(
            record.gap_summary(&definition).gaps,
            readiness.gaps,
            "the consolidated summary must match run readiness"
        );
        prop_assert_eq!(
            record.completion_offer(&definition),
            if expected.ready {
                CompletionOffer::Completed
            } else {
                CompletionOffer::CompletedWithGaps
            }
        );

        let mut plain = record;
        let result = plain.complete_run(&definition, LATER, CompletionStatus::Completed, None);
        if expected.ready {
            prop_assert_eq!(result, Ok(CompletionStatus::Completed));
        } else {
            match result {
                Err(CompletionError::GapsRemain { gaps }) => {
                    prop_assert_eq!(required_kinds(&gaps), expected.kinds);
                }
                other => {
                    return Err(TestCaseError::fail(format!(
                        "expected session GapsRemain, got {other:?}"
                    )));
                }
            }
        }
    }

    /// **Validates: Requirements 5.4, 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8**
    #[test]
    #[allow(clippy::too_many_lines)]
    fn editing_completed_step_reopens_with_prior_status_in_history(
        prior in prop::sample::select(&[
            CompletionStatus::Complete,
            CompletionStatus::CompleteWithGaps,
        ]),
        edit in prop::sample::select(&[
            "notes",
            "field",
            "annotation",
            "screenshot",
            "anomaly",
            "gap",
            "not-covered-reason",
        ]),
    ) {
        let spec = if prior == CompletionStatus::Complete {
            ready_step_spec()
        } else {
            gapped_step_spec()
        };
        let (step, mut run) = build_step(&spec);
        if prior == CompletionStatus::Complete {
            prop_assert_eq!(run.complete(&step, LATER, None), Ok(CompletionStatus::Complete));
        } else {
            prop_assert_eq!(
                run.complete_with_gaps(&step, LATER, Some("missing field".to_owned())),
                Ok(CompletionStatus::CompleteWithGaps)
            );
        }
        prop_assert_eq!(run.status, prior);
        let completed_run = run.clone();

        match edit {
            "notes" => run.set_notes(LATER, "edited".to_owned(), Some("fix".to_owned())),
            "field" => run.set_field(
                "field-extra",
                json!("value"),
                Provenance::User,
                LATER,
                Some("fix".to_owned()),
            ),
            "annotation" => run.add_annotation_at(
                LATER,
                Annotation::new(
                    "a-edit".to_owned(),
                    "edited label".to_owned(),
                    record_reference(LOG_SELECTOR, 5_000, 7, false),
                ),
            ),
            "screenshot" => {
                let mut screenshot = ScreenshotEvidence::new(
                    "s-edit".to_owned(),
                    "screenshots/edit.png".to_owned(),
                    LATER.to_owned(),
                    1_024,
                    ScreenshotFormat::Png,
                );
                screenshot.prompt_id = Some("shot-edit".to_owned());
                screenshot.reference = Some(record_reference(LOG_SELECTOR, 5_001, 7, false));
                run.add_screenshot(screenshot);
            }
            "anomaly" => run.add_anomaly(Anomaly::new(
                "anomaly-edit".to_owned(),
                LATER.to_owned(),
                "unexpected edit".to_owned(),
                "requires review".to_owned(),
            )),
            "gap" => run.add_gap_at(
                LATER,
                Gap::new("gap-edit".to_owned(), GapKind::Other, "expectation".to_owned()),
            ),
            "not-covered-reason" => run.set_not_covered_reason(
                LATER,
                Some("recorded reason".to_owned()),
                Some("fix".to_owned()),
            ),
            other => {
                return Err(TestCaseError::fail(format!("unknown edit {other}")));
            }
        }

        prop_assert_eq!(run.status, CompletionStatus::InProgress);
        prop_assert_eq!(run.status_revisions.len(), 1);
        prop_assert_eq!(&run.status_revisions[0].previous, &json!(prior.as_str()));
        prop_assert_eq!(
            &run.status_revisions[0].new,
            &json!(CompletionStatus::InProgress.as_str())
        );

        // The same edit path on a completed run reopens the run and retains
        // its prior completion status in run-level history.
        let definition = build_definition(step);
        let mut record =
            build_record(&definition, completed_run, build_session_evidence(&closed_session_spec()));
        let expected_run_status = if prior == CompletionStatus::Complete {
            prop_assert_eq!(
                record.complete(&definition, LATER, None),
                Ok(CompletionStatus::Completed)
            );
            CompletionStatus::Completed
        } else {
            prop_assert_eq!(
                record.complete_with_gaps(&definition, LATER, Some("missing field".to_owned())),
                Ok(CompletionStatus::CompletedWithGaps)
            );
            CompletionStatus::CompletedWithGaps
        };
        let prior_run_status = record.completion;
        prop_assert_eq!(prior_run_status, expected_run_status);

        record
            .edit_step_at(STEP_ID, LATER, Some("correction".to_owned()), |step| {
                step.set_notes(LATER, "edited".to_owned(), None);
            })
            .expect("edit step");
        prop_assert_eq!(record.completion, CompletionStatus::Reopened);
        prop_assert_eq!(record.steps[0].status, CompletionStatus::InProgress);
        prop_assert_eq!(record.steps[0].status_revisions.len(), 1);
        prop_assert_eq!(
            &record.steps[0].status_revisions[0].previous,
            &json!(prior.as_str())
        );
        prop_assert_eq!(record.completion_offer(&definition), CompletionOffer::NotReady);
        let revision = record.completion_revisions.last().expect("completion revision");
        prop_assert_eq!(&revision.previous, &json!(prior_run_status.as_str()));
        prop_assert_eq!(&revision.new, &json!(CompletionStatus::Reopened.as_str()));
        prop_assert_eq!(revision.reason.as_deref(), Some("correction"));
        prop_assert!(is_steps_not_terminal(&record.complete(
            &definition,
            LATER,
            None
        )));
    }

    /// **Validates: Requirements 5.4, 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8**
    #[test]
    fn not_covered_requires_reason_and_remains_a_gap(
        allow_not_covered in any::<bool>(),
        reason in prop::sample::select(vec![
            None,
            Some(String::new()),
            Some("   ".to_owned()),
            Some("required starting state unavailable".to_owned()),
        ]),
    ) {
        let mut spec = ready_step_spec();
        spec.allow_not_covered = allow_not_covered;
        let (step, mut run) = build_step(&spec);
        let result = run.mark_not_covered(&step, LATER, reason.clone());
        if !allow_not_covered {
            prop_assert!(is_not_covered_not_allowed(&result));
            prop_assert_eq!(run.status, CompletionStatus::NotStarted);
            return Ok(());
        }
        if reason.as_deref().is_none_or(|text| text.trim().is_empty()) {
            prop_assert!(is_not_covered_reason_required(&result));
            prop_assert_eq!(run.status, CompletionStatus::NotStarted);
            return Ok(());
        }

        prop_assert_eq!(result, Ok(CompletionStatus::NotCovered));
        prop_assert_eq!(run.status, CompletionStatus::NotCovered);
        prop_assert_eq!(&run.not_covered_reason, &reason);
        prop_assert!(run.has_completion_reason());
        let readiness = run.readiness(&step);
        prop_assert!(!readiness.ready);
        let gap = readiness
            .gaps
            .iter()
            .find(|gap| gap.kind == GapKind::NotCovered)
            .expect("not-covered gap");
        prop_assert_eq!(&gap.reason, &run.not_covered_reason);

        // A not-covered outcome is a terminal gap, not a completed step; a
        // reason edit does not reopen it.
        let mut edited = run.clone();
        edited.set_not_covered_reason(
            LATER,
            Some("updated reason".to_owned()),
            Some("correction".to_owned()),
        );
        prop_assert_eq!(edited.status, CompletionStatus::NotCovered);
        prop_assert_eq!(edited.not_covered_reason.as_deref(), Some("updated reason"));

        // Supplying the evidence and explicitly completing resolves the
        // recorded gap and returns a plain complete outcome.
        let mut completed = run.clone();
        prop_assert_eq!(
            completed.complete(&step, LATER, None),
            Ok(CompletionStatus::Complete)
        );
        prop_assert!(completed.readiness(&step).ready);
        prop_assert!(
            completed
                .gaps
                .iter()
                .any(|gap| gap.kind == GapKind::NotCovered && gap.resolved)
        );

        let definition = build_definition(step);
        let mut record = build_record(
            &definition,
            run,
            build_session_evidence(&closed_session_spec()),
        );
        prop_assert_eq!(
            record.completion_offer(&definition),
            CompletionOffer::CompletedWithGaps
        );
        prop_assert!(is_gaps_remain(&record.complete(&definition, LATER, None)));
        prop_assert!(is_gap_reason_required(&record.complete_with_gaps(
            &definition,
            LATER,
            None
        )));
        prop_assert_eq!(
            record.complete_with_gaps(
                &definition,
                LATER,
                Some("starting state unavailable".to_owned())
            ),
            Ok(CompletionStatus::CompletedWithGaps)
        );

        // A bare NotCovered status without its mandatory reason is refused
        // before any run completion outcome is applied.
        let (step, mut bare) = build_step(&ready_step_spec());
        bare.set_status(LATER, CompletionStatus::NotCovered, None);
        let definition = build_definition(step);
        let mut bare_record =
            build_record(&definition, bare, build_session_evidence(&closed_session_spec()));
        prop_assert!(is_not_covered_reason_required(
            &bare_record.complete_with_gaps(&definition, LATER, Some("run reason".to_owned()))
        ));
        prop_assert_eq!(bare_record.completion, CompletionStatus::InProgress);
    }
}
