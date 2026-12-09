// Feature: probe-workbench, Property 9: Checker pass predicate and staleness
//! Property 9: Checker pass predicate and staleness.
//!
//! **Validates: Requirements 10.5, 10.6, 10.7**
//!
//! Generated probes cover successful and failing exit codes, parsed reports
//! whose `valid` flag and other counters vary independently, non-JSON stdout,
//! and recorded/current `Session_Log` lengths and SHA-256 digests that are
//! equal or differ. `checker_passed` must be exactly `exit_code == 0 && valid`;
//! non-JSON stdout must yield no parsed report; and `is_stale` must be exactly
//! a length-or-hash mismatch. A stale result must remain visibly stale even
//! when its historical run passed, and a `Checker_Result` must never acquire a
//! `Fact_Entry` or `Confidence_Tag` claim.

use iss_logic::companion_run::{
    CheckerReport, CheckerResult, CheckerTrigger, find_forbidden_claim_key,
};
use iss_logic::workbench_checker::{checker_passed, is_stale, parse_probe_check};
use proptest::prelude::*;
use serde_json::Value;

const CASES: u32 = 256;

/// Probe-check stdout that is not one complete `Checker_Report` JSON object.
fn invalid_stdout() -> impl Strategy<Value = String> {
    prop::sample::select(vec![
        String::new(),
        "probe-check: records: 7\nvalid: true\n".to_owned(),
        "{not json".to_owned(),
        "[1, 2, 3]".to_owned(),
        "true".to_owned(),
        r#"{"records": 7}"#.to_owned(),
        r#"{"valid": "yes"}"#.to_owned(),
        r#"{"valid": true} trailing"#.to_owned(),
        "{\"valid\":true}\n{\"valid\":false}".to_owned(),
    ])
}

/// Exit codes concentrated on success and its immediate neighbors, plus
/// arbitrary and extreme values.
fn exit_code() -> impl Strategy<Value = i32> {
    prop_oneof![
        4 => Just(0),
        2 => Just(1),
        1 => Just(-1),
        1 => Just(i32::MIN),
        1 => Just(i32::MAX),
        2 => any::<i32>(),
    ]
}

/// A parsed report. Counters other than `valid` vary independently so the
/// pass predicate cannot accidentally depend on them.
fn checker_report() -> impl Strategy<Value = CheckerReport> {
    (
        any::<bool>(),
        any::<u64>(),
        any::<u64>(),
        any::<u64>(),
        any::<u64>(),
        any::<u64>(),
        any::<u64>(),
        any::<bool>(),
        prop::option::of(any::<u64>()),
    )
        .prop_map(
            |(
                valid,
                records,
                errors,
                anomalies,
                layout_unverified,
                skipped_hooks,
                dropped_records,
                truncated,
                last_seq,
            )| CheckerReport {
                valid,
                records,
                errors,
                anomalies,
                layout_unverified,
                skipped_hooks,
                dropped_records,
                truncated,
                last_seq,
                ..CheckerReport::default()
            },
        )
}

#[derive(Debug, Clone)]
enum ProbeOutput {
    Json(CheckerReport),
    NonJson(String),
}

fn probe_output() -> impl Strategy<Value = ProbeOutput> {
    prop_oneof![
        5 => checker_report().prop_map(ProbeOutput::Json),
        1 => invalid_stdout().prop_map(ProbeOutput::NonJson),
    ]
}

fn log_length() -> impl Strategy<Value = u64> {
    prop_oneof![
        1 => Just(0),
        1 => Just(1),
        1 => Just(u64::MAX),
        4 => any::<u64>(),
    ]
}

fn sha256_text() -> impl Strategy<Value = String> {
    "[0-9a-f]{64}"
}

fn different_length(recorded: u64) -> u64 {
    recorded.wrapping_add(1)
}

fn different_sha256(recorded: &str, candidate: &str) -> String {
    if candidate != recorded {
        return candidate.to_owned();
    }

    // Keep the value a syntactically valid lowercase SHA-256 digest while
    // guaranteeing a different string.
    let mut chars: Vec<char> = recorded.chars().collect();
    if let Some(first) = chars.first_mut() {
        *first = if *first == '0' { '1' } else { '0' };
        chars.into_iter().collect()
    } else {
        "0".repeat(64)
    }
}

#[derive(Debug, Clone)]
struct LogIdentity {
    recorded_length: u64,
    recorded_sha256: String,
    current_length: u64,
    current_sha256: String,
}

/// Covers equal identities, length-only changes, hash-only changes, and
/// changes to both values.
fn log_identity() -> impl Strategy<Value = LogIdentity> {
    (
        log_length(),
        sha256_text(),
        log_length(),
        sha256_text(),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(
                recorded_length,
                recorded_sha256,
                other_length,
                other_sha256,
                same_length,
                same_sha256,
            )| {
                let current_length = if same_length {
                    recorded_length
                } else if other_length == recorded_length {
                    different_length(recorded_length)
                } else {
                    other_length
                };
                let current_sha256 = if same_sha256 {
                    recorded_sha256.clone()
                } else {
                    different_sha256(&recorded_sha256, &other_sha256)
                };
                LogIdentity {
                    recorded_length,
                    recorded_sha256,
                    current_length,
                    current_sha256,
                }
            },
        )
}

#[derive(Debug, Clone)]
struct CheckerScenario {
    exit_code: i32,
    output: ProbeOutput,
    log_identity: LogIdentity,
}

fn checker_scenario() -> impl Strategy<Value = CheckerScenario> {
    (exit_code(), probe_output(), log_identity()).prop_map(|(exit_code, output, log_identity)| {
        CheckerScenario {
            exit_code,
            output,
            log_identity,
        }
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 10.5, 10.6, 10.7**
    #[test]
    fn checker_pass_staleness_and_claims_match_recorded_evidence(
        scenario in checker_scenario(),
    ) {
        let CheckerScenario {
            exit_code,
            output,
            log_identity,
        } = scenario;
        let LogIdentity {
            recorded_length,
            recorded_sha256,
            current_length,
            current_sha256,
        } = log_identity;

        // Parse the generated stdout. Valid report JSON must round-trip; any
        // non-JSON or non-report stdout is a checker error with no report.
        let parsed = match &output {
            ProbeOutput::Json(report) => {
                let stdout = serde_json::to_string(report)
                    .expect("generated Checker_Report serializes");
                let reparsed = parse_probe_check(&stdout);
                prop_assert_eq!(reparsed.as_ref(), Some(report));
                Some(report.clone())
            }
            ProbeOutput::NonJson(stdout) => {
                prop_assert_eq!(parse_probe_check(stdout), None);
                None
            }
        };

        let expected_pass = exit_code == 0
            && parsed.as_ref().is_some_and(|report| report.valid);
        let observed_pass = parsed
            .as_ref()
            .is_some_and(|report| checker_passed(exit_code, report));
        prop_assert_eq!(observed_pass, expected_pass);

        if let Some(report) = &parsed {
            // The predicate is exactly the conjunction, even when unrelated
            // counters, truncation, or layout_unverified values vary.
            prop_assert_eq!(
                checker_passed(exit_code, report),
                exit_code == 0 && report.valid
            );
            if exit_code != 0 {
                prop_assert!(!checker_passed(exit_code, report));
            }
            if !report.valid {
                prop_assert!(!checker_passed(exit_code, report));
            }
        }

        let result = CheckerResult {
            trigger: CheckerTrigger::SessionEnd,
            args: vec![
                "probe-check".to_owned(),
                "probes/output/session/session.jsonl".to_owned(),
                "--format".to_owned(),
                "json".to_owned(),
            ],
            started_at: "2026-12-06T15:40:20Z".to_owned(),
            ended_at: "2026-12-06T15:40:21Z".to_owned(),
            exit_code,
            log_length: recorded_length,
            log_sha256: recorded_sha256.clone(),
            report: parsed,
            raw_stdout_ref: "pipeline/checker-1.stdout.txt".to_owned(),
            raw_stderr_ref: "pipeline/checker-1.stderr.txt".to_owned(),
        };

        // Non-JSON stdout retains the process result and no parsed report;
        // it cannot be displayed as passed.
        if result.report.is_none() {
            prop_assert_eq!(result.exit_code, exit_code);
            prop_assert!(!result.raw_stdout_ref.is_empty());
            prop_assert!(!observed_pass);
        }

        let observed_stale = is_stale(&result, current_length, &current_sha256);
        let expected_stale =
            recorded_length != current_length || recorded_sha256 != current_sha256;
        prop_assert_eq!(observed_stale, expected_stale);

        // `checker_passed` describes the historical run. A stale result is
        // still stale even when that run passed; it must not be presented as
        // current passing evidence.
        let run_passed = result
            .report
            .as_ref()
            .is_some_and(|report| checker_passed(exit_code, report));
        let current_pass = run_passed && !observed_stale;
        prop_assert_eq!(current_pass, expected_pass && !expected_stale);
        if observed_stale {
            prop_assert!(!current_pass);
        }

        // Checker evidence has no Fact_Entry, Confidence_Tag, or automatic
        // claim field, whether it passed, failed, or is stale.
        let value = serde_json::to_value(&result).expect("Checker_Result serializes");
        prop_assert_eq!(
            find_forbidden_claim_key(&value),
            None,
            "checker evidence must not become a Fact_Entry or Confidence_Tag: {}",
            value
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_hash_helper_preserves_sha256_shape() {
        for recorded in ["0".repeat(64), "a".repeat(64), "f".repeat(64)] {
            let changed = different_sha256(&recorded, &recorded);
            assert_eq!(changed.len(), 64);
            assert_ne!(changed, recorded);
            assert!(changed.bytes().all(|byte| byte.is_ascii_hexdigit()));
            assert!(changed.bytes().all(|byte| !byte.is_ascii_uppercase()));
        }
    }

    #[test]
    fn a_valid_report_with_unrelated_error_counters_still_passes_only_by_conjunction() {
        let report = CheckerReport {
            valid: true,
            errors: 1,
            anomalies: 2,
            truncated: true,
            layout_unverified: 3,
            ..CheckerReport::default()
        };
        assert!(checker_passed(0, &report));
        assert!(!checker_passed(1, &report));
    }

    #[test]
    fn no_claim_key_appears_on_a_serialized_checker_result() {
        let result = CheckerResult {
            trigger: CheckerTrigger::OnDemand,
            args: Vec::new(),
            started_at: "2026-12-06T15:40:20Z".to_owned(),
            ended_at: "2026-12-06T15:40:21Z".to_owned(),
            exit_code: 0,
            log_length: 1,
            log_sha256: "a".repeat(64),
            report: Some(CheckerReport {
                valid: true,
                ..CheckerReport::default()
            }),
            raw_stdout_ref: "pipeline/checker-1.stdout.txt".to_owned(),
            raw_stderr_ref: "pipeline/checker-1.stderr.txt".to_owned(),
        };
        let value: Value = serde_json::to_value(&result).expect("serializes");
        assert_eq!(find_forbidden_claim_key(&value), None);
    }
}
