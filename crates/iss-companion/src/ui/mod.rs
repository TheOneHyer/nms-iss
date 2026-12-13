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
pub mod observation_summary;
pub mod pipeline;
pub mod screenshot_tray;
pub mod screenshots;
pub mod session_selector;
pub mod settings;
pub mod status_bar;
pub mod step_list;
pub mod theme;

use eframe::egui;
use iss_logic::workbench_state::LogPlacement;

use crate::app::CompanionApp;

/// Width below which the window uses the single-column tab layout.
pub const SINGLE_COLUMN_BREAKPOINT: f32 = 720.0;

/// Tabs shown in the single-column layout, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WorkbenchTab {
    #[default]
    Prepare,
    Steps,
    CurrentStep,
    Log,
}

impl WorkbenchTab {
    pub const ALL: [Self; 4] = [Self::Prepare, Self::Steps, Self::CurrentStep, Self::Log];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Prepare => "Prepare",
            Self::Steps => "Steps",
            Self::CurrentStep => "Current step",
            Self::Log => "Log",
        }
    }

    #[must_use]
    pub const fn accessible_name(self) -> &'static str {
        match self {
            Self::Prepare => "Prepare tab",
            Self::Steps => "Steps tab",
            Self::CurrentStep => "Current step tab",
            Self::Log => "Log tab",
        }
    }
}

/// True when the available logical width requires the single-column layout.
#[must_use]
pub fn is_single_column(available_width: f32) -> bool {
    available_width < SINGLE_COLUMN_BREAKPOINT
}

/// Draws the session/identity header, step list, current-step guidance, and
/// live log. Panel sizes are logical points so they follow the native scale
/// factor; all essential content is inside a scrolling region.
pub fn render(app: &mut CompanionApp, ui: &mut egui::Ui) {
    app.apply_theme(ui.ctx());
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

    if is_single_column(available_width) {
        render_single_column(app, ui, available_height);
        return;
    }

    let left_width = (available_width * 0.28).clamp(240.0, 420.0);
    let log_settings = app.workbench_settings().log_viewer.clone();
    let log_size_percent = log_view::effective_size_percent(ui.ctx(), log_settings.size_percent);

    egui::Panel::top("status-bar")
        .resizable(false)
        .show(ui, |ui| {
            accessibility::use_wrapping_layout(ui);
            status_bar::show(app, ui);
        });
    // Prepare and Steps share one full-height left column so both lists get
    // vertical room. A draggable divider splits the column between them.
    egui::Panel::left("workbench-sidebar")
        .default_size(left_width)
        .min_size(200.0)
        .max_size((available_width * 0.4).max(210.0))
        .resizable(true)
        .show(ui, |ui| {
            accessibility::use_wrapping_layout(ui);
            let column_height = ui.available_height().max(1.0);
            egui::Panel::top("prepare-pane")
                .default_size((column_height * 0.45).max(120.0))
                .min_size(80.0)
                .max_size((column_height - 120.0).max(100.0))
                .resizable(true)
                .show(ui, |ui| {
                    accessibility::use_wrapping_layout(ui);
                    egui::ScrollArea::vertical()
                        .id_salt("prepare-scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            accessibility::use_wrapping_layout(ui);
                            ui.strong("Prepare");
                            pipeline::show(app, ui);
                            session_selector::show(app, ui);
                            settings::show(app, ui);
                            accessibility::scroll_focused_into_view_in(ui);
                        });
                });
            step_list::show(app, ui);
        });

    match log_settings.placement {
        LogPlacement::Right => {
            let right_width = (available_width * f32::from(log_size_percent) / 100.0)
                .clamp(150.0, available_width);
            egui::Panel::right("live-log-right")
                .exact_size(right_width)
                .resizable(false)
                .show(ui, |ui| {
                    accessibility::use_wrapping_layout(ui);
                    log_view::show(app, ui);
                });
        }
        LogPlacement::Bottom => {
            let bottom_height = (available_height * f32::from(log_size_percent) / 100.0)
                .clamp(120.0, available_height);
            egui::Panel::bottom("live-log-bottom")
                .exact_size(bottom_height)
                .resizable(false)
                .show(ui, |ui| {
                    accessibility::use_wrapping_layout(ui);
                    log_view::show(app, ui);
                });
        }
    }

    egui::CentralPanel::default().show(ui, |ui| {
        accessibility::use_wrapping_layout(ui);
        current_step::show(app, ui);
    });
}

/// Single-column reflow: the same status bar followed by Prepare, Steps,
/// Current step, and Log tabs. Only the selected tab is rendered, so no
/// off-tab control can receive focus.
fn render_single_column(app: &mut CompanionApp, ui: &mut egui::Ui, available_height: f32) {
    egui::Panel::top("status-bar")
        .resizable(false)
        .show(ui, |ui| {
            accessibility::use_wrapping_layout(ui);
            status_bar::show(app, ui);
        });
    egui::Panel::top("workbench-tabs")
        .resizable(false)
        .show(ui, |ui| {
            accessibility::use_wrapping_layout(ui);
            ui.horizontal_wrapped(|ui| {
                for tab in WorkbenchTab::ALL {
                    let selected = app.narrow_tab() == tab;
                    let response = ui.selectable_label(selected, tab.label());
                    let response = accessibility::identify_enabled(
                        response,
                        ui,
                        egui::Role::Button,
                        tab.accessible_name(),
                    );
                    if response.clicked() {
                        app.set_narrow_tab(tab);
                    }
                }
            });
        });
    egui::CentralPanel::default().show(ui, |ui| {
        accessibility::use_wrapping_layout(ui);
        match app.narrow_tab() {
            WorkbenchTab::Prepare => {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        accessibility::use_wrapping_layout(ui);
                        ui.heading("Prepare");
                        pipeline::show(app, ui);
                        session_selector::show(app, ui);
                        settings::show(app, ui);
                        accessibility::scroll_focused_into_view_in(ui);
                    });
            }
            WorkbenchTab::Steps => step_list::show(app, ui),
            WorkbenchTab::CurrentStep => current_step::show(app, ui),
            WorkbenchTab::Log => {
                ui.set_max_height(available_height);
                log_view::show(app, ui);
            }
        }
    });
}
