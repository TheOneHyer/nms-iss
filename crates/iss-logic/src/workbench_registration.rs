//! `Auto_Registration` classification and the registration ledger.
//!
//! A `Registrable` is an observation the game already wrote to the
//! `Session_Log`. This module decides whether a live read has exactly one
//! plausible registration target, and it maintains the durable association of
//! one `Observation_Reference` with at most one checklist step.
//!
//! The classifier is pure and takes its inputs by reference. It never creates,
//! numbers, reserves, or modifies a Marker or `Probe_Snapshot`; it only returns
//! a decision about an observation supplied by the caller. It never navigates
//! steps, changes a step status, fills a user field, or selects a
//! `Cross_Check` outcome.
//!
//! The [`RegistrationLedger`] keeps one current [`Registration`] per
//! observation, the superseded registrations, and the `Pending_Observations`.
//! Undo and reassign append revisions. Moving a Marker registration returns
//! every `Grouped_Snapshot` that was registered through that Marker to the
//! pending set.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::companion_checklist::{
    ChecklistDefinition, ChecklistStep, ObservationSpec, SelectorGroup,
};
pub use crate::companion_run::{
    MarkerReference, ObservationReference, PendingObservation, RegistrationProvenance,
};

/// Why a registrable observation was left pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PendingReason {
    /// The observation was read during catch-up, not live.
    ObservedBeforeAttach,
    /// No current step was supplied.
    NoCurrentStep,
    /// The current step is read-only.
    CurrentStepReadOnly,
    /// The current step is already complete.
    CurrentStepComplete,
    /// The observation has no resolved record.
    EmptyObservation,
    /// The observation names a selector the definition does not declare.
    UnknownSelector,
    /// This observation already has a current registration.
    AlreadyRegistered,
    /// The current step declares no required Marker.
    NoRequiredMarkers,
    /// The current step's required Marker slots are full.
    MarkerSlotsFull,
    /// The current step declares no observation for this selector.
    ObservationNotDeclared,
    /// The current step declares more than one observation for this selector.
    MultipleObservationTargets,
    /// The resolved observation does not match the declared expected id.
    ExpectedIdMismatch,
    /// The current step's observation slots are full.
    ObservationSlotsFull,
    /// A grouped snapshot's interval or group is not complete yet.
    GroupedSnapshotIncomplete,
    /// A grouped snapshot has no opening Marker context.
    MissingOpeningMarker,
    /// The opening Marker has no current registration.
    OpeningMarkerNotRegistered,
    /// The opening Marker is registered to more than one step.
    OpeningMarkerMultipleSteps,
    /// The Marker's step does not declare the grouped snapshot's selector.
    GroupedSelectorNotDeclared,
    /// The Marker's step has no free slot for the grouped snapshot.
    GroupedSlotsFull,
    /// The user undid the registration.
    RegistrationUndone,
    /// The opening Marker registration moved.
    OpeningMarkerMoved,
}

impl PendingReason {
    /// Stable machine-readable reason text stored in `Pending_Observations`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ObservedBeforeAttach => "observed-before-attach",
            Self::NoCurrentStep => "no-current-step",
            Self::CurrentStepReadOnly => "current-step-read-only",
            Self::CurrentStepComplete => "current-step-complete",
            Self::EmptyObservation => "empty-observation",
            Self::UnknownSelector => "unknown-selector",
            Self::AlreadyRegistered => "already-registered",
            Self::NoRequiredMarkers => "no-required-markers",
            Self::MarkerSlotsFull => "marker-slots-full",
            Self::ObservationNotDeclared => "observation-not-declared",
            Self::MultipleObservationTargets => "multiple-observation-targets",
            Self::ExpectedIdMismatch => "expected-id-mismatch",
            Self::ObservationSlotsFull => "observation-slots-full",
            Self::GroupedSnapshotIncomplete => "grouped-snapshot-incomplete",
            Self::MissingOpeningMarker => "missing-opening-marker",
            Self::OpeningMarkerNotRegistered => "opening-marker-not-registered",
            Self::OpeningMarkerMultipleSteps => "opening-marker-multiple-steps",
            Self::GroupedSelectorNotDeclared => "grouped-selector-not-declared",
            Self::GroupedSlotsFull => "grouped-slots-full",
            Self::RegistrationUndone => "registration-undone",
            Self::OpeningMarkerMoved => "opening-marker-moved",
        }
    }

    /// True when the observation was read during catch-up.
    #[must_use]
    pub const fn is_backlog(self) -> bool {
        matches!(self, Self::ObservedBeforeAttach)
    }
}

impl std::fmt::Display for PendingReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl PartialEq<&str> for PendingReason {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<PendingReason> for &str {
    fn eq(&self, other: &PendingReason) -> bool {
        *self == other.as_str()
    }
}

/// Where the record that produced a registrable observation was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecordSource {
    /// First read by a poll after the catch-up read completed.
    #[default]
    Live,
    /// Read during the catch-up read after attach, resume, or rescan.
    Backlog,
}

/// The `Auto_Registration` rule that produced a registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RegistrationRule {
    /// A Marker fills a required-marker slot on the current step.
    MarkerSlot,
    /// An ungrouped `Probe_Snapshot` fills its single declared observation.
    SnapshotSlot,
    /// A grouped snapshot follows its opening Marker's unique step.
    GroupedSnapshot,
}

impl RegistrationRule {
    /// Stable rule label stored with the registration.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MarkerSlot => "marker-slot",
            Self::SnapshotSlot => "snapshot-slot",
            Self::GroupedSnapshot => "grouped-snapshot",
        }
    }
}

impl std::fmt::Display for RegistrationRule {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl PartialEq<&str> for RegistrationRule {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<RegistrationRule> for &str {
    fn eq(&self, other: &RegistrationRule) -> bool {
        *self == other.as_str()
    }
}

/// The writable/complete state of the current step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepState {
    /// False when the `Run_Record` is read-only.
    pub writable: bool,
    /// True when the user has marked the step complete.
    pub complete: bool,
}

impl Default for StepState {
    fn default() -> Self {
        Self {
            writable: true,
            complete: false,
        }
    }
}

impl StepState {
    /// A writable, incomplete current step.
    #[must_use]
    pub const fn active() -> Self {
        Self {
            writable: true,
            complete: false,
        }
    }

    /// A current step whose `Run_Record` is read-only.
    #[must_use]
    pub const fn read_only() -> Self {
        Self {
            writable: false,
            complete: false,
        }
    }

    /// A current step the user has marked complete.
    #[must_use]
    pub const fn complete() -> Self {
        Self {
            writable: true,
            complete: true,
        }
    }
}

/// The checklist step that was current at read time, with its state.
#[derive(Debug, Clone, Copy)]
pub struct CurrentStep<'a> {
    /// The checklist definition of the current step.
    pub step: &'a ChecklistStep,
    /// Whether the step is writable and incomplete.
    pub state: StepState,
}

impl<'a> CurrentStep<'a> {
    /// A writable, incomplete current step.
    #[must_use]
    pub const fn new(step: &'a ChecklistStep) -> Self {
        Self {
            step,
            state: StepState::active(),
        }
    }

    /// A current step with explicit state.
    #[must_use]
    pub const fn with_state(step: &'a ChecklistStep, state: StepState) -> Self {
        Self { step, state }
    }
}

impl<'a> From<&'a ChecklistStep> for CurrentStep<'a> {
    fn from(step: &'a ChecklistStep) -> Self {
        Self::new(step)
    }
}

impl<'a> From<&'a ChecklistStep> for Option<CurrentStep<'a>> {
    fn from(step: &'a ChecklistStep) -> Self {
        Some(CurrentStep::new(step))
    }
}

/// A game-produced observation that may be registered.
///
/// The caller supplies the reference; this type has no constructor that
/// allocates a Marker number or a snapshot identity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "kebab-case")]
pub enum Registrable {
    /// A game-produced Marker record.
    Marker {
        /// The resolved Marker observation.
        reference: ObservationReference,
    },
    /// A game-produced `Probe_Snapshot`.
    ProbeSnapshot {
        /// The resolved snapshot observation.
        reference: ObservationReference,
        /// True when an ungrouped snapshot is resolved or a grouped
        /// snapshot's interval/group has closed.
        #[serde(default = "complete_default")]
        complete: bool,
    },
}

const fn complete_default() -> bool {
    true
}

impl Registrable {
    /// A resolved Marker observation.
    #[must_use]
    pub const fn marker(reference: ObservationReference) -> Self {
        Self::Marker { reference }
    }

    /// A resolved, ungrouped `Probe_Snapshot`.
    #[must_use]
    pub const fn probe_snapshot(reference: ObservationReference) -> Self {
        Self::ProbeSnapshot {
            reference,
            complete: true,
        }
    }

    /// A `Probe_Snapshot` with explicit grouped-snapshot completeness.
    #[must_use]
    pub const fn grouped_snapshot(reference: ObservationReference, complete: bool) -> Self {
        Self::ProbeSnapshot {
            reference,
            complete,
        }
    }

    /// Builds a registrable from a reference, treating a `marker` record kind
    /// as a Marker and every other kind as a resolved snapshot.
    #[must_use]
    pub fn from_reference(reference: ObservationReference) -> Self {
        if reference.kind == "marker" {
            Self::marker(reference)
        } else {
            Self::probe_snapshot(reference)
        }
    }

    /// The observation reference supplied by the caller.
    #[must_use]
    pub const fn reference(&self) -> &ObservationReference {
        match self {
            Self::Marker { reference } | Self::ProbeSnapshot { reference, .. } => reference,
        }
    }

    /// Stable selector id of this observation.
    #[must_use]
    pub fn selector(&self) -> &str {
        &self.reference().selector
    }

    /// True for a Marker observation.
    #[must_use]
    pub const fn is_marker(&self) -> bool {
        matches!(self, Self::Marker { .. })
    }

    /// True when a grouped snapshot is complete. Markers and ungrouped
    /// snapshots are always complete for classification purposes.
    #[must_use]
    pub const fn is_complete(&self) -> bool {
        match self {
            Self::Marker { .. } => true,
            Self::ProbeSnapshot { complete, .. } => *complete,
        }
    }

    /// Clones the supplied observation reference without changing it.
    #[must_use]
    pub fn to_reference(&self) -> ObservationReference {
        self.reference().clone()
    }

    /// Consumes the value and returns its observation reference.
    #[must_use]
    pub fn into_reference(self) -> ObservationReference {
        match self {
            Self::Marker { reference } | Self::ProbeSnapshot { reference, .. } => reference,
        }
    }
}

/// The outcome of the `Auto_Registration` classifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoDecision {
    /// Exactly one live rule target has a free slot.
    Register {
        /// Target checklist step id.
        step: String,
        /// Rule that selected the target.
        rule: RegistrationRule,
    },
    /// The observation must remain pending.
    Pending {
        /// Why no registration was made.
        reason: PendingReason,
    },
}

impl AutoDecision {
    /// True when the classifier selected a registration target.
    #[must_use]
    pub const fn is_register(&self) -> bool {
        matches!(self, Self::Register { .. })
    }

    /// True when the observation remains pending.
    #[must_use]
    pub const fn is_pending(&self) -> bool {
        matches!(self, Self::Pending { .. })
    }

    /// The selected step id, when this is a registration.
    #[must_use]
    pub fn step(&self) -> Option<&str> {
        match self {
            Self::Register { step, .. } => Some(step),
            Self::Pending { .. } => None,
        }
    }

    /// The rule that selected the target, when this is a registration.
    #[must_use]
    pub const fn rule(&self) -> Option<RegistrationRule> {
        match self {
            Self::Register { rule, .. } => Some(*rule),
            Self::Pending { .. } => None,
        }
    }

    /// The pending reason, when this is not a registration.
    #[must_use]
    pub const fn reason(&self) -> Option<PendingReason> {
        match self {
            Self::Pending { reason } => Some(*reason),
            Self::Register { .. } => None,
        }
    }
}

/// One revision of a registration's step assignment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistrationRevision {
    /// RFC 3339 time supplied by the caller.
    pub at: String,
    /// Step the observation was registered to before this change.
    pub previous_step: String,
    /// Step after a reassignment; `None` when the registration was undone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_step: Option<String>,
    /// Optional user-entered reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Who made the change.
    pub provenance: RegistrationProvenance,
}

impl RegistrationRevision {
    /// Creates a revision.
    #[must_use]
    pub fn new(
        at: impl Into<String>,
        previous_step: impl Into<String>,
        new_step: Option<String>,
        reason: Option<String>,
        provenance: RegistrationProvenance,
    ) -> Self {
        Self {
            at: at.into(),
            previous_step: previous_step.into(),
            new_step,
            reason,
            provenance,
        }
    }
}

/// The stable identity of an observation across repeated reads.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ObservationKey {
    /// Session id from the reference.
    pub session_id: String,
    /// Checklist selector id.
    pub selector: String,
    /// Log sequence numbers of the resolved records.
    pub record_seqs: Vec<u64>,
    /// Opening Marker sequence, when the observation has Marker context.
    pub marker_seq: Option<u64>,
}

impl ObservationKey {
    /// Builds the identity from a reference.
    ///
    /// Marker references use the Marker identity even when the reference has
    /// no record row, so the same Marker resolved through different selectors
    /// cannot become two current registrations.
    #[must_use]
    pub fn from_reference(reference: &ObservationReference) -> Self {
        let is_marker = reference.kind == "marker";
        let record_seqs = if is_marker {
            Vec::new()
        } else {
            reference.records.iter().map(|record| record.seq).collect()
        };
        let marker_seq = reference
            .marker
            .as_ref()
            .map(|marker| marker.seq)
            .or_else(|| {
                is_marker
                    .then(|| reference.records.first().map(|record| record.seq))
                    .flatten()
            });
        Self {
            session_id: reference.session_id.clone(),
            selector: reference.selector.clone(),
            record_seqs,
            marker_seq,
        }
    }
}

/// The current association of one `Observation_Reference` with one step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    /// Stable evidence id supplied by the caller.
    pub id: String,
    /// Step this observation is registered to.
    pub step_id: String,
    /// The game-produced observation. It is never modified by this module.
    pub reference: ObservationReference,
    /// Who created the current registration.
    pub provenance: RegistrationProvenance,
    /// `Auto_Registration` rule, or `None` for a user assignment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<RegistrationRule>,
    /// RFC 3339 time of the current registration.
    pub registered_at: String,
    /// Opening Marker for a grouped snapshot registered through that Marker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_marker: Option<MarkerReference>,
    /// True when this is a grouped snapshot. It is explicit so a user
    /// assignment of a grouped observation keeps the Marker cascade.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub grouped: bool,
    /// Complete reassignment/undo history, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revisions: Vec<RegistrationRevision>,
}

impl Registration {
    /// Creates a registration.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        step_id: impl Into<String>,
        reference: ObservationReference,
        provenance: RegistrationProvenance,
        rule: Option<RegistrationRule>,
        registered_at: impl Into<String>,
    ) -> Self {
        let via_marker = opening_marker(&reference);
        Self {
            id: id.into(),
            step_id: step_id.into(),
            reference,
            provenance,
            rule,
            registered_at: registered_at.into(),
            via_marker,
            grouped: false,
            revisions: Vec::new(),
        }
    }

    /// Creates an `Auto_Registration`.
    #[must_use]
    pub fn auto_registered(
        id: impl Into<String>,
        step_id: impl Into<String>,
        reference: ObservationReference,
        rule: RegistrationRule,
        registered_at: impl Into<String>,
    ) -> Self {
        let mut registration = Self::new(
            id,
            step_id,
            reference,
            RegistrationProvenance::AutoRegistered,
            Some(rule),
            registered_at,
        );
        registration.grouped = rule == RegistrationRule::GroupedSnapshot;
        registration
    }

    /// Creates an explicit user registration.
    #[must_use]
    pub fn user(
        id: impl Into<String>,
        step_id: impl Into<String>,
        reference: ObservationReference,
        registered_at: impl Into<String>,
    ) -> Self {
        Self::new(
            id,
            step_id,
            reference,
            RegistrationProvenance::User,
            None,
            registered_at,
        )
    }

    /// Marks this registration as a grouped snapshot.
    #[must_use]
    pub const fn with_grouped(mut self, grouped: bool) -> Self {
        self.grouped = grouped;
        self
    }

    /// The observation's stable identity.
    #[must_use]
    pub fn observation_key(&self) -> ObservationKey {
        ObservationKey::from_reference(&self.reference)
    }

    /// The step id this observation is registered to.
    #[must_use]
    pub fn step(&self) -> &str {
        &self.step_id
    }

    /// True when this registration is a Marker.
    #[must_use]
    pub fn is_marker(&self) -> bool {
        self.reference.kind == "marker" || self.rule == Some(RegistrationRule::MarkerSlot)
    }

    /// True when this registration is a grouped snapshot.
    #[must_use]
    pub fn is_grouped_snapshot(&self) -> bool {
        self.grouped
    }
}

/// A registration removed from the current set by undo or by a Marker
/// cascade.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupersededRegistration {
    /// The complete registration as it was before it was superseded.
    pub registration: Registration,
    /// The revision that removed it from the current set.
    pub revision: RegistrationRevision,
}

/// One current registration per observation, plus superseded history and
/// pending observations.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistrationLedger {
    /// Current registrations. At most one entry per observation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub registrations: Vec<Registration>,
    /// Registrations removed by undo or by a Marker cascade.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superseded: Vec<SupersededRegistration>,
    /// Registrable observations that have no current registration.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<PendingObservation>,
}

impl RegistrationLedger {
    /// An empty ledger.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            registrations: Vec::new(),
            superseded: Vec::new(),
            pending: Vec::new(),
        }
    }

    /// Builds a ledger from restored records.
    ///
    /// Duplicate current registrations for one observation and duplicate
    /// pending entries are collapsed so a resume cannot create two current
    /// registrations for the same observation.
    #[must_use]
    pub fn from_parts(
        registrations: Vec<Registration>,
        superseded: Vec<SupersededRegistration>,
        pending: Vec<PendingObservation>,
    ) -> Self {
        let mut ledger = Self::new();
        for registration in registrations {
            ledger.insert(registration);
        }

        let mut seen_superseded = BTreeSet::new();
        for entry in superseded {
            let identity = (
                entry.registration.observation_key(),
                entry.revision.at.clone(),
                entry.revision.previous_step.clone(),
                entry.revision.new_step.clone(),
            );
            if seen_superseded.insert(identity) {
                ledger.superseded.push(entry);
            }
        }

        for entry in pending {
            let key = ObservationKey::from_reference(&entry.reference);
            let current = ledger
                .registrations
                .iter()
                .any(|registration| registration.observation_key() == key);
            let duplicate = ledger
                .pending
                .iter()
                .any(|pending| ObservationKey::from_reference(&pending.reference) == key);
            if !current && !duplicate {
                ledger.pending.push(entry);
            }
        }
        ledger
    }

    /// Current registrations.
    #[must_use]
    pub fn registrations(&self) -> &[Registration] {
        &self.registrations
    }

    /// Alias for [`Self::registrations`].
    #[must_use]
    pub fn current(&self) -> &[Registration] {
        &self.registrations
    }

    /// Alias for [`Self::registrations`].
    #[must_use]
    pub fn current_registrations(&self) -> &[Registration] {
        &self.registrations
    }

    /// Superseded registrations, oldest first.
    #[must_use]
    pub fn superseded(&self) -> &[SupersededRegistration] {
        &self.superseded
    }

    /// Pending observations.
    #[must_use]
    pub fn pending(&self) -> &[PendingObservation] {
        &self.pending
    }

    /// Alias for [`Self::pending`].
    #[must_use]
    pub fn pending_observations(&self) -> &[PendingObservation] {
        &self.pending
    }

    /// Alias for [`Self::superseded`].
    #[must_use]
    pub fn superseded_registrations(&self) -> &[SupersededRegistration] {
        &self.superseded
    }

    /// The current registration for `reference`, if any.
    #[must_use]
    pub fn current_registration(&self, reference: &ObservationReference) -> Option<&Registration> {
        let key = ObservationKey::from_reference(reference);
        self.registrations
            .iter()
            .find(|registration| registration.observation_key() == key)
    }

    /// Current registrations assigned to `step_id`.
    pub fn registrations_for_step(&self, step_id: &str) -> impl Iterator<Item = &Registration> {
        self.registrations
            .iter()
            .filter(move |registration| registration.step_id == step_id)
    }

    /// Inserts a current registration unless the observation is already
    /// registered. A successful insert also clears any pending entry for the
    /// same observation.
    pub fn insert(&mut self, registration: Registration) -> bool {
        let key = registration.observation_key();
        if self
            .registrations
            .iter()
            .any(|existing| existing.observation_key() == key)
        {
            return false;
        }
        self.pending
            .retain(|pending| ObservationKey::from_reference(&pending.reference) != key);
        self.registrations.push(registration);
        true
    }

    /// Records an `Auto_Registration`.
    pub fn register(
        &mut self,
        id: impl Into<String>,
        step_id: impl Into<String>,
        reference: ObservationReference,
        rule: RegistrationRule,
        at: impl Into<String>,
    ) -> bool {
        self.insert(Registration::auto_registered(
            id, step_id, reference, rule, at,
        ))
    }

    /// Records a user assignment, for example from a pending observation.
    pub fn assign(
        &mut self,
        id: impl Into<String>,
        step_id: impl Into<String>,
        reference: ObservationReference,
        at: impl Into<String>,
    ) -> bool {
        self.insert(Registration::user(id, step_id, reference, at))
    }

    /// Records a user assignment and records whether the observation is a
    /// grouped snapshot.
    ///
    /// The caller supplies the grouping from the checklist selector. This
    /// keeps the Marker cascade correct even though selector resolution may
    /// attach Marker context to an ungrouped snapshot.
    pub fn assign_with_grouping(
        &mut self,
        id: impl Into<String>,
        step_id: impl Into<String>,
        reference: ObservationReference,
        grouped: bool,
        at: impl Into<String>,
    ) -> bool {
        self.insert(Registration::user(id, step_id, reference, at).with_grouped(grouped))
    }

    /// Applies a classifier decision. Pending decisions carry their own
    /// backlog marker through the reason.
    pub fn apply(
        &mut self,
        decision: &AutoDecision,
        registrable: &Registrable,
        id: impl Into<String>,
        at: impl Into<String>,
    ) -> bool {
        match decision {
            AutoDecision::Register { step, rule } => {
                self.register(id, step, registrable.to_reference(), *rule, at)
            }
            AutoDecision::Pending { reason } => self.record_pending(registrable, *reason, None),
        }
    }

    /// Records a pending observation without duplicating an existing current
    /// registration or pending entry.
    pub fn record_pending(
        &mut self,
        registrable: &Registrable,
        reason: PendingReason,
        suggested_step: Option<String>,
    ) -> bool {
        let reference = registrable.reference();
        if reference.is_empty() {
            return false;
        }
        let key = ObservationKey::from_reference(reference);
        if self
            .registrations
            .iter()
            .any(|existing| existing.observation_key() == key)
        {
            return false;
        }
        if self
            .pending
            .iter()
            .any(|pending| ObservationKey::from_reference(&pending.reference) == key)
        {
            return false;
        }
        self.pending.push(PendingObservation::new(
            reference.clone(),
            reason.as_str(),
            suggested_step,
            reason.is_backlog(),
        ));
        true
    }

    /// Removes a pending entry for `reference`, returning whether one existed.
    pub fn take_pending(&mut self, reference: &ObservationReference) -> bool {
        let key = ObservationKey::from_reference(reference);
        let before = self.pending.len();
        self.pending
            .retain(|pending| ObservationKey::from_reference(&pending.reference) != key);
        self.pending.len() != before
    }

    /// Undoes a current registration.
    ///
    /// The registration moves to [`Self::superseded`] with a revision and the
    /// observation returns to [`Self::pending`]. Undoing a Marker also moves
    /// every grouped snapshot registered through that Marker to pending.
    pub fn undo(
        &mut self,
        reference: &ObservationReference,
        at: impl Into<String>,
        reason: Option<String>,
    ) -> bool {
        let at = at.into();
        let key = ObservationKey::from_reference(reference);
        let Some(index) = self
            .registrations
            .iter()
            .position(|registration| registration.observation_key() == key)
        else {
            return false;
        };

        let mut registration = self.registrations.remove(index);
        let revision = RegistrationRevision::new(
            at.clone(),
            registration.step_id.clone(),
            None,
            reason,
            RegistrationProvenance::User,
        );
        registration.revisions.push(revision.clone());
        let is_marker = registration.is_marker();
        let marker = marker_identity(&registration.reference);
        self.superseded.push(SupersededRegistration {
            registration,
            revision,
        });

        self.push_pending(reference.clone(), PendingReason::RegistrationUndone, None);

        if is_marker && let Some(marker) = marker {
            self.cascade_grouped(&marker, &at, PendingReason::OpeningMarkerMoved);
        }
        true
    }

    /// Reassigns a current registration to another step with a revision.
    ///
    /// Reassigning a Marker returns every grouped snapshot registered through
    /// that Marker to pending.
    pub fn reassign(
        &mut self,
        reference: &ObservationReference,
        new_step: impl Into<String>,
        at: impl Into<String>,
        reason: Option<String>,
    ) -> bool {
        let at = at.into();
        let new_step = new_step.into();
        let key = ObservationKey::from_reference(reference);
        let Some(index) = self
            .registrations
            .iter()
            .position(|registration| registration.observation_key() == key)
        else {
            return false;
        };
        if self.registrations[index].step_id == new_step {
            return false;
        }

        let registration = &mut self.registrations[index];
        let previous_step = registration.step_id.clone();
        let is_marker = registration.is_marker();
        let marker = marker_identity(&registration.reference);
        registration.revisions.push(RegistrationRevision::new(
            at.clone(),
            previous_step,
            Some(new_step.clone()),
            reason,
            RegistrationProvenance::User,
        ));
        registration.step_id = new_step;
        registration.provenance = RegistrationProvenance::User;

        if is_marker && let Some(marker) = marker {
            self.cascade_grouped(&marker, &at, PendingReason::OpeningMarkerMoved);
        }
        true
    }

    /// Appends a pending entry unless the observation is current or already
    /// pending.
    fn push_pending(
        &mut self,
        reference: ObservationReference,
        reason: PendingReason,
        suggested_step: Option<String>,
    ) {
        let key = ObservationKey::from_reference(&reference);
        if self
            .registrations
            .iter()
            .any(|existing| existing.observation_key() == key)
        {
            return;
        }
        if self
            .pending
            .iter()
            .any(|pending| ObservationKey::from_reference(&pending.reference) == key)
        {
            return;
        }
        self.pending.push(PendingObservation::new(
            reference,
            reason.as_str(),
            suggested_step,
            false,
        ));
    }

    /// Moves every grouped snapshot registered through `marker` to pending.
    fn cascade_grouped(&mut self, marker: &MarkerIdentity, at: &str, reason: PendingReason) {
        let mut moved = Vec::new();
        let mut kept = Vec::with_capacity(self.registrations.len());
        for registration in self.registrations.drain(..) {
            let through_marker = registration.is_grouped_snapshot()
                && registration
                    .via_marker
                    .as_ref()
                    .is_some_and(|candidate| marker_matches(candidate, marker));
            if through_marker {
                moved.push(registration);
            } else {
                kept.push(registration);
            }
        }
        self.registrations = kept;

        for mut registration in moved {
            let revision = RegistrationRevision::new(
                at.to_owned(),
                registration.step_id.clone(),
                None,
                Some(reason.as_str().to_owned()),
                RegistrationProvenance::User,
            );
            registration.revisions.push(revision.clone());
            self.push_pending(registration.reference.clone(), reason, None);
            self.superseded.push(SupersededRegistration {
                registration,
                revision,
            });
        }
    }
}

/// The identity of a game-produced Marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MarkerIdentity {
    /// Log sequence of the Marker record.
    pub seq: u64,
    /// Game-produced Marker number.
    pub number: u64,
}

fn marker_matches(marker: &MarkerReference, identity: &MarkerIdentity) -> bool {
    marker.seq == identity.seq && marker.number == identity.number
}

fn marker_identity(reference: &ObservationReference) -> Option<MarkerIdentity> {
    if let Some(marker) = &reference.marker {
        return Some(MarkerIdentity {
            seq: marker.seq,
            number: marker.number,
        });
    }
    if reference.kind == "marker" {
        let record = reference.records.first()?;
        return Some(MarkerIdentity {
            seq: record.seq,
            number: record.id.as_ref()?.as_u64()?,
        });
    }
    None
}

fn opening_marker(reference: &ObservationReference) -> Option<MarkerReference> {
    if reference.kind == "marker" {
        return None;
    }
    reference.marker.clone()
}

fn expected_id_matches(expected: &toml::Value, actual: &Value) -> bool {
    serde_json::to_value(expected).is_ok_and(|expected| json_values_equal(&expected, actual))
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
        .registrations
        .iter()
        .filter(|registration| {
            registration.step_id == step_id && registration_matches_spec(registration, spec)
        })
        .count()
}

fn marker_count(ledger: &RegistrationLedger, step_id: &str) -> usize {
    ledger
        .registrations
        .iter()
        .filter(|registration| registration.step_id == step_id && registration.is_marker())
        .count()
}

fn spec_capacity(spec: &ObservationSpec) -> usize {
    usize::try_from(spec.min_count.max(1)).unwrap_or(usize::MAX)
}

fn gate_current_step(current: Option<CurrentStep<'_>>) -> Result<&ChecklistStep, PendingReason> {
    let Some(current) = current else {
        return Err(PendingReason::NoCurrentStep);
    };
    if !current.state.writable {
        return Err(PendingReason::CurrentStepReadOnly);
    }
    if current.state.complete {
        return Err(PendingReason::CurrentStepComplete);
    }
    Ok(current.step)
}

fn classify_marker(current: Option<CurrentStep<'_>>, ledger: &RegistrationLedger) -> AutoDecision {
    let step = match gate_current_step(current) {
        Ok(step) => step,
        Err(reason) => return AutoDecision::Pending { reason },
    };
    if step.required_markers == 0 {
        return AutoDecision::Pending {
            reason: PendingReason::NoRequiredMarkers,
        };
    }
    let required = usize::try_from(step.required_markers).unwrap_or(usize::MAX);
    if marker_count(ledger, &step.id) >= required {
        return AutoDecision::Pending {
            reason: PendingReason::MarkerSlotsFull,
        };
    }
    AutoDecision::Register {
        step: step.id.clone(),
        rule: RegistrationRule::MarkerSlot,
    }
}

fn classify_ungrouped(
    current: Option<CurrentStep<'_>>,
    registrable: &Registrable,
    ledger: &RegistrationLedger,
) -> AutoDecision {
    let step = match gate_current_step(current) {
        Ok(step) => step,
        Err(reason) => return AutoDecision::Pending { reason },
    };
    let selector = registrable.selector();
    let specs = step
        .observations
        .iter()
        .filter(|spec| spec.selector == selector)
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
        let matches = !registrable.reference().records.is_empty()
            && registrable.reference().records.iter().all(|record| {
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

    AutoDecision::Register {
        step: step.id.clone(),
        rule: RegistrationRule::SnapshotSlot,
    }
}

fn classify_grouped(
    registrable: &Registrable,
    definition: &ChecklistDefinition,
    ledger: &RegistrationLedger,
) -> AutoDecision {
    if !registrable.is_complete() {
        return AutoDecision::Pending {
            reason: PendingReason::GroupedSnapshotIncomplete,
        };
    }
    let Some(marker) = marker_identity(registrable.reference()) else {
        return AutoDecision::Pending {
            reason: PendingReason::MissingOpeningMarker,
        };
    };

    let mut marker_registered = false;
    let mut steps = BTreeSet::new();
    for registration in &ledger.registrations {
        if !registration.is_marker() {
            continue;
        }
        if marker_identity(&registration.reference).is_some_and(|candidate| candidate == marker) {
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
                steps.insert(registration.step_id.clone());
            }
        }
    }
    if !marker_registered {
        return AutoDecision::Pending {
            reason: PendingReason::OpeningMarkerNotRegistered,
        };
    }
    let step_id = match steps.len() {
        0 => {
            return AutoDecision::Pending {
                reason: PendingReason::GroupedSelectorNotDeclared,
            };
        }
        1 => steps.into_iter().next().unwrap_or_default(),
        _ => {
            return AutoDecision::Pending {
                reason: PendingReason::OpeningMarkerMultipleSteps,
            };
        }
    };

    let Some(step) = definition.steps.iter().find(|step| step.id == step_id) else {
        return AutoDecision::Pending {
            reason: PendingReason::GroupedSelectorNotDeclared,
        };
    };
    let selector = registrable.selector();
    let specs = step
        .observations
        .iter()
        .filter(|spec| spec.selector == selector)
        .collect::<Vec<_>>();
    if specs.is_empty() {
        return AutoDecision::Pending {
            reason: PendingReason::GroupedSelectorNotDeclared,
        };
    }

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

/// Classifies one registrable observation against the current step.
///
/// A live observation is registered only when exactly one rule target has a
/// free slot. A backlog observation is always pending with
/// [`PendingReason::ObservedBeforeAttach`]. The supplied observation is never
/// modified, and no Marker or snapshot identity is allocated.
#[must_use]
pub fn classify<'a>(
    current: impl Into<Option<CurrentStep<'a>>>,
    registrable: &Registrable,
    definition: &ChecklistDefinition,
    ledger: &RegistrationLedger,
    source: RecordSource,
) -> AutoDecision {
    let current = current.into();
    if source == RecordSource::Backlog {
        return AutoDecision::Pending {
            reason: PendingReason::ObservedBeforeAttach,
        };
    }

    let reference = registrable.reference();
    if reference.is_empty() {
        return AutoDecision::Pending {
            reason: PendingReason::EmptyObservation,
        };
    }

    let Some(selector) = definition.selectors.get(registrable.selector()) else {
        return AutoDecision::Pending {
            reason: PendingReason::UnknownSelector,
        };
    };

    let key = ObservationKey::from_reference(reference);
    if ledger
        .registrations
        .iter()
        .any(|registration| registration.observation_key() == key)
    {
        return AutoDecision::Pending {
            reason: PendingReason::AlreadyRegistered,
        };
    }

    let is_marker = registrable.is_marker() || selector.kind == "marker";
    if is_marker {
        return classify_marker(current, ledger);
    }

    if selector.group == SelectorGroup::None {
        return classify_ungrouped(current, registrable, ledger);
    }

    classify_grouped(registrable, definition, ledger)
}

/// Returns the first step after `current_step_id` that declares the
/// observation's selector with a free slot.
///
/// For a Marker, "declares the selector" means the step declares a required
/// Marker count. For a snapshot, the step must declare the selector in an
/// observation expectation.
#[must_use]
pub fn suggested_step(
    current_step_id: &str,
    registrable: &Registrable,
    definition: &ChecklistDefinition,
    ledger: &RegistrationLedger,
) -> Option<String> {
    let start = definition
        .steps
        .iter()
        .position(|step| step.id == current_step_id)
        .map_or(0, |index| index + 1);
    let selector = definition.selectors.get(registrable.selector());
    let is_marker =
        registrable.is_marker() || selector.is_some_and(|selector| selector.kind == "marker");

    for step in definition.steps.iter().skip(start) {
        if is_marker {
            let required = usize::try_from(step.required_markers).unwrap_or(usize::MAX);
            if required > 0 && marker_count(ledger, &step.id) < required {
                return Some(step.id.clone());
            }
            continue;
        }

        let specs = step
            .observations
            .iter()
            .filter(|spec| spec.selector == registrable.selector())
            .collect::<Vec<_>>();
        if specs.is_empty() {
            continue;
        }
        let capacity = specs.iter().fold(0_usize, |total, spec| {
            total.saturating_add(spec_capacity(spec))
        });
        let registered = specs.iter().fold(0_usize, |total, spec| {
            total.saturating_add(count_for_spec(ledger, &step.id, spec))
        });
        if registered < capacity {
            return Some(step.id.clone());
        }
    }
    None
}

/// Suggests a step using only a selector id.
///
/// The definition decides whether the selector is a Marker.
#[must_use]
pub fn suggested_step_for_selector(
    current_step_id: &str,
    selector_id: &str,
    definition: &ChecklistDefinition,
    ledger: &RegistrationLedger,
) -> Option<String> {
    let reference = ObservationReference::new("", selector_id, "", "");
    let registrable = Registrable::from_reference(reference);
    suggested_step(current_step_id, &registrable, definition, ledger)
}

/// Free-function form of [`RegistrationLedger::undo`].
pub fn undo(
    ledger: &mut RegistrationLedger,
    reference: &ObservationReference,
    at: impl Into<String>,
    reason: Option<String>,
) -> bool {
    ledger.undo(reference, at, reason)
}

/// Free-function form of [`RegistrationLedger::reassign`].
pub fn reassign(
    ledger: &mut RegistrationLedger,
    reference: &ObservationReference,
    new_step: impl Into<String>,
    at: impl Into<String>,
    reason: Option<String>,
) -> bool {
    ledger.reassign(reference, new_step, at, reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::companion_checklist::{Selector, SelectorGroup};
    use crate::companion_run::ObservationRecordRef;
    use serde_json::json;

    const AT: &str = "2026-12-08T10:00:00Z";
    const SESSION: &str = "session-1";
    const PROBE: &str = "inventory_layout";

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

    fn observation(
        selector_id: &str,
        min_count: u32,
        expected_id: Option<toml::Value>,
    ) -> ObservationSpec {
        ObservationSpec {
            selector: selector_id.to_owned(),
            min_count,
            expected_id,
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
            phase: crate::companion_checklist::Phase::Procedure,
            title: id.to_owned(),
            instruction: "Observe.".to_owned(),
            next_action: "Continue.".to_owned(),
            source: "docs/testing/probe-sessions.md#test".to_owned(),
            expected: Vec::new(),
            required_markers,
            observations,
            fields: Vec::new(),
            screenshots: Vec::new(),
            cross_checks: Vec::new(),
            allow_not_covered: false,
        }
    }

    fn definition(
        selectors: Vec<(&str, Selector)>,
        steps: Vec<ChecklistStep>,
    ) -> ChecklistDefinition {
        ChecklistDefinition {
            schema: 2,
            name: "test".to_owned(),
            version: 1,
            title: "Test".to_owned(),
            probes: vec![PROBE.to_owned()],
            source: "docs/testing/probe-sessions.md#test".to_owned(),
            selectors: selectors
                .into_iter()
                .map(|(id, selector)| (id.to_owned(), selector))
                .collect(),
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
        id: impl Into<Value>,
    ) -> ObservationReference {
        ObservationReference::new(SESSION, selector_id, PROBE, "observation")
            .with_record(ObservationRecordRef::new(seq, 1, AT).with_id(id))
    }

    fn grouped_reference(
        selector_id: &str,
        seq: u64,
        id: impl Into<Value>,
        marker: MarkerReference,
    ) -> ObservationReference {
        snapshot_reference(selector_id, seq, id).with_marker(marker)
    }

    fn base_definition() -> ChecklistDefinition {
        definition(
            vec![
                ("marker", selector("Marker", "marker", SelectorGroup::None)),
                (
                    "snapshot",
                    selector("Snapshot", "observation", SelectorGroup::None),
                ),
                (
                    "interval",
                    selector("Interval", "observation", SelectorGroup::MarkerInterval),
                ),
            ],
            vec![
                step("one", 10, 1, vec![observation("snapshot", 1, None)]),
                step("two", 20, 0, vec![observation("interval", 1, None)]),
            ],
        )
    }

    #[test]
    fn no_current_step_is_pending_and_step_reference_is_accepted() {
        let definition = base_definition();
        let ledger = RegistrationLedger::new();
        let registrable = Registrable::marker(marker_reference("marker", 1, 1));

        assert_eq!(
            classify(None, &registrable, &definition, &ledger, RecordSource::Live),
            AutoDecision::Pending {
                reason: PendingReason::NoCurrentStep
            }
        );

        assert_eq!(
            classify(
                &definition.steps[0],
                &registrable,
                &definition,
                &ledger,
                RecordSource::Live
            ),
            AutoDecision::Register {
                step: "one".to_owned(),
                rule: RegistrationRule::MarkerSlot,
            }
        );
    }

    #[test]
    fn marker_rule_registers_live_marker_into_free_slot() {
        let definition = base_definition();
        let ledger = RegistrationLedger::new();
        let registrable = Registrable::marker(marker_reference("marker", 1, 1));

        let decision = classify(
            Some(CurrentStep::new(&definition.steps[0])),
            &registrable,
            &definition,
            &ledger,
            RecordSource::Live,
        );

        assert_eq!(
            decision,
            AutoDecision::Register {
                step: "one".to_owned(),
                rule: RegistrationRule::MarkerSlot,
            }
        );
        // The supplied observation is not mutated.
        assert_eq!(registrable.reference(), &marker_reference("marker", 1, 1));
    }

    #[test]
    fn marker_rule_rejects_full_read_only_complete_and_unrequired_steps() {
        let definition = base_definition();
        let registrable = Registrable::marker(marker_reference("marker", 1, 1));

        let full = classify(
            Some(CurrentStep::new(&definition.steps[1])),
            &registrable,
            &definition,
            &RegistrationLedger::new(),
            RecordSource::Live,
        );
        assert_eq!(
            full,
            AutoDecision::Pending {
                reason: PendingReason::NoRequiredMarkers
            }
        );

        let read_only = classify(
            Some(CurrentStep::with_state(
                &definition.steps[0],
                StepState::read_only(),
            )),
            &registrable,
            &definition,
            &RegistrationLedger::new(),
            RecordSource::Live,
        );
        assert_eq!(
            read_only,
            AutoDecision::Pending {
                reason: PendingReason::CurrentStepReadOnly
            }
        );

        let complete = classify(
            Some(CurrentStep::with_state(
                &definition.steps[0],
                StepState::complete(),
            )),
            &registrable,
            &definition,
            &RegistrationLedger::new(),
            RecordSource::Live,
        );
        assert_eq!(
            complete,
            AutoDecision::Pending {
                reason: PendingReason::CurrentStepComplete
            }
        );

        let mut ledger = RegistrationLedger::new();
        assert!(ledger.register(
            "marker-1",
            "one",
            marker_reference("marker", 1, 1),
            RegistrationRule::MarkerSlot,
            AT
        ));
        let full = classify(
            Some(CurrentStep::new(&definition.steps[0])),
            &Registrable::marker(marker_reference("marker", 2, 2)),
            &definition,
            &ledger,
            RecordSource::Live,
        );
        assert_eq!(
            full,
            AutoDecision::Pending {
                reason: PendingReason::MarkerSlotsFull
            }
        );
    }

    #[test]
    fn backlog_is_always_pending_even_with_a_free_slot() {
        let definition = base_definition();
        let decision = classify(
            Some(CurrentStep::new(&definition.steps[0])),
            &Registrable::marker(marker_reference("marker", 1, 1)),
            &definition,
            &RegistrationLedger::new(),
            RecordSource::Backlog,
        );
        assert_eq!(
            decision,
            AutoDecision::Pending {
                reason: PendingReason::ObservedBeforeAttach
            }
        );
    }

    #[test]
    fn ungrouped_snapshot_rule_requires_one_declared_observation_and_matching_id() {
        let mut definition = base_definition();
        definition.steps[0].observations[0].expected_id = Some(toml::Value::Integer(7));
        let ledger = RegistrationLedger::new();

        let matching = classify(
            Some(CurrentStep::new(&definition.steps[0])),
            &Registrable::probe_snapshot(snapshot_reference("snapshot", 2, 7)),
            &definition,
            &ledger,
            RecordSource::Live,
        );
        assert_eq!(
            matching,
            AutoDecision::Register {
                step: "one".to_owned(),
                rule: RegistrationRule::SnapshotSlot,
            }
        );

        let mismatched = classify(
            Some(CurrentStep::new(&definition.steps[0])),
            &Registrable::probe_snapshot(snapshot_reference("snapshot", 3, 8)),
            &definition,
            &ledger,
            RecordSource::Live,
        );
        assert_eq!(
            mismatched,
            AutoDecision::Pending {
                reason: PendingReason::ExpectedIdMismatch
            }
        );
    }

    #[test]
    fn ungrouped_snapshot_rule_rejects_ambiguous_or_full_declarations() {
        let mut definition = base_definition();
        let ledger = RegistrationLedger::new();
        let registrable = Registrable::probe_snapshot(snapshot_reference("snapshot", 2, 1));

        definition.steps[0]
            .observations
            .push(observation("snapshot", 1, None));
        let ambiguous = classify(
            Some(CurrentStep::new(&definition.steps[0])),
            &registrable,
            &definition,
            &ledger,
            RecordSource::Live,
        );
        assert_eq!(
            ambiguous,
            AutoDecision::Pending {
                reason: PendingReason::MultipleObservationTargets
            }
        );

        definition.steps[0].observations.pop();
        let mut full_ledger = RegistrationLedger::new();
        assert!(full_ledger.register(
            "snap-1",
            "one",
            snapshot_reference("snapshot", 2, 1),
            RegistrationRule::SnapshotSlot,
            AT
        ));
        let full = classify(
            Some(CurrentStep::new(&definition.steps[0])),
            &Registrable::probe_snapshot(snapshot_reference("snapshot", 3, 2)),
            &definition,
            &full_ledger,
            RecordSource::Live,
        );
        assert_eq!(
            full,
            AutoDecision::Pending {
                reason: PendingReason::ObservationSlotsFull
            }
        );
    }

    #[test]
    fn grouped_snapshot_follows_unique_opening_marker_step() {
        let definition = base_definition();
        let marker = MarkerReference::new(1, 1, 1);
        let mut ledger = RegistrationLedger::new();
        assert!(ledger.register(
            "marker-1",
            "two",
            marker_reference("marker", 1, 1),
            RegistrationRule::MarkerSlot,
            AT
        ));
        let registrable =
            Registrable::grouped_snapshot(grouped_reference("interval", 2, 1, marker), true);

        // The user is on a different step; the grouped snapshot follows the
        // Marker's unique step.
        let decision = classify(
            Some(CurrentStep::new(&definition.steps[0])),
            &registrable,
            &definition,
            &ledger,
            RecordSource::Live,
        );
        assert_eq!(
            decision,
            AutoDecision::Register {
                step: "two".to_owned(),
                rule: RegistrationRule::GroupedSnapshot,
            }
        );
    }

    #[test]
    fn grouped_snapshot_requires_complete_marker_unique_step_and_declared_selector() {
        let definition = base_definition();
        let marker = MarkerReference::new(1, 1, 1);
        let mut ledger = RegistrationLedger::new();
        assert!(ledger.register(
            "marker-1",
            "two",
            marker_reference("marker", 1, 1),
            RegistrationRule::MarkerSlot,
            AT
        ));
        let incomplete = Registrable::grouped_snapshot(
            grouped_reference("interval", 2, 1, marker.clone()),
            false,
        );
        assert_eq!(
            classify(
                Some(CurrentStep::new(&definition.steps[1])),
                &incomplete,
                &definition,
                &ledger,
                RecordSource::Live,
            ),
            AutoDecision::Pending {
                reason: PendingReason::GroupedSnapshotIncomplete
            }
        );

        let no_marker = Registrable::grouped_snapshot(
            grouped_reference("interval", 2, 1, MarkerReference::new(9, 1, 9)),
            true,
        );
        assert_eq!(
            classify(
                Some(CurrentStep::new(&definition.steps[1])),
                &no_marker,
                &definition,
                &ledger,
                RecordSource::Live,
            ),
            AutoDecision::Pending {
                reason: PendingReason::OpeningMarkerNotRegistered
            }
        );

        // A second registration of the same Marker under another selector
        // makes the target ambiguous only when that step also declares the
        // grouped snapshot's selector.
        let mut definition = base_definition();
        definition.steps[0]
            .observations
            .push(observation("interval", 1, None));
        assert!(ledger.insert(Registration::user(
            "marker-1-copy",
            "one",
            marker_reference("marker-alt", 1, 1),
            AT
        )));
        let ambiguous =
            Registrable::grouped_snapshot(grouped_reference("interval", 2, 1, marker), true);
        assert_eq!(
            classify(
                Some(CurrentStep::new(&definition.steps[1])),
                &ambiguous,
                &definition,
                &ledger,
                RecordSource::Live,
            ),
            AutoDecision::Pending {
                reason: PendingReason::OpeningMarkerMultipleSteps
            }
        );
    }

    #[test]
    fn grouped_snapshot_requires_marker_step_to_declare_its_selector() {
        let definition = base_definition();
        let marker = MarkerReference::new(1, 1, 1);
        let mut ledger = RegistrationLedger::new();
        assert!(ledger.register(
            "marker-1",
            "one",
            marker_reference("marker", 1, 1),
            RegistrationRule::MarkerSlot,
            AT
        ));
        let decision = classify(
            Some(CurrentStep::new(&definition.steps[1])),
            &Registrable::grouped_snapshot(grouped_reference("interval", 2, 1, marker), true),
            &definition,
            &ledger,
            RecordSource::Live,
        );
        assert_eq!(
            decision,
            AutoDecision::Pending {
                reason: PendingReason::GroupedSelectorNotDeclared
            }
        );
    }

    #[test]
    fn already_registered_observation_is_not_registered_twice() {
        let definition = base_definition();
        let registrable = Registrable::marker(marker_reference("marker", 1, 1));
        let mut ledger = RegistrationLedger::new();
        assert!(ledger.register(
            "marker-1",
            "one",
            marker_reference("marker", 1, 1),
            RegistrationRule::MarkerSlot,
            AT
        ));
        assert!(!ledger.register(
            "marker-1-duplicate",
            "one",
            marker_reference("marker", 1, 1),
            RegistrationRule::MarkerSlot,
            AT
        ));
        assert_eq!(ledger.registrations().len(), 1);
        assert_eq!(
            classify(
                Some(CurrentStep::new(&definition.steps[0])),
                &registrable,
                &definition,
                &ledger,
                RecordSource::Live,
            ),
            AutoDecision::Pending {
                reason: PendingReason::AlreadyRegistered
            }
        );
    }

    #[test]
    fn suggested_step_is_first_later_step_with_a_free_slot() {
        let mut definition = base_definition();
        definition.steps[0].required_markers = 1;
        definition.steps[1].required_markers = 1;
        let mut ledger = RegistrationLedger::new();
        let registrable = Registrable::marker(marker_reference("marker", 2, 2));

        assert_eq!(
            suggested_step("one", &registrable, &definition, &ledger).as_deref(),
            Some("two")
        );

        assert!(ledger.register(
            "marker-1",
            "two",
            marker_reference("marker", 1, 1),
            RegistrationRule::MarkerSlot,
            AT
        ));
        assert_eq!(
            suggested_step("one", &registrable, &definition, &ledger),
            None
        );
    }

    #[test]
    fn suggested_step_skips_steps_that_do_not_declare_the_selector_or_are_full() {
        let definition = base_definition();
        let mut ledger = RegistrationLedger::new();
        let registrable = Registrable::probe_snapshot(snapshot_reference("snapshot", 2, 1));
        assert_eq!(
            suggested_step("one", &registrable, &definition, &ledger).as_deref(),
            None
        );

        assert!(ledger.register(
            "snap-1",
            "two",
            snapshot_reference("snapshot", 2, 1),
            RegistrationRule::SnapshotSlot,
            AT
        ));
        assert_eq!(
            suggested_step("one", &registrable, &definition, &ledger),
            None
        );
    }

    #[test]
    fn undo_moves_registration_to_superseded_and_pending_without_duplicate() {
        let mut ledger = RegistrationLedger::new();
        let reference = marker_reference("marker", 1, 1);
        assert!(ledger.register(
            "marker-1",
            "one",
            reference.clone(),
            RegistrationRule::MarkerSlot,
            AT
        ));

        assert!(ledger.undo(&reference, AT, Some("wrong step".to_owned())));
        assert_eq!(ledger.registrations(), []);
        assert_eq!(ledger.superseded().len(), 1);
        assert_eq!(ledger.pending().len(), 1);
        assert_eq!(ledger.pending()[0].reason, "registration-undone");
        assert_eq!(
            ledger.superseded()[0].revision.new_step,
            None,
            "undo records the removed step"
        );
        assert_eq!(
            ledger.superseded()[0].revision.previous_step,
            "one",
            "undo records the previous step"
        );

        // A second undo is a no-op and does not duplicate pending.
        assert!(!ledger.undo(&reference, AT, None));
        assert_eq!(ledger.pending().len(), 1);
        assert_eq!(ledger.superseded().len(), 1);
    }

    #[test]
    fn reassign_records_revision_and_preserves_one_current_registration() {
        let mut ledger = RegistrationLedger::new();
        let reference = snapshot_reference("snapshot", 2, 1);
        assert!(ledger.register(
            "snap-1",
            "one",
            reference.clone(),
            RegistrationRule::SnapshotSlot,
            AT
        ));

        assert!(ledger.reassign(&reference, "two", AT, Some("correct step".to_owned())));
        assert_eq!(ledger.registrations().len(), 1);
        let registration = &ledger.registrations()[0];
        assert_eq!(registration.step_id, "two");
        assert_eq!(registration.provenance, RegistrationProvenance::User);
        assert_eq!(registration.revisions.len(), 1);
        assert_eq!(registration.revisions[0].previous_step, "one");
        assert_eq!(registration.revisions[0].new_step.as_deref(), Some("two"));
        assert_eq!(
            registration.revisions[0].reason.as_deref(),
            Some("correct step")
        );
        assert_eq!(
            registration.revisions[0].provenance,
            RegistrationProvenance::User
        );
        assert_eq!(ledger.superseded(), []);
        assert_eq!(ledger.pending(), []);
    }

    #[test]
    fn undoing_marker_cascades_grouped_snapshots_to_pending() {
        let mut ledger = RegistrationLedger::new();
        let marker = MarkerReference::new(1, 1, 1);
        let marker_ref = marker_reference("marker", 1, 1);
        let grouped_ref = grouped_reference("interval", 2, 1, marker);
        assert!(ledger.register(
            "marker-1",
            "two",
            marker_ref.clone(),
            RegistrationRule::MarkerSlot,
            AT
        ));
        assert!(ledger.register(
            "group-1",
            "two",
            grouped_ref.clone(),
            RegistrationRule::GroupedSnapshot,
            AT
        ));
        assert_eq!(ledger.registrations().len(), 2);

        assert!(ledger.undo(&marker_ref, AT, None));

        assert_eq!(ledger.registrations(), []);
        assert_eq!(ledger.superseded().len(), 2);
        assert_eq!(ledger.pending().len(), 2);
        assert!(
            ledger
                .pending()
                .iter()
                .any(|pending| pending.reference == grouped_ref
                    && pending.reason == PendingReason::OpeningMarkerMoved.as_str())
        );
    }

    #[test]
    fn reassigning_marker_cascades_grouped_snapshots_to_pending() {
        let mut ledger = RegistrationLedger::new();
        let marker = MarkerReference::new(1, 1, 1);
        let marker_ref = marker_reference("marker", 1, 1);
        let grouped_ref = grouped_reference("interval", 2, 1, marker);
        assert!(ledger.register(
            "marker-1",
            "one",
            marker_ref.clone(),
            RegistrationRule::MarkerSlot,
            AT
        ));
        assert!(ledger.register(
            "group-1",
            "two",
            grouped_ref.clone(),
            RegistrationRule::GroupedSnapshot,
            AT
        ));

        assert!(ledger.reassign(&marker_ref, "two", AT, None));

        assert_eq!(ledger.registrations().len(), 1);
        assert_eq!(ledger.registrations()[0].step_id, "two");
        assert_eq!(ledger.pending().len(), 1);
        assert_eq!(ledger.pending()[0].reference, grouped_ref);
        assert_eq!(
            ledger.pending()[0].reason,
            PendingReason::OpeningMarkerMoved.as_str()
        );
        assert_eq!(ledger.superseded().len(), 1);
    }

    #[test]
    fn user_assigned_grouped_snapshot_is_cascaded_with_its_marker() {
        let mut ledger = RegistrationLedger::new();
        let marker = MarkerReference::new(1, 1, 1);
        let marker_ref = marker_reference("marker", 1, 1);
        let grouped_ref = grouped_reference("interval", 2, 1, marker);
        assert!(ledger.assign("marker-1", "one", marker_ref.clone(), AT));
        assert!(ledger.insert(
            Registration::user("group-1", "one", grouped_ref.clone(), AT).with_grouped(true)
        ));

        assert!(ledger.reassign(&marker_ref, "two", AT, None));

        assert_eq!(ledger.pending().len(), 1);
        assert_eq!(ledger.pending()[0].reference, grouped_ref);
        assert_eq!(
            ledger.pending()[0].reason,
            PendingReason::OpeningMarkerMoved.as_str()
        );
    }

    #[test]
    fn ungrouped_snapshot_with_marker_context_is_not_cascaded() {
        let mut ledger = RegistrationLedger::new();
        let marker = MarkerReference::new(1, 1, 1);
        let marker_ref = marker_reference("marker", 1, 1);
        let snapshot_ref = snapshot_reference("snapshot", 2, 1).with_marker(marker);
        assert!(ledger.assign("marker-1", "one", marker_ref.clone(), AT));
        assert!(ledger.assign("snap-1", "one", snapshot_ref.clone(), AT));

        assert!(ledger.reassign(&marker_ref, "two", AT, None));

        assert_eq!(ledger.registrations().len(), 2);
        assert_eq!(ledger.pending(), []);
        assert_eq!(ledger.registrations_for_step("one").count(), 1);
        assert_eq!(ledger.registrations_for_step("two").count(), 1);
    }

    #[test]
    fn restored_parts_collapse_duplicate_current_and_pending_entries() {
        let registration =
            Registration::user("snap-1", "one", snapshot_reference("snapshot", 2, 1), AT);
        let pending = PendingObservation::new(
            snapshot_reference("snapshot", 3, 2),
            PendingReason::ObservationNotDeclared.as_str(),
            None,
            false,
        );
        let ledger = RegistrationLedger::from_parts(
            vec![registration.clone(), registration],
            Vec::new(),
            vec![pending.clone(), pending],
        );

        assert_eq!(ledger.registrations().len(), 1);
        assert_eq!(ledger.pending().len(), 1);
    }

    #[test]
    fn ledger_round_trips_current_superseded_and_pending() {
        let mut ledger = RegistrationLedger::new();
        let marker = MarkerReference::new(1, 1, 1);
        let marker_ref = marker_reference("marker", 1, 1);
        assert!(ledger.register(
            "marker-1",
            "two",
            marker_ref.clone(),
            RegistrationRule::MarkerSlot,
            AT
        ));
        assert!(ledger.register(
            "group-1",
            "two",
            grouped_reference("interval", 2, 1, marker),
            RegistrationRule::GroupedSnapshot,
            AT
        ));
        assert!(ledger.undo(&marker_ref, AT, Some("retry".to_owned())));
        assert!(ledger.record_pending(
            &Registrable::probe_snapshot(snapshot_reference("snapshot", 3, 1)),
            PendingReason::ObservationNotDeclared,
            Some("one".to_owned()),
        ));

        let json = serde_json::to_string(&ledger).expect("ledger serializes");
        let restored: RegistrationLedger = serde_json::from_str(&json).expect("ledger parses");
        assert_eq!(restored, ledger);
        assert_eq!(restored.registrations().len(), 0);
        assert_eq!(restored.superseded().len(), 2);
        assert_eq!(restored.pending().len(), 3);
    }

    #[test]
    fn no_constructor_or_operation_allocates_marker_or_snapshot_identity() {
        let reference = snapshot_reference("snapshot", 2, 42);
        let mut ledger = RegistrationLedger::new();
        assert!(ledger.assign("snap-1", "one", reference.clone(), AT));
        assert_eq!(ledger.registrations()[0].reference, reference);
        assert_eq!(
            ledger.registrations()[0].reference.records[0].id,
            Some(json!(42))
        );
        assert_eq!(
            ledger.registrations()[0].reference.records[0].seq,
            2,
            "the module preserves the log sequence rather than numbering"
        );
    }
}
