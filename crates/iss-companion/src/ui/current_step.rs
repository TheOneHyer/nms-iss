//! Current-step guidance, expected observations, and prompt display.
//!
//! This module only renders the view model. It performs no field editing,
//! annotation, screenshot import, `Cross_Check` selection, or completion action;
//! those are separate tasks. Expected observations are never copied into a
//! user UI value.

use eframe::egui;
use iss_logic::companion_view::StatusText;

use crate::app::CompanionApp;
use crate::ui::accessibility;
use crate::ui::model::{
    CurrentStepView, LatestMarkerView, LatestSnapshotView, ObservationExpectationView,
};

pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    accessibility::use_wrapping_layout(ui);
    let Some(view) = app.current_step_view() else {
        ui.heading("ISS Probe Session Companion");
        ui.label(
            "Select a session and compatible checklist, then explicitly open or resume a run.",
        );
        ui.label(
            "The Companion is read-only toward session.json and session.jsonl; it writes only its own Run_Record and screenshot evidence.",
        );
        crate::ui::completion::show_review(app, ui);
        crate::ui::completion::show_recovery(app, ui);
        return;
    };
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            crate::ui::completion::show_access(app, ui);
            show_step(app, ui, &view);
        });
}

fn show_step(app: &mut CompanionApp, ui: &mut egui::Ui, view: &CurrentStepView) {
    show_heading(ui, view);
    show_instruction(ui, view);
    show_expectations(ui, view);
    show_prompts(ui, view);
    crate::ui::screenshots::show(app, ui);
    crate::ui::editors::show(app, ui);
    crate::ui::completion::show(app, ui);
    ui.separator();
    ui.label("Navigation and new Session_Log records never complete a step or select a Cross_Check outcome.");
}

fn show_heading(ui: &mut egui::Ui, view: &CurrentStepView) {
    ui.heading(format!(
        "Step {}/{}: {}",
        view.number, view.total, view.title
    ));
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("phase: {}", view.phase.label));
        let status = StatusText::from_completion(view.status);
        ui.label(format!("user status: {}", status.display_text()));
        ui.label(format!(
            "evidence gaps: {} (required {})",
            view.readiness.gaps.len(),
            view.readiness.required_gaps().len()
        ));
    });
    if let Some(warning) = view.cleanup_warning {
        ui.colored_label(egui::Color32::LIGHT_BLUE, warning);
        ui.label(format!(
            "Persistence order: {}",
            view.phase.sequence_label()
        ));
    }
}

fn show_instruction(ui: &mut egui::Ui, view: &CurrentStepView) {
    ui.separator();
    ui.strong("Instruction");
    ui.label(&view.instruction);
    ui.add_space(4.0);
    ui.strong("Next action");
    ui.label(&view.next_action);
}

fn show_expectations(ui: &mut egui::Ui, view: &CurrentStepView) {
    ui.separator();
    ui.strong("Expected observations");
    if view.expected.is_empty() {
        ui.label("No free-text expectations are declared for this step.");
    }
    for expected in &view.expected {
        ui.label(format!("- {expected}"));
    }

    ui.add_space(4.0);
    ui.strong("Marker requirement and latest game-produced Marker");
    ui.label(format!(
        "Required Markers in step evidence: {}; observed: {}. Latest raw marker is independent of step evidence.",
        view.required_markers, view.observed_markers
    ));
    show_marker(ui, &view.latest_marker);

    ui.add_space(4.0);
    ui.strong("Probe_Snapshot expectations");
    if view.observations.is_empty() {
        ui.label("No Probe_Snapshot is required by this step.");
    }
    for observation in &view.observations {
        show_observation(ui, observation);
    }
    if let Some(snapshot) = &view.supplemental_snapshot {
        ui.add_space(4.0);
        ui.strong("Latest checklist-level Probe_Snapshot");
        show_snapshot(ui, snapshot);
    }
}

fn show_prompts(ui: &mut egui::Ui, view: &CurrentStepView) {
    ui.separator();
    ui.strong("Source anchors");
    ui.label("Checklist definition:");
    ui.monospace(&view.checklist_source);
    ui.label("Current step:");
    ui.monospace(&view.source_anchor);

    ui.separator();
    ui.strong("Screenshot prompts");
    if view.screenshots.is_empty() {
        ui.label("No screenshot prompt is declared for this step.");
    }
    for prompt in &view.screenshots {
        ui.label(format!(
            "{} [{}] {}",
            prompt.id,
            if prompt.required {
                "required"
            } else {
                "optional"
            },
            prompt.prompt
        ));
        ui.label(format!("Association: {}", prompt.association_label));
    }

    ui.separator();
    ui.strong("Cross_Check prompts");
    if view.cross_checks.is_empty() {
        ui.label("No Cross_Check prompt is declared for this step.");
    }
    for prompt in &view.cross_checks {
        ui.label(format!(
            "{} [{}] Game UI: {}",
            prompt.id,
            if prompt.required_reference {
                "reference required"
            } else {
                "reference optional"
            },
            prompt.ui_prompt
        ));
        ui.label(format!("Probe: {}", prompt.probe_prompt));
        ui.label(format!(
            "Selector: {}; value pointer: {}; choices: {}",
            prompt.selector_label,
            prompt.value_pointer,
            prompt.outcomes.join(", ")
        ));
    }
}

fn show_observation(ui: &mut egui::Ui, observation: &ObservationExpectationView) {
    ui.add_space(4.0);
    ui.strong(&observation.selector_label);
    ui.label(format!(
        "selector: {}; minimum records: {}; expected id: {}; latest: {}; expected-id check: {}",
        observation.selector_id,
        observation.min_count,
        observation
            .expected_id
            .as_deref()
            .unwrap_or("none declared"),
        observation.count_status,
        observation.expected_id_status
    ));
    show_snapshot(ui, &observation.latest);
}

fn show_marker(ui: &mut egui::Ui, marker: &LatestMarkerView) {
    if !marker.observed {
        ui.label("none observed");
        return;
    }
    ui.label(format!(
        "{} | kind: {} | Probe: {} | seq: {} | line: {} | time: {}",
        marker.status_text,
        marker.kind,
        marker.probe,
        marker
            .seq
            .map_or_else(|| "<none>".to_owned(), |seq| seq.to_string()),
        marker
            .line
            .map_or_else(|| "<none>".to_owned(), |line| line.to_string()),
        marker.timestamp
    ));
}

fn show_snapshot(ui: &mut egui::Ui, snapshot: &LatestSnapshotView) {
    if !snapshot.observed {
        ui.label(format!(
            "{} [{}]: none observed",
            snapshot.selector_label, snapshot.selector_id
        ));
        return;
    }
    ui.label(format!(
        "{} [{}]: {} | kind: {} | Probe: {}",
        snapshot.selector_label,
        snapshot.selector_id,
        snapshot.status_text,
        snapshot.kind,
        snapshot.probe
    ));
    if let Some(group) = &snapshot.group_value {
        ui.label(format!("Group/window: {group}"));
    }
    if let Some(marker) = &snapshot.marker {
        ui.label(format!("Interval {marker}"));
    }
    if snapshot.layout_unverified {
        ui.colored_label(
            egui::Color32::YELLOW,
            "layout_unverified: evidence limitation, not a verified layout",
        );
    }
    for record in &snapshot.records {
        let id = record.id.as_deref().unwrap_or("<no id>");
        let context = if record.context.is_empty() {
            "<no context>".to_owned()
        } else {
            record
                .context
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        ui.label(format!(
            "seq {} line {} time {} id {} context {}",
            record.seq, record.line, record.timestamp, id, context
        ));
    }
}
