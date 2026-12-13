//! Guided Pipeline view.
//!
//! The view is a thin renderer over the pure `workbench_pipeline` state
//! machine and the `PipelineController`. Every action is an explicit user
//! activation: no elapsed time, focus change, or `Session_Log` activity starts a
//! step. The view shows the latest Attempt and its durable output references,
//! the `Build_Mismatch` and real-run confirmations, the `Game_Launch` fallback, and
//! the recorded checker state.

use eframe::egui;
use iss_logic::workbench_pipeline::{self, Attempt, AttemptOutcome, PipelineRecord, PipelineStep};
use iss_logic::workbench_runner::GameLaunchSpec;
use iss_logic::workbench_theme::format_duration;

use crate::app::{CompanionApp, GameLaunchFallback};
use crate::pipeline::{BUILD_MISMATCH_CONFIRMATION_TEXT, REAL_RUN_CONFIRMATION_TEXT};
use crate::ui::{accessibility, theme};

/// Text shown while a `Game_Launch` process runs (Requirement 8.10).
pub const GAME_LAUNCH_RUNNING_NOTICE: &str = "NMS must be closed through its own quit action. The pyMHF console window must stay open because closing it ends pyMHF and pyMHF then closes NMS. Closing the Workbench does not stop the game.";
/// Reminder shown beside every `App_Local_Hotkey` action (Requirement 13.3).
pub const APP_LOCAL_REGISTRATION_NOTICE: &str =
    "These actions register records the game already wrote; no input is sent to NMS.";

/// One Pipeline step row.
#[derive(Debug, Clone, PartialEq)]
pub struct PipelineStepView {
    pub step: PipelineStep,
    pub title: &'static str,
    pub enabled: bool,
    pub running: bool,
    pub attempts: usize,
    pub latest: Option<Attempt>,
    pub duration_text: Option<String>,
}

/// `Build_Mismatch` confirmation state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildMismatchView {
    pub game_build: String,
    pub nmspy: String,
    pub confirmed: bool,
}

/// `Game_Launch` controls and fallback state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameLaunchView {
    pub spec: Option<GameLaunchSpec>,
    pub can_launch: bool,
    pub running: bool,
    pub running_notice: Option<String>,
    pub fallback: Option<GameLaunchFallback>,
}

/// Complete Pipeline view model used by the renderer and tests.
#[derive(Debug, Clone, PartialEq)]
pub struct PipelineView {
    pub pipeline_id: String,
    pub probe: String,
    pub steps: Vec<PipelineStepView>,
    pub next_actionable: Option<PipelineStep>,
    pub notice: Option<String>,
    pub failure_tail: Vec<String>,
    pub build_mismatch: Option<BuildMismatchView>,
    pub real_run_confirmation_text: String,
    pub game_launch: GameLaunchView,
    pub checker_status: Option<String>,
    pub session_end: Option<String>,
}

/// Builds the Pipeline view from the current app state.
#[must_use]
pub fn pipeline_view(app: &CompanionApp) -> Option<PipelineView> {
    let pipeline = app.pipeline()?;
    let record = pipeline.record()?;
    let now = app.status_clock_now_unix_ms();
    let steps = PipelineStep::ALL
        .into_iter()
        .map(|step| step_view(record, step, now))
        .collect();
    let build_mismatch = workbench_pipeline::build_mismatch_required(record).then(|| {
        let result = pipeline.runner_result_for(PipelineStep::DryRun);
        BuildMismatchView {
            game_build: result
                .and_then(|result| result.game_build.clone())
                .unwrap_or_else(|| "unknown".to_owned()),
            nmspy: result
                .and_then(|result| result.nmspy.clone())
                .unwrap_or_else(|| "unknown".to_owned()),
            confirmed: workbench_pipeline::build_mismatch_confirmed(record),
        }
    });
    let game_launch = GameLaunchView {
        spec: pipeline.game_launch_spec().cloned(),
        can_launch: app.game_launch_action_enabled(),
        running: app.game_launch_running(),
        running_notice: app
            .game_launch_running()
            .then(|| GAME_LAUNCH_RUNNING_NOTICE.to_owned()),
        fallback: app.game_launch_error().cloned(),
    };
    Some(PipelineView {
        pipeline_id: record.pipeline_id.clone(),
        probe: record.probe.clone(),
        steps,
        next_actionable: workbench_pipeline::next_actionable(record),
        notice: pipeline.notice().map(str::to_owned),
        failure_tail: pipeline.failure_tail().to_vec(),
        build_mismatch,
        real_run_confirmation_text: REAL_RUN_CONFIRMATION_TEXT.to_owned(),
        game_launch,
        checker_status: app.checker_status_text(),
        session_end: app.session_end().map(|end| {
            format!(
                "Session_End recorded at {} ({})",
                end.at,
                end.cause.as_str()
            )
        }),
    })
}

fn step_view(record: &PipelineRecord, step: PipelineStep, now_unix_ms: u64) -> PipelineStepView {
    let latest = workbench_pipeline::latest_attempt(record, step).cloned();
    let running = latest
        .as_ref()
        .is_some_and(|attempt| attempt.outcome == AttemptOutcome::Running);
    let duration_text = latest.as_ref().and_then(|attempt| {
        let start = crate::ui::status_bar::parse_rfc3339_unix_ms(&attempt.started_at)?;
        let end = attempt
            .ended_at
            .as_deref()
            .and_then(crate::ui::status_bar::parse_rfc3339_unix_ms)
            .unwrap_or(now_unix_ms);
        Some(format_duration(end.saturating_sub(start)))
    });
    PipelineStepView {
        step,
        title: step_title(step),
        enabled: workbench_pipeline::step_enabled(record, step),
        running,
        attempts: record
            .attempts
            .iter()
            .filter(|attempt| attempt.step == step)
            .count(),
        latest,
        duration_text,
    }
}

/// Stable title for each Pipeline step.
#[must_use]
pub const fn step_title(step: PipelineStep) -> &'static str {
    match step {
        PipelineStep::ProbeSelection => "Probe selection",
        PipelineStep::Preflight => "Pre-flight acknowledgment",
        PipelineStep::Check => "./dev check",
        PipelineStep::TestProbes => "./dev test-probes",
        PipelineStep::DryRun => "Dry-run probe-run",
        PipelineStep::BuildMismatchConfirm => "Build_Mismatch confirmation",
        PipelineStep::RealRun => "Real probe-run",
        PipelineStep::RunRecordCreate => "Run_Record creation",
        PipelineStep::GameLaunch => "Game_Launch",
        PipelineStep::Attach => "Session attachment",
    }
}

/// Renders the guided Pipeline and its action controls.
pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    accessibility::use_wrapping_layout(ui);
    let Some(view) = pipeline_view(app) else {
        ui.label(app.pipeline_error().unwrap_or(
            "Select a Probe to start the guided Pipeline. No process starts until you activate a step.",
        ));
        show_probe_selection(app, ui, None);
        return;
    };

    ui.strong("Guided Pipeline");
    ui.label(format!(
        "Pipeline `{}` for Probe `{}`",
        view.pipeline_id, view.probe
    ));
    if let Some(step) = view.next_actionable {
        ui.label(format!("Next action: {}", step_title(step)));
    }
    if let Some(notice) = &view.notice {
        ui.label(notice);
    }
    if let Some(session_end) = &view.session_end {
        ui.label(session_end);
    }
    if let Some(status) = &view.checker_status {
        ui.label(status);
    }

    show_probe_selection(app, ui, Some(&view));

    for step in &view.steps {
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!(
                "{}. {} [{}]",
                step.step.index() + 1,
                step.title,
                step_state_label(step)
            ));
            if let Some(duration) = &step.duration_text {
                ui.label(format!("elapsed {duration}"));
            }
            ui.label(format!("attempts: {}", step.attempts));
        });
        if let Some(latest) = &step.latest {
            ui.label(format!(
                "latest: {}; exit code: {}; started {}; ended {}",
                latest.outcome.as_str(),
                latest
                    .exit_code
                    .map_or_else(|| "not recorded".to_owned(), |code| code.to_string()),
                latest.started_at,
                latest.ended_at.as_deref().unwrap_or("running")
            ));
            if let Some(stdout) = &latest.stdout_ref {
                ui.monospace(format!("stdout: {stdout}"));
            }
            if let Some(stderr) = &latest.stderr_ref {
                ui.monospace(format!("stderr: {stderr}"));
            }
            if latest.truncated {
                ui.label("output truncated at 16 MiB per stream; see the truncation note");
            }
        }
        show_step_action(app, ui, step);
    }

    if !view.failure_tail.is_empty() {
        ui.separator();
        ui.strong("Latest failure output (last 40 lines)");
        for line in &view.failure_tail {
            ui.monospace(line);
        }
    }
    if let Some(fallback) = &view.game_launch.fallback {
        ui.separator();
        ui.colored_label(theme::error_color(ui.ctx()), &fallback.reason);
        ui.label("USER STEP: run this command in a separate terminal:");
        ui.monospace(&fallback.user_step);
    }
}

fn step_state_label(step: &PipelineStepView) -> String {
    if step.running {
        "running".to_owned()
    } else if let Some(latest) = &step.latest {
        latest.outcome.as_str().to_owned()
    } else {
        "not started".to_owned()
    }
}

fn show_probe_selection(app: &mut CompanionApp, ui: &mut egui::Ui, view: Option<&PipelineView>) {
    let probes = app.pipeline_probe_choices();
    if probes.is_empty() {
        ui.label("No valid Checklist_Definition Probe is available.");
        return;
    }
    // The choice must survive frames: the Select button is rendered in a later
    // frame than the popup item the user clicked, so it reads the stored value.
    let choice_id = egui::Id::unique("pipeline-probe-choice");
    let pipeline_probe = view.map_or_else(String::new, |view| view.probe.clone());
    let default_probe = if probes.contains(&pipeline_probe) {
        pipeline_probe
    } else {
        probes[0].clone()
    };
    let mut selected = ui
        .data(|data| data.get_temp::<String>(choice_id))
        .filter(|probe| probes.contains(probe))
        .unwrap_or(default_probe);
    let response = egui::ComboBox::from_id_salt("pipeline-probe")
        .selected_text(selected.clone())
        .show_ui(ui, |ui| {
            for probe in &probes {
                ui.selectable_value(&mut selected, probe.clone(), probe);
            }
        });
    let _ = accessibility::identify_enabled(
        response.response,
        ui,
        egui::Role::ComboBox,
        "Pipeline Probe",
    );
    ui.data_mut(|data| data.insert_temp(choice_id, selected.clone()));
    if accessibility::button_enabled(ui, true, "Select Pipeline Probe").clicked()
        && let Err(error) = app.select_pipeline_probe(&selected)
    {
        app.set_status_message(error);
    }
}

#[allow(clippy::too_many_lines)]
fn show_step_action(app: &mut CompanionApp, ui: &mut egui::Ui, step: &PipelineStepView) {
    let enabled = step.enabled
        && !app
            .pipeline()
            .is_some_and(crate::pipeline::PipelineController::is_running);
    match step.step {
        PipelineStep::ProbeSelection => {}
        PipelineStep::Preflight => {
            let mut draft = app.preflight_draft();
            let mut changed = false;
            changed |= ui
                .checkbox(&mut draft.nms_closed, "NMS is closed")
                .changed();
            changed |= ui
                .checkbox(
                    &mut draft.test_save_identified,
                    "The dedicated Test_Save is identified",
                )
                .changed();
            changed |= ui
                .checkbox(
                    &mut draft.only_test_slot,
                    "Only that Test_Save slot will be loaded",
                )
                .changed();
            if changed {
                app.set_preflight_draft(draft);
            }
            if accessibility::button_enabled(
                ui,
                enabled && draft.is_complete(),
                "Acknowledge pre-flight checks",
            )
            .clicked()
                && let Err(error) = app.acknowledge_pipeline_preflight_checked()
            {
                app.set_status_message(error);
            }
        }
        PipelineStep::Check => {
            if let Some(reason) = app
                .pipeline()
                .and_then(crate::pipeline::PipelineController::check_step_unavailable_reason)
            {
                ui.label(reason);
            }
            if accessibility::button_enabled(ui, enabled, "Run ./dev check").clicked()
                && let Err(error) = app.run_pipeline_check()
            {
                app.set_status_message(error);
            }
        }
        PipelineStep::TestProbes => {
            if accessibility::button_enabled(ui, enabled, "Run ./dev test-probes").clicked()
                && let Err(error) = app.run_pipeline_test_probes()
            {
                app.set_status_message(error);
            }
        }
        PipelineStep::DryRun => {
            if accessibility::button_enabled(ui, enabled, "Run dry-run probe-run").clicked()
                && let Err(error) = app.run_pipeline_dry_run()
            {
                app.set_status_message(error);
            }
        }
        PipelineStep::BuildMismatchConfirm => {
            if let Some(view) = pipeline_view(app).and_then(|view| view.build_mismatch) {
                ui.label(format!(
                    "Game_Build: {}; nmspy: {}",
                    view.game_build, view.nmspy
                ));
                ui.label(BUILD_MISMATCH_CONFIRMATION_TEXT);
                if accessibility::button_enabled(
                    ui,
                    enabled && !view.confirmed,
                    "Confirm Build_Mismatch and allow -AllowBuildMismatch",
                )
                .clicked()
                    && let Err(error) =
                        app.confirm_pipeline_build_mismatch(BUILD_MISMATCH_CONFIRMATION_TEXT)
                {
                    app.set_status_message(error);
                }
            }
        }
        PipelineStep::RealRun => {
            let review_id = egui::Id::unique("real-run-review");
            let mut review = ui.data(|data| data.get_temp::<bool>(review_id).unwrap_or(false));
            if accessibility::button_enabled(ui, enabled, "Review real probe-run").clicked() {
                review = true;
                ui.data_mut(|data| data.insert_temp(review_id, true));
            }
            if review {
                ui.label(REAL_RUN_CONFIRMATION_TEXT);
                if accessibility::button_enabled(ui, enabled, "Confirm and run real probe-run")
                    .clicked()
                {
                    if let Err(error) = app.confirm_pipeline_real_run() {
                        app.set_status_message(error);
                    } else if let Err(error) = app.run_pipeline_real() {
                        app.set_status_message(error);
                    }
                }
            }
        }
        PipelineStep::RunRecordCreate => {
            if app.pipeline_attach_pending() {
                ui.label("A validated real run is waiting for its Run_Record.");
                if accessibility::button_enabled(ui, true, "Retry Run_Record creation").clicked()
                    && let Err(error) = app.retry_pipeline_attach()
                {
                    app.set_status_message(error);
                }
            } else if app.active_run().is_some() {
                ui.label("Run_Record created and Pipeline evidence copied.");
            }
        }
        PipelineStep::GameLaunch => {
            if accessibility::button_enabled(
                ui,
                app.game_launch_action_enabled(),
                "Start Game_Launch",
            )
            .clicked()
                && let Err(error) = app.launch_game()
            {
                app.set_status_message(error);
            }
            if app.game_launch_running() {
                ui.label(GAME_LAUNCH_RUNNING_NOTICE);
            }
        }
        PipelineStep::Attach => {
            if let Some(run) = app.active_run() {
                ui.label(format!(
                    "Attached to session `{}`; log tail is read-only.",
                    run.record.session_id
                ));
            }
            if let Some(fallback) = app.game_launch_error() {
                ui.label("USER STEP: run this command in a separate terminal:");
                ui.monospace(&fallback.user_step);
            }
        }
    }

    if app
        .pipeline()
        .is_some_and(crate::pipeline::PipelineController::is_running)
    {
        let cancel = app
            .pipeline()
            .is_some_and(crate::pipeline::PipelineController::cancel_allowed);
        if accessibility::button_enabled(ui, cancel, "Cancel Check_Child").clicked()
            && let Err(error) = app.cancel_pipeline_attempt()
        {
            app.set_status_message(error);
        }
        if !cancel {
            ui.label(
                "Cancel is withheld: the verified backup and session files are being written.",
            );
        }
    }

    ui.separator();
    ui.strong("Probe_Output_Checker");
    if let Some(status) = app.checker_status_text() {
        ui.label(status);
    }
    let checker_enabled = app.active_run().is_some()
        && !app.checker_running()
        && !app
            .pipeline()
            .is_some_and(crate::pipeline::PipelineController::is_running);
    if accessibility::button_enabled(ui, checker_enabled, "Run probe-check").clicked()
        && let Err(error) = app.run_probe_check_on_demand()
    {
        app.set_status_message(error);
    }
    if app.checker_running() {
        ui.label("probe-check is running...");
    }
    if let Some(end) = app.session_end() {
        ui.label(format!("Session_End: {} ({})", end.at, end.cause.as_str()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_titles_are_stable() {
        assert_eq!(step_title(PipelineStep::Check), "./dev check");
        assert!(GAME_LAUNCH_RUNNING_NOTICE.contains("must stay open"));
    }
}
