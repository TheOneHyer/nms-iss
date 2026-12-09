// Feature: probe-workbench, Property 5: Registration ledger, cascade, and resume
//! Property 5: Registration ledger, cascade, and resume.
//!
//! **Validates: Requirements 11.10, 12.2, 12.3, 12.4, 12.5, 12.6, 12.7**
//!
//! Generated sequences register Markers, grouped snapshots, and ungrouped
//! snapshots through the auto and user APIs, record `Pending_Observations`,
//! undo and reassign registrations, and resume through JSON and
//! `RegistrationLedger::from_parts`. A fixed prefix guarantees both Marker
//! undo and Marker reassign cascade auto-registered and user-assigned grouped
//! snapshots, including a grouped snapshot on another step, before the random
//! operations run.
//!
//! A reference model derived from Requirements 11.10 and 12.2 to 12.7 tracks
//! the current, superseded, and pending rows. After every operation the model
//! must match the ledger exactly: one current Registration per observation,
//! complete revision history, pending rows with their suggestions, and the
//! Marker cascade. Resume and re-read must be idempotent, and no operation may
//! alter a game-produced Marker or `Probe_Snapshot` reference, the checklist, or
//! a step status.

use std::collections::BTreeSet;

use iss_logic::companion_checklist::{
    ChecklistDefinition, ChecklistStep, ObservationSpec, Phase, Selector, SelectorGroup,
};
use iss_logic::companion_run::{
    MarkerReference, ObservationRecordRef, ObservationReference, RegistrationProvenance,
};
use iss_logic::workbench_registration::{
    ObservationKey, PendingReason, Registrable, RegistrationLedger, RegistrationRevision,
    RegistrationRule, StepState, reassign, suggested_step, undo,
};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;
use serde_json::{Value, json};

const CASES: u32 = 256;
const AT: &str = "2026-12-08T10:00:00Z";
const SESSION: &str = "session-property-5";
const PROBE: &str = "inventory_layout";
const STEP_COUNT: usize = 4;
const MARKER_COUNT: usize = 3;
const GROUPED_COUNT: usize = 6;
const SNAPSHOT_COUNT: usize = 4;
const CATALOG_LEN: usize = MARKER_COUNT + GROUPED_COUNT + SNAPSHOT_COUNT;
const MAX_OPS: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObsKind {
    Marker,
    Grouped,
    Snapshot,
}

#[derive(Debug, Clone)]
struct CatalogEntry {
    reference: ObservationReference,
    kind: ObsKind,
}

impl CatalogEntry {
    fn key(&self) -> ObservationKey {
        ObservationKey::from_reference(&self.reference)
    }

    fn marker_identity(&self) -> Option<(u64, u64)> {
        if self.kind != ObsKind::Marker {
            return None;
        }
        if let Some(marker) = &self.reference.marker {
            return Some((marker.seq, marker.number));
        }
        let record = self.reference.records.first()?;
        Some((record.seq, record.id.as_ref()?.as_u64()?))
    }

    fn via_marker(&self) -> Option<(u64, u64)> {
        if self.kind == ObsKind::Marker {
            return None;
        }
        self.reference
            .marker
            .as_ref()
            .map(|marker| (marker.seq, marker.number))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct RevView {
    at: String,
    previous_step: String,
    new_step: Option<String>,
    reason: Option<String>,
    provenance: RegistrationProvenance,
}

#[derive(Debug, Clone, PartialEq)]
struct CurrentView {
    reference: ObservationReference,
    step_id: String,
    provenance: RegistrationProvenance,
    rule: Option<RegistrationRule>,
    via_marker: Option<(u64, u64)>,
    grouped: bool,
    revisions: Vec<RevView>,
}

#[derive(Debug, Clone, PartialEq)]
struct PendingView {
    reference: ObservationReference,
    reason: String,
    suggested_step: Option<String>,
    backlog: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct SupersededView {
    key: ObservationKey,
    reference: ObservationReference,
    step_id: String,
    provenance: RegistrationProvenance,
    rule: Option<RegistrationRule>,
    via_marker: Option<(u64, u64)>,
    grouped: bool,
    revisions: Vec<RevView>,
    revision: RevView,
}

#[derive(Debug, Clone, Default)]
struct Model {
    current: Vec<(ObservationKey, CurrentView)>,
    pending: Vec<(ObservationKey, PendingView)>,
    superseded: Vec<SupersededView>,
}

impl Model {
    fn current_position(&self, key: &ObservationKey) -> Option<usize> {
        self.current
            .iter()
            .position(|(candidate, _)| candidate == key)
    }

    fn pending_position(&self, key: &ObservationKey) -> Option<usize> {
        self.pending
            .iter()
            .position(|(candidate, _)| candidate == key)
    }

    fn insert_current(&mut self, key: ObservationKey, view: CurrentView) {
        self.pending.retain(|(pending_key, _)| pending_key != &key);
        self.current.push((key, view));
    }

    fn push_pending(&mut self, key: ObservationKey, view: PendingView) {
        if self.current_position(&key).is_some() || self.pending_position(&key).is_some() {
            return;
        }
        self.pending.push((key, view));
    }

    fn auto_register(&mut self, entry: &CatalogEntry, step_id: &str, _at: &str) -> bool {
        let key = entry.key();
        if self.current_position(&key).is_some() {
            return false;
        }
        let rule = match entry.kind {
            ObsKind::Marker => RegistrationRule::MarkerSlot,
            ObsKind::Grouped => RegistrationRule::GroupedSnapshot,
            ObsKind::Snapshot => RegistrationRule::SnapshotSlot,
        };
        self.insert_current(
            key,
            CurrentView {
                reference: entry.reference.clone(),
                step_id: step_id.to_owned(),
                provenance: RegistrationProvenance::AutoRegistered,
                rule: Some(rule),
                via_marker: entry.via_marker(),
                grouped: rule == RegistrationRule::GroupedSnapshot,
                revisions: Vec::new(),
            },
        );
        true
    }

    fn assign(&mut self, entry: &CatalogEntry, step_id: &str) -> bool {
        let key = entry.key();
        if self.current_position(&key).is_some() {
            return false;
        }
        self.insert_current(
            key,
            CurrentView {
                reference: entry.reference.clone(),
                step_id: step_id.to_owned(),
                provenance: RegistrationProvenance::User,
                rule: None,
                via_marker: entry.via_marker(),
                grouped: entry.kind == ObsKind::Grouped,
                revisions: Vec::new(),
            },
        );
        true
    }

    fn record_pending(
        &mut self,
        entry: &CatalogEntry,
        reason: PendingReason,
        suggested_step: Option<String>,
    ) -> bool {
        if entry.reference.is_empty() {
            return false;
        }
        let key = entry.key();
        if self.current_position(&key).is_some() || self.pending_position(&key).is_some() {
            return false;
        }
        self.pending.push((
            key,
            PendingView {
                reference: entry.reference.clone(),
                reason: reason.as_str().to_owned(),
                suggested_step,
                backlog: reason.is_backlog(),
            },
        ));
        true
    }

    fn cascade(&mut self, marker: (u64, u64), at: &str) {
        let reason = PendingReason::OpeningMarkerMoved;
        let mut moved = Vec::new();
        let mut kept = Vec::with_capacity(self.current.len());
        for (key, view) in self.current.drain(..) {
            if view.grouped && view.via_marker == Some(marker) {
                moved.push((key, view));
            } else {
                kept.push((key, view));
            }
        }
        self.current = kept;

        for (key, mut view) in moved {
            let revision = RevView {
                at: at.to_owned(),
                previous_step: view.step_id.clone(),
                new_step: None,
                reason: Some(reason.as_str().to_owned()),
                provenance: RegistrationProvenance::User,
            };
            view.revisions.push(revision.clone());
            self.push_pending(
                key.clone(),
                PendingView {
                    reference: view.reference.clone(),
                    reason: reason.as_str().to_owned(),
                    suggested_step: None,
                    backlog: false,
                },
            );
            self.superseded.push(SupersededView {
                key,
                reference: view.reference,
                step_id: view.step_id,
                provenance: view.provenance,
                rule: view.rule,
                via_marker: view.via_marker,
                grouped: view.grouped,
                revisions: view.revisions,
                revision,
            });
        }
    }

    fn undo(&mut self, entry: &CatalogEntry, at: &str, reason: Option<String>) -> bool {
        let key = entry.key();
        let Some(position) = self.current_position(&key) else {
            return false;
        };
        let (_, mut view) = self.current.remove(position);
        let revision = RevView {
            at: at.to_owned(),
            previous_step: view.step_id.clone(),
            new_step: None,
            reason,
            provenance: RegistrationProvenance::User,
        };
        view.revisions.push(revision.clone());
        self.superseded.push(SupersededView {
            key: key.clone(),
            reference: view.reference.clone(),
            step_id: view.step_id.clone(),
            provenance: view.provenance,
            rule: view.rule,
            via_marker: view.via_marker,
            grouped: view.grouped,
            revisions: view.revisions,
            revision,
        });
        self.push_pending(
            key,
            PendingView {
                reference: entry.reference.clone(),
                reason: PendingReason::RegistrationUndone.as_str().to_owned(),
                suggested_step: None,
                backlog: false,
            },
        );

        if let Some(marker) = entry.marker_identity() {
            self.cascade(marker, at);
        }
        true
    }

    fn reassign(
        &mut self,
        entry: &CatalogEntry,
        new_step: &str,
        at: &str,
        reason: Option<String>,
    ) -> bool {
        let key = entry.key();
        let Some(position) = self.current_position(&key) else {
            return false;
        };
        if self.current[position].1.step_id == new_step {
            return false;
        }
        let view = &mut self.current[position].1;
        let previous_step = view.step_id.clone();
        view.revisions.push(RevView {
            at: at.to_owned(),
            previous_step,
            new_step: Some(new_step.to_owned()),
            reason,
            provenance: RegistrationProvenance::User,
        });
        new_step.clone_into(&mut view.step_id);
        view.provenance = RegistrationProvenance::User;

        if let Some(marker) = entry.marker_identity() {
            self.cascade(marker, at);
        }
        true
    }

    fn marker_count(&self, step_id: &str) -> usize {
        self.current
            .iter()
            .filter(|(_, view)| {
                view.step_id == step_id
                    && (view.reference.kind == "marker"
                        || view.rule == Some(RegistrationRule::MarkerSlot))
            })
            .count()
    }

    fn count_for_spec(&self, step_id: &str, spec: &ObservationSpec) -> usize {
        self.current
            .iter()
            .filter(|(_, view)| view.step_id == step_id && registration_matches_spec(view, spec))
            .count()
    }
}

fn rev_view(revision: &RegistrationRevision) -> RevView {
    RevView {
        at: revision.at.clone(),
        previous_step: revision.previous_step.clone(),
        new_step: revision.new_step.clone(),
        reason: revision.reason.clone(),
        provenance: revision.provenance,
    }
}

fn actual_current(ledger: &RegistrationLedger) -> Vec<(ObservationKey, CurrentView)> {
    ledger
        .registrations()
        .iter()
        .map(|registration| {
            (
                registration.observation_key(),
                CurrentView {
                    reference: registration.reference.clone(),
                    step_id: registration.step_id.clone(),
                    provenance: registration.provenance,
                    rule: registration.rule,
                    via_marker: registration
                        .via_marker
                        .as_ref()
                        .map(|marker| (marker.seq, marker.number)),
                    grouped: registration.grouped,
                    revisions: registration.revisions.iter().map(rev_view).collect(),
                },
            )
        })
        .collect()
}

fn actual_pending(ledger: &RegistrationLedger) -> Vec<(ObservationKey, PendingView)> {
    ledger
        .pending()
        .iter()
        .map(|pending| {
            (
                ObservationKey::from_reference(&pending.reference),
                PendingView {
                    reference: pending.reference.clone(),
                    reason: pending.reason.clone(),
                    suggested_step: pending.suggested_step.clone(),
                    backlog: pending.backlog,
                },
            )
        })
        .collect()
}

fn actual_superseded(ledger: &RegistrationLedger) -> Vec<SupersededView> {
    ledger
        .superseded()
        .iter()
        .map(|entry| SupersededView {
            key: entry.registration.observation_key(),
            reference: entry.registration.reference.clone(),
            step_id: entry.registration.step_id.clone(),
            provenance: entry.registration.provenance,
            rule: entry.registration.rule,
            via_marker: entry
                .registration
                .via_marker
                .as_ref()
                .map(|marker| (marker.seq, marker.number)),
            grouped: entry.registration.grouped,
            revisions: entry.registration.revisions.iter().map(rev_view).collect(),
            revision: rev_view(&entry.revision),
        })
        .collect()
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

fn registration_matches_spec(view: &CurrentView, spec: &ObservationSpec) -> bool {
    if view.reference.selector != spec.selector {
        return false;
    }
    match &spec.expected_id {
        None => true,
        Some(expected) => view.reference.records.iter().any(|record| {
            record
                .id
                .as_ref()
                .is_some_and(|actual| expected_id_matches(expected, actual))
        }),
    }
}

fn spec_capacity(spec: &ObservationSpec) -> usize {
    usize::try_from(spec.min_count.max(1)).unwrap_or(usize::MAX)
}

/// Independent implementation of the suggested-step rule in Requirement 12.2.
fn reference_suggested_step(
    current_step_id: &str,
    entry: &CatalogEntry,
    definition: &ChecklistDefinition,
    model: &Model,
) -> Option<String> {
    let start = definition
        .steps
        .iter()
        .position(|step| step.id == current_step_id)
        .map_or(0, |index| index + 1);
    let selector = definition.selectors.get(&entry.reference.selector);
    let is_marker =
        entry.kind == ObsKind::Marker || selector.is_some_and(|selector| selector.kind == "marker");

    for step in definition.steps.iter().skip(start) {
        if is_marker {
            let required = usize::try_from(step.required_markers).unwrap_or(usize::MAX);
            if required > 0 && model.marker_count(&step.id) < required {
                return Some(step.id.clone());
            }
            continue;
        }

        let specs = step
            .observations
            .iter()
            .filter(|spec| spec.selector == entry.reference.selector)
            .collect::<Vec<_>>();
        if specs.is_empty() {
            continue;
        }
        let capacity = specs.iter().fold(0_usize, |total, spec| {
            total.saturating_add(spec_capacity(spec))
        });
        let registered = specs.iter().fold(0_usize, |total, spec| {
            total.saturating_add(model.count_for_spec(&step.id, spec))
        });
        if registered < capacity {
            return Some(step.id.clone());
        }
    }
    None
}

#[derive(Debug, Clone)]
struct StepSetup {
    required_markers: u32,
    snapshot_min: Option<u32>,
    grouped_min: Option<u32>,
}

#[derive(Debug, Clone)]
enum Op {
    Auto {
        obs: usize,
        step: usize,
    },
    Assign {
        obs: usize,
        step: usize,
    },
    RecordPending {
        obs: usize,
        reason: PendingReason,
        current_step: usize,
    },
    Undo {
        obs: usize,
        reason: Option<String>,
    },
    Reassign {
        obs: usize,
        step: usize,
        reason: Option<String>,
    },
    ResumeJson,
    ResumeParts {
        duplicate: bool,
    },
    ReRead {
        obs: usize,
    },
}

fn selector(label: &str, kind: &str, group: SelectorGroup) -> Selector {
    Selector {
        label: label.to_owned(),
        kind: kind.to_owned(),
        probe: Some(PROBE.to_owned()),
        group,
        id_pointer: Some("/data/snapshot".to_owned()),
        context_pointers: Vec::new(),
        group_pointer: None,
        matches: Vec::new(),
        annotation: None,
    }
}

fn build_definition(setups: &[StepSetup]) -> ChecklistDefinition {
    let mut selectors = std::collections::BTreeMap::new();
    selectors.insert(
        "marker".to_owned(),
        selector("Marker", "marker", SelectorGroup::None),
    );
    selectors.insert(
        "snapshot".to_owned(),
        selector("Snapshot", "observation", SelectorGroup::None),
    );
    selectors.insert(
        "interval".to_owned(),
        selector("Interval", "observation", SelectorGroup::MarkerInterval),
    );

    let steps = setups
        .iter()
        .enumerate()
        .map(|(index, setup)| {
            let mut observations = Vec::new();
            if let Some(min_count) = setup.snapshot_min {
                observations.push(ObservationSpec {
                    selector: "snapshot".to_owned(),
                    min_count,
                    expected_id: None,
                });
            }
            if let Some(min_count) = setup.grouped_min {
                observations.push(ObservationSpec {
                    selector: "interval".to_owned(),
                    min_count,
                    expected_id: None,
                });
            }
            ChecklistStep {
                id: format!("step-{index}"),
                order: u32::try_from(index)
                    .unwrap_or(u32::MAX)
                    .saturating_add(1)
                    .saturating_mul(10),
                phase: Phase::Procedure,
                title: format!("Step {index}"),
                instruction: "Observe the game.".to_owned(),
                next_action: "Continue.".to_owned(),
                source: "docs/testing/probe-sessions.md#property-5".to_owned(),
                expected: Vec::new(),
                required_markers: setup.required_markers,
                observations,
                fields: Vec::new(),
                screenshots: Vec::new(),
                cross_checks: Vec::new(),
                allow_not_covered: false,
            }
        })
        .collect();

    ChecklistDefinition {
        schema: 2,
        name: "property-5".to_owned(),
        version: 1,
        title: "Property 5".to_owned(),
        probes: vec![PROBE.to_owned()],
        source: "docs/testing/probe-sessions.md#property-5".to_owned(),
        selectors,
        steps,
    }
}

fn build_catalog() -> Vec<CatalogEntry> {
    let mut catalog = Vec::with_capacity(CATALOG_LEN);
    let mut markers = Vec::with_capacity(MARKER_COUNT);
    for index in 0..MARKER_COUNT {
        let seq = 100_u64.saturating_add(index as u64);
        let number = 1_u64.saturating_add(index as u64);
        let marker = MarkerReference::new(seq, 1, number);
        markers.push(marker.clone());
        let reference = ObservationReference::new(SESSION, "marker", PROBE, "marker")
            .with_record(ObservationRecordRef::new(seq, 1, AT).with_id(json!(number)))
            .with_marker(marker);
        catalog.push(CatalogEntry {
            reference,
            kind: ObsKind::Marker,
        });
    }
    for index in 0..GROUPED_COUNT {
        let seq = 200_u64.saturating_add(index as u64);
        let marker = markers[index % MARKER_COUNT].clone();
        let reference = ObservationReference::new(SESSION, "interval", PROBE, "observation")
            .with_record(ObservationRecordRef::new(seq, 1, AT).with_id(json!(index + 1)))
            .with_marker(marker);
        catalog.push(CatalogEntry {
            reference,
            kind: ObsKind::Grouped,
        });
    }
    for index in 0..SNAPSHOT_COUNT {
        let seq = 300_u64.saturating_add(index as u64);
        let mut reference = ObservationReference::new(SESSION, "snapshot", PROBE, "observation")
            .with_record(ObservationRecordRef::new(seq, 1, AT).with_id(json!(index + 1)));
        // Some ungrouped snapshots carry Marker context. They must not be
        // moved by the Marker cascade because `grouped` stays false.
        if index % 2 == 0 {
            reference = reference.with_marker(markers[(index / 2) % MARKER_COUNT].clone());
        }
        catalog.push(CatalogEntry {
            reference,
            kind: ObsKind::Snapshot,
        });
    }
    debug_assert_eq!(catalog.len(), CATALOG_LEN);
    catalog
}

fn step_setup() -> impl Strategy<Value = StepSetup> {
    (
        0_u32..3,
        prop::option::of(0_u32..3),
        prop::option::of(0_u32..3),
    )
        .prop_map(|(required_markers, snapshot_min, grouped_min)| StepSetup {
            required_markers,
            snapshot_min,
            grouped_min,
        })
}

fn pending_reason() -> impl Strategy<Value = PendingReason> {
    prop::sample::select(vec![
        PendingReason::ObservedBeforeAttach,
        PendingReason::NoCurrentStep,
        PendingReason::ObservationNotDeclared,
        PendingReason::GroupedSnapshotIncomplete,
        PendingReason::RegistrationUndone,
        PendingReason::OpeningMarkerMoved,
    ])
}

fn reason_text() -> impl Strategy<Value = Option<String>> {
    prop::option::of(
        prop::sample::select(vec!["wrong step", "retry", "corrected"]).prop_map(str::to_owned),
    )
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => (0..CATALOG_LEN, 0..STEP_COUNT)
            .prop_map(|(obs, step)| Op::Auto { obs, step }),
        3 => (0..CATALOG_LEN, 0..STEP_COUNT)
            .prop_map(|(obs, step)| Op::Assign { obs, step }),
        3 => (0..CATALOG_LEN, pending_reason(), 0..STEP_COUNT)
            .prop_map(|(obs, reason, current_step)| Op::RecordPending {
                obs,
                reason,
                current_step,
            }),
        3 => (0..CATALOG_LEN, reason_text())
            .prop_map(|(obs, reason)| Op::Undo { obs, reason }),
        3 => (0..CATALOG_LEN, 0..STEP_COUNT, reason_text())
            .prop_map(|(obs, step, reason)| Op::Reassign { obs, step, reason }),
        1 => Just(Op::ResumeJson),
        1 => any::<bool>().prop_map(|duplicate| Op::ResumeParts { duplicate }),
        2 => (0..CATALOG_LEN).prop_map(|obs| Op::ReRead { obs }),
    ]
}

/// A fixed prefix that exercises Marker undo/reassign cascades for both
/// auto-registered and user-assigned grouped snapshots, including one on a
/// different step.
fn cascade_prefix() -> Vec<Op> {
    let marker0 = 0;
    let marker1 = 1;
    let grouped0 = MARKER_COUNT;
    let grouped1 = MARKER_COUNT + 1;
    let grouped3 = MARKER_COUNT + 3;
    let grouped4 = MARKER_COUNT + 4;
    vec![
        Op::Auto {
            obs: marker0,
            step: 0,
        },
        Op::Auto {
            obs: grouped0,
            step: 0,
        },
        Op::Auto {
            obs: grouped3,
            step: 0,
        },
        Op::Undo {
            obs: marker0,
            reason: Some("undo marker cascade".to_owned()),
        },
        Op::Auto {
            obs: marker0,
            step: 1,
        },
        Op::Auto {
            obs: grouped0,
            step: 1,
        },
        Op::Auto {
            obs: grouped3,
            step: 2,
        },
        Op::Reassign {
            obs: marker0,
            step: 2,
            reason: Some("reassign marker cascade".to_owned()),
        },
        Op::Auto {
            obs: marker1,
            step: 1,
        },
        Op::Auto {
            obs: grouped1,
            step: 1,
        },
        Op::Assign {
            obs: grouped4,
            step: 2,
        },
        Op::Reassign {
            obs: marker1,
            step: 2,
            reason: Some("user-assigned cascade".to_owned()),
        },
        Op::Undo {
            obs: marker1,
            reason: None,
        },
        Op::RecordPending {
            obs: MARKER_COUNT + GROUPED_COUNT,
            reason: PendingReason::ObservationNotDeclared,
            current_step: 0,
        },
        Op::ResumeJson,
        Op::ResumeParts { duplicate: true },
        Op::ReRead { obs: grouped4 },
    ]
}

fn check_ledger(ledger: &RegistrationLedger, model: &Model) -> Result<(), TestCaseError> {
    prop_assert_eq!(actual_current(ledger), model.current.clone());
    prop_assert_eq!(actual_pending(ledger), model.pending.clone());
    prop_assert_eq!(actual_superseded(ledger), model.superseded.clone());

    // At most one current Registration per observation, and a current
    // observation is never also pending.
    let mut current_keys = BTreeSet::new();
    for (key, _) in &model.current {
        prop_assert!(
            current_keys.insert(key.clone()),
            "duplicate current Registration for {key:?}"
        );
    }
    let mut pending_keys = BTreeSet::new();
    for (key, _) in &model.pending {
        prop_assert!(
            pending_keys.insert(key.clone()),
            "duplicate Pending_Observation for {key:?}"
        );
        prop_assert!(
            !current_keys.contains(key),
            "observation is both current and pending: {key:?}"
        );
    }

    // Revision history is append-only and every superseding revision removes
    // the registration from the current set.
    for entry in &model.superseded {
        prop_assert_eq!(&entry.revision.new_step, &None);
        prop_assert_eq!(&entry.revisions.last(), &Some(&entry.revision));
        prop_assert_eq!(&entry.step_id, &entry.revision.previous_step);
        prop_assert!(
            entry
                .revisions
                .iter()
                .all(|revision| revision.new_step.as_deref() != Some(&revision.previous_step)),
            "a revision reassigns a step to itself"
        );
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn check_suggestions(
    definition: &ChecklistDefinition,
    model: &Model,
    ledger: &RegistrationLedger,
    catalog: &[CatalogEntry],
    probe_step: usize,
    op_index: usize,
) -> Result<(), TestCaseError> {
    let current_step_id = &definition.steps[probe_step].id;
    for (key, _) in &model.pending {
        let entry = catalog
            .iter()
            .find(|entry| &entry.key() == key)
            .expect("pending entry comes from the catalog");
        let registrable = Registrable::from_reference(entry.reference.clone());
        let expected = reference_suggested_step(current_step_id, entry, definition, model);
        prop_assert_eq!(
            suggested_step(current_step_id, &registrable, definition, ledger),
            expected,
            "suggested step for pending {:?}",
            key
        );
    }

    // Also exercise suggestions for observations that are not pending, so the
    // free-slot rule is checked across different ledger states.
    for offset in 0..2 {
        let entry = &catalog[(op_index.saturating_mul(7).saturating_add(offset)) % CATALOG_LEN];
        let registrable = Registrable::from_reference(entry.reference.clone());
        let expected = reference_suggested_step(current_step_id, entry, definition, model);
        prop_assert_eq!(
            suggested_step(current_step_id, &registrable, definition, ledger),
            expected
        );
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 11.10, 12.2, 12.3, 12.4, 12.5, 12.6, 12.7**
    #[test]
    fn ledger_sequences_keep_one_current_registration_and_revision_history(
        setups in prop::collection::vec(step_setup(), STEP_COUNT..=STEP_COUNT),
        random_ops in prop::collection::vec(op(), 0..MAX_OPS),
        probe_step in 0..STEP_COUNT,
    ) {
        let definition = build_definition(&setups);
        let definition_before = definition.clone();
        let catalog = build_catalog();
        let step_statuses = vec![StepState::active(); STEP_COUNT];
        let step_statuses_before = step_statuses.clone();

        let mut ops = cascade_prefix();
        ops.extend(random_ops);

        let mut ledger = RegistrationLedger::new();
        let mut model = Model::default();
        let mut saw_marker_cascade = false;

        for (index, op) in ops.into_iter().enumerate() {
            let at = format!("2026-12-08T10:{:02}:{:02}Z", index / 60, index % 60);
            let step_id = |step: usize| definition.steps[step].id.clone();
            match op {
                Op::Auto { obs, step } => {
                    let entry = &catalog[obs];
                    let expected = model.auto_register(entry, &step_id(step), &at);
                    let actual = ledger.register(
                        format!("op-{index}-auto"),
                        step_id(step),
                        entry.reference.clone(),
                        match entry.kind {
                            ObsKind::Marker => RegistrationRule::MarkerSlot,
                            ObsKind::Grouped => RegistrationRule::GroupedSnapshot,
                            ObsKind::Snapshot => RegistrationRule::SnapshotSlot,
                        },
                        &at,
                    );
                    prop_assert_eq!(actual, expected);
                }
                Op::Assign { obs, step } => {
                    let entry = &catalog[obs];
                    let expected = model.assign(entry, &step_id(step));
                    let actual = ledger.assign_with_grouping(
                        format!("op-{index}-assign"),
                        step_id(step),
                        entry.reference.clone(),
                        entry.kind == ObsKind::Grouped,
                        &at,
                    );
                    prop_assert_eq!(actual, expected);
                }
                Op::RecordPending {
                    obs,
                    reason,
                    current_step,
                } => {
                    let entry = &catalog[obs];
                    let suggested = reference_suggested_step(
                        &definition.steps[current_step].id,
                        entry,
                        &definition,
                        &model,
                    );
                    let registrable = Registrable::from_reference(entry.reference.clone());
                    let expected =
                        model.record_pending(entry, reason, suggested.clone());
                    let actual =
                        ledger.record_pending(&registrable, reason, suggested);
                    prop_assert_eq!(actual, expected);
                }
                Op::Undo { obs, reason } => {
                    let entry = &catalog[obs];
                    let expected = model.undo(entry, &at, reason.clone());
                    let actual = undo(&mut ledger, &entry.reference, &at, reason);
                    prop_assert_eq!(actual, expected);
                }
                Op::Reassign { obs, step, reason } => {
                    let entry = &catalog[obs];
                    let expected = model.reassign(entry, &step_id(step), &at, reason.clone());
                    let actual = reassign(
                        &mut ledger,
                        &entry.reference,
                        step_id(step),
                        &at,
                        reason,
                    );
                    prop_assert_eq!(actual, expected);
                }
                Op::ResumeJson => {
                    let json = serde_json::to_string(&ledger).expect("ledger serializes");
                    let restored: RegistrationLedger =
                        serde_json::from_str(&json).expect("ledger deserializes");
                    prop_assert_eq!(&restored, &ledger);
                    ledger = restored;
                }
                Op::ResumeParts { duplicate } => {
                    let mut registrations = ledger.registrations().to_vec();
                    let mut superseded = ledger.superseded().to_vec();
                    let mut pending = ledger.pending().to_vec();
                    if duplicate {
                        registrations.extend(registrations.clone());
                        superseded.extend(superseded.clone());
                        pending.extend(pending.clone());
                    }
                    let restored =
                        RegistrationLedger::from_parts(registrations, superseded, pending);
                    prop_assert_eq!(&restored, &ledger);
                    // Re-running resume over its own output is idempotent.
                    let again = RegistrationLedger::from_parts(
                        restored.registrations().to_vec(),
                        restored.superseded().to_vec(),
                        restored.pending().to_vec(),
                    );
                    prop_assert_eq!(&again, &restored);
                    ledger = restored;
                }
                Op::ReRead { obs } => {
                    let entry = &catalog[obs];
                    let key = entry.key();
                    let before = ledger.clone();
                    if let Some(current) =
                        ledger.current_registration(&entry.reference).cloned()
                    {
                        prop_assert!(!ledger.insert(current));
                    } else if ledger.pending().iter().any(|pending| {
                        ObservationKey::from_reference(&pending.reference) == key
                    }) {
                        let registrable =
                            Registrable::from_reference(entry.reference.clone());
                        prop_assert!(!ledger.record_pending(
                            &registrable,
                            PendingReason::AlreadyRegistered,
                            None,
                        ));
                    }
                    prop_assert_eq!(&ledger, &before);
                }
            }

            check_ledger(&ledger, &model)?;
            check_suggestions(
                &definition,
                &model,
                &ledger,
                &catalog,
                probe_step,
                index,
            )?;

            // Ledger operations have no output channel for Marker/snapshot
            // identity, checklist contents, or step completion.
            prop_assert_eq!(&definition, &definition_before);
            prop_assert_eq!(&step_statuses, &step_statuses_before);
            for (key, view) in &model.current {
                let entry = catalog
                    .iter()
                    .find(|entry| &entry.key() == key)
                    .expect("current entry comes from the catalog");
                prop_assert_eq!(&view.reference, &entry.reference);
            }
            saw_marker_cascade |= model.pending.iter().any(|(_, pending)| {
                pending.reason == PendingReason::OpeningMarkerMoved.as_str()
            }) || model.superseded.iter().any(|entry| {
                entry.revision.reason.as_deref()
                    == Some(PendingReason::OpeningMarkerMoved.as_str())
            });
        }

        // The fixed prefix must have exercised the cascade; otherwise the
        // property would not cover Requirement 12.6.
        prop_assert!(
            saw_marker_cascade,
            "generated sequence never returned a grouped snapshot through a Marker"
        );

        // A final resume of the complete sequence reproduces the same current
        // and pending sets without duplicates.
        let restored = RegistrationLedger::from_parts(
            ledger.registrations().to_vec(),
            ledger.superseded().to_vec(),
            ledger.pending().to_vec(),
        );
        prop_assert_eq!(&restored, &ledger);
        let mut current_keys = BTreeSet::new();
        for registration in restored.registrations() {
            prop_assert!(current_keys.insert(registration.observation_key()));
        }
        let mut pending_keys = BTreeSet::new();
        for pending in restored.pending() {
            let key = ObservationKey::from_reference(&pending.reference);
            prop_assert!(!current_keys.contains(&key));
            prop_assert!(pending_keys.insert(key));
        }
    }
}
