//! Session integrity header.
//!
//! The Companion's integrity assessment is deliberately separate from
//! `probe-check`: this view reports only what the read-only tail observed.

use eframe::egui;
use iss_logic::companion_view::StatusText;

use crate::app::CompanionApp;

pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.strong("Session_Log integrity (Companion assessment; not probe-check)");
        if let Some(report) = app.tail_status() {
            let status = StatusText::from_tail_status(report.status);
            ui.label(format!(
                "status: {} ({})",
                status.display_text(),
                report.text
            ));
            ui.label(format!(
                "last update: {}",
                report.last_update.as_deref().unwrap_or("none")
            ));
        } else {
            ui.label(format!(
                "status: {}",
                StatusText::info("not attached").display_text()
            ));
        }
    });

    let Some(run) = app.active_run() else {
        ui.label("Open a checklist run to attach read-only tailing.");
        return;
    };
    ui.label(format!(
        "Run `{}` | checklist `{}` version {} (schema {}) | Probe `{}`",
        run.record.run_id,
        run.record.checklist.name,
        run.record.checklist.version,
        run.record.checklist.schema,
        run.record.probe
    ));
    ui.label(format!(
        "Checklist SHA-256: {}",
        run.record.checklist.sha256
    ));
    let tail = run.tail.tail();
    let counters = tail.counters();
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("errors: {}", counters.errors));
        ui.label(format!("anomalies: {}", counters.anomalies));
        ui.label(format!("layout_unverified: {}", counters.layout_unverified));
        ui.label(format!("skipped hooks: {}", counters.skipped_hooks));
        ui.label(format!("dropped: {}", counters.dropped));
        ui.label(format!("malformed: {}", counters.malformed));
        ui.label(format!("out of order: {}", counters.out_of_order));
    });
    ui.horizontal_wrapped(|ui| {
        if let Some(close) = tail.close() {
            ui.label(format!(
                "closed: ended {} with {} observation(s)",
                close.ended_at, close.observation_count
            ));
        } else if tail.truncation().is_some() {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                "continuous tailing stopped after truncation or replacement",
            );
        } else {
            ui.label("open or incomplete (no valid closing record)");
        }
    });
    if let Some(message) = app.save_status_text() {
        let status = if message.contains("UNSAVED") {
            StatusText::from_save_status(iss_logic::companion_run::SaveStatus::Unsaved)
        } else if message.starts_with("Run_Record saved") {
            StatusText::from_save_status(iss_logic::companion_run::SaveStatus::Saved)
        } else {
            StatusText::info("save status")
        };
        ui.label(format!("{} {message}", status.symbol));
    }
    if let Some(notice) = app.active_notice() {
        ui.label(notice);
    }
}
