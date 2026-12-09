//! Probe output checker results and `Session_End` detection.
//!
//! The Workbench does not reimplement the `Probe_Output_Checker`: it runs the
//! existing `probe-check` `Dev_Task` and interprets its real output here. This
//! module is the pure decision layer for four questions:
//!
//! 1. Is stdout one complete `probe-check --format json` object
//!    ([`parse_probe_check`])?
//! 2. Did the checker pass ([`checker_passed`])?
//! 3. Is a recorded [`CheckerResult`] stale for the current `Session_Log`
//!    ([`is_stale`])?
//! 4. Has the `Probe_Session` ended ([`session_end`])?
//!
//! A passed check is evidence about the structure of a `Session_Log`, not a
//! `Fact_Entry` or a `Confirmed`, `Inferred`, or `Unknown` `Confidence_Tag`.
//! This module has no function that creates either, and the parsed report is
//! returned as the schema-2 [`CheckerReport`] so the `Run_Record` keeps the
//! real checker output rather than a user mark.
//!
//! Everything here is pure: no clock, process, filesystem, or Windows input.

use std::time::Duration;

use serde_json::Value;

pub use crate::companion_run::{CheckerReport, CheckerResult};

/// How long the `Session_Log` must stay without new bytes after the
/// `Game_Launch` exits before `Session_End` is detected.
pub const SESSION_END_IDLE: Duration = Duration::from_secs(5);

/// The same threshold in milliseconds for callers that track Unix-ms times.
pub const SESSION_END_IDLE_MS: u64 = 5_000;

/// Parses stdout from one `probe-check --format json` run.
///
/// Returns `Some` only when the complete stdout is one JSON object that matches
/// [`CheckerReport`]. In particular the object must carry the report's required
/// `valid` boolean; human text, truncated output, arrays, scalars, objects
/// without `valid`, and valid JSON with malformed fields all return `None`.
/// A report with `"valid": false` is still a parsed report: whether it passed
/// is decided by [`checker_passed`].
#[must_use]
pub fn parse_probe_check(stdout: &str) -> Option<CheckerReport> {
    let value: Value = serde_json::from_str(stdout).ok()?;
    if !value.is_object() || !value.get("valid").is_some_and(Value::is_boolean) {
        return None;
    }
    serde_json::from_value(value).ok()
}

/// Returns true only when the checker exited successfully and its parsed
/// report says the `Session_Log` is valid.
///
/// A nonzero exit code, including one caused by validation errors or
/// truncation, never passes; a report with `valid: false` never passes even
/// when the exit code is zero.
#[must_use]
pub fn checker_passed(exit_code: i32, report: &CheckerReport) -> bool {
    exit_code == 0 && report.valid
}

/// Returns true when the current `Session_Log` differs from the log a
/// [`CheckerResult`] was recorded against.
///
/// The recorded byte length and SHA-256 are compared with the current values;
/// either difference makes the result stale. The caller supplies the current
/// values from the read-only `Session_Log`.
#[must_use]
pub fn is_stale(result: &CheckerResult, current_log_length: u64, current_sha256: &str) -> bool {
    result.log_length != current_log_length || result.log_sha256 != current_sha256
}

/// Returns true when the `Probe_Session` has ended.
///
/// `Session_End` holds exactly when a valid close record was read, or when the
/// `Game_Launch` process has exited and the `Session_Log` has produced no new
/// bytes for at least [`SESSION_END_IDLE`] (five seconds). The idle threshold
/// is inclusive: exactly five seconds is enough. Neither elapsed time while
/// the launch is still running nor a close record that was not read ends the
/// session.
#[must_use]
pub fn session_end(
    close_record_read: bool,
    game_launch_exited: bool,
    idle_without_new_bytes: Duration,
) -> bool {
    close_record_read || (game_launch_exited && idle_without_new_bytes >= SESSION_END_IDLE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::companion_run::CheckerTrigger;
    use serde_json::json;

    fn result(log_length: u64, log_sha256: &str) -> CheckerResult {
        CheckerResult {
            trigger: CheckerTrigger::SessionEnd,
            args: vec![
                "probe-check".to_owned(),
                "probes/output/session/session.jsonl".to_owned(),
                "--format".to_owned(),
                "json".to_owned(),
            ],
            started_at: "2026-12-06T15:40:20Z".to_owned(),
            ended_at: "2026-12-06T15:40:21Z".to_owned(),
            exit_code: 0,
            log_length,
            log_sha256: log_sha256.to_owned(),
            report: None,
            raw_stdout_ref: "pipeline/checker-1.stdout.txt".to_owned(),
            raw_stderr_ref: "pipeline/checker-1.stderr.txt".to_owned(),
        }
    }

    #[test]
    fn parses_one_probe_check_json_object() {
        let stdout = r#"{
            "valid": true,
            "records": 7,
            "by_probe": { "inventory_layout": 7 },
            "by_kind": { "header": 1, "observation": 5, "close": 1 },
            "errors": 0,
            "anomalies": 0,
            "layout_unverified": 1,
            "skipped_hooks": 0,
            "dropped_records": 0,
            "validation_errors": [],
            "truncated": false,
            "last_seq": null
        }
        "#;

        let report = parse_probe_check(stdout).expect("probe-check JSON parses");
        assert!(report.valid);
        assert_eq!(report.records, 7);
        assert_eq!(report.by_probe.get("inventory_layout"), Some(&7));
        assert_eq!(report.by_kind.get("observation"), Some(&5));
        assert_eq!(report.layout_unverified, 1);
        assert!(!report.truncated);
        assert_eq!(report.last_seq, None);
        assert!(report.unknown.is_empty());
    }

    #[test]
    fn parses_a_failing_report_without_turning_it_into_a_pass() {
        let stdout = serde_json::to_string_pretty(&json!({
            "valid": false,
            "records": 3,
            "by_probe": { "inventory_layout": 3 },
            "by_kind": { "header": 1, "observation": 2 },
            "errors": 1,
            "anomalies": 0,
            "layout_unverified": 0,
            "skipped_hooks": 0,
            "dropped_records": 0,
            "validation_errors": [
                { "line": null, "message": "log is truncated: last valid seq 2" }
            ],
            "truncated": true,
            "last_seq": 2
        }))
        .expect("serializes");

        let report = parse_probe_check(&stdout).expect("failing report is still checker JSON");
        assert!(!report.valid);
        assert_eq!(report.records, 3);
        assert_eq!(report.errors, 1);
        assert!(report.truncated);
        assert_eq!(report.last_seq, Some(2));
        assert_eq!(report.validation_errors.len(), 1);
        assert!(!checker_passed(0, &report));
        assert!(!checker_passed(1, &report));
    }

    #[test]
    fn rejects_non_json_and_non_report_json() {
        assert!(parse_probe_check("").is_none());
        assert!(parse_probe_check("probe-check: records: 7\nvalid: true\n").is_none());
        assert!(parse_probe_check("{not json").is_none());
        assert!(parse_probe_check("[1, 2, 3]").is_none());
        assert!(parse_probe_check("true").is_none());
        assert!(parse_probe_check(r#"{"records": 7}"#).is_none());
        assert!(parse_probe_check(r#"{"valid": "yes"}"#).is_none());
        assert!(parse_probe_check(r#"{"valid": true} trailing"#).is_none());
    }

    #[test]
    fn preserves_future_report_fields_in_unknown() {
        let report = parse_probe_check(r#"{"valid": true, "future_counter": 9}"#)
            .expect("unknown fields are preserved");
        assert!(report.valid);
        assert_eq!(report.unknown.get("future_counter"), Some(&json!(9)));
    }

    #[test]
    fn checker_passes_only_for_zero_exit_and_valid_report() {
        let mut report = CheckerReport {
            valid: true,
            ..CheckerReport::default()
        };
        assert!(checker_passed(0, &report));
        assert!(!checker_passed(1, &report));
        assert!(!checker_passed(-1, &report));

        report.valid = false;
        assert!(!checker_passed(0, &report));
        assert!(!checker_passed(1, &report));
    }

    #[test]
    fn staleness_requires_the_same_length_and_hash() {
        let recorded = result(83_213, &"a".repeat(64));
        assert!(!is_stale(&recorded, 83_213, &"a".repeat(64)));
        assert!(is_stale(&recorded, 83_214, &"a".repeat(64)));
        assert!(is_stale(&recorded, 83_213, &"b".repeat(64)));
        assert!(is_stale(&recorded, 0, ""));
    }

    #[test]
    fn session_end_holds_for_a_close_record_regardless_of_process_and_idle() {
        assert!(session_end(true, false, Duration::ZERO));
        assert!(session_end(true, false, Duration::from_secs(4)));
        assert!(session_end(true, true, Duration::ZERO));
    }

    #[test]
    fn session_end_waits_for_process_exit_and_five_idle_seconds() {
        assert!(!session_end(false, false, Duration::ZERO));
        assert!(!session_end(false, false, Duration::from_secs(60)));
        assert!(!session_end(false, true, Duration::ZERO));
        assert!(!session_end(false, true, Duration::from_millis(4_999)));
        assert!(session_end(false, true, SESSION_END_IDLE));
        assert!(session_end(false, true, Duration::from_secs(5)));
        assert!(session_end(false, true, Duration::from_secs(6)));
        assert_eq!(SESSION_END_IDLE_MS, 5_000);
        assert_eq!(SESSION_END_IDLE, Duration::from_millis(SESSION_END_IDLE_MS));
    }
}
