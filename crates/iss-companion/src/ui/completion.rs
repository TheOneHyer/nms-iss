//! Explicit per-step and run completion controls, gap summaries, and
//! read-only/migration/recovery views.
//!
//! All status transitions go through `companion_run`'s completion APIs. The
//! renderers never infer completion from navigation or log activity, and all
//! durable writes go through `RunStore`.

use eframe::egui::{self, WidgetInfo};
use iss_logic::companion_checklist::DefinitionId;
use iss_logic::companion_run::{CompletionOffer, CompletionStatus, GapSummary, RunReadiness};
use iss_logic::companion_view::StatusText;

use crate::app::CompanionApp;
use crate::ui::accessibility;
use crate::ui::editors::reference_summary;
use crate::ui::theme;

/// Current step completion state and explicit gap-reason editor.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq)]
pub struct StepCompletionView {
    pub step_id: String,
    pub status: CompletionStatus,
    pub ready: bool,
    pub gap_summary: GapSummary,
    pub required_gap_count: usize,
    pub can_complete: bool,
    pub can_complete_with_gaps: bool,
    pub can_mark_not_covered: bool,
    pub reason_text: String,
    pub reason_dirty: bool,
    pub recorded_reason: Option<String>,
    pub error: Option<String>,
}

/// Run-level completion offering, evidence gaps, and persistence ordering.
#[derive(Debug, Clone, PartialEq)]
pub struct RunCompletionView {
    pub status: CompletionStatus,
    pub readiness: RunReadiness,
    pub offer: CompletionOffer,
    pub gap_summary: GapSummary,
    pub required_gap_count: usize,
    pub incomplete_steps: Vec<String>,
    pub persistence_order_valid: bool,
    pub persistence_violations: Vec<String>,
    pub session_complete: bool,
    pub reason_text: String,
    pub reason_dirty: bool,
    pub recorded_reason: Option<String>,
    pub error: Option<String>,
}

/// The read-only or explicit migration choice for an incompatible run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReviewView {
    pub run_id: String,
    pub reason: String,
    pub recorded_checklist: DefinitionId,
    pub available_checklist: Option<DefinitionId>,
    pub migration_available: bool,
}

/// A damaged or interrupted `Run_Record` awaiting explicit recovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryReviewView {
    pub run_id: String,
    pub message: String,
    pub recoverable_range: Option<String>,
    pub preserved_files: Vec<String>,
    pub can_recover: bool,
}

/// Access-mode summary shown in the header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunAccessView {
    pub mode: String,
    pub read_only: bool,
    pub reason: String,
    pub recorded_checklist: Option<DefinitionId>,
    pub available_checklist: Option<DefinitionId>,
}

pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    show_step(app, ui);
    ui.separator();
    show_run(app, ui);
}

fn show_step(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let Some(view) = app.step_completion_view() else {
        return;
    };
    ui.separator();
    ui.strong("Step completion");
    ui.label(format!(
        "Explicit user status: {} | evidence ready: {} | required gaps: {}",
        StatusText::from_completion(view.status).text,
        if view.ready { "yes" } else { "no" },
        view.required_gap_count
    ));
    if let Some(reason) = &view.recorded_reason {
        ui.label(format!("Recorded completion reason: {reason}"));
    }
    if let Some(error) = &view.error {
        ui.colored_label(theme::error_color(ui.ctx()), format!("Completion: {error}"));
    }
    if !view.gap_summary.is_empty() {
        egui::CollapsingHeader::new(format!(
            "Step gap summary ({} total)",
            view.gap_summary.len()
        ))
        .default_open(true)
        .show(ui, |ui| show_gaps(ui, &view.gap_summary));
    }

    let mut reason = view.reason_text.clone();
    let response = ui.add(
        egui::TextEdit::multiline(&mut reason)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text("Reason for complete-with-gaps or not-covered"),
    );
    let response = accessibility::identify_enabled(
        response,
        ui,
        egui::Role::MultilineTextInput,
        "Step complete-with-gaps reason",
    );
    if response.changed() {
        app.set_step_completion_reason_text(&view.step_id, reason);
    }
    ui.horizontal_wrapped(|ui| {
        let complete = accessibility::button_enabled(ui, view.can_complete, "Mark step complete");
        complete
            .widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, "Mark step complete"));
        if complete.clicked() {
            let _ = app.complete_step_completed(&view.step_id);
        }
        let with_gaps = accessibility::button_enabled(
            ui,
            view.can_complete_with_gaps,
            "Complete step with gaps",
        );
        with_gaps.widget_info(|| {
            WidgetInfo::labeled(egui::Role::Button, true, "Complete step with gaps")
        });
        if with_gaps.clicked() {
            let _ = app.complete_step_with_gaps(&view.step_id);
        }
        if view.can_mark_not_covered && accessibility::button(ui, "Mark step not covered").clicked()
        {
            let _ = app.mark_step_not_covered(&view.step_id);
        }
        ui.label(if view.reason_dirty {
            "completion reason: UNSAVED"
        } else {
            "completion reason: saved"
        });
    });
    ui.label("Navigation and log activity never select a completion status.");
}

fn show_run(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let Some(view) = app.run_completion_view() else {
        return;
    };
    ui.strong("Run completion");
    ui.label(format!(
        "Run status: {} | all steps terminal: {} | session complete: {} | persistence order: {}",
        StatusText::from_completion(view.status).text,
        if view.readiness.all_steps_terminal {
            "yes"
        } else {
            "no"
        },
        if view.session_complete { "yes" } else { "no" },
        if view.persistence_order_valid {
            "valid"
        } else {
            "INVALID"
        }
    ));
    if !view.incomplete_steps.is_empty() {
        ui.label(format!(
            "Steps needing an explicit terminal status: {}",
            view.incomplete_steps.join(", ")
        ));
    }
    for violation in &view.persistence_violations {
        ui.colored_label(
            theme::error_color(ui.ctx()),
            format!("Persistence order deviation: {violation}"),
        );
    }
    if let Some(reason) = &view.recorded_reason {
        ui.label(format!("Recorded run completion reason: {reason}"));
    }
    if let Some(error) = &view.error {
        ui.colored_label(
            theme::error_color(ui.ctx()),
            format!("Run completion: {error}"),
        );
    }
    egui::CollapsingHeader::new(format!(
        "Run gap summary ({} total, {} required)",
        view.gap_summary.len(),
        view.required_gap_count
    ))
    .default_open(false)
    .show(ui, |ui| {
        if view.gap_summary.is_empty() {
            ui.label("No evidence gaps are currently reported.");
        }
        show_gaps(ui, &view.gap_summary);
    });

    let mut reason = view.reason_text.clone();
    let response = ui.add(
        egui::TextEdit::multiline(&mut reason)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text("Reason for completed-with-gaps"),
    );
    let response = accessibility::identify_enabled(
        response,
        ui,
        egui::Role::MultilineTextInput,
        "Run completed-with-gaps reason",
    );
    if response.changed() {
        app.set_run_completion_reason_text(reason);
    }
    ui.horizontal_wrapped(|ui| {
        let completed =
            accessibility::button_enabled(ui, view.offer.allows_completed(), "Complete run");
        completed.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, "Complete run"));
        if completed.clicked() {
            let _ = app.complete_run_completed();
        }
        let with_gaps = accessibility::button_enabled(
            ui,
            view.offer.allows_completed_with_gaps(),
            "Complete run with gaps",
        );
        with_gaps.widget_info(|| {
            WidgetInfo::labeled(egui::Role::Button, true, "Complete run with gaps")
        });
        if with_gaps.clicked() {
            let _ = app.complete_run_with_gaps();
        }
        ui.label(if view.reason_dirty {
            "run completion reason: UNSAVED"
        } else {
            "run completion reason: saved"
        });
    });
    if view.status.is_terminal_run() {
        ui.label("Editing a completed step or its evidence reopens the run and requires explicit completion again.");
    }
}

fn show_gaps(ui: &mut egui::Ui, summary: &GapSummary) {
    for gap in summary {
        let step = gap.step_id.as_deref().unwrap_or("session");
        let observed = gap
            .observed
            .as_deref()
            .map_or_else(String::new, |observed| format!(" | observed: {observed}"));
        let reason = gap
            .reason
            .as_deref()
            .map_or_else(String::new, |reason| format!(" | reason: {reason}"));
        let reference = gap
            .reference
            .as_ref()
            .map_or_else(String::new, |reference| {
                format!(" | reference: {}", reference_summary(reference))
            });
        ui.label(format!(
            "[{}] {} required={} expected: {}{}{}{}",
            step,
            gap.kind.as_str(),
            if gap.required { "yes" } else { "no" },
            gap.expected,
            observed,
            reason,
            reference
        ));
    }
}

/// Read-only/migration choice shown when a run cannot be silently resumed.
pub fn show_review(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let Some(review) = app.run_review_view() else {
        return;
    };
    ui.separator();
    ui.strong("Existing Run_Record needs review");
    ui.colored_label(
        theme::warning_color(ui.ctx()),
        format!("run `{}`: {}", review.run_id, review.reason),
    );
    ui.label(format!(
        "Recorded checklist: {} version {} schema {} hash {}",
        review.recorded_checklist.name,
        review.recorded_checklist.version,
        review.recorded_checklist.schema,
        review.recorded_checklist.sha256
    ));
    if let Some(available) = &review.available_checklist {
        ui.label(format!(
            "Available checklist: {} version {} schema {} hash {}",
            available.name, available.version, available.schema, available.sha256
        ));
    }
    ui.horizontal_wrapped(|ui| {
        if accessibility::button(ui, "Open preserved run read-only").clicked() {
            let _ = app.open_run_review_read_only();
        }
        if review.migration_available {
            if accessibility::button(
                ui,
                "Start explicit migration run (preserve old, copy no evidence)",
            )
            .clicked()
            {
                let _ = app.start_explicit_migration();
            }
        } else {
            ui.label("No compatible current definition is available for migration.");
        }
        if accessibility::button(ui, "Cancel review").clicked() {
            app.cancel_run_review();
        }
    });
}

/// Damaged/interrupted `Run_Record` recovery confirmation.
pub fn show_recovery(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let Some(recovery) = app.recovery_review_view() else {
        return;
    };
    ui.separator();
    ui.strong("Run_Record recovery required");
    ui.colored_label(theme::error_color(ui.ctx()), &recovery.message);
    if let Some(range) = &recovery.recoverable_range {
        ui.label(format!("Recoverable range: {range}"));
    }
    for file in &recovery.preserved_files {
        ui.label(format!("Preserved file: {file}"));
    }
    ui.horizontal_wrapped(|ui| {
        if recovery.can_recover {
            if accessibility::button(ui, "Confirm recovery and preserve damaged files").clicked() {
                let _ = app.confirm_recovery();
            }
        } else {
            ui.label(
                "No complete recoverable record is available; review the preserved files manually.",
            );
        }
        if accessibility::button(ui, "Cancel recovery").clicked() {
            app.cancel_recovery();
        }
    });
}

/// Access-mode banner for read-only and migration views.
pub fn show_access(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let Some(access) = app.run_access_view() else {
        return;
    };
    if !access.read_only {
        return;
    }
    ui.colored_label(
        theme::warning_color(ui.ctx()),
        format!(
            "{} MODE: {} (no Run_Record writes)",
            access.mode.to_ascii_uppercase(),
            access.reason
        ),
    );
    if let Some(recorded) = &access.recorded_checklist {
        ui.label(format!(
            "Recorded checklist identity: {} v{} schema {} {}",
            recorded.name, recorded.version, recorded.schema, recorded.sha256
        ));
    }
    if let Some(available) = &access.available_checklist {
        ui.label(format!(
            "Current checklist identity: {} v{} schema {} {}",
            available.name, available.version, available.schema, available.sha256
        ));
    }
}
