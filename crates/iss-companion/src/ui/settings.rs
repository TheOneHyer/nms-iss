//! Workbench settings view.
//!
//! Exposes the appearance settings owned by this task: Light, Dark, or System
//! theme; text size from 100 to 200 percent in 10 percent steps; normal or
//! wide text spacing; and the UI/monospace font files currently in use. The
//! values are persisted through the Workbench state store, so a malformed or
//! unavailable state directory never gets overwritten.

use eframe::egui;
use iss_logic::workbench_state::{
    LogPlacement, MAX_LOG_VIEWER_SIZE_PERCENT, MAX_TEXT_SIZE_PERCENT, MIN_LOG_VIEWER_SIZE_PERCENT,
    MIN_TEXT_SIZE_PERCENT, Spacing, TEXT_SIZE_STEP_PERCENT, WorkbenchSettings,
};
use iss_logic::workbench_theme::Theme;

use crate::app::CompanionApp;
use crate::ui::accessibility;
use crate::ui::theme;

/// Renders the collapsed settings area. Every change is an explicit user
/// action; the current settings are applied on the next frame by
/// [`crate::ui::theme::apply`].
pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let settings = app.workbench_settings().clone();
    let mut choices = SettingsChoices::default();
    let settings_available = app.pipeline().is_some();

    egui::CollapsingHeader::new("Settings")
        .id_salt("workbench-settings")
        .default_open(false)
        .show(ui, |ui| {
            if !settings_available {
                ui.label(
                    "Workbench settings are unavailable; the defaults are in use and changes cannot be saved.",
                );
            }
            ui.add_enabled_ui(settings_available, |ui| {
                show_appearance(ui, &settings, &mut choices);
            });
            ui.separator();
            show_screenshot_sources(app, ui, settings_available);
            ui.separator();
            show_fonts(app, ui);
        });

    apply_choices(app, &choices);
}

#[derive(Debug, Default)]
struct SettingsChoices {
    theme: Option<Theme>,
    text_size: Option<u16>,
    spacing: Option<Spacing>,
    log_placement: Option<LogPlacement>,
    log_size: Option<u16>,
}

#[allow(clippy::too_many_lines)]
fn show_appearance(ui: &mut egui::Ui, settings: &WorkbenchSettings, choices: &mut SettingsChoices) {
    theme::label(ui, "Theme");
    ui.horizontal_wrapped(|ui| {
        for candidate in Theme::ALL {
            let label = theme::theme_label(candidate);
            let response = ui.radio(settings.theme == candidate, label);
            let response = accessibility::identify_enabled(
                response,
                ui,
                egui::Role::RadioButton,
                format!("Theme {label}"),
            );
            if response.clicked() {
                choices.theme = Some(candidate);
            }
        }
    });

    theme::label(ui, "Text size");
    ui.horizontal_wrapped(|ui| {
        if accessibility::button_enabled(
            ui,
            settings.text_size_percent > MIN_TEXT_SIZE_PERCENT,
            "Decrease text size",
        )
        .clicked()
        {
            choices.text_size = settings
                .text_size_percent
                .checked_sub(TEXT_SIZE_STEP_PERCENT);
        }
        theme::label(
            ui,
            format!(
                "{}% (body font at least 15 logical points at 100%)",
                settings.text_size_percent
            ),
        );
        if accessibility::button_enabled(
            ui,
            settings.text_size_percent < MAX_TEXT_SIZE_PERCENT,
            "Increase text size",
        )
        .clicked()
        {
            choices.text_size = settings
                .text_size_percent
                .checked_add(TEXT_SIZE_STEP_PERCENT);
        }
    });

    theme::label(ui, "Text spacing");
    ui.horizontal_wrapped(|ui| {
        for candidate in Spacing::ALL {
            let label = theme::spacing_label(candidate);
            let response = ui.radio(settings.spacing == candidate, label);
            let response = accessibility::identify_enabled(
                response,
                ui,
                egui::Role::RadioButton,
                format!("Text spacing {label}"),
            );
            if response.clicked() {
                choices.spacing = Some(candidate);
            }
        }
    });

    theme::label(ui, "Log viewer placement");
    ui.horizontal_wrapped(|ui| {
        for candidate in LogPlacement::ALL {
            let label = match candidate {
                LogPlacement::Right => "Right",
                LogPlacement::Bottom => "Bottom",
            };
            let response = ui.radio(settings.log_viewer.placement == candidate, label);
            let response = accessibility::identify_enabled(
                response,
                ui,
                egui::Role::RadioButton,
                format!("Log viewer placement {label}"),
            );
            if response.clicked() {
                choices.log_placement = Some(candidate);
            }
        }
    });

    theme::label(ui, "Log viewer size");
    ui.horizontal_wrapped(|ui| {
        if accessibility::button_enabled(
            ui,
            settings.log_viewer.size_percent > MIN_LOG_VIEWER_SIZE_PERCENT,
            "Decrease log viewer size",
        )
        .clicked()
        {
            choices.log_size = settings
                .log_viewer
                .size_percent
                .checked_sub(5)
                .map(|percent| percent.max(MIN_LOG_VIEWER_SIZE_PERCENT));
        }
        theme::label(
            ui,
            format!(
                "{}% of the available {} dock",
                settings.log_viewer.size_percent,
                settings.log_viewer.placement.as_str()
            ),
        );
        if accessibility::button_enabled(
            ui,
            settings.log_viewer.size_percent < MAX_LOG_VIEWER_SIZE_PERCENT,
            "Increase log viewer size",
        )
        .clicked()
        {
            choices.log_size = settings
                .log_viewer
                .size_percent
                .checked_add(5)
                .map(|percent| percent.min(MAX_LOG_VIEWER_SIZE_PERCENT));
        }
    });
}

fn show_screenshot_sources(app: &mut CompanionApp, ui: &mut egui::Ui, available: bool) {
    theme::label(ui, "Screenshot source folders");
    if let Some(error) = app.screenshot_settings_error() {
        ui.colored_label(theme::error_color(ui.ctx()), error);
    }
    ui.add_enabled_ui(available, |ui| {
        if accessibility::button(ui, "Discover screenshot folders").clicked()
            && let Err(error) = app.discover_screenshot_source_candidates()
        {
            app.set_status_message(error);
        }
        let discovered = app.discovered_screenshot_sources().to_vec();
        for source in discovered {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} ({:?})", source.path.display(), source.kind));
                if accessibility::button(ui, "Add discovered screenshot folder").clicked()
                    && let Err(error) = app.add_screenshot_source(source.path.clone(), source.kind)
                {
                    app.set_status_message(error);
                }
            });
        }
        let custom_id = egui::Id::unique("custom-screenshot-folder");
        let mut custom = ui
            .data(|data| data.get_temp::<String>(custom_id))
            .unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            ui.label("Custom folder:");
            let response = ui.text_edit_singleline(&mut custom);
            let _ = accessibility::identify_enabled(
                response,
                ui,
                egui::Role::TextInput,
                "Custom screenshot folder path",
            );
            ui.data_mut(|data| data.insert_temp(custom_id, custom.clone()));
            if accessibility::button(ui, "Add custom screenshot folder").clicked() {
                match app.add_screenshot_source(
                    custom.clone(),
                    iss_logic::companion_run::ScreenshotSourceKind::UserFolder,
                ) {
                    Ok(()) => {
                        ui.data_mut(|data| data.insert_temp(custom_id, String::new()));
                    }
                    Err(error) => app.set_status_message(error),
                }
            }
        });
        for status in app.screenshot_source_statuses() {
            ui.group(|ui| {
                let mut enabled = status.source.enabled;
                let label = format!(
                    "{} [{}]{}",
                    status.source.path.display(),
                    status.availability.as_str(),
                    status
                        .availability
                        .reason()
                        .map_or_else(String::new, |reason| format!(": {reason}"))
                );
                if ui.checkbox(&mut enabled, label).changed()
                    && let Err(error) =
                        app.set_screenshot_source_enabled(status.source.path.clone(), enabled)
                {
                    app.set_status_message(error);
                }
                ui.horizontal_wrapped(|ui| {
                    if accessibility::button_enabled(
                        ui,
                        status.source.enabled && status.availability.is_watchable(),
                        "Open screenshot folder",
                    )
                    .clicked()
                        && let Err(error) =
                            app.open_screenshot_source_folder(status.source.path.clone())
                    {
                        app.set_status_message(error);
                    }
                    if accessibility::button(ui, "Remove screenshot folder").clicked()
                        && let Err(error) = app.remove_screenshot_source(status.source.path.clone())
                    {
                        app.set_status_message(error);
                    }
                });
            });
        }
    });
}

fn show_fonts(app: &mut CompanionApp, ui: &mut egui::Ui) {
    theme::label(ui, "Fonts in use");
    if accessibility::button(ui, "Rediscover fonts").clicked() {
        app.refresh_fonts();
    }
    for font in app.font_set().iter() {
        theme::label(ui, format!("{}: {}", font.role, font.display_name()));
    }
    if let Some(error) = app.screenshot_settings_error() {
        ui.colored_label(theme::error_color(ui.ctx()), error);
    }
}

fn apply_choices(app: &mut CompanionApp, choices: &SettingsChoices) {
    if let Some(theme_choice) = choices.theme
        && let Err(error) = app.set_theme_choice(theme_choice)
    {
        app.set_status_message(error);
    }
    if let Some(percent) = choices.text_size
        && let Err(error) = app.set_text_size_percent(percent)
    {
        app.set_status_message(error);
    }
    if let Some(spacing) = choices.spacing
        && let Err(error) = app.set_spacing(spacing)
    {
        app.set_status_message(error);
    }
    if let Some(placement) = choices.log_placement
        && let Err(error) = app.set_log_viewer_placement(placement)
    {
        app.set_status_message(error);
    }
    if let Some(percent) = choices.log_size
        && let Err(error) = app.set_log_viewer_size_percent(percent)
    {
        app.set_status_message(error);
    }
}
