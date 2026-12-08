//! egui views for the external Companion.
//!
//! The renderers in this module are deliberately thin. View models live in
//! [`model`] and contain no egui types; app state and actions live in
//! [`crate::app`]. No view mutates a checklist step status or writes session
//! files.

pub mod accessibility;
pub mod completion;
pub mod current_step;
pub mod editors;
pub mod header;
pub mod log_view;
pub mod model;
pub mod screenshots;
pub mod session_selector;
pub mod step_list;

use eframe::egui;

use crate::app::CompanionApp;

/// Draws the session/identity header, step list, current-step guidance, and
/// live log. Panel sizes are logical points so they follow the native scale
/// factor; all essential content is inside a scrolling region.
pub fn render(app: &mut CompanionApp, ui: &mut egui::Ui) {
    accessibility::apply_focus_style(ui.ctx());
    accessibility::use_wrapping_layout(ui);
    app.sync_window_placement(ui.ctx());

    if cfg!(debug_assertions) {
        let view = app.accessibility_view();
        debug_assert!(view.all_controls_have_names());
        debug_assert!(view.focus_reaches_every_control());
        debug_assert!(view.focus_order.dialog_is_contained());
        debug_assert!(view.statuses_are_color_independent());
    }

    let content_rect = ui.ctx().content_rect();
    let available_width = content_rect.width().max(1.0);
    let available_height = content_rect.height().max(1.0);
    let header_height = (available_height * 0.45).clamp(150.0, 320.0);
    let left_width = (available_width * 0.25).clamp(190.0, 380.0);
    let right_width = (available_width * 0.27).clamp(190.0, 400.0);

    egui::Panel::top("session-header").show(ui, |ui| {
        accessibility::use_wrapping_layout(ui);
        egui::ScrollArea::vertical()
            .max_height(header_height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                accessibility::use_wrapping_layout(ui);
                session_selector::show(app, ui);
                header::show(app, ui);
            });
    });
    egui::Panel::left("step-list")
        .default_size(left_width)
        .min_size(150.0)
        .max_size((available_width * 0.36).max(160.0))
        .resizable(true)
        .show(ui, |ui| {
            accessibility::use_wrapping_layout(ui);
            step_list::show(app, ui);
        });
    egui::Panel::right("live-log")
        .default_size(right_width)
        .min_size(150.0)
        .max_size((available_width * 0.38).max(160.0))
        .resizable(true)
        .show(ui, |ui| {
            accessibility::use_wrapping_layout(ui);
            log_view::show(app, ui);
        });
    egui::CentralPanel::default().show(ui, |ui| {
        accessibility::use_wrapping_layout(ui);
        current_step::show(app, ui);
    });
}
