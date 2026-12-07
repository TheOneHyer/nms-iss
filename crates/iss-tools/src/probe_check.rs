//! `iss-tools probe-check`: validate a `Session_Log` and print its summary.
//!
//! Reads the JSON Lines file into memory, calls
//! [`iss_logic::session_log::validate_log`], and counts records with
//! [`iss_logic::session_log::summarize`]. A malformed record, a missing header
//! field, a non-increasing sequence number, or a missing closing record makes
//! the command exit 1. Truncation is reported as an error and includes the
//! last valid sequence number.
//!
//! Exit codes: 0 = the log is structurally valid; 1 = an input read error, a
//! validation error, or truncation.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use iss_logic::session_log::{self, LogSummary, Truncation};
use serde::Serialize;

use crate::cli::{ProbeCheckArgs, ProbeCheckFormat};

const EXIT_FAILURE: u8 = 1;

/// One problem found while checking the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct ValidationIssue {
    /// One-based line number, or absent when the problem concerns the log as a
    /// whole (truncation).
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<usize>,
    message: String,
}

/// Machine-readable form of the `probe-check` report.
///
/// The top-level count fields mirror [`LogSummary`]. `validation_errors` and
/// `truncated` describe structural problems, while `errors` counts records
/// whose `kind` is `error`.
#[derive(Debug, Serialize)]
struct CheckReport<'a> {
    valid: bool,
    records: usize,
    by_probe: &'a BTreeMap<String, u64>,
    by_kind: &'a BTreeMap<String, u64>,
    errors: u64,
    anomalies: u64,
    layout_unverified: u64,
    skipped_hooks: u64,
    dropped_records: u64,
    validation_errors: &'a [ValidationIssue],
    truncated: bool,
    last_seq: Option<u64>,
}

/// Runs the check and prints the requested report format.
pub fn run(args: &ProbeCheckArgs) -> ExitCode {
    let text = match fs::read_to_string(&args.session) {
        Ok(text) => text,
        Err(error) => {
            eprintln!(
                "probe-check: cannot read {}: {error}",
                args.session.display()
            );
            return ExitCode::from(EXIT_FAILURE);
        }
    };

    let report = session_log::validate_log(&text);
    let summary = session_log::summarize(&report.records);
    let issues = validation_issues(&report);
    let valid = report.is_valid();

    let output = match args.format {
        ProbeCheckFormat::Text => render_text(
            &args.session,
            valid,
            report.records.len(),
            &summary,
            &issues,
        ),
        ProbeCheckFormat::Json => {
            let json = build_json(
                valid,
                report.records.len(),
                &summary,
                &issues,
                report.truncated,
            );
            match serde_json::to_string_pretty(&json) {
                Ok(json) => format!("{json}\n"),
                Err(error) => {
                    eprintln!("probe-check: cannot serialize report: {error}");
                    return ExitCode::from(EXIT_FAILURE);
                }
            }
        }
    };
    print!("{output}");

    if valid {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(EXIT_FAILURE)
    }
}

/// Combines validation errors with the whole-log truncation error.
fn validation_issues(report: &session_log::LogReport) -> Vec<ValidationIssue> {
    let mut issues: Vec<ValidationIssue> = report
        .errors
        .iter()
        .map(|error| ValidationIssue {
            line: Some(error.line),
            message: error.message.clone(),
        })
        .collect();

    if let Some(truncation) = report.truncated {
        issues.push(ValidationIssue {
            line: None,
            message: truncation_message(truncation),
        });
    }
    issues
}

fn truncation_message(truncation: Truncation) -> String {
    match truncation.last_seq {
        Some(seq) => format!("session log is truncated: no close record; last valid seq: {seq}"),
        None => "session log is truncated: no close record; no valid record".to_string(),
    }
}

fn render_text(
    path: &Path,
    valid: bool,
    record_count: usize,
    summary: &LogSummary,
    issues: &[ValidationIssue],
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "probe-check: {}", path.display());
    let _ = writeln!(out, "records: {record_count}");

    let _ = writeln!(out, "by probe:");
    for (probe, count) in &summary.by_probe {
        let _ = writeln!(out, "  {probe}: {count}");
    }

    let _ = writeln!(out, "by kind:");
    for (kind, count) in &summary.by_kind {
        let _ = writeln!(out, "  {kind}: {count}");
    }

    let _ = writeln!(out, "errors: {}", summary.errors);
    let _ = writeln!(out, "anomalies: {}", summary.anomalies);
    let _ = writeln!(out, "layout-unverified: {}", summary.layout_unverified);
    let _ = writeln!(out, "skipped hooks: {}", summary.skipped_hooks);
    let _ = writeln!(out, "dropped records: {}", summary.dropped_records);
    let _ = writeln!(out, "valid: {valid}");

    for issue in issues {
        match issue.line {
            Some(line) => {
                let _ = writeln!(out, "error: line {line}: {}", issue.message);
            }
            None => {
                let _ = writeln!(out, "error: {}", issue.message);
            }
        }
    }
    out
}

fn build_json<'a>(
    valid: bool,
    record_count: usize,
    summary: &'a LogSummary,
    issues: &'a [ValidationIssue],
    truncation: Option<Truncation>,
) -> CheckReport<'a> {
    CheckReport {
        valid,
        records: record_count,
        by_probe: &summary.by_probe,
        by_kind: &summary.by_kind,
        errors: summary.errors,
        anomalies: summary.anomalies,
        layout_unverified: summary.layout_unverified,
        skipped_hooks: summary.skipped_hooks,
        dropped_records: summary.dropped_records,
        validation_errors: issues,
        truncated: truncation.is_some(),
        last_seq: truncation.and_then(|value| value.last_seq),
    }
}

#[cfg(test)]
mod tests {
    use super::{Truncation, truncation_message};

    #[test]
    fn truncation_message_names_the_last_valid_sequence() {
        assert!(truncation_message(Truncation { last_seq: Some(8) }).contains("last valid seq: 8"));
        assert!(truncation_message(Truncation { last_seq: None }).contains("no valid record"));
    }
}
