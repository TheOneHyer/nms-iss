//! Annotation, field, anomaly, and `Cross_Check` editors for the active step.
//!
//! Editor text lives in [`EditorState`] so tail updates and step navigation do
//! not overwrite in-progress values. Durable changes go only through
//! [`crate::app::CompanionApp`] and [`crate::run_store::RunStore`]; this module
//! performs no filesystem writes.

use eframe::egui::{self, WidgetInfo};
use iss_logic::companion_annotation::{
    ANNOTATIONS_ONLY_NOTICE, AnnotationBinding, AnnotationStep, AnnotationTarget,
    FOCUS_SCOPE_NOTICE,
};
use iss_logic::companion_checklist::{ChecklistStep, CrossCheckPrompt, FieldSource, FieldType};
use iss_logic::companion_run::{
    Anomaly, CrossCheckAssessment, CrossCheckOutcome, CrossCheckRecord, ObservationReference,
    Revision,
};
use serde_json::Value;

use crate::app::CompanionApp;
use crate::ui::accessibility;
use crate::ui::model::value_text;
use crate::ui::theme;

/// `(step id, field/prompt id)` key for an in-progress editor buffer.
pub type EditorItemKey = (String, String);

/// A text buffer whose dirty state is independent of the log tail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextDraft {
    pub text: String,
    pub dirty: bool,
}

impl TextDraft {
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            dirty: false,
        }
    }

    pub fn set(&mut self, text: String) {
        if self.text != text {
            self.text = text;
            self.dirty = true;
        }
    }

    pub fn mark_saved(&mut self) {
        self.dirty = false;
    }
}

/// User-editable `Step_Field` buffers. Metadata/log fields use their resolved
/// source value instead of these text buffers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FieldDraft {
    pub text: String,
    pub unit: String,
    pub dirty: bool,
}

impl FieldDraft {
    #[must_use]
    pub fn new(text: impl Into<String>, unit: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            unit: unit.into(),
            dirty: false,
        }
    }

    pub fn set_text(&mut self, text: String) {
        if self.text != text {
            self.text = text;
            self.dirty = true;
        }
    }

    pub fn set_unit(&mut self, unit: String) {
        if self.unit != unit {
            self.unit = unit;
            self.dirty = true;
        }
    }
}

/// In-progress `Cross_Check` values. The outcome is populated only by an
/// explicit choice (or loaded from an already-saved user choice); it is never
/// inferred from the two values.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CrossCheckDraft {
    pub ui_text: String,
    pub discrepancy_note: String,
    pub outcome: Option<CrossCheckOutcome>,
    pub probe_value: Option<Value>,
    pub probe_reference: Option<ObservationReference>,
    pub probe_error: Option<String>,
    pub dirty: bool,
}

impl CrossCheckDraft {
    #[must_use]
    pub fn from_record(record: &CrossCheckRecord) -> Self {
        Self {
            ui_text: record.ui_value.as_ref().map_or_default(value_text),
            discrepancy_note: record.discrepancy_note.clone().unwrap_or_default(),
            outcome: record.outcome,
            probe_value: record.probe_value.clone(),
            probe_reference: record.reference.clone(),
            probe_error: None,
            dirty: false,
        }
    }
}

/// Editable anomaly fields. `editing_id` is `None` for a new anomaly and the
/// stable evidence id while correcting an existing one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnomalyDraft {
    pub initialized: bool,
    pub editing_id: Option<String>,
    pub at: String,
    pub step_id: String,
    pub description: String,
    pub effect_on_coverage: String,
    pub reference: Option<ObservationReference>,
    pub resolved: bool,
    pub correction_reason: String,
    pub error: Option<String>,
    pub dirty: bool,
}

impl AnomalyDraft {
    #[must_use]
    pub fn new_for_step(step_id: impl Into<String>, at: impl Into<String>) -> Self {
        Self {
            initialized: true,
            editing_id: None,
            at: at.into(),
            step_id: step_id.into(),
            description: String::new(),
            effect_on_coverage: String::new(),
            reference: None,
            resolved: false,
            correction_reason: String::new(),
            error: None,
            dirty: false,
        }
    }

    #[must_use]
    pub fn from_anomaly(step_id: impl Into<String>, anomaly: &Anomaly) -> Self {
        Self {
            initialized: true,
            editing_id: Some(anomaly.id.clone()),
            at: anomaly.at.clone(),
            step_id: step_id.into(),
            description: anomaly.description.clone(),
            effect_on_coverage: anomaly.effect_on_coverage.clone(),
            reference: anomaly.reference.clone(),
            resolved: anomaly.resolved,
            correction_reason: String::new(),
            error: None,
            dirty: false,
        }
    }
}

/// Whether an annotation dialog creates a new label or revises an existing
/// stable annotation id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotationDialogMode {
    Create,
    Edit { annotation_id: String },
}

/// Refresh-then-confirm state for one `Marker/Probe_Snapshot` annotation.
#[derive(Debug, Clone, PartialEq)]
pub struct AnnotationDialog {
    pub mode: AnnotationDialogMode,
    pub action: AnnotationBinding,
    pub step: AnnotationStep,
    /// `None` when the refreshed log has no eligible game-produced target.
    pub proposal: Option<AnnotationProposalAlias>,
    /// The target shown before the mandatory refresh, when there was one.
    pub previous: Option<AnnotationTarget>,
    /// Plausible targets. More than one requires explicit selection or an
    /// unresolved association; the dialog never silently picks one.
    pub candidates: Vec<AnnotationTarget>,
    pub selected_candidate: Option<usize>,
    pub label: String,
    pub message: Option<String>,
}

/// Alias kept local to the UI so the dialog does not expose gate internals.
pub type AnnotationProposalAlias = iss_logic::companion_annotation::AnnotationProposal;

impl AnnotationDialog {
    #[must_use]
    pub fn can_confirm(&self) -> bool {
        if self.label.trim().is_empty() {
            return false;
        }
        if self.candidates.is_empty() {
            return self.proposal.is_some();
        }
        self.selected_candidate
            .is_some_and(|index| index < self.candidates.len())
    }

    #[must_use]
    pub fn can_leave_unresolved(&self) -> bool {
        !self.candidates.is_empty() && !self.label.trim().is_empty()
    }

    #[must_use]
    pub fn is_changed_target(&self) -> bool {
        self.previous.is_some()
    }
}

/// All in-progress editor values for the eframe app.
#[derive(Debug, Clone, Default)]
pub struct EditorState {
    pub notes: std::collections::BTreeMap<String, TextDraft>,
    pub fields: std::collections::BTreeMap<EditorItemKey, FieldDraft>,
    pub not_covered: std::collections::BTreeMap<String, TextDraft>,
    pub cross_checks: std::collections::BTreeMap<EditorItemKey, CrossCheckDraft>,
    pub anomaly: AnomalyDraft,
    pub annotation: Option<AnnotationDialog>,
    /// Caption for a new screenshot import, keyed by checklist step id.
    pub screenshot_captions: std::collections::BTreeMap<String, TextDraft>,
    /// Caption corrections for saved screenshot evidence.
    pub saved_screenshot_captions: std::collections::BTreeMap<EditorItemKey, TextDraft>,
    /// Explicit reason for a step `complete-with-gaps` action.
    pub step_completion_reasons: std::collections::BTreeMap<String, TextDraft>,
    /// Explicit reason for a run `completed-with-gaps` action.
    pub run_completion_reason: TextDraft,
}

impl EditorState {
    /// True when any visible editor has a value that has not been saved.
    #[must_use]
    pub fn has_unsaved_changes(&self) -> bool {
        self.notes.values().any(|draft| draft.dirty)
            || self.fields.values().any(|draft| draft.dirty)
            || self.not_covered.values().any(|draft| draft.dirty)
            || self.cross_checks.values().any(|draft| draft.dirty)
            || self.anomaly.dirty
            || self.annotation.is_some()
            || self.screenshot_captions.values().any(|draft| draft.dirty)
            || self
                .saved_screenshot_captions
                .values()
                .any(|draft| draft.dirty)
            || self
                .step_completion_reasons
                .values()
                .any(|draft| draft.dirty)
            || self.run_completion_reason.dirty
    }
}

/// Display/validation state for one definition-declared `Step_Field`.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq)]
pub struct FieldEditorView {
    pub field_id: String,
    pub label: String,
    pub field_type: FieldType,
    pub required: bool,
    pub source: FieldSource,
    pub help: String,
    pub unit: Option<String>,
    pub allowed: Vec<String>,
    pub text: String,
    pub unit_text: String,
    pub saved_value: Option<Value>,
    pub provenance: iss_logic::companion_run::Provenance,
    pub reference: Option<ObservationReference>,
    pub layout_unverified: bool,
    pub errors: Vec<String>,
    pub valid: bool,
    pub dirty: bool,
}

impl FieldEditorView {
    #[must_use]
    pub fn source_label(&self) -> String {
        match &self.source {
            FieldSource::User => "user-observed (entered or explicitly confirmed)".to_owned(),
            FieldSource::Metadata => "Session_Metadata-derived".to_owned(),
            FieldSource::Log => "Session_Log-derived".to_owned(),
            FieldSource::Pipeline { pipeline_step, .. } => {
                format!("Pipeline_Evidence-derived ({pipeline_step})")
            }
            FieldSource::Checker { .. } => "Probe_Output_Checker-derived".to_owned(),
        }
    }
}

/// Display/edit state for one `Cross_Check` prompt.
#[derive(Debug, Clone, PartialEq)]
pub struct CrossCheckEditorView {
    pub prompt: CrossCheckPrompt,
    pub ui_text: String,
    pub probe_value_text: Option<String>,
    pub reference: Option<ObservationReference>,
    pub observation_state: String,
    pub layout_unverified: bool,
    pub outcome: Option<CrossCheckOutcome>,
    pub discrepancy_note: String,
    pub probe_error: Option<String>,
    pub assessment: CrossCheckAssessment,
    pub dirty: bool,
    pub saved: bool,
}

/// Display/edit state for the anomaly editor.
#[derive(Debug, Clone, PartialEq)]
pub struct AnomalyEditorView {
    pub draft: AnomalyDraft,
    pub steps: Vec<(String, String)>,
    pub references: Vec<(String, ObservationReference)>,
    pub existing: Vec<(String, Anomaly)>,
}

/// Renders all task-10.3 editors for the current step.
pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let Some(run) = app.active_run() else {
        return;
    };
    let Some(step) = run
        .definition
        .steps
        .iter()
        .find(|step| step.id == run.current_step)
        .cloned()
    else {
        return;
    };

    show_annotation_actions(app, ui, &step);
    show_notes(app, ui, &step.id);
    show_fields(app, ui, &step);
    show_not_covered(app, ui, &step);
    show_cross_checks(app, ui, &step);
    show_anomalies(app, ui, &step);
    show_revisions(app, ui, &step);
    show_annotation_dialog(app, ui);
}

fn show_annotation_actions(app: &mut CompanionApp, ui: &mut egui::Ui, step: &ChecklistStep) {
    ui.separator();
    ui.strong("Marker / Probe_Snapshot annotation");
    ui.label(ANNOTATIONS_ONLY_NOTICE);
    ui.label(FOCUS_SCOPE_NOTICE);
    ui.label(crate::ui::pipeline::APP_LOCAL_REGISTRATION_NOTICE);

    let Some(run) = app.active_run() else {
        return;
    };
    let keys = crate::platform::AppLocalKeys::from_definition(&run.definition);
    let actions = keys.bindings().actions().to_vec();
    for action in &actions {
        ui.horizontal_wrapped(|ui| {
            let response = accessibility::button(ui, action.button_text());
            response.widget_info(|| {
                WidgetInfo::labeled(
                    egui::Role::Button,
                    true,
                    format!("{}, step {}", action.accessible_name(), step.title),
                )
            });
            if response.clicked() {
                app.begin_annotation_action(&action.id);
            }
            ui.label(action.scope_text());
        });
    }
    if actions.is_empty() {
        ui.label("This checklist declares no annotation actions.");
    }

    let saved = app
        .active_run()
        .and_then(|run| run.record.step(&step.id))
        .map_or_else(Vec::new, |step| step.annotations.clone());
    if saved.is_empty() {
        ui.label("No annotations saved for this step.");
    } else {
        ui.strong("Saved annotations (current values)");
        for annotation in saved {
            ui.group(|ui| {
                ui.label(format!(
                    "`{}`: {}{}{}",
                    annotation.id,
                    annotation.label,
                    if annotation.reference.is_empty() {
                        " [unresolved association]"
                    } else {
                        ""
                    },
                    if annotation.superseded.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " ({} superseded value(s) retained)",
                            annotation.superseded.len()
                        )
                    }
                ));
                ui.small(format!(
                    "Reference: {}",
                    reference_summary(&annotation.reference)
                ));
                if accessibility::button(ui, "Edit annotation").clicked() {
                    app.begin_edit_annotation(&step.id, &annotation.id);
                }
            });
        }
    }
}

fn show_notes(app: &mut CompanionApp, ui: &mut egui::Ui, step_id: &str) {
    ui.separator();
    ui.strong("Per-step notes");
    let mut text = app.notes_editor_text(step_id);
    let response = ui.add(
        egui::TextEdit::multiline(&mut text)
            .id_salt(("step-notes", step_id))
            .desired_rows(4)
            .desired_width(f32::INFINITY)
            .hint_text("Notes for this checklist step"),
    );
    let response = accessibility::text_input_with_ui(
        ui,
        response,
        egui::Role::MultilineTextInput,
        "Per-step notes",
    );
    if response.changed() {
        app.set_notes_editor_text(step_id, text);
    }
    ui.horizontal_wrapped(|ui| {
        let dirty = app.notes_editor_dirty(step_id);
        if accessibility::button_enabled(ui, dirty, "Save notes").clicked() {
            let _ = app.save_notes(step_id);
        }
        ui.label(if dirty {
            "notes: UNSAVED"
        } else {
            "notes: saved"
        });
    });
}

fn show_fields(app: &mut CompanionApp, ui: &mut egui::Ui, step: &ChecklistStep) {
    ui.separator();
    ui.strong("Step fields");
    if step.fields.is_empty() {
        ui.label("This step declares no Step_Fields.");
        return;
    }
    let views = app.field_editor_views(&step.id);
    for view in views {
        ui.group(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(&view.label);
                ui.label(format!(
                    "[{}]{}",
                    field_type_label(view.field_type),
                    if view.required { ", required" } else { "" }
                ));
            });
            ui.label(format!("Provenance: {}", view.source_label()));
            ui.label(&view.help);
            if !view.allowed.is_empty() {
                ui.label(format!("Allowed values: {}", view.allowed.join(", ")));
            }

            if view.source == FieldSource::User {
                let mut text = app.field_editor_text(&step.id, &view.field_id);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .hint_text(&view.label)
                        .desired_width(f32::INFINITY),
                );
                let response = accessibility::text_input_with_ui(
                    ui,
                    response,
                    egui::Role::TextInput,
                    format!(
                        "{}{} field",
                        view.label,
                        if view.required { " (required)" } else { "" }
                    ),
                );
                if response.changed() {
                    app.set_field_editor_text(&step.id, &view.field_id, text);
                }
                if view.unit.is_some() {
                    let mut unit = app.field_editor_unit(&step.id, &view.field_id);
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut unit)
                            .hint_text("unit")
                            .desired_width(f32::INFINITY),
                    );
                    let response = accessibility::text_input_with_ui(
                        ui,
                        response,
                        egui::Role::TextInput,
                        format!("{} unit", view.label),
                    );
                    if response.changed() {
                        app.set_field_editor_unit(&step.id, &view.field_id, unit);
                    }
                }
            } else {
                ui.monospace(if view.text.is_empty() {
                    "<no source value>"
                } else {
                    &view.text
                });
                if view.layout_unverified {
                    ui.colored_label(
                        theme::warning_color(ui.ctx()),
                        "layout_unverified: evidence limitation, not a verified layout",
                    );
                }
            }

            ui.horizontal_wrapped(|ui| {
                if accessibility::button(ui, "Save field").clicked() {
                    let _ = app.save_field(&step.id, &view.field_id);
                }
                ui.label(if view.dirty {
                    "field: UNSAVED"
                } else {
                    "field: saved"
                });
            });
            for error in &view.errors {
                ui.colored_label(theme::error_color(ui.ctx()), format!("Validation: {error}"));
            }
            if let Some(reference) = &view.reference {
                ui.small(format!(
                    "Source reference: {}",
                    reference_summary(reference)
                ));
            }
        });
    }
}

fn show_not_covered(app: &mut CompanionApp, ui: &mut egui::Ui, step: &ChecklistStep) {
    if !step.allow_not_covered {
        return;
    }
    ui.separator();
    ui.strong("Not-covered reason");
    ui.label("A not-covered outcome is a gap, not a successful observation.");
    let mut reason = app.not_covered_editor_text(&step.id);
    let response = ui.add(
        egui::TextEdit::multiline(&mut reason)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text("Required reason when this step is not covered"),
    );
    let response = accessibility::text_input_with_ui(
        ui,
        response,
        egui::Role::MultilineTextInput,
        "Not-covered reason",
    );
    if response.changed() {
        app.set_not_covered_editor_text(&step.id, reason);
    }
    ui.horizontal_wrapped(|ui| {
        let dirty = app.not_covered_editor_dirty(&step.id);
        if accessibility::button_enabled(ui, dirty, "Save not-covered reason").clicked() {
            let _ = app.save_not_covered_reason(&step.id);
        }
        ui.label(if dirty {
            "not-covered reason: UNSAVED"
        } else {
            "not-covered reason: saved"
        });
    });
    if app.not_covered_editor_text(&step.id).trim().is_empty() {
        ui.colored_label(
            theme::error_color(ui.ctx()),
            "Validation: a not-covered reason is required.",
        );
    }
}

#[allow(clippy::too_many_lines)]
fn show_cross_checks(app: &mut CompanionApp, ui: &mut egui::Ui, step: &ChecklistStep) {
    if step.cross_checks.is_empty() {
        return;
    }
    ui.separator();
    ui.strong("Cross_Checks");
    ui.label("The Companion never selects an outcome; choose match, mismatch, unresolved, or not-observed explicitly.");

    for view in app.cross_check_editor_views(&step.id) {
        let prompt_id = view.prompt.id.clone();
        ui.group(|ui| {
            ui.strong(format!("Cross_Check `{prompt_id}`"));
            ui.label(format!("Game UI prompt: {}", view.prompt.ui_prompt));
            ui.label(format!("Probe prompt: {}", view.prompt.probe_prompt));
            ui.label(format!("Observation state: {}", view.observation_state));
            if view.layout_unverified {
                ui.colored_label(
                    theme::warning_color(ui.ctx()),
                    "layout_unverified: evidence limitation, not a verified layout",
                );
            }
            if let Some(error) = &view.probe_error {
                ui.colored_label(
                    theme::error_color(ui.ctx()),
                    format!("Probe value: {error}"),
                );
            }
            ui.label(format!(
                "Probe value: {}",
                view.probe_value_text.as_deref().unwrap_or("<none>")
            ));
            if let Some(reference) = &view.reference {
                ui.small(format!("Observation: {}", reference_summary(reference)));
            }

            let mut ui_text = view.ui_text.clone();
            let response = ui.add(
                egui::TextEdit::singleline(&mut ui_text)
                    .hint_text("Game UI value (user-observed)")
                    .desired_width(f32::INFINITY),
            );
            let response = accessibility::text_input_with_ui(
                ui,
                response,
                egui::Role::TextInput,
                format!("Cross_Check {prompt_id} game UI value"),
            );
            if response.changed() {
                app.set_cross_check_ui_text(&step.id, &prompt_id, ui_text);
            }

            let mut note = view.discrepancy_note.clone();
            let response = ui.add(
                egui::TextEdit::multiline(&mut note)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .hint_text("Discrepancy note (kept visible with the values)"),
            );
            let response = accessibility::text_input_with_ui(
                ui,
                response,
                egui::Role::MultilineTextInput,
                format!("Cross_Check {prompt_id} discrepancy note"),
            );
            if response.changed() {
                app.set_cross_check_discrepancy_note(&step.id, &prompt_id, note);
            }

            ui.horizontal_wrapped(|ui| {
                ui.label("Explicit outcome:");
                for choice in &view.prompt.outcomes {
                    let Some(outcome) = CrossCheckOutcome::parse(choice) else {
                        continue;
                    };
                    let selected = view.outcome == Some(outcome);
                    let marker = if selected { "[x]" } else { "[ ]" };
                    let response = ui
                        .selectable_label(selected, format!("{marker} {}", outcome.as_str()))
                        .on_hover_text("Select this user-observed outcome; it is never inferred");
                    response.widget_info(|| {
                        WidgetInfo::labeled(
                            egui::Role::RadioButton,
                            true,
                            format!(
                                "Cross_Check {prompt_id} outcome {}: {}",
                                outcome.as_str(),
                                if selected { "selected" } else { "not selected" }
                            ),
                        )
                    });
                    if response.clicked() {
                        app.set_cross_check_outcome(&step.id, &prompt_id, outcome);
                    }
                }
                if view.outcome.is_none() {
                    ui.label("no outcome selected");
                }
            });

            ui.horizontal_wrapped(|ui| {
                if accessibility::button(ui, "Refresh probe value").clicked() {
                    app.refresh_cross_check_probe(&step.id, &prompt_id);
                }
                if accessibility::button(ui, "Save Cross_Check").clicked() {
                    let _ = app.save_cross_check(&step.id, &prompt_id);
                }
                ui.label(if view.dirty {
                    "Cross_Check: UNSAVED"
                } else if view.saved {
                    "Cross_Check: saved"
                } else {
                    "Cross_Check: not saved"
                });
            });

            if view.assessment.values_differ == Some(true) {
                ui.colored_label(
                    theme::warning_color(ui.ctx()),
                    "The two values differ; the discrepancy remains visible regardless of outcome.",
                );
            }
            for gap in &view.assessment.gaps {
                ui.colored_label(
                    theme::warning_color(ui.ctx()),
                    format!("Evidence gap: {gap}"),
                );
            }
        });
    }
}

#[allow(clippy::too_many_lines)]
fn show_anomalies(app: &mut CompanionApp, ui: &mut egui::Ui, step: &ChecklistStep) {
    ui.separator();
    ui.strong("Anomalies");
    ui.label("Record unexpected behavior with its timestamp, step, optional observation reference, description, and effect on evidence coverage.");

    let view = app.anomaly_editor_view();
    for (owner_step, anomaly) in &view.existing {
        ui.group(|ui| {
            ui.strong(format!(
                "Anomaly `{}` on step `{owner_step}`{}",
                anomaly.id,
                if anomaly.resolved { " (resolved)" } else { "" }
            ));
            ui.label(format!("Time: {}", anomaly.at));
            ui.label(format!("Description: {}", anomaly.description));
            ui.label(format!(
                "Effect on evidence coverage: {}",
                anomaly.effect_on_coverage
            ));
            if let Some(reference) = &anomaly.reference {
                ui.small(format!("Reference: {}", reference_summary(reference)));
            }
            if accessibility::button(ui, "Edit anomaly").clicked() {
                app.begin_anomaly_edit(owner_step, &anomaly.id);
            }
        });
    }

    ui.group(|ui| {
        ui.strong(if view.draft.editing_id.is_some() {
            "Edit anomaly"
        } else {
            "New anomaly"
        });
        let mut at = view.draft.at.clone();
        let response = ui.add(
            egui::TextEdit::singleline(&mut at)
                .hint_text("RFC 3339 timestamp")
                .desired_width(f32::INFINITY),
        );
        let response = accessibility::text_input_with_ui(
            ui,
            response,
            egui::Role::TextInput,
            "Anomaly timestamp",
        );
        if response.changed() {
            app.set_anomaly_timestamp(at);
        }

        let mut selected_step = view.draft.step_id.clone();
        let response = egui::ComboBox::from_id_salt(("anomaly-step", step.id.as_str()))
            .selected_text(
                view.steps
                    .iter()
                    .find(|(id, _)| *id == selected_step)
                    .map_or_else(|| selected_step.clone(), |(_, title)| title.clone()),
            )
            .show_ui(ui, |ui| {
                for (id, title) in &view.steps {
                    ui.selectable_value(&mut selected_step, id.clone(), title);
                }
            });
        let _ = accessibility::identify_enabled(
            response.response,
            ui,
            egui::Role::ComboBox,
            "Anomaly checklist step",
        );
        if selected_step != view.draft.step_id {
            app.set_anomaly_step(selected_step);
        }

        let mut description = view.draft.description.clone();
        let response = ui.add(
            egui::TextEdit::multiline(&mut description)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text("What was unexpected?"),
        );
        let response = accessibility::text_input_with_ui(
            ui,
            response,
            egui::Role::MultilineTextInput,
            "Anomaly description",
        );
        if response.changed() {
            app.set_anomaly_description(description);
        }
        let mut effect = view.draft.effect_on_coverage.clone();
        let response = ui.add(
            egui::TextEdit::multiline(&mut effect)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text("Effect on evidence coverage"),
        );
        let response = accessibility::text_input_with_ui(
            ui,
            response,
            egui::Role::MultilineTextInput,
            "Anomaly effect on evidence coverage",
        );
        if response.changed() {
            app.set_anomaly_effect(effect);
        }

        let mut reference = view.draft.reference.clone();
        let selected_reference = reference
            .as_ref()
            .map_or_else(|| "none".to_owned(), reference_summary);
        let response = egui::ComboBox::from_id_salt(("anomaly-reference", step.id.as_str()))
            .selected_text(selected_reference)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut reference, None, "none");
                for (label, candidate) in &view.references {
                    ui.selectable_value(&mut reference, Some(candidate.clone()), label);
                }
            });
        let _ = accessibility::identify_enabled(
            response.response,
            ui,
            egui::Role::ComboBox,
            "Anomaly observation reference",
        );
        if reference != view.draft.reference {
            app.set_anomaly_reference(reference);
        }

        let mut resolved = view.draft.resolved;
        let response = ui.checkbox(&mut resolved, "Resolved");
        let response =
            accessibility::identify_enabled(response, ui, egui::Role::CheckBox, "Anomaly resolved");
        if response.changed() {
            app.set_anomaly_resolved(resolved);
        }
        if view.draft.editing_id.is_some() {
            let mut reason = view.draft.correction_reason.clone();
            let response = ui.add(
                egui::TextEdit::singleline(&mut reason)
                    .hint_text("Optional correction reason")
                    .desired_width(f32::INFINITY),
            );
            let response = accessibility::text_input_with_ui(
                ui,
                response,
                egui::Role::TextInput,
                "Anomaly correction reason",
            );
            if response.changed() {
                app.set_anomaly_correction_reason(reason);
            }
        }
        if let Some(error) = &view.draft.error {
            ui.colored_label(theme::error_color(ui.ctx()), format!("Validation: {error}"));
        }
        ui.horizontal_wrapped(|ui| {
            if accessibility::button(ui, "Save anomaly").clicked() {
                let _ = app.save_anomaly();
            }
            if view.draft.editing_id.is_some() && accessibility::button(ui, "Cancel edit").clicked()
            {
                app.reset_anomaly_editor();
            }
            ui.label(if view.draft.dirty {
                "anomaly: UNSAVED"
            } else {
                "anomaly: saved"
            });
        });
    });
}

fn show_revisions(app: &mut CompanionApp, ui: &mut egui::Ui, step: &ChecklistStep) {
    let Some(run) = app.active_run() else {
        return;
    };
    let Some(step_run) = run.record.step(&step.id) else {
        return;
    };
    ui.separator();
    egui::CollapsingHeader::new("Revision history")
        .default_open(false)
        .show(ui, |ui| {
            show_revision_group(ui, "step status / notes / not-covered", &step_run.revisions);
            for (field_id, field) in &step_run.fields {
                show_revision_group(ui, &format!("field `{field_id}`"), &field.revisions);
            }
            for annotation in &step_run.annotations {
                show_revision_group(
                    ui,
                    &format!("annotation `{}`: {}", annotation.id, annotation.label),
                    &annotation.revisions,
                );
                if !annotation.superseded.is_empty() {
                    ui.label(format!(
                        "Superseded values retained: {}",
                        annotation.superseded.len()
                    ));
                }
            }
            for cross_check in &step_run.cross_checks {
                show_revision_group(
                    ui,
                    &format!("Cross_Check `{}`", cross_check.prompt_id),
                    &cross_check.revisions,
                );
            }
            for anomaly in &step_run.anomalies {
                show_revision_group(ui, &format!("anomaly `{}`", anomaly.id), &anomaly.revisions);
            }
        });
}

fn show_revision_group(ui: &mut egui::Ui, title: &str, revisions: &[Revision]) {
    if revisions.is_empty() {
        return;
    }
    ui.label(format!("{title}: {} revision(s)", revisions.len()));
    for revision in revisions {
        ui.label(format!(
            "- {} previous={} new={}{}",
            revision.at,
            revision.previous,
            revision.new,
            revision
                .reason
                .as_deref()
                .map_or_else(String::new, |reason| format!(" reason={reason}"))
        ));
    }
}

#[allow(clippy::too_many_lines)]
fn show_annotation_dialog(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let Some(dialog) = app.annotation_dialog() else {
        return;
    };
    let mut label = dialog.label.clone();
    let mut selected = dialog.selected_candidate;
    let mut confirm = false;
    let mut unresolved = false;
    let mut cancel = false;
    let focus_pending = app.take_annotation_dialog_focus_request();

    let title = match &dialog.mode {
        AnnotationDialogMode::Create => "Confirm annotation",
        AnnotationDialogMode::Edit { .. } => "Revise annotation",
    };
    let modal = egui::Modal::new(egui::Id::unique("annotation-dialog")).show(ui.ctx(), |ui| {
        accessibility::use_wrapping_layout(ui);
        ui.set_max_width(620.0);
        ui.heading(title);
        ui.label(format!(
            "Current step: {} ({})",
            dialog.step.title, dialog.step.id
        ));
        ui.label(format!("Action: {}", dialog.action.label));
        if let Some(previous) = &dialog.previous {
            ui.colored_label(
                theme::warning_color(ui.ctx()),
                format!("Target changed: previously {}", previous.reference_text()),
            );
        }
        match &dialog.proposal {
            Some(proposal) => {
                ui.label(format!("Confirmed target: {}", proposal.reference_text()));
                if let Some(reference) = proposal.target.observation_reference()
                    && reference.layout_unverified
                {
                    ui.colored_label(
                        theme::warning_color(ui.ctx()),
                        "layout_unverified: evidence limitation, not a verified layout",
                    );
                }
            }
            None => {
                ui.label("No confirmed target: no game-produced observation is available.");
            }
        }
        if let Some(message) = &dialog.message {
            ui.colored_label(theme::warning_color(ui.ctx()), message);
        }

        ui.label("Label (user-entered; retained if the target is rejected)");
        let response = ui.add(
            egui::TextEdit::singleline(&mut label)
                .hint_text("Annotation label")
                .desired_width(f32::INFINITY),
        );
        let response = accessibility::text_input_with_ui(
            ui,
            response,
            egui::Role::TextInput,
            "Annotation label",
        );
        accessibility::focus_outline(ui, &response);
        if focus_pending {
            response.request_focus();
        }
        if response.changed() {
            // The dialog is synchronized below before any app action.
        }

        if !dialog.candidates.is_empty() {
            ui.separator();
            ui.strong("Plausible candidates");
            ui.label("Select the observation to associate, or explicitly leave the association unresolved.");
            for (index, candidate) in dialog.candidates.iter().enumerate() {
                let response =
                    ui.radio_value(&mut selected, Some(index), candidate.reference_text());
                let _ = accessibility::identify_enabled(
                    response,
                    ui,
                    egui::Role::RadioButton,
                    format!("Annotation candidate {}: {}", index + 1, candidate.reference_text()),
                );
            }
        }

        ui.horizontal_wrapped(|ui| {
            let can_confirm = dialog.can_confirm()
                && (!dialog.candidates.is_empty() || dialog.proposal.is_some())
                && (dialog.candidates.is_empty() || selected.is_some());
            if accessibility::button_enabled(ui, can_confirm, "Confirm annotation").clicked() {
                confirm = true;
            }
            if accessibility::button_enabled(
                ui,
                dialog.can_leave_unresolved(),
                "Leave association unresolved",
            )
            .clicked()
            {
                unresolved = true;
            }
            if accessibility::button(ui, "Cancel").clicked() {
                cancel = true;
            }
        });
    });
    modal
        .response
        .widget_info(|| WidgetInfo::labeled(egui::Role::Dialog, true, title.to_owned()));
    if modal.should_close() {
        cancel = true;
    }
    if label != dialog.label {
        app.set_annotation_dialog_label(label);
    }
    if selected != dialog.selected_candidate {
        app.set_annotation_candidate(selected);
    }
    if confirm {
        let _ = app.confirm_annotation_dialog();
    } else if unresolved {
        let _ = app.save_unresolved_annotation();
    } else if cancel {
        app.close_annotation_dialog();
    }
}

fn field_type_label(field_type: FieldType) -> &'static str {
    match field_type {
        FieldType::String => "string",
        FieldType::Text => "text",
        FieldType::Integer => "integer",
        FieldType::Number => "number",
        FieldType::Boolean => "boolean",
        FieldType::Enum => "enum",
        FieldType::Timestamp => "timestamp",
    }
}

pub(crate) fn reference_summary(reference: &ObservationReference) -> String {
    let sequences = reference
        .records
        .iter()
        .map(|record| record.seq.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let marker = reference
        .marker
        .as_ref()
        .map_or_else(String::new, |marker| {
            format!(", Marker #{} seq {}", marker.number, marker.seq)
        });
    if reference.records.is_empty() {
        return format!(
            "unresolved {} `{}`{}",
            reference.kind, reference.selector, marker
        );
    }
    format!(
        "{} `{}` Probe={} seq=[{}]{}{}",
        reference.kind,
        reference.selector,
        reference.probe,
        sequences,
        marker,
        if reference.layout_unverified {
            ", layout_unverified"
        } else {
            ""
        }
    )
}
