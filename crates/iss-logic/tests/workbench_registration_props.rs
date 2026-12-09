// Feature: probe-workbench, Property 4: Auto_Registration registers only a unique live target
//! Property 4: `Auto_Registration` registers only a unique live target.
//!
//! **Validates: Requirements 11.1, 11.2, 11.3, 11.4, 11.6, 11.7, 11.11, 11.12**
//!
//! Generated observations are Markers, ungrouped snapshots, or grouped
//! snapshots; reads are Live or Backlog; current-step declarations vary in
//! count, expected id, and capacity; opening Markers may be registered to no
//! step, one step, or several steps, including steps that do not declare the
//! grouped selector; and observations may already occupy their target slot.
//!
//! A reference model derived from Requirements 11.2 to 11.4 decides whether
//! exactly one live rule target has a free slot. Classification must match it
//! exactly, leave every input unchanged, and never invent or renumber a
//! Marker or `Probe_Snapshot`. Applying the decision may add only the supplied
//! observation as a pending entry or as one current Registration. Reapplying
//! the same observation must not create a second current Registration.

use std::collections::BTreeSet;

use iss_logic::companion_checklist::{
    ChecklistDefinition, ChecklistStep, ObservationSpec, Phase, Selector, SelectorGroup,
};
use iss_logic::companion_run::{
    MarkerReference, ObservationRecordRef, ObservationReference, RegistrationProvenance,
};
use iss_logic::workbench_registration::{
    AutoDecision, CurrentStep, ObservationKey, PendingReason, RecordSource, Registrable,
    Registration, RegistrationLedger, RegistrationRule, StepState, classify,
};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;
use serde_json::{Value, json};

const CASES: u32 = 256;
const AT: &str = "2026-12-08T10:00:00Z";
const SESSION: &str = "session-property-4";
const PROBE: &str = "inventory_layout";
const SNAPSHOT_SELECTOR: &str = "snapshot";
const GROUPED_SELECTOR: &str = "interval";

#[derive(Debug, Clone, Copy)]
enum DirectKind {
    Marker,
    Snapshot,
}

#[derive(Debug, Clone)]
struct SpecSetup {
    min_count: u32,
    expected_id: Option<i64>,
}

#[derive(Debug, Clone)]
struct DirectConfig {
    kind: DirectKind,
    source: RecordSource,
    current: Option<usize>,
    state: StepState,
    seq: u64,
    required_markers: u32,
    specs: Vec<SpecSetup>,
    actual_id: Option<i64>,
    existing_markers: usize,
    existing_snapshot_ids: Vec<Option<i64>>,
    already_registered: bool,
    empty: bool,
    unknown_selector: bool,
}

#[derive(Debug, Clone)]
struct MarkerRegistrationSetup {
    step: usize,
    matches_opening_marker: bool,
}

#[derive(Debug, Clone)]
struct ExistingGroupedSetup {
    step: usize,
    id: Option<i64>,
}

#[derive(Debug, Clone)]
struct GroupedConfig {
    group: SelectorGroup,
    source: RecordSource,
    complete: bool,
    current: Option<usize>,
    state: StepState,
    step_specs: Vec<Vec<SpecSetup>>,
    marker_registrations: Vec<MarkerRegistrationSetup>,
    existing_grouped: Vec<ExistingGroupedSetup>,
    already_registered: bool,
    has_opening_marker: bool,
    seq: u64,
}

#[derive(Debug, Clone)]
struct Fixture {
    definition: ChecklistDefinition,
    current: Option<usize>,
    state: StepState,
    source: RecordSource,
    registrable: Registrable,
    ledger: RegistrationLedger,
    expected: AutoDecision,
}

fn selector(label: &str, kind: &str, group: SelectorGroup) -> Selector {
    Selector {
        label: label.to_owned(),
        kind: kind.to_owned(),
        probe: Some(PROBE.to_owned()),
        group,
        id_pointer: Some("/data/snapshot".to_owned()),
        context_pointers: Vec::new(),
        group_pointer: (group == SelectorGroup::Field).then(|| "/data/window".to_owned()),
        matches: Vec::new(),
        annotation: None,
    }
}

fn step(
    id: &str,
    order: u32,
    required_markers: u32,
    observations: Vec<ObservationSpec>,
) -> ChecklistStep {
    ChecklistStep {
        id: id.to_owned(),
        order,
        phase: Phase::Procedure,
        title: id.to_owned(),
        instruction: "Observe the game.".to_owned(),
        next_action: "Continue.".to_owned(),
        source: "docs/testing/probe-sessions.md#property-4".to_owned(),
        expected: Vec::new(),
        required_markers,
        observations,
        fields: Vec::new(),
        screenshots: Vec::new(),
        cross_checks: Vec::new(),
        allow_not_covered: false,
    }
}

fn definition(steps: Vec<ChecklistStep>, extra_selectors: usize) -> ChecklistDefinition {
    let mut selectors = vec![
        (
            "marker".to_owned(),
            selector("Marker", "marker", SelectorGroup::None),
        ),
        (
            SNAPSHOT_SELECTOR.to_owned(),
            selector("Snapshot", "observation", SelectorGroup::None),
        ),
        (
            GROUPED_SELECTOR.to_owned(),
            selector("Interval", "observation", SelectorGroup::MarkerInterval),
        ),
    ];
    for index in 0..extra_selectors {
        selectors.push((
            format!("marker-extra-{index}"),
            selector("Marker alias", "marker", SelectorGroup::None),
        ));
    }
    ChecklistDefinition {
        schema: 2,
        name: "property-4".to_owned(),
        version: 1,
        title: "Property 4".to_owned(),
        probes: vec![PROBE.to_owned()],
        source: "docs/testing/probe-sessions.md#property-4".to_owned(),
        selectors: selectors.into_iter().collect(),
        steps,
    }
}

fn marker_reference(selector_id: &str, seq: u64, number: u64) -> ObservationReference {
    ObservationReference::new(SESSION, selector_id, PROBE, "marker")
        .with_record(ObservationRecordRef::new(seq, 1, AT).with_id(json!(number)))
        .with_marker(MarkerReference::new(seq, 1, number))
}

fn snapshot_reference(
    selector_id: &str,
    seq: u64,
    id: Option<i64>,
    marker: Option<MarkerReference>,
) -> ObservationReference {
    let mut record = ObservationRecordRef::new(seq, 1, AT);
    if let Some(id) = id {
        record = record.with_id(json!(id));
    }
    let mut reference =
        ObservationReference::new(SESSION, selector_id, PROBE, "observation").with_record(record);
    if let Some(marker) = marker {
        reference = reference.with_marker(marker);
    }
    reference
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

fn expected_id_matches(expected: &toml::Value, actual: &Value) -> bool {
    serde_json::to_value(expected).is_ok_and(|expected| json_values_equal(&expected, actual))
}

fn marker_count(ledger: &RegistrationLedger, step_id: &str) -> usize {
    ledger
        .registrations()
        .iter()
        .filter(|registration| {
            registration.step_id == step_id
                && (registration.reference.kind == "marker"
                    || registration.rule == Some(RegistrationRule::MarkerSlot))
        })
        .count()
}

fn registration_matches_spec(registration: &Registration, spec: &ObservationSpec) -> bool {
    if registration.reference.selector != spec.selector {
        return false;
    }
    match &spec.expected_id {
        None => true,
        Some(expected) => registration.reference.records.iter().any(|record| {
            record
                .id
                .as_ref()
                .is_some_and(|actual| expected_id_matches(expected, actual))
        }),
    }
}

fn count_for_spec(ledger: &RegistrationLedger, step_id: &str, spec: &ObservationSpec) -> usize {
    ledger
        .registrations()
        .iter()
        .filter(|registration| {
            registration.step_id == step_id && registration_matches_spec(registration, spec)
        })
        .count()
}

fn spec_capacity(spec: &ObservationSpec) -> usize {
    usize::try_from(spec.min_count.max(1)).unwrap_or(usize::MAX)
}

fn marker_identity(reference: &ObservationReference) -> Option<(u64, u64)> {
    if let Some(marker) = &reference.marker {
        return Some((marker.seq, marker.number));
    }
    if reference.kind == "marker" {
        let record = reference.records.first()?;
        return Some((record.seq, record.id.as_ref()?.as_u64()?));
    }
    None
}

/// Independent model of the three `Auto_Registration` rules.
#[allow(clippy::too_many_lines)]
fn reference_decision(
    current: Option<(&ChecklistStep, StepState)>,
    registrable: &Registrable,
    definition: &ChecklistDefinition,
    ledger: &RegistrationLedger,
    source: RecordSource,
) -> AutoDecision {
    if source == RecordSource::Backlog {
        return AutoDecision::Pending {
            reason: PendingReason::ObservedBeforeAttach,
        };
    }
    if registrable.reference().is_empty() {
        return AutoDecision::Pending {
            reason: PendingReason::EmptyObservation,
        };
    }
    let Some(selector) = definition.selectors.get(registrable.selector()) else {
        return AutoDecision::Pending {
            reason: PendingReason::UnknownSelector,
        };
    };
    let key = ObservationKey::from_reference(registrable.reference());
    if ledger
        .registrations()
        .iter()
        .any(|registration| registration.observation_key() == key)
    {
        return AutoDecision::Pending {
            reason: PendingReason::AlreadyRegistered,
        };
    }

    if registrable.is_marker() || selector.kind == "marker" {
        let Some((step, state)) = current else {
            return AutoDecision::Pending {
                reason: PendingReason::NoCurrentStep,
            };
        };
        if !state.writable {
            return AutoDecision::Pending {
                reason: PendingReason::CurrentStepReadOnly,
            };
        }
        if state.complete {
            return AutoDecision::Pending {
                reason: PendingReason::CurrentStepComplete,
            };
        }
        if step.required_markers == 0 {
            return AutoDecision::Pending {
                reason: PendingReason::NoRequiredMarkers,
            };
        }
        if marker_count(ledger, &step.id)
            >= usize::try_from(step.required_markers).unwrap_or(usize::MAX)
        {
            return AutoDecision::Pending {
                reason: PendingReason::MarkerSlotsFull,
            };
        }
        return AutoDecision::Register {
            step: step.id.clone(),
            rule: RegistrationRule::MarkerSlot,
        };
    }

    if selector.group == SelectorGroup::None {
        let Some((step, state)) = current else {
            return AutoDecision::Pending {
                reason: PendingReason::NoCurrentStep,
            };
        };
        if !state.writable {
            return AutoDecision::Pending {
                reason: PendingReason::CurrentStepReadOnly,
            };
        }
        if state.complete {
            return AutoDecision::Pending {
                reason: PendingReason::CurrentStepComplete,
            };
        }
        let specs = step
            .observations
            .iter()
            .filter(|spec| spec.selector == registrable.selector())
            .collect::<Vec<_>>();
        let spec = match specs.as_slice() {
            [] => {
                return AutoDecision::Pending {
                    reason: PendingReason::ObservationNotDeclared,
                };
            }
            [spec] => *spec,
            _ => {
                return AutoDecision::Pending {
                    reason: PendingReason::MultipleObservationTargets,
                };
            }
        };
        if let Some(expected) = &spec.expected_id {
            let matches = registrable.reference().records.iter().all(|record| {
                record
                    .id
                    .as_ref()
                    .is_some_and(|actual| expected_id_matches(expected, actual))
            });
            if !matches {
                return AutoDecision::Pending {
                    reason: PendingReason::ExpectedIdMismatch,
                };
            }
        }
        if count_for_spec(ledger, &step.id, spec) >= spec_capacity(spec) {
            return AutoDecision::Pending {
                reason: PendingReason::ObservationSlotsFull,
            };
        }
        return AutoDecision::Register {
            step: step.id.clone(),
            rule: RegistrationRule::SnapshotSlot,
        };
    }

    if !registrable.is_complete() {
        return AutoDecision::Pending {
            reason: PendingReason::GroupedSnapshotIncomplete,
        };
    }
    let Some(opening_marker) = marker_identity(registrable.reference()) else {
        return AutoDecision::Pending {
            reason: PendingReason::MissingOpeningMarker,
        };
    };

    let mut marker_registered = false;
    let mut declaring_steps = BTreeSet::new();
    for registration in ledger.registrations() {
        let is_marker = registration.reference.kind == "marker"
            || registration.rule == Some(RegistrationRule::MarkerSlot);
        if !is_marker || marker_identity(&registration.reference) != Some(opening_marker) {
            continue;
        }
        marker_registered = true;
        let declares_selector = definition
            .steps
            .iter()
            .find(|step| step.id == registration.step_id)
            .is_some_and(|step| {
                step.observations
                    .iter()
                    .any(|spec| spec.selector == registrable.selector())
            });
        if declares_selector {
            declaring_steps.insert(registration.step_id.clone());
        }
    }
    if !marker_registered {
        return AutoDecision::Pending {
            reason: PendingReason::OpeningMarkerNotRegistered,
        };
    }
    if declaring_steps.is_empty() {
        return AutoDecision::Pending {
            reason: PendingReason::GroupedSelectorNotDeclared,
        };
    }
    if declaring_steps.len() > 1 {
        return AutoDecision::Pending {
            reason: PendingReason::OpeningMarkerMultipleSteps,
        };
    }
    let step_id = declaring_steps.into_iter().next().unwrap_or_default();
    let Some(step) = definition.steps.iter().find(|step| step.id == step_id) else {
        return AutoDecision::Pending {
            reason: PendingReason::GroupedSelectorNotDeclared,
        };
    };
    let specs = step
        .observations
        .iter()
        .filter(|spec| spec.selector == registrable.selector())
        .collect::<Vec<_>>();
    let capacity = specs.iter().fold(0_usize, |total, spec| {
        total.saturating_add(spec_capacity(spec))
    });
    let registered = specs.iter().fold(0_usize, |total, spec| {
        total.saturating_add(count_for_spec(ledger, &step.id, spec))
    });
    if registered >= capacity {
        return AutoDecision::Pending {
            reason: PendingReason::GroupedSlotsFull,
        };
    }
    AutoDecision::Register {
        step: step.id.clone(),
        rule: RegistrationRule::GroupedSnapshot,
    }
}

#[allow(clippy::too_many_lines, clippy::needless_pass_by_value)]
fn build_direct(config: DirectConfig) -> Fixture {
    let current_index = config.current.unwrap_or(0);
    let mut steps = (0..3)
        .map(|index| {
            step(
                &format!("step-{index}"),
                u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1) * 10,
                0,
                Vec::new(),
            )
        })
        .collect::<Vec<_>>();
    let current_step = &mut steps[current_index];
    match config.kind {
        DirectKind::Marker => current_step.required_markers = config.required_markers,
        DirectKind::Snapshot => {
            current_step.observations = config
                .specs
                .iter()
                .map(|spec| ObservationSpec {
                    selector: SNAPSHOT_SELECTOR.to_owned(),
                    min_count: spec.min_count,
                    expected_id: spec.expected_id.map(toml::Value::Integer),
                })
                .collect();
        }
    }

    let selector_id = if config.unknown_selector {
        "missing-selector"
    } else {
        match config.kind {
            DirectKind::Marker => "marker",
            DirectKind::Snapshot => SNAPSHOT_SELECTOR,
        }
    };
    let number = config.seq.saturating_add(1);
    let mut reference = match config.kind {
        DirectKind::Marker => ObservationReference::new(SESSION, selector_id, PROBE, "marker")
            .with_marker(MarkerReference::new(config.seq, 1, number)),
        DirectKind::Snapshot => {
            ObservationReference::new(SESSION, selector_id, PROBE, "observation")
        }
    };
    if !config.empty {
        let mut record = ObservationRecordRef::new(config.seq, 1, AT);
        if let Some(id) = match config.kind {
            DirectKind::Marker => Some(i64::try_from(number).unwrap_or(i64::MAX)),
            DirectKind::Snapshot => config.actual_id,
        } {
            record = record.with_id(json!(id));
        }
        reference = reference.with_record(record);
    }
    let registrable = match config.kind {
        DirectKind::Marker => Registrable::marker(reference.clone()),
        DirectKind::Snapshot => Registrable::probe_snapshot(reference.clone()),
    };

    let mut definition = definition(steps, 0);
    // Give the grouped selector its actual grouping so the reference model can
    // route every generated selector the same way as the classifier.
    if let Some(selector) = definition.selectors.get_mut(GROUPED_SELECTOR) {
        selector.group = SelectorGroup::MarkerInterval;
    }
    let target_step = definition.steps[current_index].id.clone();
    let mut ledger = RegistrationLedger::new();
    for index in 0..config.existing_markers {
        let seq = 10_000_u64.saturating_add(u64::try_from(index).unwrap_or(u64::MAX));
        let reference = marker_reference("marker", seq, seq.saturating_add(1));
        assert!(ledger.register(
            format!("existing-marker-{index}"),
            target_step.clone(),
            reference,
            RegistrationRule::MarkerSlot,
            AT,
        ));
    }
    for (index, id) in config.existing_snapshot_ids.iter().enumerate() {
        let seq = 20_000_u64.saturating_add(u64::try_from(index).unwrap_or(u64::MAX));
        let reference = snapshot_reference(SNAPSHOT_SELECTOR, seq, *id, None);
        assert!(ledger.register(
            format!("existing-snapshot-{index}"),
            target_step.clone(),
            reference,
            RegistrationRule::SnapshotSlot,
            AT,
        ));
    }
    if config.already_registered && !config.empty {
        assert!(ledger.insert(Registration::auto_registered(
            "already-current",
            target_step.clone(),
            reference,
            match config.kind {
                DirectKind::Marker => RegistrationRule::MarkerSlot,
                DirectKind::Snapshot => RegistrationRule::SnapshotSlot,
            },
            AT,
        )));
    }

    let expected = reference_decision(
        Some((&definition.steps[current_index], config.state)),
        &registrable,
        &definition,
        &ledger,
        config.source,
    );
    // `current` is Optional only at read time; when it is None the current
    // step's declarations still exist but cannot be a target.
    let expected = if config.current.is_none() {
        reference_decision(None, &registrable, &definition, &ledger, config.source)
    } else {
        expected
    };

    Fixture {
        definition,
        current: config.current,
        state: config.state,
        source: config.source,
        registrable,
        ledger,
        expected,
    }
}

#[allow(clippy::needless_pass_by_value)]
fn build_grouped(config: GroupedConfig) -> Fixture {
    let mut definition = definition(
        (0..3)
            .map(|index| {
                let observations = config.step_specs[index]
                    .iter()
                    .map(|spec| ObservationSpec {
                        selector: GROUPED_SELECTOR.to_owned(),
                        min_count: spec.min_count,
                        expected_id: spec.expected_id.map(toml::Value::Integer),
                    })
                    .collect();
                step(
                    &format!("step-{index}"),
                    (u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1)) * 10,
                    0,
                    observations,
                )
            })
            .collect(),
        config.marker_registrations.len(),
    );
    if let Some(selector) = definition.selectors.get_mut(GROUPED_SELECTOR) {
        selector.group = config.group;
        selector.group_pointer =
            (config.group == SelectorGroup::Field).then(|| "/data/window".to_owned());
    }

    let opening = MarkerReference::new(42, 1, 7);
    let reference = snapshot_reference(
        GROUPED_SELECTOR,
        config.seq,
        Some(1),
        config.has_opening_marker.then_some(opening.clone()),
    );
    let registrable = Registrable::grouped_snapshot(reference.clone(), config.complete);
    let mut ledger = RegistrationLedger::new();

    for (index, setup) in config.marker_registrations.iter().enumerate() {
        let (seq, number) = if setup.matches_opening_marker {
            (42, 7)
        } else {
            (43, 8)
        };
        let selector_id = format!("marker-extra-{index}");
        let reference = marker_reference(&selector_id, seq, number);
        assert!(ledger.register(
            format!("opening-marker-{index}"),
            format!("step-{}", setup.step),
            reference,
            RegistrationRule::MarkerSlot,
            AT,
        ));
    }

    for (index, setup) in config.existing_grouped.iter().enumerate() {
        let seq = 30_000_u64.saturating_add(u64::try_from(index).unwrap_or(u64::MAX));
        let reference = snapshot_reference(GROUPED_SELECTOR, seq, setup.id, Some(opening.clone()));
        assert!(ledger.register(
            format!("existing-grouped-{index}"),
            format!("step-{}", setup.step),
            reference,
            RegistrationRule::GroupedSnapshot,
            AT,
        ));
    }

    if config.already_registered {
        let step = config.current.unwrap_or(0);
        assert!(ledger.insert(Registration::auto_registered(
            "already-current",
            format!("step-{step}"),
            reference,
            RegistrationRule::GroupedSnapshot,
            AT,
        )));
    }

    let current = config
        .current
        .map(|index| (&definition.steps[index], config.state));
    let expected = reference_decision(current, &registrable, &definition, &ledger, config.source);

    Fixture {
        definition,
        current: config.current,
        state: config.state,
        source: config.source,
        registrable,
        ledger,
        expected,
    }
}

fn classify_fixture(fixture: &Fixture, ledger: &RegistrationLedger) -> AutoDecision {
    let current = fixture
        .current
        .map(|index| CurrentStep::with_state(&fixture.definition.steps[index], fixture.state));
    classify(
        current,
        &fixture.registrable,
        &fixture.definition,
        ledger,
        fixture.source,
    )
}

/// Check the decision, the purity of classification, the one-current-row
/// invariant, and the fact that the observation is not mutated by applying it.
#[allow(clippy::too_many_lines)]
fn check_fixture(fixture: &Fixture) -> Result<(), TestCaseError> {
    let definition_before = fixture.definition.clone();
    let current_before = fixture.current;
    let state_before = fixture.state;
    let registrable_before = fixture.registrable.clone();
    let ledger_before = fixture.ledger.clone();

    let decision = classify_fixture(fixture, &fixture.ledger);
    prop_assert_eq!(&decision, &fixture.expected);

    // Classification performs no I/O and has no navigation, completion, user
    // field, or Cross_Check output. Its only output is the decision.
    prop_assert_eq!(&fixture.definition, &definition_before);
    prop_assert_eq!(fixture.current, current_before);
    prop_assert_eq!(fixture.state, state_before);
    prop_assert_eq!(&fixture.registrable, &registrable_before);
    prop_assert_eq!(&fixture.ledger, &ledger_before);

    let mut applied_ledger = ledger_before.clone();
    let applied = applied_ledger.apply(&decision, &fixture.registrable, "property-4-apply", AT);
    let key = ObservationKey::from_reference(fixture.registrable.reference());

    match &decision {
        AutoDecision::Register { step, rule } => {
            prop_assert!(applied);
            prop_assert_eq!(
                applied_ledger.registrations().len(),
                ledger_before.registrations().len() + 1
            );
            prop_assert_eq!(
                &applied_ledger.registrations()[..ledger_before.registrations().len()],
                ledger_before.registrations()
            );
            let added = &applied_ledger.registrations()[ledger_before.registrations().len()];
            prop_assert_eq!(&added.reference, fixture.registrable.reference());
            prop_assert_eq!(&added.step_id, step);
            prop_assert_eq!(added.rule, Some(*rule));
            prop_assert_eq!(added.provenance, RegistrationProvenance::AutoRegistered);
            prop_assert_eq!(
                &applied_ledger.superseded,
                &ledger_before.superseded,
                "registration must not rewrite history"
            );

            let expected_pending = ledger_before
                .pending
                .iter()
                .filter(|pending| ObservationKey::from_reference(&pending.reference) != key)
                .cloned()
                .collect::<Vec<_>>();
            prop_assert_eq!(&applied_ledger.pending, &expected_pending);
        }
        AutoDecision::Pending { reason } => {
            prop_assert_eq!(&applied_ledger.registrations, &ledger_before.registrations);
            prop_assert_eq!(&applied_ledger.superseded, &ledger_before.superseded);
            if applied {
                prop_assert_eq!(
                    applied_ledger.pending.len(),
                    ledger_before.pending.len() + 1
                );
                let added = &applied_ledger.pending[ledger_before.pending.len()];
                prop_assert_eq!(&added.reference, fixture.registrable.reference());
                prop_assert_eq!(added.reason.as_str(), reason.as_str());
                prop_assert_eq!(added.backlog, reason.is_backlog());
                prop_assert_eq!(
                    &applied_ledger.pending[..ledger_before.pending.len()],
                    ledger_before.pending.as_slice()
                );
            } else {
                prop_assert_eq!(&applied_ledger, &ledger_before);
            }
        }
    }

    let current_count = applied_ledger
        .registrations()
        .iter()
        .filter(|registration| registration.observation_key() == key)
        .count();
    prop_assert!(
        current_count <= 1,
        "more than one current Registration for {key:?}"
    );
    if decision.is_register() {
        prop_assert_eq!(current_count, 1);
        prop_assert_eq!(
            applied_ledger
                .current_registration(fixture.registrable.reference())
                .map(|registration| &registration.reference),
            Some(fixture.registrable.reference())
        );
    }

    // The observation itself was never renumbered or otherwise changed.
    prop_assert_eq!(&fixture.registrable, &registrable_before);
    prop_assert_eq!(&fixture.definition, &definition_before);
    prop_assert_eq!(fixture.current, current_before);
    prop_assert_eq!(fixture.state, state_before);

    // Re-reading the same record cannot duplicate a current Registration or a
    // Pending_Observation.
    let second_decision = classify_fixture(fixture, &applied_ledger);
    if decision.is_register() {
        prop_assert_eq!(
            &second_decision,
            &AutoDecision::Pending {
                reason: PendingReason::AlreadyRegistered
            }
        );
    } else {
        prop_assert_eq!(&second_decision, &decision);
    }
    let mut twice = applied_ledger.clone();
    prop_assert!(!twice.apply(
        &second_decision,
        &fixture.registrable,
        "property-4-reapply",
        AT
    ));
    prop_assert_eq!(&twice, &applied_ledger);
    Ok(())
}

fn weighted_bool(true_weight: u32, false_weight: u32) -> impl Strategy<Value = bool> {
    prop_oneof![
        true_weight => Just(true),
        false_weight => Just(false),
    ]
}

fn record_source() -> impl Strategy<Value = RecordSource> {
    prop_oneof![
        4 => Just(RecordSource::Live),
        1 => Just(RecordSource::Backlog),
    ]
}

fn current_index() -> impl Strategy<Value = Option<usize>> {
    prop_oneof![
        1 => Just(None),
        9 => (0_usize..3).prop_map(Some),
    ]
}

fn step_state() -> impl Strategy<Value = StepState> {
    prop_oneof![
        6 => Just(StepState::active()),
        1 => Just(StepState::read_only()),
        1 => Just(StepState::complete()),
    ]
}

fn spec_setup() -> impl Strategy<Value = SpecSetup> {
    (0_u32..4, prop::option::of(0_i64..4)).prop_map(|(min_count, expected_id)| SpecSetup {
        min_count,
        expected_id,
    })
}

fn direct_config() -> impl Strategy<Value = DirectConfig> {
    (
        (
            prop_oneof![Just(DirectKind::Marker), Just(DirectKind::Snapshot)],
            record_source(),
            current_index(),
            step_state(),
            1_u64..1_000,
        ),
        (
            0_u32..4,
            prop::collection::vec(spec_setup(), 0..4),
            prop::option::of(0_i64..4),
        ),
        (
            0_usize..5,
            prop::collection::vec(prop::option::of(0_i64..4), 0..5),
            weighted_bool(1, 7),
            weighted_bool(1, 7),
            weighted_bool(1, 7),
        ),
    )
        .prop_map(
            |(
                (kind, source, current, state, seq),
                (required_markers, specs, actual_id),
                (
                    existing_markers,
                    existing_snapshot_ids,
                    already_registered,
                    empty,
                    unknown_selector,
                ),
            )| DirectConfig {
                kind,
                source,
                current,
                state,
                seq,
                required_markers,
                specs,
                actual_id,
                existing_markers,
                existing_snapshot_ids,
                already_registered,
                empty,
                unknown_selector,
            },
        )
}

fn grouped_config() -> impl Strategy<Value = GroupedConfig> {
    (
        (
            prop_oneof![
                Just(SelectorGroup::MarkerInterval),
                Just(SelectorGroup::Field),
            ],
            record_source(),
            weighted_bool(3, 1),
            current_index(),
            step_state(),
        ),
        (
            prop::collection::vec(prop::collection::vec(spec_setup(), 0..3), 3..=3),
            prop::collection::vec((0_usize..3, weighted_bool(7, 1)), 0..7),
            prop::collection::vec((0_usize..3, prop::option::of(0_i64..4)), 0..8),
            weighted_bool(1, 7),
            weighted_bool(7, 1),
            1_u64..1_000,
        ),
    )
        .prop_map(
            |(
                (group, source, complete, current, state),
                (
                    step_specs,
                    marker_registrations,
                    existing_grouped,
                    already_registered,
                    has_opening_marker,
                    seq,
                ),
            )| GroupedConfig {
                group,
                source,
                complete,
                current,
                state,
                step_specs,
                marker_registrations: marker_registrations
                    .into_iter()
                    .map(|(step, matches_opening_marker)| MarkerRegistrationSetup {
                        step,
                        matches_opening_marker,
                    })
                    .collect(),
                existing_grouped: existing_grouped
                    .into_iter()
                    .map(|(step, id)| ExistingGroupedSetup { step, id })
                    .collect(),
                already_registered,
                has_opening_marker,
                seq,
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 11.1, 11.2, 11.3, 11.4, 11.6, 11.7, 11.11, 11.12**
    #[test]
    fn marker_and_ungrouped_snapshot_require_one_free_live_target(
        config in direct_config(),
    ) {
        let fixture = build_direct(config);
        check_fixture(&fixture)?;
    }

    /// **Validates: Requirements 11.1, 11.2, 11.3, 11.4, 11.6, 11.7, 11.11, 11.12**
    #[test]
    fn grouped_snapshot_requires_one_declaring_opening_marker_step(
        config in grouped_config(),
    ) {
        let fixture = build_grouped(config);
        check_fixture(&fixture)?;
    }
}
