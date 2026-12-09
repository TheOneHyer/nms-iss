//! Compact current-step `Observation_Summary`.
//!
//! The summary answers one question: which observations did this step
//! declare, how many are required, and how many are already registered? It
//! never lists a checklist selector that the current step did not declare and
//! never treats an unregistered log record as observed.
//!
//! The registered counts come from a [`RegistrationLedger`], rebuilt from the
//! durable run's annotations. The renderer is a thin view over
//! [`ObservationSummaryView`]; the collapsed state is UI-local and is held by
//! the application.

use eframe::egui;
use iss_logic::companion_checklist::{ChecklistStep, ObservationSpec};
use iss_logic::companion_run::{ObservationReference, RunRecord, StepRun};
use iss_logic::workbench_registration::{Registration, RegistrationLedger, RegistrationRule};

use crate::app::CompanionApp;
use crate::ui::{accessibility, theme};

/// The kind of observation declared by a checklist step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservationSummaryKind {
    Marker,
    ProbeSnapshot,
}

impl ObservationSummaryKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Marker => "marker",
            Self::ProbeSnapshot => "probe snapshot",
        }
    }
}

/// One declared observation with its required and registered counts.
#[derive(Debug, Clone, PartialEq)]
pub struct ObservationSummaryRow {
    pub kind: ObservationSummaryKind,
    /// Checklist selector id for `Probe_Snapshots`. Markers use the generic
    /// required-marker declaration and have no single selector.
    pub selector_id: Option<String>,
    pub label: String,
    pub required: u32,
    pub registered: u32,
    pub expected_id: Option<String>,
    /// Latest registration for this declaration, if any.
    pub latest_registered: Option<ObservationReference>,
}

impl ObservationSummaryRow {
    /// True when the step does not require this observation but declares it.
    #[must_use]
    pub const fn is_optional(&self) -> bool {
        self.required == 0
    }

    /// Plain-language count pair shown in the expanded summary.
    #[must_use]
    pub fn count_text(&self) -> String {
        format!(
            "required: {}; registered: {}",
            self.required, self.registered
        )
    }

    /// Latest registered reference, or `none observed` when nothing has been
    /// registered for this declaration.
    #[must_use]
    pub fn latest_text(&self) -> String {
        self.latest_registered
            .as_ref()
            .map_or_else(|| "none observed".to_owned(), reference_text)
    }

    /// Stable accessible description for this row.
    #[must_use]
    pub fn accessible_text(&self) -> String {
        format!(
            "{}: {}; {}",
            self.label,
            self.count_text(),
            self.latest_text()
        )
    }
}

/// The `Observation_Summary` for one current step.
#[derive(Debug, Clone, PartialEq)]
pub struct ObservationSummaryView {
    pub step_id: String,
    pub rows: Vec<ObservationSummaryRow>,
    /// Number of required Markers plus required `Probe_Snapshots`.
    pub required_total: u32,
    /// Required declarations already satisfied, capped at each requirement.
    pub registered_required: u32,
    pub collapsed: bool,
}

impl ObservationSummaryView {
    /// The one-line form shown while collapsed.
    #[must_use]
    pub fn collapsed_line(&self) -> String {
        if self.required_total == 0 {
            return "No required observations declared for this step".to_owned();
        }
        format!(
            "{} of {} required observations registered",
            self.registered_required, self.required_total
        )
    }

    /// One plain-language line per declared observation.
    #[must_use]
    pub fn expanded_lines(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| {
                format!(
                    "{}: {}; latest registered reference: {}",
                    row.label,
                    row.count_text(),
                    row.latest_text()
                )
            })
            .collect()
    }

    /// True when the current step declares no observation at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// Builds a ledger from the durable annotations in `record`.
///
/// An annotation is the persisted form of a registration. This keeps the
/// summary correct for manual app-local registrations and for `Auto_Registration`
/// writes, which append annotations with their provenance and rule.
#[must_use]
pub fn ledger_from_run_record(record: &RunRecord) -> RegistrationLedger {
    let mut ledger = RegistrationLedger::new();
    for step in &record.steps {
        append_step_registrations(&mut ledger, &step.step_id, step);
    }
    ledger.pending.clone_from(&record.pending_observations);
    ledger
}

/// Builds a ledger containing only one step's durable annotations.
#[must_use]
pub fn ledger_from_step_run(step_id: &str, run_step: &StepRun) -> RegistrationLedger {
    let mut ledger = RegistrationLedger::new();
    append_step_registrations(&mut ledger, step_id, run_step);
    ledger
}

fn append_step_registrations(ledger: &mut RegistrationLedger, step_id: &str, run_step: &StepRun) {
    for annotation in &run_step.annotations {
        let registered_at = annotation
            .revisions
            .last()
            .map_or_else(String::new, |revision| revision.at.clone());
        ledger.insert(Registration::new(
            annotation.id.clone(),
            step_id.to_owned(),
            annotation.reference.clone(),
            annotation.provenance,
            rule_from_label(annotation.rule.as_deref()),
            registered_at,
        ));
    }
}

fn rule_from_label(label: Option<&str>) -> Option<RegistrationRule> {
    match label {
        Some("marker-slot") => Some(RegistrationRule::MarkerSlot),
        Some("snapshot-slot") => Some(RegistrationRule::SnapshotSlot),
        Some("grouped-snapshot") => Some(RegistrationRule::GroupedSnapshot),
        _ => None,
    }
}

/// Builds the summary for `step` from `ledger`.
#[must_use]
pub fn observation_summary_for_step(
    step: &ChecklistStep,
    ledger: &RegistrationLedger,
    collapsed: bool,
) -> ObservationSummaryView {
    let mut rows = Vec::new();
    let mut required_total = 0_u32;
    let mut registered_required = 0_u32;

    if step.required_markers > 0 {
        let registered = marker_count(ledger, &step.id);
        required_total = required_total.saturating_add(step.required_markers);
        registered_required =
            registered_required.saturating_add(registered.min(step.required_markers));
        rows.push(ObservationSummaryRow {
            kind: ObservationSummaryKind::Marker,
            selector_id: None,
            label: "Marker".to_owned(),
            required: step.required_markers,
            registered,
            expected_id: None,
            latest_registered: latest_marker(ledger, &step.id),
        });
    }

    for spec in &step.observations {
        let registered = count_for_spec(ledger, &step.id, spec);
        required_total = required_total.saturating_add(spec.min_count);
        registered_required = registered_required.saturating_add(registered.min(spec.min_count));
        rows.push(observation_row(&step.id, ledger, spec, registered));
    }

    ObservationSummaryView {
        step_id: step.id.clone(),
        rows,
        required_total,
        registered_required,
        collapsed,
    }
}

/// Convenience form for callers that have a step run rather than a ledger.
#[must_use]
pub fn observation_summary_from_step_run(
    step: &ChecklistStep,
    run_step: &StepRun,
    collapsed: bool,
) -> ObservationSummaryView {
    let ledger = ledger_from_step_run(&step.id, run_step);
    observation_summary_for_step(step, &ledger, collapsed)
}

fn observation_row(
    step_id: &str,
    ledger: &RegistrationLedger,
    spec: &ObservationSpec,
    registered: u32,
) -> ObservationSummaryRow {
    ObservationSummaryRow {
        kind: ObservationSummaryKind::ProbeSnapshot,
        selector_id: Some(spec.selector.clone()),
        label: "Probe snapshot".to_owned(),
        required: spec.min_count,
        registered,
        expected_id: spec.expected_id.as_ref().map(toml_value_text),
        latest_registered: latest_for_spec(ledger, step_id, spec),
    }
}

fn marker_count(ledger: &RegistrationLedger, step_id: &str) -> u32 {
    let count = ledger
        .registrations
        .iter()
        .filter(|registration| {
            registration.step_id == step_id
                && (registration.reference.kind == "marker"
                    || registration.reference.selector == "marker")
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn latest_marker(ledger: &RegistrationLedger, step_id: &str) -> Option<ObservationReference> {
    ledger
        .registrations
        .iter()
        .rev()
        .find(|registration| {
            registration.step_id == step_id
                && (registration.reference.kind == "marker"
                    || registration.reference.selector == "marker")
        })
        .map(|registration| registration.reference.clone())
}

fn count_for_spec(ledger: &RegistrationLedger, step_id: &str, spec: &ObservationSpec) -> u32 {
    let count = ledger
        .registrations
        .iter()
        .filter(|registration| {
            registration.step_id == step_id && registration_matches_spec(registration, spec)
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn latest_for_spec(
    ledger: &RegistrationLedger,
    step_id: &str,
    spec: &ObservationSpec,
) -> Option<ObservationReference> {
    ledger
        .registrations
        .iter()
        .rev()
        .find(|registration| {
            registration.step_id == step_id && registration_matches_spec(registration, spec)
        })
        .map(|registration| registration.reference.clone())
}

fn registration_matches_spec(registration: &Registration, spec: &ObservationSpec) -> bool {
    if registration.reference.selector != spec.selector {
        return false;
    }
    match &spec.expected_id {
        None => true,
        Some(expected) => serde_json::to_value(expected).is_ok_and(|expected| {
            registration.reference.records.iter().any(|record| {
                record
                    .id
                    .as_ref()
                    .is_some_and(|actual| values_equal(&expected, actual))
            })
        }),
    }
}

fn values_equal(left: &serde_json::Value, right: &serde_json::Value) -> bool {
    match (left.as_i64(), right.as_i64()) {
        (Some(left), Some(right)) => left == right,
        _ => match (left.as_u64(), right.as_u64()) {
            (Some(left), Some(right)) => left == right,
            _ => match (left.as_f64(), right.as_f64()) {
                (Some(left), Some(right)) => left.to_bits() == right.to_bits(),
                _ => left == right,
            },
        },
    }
}

fn value_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn toml_value_text(value: &toml::Value) -> String {
    match value {
        toml::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Formats a durable reference without inventing a game-produced identity.
#[must_use]
pub fn reference_text(reference: &ObservationReference) -> String {
    let is_marker = reference.kind == "marker" || reference.selector == "marker";
    if let Some(record) = reference.records.last() {
        let id = record.id.as_ref().map_or_else(
            || format!("seq {}", record.seq),
            |id| format!("id {} (seq {})", value_text(id), record.seq),
        );
        let prefix = if is_marker {
            "marker"
        } else {
            "probe snapshot"
        };
        return format!("{prefix} {id}, line {}", record.line);
    }
    if let Some(marker) = &reference.marker {
        return format!(
            "marker #{} (seq {}, line {})",
            marker.number, marker.seq, marker.line
        );
    }
    format!(
        "{} (no records)",
        if is_marker {
            "marker"
        } else {
            "probe snapshot"
        }
    )
}

/// Renders the summary and its collapsed control.
pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let Some(view) = app.observation_summary() else {
        return;
    };
    let expanded = app.observation_summary_expanded();
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        let label = if expanded {
            "Hide observation summary"
        } else {
            "Show observation summary"
        };
        if accessibility::button(ui, label).clicked() {
            app.set_observation_summary_expanded(!expanded);
        }
        if !expanded {
            theme::label(ui, view.collapsed_line());
        }
    });
    if !expanded {
        return;
    }

    ui.strong("Observation summary");
    if view.is_empty() {
        ui.label("No observations are declared for this step.");
        return;
    }
    for row in &view.rows {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.strong(&row.label);
            theme::label(ui, row.count_text());
            if row.is_optional() {
                theme::label(ui, "optional");
            }
            if let Some(expected_id) = &row.expected_id {
                theme::label(ui, format!("expected id: {expected_id}"));
            }
        });
        theme::label(
            ui,
            format!("Latest registered reference: {}", row.latest_text()),
        );
    }
}

/// Builds the summary with selector labels from the definition.
#[must_use]
pub fn observation_summary_for_definition(
    definition: &iss_logic::companion_checklist::ChecklistDefinition,
    record: &RunRecord,
    step_id: &str,
    collapsed: bool,
) -> Option<ObservationSummaryView> {
    let step = definition.steps.iter().find(|step| step.id == step_id)?;
    let ledger = ledger_from_run_record(record);
    let mut view = observation_summary_for_step(step, &ledger, collapsed);
    for row in &mut view.rows {
        if let Some(selector_id) = &row.selector_id {
            row.label = definition.selectors.get(selector_id).map_or_else(
                || format!("Probe snapshot: {selector_id}"),
                |selector| format!("Probe snapshot: {}", selector.label),
            );
        }
    }
    Some(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iss_logic::companion_checklist::{ChecklistDefinition, DefinitionId, parse_definition};
    use iss_logic::companion_run::{ObservationRecordRef, RegistrationProvenance};
    use serde_json::json;

    const DEFINITION: &str = r#"
schema = 1
name = "summary_probe"
version = 1
title = "Summary probe"
probes = ["summary_probe"]
source = "docs/testing/probe-sessions.md#summary-probe"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.snapshot]
label = "F6 snapshot"
kind = "observation"
probe = "summary_probe"
group = "none"
id_pointer = "/data/snapshot"

[[selectors.snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[[steps]]
id = "observe"
order = 10
phase = "procedure"
title = "Observe"
instruction = "Observe the synthetic state."
next_action = "Register the observations."
required_markers = 2
source = "docs/testing/probe-sessions.md#summary-probe"

[[steps.observations]]
selector = "snapshot"
min_count = 1
"#;

    fn definition() -> ChecklistDefinition {
        parse_definition("summary.toml", DEFINITION).expect("valid definition")
    }

    fn marker_reference(number: u64) -> ObservationReference {
        let mut reference =
            ObservationReference::new("20261206T150000Z-3fa2", "marker", "summary_probe", "marker");
        reference.records = vec![
            ObservationRecordRef::new(number, 1, "2026-12-06T15:00:00Z").with_id(json!(number)),
        ];
        reference.marker = Some(iss_logic::companion_run::MarkerReference::new(
            number, 1, number,
        ));
        reference
    }

    fn snapshot_reference(id: u64) -> ObservationReference {
        let mut reference = ObservationReference::new(
            "20261206T150000Z-3fa2",
            "snapshot",
            "summary_probe",
            "observation",
        );
        reference.records =
            vec![ObservationRecordRef::new(id, 2, "2026-12-06T15:00:01Z").with_id(json!(id))];
        reference
    }

    #[test]
    fn summary_uses_only_step_declarations_and_ledger_counts() {
        let definition = definition();
        let step = &definition.steps[0];
        let mut ledger = RegistrationLedger::new();
        ledger.register(
            "a-1",
            "observe",
            marker_reference(1),
            RegistrationRule::MarkerSlot,
            "2026-12-06T15:01:00Z",
        );
        ledger.register(
            "a-2",
            "observe",
            snapshot_reference(1),
            RegistrationRule::SnapshotSlot,
            "2026-12-06T15:01:01Z",
        );
        ledger.register(
            "a-3",
            "other-step",
            snapshot_reference(2),
            RegistrationRule::SnapshotSlot,
            "2026-12-06T15:01:02Z",
        );

        let view = observation_summary_for_step(step, &ledger, true);
        assert_eq!(view.rows.len(), 2);
        assert_eq!(view.rows[0].kind, ObservationSummaryKind::Marker);
        assert_eq!(view.rows[0].required, 2);
        assert_eq!(view.rows[0].registered, 1);
        assert_eq!(view.rows[1].required, 1);
        assert_eq!(view.rows[1].registered, 1);
        assert_eq!(view.required_total, 3);
        assert_eq!(view.registered_required, 2);
        assert_eq!(
            view.collapsed_line(),
            "2 of 3 required observations registered"
        );
        assert_eq!(view.rows[0].latest_text(), "marker id 1 (seq 1), line 1");
        assert_eq!(
            view.rows[1].latest_text(),
            "probe snapshot id 1 (seq 1), line 2"
        );
    }

    #[test]
    fn summary_omits_undeclared_checklist_selectors_and_empty_requirements() {
        let definition = definition();
        let step = &definition.steps[0];
        let ledger = RegistrationLedger::new();
        let view = observation_summary_for_step(step, &ledger, true);
        assert_eq!(view.rows.len(), 2);
        assert!(view.rows.iter().all(|row| row.registered == 0));
        assert_eq!(
            view.collapsed_line(),
            "0 of 3 required observations registered"
        );
        assert!(view.rows[0].latest_text().contains("none observed"));
        assert!(view.rows[1].latest_text().contains("none observed"));
        assert!(
            !view
                .expanded_lines()
                .iter()
                .any(|line| line.contains("selectors"))
        );
    }

    #[test]
    fn summary_rebuilds_from_durable_annotations() {
        let definition = definition();
        let mut record = RunRecord::new(
            "run-1",
            "20261206T150000Z-3fa2",
            DefinitionId::from_definition(&definition, DEFINITION.as_bytes()),
            "summary_probe",
            "0.1.0",
            "2026-12-06T15:00:00Z",
        );
        let mut step = StepRun::new("observe");
        let mut annotation = iss_logic::companion_run::Annotation::new(
            "a-1".to_owned(),
            "Marker".to_owned(),
            marker_reference(7),
        );
        annotation.provenance = RegistrationProvenance::AutoRegistered;
        annotation.rule = Some("marker-slot".to_owned());
        step.add_annotation(annotation);
        record.steps.push(step);

        let ledger = ledger_from_run_record(&record);
        assert_eq!(ledger.registrations.len(), 1);
        let view = observation_summary_for_step(&definition.steps[0], &ledger, false);
        assert_eq!(view.rows[0].registered, 1);
        assert_eq!(view.rows[0].latest_text(), "marker id 7 (seq 7), line 1");
        assert!(!view.collapsed);
    }

    #[test]
    fn marker_reference_text_uses_marker_context_without_records() {
        let mut reference = marker_reference(3);
        reference.records.clear();
        assert_eq!(reference_text(&reference), "marker #3 (seq 3, line 1)");
    }
}
