//! Read-only `Screenshot_Tray`.
//!
//! The tray renders candidates discovered by the one-second watcher. It never
//! opens a folder, requests focus, or attaches a file by itself. A candidate
//! is copied only after the user activates Attach; the explicit clipboard and
//! file-picker imports remain available in the existing screenshot panel.

use eframe::egui;

use crate::app::CompanionApp;
use crate::screenshots::watch::{CandidateStatus, ScreenshotCandidate};
use crate::ui::{accessibility, theme};

/// One tray candidate row.
#[derive(Debug, Clone, PartialEq)]
pub struct TrayCandidateView {
    pub id: String,
    pub file_name: String,
    pub folder: String,
    pub captured_at: String,
    pub status: CandidateStatus,
    pub suggestion_count: usize,
    pub suggested_step: Option<String>,
    pub attach_enabled: bool,
    pub user_changed_suggestion: bool,
}

/// The `Screenshot_Tray` view model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScreenshotTrayView {
    pub candidates: Vec<TrayCandidateView>,
    pub source_statuses: Vec<String>,
}

/// Builds the tray view from the app's watcher state.
#[must_use]
pub fn tray_view(app: &CompanionApp) -> ScreenshotTrayView {
    let candidates = app
        .screenshot_candidates()
        .into_iter()
        .map(|candidate| candidate_view(&candidate))
        .collect();
    let source_statuses = app
        .screenshot_source_statuses()
        .into_iter()
        .map(|status| {
            format!(
                "{}: {}{}",
                status.source.path.display(),
                status.availability.as_str(),
                status
                    .availability
                    .reason()
                    .map_or_else(String::new, |reason| format!(" ({reason})"))
            )
        })
        .collect();
    ScreenshotTrayView {
        candidates,
        source_statuses,
    }
}

fn candidate_view(candidate: &ScreenshotCandidate) -> TrayCandidateView {
    TrayCandidateView {
        id: candidate.id.clone(),
        file_name: candidate.file_name().to_owned(),
        folder: candidate.folder.display().to_string(),
        captured_at: candidate.captured_at.clone(),
        status: candidate.status,
        suggestion_count: candidate.suggestions.len(),
        suggested_step: candidate.suggested_step.clone(),
        attach_enabled: candidate.attach_enabled(),
        user_changed_suggestion: candidate.user_changed_suggestion,
    }
}

/// Renders the `Screenshot_Tray`.
pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    accessibility::use_wrapping_layout(ui);
    ui.separator();
    ui.strong("Screenshot tray");
    let view = tray_view(app);
    if view.candidates.is_empty() {
        ui.label("No new screenshot candidates. Watching never requests focus or opens a folder.");
        return;
    }
    for candidate in &view.candidates {
        ui.group(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(&candidate.file_name);
                ui.label(format!("folder: {}", candidate.folder));
                ui.label(format!("captured: {}", candidate.captured_at));
                if candidate.user_changed_suggestion {
                    ui.label("suggestion changed by user");
                }
            });
            match app.screenshot_candidate_texture(ui.ctx(), &candidate.id) {
                Ok(texture) => {
                    let size = texture.resolution_vec2();
                    let scale = (160.0 / size.x.max(1.0)).min(90.0 / size.y.max(1.0));
                    let response = ui.image((texture.id(), size * scale));
                    let _ = accessibility::identify_enabled(
                        response,
                        ui,
                        egui::Role::Image,
                        format!("Screenshot preview: {}", candidate.file_name),
                    );
                }
                Err(error) => {
                    ui.colored_label(theme::error_color(ui.ctx()), error);
                }
            }
            if let Some(step) = &candidate.suggested_step {
                ui.label(format!("Suggested step: {step}"));
            }
            if candidate.suggestion_count > 1 {
                ui.label("Choose one suggested step, screenshot prompt, and observation:");
                let full = app.screenshot_candidate(&candidate.id);
                if let Some(full) = full {
                    for (index, suggestion) in full.suggestions.iter().enumerate() {
                        let selected = full.selected_step.as_deref()
                            == Some(suggestion.step_id.as_str())
                            && full.selected_prompt_id.as_deref()
                                == Some(suggestion.prompt_id.as_str())
                            && full.selected_reference.as_ref() == Some(&suggestion.reference);
                        let label = format!(
                            "Use suggestion {} for step {} ({})",
                            index + 1,
                            suggestion.step_id,
                            suggestion.prompt_id
                        );
                        let response = ui.selectable_label(selected, label.clone());
                        let response = accessibility::identify_enabled(
                            response,
                            ui,
                            egui::Role::Button,
                            label,
                        );
                        if response.clicked()
                            && let Err(error) =
                                app.select_screenshot_candidate_suggestion(&candidate.id, index)
                        {
                            app.set_status_message(error);
                        }
                    }
                }
            } else if candidate.suggestion_count == 0 {
                ui.label("No unique suggestion; choose the observation from the log first.");
            }
            ui.horizontal_wrapped(|ui| {
                if accessibility::button_enabled(
                    ui,
                    candidate.attach_enabled,
                    "Attach screenshot candidate",
                )
                .clicked()
                    && let Err(error) = app.attach_screenshot_candidate(&candidate.id)
                {
                    app.set_status_message(error);
                }
                if accessibility::button_enabled(ui, true, "Dismiss screenshot candidate").clicked()
                    && let Err(error) = app.dismiss_screenshot_candidate(&candidate.id)
                {
                    app.set_status_message(error);
                }
                if accessibility::button_enabled(ui, true, "Open screenshot folder").clicked()
                    && let Err(error) = app.open_screenshot_candidate_folder(&candidate.id)
                {
                    app.set_status_message(error);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_tray_is_empty() {
        assert_eq!(
            ScreenshotTrayView::default().candidates,
            [] as [TrayCandidateView; 0]
        );
    }
}
