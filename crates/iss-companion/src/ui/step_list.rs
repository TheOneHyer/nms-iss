//! Navigable step list with non-color status and gap counts.
//!
//! Each step is one selectable row. The row owns the only selection target,
//! paints a vector `Status_Badge`, shows the step number and title, and puts the
//! plain-language status and missing-evidence count on a second line. There
//! are no inline row buttons: selecting anywhere on the row navigates.

use eframe::egui::{self, CornerRadius, Role, Sense, Shape, Vec2, WidgetInfo};
use iss_logic::workbench_theme::{BadgeShape, missing_evidence_label, status_label};

use crate::app::CompanionApp;
use crate::ui::accessibility;
use crate::ui::model::{StepRow, step_rows};
use crate::ui::theme;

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
        "Navigation never completes a step. Select a step row to move without deleting evidence.",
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
            accessibility::scroll_focused_into_view_in(ui);
        });
}

fn show_phase_heading(row: &StepRow, ui: &mut egui::Ui) {
    ui.add_space(6.0);
    if row.phase.is_persistence {
        ui.colored_label(
            theme::info_color(ui.ctx()),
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
    let background = ui.painter().add(Shape::Noop);
    let content = ui
        .scope(|ui| {
            ui.set_min_width(ui.available_width());
            ui.add_space(2.0);
            ui.horizontal_top(|ui| {
                let (badge_rect, _) =
                    ui.allocate_exact_size(Vec2::splat(theme::BADGE_SIZE), Sense::hover());
                theme::paint_badge(
                    ui.painter(),
                    badge_rect,
                    BadgeShape::for_status(row.status),
                    theme::badge_color(ui.ctx()),
                );
                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("{}. {}", row.number, row.title));
                        if row.is_current {
                            ui.strong("current");
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        theme::label(ui, format!("Status: {}", status_label(row.status)));
                        theme::label(ui, missing_evidence_label(row.required_gap_count));
                    });
                });
            });
            ui.add_space(2.0);
        })
        .response;

    let rect = content.rect;
    let id = ui.make_persistent_id(("step-row", &row.step_id));
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| {
        WidgetInfo::labeled(
            Role::Button,
            true,
            format!("Revisit step {}: {}", row.number, row.title),
        )
    });
    accessibility::focus_outline(ui, &response);

    let fill = if row.is_current {
        ui.visuals().selection.bg_fill
    } else if response.hovered() {
        ui.visuals().widgets.hovered.bg_fill
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().set(
        background,
        Shape::rect_filled(rect, CornerRadius::same(4), fill),
    );

    let activate_by_keyboard = response.has_focus()
        && ui.input(|input| {
            input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
        });
    if response.clicked() || activate_by_keyboard {
        let _ = app.navigate_to_step(&row.step_id);
    }
}
