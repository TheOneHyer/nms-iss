//! Explicit screenshot import, association, preview, and retry controls.
//!
//! Clipboard access occurs only in the `Paste screenshot` button handler, and
//! the native picker opens only from `Choose image file...`. Both paths call
//! the same `RunStore` importer and save the resulting evidence through the
//! atomic `Run_Record` store. This module performs no filesystem writes.

use eframe::egui::{self, Role, WidgetInfo};
use iss_logic::companion_run::{ObservationReference, ScreenshotFormat};

use crate::app::CompanionApp;
use crate::ui::accessibility;
use crate::ui::editors::reference_summary;
use crate::ui::theme;

/// One selectable screenshot prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenshotPromptChoice {
    pub id: String,
    pub prompt: String,
    pub association_label: String,
    pub required: bool,
    pub selected: bool,
}

/// One existing `Marker/Probe_Snapshot` association candidate.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenshotReferenceChoice {
    pub index: usize,
    pub label: String,
    pub reference: ObservationReference,
}

/// One saved screenshot and its durable/save-status display state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedScreenshotView {
    pub id: String,
    pub relative_path: String,
    pub prompt_id: Option<String>,
    pub reference_text: String,
    pub caption: String,
    pub caption_dirty: bool,
    pub source: String,
    pub source_modified_at: Option<String>,
    pub imported_at: String,
    pub format: ScreenshotFormat,
    pub byte_length: u64,
    pub save_status: String,
    pub saved: bool,
}

/// One failed import and the explicit retry source, when still available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenshotFailureView {
    pub id: String,
    pub prompt_id: Option<String>,
    pub at: String,
    pub reason: String,
    pub source: String,
    pub retry_available: bool,
}

/// Complete screenshot panel state for the selected checklist step.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenshotPanelView {
    pub step_id: String,
    pub step_title: String,
    pub step_choices: Vec<(String, String)>,
    pub prompts: Vec<ScreenshotPromptChoice>,
    pub selected_prompt: Option<String>,
    pub prompt_text: String,
    pub association_label: String,
    pub references: Vec<ScreenshotReferenceChoice>,
    pub selected_reference: Option<usize>,
    pub caption: String,
    pub caption_dirty: bool,
    pub can_import: bool,
    pub blocked_reason: Option<String>,
    pub saved: Vec<SavedScreenshotView>,
    pub failures: Vec<ScreenshotFailureView>,
    pub save_status: String,
    pub error: Option<String>,
}

#[allow(clippy::too_many_lines, clippy::if_not_else)]
pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let Some(view) = app.screenshot_panel_view() else {
        return;
    };
    ui.separator();
    ui.strong("Screenshot evidence");
    ui.label(
        "Clipboard is read only after Paste screenshot. The file picker opens only after Choose image file. No screen or game capture occurs.",
    );
    ui.label(format!("Run_Record status: {}", view.save_status));
    if let Some(error) = &view.error {
        ui.colored_label(
            theme::error_color(ui.ctx()),
            format!("Screenshot failure: {error}"),
        );
    }

    ui.horizontal_wrapped(|ui| {
        ui.label("Step:");
        let mut selected_step = view.step_id.clone();
        let response = egui::ComboBox::from_id_salt("screenshot-step")
            .selected_text(format!("{} ({})", view.step_title, view.step_id))
            .show_ui(ui, |ui| {
                for (id, title) in &view.step_choices {
                    ui.selectable_value(&mut selected_step, id.clone(), title);
                }
            });
        let _ = accessibility::identify_enabled(
            response.response,
            ui,
            Role::ComboBox,
            "Screenshot step",
        );
        if selected_step != view.step_id {
            let _ = app.select_screenshot_step(&selected_step);
        }
    });

    if !view.prompts.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label("Prompt:");
            let mut selected_prompt = view.selected_prompt.clone();
            let selected_text = view
                .prompts
                .iter()
                .find(|prompt| Some(&prompt.id) == view.selected_prompt.as_ref())
                .map_or_else(
                    || "Select a screenshot prompt".to_owned(),
                    |prompt| {
                        format!(
                            "{} [{}]",
                            prompt.id,
                            if prompt.required {
                                "required"
                            } else {
                                "optional"
                            }
                        )
                    },
                );
            let response = egui::ComboBox::from_id_salt("screenshot-prompt")
                .selected_text(selected_text)
                .show_ui(ui, |ui| {
                    for prompt in &view.prompts {
                        ui.selectable_value(
                            &mut selected_prompt,
                            Some(prompt.id.clone()),
                            format!(
                                "{} [{}] {}",
                                prompt.id,
                                if prompt.required {
                                    "required"
                                } else {
                                    "optional"
                                },
                                prompt.prompt
                            ),
                        );
                    }
                });
            let _ = accessibility::identify_enabled(
                response.response,
                ui,
                Role::ComboBox,
                "Screenshot prompt",
            );
            if selected_prompt != view.selected_prompt
                && let Some(prompt_id) = selected_prompt
            {
                let _ = app.select_screenshot_prompt(&view.step_id, &prompt_id);
            }
        });
        ui.label(format!("Prompt: {}", view.prompt_text));
        ui.label(format!("Required association: {}", view.association_label));
    } else {
        ui.label("This step declares no screenshot prompt. Select another step or add one to the Checklist_Definition.");
    }

    ui.horizontal_wrapped(|ui| {
        ui.label("Observation_Reference:");
        let selected_text = view
            .selected_reference
            .and_then(|index| view.references.get(index))
            .map_or_else(
                || "Select an existing Marker/Probe_Snapshot".to_owned(),
                |choice| choice.label.clone(),
            );
        let mut selected = view.selected_reference;
        let response = egui::ComboBox::from_id_salt("screenshot-reference")
            .selected_text(selected_text)
            .show_ui(ui, |ui| {
                for choice in &view.references {
                    ui.selectable_value(&mut selected, Some(choice.index), &choice.label);
                }
            });
        let _ = accessibility::identify_enabled(
            response.response,
            ui,
            Role::ComboBox,
            "Screenshot observation reference",
        );
        if selected != view.selected_reference
            && let Some(index) = selected
        {
            let _ = app.select_screenshot_reference(&view.step_id, index);
        }
    });
    if view.references.is_empty() {
        ui.colored_label(
            theme::warning_color(ui.ctx()),
            "No existing observation is available for this prompt; screenshot import is blocked.",
        );
    }

    let mut caption = view.caption.clone();
    let response = ui.add(
        egui::TextEdit::multiline(&mut caption)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text("Optional screenshot caption"),
    );
    let response = accessibility::identify_enabled(
        response,
        ui,
        Role::MultilineTextInput,
        "Screenshot caption",
    );
    if response.changed() {
        app.set_screenshot_caption(&view.step_id, caption);
    }
    ui.horizontal_wrapped(|ui| {
        let paste = accessibility::button_enabled(ui, view.can_import, "Paste screenshot");
        paste.widget_info(|| {
            WidgetInfo::labeled(egui::Role::Button, true, "Paste screenshot from clipboard")
        });
        if paste.clicked() {
            let _ = app.paste_screenshot(&view.step_id);
        }
        let pick = accessibility::button_enabled(ui, view.can_import, "Choose image file...");
        pick.widget_info(|| {
            WidgetInfo::labeled(egui::Role::Button, true, "Choose screenshot image file")
        });
        if pick.clicked() {
            let _ = app.pick_screenshot_file(&view.step_id);
        }
        ui.label(if view.caption_dirty {
            "caption: UNSAVED"
        } else {
            "caption: saved"
        });
    });
    if let Some(reason) = &view.blocked_reason {
        ui.label(reason);
    }

    for failure in &view.failures {
        ui.group(|ui| {
            ui.colored_label(
                theme::error_color(ui.ctx()),
                format!("FAILED screenshot `{}`: {}", failure.id, failure.reason),
            );
            ui.label(format!(
                "prompt: {} | source: {} | time: {}",
                failure.prompt_id.as_deref().unwrap_or("<none>"),
                failure.source,
                failure.at
            ));
            if failure.retry_available {
                if accessibility::button(ui, "Retry screenshot with a fresh name").clicked() {
                    let _ = app.retry_screenshot_failure(&failure.id);
                }
            } else {
                ui.label("Retry by explicitly pasting or choosing the source again.");
            }
        });
    }

    for saved in &view.saved {
        ui.group(|ui| {
            ui.strong(format!(
                "Saved screenshot `{}` [{}]",
                saved.id, saved.save_status
            ));
            ui.label(format!(
                "Session_Directory-relative path: {}",
                saved.relative_path
            ));
            ui.label(format!(
                "step prompt: {} | association: {} | format: {} | bytes: {}",
                saved.prompt_id.as_deref().unwrap_or("<none>"),
                saved.reference_text,
                saved.format.as_str(),
                saved.byte_length
            ));
            ui.label(format!(
                "source: {} | imported: {}{}",
                saved.source,
                saved.imported_at,
                saved
                    .source_modified_at
                    .as_deref()
                    .map_or_else(String::new, |time| format!(" | source modified: {time}"))
            ));
            let mut caption = app.saved_screenshot_caption(&view.step_id, &saved.id);
            let response = ui.add(
                egui::TextEdit::multiline(&mut caption)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .hint_text("Screenshot caption"),
            );
            let response = accessibility::identify_enabled(
                response,
                ui,
                Role::MultilineTextInput,
                format!("Caption for screenshot {}", saved.id),
            );
            if response.changed() {
                app.set_saved_screenshot_caption(&view.step_id, &saved.id, caption);
            }
            if accessibility::button(ui, "Save screenshot caption").clicked() {
                let _ = app.save_saved_screenshot_caption(&view.step_id, &saved.id);
            }
            ui.label(if saved.caption_dirty {
                "caption: UNSAVED"
            } else {
                "caption: saved"
            });
            if saved.saved {
                match app.screenshot_texture(ui.ctx(), &saved.relative_path) {
                    Ok(texture) => {
                        let size = texture.resolution_vec2();
                        let scale = (360.0 / size.x.max(1.0)).min(240.0 / size.y.max(1.0));
                        let preview_size = egui::vec2(size.x * scale, size.y * scale);
                        ui.add(
                            egui::Image::new(&texture)
                                .fit_to_exact_size(preview_size)
                                .alt_text(format!("Screenshot preview: {}", saved.caption)),
                        );
                    }
                    Err(error) => {
                        ui.colored_label(
                            theme::error_color(ui.ctx()),
                            format!("Preview unavailable: {error}"),
                        );
                    }
                }
            } else {
                ui.label("Preview is available after the Run_Record save succeeds.");
            }
        });
    }
}

/// Compact reference text for a failed or saved screenshot.
#[must_use]
pub fn screenshot_reference_text(reference: Option<&ObservationReference>) -> String {
    reference.map_or_else(|| "unresolved".to_owned(), reference_summary)
}
