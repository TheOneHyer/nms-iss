//! Current-step guidance, expected observations, and prompt display.
//!
//! This module only renders the view model. It performs no field editing,
//! annotation, screenshot import, `Cross_Check` selection, or completion action;
//! those are separate tasks. Expected observations are never copied into a
//! user UI value.

use eframe::egui;
use iss_logic::workbench_theme::{missing_evidence_label, status_label};

use crate::app::CompanionApp;
use crate::ui::accessibility;
use crate::ui::model::CurrentStepView;
use crate::ui::theme;

pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    accessibility::use_wrapping_layout(ui);
    let Some(view) = app.current_step_view() else {
        ui.heading("ISS Probe Workbench");
        ui.label(
            "Select a session and compatible checklist, then explicitly open or resume a run.",
        );
        ui.label(
            "The Workbench is read-only toward session.json and session.jsonl; it writes only its own run record and screenshot evidence.",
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
            accessibility::scroll_focused_into_view_in(ui);
        });
}

fn show_step(app: &mut CompanionApp, ui: &mut egui::Ui, view: &CurrentStepView) {
    show_heading(ui, view);
    show_instruction(ui, view);
    show_expectations(ui, view);
    crate::ui::observation_summary::show(app, ui);
    show_prompts(ui, view);
    crate::ui::screenshots::show(app, ui);
    crate::ui::editors::show(app, ui);
    crate::ui::completion::show(app, ui);
    ui.separator();
    ui.label("Navigation and new session log records never complete a step or select a Cross-check outcome.");
    show_pending_observations(app, ui);
    crate::ui::screenshot_tray::show(app, ui);
}

fn show_heading(ui: &mut egui::Ui, view: &CurrentStepView) {
    ui.heading(format!(
        "Step {}/{}: {}",
        view.number, view.total, view.title
    ));
    ui.horizontal_wrapped(|ui| {
        ui.label(format!(
            "phase: {} | step: {} of {}",
            view.phase.label, view.number, view.total
        ));
        theme::status_badge(ui, view.status);
        ui.label(format!("user status: {}", status_label(view.status)));
        ui.label(missing_evidence_label(view.readiness.required_gaps().len()));
    });
    if let Some(warning) = view.cleanup_warning {
        ui.colored_label(theme::info_color(ui.ctx()), warning);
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
    ui.strong("Expected results");
    if view.expected.is_empty() {
        ui.label("No free-text expectations are declared for this step.");
    }
    for expected in &view.expected {
        ui.label(format!("- {expected}"));
    }
}

#[allow(clippy::too_many_lines)]
fn show_pending_observations(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let pending = app.pending_observation_views();
    let current_step = app
        .active_run()
        .map_or_else(String::new, |run| run.current_step.clone());
    let step_ids = app.active_run().map_or_else(Vec::new, |run| {
        run.definition
            .steps
            .iter()
            .map(|step| step.id.clone())
            .collect()
    });

    ui.separator();
    ui.strong("Pending observations");
    if pending.is_empty() {
        ui.label("No pending observations.");
    } else {
        ui.label(format!(
            "{} observation(s) await a step assignment.",
            pending.len()
        ));
    }
    for (index, observation) in pending.iter().enumerate() {
        let key = format!(
            "pending-{index}-{}-{}",
            observation.reference.selector,
            observation
                .reference
                .records
                .iter()
                .map(|record| record.seq)
                .collect::<Vec<_>>()
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join("-")
        );
        ui.group(|ui| {
            ui.label(format!(
                "{} [{}] selector `{}`; source: {}",
                crate::ui::observation_summary::reference_text(&observation.reference),
                if observation.backlog {
                    "Backlog"
                } else {
                    "Live"
                },
                observation.reference.selector,
                observation.source_label
            ));
            ui.label(format!("Reason: {}", observation.reason));
            if let Some(step) = &observation.suggested_step {
                ui.label(format!("Suggested step: {step}"));
            }
            let selection_id = egui::Id::unique(("pending-assign", key.clone()));
            let mut selected = ui.data(|data| {
                data.get_temp::<String>(selection_id).unwrap_or_else(|| {
                    observation
                        .suggested_step
                        .clone()
                        .unwrap_or_else(|| current_step.clone())
                })
            });
            let response = egui::ComboBox::from_id_salt(selection_id)
                .selected_text(selected.clone())
                .show_ui(ui, |ui| {
                    for step_id in &step_ids {
                        ui.selectable_value(&mut selected, step_id.clone(), step_id);
                    }
                });
            let _ = accessibility::identify_enabled(
                response.response,
                ui,
                egui::Role::ComboBox,
                "Assign pending observation step",
            );
            ui.data_mut(|data| data.insert_temp(selection_id, selected.clone()));
            if accessibility::button_enabled(ui, true, "Assign pending observation").clicked()
                && let Err(error) =
                    app.assign_pending_observation(&observation.reference, &selected)
            {
                app.set_status_message(error);
            }
        });
    }

    let registrations = app
        .registration_ledger()
        .registrations()
        .iter()
        .filter(|registration| registration.step_id == current_step)
        .cloned()
        .collect::<Vec<_>>();
    if !registrations.is_empty() {
        ui.strong("Current registrations");
    }
    for registration in registrations {
        ui.group(|ui| {
            ui.label(format!(
                "{} [{}] provenance: {}{}",
                crate::ui::observation_summary::reference_text(&registration.reference),
                registration.rule.map_or("user", |rule| rule.as_str()),
                registration.provenance,
                registration
                    .rule
                    .map_or_default(|rule| format!(", rule: {rule}"))
            ));
            let selection_id = egui::Id::unique(("reassign", registration.id.clone()));
            let mut selected = ui.data(|data| {
                data.get_temp::<String>(selection_id)
                    .unwrap_or_else(|| registration.step_id.clone())
            });
            let response = egui::ComboBox::from_id_salt(selection_id)
                .selected_text(selected.clone())
                .show_ui(ui, |ui| {
                    for step_id in &step_ids {
                        ui.selectable_value(&mut selected, step_id.clone(), step_id);
                    }
                });
            let _ = accessibility::identify_enabled(
                response.response,
                ui,
                egui::Role::ComboBox,
                "Reassign registration step",
            );
            ui.data_mut(|data| data.insert_temp(selection_id, selected.clone()));
            ui.horizontal_wrapped(|ui| {
                if accessibility::button_enabled(ui, true, "Undo registration").clicked()
                    && let Err(error) = app.undo_registration(&registration.reference, None)
                {
                    app.set_status_message(error);
                }
                if accessibility::button_enabled(ui, true, "Reassign registration").clicked()
                    && let Err(error) = app.reassign_registration(
                        &registration.reference,
                        &selected,
                        Some("user reassignment".to_owned()),
                    )
                {
                    app.set_status_message(error);
                }
            });
        });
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
    ui.strong("Cross-check prompts");
    if view.cross_checks.is_empty() {
        ui.label("No cross-check prompt is declared for this step.");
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
