// Feature: probe-session-companion, Property 9: App-local annotation requires focus, refresh, and confirmation
//! Property 9: App-local annotation requires focus, refresh, and confirmation
//!
//! **Validates: Requirements 1.4, 8.1, 8.3, 8.4, 8.5, 8.6, 8.9, 17.6**
//!
//! The generated states exercise focused/unfocused and modal/non-modal
//! invocations, bound F8/F6/F7 keys, equivalent buttons, refresh completion,
//! present and absent before/after targets, changed targets, and explicit,
//! stale, or missing confirmation. Saving is checked against the in-memory
//! `Run_Record` model so the confirmed `Observation_Reference`, `Checklist_Step`,
//! and correction history stay bound together.

use std::collections::BTreeMap;

use iss_logic::companion_annotation::{
    AnnotationBinding, AnnotationBindings, AnnotationDecision, AnnotationGate,
    AnnotationIgnoreReason, AnnotationInvocation, AnnotationKey, AnnotationStep, AnnotationTarget,
    BindingScope, ConfirmationRejection, ConfirmedAnnotation, GateContext, NO_OBSERVATION_MESSAGE,
    requires_fresh_confirmation,
};
use iss_logic::companion_checklist::{
    AnnotationActionKind, ChecklistDefinition, ChecklistStep, DefinitionId, ObservationSpec, Phase,
    Selector, SelectorAnnotation, SelectorGroup,
};
use iss_logic::companion_run::{
    Annotation as RunAnnotation, AnnotationValue as RunAnnotationValue,
    MarkerReference as RunMarkerReference, ObservationRecordRef,
    ObservationReference as RunObservationReference, RunRecord, StepRun,
};
use iss_logic::companion_selector::{MarkerReference, ObservationRecord, ObservationReference};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;
use serde_json::json;

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const PROBE: &str = "annotation_fixture";
const MARKER_SELECTOR: &str = "marker";
const DEFAULT_SNAPSHOT_SELECTOR: &str = "snapshot";
const F7_SNAPSHOT_SELECTOR: &str = "f7_snapshot";
const EXTRA_SNAPSHOT_SELECTOR: &str = "extra_snapshot";

#[derive(Debug, Clone, Copy)]
enum BindingConfig {
    DefaultF6,
    DeclaredF7,
    SplitF6F7,
}

impl BindingConfig {
    const fn primary_selector(self) -> &'static str {
        match self {
            Self::DefaultF6 | Self::SplitF6F7 => DEFAULT_SNAPSHOT_SELECTOR,
            Self::DeclaredF7 => F7_SNAPSHOT_SELECTOR,
        }
    }

    fn definition(self) -> ChecklistDefinition {
        let mut selectors = BTreeMap::new();
        selectors.insert(
            MARKER_SELECTOR.to_owned(),
            selector("F8 marker", "marker", None),
        );

        let primary_annotation = match self {
            Self::DefaultF6 => None,
            Self::DeclaredF7 => Some(SelectorAnnotation {
                action: AnnotationActionKind::ProbeSnapshot,
                primary: true,
                binding: Some(AnnotationKey::F7),
                label: None,
            }),
            Self::SplitF6F7 => Some(SelectorAnnotation {
                action: AnnotationActionKind::ProbeSnapshot,
                primary: true,
                binding: Some(AnnotationKey::F6),
                label: None,
            }),
        };
        selectors.insert(
            self.primary_selector().to_owned(),
            selector("Primary Probe_Snapshot", "observation", primary_annotation),
        );

        if matches!(self, Self::SplitF6F7) {
            selectors.insert(
                EXTRA_SNAPSHOT_SELECTOR.to_owned(),
                selector(
                    "Secondary F7 Probe_Snapshot",
                    "observation",
                    Some(SelectorAnnotation {
                        action: AnnotationActionKind::ProbeSnapshot,
                        primary: false,
                        binding: Some(AnnotationKey::F7),
                        label: None,
                    }),
                ),
            );
        }

        ChecklistDefinition {
            schema: 1,
            name: "annotation_fixture".to_owned(),
            version: 1,
            title: "Annotation fixture".to_owned(),
            probes: vec![PROBE.to_owned()],
            source: "docs/testing/probe-sessions.md#fixture".to_owned(),
            selectors,
            steps: vec![ChecklistStep {
                id: "capture".to_owned(),
                order: 10,
                phase: Phase::Procedure,
                title: "Capture observation".to_owned(),
                instruction: "Annotate the game-produced observation.".to_owned(),
                next_action: "Confirm the refreshed target.".to_owned(),
                source: "docs/testing/probe-sessions.md#fixture".to_owned(),
                expected: Vec::new(),
                required_markers: 0,
                observations: vec![ObservationSpec {
                    selector: self.primary_selector().to_owned(),
                    min_count: 1,
                    expected_id: None,
                }],
                fields: Vec::new(),
                screenshots: Vec::new(),
                cross_checks: Vec::new(),
                allow_not_covered: false,
            }],
        }
    }
}

fn selector(label: &str, kind: &str, annotation: Option<SelectorAnnotation>) -> Selector {
    Selector {
        label: label.to_owned(),
        kind: kind.to_owned(),
        probe: None,
        group: SelectorGroup::None,
        id_pointer: Some(match kind {
            "marker" => "/data/number".to_owned(),
            _ => "/data/snapshot".to_owned(),
        }),
        context_pointers: Vec::new(),
        group_pointer: None,
        matches: Vec::new(),
        annotation,
    }
}

#[derive(Debug, Clone, Copy)]
enum ButtonChoice {
    Marker,
    Primary,
    Secondary,
}

impl ButtonChoice {
    fn action_id(self, config: BindingConfig) -> String {
        match self {
            Self::Marker => MARKER_SELECTOR.to_owned(),
            Self::Primary => config.primary_selector().to_owned(),
            Self::Secondary => EXTRA_SNAPSHOT_SELECTOR.to_owned(),
        }
    }
}

#[derive(Debug, Clone)]
enum InvocationSpec {
    Key(AnnotationKey),
    Button(ButtonChoice),
}

impl InvocationSpec {
    fn invocation(&self, config: BindingConfig) -> AnnotationInvocation {
        match self {
            Self::Key(key) => AnnotationInvocation::Key(*key),
            Self::Button(choice) => AnnotationInvocation::Button(choice.action_id(config)),
        }
    }

    fn expected_action<'a>(
        &self,
        config: BindingConfig,
        bindings: &'a AnnotationBindings,
    ) -> Result<&'a AnnotationBinding, AnnotationIgnoreReason> {
        match self {
            Self::Key(key) => bindings
                .action_for_key(*key)
                .ok_or(AnnotationIgnoreReason::UnknownKey(*key)),
            Self::Button(choice) => {
                let id = choice.action_id(config);
                bindings
                    .action(&id)
                    .ok_or(AnnotationIgnoreReason::UnknownAction(id))
            }
        }
    }
}

#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
struct RefreshSpec {
    completed: bool,
    before_present: bool,
    after_present: bool,
    same_when_both_present: bool,
    before_variant: u64,
    after_variant: u64,
}

#[derive(Debug, Clone, Copy)]
enum ConfirmationSpec {
    NotGiven,
    Correct,
    StaleOrOther,
}

#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
struct Scenario {
    config: BindingConfig,
    focused: bool,
    modal_open: bool,
    text_input_active: bool,
    has_step: bool,
    step: AnnotationStep,
    invocation: InvocationSpec,
    refresh: RefreshSpec,
    confirmation: ConfirmationSpec,
}

fn binding_config() -> impl Strategy<Value = BindingConfig> {
    prop::sample::select(vec![
        BindingConfig::DefaultF6,
        BindingConfig::DeclaredF7,
        BindingConfig::SplitF6F7,
    ])
}

fn mostly_true() -> impl Strategy<Value = bool> {
    prop::bool::weighted(0.8)
}

fn mostly_false() -> impl Strategy<Value = bool> {
    prop::bool::weighted(0.2)
}

fn variant() -> impl Strategy<Value = u64> {
    0u64..=1_000_000
}

fn step() -> impl Strategy<Value = AnnotationStep> {
    ("[a-z][a-z0-9-]{0,12}", "[A-Za-z][A-Za-z0-9 -]{0,24}")
        .prop_map(|(id, title)| AnnotationStep { id, title })
}

fn invocation_spec() -> impl Strategy<Value = InvocationSpec> {
    prop_oneof![
        4 => prop::sample::select(vec![
            AnnotationKey::F6,
            AnnotationKey::F7,
            AnnotationKey::F8,
        ])
        .prop_map(InvocationSpec::Key),
        1 => Just(InvocationSpec::Key(AnnotationKey::F9)),
        2 => prop::sample::select(vec![
            ButtonChoice::Marker,
            ButtonChoice::Primary,
            ButtonChoice::Secondary,
        ])
        .prop_map(InvocationSpec::Button),
    ]
}

fn refresh_spec() -> impl Strategy<Value = RefreshSpec> {
    (
        mostly_true(),
        any::<bool>(),
        prop::bool::weighted(0.75),
        any::<bool>(),
        variant(),
        variant(),
    )
        .prop_map(
            |(
                completed,
                before_present,
                after_present,
                same_when_both_present,
                before_variant,
                after_variant,
            )| RefreshSpec {
                completed,
                before_present,
                after_present,
                same_when_both_present,
                before_variant,
                after_variant,
            },
        )
}

fn confirmation_spec() -> impl Strategy<Value = ConfirmationSpec> {
    prop_oneof![
        1 => Just(ConfirmationSpec::NotGiven),
        3 => Just(ConfirmationSpec::Correct),
        2 => Just(ConfirmationSpec::StaleOrOther),
    ]
}

fn scenario() -> impl Strategy<Value = Scenario> {
    (
        binding_config(),
        mostly_true(),
        mostly_false(),
        mostly_false(),
        prop::bool::weighted(0.95),
        step(),
        invocation_spec(),
        refresh_spec(),
        confirmation_spec(),
    )
        .prop_map(
            |(
                config,
                focused,
                modal_open,
                text_input_active,
                has_step,
                step,
                invocation,
                refresh,
                confirmation,
            )| Scenario {
                config,
                focused,
                modal_open,
                text_input_active,
                has_step,
                step,
                invocation,
                refresh,
                confirmation,
            },
        )
}

fn target_for_action(action: &AnnotationBinding, variant: u64) -> AnnotationTarget {
    let line = usize::try_from(variant)
        .unwrap_or(usize::MAX)
        .saturating_add(1);
    match action.kind {
        AnnotationActionKind::Marker => AnnotationTarget::marker(
            action.selector.clone(),
            MarkerReference::new(variant, line, variant.saturating_add(1)),
        ),
        AnnotationActionKind::ProbeSnapshot => {
            let id = json!(variant);
            let mut context = BTreeMap::new();
            context.insert("/data/snapshot".to_owned(), id.clone());
            let marker = (variant.is_multiple_of(2)).then(|| {
                MarkerReference::new(
                    variant.saturating_sub(1),
                    line.saturating_sub(1),
                    variant.saturating_add(1),
                )
            });
            AnnotationTarget::probe_snapshot(ObservationReference {
                session_id: SESSION_ID.to_owned(),
                selector: action.selector.clone(),
                probe: action.probe.clone().unwrap_or_else(|| PROBE.to_owned()),
                kind: "observation".to_owned(),
                records: vec![ObservationRecord {
                    seq: variant,
                    line,
                    t: format!(
                        "2026-12-06T15:{:02}:{:02}.{:03}Z",
                        (variant / 60) % 60,
                        variant % 60,
                        variant % 1_000
                    ),
                    id: Some(id),
                    context,
                }],
                marker,
                layout_unverified: variant.is_multiple_of(3),
            })
        }
    }
}

fn assert_bindings(config: BindingConfig, gate: &AnnotationGate) -> Result<(), TestCaseError> {
    let bindings = gate.bindings();
    prop_assert_eq!(gate.scope(), BindingScope::AppLocal);
    prop_assert_eq!(
        bindings
            .action_for_key(AnnotationKey::F8)
            .map(|action| action.id.as_str()),
        Some(MARKER_SELECTOR)
    );

    match config {
        BindingConfig::DefaultF6 => {
            prop_assert_eq!(
                bindings
                    .action_for_key(AnnotationKey::F6)
                    .map(|action| action.id.as_str()),
                Some(DEFAULT_SNAPSHOT_SELECTOR)
            );
            prop_assert!(bindings.action_for_key(AnnotationKey::F7).is_none());
        }
        BindingConfig::DeclaredF7 => {
            prop_assert!(bindings.action_for_key(AnnotationKey::F6).is_none());
            prop_assert_eq!(
                bindings
                    .action_for_key(AnnotationKey::F7)
                    .map(|action| action.id.as_str()),
                Some(F7_SNAPSHOT_SELECTOR)
            );
        }
        BindingConfig::SplitF6F7 => {
            prop_assert_eq!(
                bindings
                    .action_for_key(AnnotationKey::F6)
                    .map(|action| action.id.as_str()),
                Some(DEFAULT_SNAPSHOT_SELECTOR)
            );
            prop_assert_eq!(
                bindings
                    .action_for_key(AnnotationKey::F7)
                    .map(|action| action.id.as_str()),
                Some(EXTRA_SNAPSHOT_SELECTOR)
            );
        }
    }

    for action in bindings.actions() {
        prop_assert_eq!(action.scope, BindingScope::AppLocal);
        prop_assert!(action.scope_text().contains("App-local"));
        prop_assert!(!action.accessible_name().trim().is_empty());
        let button = action.button_model();
        prop_assert_eq!(button.scope, BindingScope::AppLocal);
        prop_assert!(!button.accessible_name.trim().is_empty());
        prop_assert!(button.visible_text.contains(&action.label));
    }
    Ok(())
}

fn assert_reference_binds_target(
    reference: &RunObservationReference,
    target: &AnnotationTarget,
) -> Result<(), TestCaseError> {
    prop_assert_eq!(reference.selector.as_str(), target.selector());
    match target {
        AnnotationTarget::Marker {
            reference: marker, ..
        } => {
            prop_assert_eq!(&reference.kind, "marker");
            prop_assert_eq!(reference.records.len(), 1);
            let record = &reference.records[0];
            prop_assert_eq!(record.seq, marker.seq);
            prop_assert_eq!(record.line, marker.line);
            prop_assert_eq!(&record.id, &Some(json!(marker.number)));
            prop_assert_eq!(
                record.context.get("/data/number"),
                Some(&json!(marker.number))
            );
            prop_assert_eq!(
                &reference.marker,
                &Some(RunMarkerReference::new(
                    marker.seq,
                    marker.line,
                    marker.number
                ))
            );
        }
        AnnotationTarget::ProbeSnapshot(expected) => {
            prop_assert_eq!(&reference.session_id, &expected.session_id);
            prop_assert_eq!(&reference.probe, &expected.probe);
            prop_assert_eq!(&reference.kind, &expected.kind);
            prop_assert_eq!(reference.layout_unverified, expected.layout_unverified);
            prop_assert_eq!(reference.records.len(), expected.records.len());
            for (actual, expected) in reference.records.iter().zip(&expected.records) {
                prop_assert_eq!(actual.seq, expected.seq);
                prop_assert_eq!(actual.line, expected.line);
                prop_assert_eq!(&actual.t, &expected.t);
                prop_assert_eq!(&actual.id, &expected.id);
                prop_assert_eq!(&actual.context, &expected.context);
            }
            match (&reference.marker, &expected.marker) {
                (Some(actual), Some(expected)) => {
                    prop_assert_eq!(actual.seq, expected.seq);
                    prop_assert_eq!(actual.line, expected.line);
                    prop_assert_eq!(actual.number, expected.number);
                }
                (None, None) => {}
                _ => return Err(TestCaseError::fail("marker context changed while saving")),
            }
        }
    }
    Ok(())
}

fn run_reference(action: &AnnotationBinding, target: &AnnotationTarget) -> RunObservationReference {
    match target {
        AnnotationTarget::Marker {
            selector,
            reference: marker,
        } => RunObservationReference::new(
            SESSION_ID,
            selector,
            action.probe.as_deref().unwrap_or(PROBE),
            "marker",
        )
        .with_record(
            ObservationRecordRef::new(
                marker.seq,
                marker.line,
                format!("2026-12-06T15:00:{:02}.000Z", marker.seq % 60),
            )
            .with_id(marker.number)
            .with_context("/data/number", marker.number),
        )
        .with_marker(RunMarkerReference::new(
            marker.seq,
            marker.line,
            marker.number,
        )),
        AnnotationTarget::ProbeSnapshot(reference) => RunObservationReference {
            session_id: reference.session_id.clone(),
            selector: reference.selector.clone(),
            probe: reference.probe.clone(),
            kind: reference.kind.clone(),
            records: reference
                .records
                .iter()
                .map(|record| ObservationRecordRef {
                    seq: record.seq,
                    line: record.line,
                    t: record.t.clone(),
                    id: record.id.clone(),
                    context: record.context.clone(),
                })
                .collect(),
            marker: reference
                .marker
                .as_ref()
                .map(|marker| RunMarkerReference::new(marker.seq, marker.line, marker.number)),
            layout_unverified: reference.layout_unverified,
        },
    }
}

fn assert_saved_annotation_binds_step_and_revision(
    confirmed: &ConfirmedAnnotation,
    action: &AnnotationBinding,
    step: &AnnotationStep,
) -> Result<(), TestCaseError> {
    prop_assert_eq!(&confirmed.action, action);
    prop_assert_eq!(&confirmed.step, step);

    let reference = run_reference(action, &confirmed.target);
    assert_reference_binds_target(&reference, &confirmed.target)?;

    let mut step_run = StepRun::new(step.id.clone());
    step_run.add_annotation(RunAnnotation::new(
        "annotation-1".to_owned(),
        confirmed.label.clone(),
        reference.clone(),
    ));

    let mut record = RunRecord::new(
        "run-1",
        SESSION_ID,
        DefinitionId {
            name: "annotation_fixture".to_owned(),
            version: 1,
            schema: 1,
            sha256: "0".repeat(64),
        },
        PROBE,
        "0.1.0",
        "2026-12-06T16:00:00Z",
    );
    record.current_step.clone_from(&step.id);
    record.steps.push(step_run);

    prop_assert_eq!(&record.current_step, &step.id);
    prop_assert_eq!(&record.steps[0].step_id, &step.id);
    let saved = &mut record.steps[0].annotations[0];
    prop_assert_eq!(&saved.label, &confirmed.label);
    prop_assert_eq!(&saved.reference, &reference);
    prop_assert!(saved.revisions.is_empty());
    prop_assert!(saved.superseded.is_empty());

    let original = RunAnnotationValue::new(saved.label.clone(), saved.reference.clone());
    let mut corrected_reference = original.reference.clone();
    corrected_reference.layout_unverified = !corrected_reference.layout_unverified;
    let corrected_label = format!("{} corrected", original.label);
    saved.revise(
        "2026-12-06T16:05:00Z",
        corrected_label.clone(),
        corrected_reference.clone(),
        Some("confirmed the refreshed target".to_owned()),
    );

    prop_assert_eq!(&saved.label, &corrected_label);
    prop_assert_eq!(&saved.reference, &corrected_reference);
    prop_assert_eq!(&saved.superseded, &vec![original.clone()]);
    prop_assert_eq!(saved.revisions.len(), 1);
    let revision = &saved.revisions[0];
    prop_assert_eq!(
        &revision.previous,
        &serde_json::to_value(&original).expect("original annotation serializes")
    );
    prop_assert_eq!(
        &revision.new,
        &serde_json::to_value(RunAnnotationValue::new(
            saved.label.clone(),
            saved.reference.clone()
        ))
        .expect("corrected annotation serializes")
    );
    prop_assert_eq!(&revision.at, "2026-12-06T16:05:00Z");
    prop_assert_eq!(
        revision.reason.as_deref(),
        Some("confirmed the refreshed target")
    );
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 1.4, 8.1, 8.3, 8.4, 8.5, 8.6, 8.9, 17.6**
    #[test]
    fn app_local_annotation_requires_focus_refresh_and_confirmation(scenario in scenario()) {
        check_scenario(&scenario)?;
    }
}

#[allow(clippy::too_many_lines)]
fn check_scenario(scenario: &Scenario) -> Result<(), TestCaseError> {
    let definition = scenario.config.definition();
    let gate = AnnotationGate::from_definition(&definition);
    assert_bindings(scenario.config, &gate)?;

    let active_scope = gate.scope();
    prop_assert_eq!(
        active_scope.is_active(scenario.focused, scenario.modal_open),
        scenario.focused && !scenario.modal_open
    );

    let context = GateContext {
        companion_focused: scenario.focused,
        modal_open: scenario.modal_open,
        text_input_active: scenario.text_input_active,
        current_step: scenario.has_step.then(|| scenario.step.clone()),
    };
    let decision = gate.invoke(context, scenario.invocation.invocation(scenario.config));

    if !scenario.focused {
        prop_assert_eq!(
            decision,
            AnnotationDecision::Ignored(AnnotationIgnoreReason::NotFocused)
        );
        return Ok(());
    }
    if scenario.modal_open {
        prop_assert_eq!(
            decision,
            AnnotationDecision::Ignored(AnnotationIgnoreReason::ModalOpen)
        );
        return Ok(());
    }
    if scenario.text_input_active {
        prop_assert_eq!(
            decision,
            AnnotationDecision::Ignored(AnnotationIgnoreReason::TextInputActive)
        );
        return Ok(());
    }
    if !scenario.has_step {
        prop_assert_eq!(
            decision,
            AnnotationDecision::Ignored(AnnotationIgnoreReason::NoActiveStep)
        );
        return Ok(());
    }

    let expected_action = scenario
        .invocation
        .expected_action(scenario.config, gate.bindings());
    let action = match (expected_action, &decision) {
        (Ok(expected), AnnotationDecision::RefreshRequired { action }) => {
            prop_assert_eq!(action, expected);
            action.clone()
        }
        (Err(reason), AnnotationDecision::Ignored(actual)) => {
            prop_assert_eq!(actual, &reason);
            prop_assert!(!decision.is_save());
            return Ok(());
        }
        (expected, actual) => {
            return Err(TestCaseError::fail(format!(
                "invocation produced {actual:?}, expected {expected:?}"
            )));
        }
    };

    // A bound invocation only requests the mandatory refresh. It cannot
    // confirm or save until the refreshed target has been supplied.
    prop_assert!(!decision.is_save());
    prop_assert!(!decision.requires_confirmation());
    prop_assert!(decision.proposal().is_none());
    if !scenario.refresh.completed {
        return Ok(());
    }

    let before_variant = if scenario.refresh.before_present
        && scenario.refresh.after_present
        && scenario.refresh.same_when_both_present
    {
        scenario.refresh.after_variant
    } else if scenario.refresh.before_present
        && scenario.refresh.after_present
        && scenario.refresh.before_variant == scenario.refresh.after_variant
    {
        scenario.refresh.after_variant.wrapping_add(1)
    } else {
        scenario.refresh.before_variant
    };
    let displayed = scenario
        .refresh
        .before_present
        .then(|| target_for_action(&action, before_variant));
    let refreshed = scenario
        .refresh
        .after_present
        .then(|| target_for_action(&action, scenario.refresh.after_variant));
    let fresh_confirmation = requires_fresh_confirmation(displayed.as_ref(), refreshed.as_ref());
    let refreshed_decision = gate.refreshed(
        &action,
        &scenario.step,
        displayed.as_ref(),
        refreshed.as_ref(),
    );

    let Some(refreshed_target) = refreshed.as_ref() else {
        prop_assert_eq!(
            &refreshed_decision,
            &AnnotationDecision::NoObservation {
                action: action.clone(),
                message: NO_OBSERVATION_MESSAGE.to_owned(),
            }
        );
        prop_assert!(!refreshed_decision.is_save());
        prop_assert!(refreshed_decision.proposal().is_none());
        return Ok(());
    };

    let proposal = if fresh_confirmation {
        match &refreshed_decision {
            AnnotationDecision::ReconfirmTarget { previous, proposal } => {
                prop_assert_eq!(previous, &displayed);
                prop_assert_eq!(&proposal.target, refreshed_target);
                prop_assert_eq!(&proposal.step, &scenario.step);
                prop_assert!(!proposal.reference_text().is_empty());
                if let Some(previous) = previous {
                    prop_assert!(!previous.reference_text().is_empty());
                }
                proposal.clone()
            }
            other => {
                return Err(TestCaseError::fail(format!(
                    "changed target produced {other:?}, not ReconfirmTarget"
                )));
            }
        }
    } else {
        match &refreshed_decision {
            AnnotationDecision::ConfirmTarget { proposal } => {
                prop_assert_eq!(&proposal.target, refreshed_target);
                prop_assert_eq!(&proposal.step, &scenario.step);
                proposal.clone()
            }
            other => {
                return Err(TestCaseError::fail(format!(
                    "unchanged target produced {other:?}, not ConfirmTarget"
                )));
            }
        }
    };
    prop_assert!(refreshed_decision.requires_confirmation());
    prop_assert!(!refreshed_decision.is_save());

    match scenario.confirmation {
        ConfirmationSpec::NotGiven => {
            prop_assert!(!refreshed_decision.is_save());
        }
        ConfirmationSpec::Correct => {
            let saved = gate.confirm(&proposal, refreshed_target);
            let AnnotationDecision::Save { annotation } = &saved else {
                return Err(TestCaseError::fail(format!(
                    "correct confirmation did not save: {saved:?}"
                )));
            };
            prop_assert!(saved.is_save());
            prop_assert_eq!(&annotation.target, refreshed_target);
            prop_assert_eq!(&annotation.step, &scenario.step);
            prop_assert_eq!(&annotation.label, &proposal.proposed_label);
            assert_saved_annotation_binds_step_and_revision(annotation, &action, &scenario.step)?;
        }
        ConfirmationSpec::StaleOrOther => {
            let wrong = match &displayed {
                Some(previous) if previous != refreshed_target => previous.clone(),
                _ => target_for_action(&action, scenario.refresh.after_variant.wrapping_add(1)),
            };
            prop_assert_ne!(&wrong, refreshed_target);
            let rejected = gate.confirm(&proposal, &wrong);
            match &rejected {
                AnnotationDecision::ConfirmationRejected { reason, .. } => {
                    prop_assert_eq!(
                        reason,
                        &ConfirmationRejection::TargetMismatch {
                            required: refreshed_target.clone(),
                            confirmed: wrong,
                        }
                    );
                }
                other => {
                    return Err(TestCaseError::fail(format!(
                        "stale confirmation was not rejected: {other:?}"
                    )));
                }
            }
            prop_assert!(!rejected.is_save());
        }
    }
    Ok(())
}
