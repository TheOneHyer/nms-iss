//! Pure app-local annotation bindings and confirmation gate.
//!
//! The Companion annotates observations that already exist in the
//! `Session_Log`; it never produces a Marker or `Probe_Snapshot`. This module
//! owns the two pure decisions behind that boundary:
//!
//! - which app-local key and equivalent button each checklist selector
//!   exposes, including the F8 Marker default, the F6 primary
//!   `Probe_Snapshot` default, and a declared override such as F7; and
//! - whether an invocation may proceed. A focused, non-modal invocation first
//!   requests a tail refresh, then requires explicit confirmation of the
//!   refreshed target and current checklist step. A changed target requires a
//!   fresh confirmation and an unfocused key produces no action.
//!
//! There is no I/O, windowing, global-hotkey, or input-synthesis code here.
//! `iss-companion` consumes the gate from its egui key path.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

pub use crate::companion_checklist::{AnnotationActionKind, AnnotationKey, SelectorAnnotation};
use crate::companion_checklist::{ChecklistDefinition, ChecklistStep, Selector};
use crate::companion_selector::{self, MarkerReference, ObservationReference};
use crate::session_log::Record;

/// The UI notice attached to every annotation action.
pub const ANNOTATIONS_ONLY_NOTICE: &str = "Annotations only; no input is sent to NMS.";

/// The focus-scope notice attached to every binding.
pub const FOCUS_SCOPE_NOTICE: &str =
    "App-local: active only while the Companion window is focused. NMS keeps F8, F6, and F7.";

/// The no-substitution message shown when no game-produced target exists.
pub const NO_OBSERVATION_MESSAGE: &str = "No game-produced observation is available to annotate.";

/// The message shown when an invocation has no active checklist step.
pub const NO_ACTIVE_STEP_MESSAGE: &str = "Select a checklist step before annotating.";

/// The focus scope of an annotation binding.
///
/// Only [`BindingScope::AppLocal`] exists in schema 1: a binding is live while
/// the Companion has keyboard focus and no modal is open. It never intercepts a
/// key while another application, including NMS, has focus.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BindingScope {
    /// The binding is consumed from the focused Companion window only.
    #[default]
    AppLocal,
}

impl BindingScope {
    /// Returns whether an invocation in this scope may act.
    #[must_use]
    pub const fn is_active(self, companion_focused: bool, modal_open: bool) -> bool {
        matches!(self, Self::AppLocal) && companion_focused && !modal_open
    }

    /// Human-readable focus scope shown beside each binding.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::AppLocal => FOCUS_SCOPE_NOTICE,
        }
    }
}

impl fmt::Display for BindingScope {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.description())
    }
}

/// A checklist-derived app-local annotation action.
///
/// The action always has an equivalent button. `key` is `None` for a
/// button-only action, or when a definition leaves a non-primary snapshot
/// action unbound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnotationBinding {
    /// Stable action id. It is the selector id, so it never names a Probe.
    pub id: String,
    /// Selector whose latest observation is annotated.
    pub selector: String,
    /// Marker or `Probe_Snapshot` role.
    pub kind: AnnotationActionKind,
    /// Probe context used when resolving a Marker in a multi-Probe session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<String>,
    /// Accessible, non-empty action label.
    pub label: String,
    /// App-local key, or `None` for a button-only action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<AnnotationKey>,
    /// True for the checklist's primary `Probe_Snapshot` action.
    pub primary: bool,
    /// Focus scope. Schema 1 is always [`BindingScope::AppLocal`].
    pub scope: BindingScope,
}

impl AnnotationBinding {
    /// The key label shown in the UI, or `button only`.
    #[must_use]
    pub fn key_label(&self) -> String {
        self.key
            .map_or_else(|| "button only".to_owned(), AnnotationKey::label)
    }

    /// Visible button text including the binding.
    #[must_use]
    pub fn button_text(&self) -> String {
        format!("{} [{}]", self.label, self.key_label())
    }

    /// Non-empty accessible name for the equivalent focusable button.
    #[must_use]
    pub fn accessible_name(&self) -> String {
        format!("{}, {}", self.label, self.key_label())
    }

    /// Focus-scope text shown beside the action.
    #[must_use]
    pub const fn scope_text(&self) -> &'static str {
        self.scope.description()
    }

    /// Builds the pure button model consumed by the egui view.
    #[must_use]
    pub fn button_model(&self) -> AnnotationButtonModel {
        AnnotationButtonModel {
            action_id: self.id.clone(),
            accessible_name: self.accessible_name(),
            visible_text: self.button_text(),
            key: self.key,
            scope: self.scope,
            scope_text: self.scope_text(),
            annotations_only: ANNOTATIONS_ONLY_NOTICE,
        }
    }

    /// True when `target` is the observation role and selector this action
    /// annotates.
    #[must_use]
    pub fn accepts(&self, target: &AnnotationTarget) -> bool {
        match (self.kind, target) {
            (AnnotationActionKind::Marker, AnnotationTarget::Marker { selector, .. }) => {
                self.selector == *selector
            }
            (AnnotationActionKind::ProbeSnapshot, AnnotationTarget::ProbeSnapshot(reference)) => {
                self.selector == reference.selector
            }
            _ => false,
        }
    }
}

/// Pure model for one keyboard-focusable annotation button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationButtonModel {
    /// Stable action id passed back through [`AnnotationInvocation::Button`].
    pub action_id: String,
    /// AccessKit/UIA name. Always non-empty.
    pub accessible_name: String,
    /// Visible button text.
    pub visible_text: String,
    /// Bound app-local key, if any.
    pub key: Option<AnnotationKey>,
    /// Focus scope of the equivalent key.
    pub scope: BindingScope,
    /// Focus-scope text shown with the button.
    pub scope_text: &'static str,
    /// The annotations-only notice shown with the button.
    pub annotations_only: &'static str,
}

/// The derived annotation actions for one checklist definition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnnotationBindings {
    actions: Vec<AnnotationBinding>,
}

impl AnnotationBindings {
    /// Derives Marker and `Probe_Snapshot` actions from checklist selectors.
    ///
    /// A declared `annotation` on a selector is authoritative. A `marker`
    /// selector without one still gets the F8 default, and the primary
    /// `Probe_Snapshot` gets F6 unless it declares another key (for example
    /// the `item_names` F7 selector). Non-primary declared snapshot actions
    /// without a key remain available as buttons.
    #[must_use]
    pub fn from_definition(definition: &ChecklistDefinition) -> Self {
        let primary = primary_snapshot_selector(definition);
        let mut ordered = definition
            .selectors
            .iter()
            .map(|(id, selector)| {
                let priority = selector_priority(id, selector, primary.as_deref());
                (priority, id, selector)
            })
            .collect::<Vec<_>>();
        ordered.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(right.1)));

        let mut used_keys = BTreeSet::new();
        let mut actions = Vec::new();
        for (_, id, selector) in ordered {
            let declared = selector.annotation.as_ref();
            let kind = match declared {
                Some(declaration) => Some(declaration.action),
                None if selector.kind == "marker" => Some(AnnotationActionKind::Marker),
                None if primary.as_deref() == Some(id.as_str()) => {
                    Some(AnnotationActionKind::ProbeSnapshot)
                }
                None => None,
            };
            let Some(kind) = kind else {
                continue;
            };

            let is_primary = kind == AnnotationActionKind::ProbeSnapshot
                && primary.as_deref() == Some(id.as_str());
            let mut key = declared.and_then(|declaration| declaration.binding);
            if key.is_none() {
                key = match kind {
                    AnnotationActionKind::Marker => Some(AnnotationKey::F8),
                    AnnotationActionKind::ProbeSnapshot if is_primary => Some(AnnotationKey::F6),
                    AnnotationActionKind::ProbeSnapshot => None,
                };
            }
            // A definition may not bind two actions to the same key. The
            // first action in priority order keeps it; the other remains a
            // button so no action disappears.
            if let Some(candidate) = key
                && !used_keys.insert(candidate)
            {
                key = None;
            }

            let label = declared
                .and_then(|declaration| declaration.label.clone())
                .filter(|label| !label.trim().is_empty())
                .unwrap_or_else(|| default_label(kind, selector));
            let probe = selector
                .probe
                .clone()
                .or_else(|| (definition.probes.len() == 1).then(|| definition.probes[0].clone()));
            actions.push(AnnotationBinding {
                id: id.clone(),
                selector: id.clone(),
                kind,
                probe,
                label,
                key,
                primary: is_primary,
                scope: BindingScope::AppLocal,
            });
        }

        Self { actions }
    }

    /// All actions, in display order.
    #[must_use]
    pub fn actions(&self) -> &[AnnotationBinding] {
        &self.actions
    }

    /// All actions, consuming the collection.
    #[must_use]
    pub fn into_actions(self) -> Vec<AnnotationBinding> {
        self.actions
    }

    /// Looks up an action by its stable id.
    #[must_use]
    pub fn action(&self, id: &str) -> Option<&AnnotationBinding> {
        self.actions.iter().find(|action| action.id == id)
    }

    /// Looks up the action bound to `key`.
    #[must_use]
    pub fn action_for_key(&self, key: AnnotationKey) -> Option<&AnnotationBinding> {
        self.actions.iter().find(|action| action.key == Some(key))
    }

    /// Actions that have an app-local key.
    pub fn keyed(&self) -> impl Iterator<Item = &AnnotationBinding> {
        self.actions.iter().filter(|action| action.key.is_some())
    }

    /// True when the definition exposes no annotation action.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    /// Number of exposed actions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.actions.len()
    }
}

impl From<&ChecklistDefinition> for AnnotationBindings {
    fn from(definition: &ChecklistDefinition) -> Self {
        Self::from_definition(definition)
    }
}

fn selector_priority<'a>(id: &'a str, selector: &Selector, primary: Option<&str>) -> (u8, &'a str) {
    let priority = if selector.kind == "marker"
        || selector
            .annotation
            .as_ref()
            .is_some_and(|declaration| declaration.action == AnnotationActionKind::Marker)
    {
        0
    } else if primary == Some(id) {
        1
    } else {
        2
    };
    (priority, id)
}

fn primary_snapshot_selector(definition: &ChecklistDefinition) -> Option<String> {
    for (id, selector) in &definition.selectors {
        if selector.annotation.as_ref().is_some_and(|declaration| {
            declaration.action == AnnotationActionKind::ProbeSnapshot && declaration.primary
        }) {
            return Some(id.clone());
        }
    }

    // A definition that has not declared its primary explicitly uses its
    // first required observation of an observation record. This is selector
    // data, not a Probe-specific branch.
    for step in &definition.steps {
        for observation in &step.observations {
            if observation.min_count > 0
                && definition
                    .selectors
                    .get(&observation.selector)
                    .is_some_and(|selector| selector.kind == "observation")
            {
                return Some(observation.selector.clone());
            }
        }
    }
    for step in &definition.steps {
        for observation in &step.observations {
            if definition
                .selectors
                .get(&observation.selector)
                .is_some_and(|selector| selector.kind == "observation")
            {
                return Some(observation.selector.clone());
            }
        }
    }
    None
}

fn default_label(kind: AnnotationActionKind, selector: &Selector) -> String {
    match kind {
        AnnotationActionKind::Marker => {
            format!("Annotate latest Marker ({})", selector.label)
        }
        AnnotationActionKind::ProbeSnapshot => {
            format!("Annotate latest Probe_Snapshot ({})", selector.label)
        }
    }
}

/// The checklist step an annotation will be attached to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnotationStep {
    /// Stable step id.
    pub id: String,
    /// Human-readable step title.
    pub title: String,
}

impl From<&ChecklistStep> for AnnotationStep {
    fn from(step: &ChecklistStep) -> Self {
        Self {
            id: step.id.clone(),
            title: step.title.clone(),
        }
    }
}

/// An observation that can be annotated.
#[derive(Debug, Clone, PartialEq)]
pub enum AnnotationTarget {
    /// A game-produced Marker record.
    Marker {
        /// Marker selector id.
        selector: String,
        /// Stable Marker reference.
        reference: MarkerReference,
    },
    /// A game-produced `Probe_Snapshot` record or group.
    ProbeSnapshot(ObservationReference),
}

impl AnnotationTarget {
    /// Creates a Marker target.
    #[must_use]
    pub fn marker(selector: impl Into<String>, reference: MarkerReference) -> Self {
        Self::Marker {
            selector: selector.into(),
            reference,
        }
    }

    /// Creates a `Probe_Snapshot` target.
    #[must_use]
    pub const fn probe_snapshot(reference: ObservationReference) -> Self {
        Self::ProbeSnapshot(reference)
    }

    /// The selector whose observation is targeted.
    #[must_use]
    pub fn selector(&self) -> &str {
        match self {
            Self::Marker { selector, .. } => selector,
            Self::ProbeSnapshot(reference) => &reference.selector,
        }
    }

    /// The action role of this target.
    #[must_use]
    pub const fn kind(&self) -> AnnotationActionKind {
        match self {
            Self::Marker { .. } => AnnotationActionKind::Marker,
            Self::ProbeSnapshot(_) => AnnotationActionKind::ProbeSnapshot,
        }
    }

    /// Stable Marker reference, when this is a Marker target.
    #[must_use]
    pub const fn marker_reference(&self) -> Option<&MarkerReference> {
        match self {
            Self::Marker { reference, .. } => Some(reference),
            Self::ProbeSnapshot(_) => None,
        }
    }

    /// Complete observation reference, when this is a `Probe_Snapshot`.
    #[must_use]
    pub const fn observation_reference(&self) -> Option<&ObservationReference> {
        match self {
            Self::Marker { .. } => None,
            Self::ProbeSnapshot(reference) => Some(reference),
        }
    }

    /// Compact reference text for the confirmation view.
    #[must_use]
    pub fn reference_text(&self) -> String {
        match self {
            Self::Marker { reference, .. } => format!(
                "Marker #{} (seq {}, line {})",
                reference.number, reference.seq, reference.line
            ),
            Self::ProbeSnapshot(reference) => {
                let sequences = reference
                    .records
                    .iter()
                    .map(|record| record.seq.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let ids = reference
                    .records
                    .iter()
                    .filter_map(|record| record.id.as_ref())
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                let id_text = if ids.is_empty() {
                    String::new()
                } else {
                    format!(", id {ids}")
                };
                format!(
                    "{} selector `{}` ({}) seq [{}]{}",
                    reference.kind, reference.selector, reference.probe, sequences, id_text
                )
            }
        }
    }
}

/// Focus/modal/text state supplied by the UI for one invocation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GateContext {
    /// True only while the Companion window has keyboard focus.
    pub companion_focused: bool,
    /// True while a modal annotation/confirmation dialog is open.
    pub modal_open: bool,
    /// True while a text field owns keyboard input.
    pub text_input_active: bool,
    /// Current checklist step, when a run is active.
    pub current_step: Option<AnnotationStep>,
}

impl GateContext {
    /// Creates a focused, non-modal context for a step.
    #[must_use]
    pub fn focused(step: AnnotationStep) -> Self {
        Self {
            companion_focused: true,
            modal_open: false,
            text_input_active: false,
            current_step: Some(step),
        }
    }
}

/// A key press or equivalent button activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotationInvocation {
    /// An app-local key press.
    Key(AnnotationKey),
    /// The equivalent focusable button, identified by action id.
    Button(String),
}

impl From<AnnotationKey> for AnnotationInvocation {
    fn from(key: AnnotationKey) -> Self {
        Self::Key(key)
    }
}

impl From<&str> for AnnotationInvocation {
    fn from(action_id: &str) -> Self {
        Self::Button(action_id.to_owned())
    }
}

/// Why the gate ignored an invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotationIgnoreReason {
    /// Another window, such as NMS, has keyboard focus.
    NotFocused,
    /// A modal dialog owns the Companion keyboard.
    ModalOpen,
    /// A text field owns the key event.
    TextInputActive,
    /// No checklist run/step is active.
    NoActiveStep,
    /// No action declares this key.
    UnknownKey(AnnotationKey),
    /// No action has this stable id.
    UnknownAction(String),
    /// The refreshed target does not belong to the requested action.
    TargetActionMismatch {
        /// Requested action id.
        action: String,
        /// Selector carried by the target.
        target_selector: String,
    },
}

impl AnnotationIgnoreReason {
    /// Short text for diagnostics.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::NotFocused => "the Companion is not focused",
            Self::ModalOpen => "a modal dialog is open",
            Self::TextInputActive => "a text field owns the keyboard",
            Self::NoActiveStep => NO_ACTIVE_STEP_MESSAGE,
            Self::UnknownKey(_) => "no action is bound to this key",
            Self::UnknownAction(_) => "no annotation action has this id",
            Self::TargetActionMismatch { .. } => {
                "the refreshed observation belongs to another action"
            }
        }
    }
}

impl fmt::Display for AnnotationIgnoreReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A proposed annotation shown for confirmation.
#[derive(Debug, Clone, PartialEq)]
pub struct AnnotationProposal {
    /// The action the user invoked.
    pub action: AnnotationBinding,
    /// The refreshed target that would be annotated.
    pub target: AnnotationTarget,
    /// The current checklist step.
    pub step: AnnotationStep,
    /// Editable label text retained for confirmation.
    pub proposed_label: String,
}

impl AnnotationProposal {
    /// Reference text for the confirmation view.
    #[must_use]
    pub fn reference_text(&self) -> String {
        self.target.reference_text()
    }
}

/// An annotation the user explicitly confirmed.
///
/// The app persists this through the `Run_Record` API; this module performs no
/// write and never modifies the `Session_Log`.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfirmedAnnotation {
    /// Confirmed action.
    pub action: AnnotationBinding,
    /// Confirmed target.
    pub target: AnnotationTarget,
    /// Confirmed checklist step.
    pub step: AnnotationStep,
    /// Confirmed label.
    pub label: String,
}

/// Why a confirmation was rejected.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum ConfirmationRejection {
    /// The action is no longer part of the gate.
    ActionUnavailable,
    /// The confirmation does not match the refreshed target.
    TargetMismatch {
        /// Target that requires confirmation.
        required: AnnotationTarget,
        /// Target supplied by the caller.
        confirmed: AnnotationTarget,
    },
}

/// The pure decision produced by the annotation gate.
#[derive(Debug, Clone, PartialEq)]
pub enum AnnotationDecision {
    /// No action. Unfocused, modal, text-input, unknown-key, and unknown-action
    /// invocations all land here.
    Ignored(AnnotationIgnoreReason),
    /// The app must synchronously refresh the `Session_Log` view, then call
    /// [`AnnotationGate::refreshed`].
    RefreshRequired {
        /// Action awaiting a refreshed target.
        action: AnnotationBinding,
    },
    /// Refresh produced the same target; show target/step and require a
    /// confirmation.
    ConfirmTarget {
        /// Proposed annotation.
        proposal: AnnotationProposal,
    },
    /// Refresh changed the target. Show both references and require a fresh
    /// confirmation of the new target.
    ReconfirmTarget {
        /// Target visible before the invocation, or `None` for
        /// `none observed`.
        previous: Option<AnnotationTarget>,
        /// New proposal that must be confirmed.
        proposal: AnnotationProposal,
    },
    /// Refresh found no eligible game-produced observation. No substitute is
    /// created.
    NoObservation {
        /// Invoked action.
        action: AnnotationBinding,
        /// UI message.
        message: String,
    },
    /// The user explicitly confirmed the refreshed target and current step.
    Save {
        /// Confirmed annotation to persist.
        annotation: ConfirmedAnnotation,
    },
    /// A stale or mismatched confirmation was rejected; nothing is saved.
    ConfirmationRejected {
        /// Proposal that was not confirmed.
        proposal: AnnotationProposal,
        /// Rejection reason.
        reason: ConfirmationRejection,
    },
}

impl AnnotationDecision {
    /// The proposal awaiting confirmation, when there is one.
    #[must_use]
    pub const fn proposal(&self) -> Option<&AnnotationProposal> {
        match self {
            Self::ConfirmTarget { proposal } | Self::ReconfirmTarget { proposal, .. } => {
                Some(proposal)
            }
            _ => None,
        }
    }

    /// True when this decision requires an explicit user confirmation.
    #[must_use]
    pub const fn requires_confirmation(&self) -> bool {
        matches!(
            self,
            Self::ConfirmTarget { .. } | Self::ReconfirmTarget { .. }
        )
    }

    /// True only when the gate produced a saveable, confirmed annotation.
    #[must_use]
    pub const fn is_save(&self) -> bool {
        matches!(self, Self::Save { .. })
    }
}

/// Pure annotation gate over focus, modal, key, refresh, target, and confirm
/// state.
#[derive(Debug, Clone, Default)]
pub struct AnnotationGate {
    bindings: AnnotationBindings,
}

impl AnnotationGate {
    /// Creates a gate over derived bindings.
    #[must_use]
    pub fn new(bindings: impl Into<AnnotationBindings>) -> Self {
        Self {
            bindings: bindings.into(),
        }
    }

    /// Creates a gate directly from a checklist definition.
    #[must_use]
    pub fn from_definition(definition: &ChecklistDefinition) -> Self {
        Self::new(AnnotationBindings::from_definition(definition))
    }

    /// The bindings this gate exposes.
    #[must_use]
    pub const fn bindings(&self) -> &AnnotationBindings {
        &self.bindings
    }

    /// The scope shared by schema-1 bindings.
    #[must_use]
    pub const fn scope(&self) -> BindingScope {
        BindingScope::AppLocal
    }

    /// Starts an annotation invocation.
    ///
    /// This never saves. A valid focused, non-modal invocation returns
    /// [`AnnotationDecision::RefreshRequired`]; the app must poll the tail and
    /// call [`Self::refreshed`] before any confirmation can be shown.
    #[must_use]
    pub fn invoke(
        &self,
        context: GateContext,
        invocation: AnnotationInvocation,
    ) -> AnnotationDecision {
        if !context.companion_focused {
            return AnnotationDecision::Ignored(AnnotationIgnoreReason::NotFocused);
        }
        if context.modal_open {
            return AnnotationDecision::Ignored(AnnotationIgnoreReason::ModalOpen);
        }
        if context.text_input_active {
            return AnnotationDecision::Ignored(AnnotationIgnoreReason::TextInputActive);
        }
        let Some(step) = context.current_step else {
            return AnnotationDecision::Ignored(AnnotationIgnoreReason::NoActiveStep);
        };

        let action = match invocation {
            AnnotationInvocation::Key(key) => {
                let Some(action) = self.bindings.action_for_key(key) else {
                    return AnnotationDecision::Ignored(AnnotationIgnoreReason::UnknownKey(key));
                };
                action
            }
            AnnotationInvocation::Button(id) => {
                let Some(action) = self.bindings.action(&id) else {
                    return AnnotationDecision::Ignored(AnnotationIgnoreReason::UnknownAction(id));
                };
                action
            }
        };

        debug_assert_eq!(action.scope, self.scope());
        let _ = step;
        AnnotationDecision::RefreshRequired {
            action: action.clone(),
        }
    }

    /// Completes the refresh step and returns the confirmation decision.
    ///
    /// `displayed` is the target visible before the hotkey/button was used;
    /// `refreshed` is the latest target after the synchronous tail poll.
    #[must_use]
    pub fn refreshed(
        &self,
        action: &AnnotationBinding,
        step: &AnnotationStep,
        displayed: Option<&AnnotationTarget>,
        refreshed: Option<&AnnotationTarget>,
    ) -> AnnotationDecision {
        if self.bindings.action(&action.id) != Some(action) {
            return AnnotationDecision::Ignored(AnnotationIgnoreReason::UnknownAction(
                action.id.clone(),
            ));
        }
        let Some(target) = refreshed else {
            return AnnotationDecision::NoObservation {
                action: action.clone(),
                message: NO_OBSERVATION_MESSAGE.to_owned(),
            };
        };
        if !action.accepts(target) {
            return AnnotationDecision::Ignored(AnnotationIgnoreReason::TargetActionMismatch {
                action: action.id.clone(),
                target_selector: target.selector().to_owned(),
            });
        }

        let proposal = AnnotationProposal {
            action: action.clone(),
            target: target.clone(),
            step: step.clone(),
            proposed_label: action.label.clone(),
        };
        if requires_fresh_confirmation(displayed, Some(target)) {
            AnnotationDecision::ReconfirmTarget {
                previous: displayed.cloned(),
                proposal,
            }
        } else {
            AnnotationDecision::ConfirmTarget { proposal }
        }
    }

    /// Confirms a proposal, returning a saveable annotation only when the
    /// confirmed target is exactly the refreshed target.
    #[must_use]
    pub fn confirm(
        &self,
        proposal: &AnnotationProposal,
        confirmed_target: &AnnotationTarget,
    ) -> AnnotationDecision {
        if self.bindings.action(&proposal.action.id) != Some(&proposal.action) {
            return AnnotationDecision::ConfirmationRejected {
                proposal: proposal.clone(),
                reason: ConfirmationRejection::ActionUnavailable,
            };
        }
        if !proposal.action.accepts(confirmed_target) || &proposal.target != confirmed_target {
            return AnnotationDecision::ConfirmationRejected {
                proposal: proposal.clone(),
                reason: ConfirmationRejection::TargetMismatch {
                    required: proposal.target.clone(),
                    confirmed: confirmed_target.clone(),
                },
            };
        }

        AnnotationDecision::Save {
            annotation: ConfirmedAnnotation {
                action: proposal.action.clone(),
                target: proposal.target.clone(),
                step: proposal.step.clone(),
                label: proposal.proposed_label.clone(),
            },
        }
    }
}

/// Returns whether the refreshed target differs from the target that was
/// visible before the invocation, including a transition to/from
/// `none observed`.
#[must_use]
pub fn requires_fresh_confirmation(
    displayed: Option<&AnnotationTarget>,
    refreshed: Option<&AnnotationTarget>,
) -> bool {
    displayed != refreshed
}

/// Resolves the current latest target for an action from existing records.
///
/// No Marker or `Probe_Snapshot` number is invented: an empty result means
/// `none observed`.
#[must_use]
pub fn resolve_annotation_target(
    definition: &ChecklistDefinition,
    records: &[Record],
    session_id: &str,
    binding: &AnnotationBinding,
) -> Option<AnnotationTarget> {
    let selector = definition.selectors.get(&binding.selector)?;
    match binding.kind {
        AnnotationActionKind::Marker if selector.kind == "marker" => {
            let probe = binding.probe.as_deref().or(selector.probe.as_deref());
            companion_selector::latest_marker(records, probe).map(|marker| {
                AnnotationTarget::Marker {
                    selector: binding.selector.clone(),
                    reference: marker.reference(),
                }
            })
        }
        AnnotationActionKind::ProbeSnapshot if selector.kind == "observation" => {
            companion_selector::latest_reference(records, session_id, &binding.selector, selector)
                .map(AnnotationTarget::ProbeSnapshot)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::companion_checklist::parse_definition;
    use crate::session_log::{MarkerData, RecordBody};
    use serde_json::json;

    const DEFINITION: &str = r#"
schema = 1
name = "annotation_fixture"
version = 1
title = "Annotation fixture"
probes = ["annotation_fixture"]
source = "docs/testing/probe-sessions.md#fixture"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.marker.annotation]
action = "marker"

[selectors.snapshot]
label = "F6 snapshot"
kind = "observation"
id_pointer = "/data/snapshot"

[selectors.snapshot.annotation]
action = "probe-snapshot"
primary = true

[[selectors.snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[[steps]]
id = "capture"
order = 10
phase = "procedure"
title = "Capture snapshot"
instruction = "Press F8 then F6 in game, then annotate here."
next_action = "Annotate the snapshot."
source = "docs/testing/probe-sessions.md#fixture"
"#;

    const F7_DEFINITION: &str = r#"
schema = 1
name = "f7_fixture"
version = 1
title = "F7 fixture"
probes = ["f7_fixture"]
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
        parse_definition("fixture.toml", DEFINITION).expect("valid annotation fixture")
    }

    fn step() -> AnnotationStep {
        AnnotationStep {
            id: "capture".to_owned(),
            title: "Capture snapshot".to_owned(),
        }
    }

    fn marker_target(selector: &str, number: u64) -> AnnotationTarget {
        AnnotationTarget::marker(
            selector,
            MarkerReference::new(
                number,
                usize::try_from(number).expect("small marker"),
                number,
            ),
        )
    }

    fn snapshot_target(selector: &str, seq: u64) -> AnnotationTarget {
        let mut context = std::collections::BTreeMap::new();
        context.insert("/data/snapshot".to_owned(), json!(1));
        AnnotationTarget::probe_snapshot(ObservationReference {
            session_id: "session-1".to_owned(),
            selector: selector.to_owned(),
            probe: "annotation_fixture".to_owned(),
            kind: "observation".to_owned(),
            records: vec![crate::companion_selector::ObservationRecord {
                seq,
                line: usize::try_from(seq).expect("small sequence") + 1,
                t: "2026-12-06T15:00:00Z".to_owned(),
                id: Some(json!(1)),
                context,
            }],
            marker: Some(MarkerReference::new(1, 2, 1)),
            layout_unverified: false,
        })
    }

    fn marker_record(seq: u64, number: u64) -> Record {
        Record {
            seq,
            t: "2026-12-06T15:00:00Z".to_owned(),
            probe: "annotation_fixture".to_owned(),
            body: RecordBody::Marker {
                data: MarkerData { number },
            },
        }
    }

    #[test]
    fn bindings_default_to_f8_marker_and_f6_primary_snapshot() {
        let bindings = AnnotationBindings::from_definition(&definition());
        let marker = bindings.action("marker").expect("marker action");
        assert_eq!(marker.kind, AnnotationActionKind::Marker);
        assert_eq!(marker.key, Some(AnnotationKey::F8));
        assert_eq!(marker.scope, BindingScope::AppLocal);

        let snapshot = bindings.action("snapshot").expect("snapshot action");
        assert_eq!(snapshot.kind, AnnotationActionKind::ProbeSnapshot);
        assert_eq!(snapshot.key, Some(AnnotationKey::F6));
        assert!(snapshot.primary);
        assert!(bindings.action_for_key(AnnotationKey::F8).is_some());
        assert!(bindings.action_for_key(AnnotationKey::F6).is_some());
        assert!(bindings.action_for_key(AnnotationKey::F7).is_none());
    }

    #[test]
    fn declared_f7_replaces_the_primary_f6_default() {
        let definition =
            parse_definition("f7.toml", F7_DEFINITION).expect("valid F7 annotation fixture");
        let bindings = AnnotationBindings::from_definition(&definition);
        let snapshot = bindings.action("f7_snapshot").expect("F7 action");
        assert_eq!(snapshot.key, Some(AnnotationKey::F7));
        assert!(snapshot.primary);
        assert!(bindings.action_for_key(AnnotationKey::F6).is_none());
        assert_eq!(
            bindings
                .action_for_key(AnnotationKey::F7)
                .map(|action| action.id.as_str()),
            Some("f7_snapshot")
        );
    }

    #[test]
    fn every_action_has_an_accessible_button_model() {
        let bindings = AnnotationBindings::from_definition(&definition());
        for action in bindings.actions() {
            let button = action.button_model();
            assert_ne!(button.accessible_name.trim(), "");
            assert!(button.accessible_name.contains(&action.label));
            assert!(button.visible_text.contains(&action.label));
            assert!(button.scope_text.contains("App-local"));
            assert_eq!(
                button.annotations_only,
                "Annotations only; no input is sent to NMS."
            );
        }
        assert_eq!(bindings.len(), 2);
    }

    #[test]
    fn binding_scope_requires_focus_and_no_modal() {
        let scope = BindingScope::AppLocal;
        assert!(scope.is_active(true, false));
        assert!(!scope.is_active(false, false));
        assert!(!scope.is_active(true, true));
    }

    #[test]
    fn unfocused_and_modal_invocations_are_ignored() {
        let gate = AnnotationGate::from_definition(&definition());
        let mut context = GateContext::focused(step());
        context.companion_focused = false;
        assert_eq!(
            gate.invoke(context, AnnotationKey::F8.into()),
            AnnotationDecision::Ignored(AnnotationIgnoreReason::NotFocused)
        );

        let mut context = GateContext::focused(step());
        context.modal_open = true;
        assert_eq!(
            gate.invoke(context, AnnotationKey::F8.into()),
            AnnotationDecision::Ignored(AnnotationIgnoreReason::ModalOpen)
        );

        let mut context = GateContext::focused(step());
        context.text_input_active = true;
        assert_eq!(
            gate.invoke(context, AnnotationKey::F8.into()),
            AnnotationDecision::Ignored(AnnotationIgnoreReason::TextInputActive)
        );
    }

    #[test]
    fn invocation_requires_refresh_before_confirmation() {
        let gate = AnnotationGate::from_definition(&definition());
        let decision = gate.invoke(GateContext::focused(step()), AnnotationKey::F6.into());
        let AnnotationDecision::RefreshRequired { action } = decision else {
            panic!("expected refresh, got {decision:?}");
        };
        assert_eq!(action.selector, "snapshot");

        let displayed = snapshot_target("snapshot", 2);
        let decision = gate.refreshed(&action, &step(), Some(&displayed), Some(&displayed));
        let AnnotationDecision::ConfirmTarget { proposal } = decision else {
            panic!("expected confirmation, got {decision:?}");
        };
        assert_eq!(proposal.target, displayed);
        assert_eq!(proposal.step.id, "capture");
    }

    #[test]
    fn no_observation_never_creates_a_substitute() {
        let gate = AnnotationGate::from_definition(&definition());
        let action = gate
            .bindings()
            .action("snapshot")
            .expect("snapshot action")
            .clone();
        let decision = gate.refreshed(&action, &step(), None, None);
        let AnnotationDecision::NoObservation { message, .. } = decision else {
            panic!("expected no observation, got {decision:?}");
        };
        assert_eq!(message, NO_OBSERVATION_MESSAGE);
    }

    #[test]
    fn changed_target_requires_fresh_confirmation() {
        let gate = AnnotationGate::from_definition(&definition());
        let action = gate
            .bindings()
            .action("snapshot")
            .expect("snapshot action")
            .clone();
        let before = snapshot_target("snapshot", 2);
        let after = snapshot_target("snapshot", 3);
        assert!(requires_fresh_confirmation(Some(&before), Some(&after)));

        let decision = gate.refreshed(&action, &step(), Some(&before), Some(&after));
        let AnnotationDecision::ReconfirmTarget { previous, proposal } = decision else {
            panic!("expected changed-target confirmation, got {decision:?}");
        };
        assert_eq!(previous, Some(before.clone()));
        assert_eq!(proposal.target, after);

        let rejection = gate.confirm(&proposal, &before);
        assert!(matches!(
            rejection,
            AnnotationDecision::ConfirmationRejected {
                reason: ConfirmationRejection::TargetMismatch { .. },
                ..
            }
        ));

        let save = gate.confirm(&proposal, &after);
        let AnnotationDecision::Save { annotation } = save else {
            panic!("expected save, got {save:?}");
        };
        assert_eq!(annotation.target, after);
        assert_eq!(annotation.step.id, "capture");
    }

    #[test]
    fn unchanged_target_saves_only_after_confirmation() {
        let gate = AnnotationGate::from_definition(&definition());
        let action = gate
            .bindings()
            .action("marker")
            .expect("marker action")
            .clone();
        let target = marker_target("marker", 4);
        assert!(!requires_fresh_confirmation(Some(&target), Some(&target)));
        let decision = gate.refreshed(&action, &step(), Some(&target), Some(&target));
        let AnnotationDecision::ConfirmTarget { proposal } = &decision else {
            panic!("expected confirmation, got {decision:?}");
        };
        assert!(!decision.is_save());
        let save = gate.confirm(proposal, &target);
        assert!(save.is_save());
    }

    #[test]
    fn button_invocation_uses_the_same_gate() {
        let gate = AnnotationGate::from_definition(&definition());
        let decision = gate.invoke(
            GateContext::focused(step()),
            AnnotationInvocation::from("marker"),
        );
        assert!(matches!(
            decision,
            AnnotationDecision::RefreshRequired { .. }
        ));
    }

    #[test]
    fn resolver_uses_only_existing_records() {
        let definition = definition();
        let bindings = AnnotationBindings::from_definition(&definition);
        let marker = bindings.action("marker").expect("marker action");
        let snapshot = bindings.action("snapshot").expect("snapshot action");
        let records = vec![marker_record(1, 1), marker_record(2, 2)];

        assert!(resolve_annotation_target(&definition, &[], "session-1", marker).is_none());
        let resolved = resolve_annotation_target(&definition, &records, "session-1", marker)
            .expect("marker target");
        assert_eq!(resolved.marker_reference().map(|r| r.number), Some(2));
        assert!(resolve_annotation_target(&definition, &records, "session-1", snapshot).is_none());
    }

    #[test]
    fn annotation_declaration_round_trips_through_toml() {
        let definition =
            parse_definition("f7.toml", F7_DEFINITION).expect("valid F7 annotation fixture");
        let text = crate::companion_checklist::to_toml_definition(&definition)
            .expect("serialize annotation declaration");
        let reparsed =
            parse_definition("f7.toml", text.as_bytes()).expect("reparse annotation declaration");
        assert_eq!(reparsed, definition);
    }

    #[test]
    fn annotation_key_parses_function_keys() {
        assert_eq!(AnnotationKey::parse("F6"), Some(AnnotationKey::F6));
        assert_eq!(AnnotationKey::parse("F7"), Some(AnnotationKey::F7));
        assert_eq!(
            AnnotationKey::parse("F24").map(AnnotationKey::number),
            Some(24)
        );
        assert_eq!(AnnotationKey::parse("F25"), None);
        assert_eq!(AnnotationKey::parse("F0"), None);
        assert_eq!(AnnotationKey::parse("A"), None);
        assert_eq!(AnnotationKey::parse("f6"), None);
        assert_eq!(AnnotationKey::F6.label(), "F6");
        assert_eq!(AnnotationKey::F6.to_string(), "F6");
    }
}
