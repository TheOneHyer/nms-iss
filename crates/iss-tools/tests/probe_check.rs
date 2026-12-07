//! Integration tests for `iss-tools probe-check <session.jsonl>`.
//!
//! Fixture logs are written only under `tempfile` directories. Each fixture is
//! JSON Lines: a session header, probe records, and normally a closing record.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

const T0: &str = "2026-12-06T15:00:00Z";
const T1: &str = "2026-12-06T15:00:01Z";

fn header() -> Value {
    json!({
        "seq": 0,
        "t": T0,
        "probe": "session",
        "kind": "header",
        "schema": 1,
        "session_id": "20261206T150000Z-3fa2",
        "game_build": "187408",
        "nmspy": "187080.0",
        "pymhf": "0.2.5",
        "build_mismatch": true,
        "probes": ["inventory_layout", "reach_watch"],
        "started_at": T0,
    })
}

fn observation(seq: u64, probe: &str, layout_unverified: bool) -> Value {
    json!({
        "seq": seq,
        "t": T1,
        "probe": probe,
        "kind": "observation",
        "data": { "store": 2, "before": 10 },
        "layout_unverified": layout_unverified,
        "thread": 4242,
        "on_game_thread": true,
        "marker": 1,
    })
}

fn marker(seq: u64) -> Value {
    json!({
        "seq": seq,
        "t": T1,
        "probe": "inventory_layout",
        "kind": "marker",
        "data": { "number": 1 },
    })
}

fn anomaly(seq: u64) -> Value {
    json!({
        "seq": seq,
        "t": T1,
        "probe": "inventory_layout",
        "kind": "anomaly",
        "data": { "reason": "implausible length" },
    })
}

fn skipped_hook(seq: u64) -> Value {
    json!({
        "seq": seq,
        "t": T1,
        "probe": "reach_watch",
        "kind": "skipped-hook",
        "data": {
            "hook": "nmspy.cGcInventoryStore.Remove",
            "reason": "ambiguous",
        },
    })
}

fn dropped(seq: u64) -> Value {
    json!({
        "seq": seq,
        "t": T1,
        "probe": "reach_watch",
        "kind": "dropped",
        "data": {
            "hook": "nmspy.cGcInventoryStore.Add",
            "count": 12,
            "window": 41,
        },
    })
}

fn close(seq: u64) -> Value {
    json!({
        "seq": seq,
        "t": "2026-12-06T15:10:00Z",
        "probe": "session",
        "kind": "close",
        "ended_at": "2026-12-06T15:10:00Z",
        "observation_count": 1,
    })
}

fn valid_records() -> Vec<Value> {
    vec![
        header(),
        observation(1, "inventory_layout", true),
        marker(2),
        anomaly(3),
        skipped_hook(4),
        dropped(5),
        close(6),
    ]
}

fn render(records: &[Value]) -> String {
    let mut text = records
        .iter()
        .map(|record| serde_json::to_string(record).expect("record serializes"))
        .collect::<Vec<_>>()
        .join("\n");
    text.push('\n');
    text
}

fn write_log(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, text).expect("write fixture log");
    path
}

fn run(path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_iss-tools"))
        .arg("probe-check")
        .arg(path)
        .output()
        .expect("run iss-tools probe-check")
}

fn run_json(path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_iss-tools"))
        .arg("probe-check")
        .arg(path)
        .arg("--format")
        .arg("json")
        .output()
        .expect("run iss-tools probe-check --format json")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn valid_log_prints_summary_and_exits_zero() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = write_log(tmp.path(), "session.jsonl", &render(&valid_records()));

    let out = run(&path);
    let text = stdout(&out);

    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert!(text.contains("by probe:"), "stdout: {text}");
    assert!(text.contains("  inventory_layout: 3"), "stdout: {text}");
    assert!(text.contains("  reach_watch: 2"), "stdout: {text}");
    assert!(text.contains("  session: 2"), "stdout: {text}");
    assert!(text.contains("by kind:"), "stdout: {text}");
    assert!(text.contains("  header: 1"), "stdout: {text}");
    assert!(text.contains("  observation: 1"), "stdout: {text}");
    assert!(text.contains("  close: 1"), "stdout: {text}");
    assert!(text.contains("errors: 0"), "stdout: {text}");
    assert!(text.contains("anomalies: 1"), "stdout: {text}");
    assert!(text.contains("layout-unverified: 1"), "stdout: {text}");
    assert!(text.contains("skipped hooks: 1"), "stdout: {text}");
    assert!(text.contains("dropped records: 1"), "stdout: {text}");
    assert!(text.contains("valid: true"), "stdout: {text}");
}

#[test]
fn valid_log_json_format_has_summary_and_no_errors() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = write_log(tmp.path(), "session.jsonl", &render(&valid_records()));

    let out = run_json(&path);
    let text = stdout(&out);
    let report: Value = serde_json::from_str(&text).expect("valid JSON report");

    assert_eq!(out.status.code(), Some(0), "stderr: {}", stderr(&out));
    assert_eq!(report["valid"], true);
    assert_eq!(report["records"], 7);
    assert_eq!(report["by_probe"]["inventory_layout"], 3);
    assert_eq!(report["by_kind"]["observation"], 1);
    assert_eq!(report["errors"], 0);
    assert_eq!(report["anomalies"], 1);
    assert_eq!(report["layout_unverified"], 1);
    assert_eq!(report["skipped_hooks"], 1);
    assert_eq!(report["dropped_records"], 1);
    assert_eq!(report["validation_errors"], json!([]));
    assert_eq!(report["truncated"], false);
    assert_eq!(report["last_seq"], Value::Null);
}

#[test]
fn bad_json_line_is_reported_with_line_number() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let good = valid_records();
    let lines = [
        serde_json::to_string(&good[0]).expect("header serializes"),
        "{not json".to_string(),
        serde_json::to_string(&good[1]).expect("observation serializes"),
        serde_json::to_string(&good[6]).expect("close serializes"),
    ];
    let path = write_log(
        tmp.path(),
        "bad-json.jsonl",
        &format!("{}\n", lines.join("\n")),
    );

    let out = run(&path);
    let text = stdout(&out);

    assert_eq!(out.status.code(), Some(1), "stderr: {}", stderr(&out));
    assert!(text.contains("valid: false"), "stdout: {text}");
    assert!(text.contains("error: line 2:"), "stdout: {text}");
    assert!(text.contains("invalid record"), "stdout: {text}");
}

#[test]
fn out_of_order_seq_is_reported_with_first_bad_line() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let records = vec![
        header(),
        observation(1, "inventory_layout", false),
        observation(1, "inventory_layout", false),
        close(2),
    ];
    let path = write_log(tmp.path(), "bad-seq.jsonl", &render(&records));

    let out = run(&path);
    let text = stdout(&out);

    assert_eq!(out.status.code(), Some(1), "stderr: {}", stderr(&out));
    assert!(text.contains("error: line 3:"), "stdout: {text}");
    assert!(text.contains("not greater"), "stdout: {text}");
}

#[test]
fn missing_header_field_is_reported_on_line_one() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut records = valid_records();
    records[0]
        .as_object_mut()
        .expect("header is an object")
        .remove("nmspy");
    let path = write_log(tmp.path(), "bad-header.jsonl", &render(&records));

    let out = run(&path);
    let text = stdout(&out);

    assert_eq!(out.status.code(), Some(1), "stderr: {}", stderr(&out));
    assert!(text.contains("error: line 1:"), "stdout: {text}");
    assert!(text.contains("nmspy"), "stdout: {text}");
}

#[test]
fn missing_close_record_is_reported_as_truncated_with_last_seq() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut records = valid_records();
    records.pop();
    let path = write_log(tmp.path(), "truncated.jsonl", &render(&records));

    let out = run(&path);
    let text = stdout(&out);

    assert_eq!(out.status.code(), Some(1), "stderr: {}", stderr(&out));
    assert!(text.contains("valid: false"), "stdout: {text}");
    assert!(text.contains("error:"), "stdout: {text}");
    assert!(text.contains("truncated"), "stdout: {text}");
    assert!(text.contains("last valid seq: 5"), "stdout: {text}");

    let json_out = run_json(&path);
    let json_text = stdout(&json_out);
    let report: Value = serde_json::from_str(&json_text).expect("valid JSON report");
    assert_eq!(json_out.status.code(), Some(1));
    assert_eq!(report["valid"], false);
    assert_eq!(report["truncated"], true);
    assert_eq!(report["last_seq"], 5);
    assert_eq!(report["validation_errors"][0]["line"], Value::Null);
}
