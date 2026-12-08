//! Navigable step list with non-color status and gap counts.

use eframe::egui;

use crate::app::CompanionApp;
use crate::ui::accessibility;
use crate::ui::model::{StepRow, step_rows};

pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    ui.separator();
    ui.strong("Steps");
    let Some(run) = app.active_run() else {
        ui.label("Open a checklist run to see its ordered steps.");
        return;
    };
    let rows = step_rows(&run.definition, &run.record, &run.current_step);
    let current_index = rows.iter().position(|row| row.is_current);

    ui.horizontal_wrapped(|ui| {
        let previous = current_index.and_then(|index| index.checked_sub(1));
        if accessibility::button_enabled(ui, previous.is_some(), "Previous step").clicked() {
            let _ = app.previous_step();
        }
        let next = current_index.and_then(|index| {
            let next = index + 1;
            (next < rows.len()).then_some(next)
        });
        if accessibility::button_enabled(ui, next.is_some(), "Next step").clicked() {
            let _ = app.next_step();
        }
        if let Some(index) = current_index {
            ui.label(format!("Current position: {}/{}", index + 1, rows.len()));
        }
    });
    ui.label(
        "Navigation never completes a step; select Revisit to move without deleting evidence.",
    );

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut previous_phase = None;
            for row in &rows {
                if previous_phase != Some(row.phase.phase) {
                    show_phase_heading(row, ui);
                    previous_phase = Some(row.phase.phase);
                }
                show_row(app, row, ui);
            }
        });
}

fn show_phase_heading(row: &StepRow, ui: &mut egui::Ui) {
    ui.add_space(6.0);
    if row.phase.is_persistence {
        ui.colored_label(
            egui::Color32::LIGHT_BLUE,
            format!(
                "FINAL PERSISTENCE ({}/4): {}",
                row.phase.persistence_position.unwrap_or_default(),
                row.phase.label
            ),
        );
    } else {
        ui.strong(format!("{} steps", row.phase.label));
    }
}

fn show_row(app: &mut CompanionApp, row: &StepRow, ui: &mut egui::Ui) {
    let marker = if row.is_current { ">" } else { " " };
    ui.horizontal_wrapped(|ui| {
        ui.monospace(marker);
        let label = format!(
            "{} {} {}. {} [{}] status={} gaps={} required={}{}",
            row.status_symbol,
            if row.is_current { "current" } else { "" },
            row.number,
            row.title,
            row.phase.label,
            row.status_text(),
            row.gap_count,
            row.required_gap_count,
            if row.ready { ", ready" } else { "" },
        );
        ui.label(label);
        let revisit = accessibility::button(ui, "Revisit");
        let revisit = accessibility::identify_enabled(
            revisit,
            ui,
            egui::Role::Button,
            format!("Revisit step {}: {}", row.number, row.title),
        );
        if revisit.clicked() {
            let _ = app.navigate_to_step(&row.step_id);
        }
    });
}
