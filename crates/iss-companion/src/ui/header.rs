//! Session integrity header.
//!
//! The Companion's integrity assessment is deliberately separate from
//! `probe-check`: this view reports only what the read-only tail observed.

use eframe::egui;
use iss_logic::companion_view::StatusText;

use crate::app::CompanionApp;
use crate::ui::theme;

pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.strong("Session log integrity (Workbench assessment; not probe-check)");
        if let Some(report) = app.tail_status() {
            let status = StatusText::from_tail_status(report.status);
            ui.label(format!("state: {}", status.text));
            ui.label(format!(
                "last update: {}",
                report.last_update.as_deref().unwrap_or("none")
            ));
        } else {
            ui.label(format!("state: {}", StatusText::info("not attached").text));
        }
    });

    let Some(run) = app.active_run() else {
        ui.label("Open a checklist run to attach read-only tailing.");
        return;
    };
    ui.label(format!(
        "Run record `{}` | checklist `{}` version {} (schema {}) | Probe `{}`",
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
                theme::error_color(ui.ctx()),
                "continuous tailing stopped after truncation or replacement",
            );
        } else {
            ui.label("open or incomplete (no valid closing record)");
        }
    });
    if let Some(message) = app.save_status_text() {
        let color = if message.contains("UNSAVED") {
            theme::error_color(ui.ctx())
        } else {
            ui.visuals().text_color()
        };
        ui.colored_label(color, message);
    }
    if let Some(notice) = app.active_notice() {
        ui.label(notice);
    }
}
