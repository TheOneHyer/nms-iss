//! App-local annotation keys and their equivalent buttons.
//!
//! The Companion reads function keys from `egui` events delivered to its own
//! focused window. It never registers a system-wide shortcut, installs an
//! input hook, or synthesizes input for another process. Every key action has
//! the same gate as an equivalent keyboard-focusable button, and the UI model
//! carries the annotations-only and focus-scope notices.

use eframe::egui::{Event, Key, Modifiers};
pub use iss_logic::companion_annotation::{
    ANNOTATIONS_ONLY_NOTICE, AnnotationBinding, AnnotationBindings, AnnotationButtonModel,
    AnnotationDecision, AnnotationGate, AnnotationIgnoreReason, AnnotationInvocation,
    AnnotationProposal, AnnotationStep, AnnotationTarget, BindingScope, ConfirmationRejection,
    ConfirmedAnnotation, FOCUS_SCOPE_NOTICE, GateContext, NO_OBSERVATION_MESSAGE,
    requires_fresh_confirmation, resolve_annotation_target,
};
use iss_logic::companion_checklist::ChecklistDefinition;
pub use iss_logic::companion_checklist::{AnnotationActionKind, AnnotationKey, SelectorAnnotation};
use iss_logic::session_log::Record;

/// UI model for the annotation action list.
///
/// `actions` supplies the binding, key label, and focus scope. `buttons` is the
/// keyboard-focusable equivalent for every action, including button-only
/// actions. The two notices are shown with the controls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationBindingsView {
    /// All actions in display order.
    pub actions: Vec<AnnotationBinding>,
    /// One accessible button model per action, in the same order.
    pub buttons: Vec<AnnotationButtonModel>,
    /// The annotations-only notice shown above the controls.
    pub annotations_only: &'static str,
    /// The app-local focus-scope notice shown above the controls.
    pub focus_scope: &'static str,
}

impl AnnotationBindingsView {
    /// Builds the view model from the gate's derived bindings.
    #[must_use]
    pub fn from_bindings(bindings: &iss_logic::companion_annotation::AnnotationBindings) -> Self {
        Self {
            actions: bindings.actions().to_vec(),
            buttons: bindings
                .actions()
                .iter()
                .map(AnnotationBinding::button_model)
                .collect(),
            annotations_only: ANNOTATIONS_ONLY_NOTICE,
            focus_scope: FOCUS_SCOPE_NOTICE,
        }
    }
}

/// Alias used by callers that name the key-binding panel.
pub type AnnotationKeyBindingsView = AnnotationBindingsView;

/// The result of offering one egui event to the app-local key handler.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyDispatch {
    /// The gate decision, or `None` when the event was not an unmodified
    /// function-key press.
    pub decision: Option<AnnotationDecision>,
    /// True when the event should be consumed by the annotation surface.
    /// Only a focused, non-modal, non-text invocation is consumed.
    pub consumed: bool,
}

impl KeyDispatch {
    /// An event this handler does not use.
    #[must_use]
    pub const fn unhandled() -> Self {
        Self {
            decision: None,
            consumed: false,
        }
    }

    /// True when the invocation may proceed to the mandatory tail refresh.
    #[must_use]
    pub fn starts_annotation(&self) -> bool {
        matches!(
            self.decision,
            Some(AnnotationDecision::RefreshRequired { .. })
        )
    }
}

/// App-local annotation keys consumed from the focused egui window.
///
/// This is the platform-facing half of the annotation boundary. It has no
/// window-system registration, hook, or input-synthesis API; it only maps an
/// egui key event to the pure [`AnnotationGate`].
#[derive(Debug, Clone)]
pub struct AppLocalKeys {
    gate: AnnotationGate,
}

/// Alias for callers that name the egui implementation explicitly.
pub type EguiAppLocalKeys = AppLocalKeys;

impl AppLocalKeys {
    /// Creates the handler from a derived binding set or a checklist definition.
    #[must_use]
    pub fn new(source: impl Into<iss_logic::companion_annotation::AnnotationBindings>) -> Self {
        Self {
            gate: AnnotationGate::new(source.into()),
        }
    }

    /// Creates the handler directly from a checklist definition.
    #[must_use]
    pub fn from_definition(definition: &ChecklistDefinition) -> Self {
        Self {
            gate: AnnotationGate::from_definition(definition),
        }
    }

    /// The pure gate used by key and button invocations.
    #[must_use]
    pub const fn gate(&self) -> &AnnotationGate {
        &self.gate
    }

    /// The derived bindings.
    #[must_use]
    pub const fn bindings(&self) -> &iss_logic::companion_annotation::AnnotationBindings {
        self.gate.bindings()
    }

    /// The binding/button/notice model consumed by the egui view.
    #[must_use]
    pub fn view_model(&self) -> AnnotationBindingsView {
        AnnotationBindingsView::from_bindings(self.bindings())
    }

    /// Offers one egui event to the gate.
    ///
    /// Releases, repeats, modified shortcuts, non-function keys, and non-key
    /// events are left untouched. A plain function-key press is evaluated by
    /// the gate; it starts an annotation only for a focused, non-modal,
    /// non-text invocation.
    #[must_use]
    pub fn dispatch(&self, context: &GateContext, event: &Event) -> KeyDispatch {
        dispatch_egui_event(&self.gate, context, event)
    }

    /// Convenience form returning only the gate decision.
    #[must_use]
    pub fn handle_key_event(
        &self,
        context: &GateContext,
        event: &Event,
    ) -> Option<AnnotationDecision> {
        self.dispatch(context, event).decision
    }

    /// Invokes the equivalent focusable button for `action_id`.
    ///
    /// The button path uses the same gate and therefore the same refresh and
    /// confirmation requirements as its key binding.
    #[must_use]
    pub fn invoke_button(&self, context: &GateContext, action_id: &str) -> AnnotationDecision {
        self.gate.invoke(
            context.clone(),
            AnnotationInvocation::Button(action_id.to_owned()),
        )
    }

    /// Completes the refresh step for an action.
    ///
    /// `displayed` is the target visible before activation; `refreshed` is the
    /// latest target after the synchronous tail poll.
    #[must_use]
    pub fn refreshed(
        &self,
        action: &AnnotationBinding,
        step: &AnnotationStep,
        displayed: Option<&AnnotationTarget>,
        refreshed: Option<&AnnotationTarget>,
    ) -> AnnotationDecision {
        self.gate.refreshed(action, step, displayed, refreshed)
    }

    /// Resolves the latest target from `records`, then completes the refresh.
    ///
    /// This convenience keeps the required order in one call: the caller
    /// supplies the freshly polled records, and the gate compares the new
    /// target with the one that was displayed before activation.
    #[must_use]
    pub fn refresh_from_records(
        &self,
        definition: &ChecklistDefinition,
        records: &[Record],
        session_id: &str,
        action: &AnnotationBinding,
        step: &AnnotationStep,
        displayed: Option<&AnnotationTarget>,
    ) -> AnnotationDecision {
        let refreshed = resolve_annotation_target(definition, records, session_id, action);
        self.gate
            .refreshed(action, step, displayed, refreshed.as_ref())
    }

    /// Confirms an exact proposal, returning a saveable annotation only when
    /// the user confirms the refreshed target.
    #[must_use]
    pub fn confirm(
        &self,
        proposal: &AnnotationProposal,
        confirmed_target: &AnnotationTarget,
    ) -> AnnotationDecision {
        self.gate.confirm(proposal, confirmed_target)
    }
}

/// Maps an egui function key to the schema-1 annotation key.
#[must_use]
pub fn annotation_key(key: Key) -> Option<AnnotationKey> {
    let number = match key {
        Key::F1 => 1,
        Key::F2 => 2,
        Key::F3 => 3,
        Key::F4 => 4,
        Key::F5 => 5,
        Key::F6 => 6,
        Key::F7 => 7,
        Key::F8 => 8,
        Key::F9 => 9,
        Key::F10 => 10,
        Key::F11 => 11,
        Key::F12 => 12,
        Key::F13 => 13,
        Key::F14 => 14,
        Key::F15 => 15,
        Key::F16 => 16,
        Key::F17 => 17,
        Key::F18 => 18,
        Key::F19 => 19,
        Key::F20 => 20,
        Key::F21 => 21,
        Key::F22 => 22,
        Key::F23 => 23,
        Key::F24 => 24,
        _ => return None,
    };
    AnnotationKey::from_number(number)
}

/// Offers one egui event to `gate` without touching window-system state.
#[must_use]
pub fn dispatch_egui_event(
    gate: &AnnotationGate,
    context: &GateContext,
    event: &Event,
) -> KeyDispatch {
    let Event::Key {
        key,
        pressed: true,
        repeat: false,
        modifiers,
        physical_key: _,
    } = event
    else {
        return KeyDispatch::unhandled();
    };
    if modified(*modifiers) {
        return KeyDispatch::unhandled();
    }
    let Some(key) = annotation_key(*key) else {
        return KeyDispatch::unhandled();
    };

    let decision = gate.invoke(context.clone(), AnnotationInvocation::Key(key));
    let consumed = matches!(decision, AnnotationDecision::RefreshRequired { .. });
    KeyDispatch {
        decision: Some(decision),
        consumed,
    }
}

const fn modified(modifiers: Modifiers) -> bool {
    modifiers.alt || modifiers.command || modifiers.ctrl || modifiers.shift || modifiers.mac_cmd
}

/// Renders the annotation buttons, bindings, focus scope, and safety notice.
///
/// The buttons are ordinary keyboard-focusable egui buttons. Activating one
/// returns the same [`AnnotationDecision`] as the equivalent key; the caller
/// still performs the mandatory refresh and confirmation before saving.
/// Returns at most one activated action for this frame.
#[must_use]
pub fn show_annotation_controls(
    ui: &mut eframe::egui::Ui,
    keys: &AppLocalKeys,
    context: &GateContext,
) -> Option<AnnotationDecision> {
    use eframe::egui::{Button, Role, WidgetInfo};

    let view = keys.view_model();
    ui.label(view.annotations_only);
    ui.label(view.focus_scope);

    let mut activated = None;
    for button in &view.buttons {
        let response = ui.add(Button::new(button.visible_text.clone()));
        let enabled = response.enabled();
        let accessible_name = button.accessible_name.clone();
        response
            .widget_info(|| WidgetInfo::labeled(Role::Button, enabled, accessible_name.clone()));
        if response.clicked() {
            activated = Some(keys.invoke_button(context, &button.action_id));
        }
    }
    activated
}

#[cfg(test)]
mod tests {
    use super::*;
    use iss_logic::companion_annotation::AnnotationIgnoreReason;
    use iss_logic::companion_checklist::parse_definition;
    use iss_logic::companion_selector::MarkerReference;
    use iss_logic::session_log::{MarkerData, RecordBody};

    const SESSION: &str = "20261206T150000Z-3fa2";
    const T: &str = "2026-12-06T15:00:00Z";

    const DEFINITION: &str = r#"
schema = 1
name = "keys_fixture"
version = 1
title = "Key fixture"
probes = ["keys_fixture"]
source = "docs/testing/probe-sessions.md#fixture"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.f7_snapshot]
label = "F7 snapshot"
kind = "observation"
id_pointer = "/data/snapshot"

[selectors.f7_snapshot.annotation]
action = "probe-snapshot"
primary = true
binding = "F7"

[[selectors.f7_snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[[steps]]
id = "capture"
order = 10
phase = "procedure"
title = "Capture snapshot"
instruction = "Press F8 then F7 in game, then annotate here."
next_action = "Annotate the snapshot."
source = "docs/testing/probe-sessions.md#fixture"
"#;

    fn definition() -> ChecklistDefinition {
        parse_definition("keys-fixture.toml", DEFINITION).expect("valid key fixture")
    }

    fn step() -> AnnotationStep {
        AnnotationStep {
            id: "capture".to_owned(),
            title: "Capture snapshot".to_owned(),
        }
    }

    fn key_event(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::default(),
        }
    }

    fn marker_record(seq: u64, number: u64) -> Record {
        Record {
            seq,
            t: T.to_owned(),
            probe: "keys_fixture".to_owned(),
            body: RecordBody::Marker {
                data: MarkerData { number },
            },
        }
    }

    #[test]
    fn maps_all_schema_function_keys() {
        for number in 1..=24 {
            let key = AnnotationKey::from_number(number).expect("F1-F24");
            let egui_key = match number {
                1 => Key::F1,
                2 => Key::F2,
                3 => Key::F3,
                4 => Key::F4,
                5 => Key::F5,
                6 => Key::F6,
                7 => Key::F7,
                8 => Key::F8,
                9 => Key::F9,
                10 => Key::F10,
                11 => Key::F11,
                12 => Key::F12,
                13 => Key::F13,
                14 => Key::F14,
                15 => Key::F15,
                16 => Key::F16,
                17 => Key::F17,
                18 => Key::F18,
                19 => Key::F19,
                20 => Key::F20,
                21 => Key::F21,
                22 => Key::F22,
                23 => Key::F23,
                24 => Key::F24,
                _ => unreachable!(),
            };
            assert_eq!(annotation_key(egui_key), Some(key));
        }
        assert_eq!(annotation_key(Key::A), None);
    }

    #[test]
    fn bindings_expose_f8_marker_and_declared_f7_snapshot() {
        let keys = AppLocalKeys::from_definition(&definition());
        let marker = keys.bindings().action("marker").expect("marker");
        assert_eq!(marker.key, Some(AnnotationKey::F8));
        let snapshot = keys.bindings().action("f7_snapshot").expect("snapshot");
        assert_eq!(snapshot.key, Some(AnnotationKey::F7));
        assert!(snapshot.primary);
        assert!(keys.bindings().action_for_key(AnnotationKey::F6).is_none());
    }

    #[test]
    fn key_dispatch_requires_focus_and_no_modal_or_text_input() {
        let keys = AppLocalKeys::from_definition(&definition());
        let mut context = GateContext::focused(step());

        let focused = keys.dispatch(&context, &key_event(Key::F8));
        assert!(focused.consumed);
        assert!(matches!(
            focused.decision,
            Some(AnnotationDecision::RefreshRequired { .. })
        ));

        context.companion_focused = false;
        let unfocused = keys.dispatch(&context, &key_event(Key::F8));
        assert!(!unfocused.consumed);
        assert_eq!(
            unfocused.decision,
            Some(AnnotationDecision::Ignored(
                AnnotationIgnoreReason::NotFocused
            ))
        );

        let mut context = GateContext::focused(step());
        context.modal_open = true;
        assert!(!keys.dispatch(&context, &key_event(Key::F8)).consumed);

        let mut context = GateContext::focused(step());
        context.text_input_active = true;
        assert!(!keys.dispatch(&context, &key_event(Key::F8)).consumed);
    }

    #[test]
    fn releases_repeats_and_modified_keys_are_left_alone() {
        let keys = AppLocalKeys::from_definition(&definition());
        let context = GateContext::focused(step());
        let mut release = key_event(Key::F8);
        if let Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        assert_eq!(keys.dispatch(&context, &release), KeyDispatch::unhandled());

        let mut repeat = key_event(Key::F8);
        if let Event::Key { repeat, .. } = &mut repeat {
            *repeat = true;
        }
        assert_eq!(keys.dispatch(&context, &repeat), KeyDispatch::unhandled());

        let mut modified_event = key_event(Key::F8);
        if let Event::Key { modifiers, .. } = &mut modified_event {
            modifiers.alt = true;
        }
        assert_eq!(
            keys.dispatch(&context, &modified_event),
            KeyDispatch::unhandled()
        );
        assert_eq!(
            keys.dispatch(&context, &Event::Text("F8".to_owned())),
            KeyDispatch::unhandled()
        );
    }

    #[test]
    fn buttons_have_accessible_names_and_same_refresh_flow() {
        let keys = AppLocalKeys::from_definition(&definition());
        let view = keys.view_model();
        assert_eq!(view.actions.len(), view.buttons.len());
        assert_eq!(view.annotations_only, ANNOTATIONS_ONLY_NOTICE);
        assert_eq!(view.focus_scope, FOCUS_SCOPE_NOTICE);
        for button in &view.buttons {
            assert_ne!(button.accessible_name.trim(), "");
            assert!(
                button.visible_text.contains(
                    &button
                        .key
                        .map_or_else(|| "button only".to_owned(), AnnotationKey::label)
                )
            );
        }

        let context = GateContext::focused(step());
        let decision = keys.invoke_button(&context, "f7_snapshot");
        let AnnotationDecision::RefreshRequired { action } = decision else {
            panic!("expected refresh, got {decision:?}");
        };
        assert_eq!(action.selector, "f7_snapshot");
    }

    #[test]
    fn refresh_resolves_existing_records_and_detects_change() {
        let definition = definition();
        let keys = AppLocalKeys::from_definition(&definition);
        let marker = keys
            .bindings()
            .action("marker")
            .expect("marker action")
            .clone();
        let records = vec![marker_record(1, 1), marker_record(2, 2)];
        let displayed = AnnotationTarget::marker("marker", MarkerReference::new(1, 1, 1));
        let decision = keys.refresh_from_records(
            &definition,
            &records,
            SESSION,
            &marker,
            &step(),
            Some(&displayed),
        );
        let AnnotationDecision::ReconfirmTarget { previous, proposal } = decision else {
            panic!("expected changed-target confirmation, got {decision:?}");
        };
        assert_eq!(previous, Some(displayed));
        assert_eq!(proposal.reference_text(), "Marker #2 (seq 2, line 2)");

        let save = keys.confirm(&proposal, &proposal.target);
        assert!(save.is_save());
    }

    #[test]
    fn no_game_observation_is_never_replaced_by_a_placeholder() {
        let keys = AppLocalKeys::from_definition(&definition());
        let marker = keys
            .bindings()
            .action("marker")
            .expect("marker action")
            .clone();
        let decision =
            keys.refresh_from_records(&definition(), &[], SESSION, &marker, &step(), None);
        assert!(matches!(decision, AnnotationDecision::NoObservation { .. }));
    }

    #[test]
    fn annotation_controls_render_without_a_window() {
        let context = eframe::egui::Context::default();
        let keys = AppLocalKeys::from_definition(&definition());
        let gate_context = GateContext::focused(step());
        let mut rendered = false;
        let mut output = context.run_ui(eframe::egui::RawInput::default(), |ui| {
            assert!(
                show_annotation_controls(ui, &keys, &gate_context).is_none(),
                "no button was clicked"
            );
            rendered = true;
        });
        output.textures_delta.clear();
        assert!(rendered);
    }
}
