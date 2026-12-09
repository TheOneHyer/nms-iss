//! Two-line plain-language Workbench status bar.
//!
//! The always-visible summary fits the session, Probe, session log state,
//! run-record state, and Pipeline stage into two wrapped rows. Longer session
//! details live in an inline expandable area, so opening it moves the rest of
//! the window down instead of covering it. All elapsed times come from
//! [`iss_logic::workbench_theme::format_duration`].

use eframe::egui;
use iss_logic::companion_tail::TailStatus;
use iss_logic::workbench_pipeline::{AttemptOutcome, PipelineStep};
use iss_logic::workbench_theme::format_duration;

use crate::app::CompanionApp;
use crate::ui::{accessibility, theme};

/// Display values for the always-visible status summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusBarView {
    pub session: String,
    pub probe: String,
    pub log_state: String,
    pub save_state: String,
    pub pipeline_stage: String,
    pub details_expanded: bool,
}

impl StatusBarView {
    /// The two logical rows of the status bar.
    #[must_use]
    pub fn summary_lines(&self) -> [String; 2] {
        [
            format!(
                "Session: {} | Probe: {} | Run record: {}",
                self.session, self.probe, self.save_state
            ),
            format!(
                "Session log: {} | Pipeline: {}",
                self.log_state, self.pipeline_stage
            ),
        ]
    }

    /// True when the first row already contains the detailed save state.
    #[must_use]
    pub fn has_save_state(&self) -> bool {
        !self.save_state.is_empty()
    }
}

/// Builds the status bar from real application state and an injected `now`.
#[must_use]
pub fn status_bar_view(app: &CompanionApp, now_unix_ms: u64) -> StatusBarView {
    StatusBarView {
        session: session_label(app),
        probe: probe_label(app),
        log_state: log_state_label(app, now_unix_ms),
        save_state: save_state_label(app),
        pipeline_stage: pipeline_stage_label(app, now_unix_ms),
        details_expanded: app.status_details_expanded(),
    }
}

fn session_label(app: &CompanionApp) -> String {
    if let Some(run) = app.active_run() {
        return run.record.session_id.clone();
    }
    app.selected_entry().map_or_else(
        || "none selected".to_owned(),
        |entry| {
            entry
                .session_id()
                .map_or_else(|| entry.directory_name.clone(), str::to_owned)
        },
    )
}

fn probe_label(app: &CompanionApp) -> String {
    if let Some(run) = app.active_run() {
        return run.record.probe.clone();
    }
    if let Some(probe) = app
        .pipeline()
        .and_then(|pipeline| pipeline.record())
        .map(|record| record.probe.clone())
    {
        return probe;
    }
    app.draft()
        .probe
        .clone()
        .unwrap_or_else(|| "none selected".to_owned())
}

fn save_state_label(app: &CompanionApp) -> String {
    let Some(run) = app.active_run() else {
        return "not open".to_owned();
    };
    if run.is_read_only() {
        return "read-only".to_owned();
    }
    if app.has_unsaved_editor_changes() {
        return "unsaved changes".to_owned();
    }
    match &run.last_save {
        Some(receipt) if receipt.status == iss_logic::companion_run::SaveStatus::Saved => {
            "saved".to_owned()
        }
        Some(_) => "unsaved".to_owned(),
        None => "not saved yet".to_owned(),
    }
}

fn log_state_label(app: &CompanionApp, now_unix_ms: u64) -> String {
    let Some(report) = app.tail_status() else {
        return "not attached".to_owned();
    };
    match report.status {
        TailStatus::Waiting => "waiting for the first record".to_owned(),
        TailStatus::Live => report.last_update_unix_ms.map_or_else(
            || "live".to_owned(),
            |last_update| {
                format!(
                    "live; last record {} ago",
                    format_duration(now_unix_ms.saturating_sub(last_update))
                )
            },
        ),
        TailStatus::Paused => report.last_update_unix_ms.map_or_else(
            || "paused".to_owned(),
            |last_update| {
                format!(
                    "paused; last record {} ago",
                    format_duration(now_unix_ms.saturating_sub(last_update))
                )
            },
        ),
        TailStatus::Stale => {
            let elapsed = report
                .last_update_unix_ms
                .map_or(0, |last_update| now_unix_ms.saturating_sub(last_update));
            format!("stale for {}", format_duration(elapsed))
        }
        TailStatus::Malformed => "malformed records".to_owned(),
        TailStatus::Truncated => "truncated or replaced".to_owned(),
        TailStatus::Closed => "closed".to_owned(),
    }
}

fn pipeline_stage_label(app: &CompanionApp, now_unix_ms: u64) -> String {
    let Some(pipeline) = app.pipeline() else {
        return if app.pipeline_error().is_some() {
            "unavailable".to_owned()
        } else {
            "not started".to_owned()
        };
    };
    if let Some(step) = pipeline.running_step() {
        let elapsed = running_elapsed_ms(pipeline, step, now_unix_ms).unwrap_or(0);
        return format!(
            "{} running for {}",
            pipeline_step_label(step),
            format_duration(elapsed)
        );
    }
    let Some(record) = pipeline.record() else {
        return "select a probe".to_owned();
    };
    if let Some(next) = record.next_actionable() {
        if record
            .latest_attempt(next)
            .is_some_and(|attempt| !attempt.outcome.is_passed())
        {
            return format!("{} needs attention", pipeline_step_label(next));
        }
        return format!("next: {}", pipeline_step_label(next));
    }
    "complete".to_owned()
}

fn running_elapsed_ms(
    pipeline: &crate::pipeline::PipelineController,
    step: PipelineStep,
    now_unix_ms: u64,
) -> Option<u64> {
    let attempt = pipeline
        .record()?
        .attempts
        .iter()
        .rev()
        .find(|attempt| attempt.step == step && attempt.outcome == AttemptOutcome::Running)?;
    let started = parse_rfc3339_unix_ms(&attempt.started_at)?;
    Some(now_unix_ms.saturating_sub(started))
}

/// Plain-language names for Pipeline stages.
#[must_use]
pub const fn pipeline_step_label(step: PipelineStep) -> &'static str {
    match step {
        PipelineStep::ProbeSelection => "probe selection",
        PipelineStep::Preflight => "pre-flight checks",
        PipelineStep::Check => "./dev check",
        PipelineStep::TestProbes => "./dev test-probes",
        PipelineStep::DryRun => "dry-run probe-run",
        PipelineStep::BuildMismatchConfirm => "build mismatch confirmation",
        PipelineStep::RealRun => "real probe-run",
        PipelineStep::RunRecordCreate => "run record creation",
        PipelineStep::GameLaunch => "game launch",
        PipelineStep::Attach => "session attachment",
    }
}

/// Parses the RFC 3339 shape emitted by the Workbench clock.
///
/// Returns `None` for malformed text rather than guessing an elapsed time.
#[must_use]
pub fn parse_rfc3339_unix_ms(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return None;
    }
    if bytes.get(10) != Some(&b'T') || bytes.get(13) != Some(&b':') || bytes.get(16) != Some(&b':')
    {
        return None;
    }
    let year = text.get(0..4)?.parse::<i64>().ok()?;
    let month = text.get(5..7)?.parse::<u32>().ok()?;
    let day = text.get(8..10)?.parse::<u32>().ok()?;
    let hour = text.get(11..13)?.parse::<u64>().ok()?;
    let minute = text.get(14..16)?.parse::<u64>().ok()?;
    let second = text.get(17..19)?.parse::<u64>().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    if second > 60 {
        return None;
    }

    let mut index = 19;
    let mut millis = 0_u64;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let start = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if index == start || index - start > 9 {
            return None;
        }
        let fraction = text.get(start..index)?;
        let mut scaled = fraction.chars().take(3).collect::<String>();
        while scaled.len() < 3 {
            scaled.push('0');
        }
        millis = scaled.parse::<u64>().ok()?;
    }

    let offset_minutes = match bytes.get(index) {
        Some(b'Z') if index + 1 == bytes.len() => 0_i64,
        Some(b'+' | b'-') => {
            let sign = if bytes[index] == b'+' { 1_i64 } else { -1_i64 };
            if bytes.get(index + 3) != Some(&b':') || index + 6 != bytes.len() {
                return None;
            }
            let hours = text.get(index + 1..index + 3)?.parse::<i64>().ok()?;
            let minutes = text.get(index + 4..index + 6)?.parse::<i64>().ok()?;
            if hours > 23 || minutes > 59 {
                return None;
            }
            sign * (hours * 60 + minutes)
        }
        _ => return None,
    };

    let days = days_from_civil(year, month, day);
    let seconds = days
        .checked_mul(86_400)?
        .checked_add(i64::try_from(hour).ok()? * 3_600)?
        .checked_add(i64::try_from(minute).ok()? * 60)?
        .checked_add(i64::try_from(second.min(59)).ok()?)?
        .checked_sub(offset_minutes * 60)?;
    let millis = seconds
        .checked_mul(1_000)?
        .checked_add(i64::try_from(millis).ok()?)?;
    u64::try_from(millis).ok()
}

/// Days since 1970-01-01 for a proleptic-Gregorian date.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Renders the two-line summary and the inline details area.
pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let now = app.status_clock_now_unix_ms();
    let view = app.status_bar_view_at(now);
    let lines = view.summary_lines();
    ui.horizontal_wrapped(|ui| {
        theme::label(ui, &lines[0]);
    });
    ui.horizontal_wrapped(|ui| {
        theme::label(ui, &lines[1]);
        let label = if view.details_expanded {
            "Hide session details"
        } else {
            "Show session details"
        };
        if accessibility::button(ui, label).clicked() {
            app.set_status_details_expanded(!view.details_expanded);
        }
    });
    if view.details_expanded {
        ui.separator();
        crate::ui::header::show(app, ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_workbench_timestamps_to_unix_milliseconds() {
        assert_eq!(parse_rfc3339_unix_ms("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(
            parse_rfc3339_unix_ms("2026-12-06T15:00:00.000Z"),
            Some(1_796_569_200_000)
        );
        assert_eq!(
            parse_rfc3339_unix_ms("2026-12-06T15:00:00Z"),
            Some(1_796_569_200_000)
        );
        assert_eq!(
            parse_rfc3339_unix_ms("2026-12-06T16:00:00+01:00"),
            Some(1_796_569_200_000)
        );
        assert_eq!(parse_rfc3339_unix_ms("not-a-time"), None);
    }

    #[test]
    fn status_summary_uses_plain_words_and_two_rows() {
        let view = StatusBarView {
            session: "20261206T150000Z-3fa2".to_owned(),
            probe: "inventory_layout".to_owned(),
            log_state: "stale for 3:33".to_owned(),
            save_state: "saved".to_owned(),
            pipeline_stage: "next: ./dev check".to_owned(),
            details_expanded: false,
        };
        let lines = view.summary_lines();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("Session:"));
        assert!(lines[0].contains("Run record: saved"));
        assert!(lines[1].contains("Session log: stale for 3:33"));
        assert!(lines[1].contains("Pipeline: next: ./dev check"));
        assert!(!lines.iter().any(|line| line.contains("ms")));
        assert!(lines.iter().all(|line| line.is_ascii()));
    }
}
