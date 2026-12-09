//! Session selector and compatible checklist controls.
//!
//! The session list is read-only. Selecting a session does not create a
//! `Session_Directory` or a `Run_Record`; the user must explicitly open/resume a
//! checklist run.

use eframe::egui;

use crate::app::CompanionApp;
use crate::session_io::SessionEntry;
use crate::ui::accessibility::{self};
use crate::ui::theme;
use eframe::egui::Role;

pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    accessibility::use_wrapping_layout(ui);
    ui.horizontal_wrapped(|ui| {
        ui.strong("Session");
        let selected_label = app
            .selected_entry()
            .map_or_else(|| "Select a session... ".to_owned(), session_label);
        let combo_width = ui.available_width().clamp(200.0, 520.0);
        let response = egui::ComboBox::from_id_salt("session-selector")
            .selected_text(selected_label)
            .width(combo_width)
            .show_ui(ui, |ui| {
                let entries = app.catalog().entries().to_vec();
                if entries.is_empty() {
                    ui.label("No Session_Directories found.");
                }
                for entry in entries {
                    let label = session_choice_label(&entry);
                    if ui
                        .selectable_label(
                            app.selected_directory() == Some(&entry.directory_name),
                            label,
                        )
                        .clicked()
                    {
                        let _ = app.select_session(&entry.directory_name);
                    }
                }
            });
        let _ = accessibility::identify_enabled(response.response, ui, Role::ComboBox, "Session");
        if accessibility::button(ui, "Refresh sessions").clicked() {
            app.refresh_catalog();
        }
        if accessibility::button(ui, "Open folder...").clicked() {
            app.pick_session_directory();
        }
    });

    if !app.catalog().root_available() {
        ui.label(
            "The configured probes/output root is missing or unreadable. The Companion does not create it.",
        );
    }
    if let Some(error) = app.catalog().error() {
        ui.colored_label(theme::error_color(ui.ctx()), error.to_string());
    }
    if let Some(message) = app.status_message() {
        ui.colored_label(theme::error_color(ui.ctx()), message);
    }

    if let Some(entry) = app.selected_entry().cloned() {
        let session_dir = app.selected_session_dir();
        show_identity(&entry, session_dir.as_deref(), ui);
        show_checklist_choice(app, &entry, ui);
    } else {
        ui.label("Select an existing Probe_Session to review its identity and checklist.");
    }
}

fn session_label(entry: &SessionEntry) -> String {
    format!("{} [{}]", entry.directory_name, entry.state.as_str())
}

fn session_choice_label(entry: &SessionEntry) -> String {
    let header = entry.header.as_ref();
    let probes = if entry.loaded_probes.is_empty() {
        header.map_or_else(
            || "<none>".to_owned(),
            |header| {
                if header.probes.is_empty() {
                    "<none>".to_owned()
                } else {
                    header.probes.join(", ")
                }
            },
        )
    } else {
        entry.loaded_probes.join(", ")
    };
    let start = entry.start_time().unwrap_or("<unknown start>");
    let build = entry
        .metadata
        .as_ref()
        .map(|metadata| metadata.game_build.as_str())
        .or_else(|| header.map(|header| header.game_build.as_str()))
        .unwrap_or("<unavailable>");
    let nmspy = entry
        .metadata
        .as_ref()
        .map(|metadata| metadata.nmspy.as_str())
        .or_else(|| header.map(|header| header.nmspy.as_str()))
        .unwrap_or("<unavailable>");
    let mismatch = entry
        .metadata
        .as_ref()
        .map(|metadata| metadata.build_mismatch)
        .or_else(|| header.map(|header| header.build_mismatch))
        .map_or(
            "<unavailable>",
            |mismatch| if mismatch { "yes" } else { "no" },
        );
    format!(
        "{}\n  state: {} | started: {}\n  Probes: {} | Game_Build: {} | nmspy: {} | Build_Mismatch: {}",
        entry.directory_name,
        entry.state.as_str(),
        start,
        probes,
        build,
        nmspy,
        mismatch
    )
}

fn show_identity(entry: &SessionEntry, session_dir: Option<&str>, ui: &mut egui::Ui) {
    let identity = crate::ui::model::SessionIdentityView::from_entry(
        entry,
        session_dir.unwrap_or("<unavailable>"),
    );
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.strong("Identity / integrity");
        ui.label(format!("session state: {}", identity.state_text));
    });
    egui::Grid::new("session-identity-grid")
        .num_columns(2)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            for value in &identity.values {
                ui.label(&value.label);
                ui.label(&value.value);
                ui.end_row();
                if let Some(note) = &value.note {
                    ui.label("");
                    ui.small(note);
                    ui.end_row();
                }
            }
        });
    if identity.has_identity_problem() {
        ui.colored_label(
            theme::error_color(ui.ctx()),
            "Session identity or metadata needs review; evidence is not merged.",
        );
        for mismatch in &identity.identity_mismatches {
            ui.colored_label(theme::error_color(ui.ctx()), mismatch);
        }
        for error in &identity.metadata_errors {
            ui.colored_label(theme::error_color(ui.ctx()), error);
        }
        if let Some(error) = &identity.header_error {
            ui.colored_label(theme::error_color(ui.ctx()), error);
        }
        for mismatch in &identity.header_mismatches {
            ui.colored_label(theme::error_color(ui.ctx()), mismatch);
        }
    }
}

fn show_checklist_choice(app: &mut CompanionApp, entry: &SessionEntry, ui: &mut egui::Ui) {
    ui.separator();
    ui.strong("Checklist");
    if accessibility::button(ui, "Review existing Run_Records").clicked()
        && let Err(error) = app.review_existing_runs()
    {
        app.set_status_message(error);
    }
    if entry.compatible_checklists.is_empty() {
        ui.label("No compatible Checklist_Definition is available for this session.");
        if !entry.unsupported_probes.is_empty() {
            ui.label(format!(
                "Unsupported Probes: {}",
                entry.unsupported_probes.join(", ")
            ));
        }
        return;
    }

    let current_name = app.draft().checklist_name.clone();
    let names = entry
        .compatible_checklists
        .iter()
        .map(|checklist| checklist.name.clone())
        .collect::<Vec<_>>();
    let mut chosen_name = current_name.clone();
    let response = egui::ComboBox::from_id_salt("checklist-selector")
        .selected_text(
            current_name
                .as_deref()
                .unwrap_or("Select a compatible checklist"),
        )
        .show_ui(ui, |ui| {
            for name in &names {
                ui.selectable_value(&mut chosen_name, Some(name.clone()), name);
            }
        });
    let _ = accessibility::identify_enabled(
        response.response,
        ui,
        Role::ComboBox,
        "Compatible checklist",
    );
    if chosen_name != current_name
        && let Some(name) = chosen_name
    {
        app.set_checklist_choice(&name);
    }

    let eligible = app.eligible_probes_for_draft();
    if eligible.len() > 1 {
        let current_probe = app.draft().probe.clone();
        let mut chosen_probe = current_probe.clone();
        let response = egui::ComboBox::from_id_salt("probe-selector")
            .selected_text(current_probe.as_deref().unwrap_or("Select Probe context"))
            .show_ui(ui, |ui| {
                for probe in &eligible {
                    ui.selectable_value(&mut chosen_probe, Some(probe.clone()), probe);
                }
            });
        let _ =
            accessibility::identify_enabled(response.response, ui, Role::ComboBox, "Probe context");
        if chosen_probe != current_probe
            && let Some(probe) = chosen_probe
        {
            app.set_probe_choice(&probe);
        }
    } else if let Some(probe) = eligible.first() {
        ui.label(format!("Probe context: {probe}"));
    }

    if entry.loaded_probes.len() > 1 {
        ui.label("Multi-Probe session: an explicit compatible checklist selection is required.");
    }
    if entry.state.is_read_only() {
        ui.colored_label(
            theme::error_color(ui.ctx()),
            "This session state is read-only; no new Run_Record can be opened.",
        );
        return;
    }

    let ready = app.draft().checklist_name.is_some()
        && (app.draft().probe.is_some() || eligible.len() == 1);
    if accessibility::button_enabled(ui, ready, "Open / resume checklist run").clicked() {
        app.open_selected_run();
    }
}
