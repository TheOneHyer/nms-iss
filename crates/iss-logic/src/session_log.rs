//! `Session_Log` record model, validation, and summary.
//!
//! A `Session_Log` is JSON Lines: one record per line, starting with a `header`
//! record and ending with a `close` record. [`validate_log`] checks the header,
//! every record's required fields, strictly increasing sequence numbers, and
//! the closing record. [`summarize`] counts records by probe and kind.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// One `Session_Log` record: the common fields plus its kind-specific body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// Strictly increasing sequence number. The header has sequence 0.
    pub seq: u64,
    /// RFC 3339 UTC timestamp.
    pub t: String,
    /// Name of the probe that wrote the record.
    pub probe: String,
    /// Kind-specific fields.
    #[serde(flatten)]
    pub body: RecordBody,
}

/// The kind-specific body of a `Session_Log` record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum RecordBody {
    /// First record: identifies the session. `seq` is 0 and `probe` is `session`.
    Header {
        schema: u32,
        session_id: String,
        game_build: String,
        nmspy: String,
        pymhf: String,
        build_mismatch: bool,
        probes: Vec<String>,
        started_at: String,
    },
    /// One observed value. `data` is an arbitrary JSON object.
    Observation {
        data: Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layout_unverified: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on_game_thread: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        marker: Option<u64>,
    },
    /// A user marker-hotkey press.
    Marker { data: MarkerData },
    /// A probe-detected anomaly, such as an implausible length.
    Anomaly { data: AnomalyData },
    /// A probe error, such as a refused output path.
    Error { data: ErrorData },
    /// An exception caught from a probe hook body.
    Exception { data: ExceptionData },
    /// A hook that was not installed, with its reason.
    SkippedHook { data: SkippedHookData },
    /// An NMS.rs overlap recorded when a hook installs.
    Overlap { data: OverlapData },
    /// Records dropped by the per-hook rate limiter.
    Dropped { data: DroppedData },
    /// Last record: end time and the number of observation records.
    Close {
        ended_at: String,
        observation_count: u64,
    },
}

impl RecordBody {
    /// The `kind` string used in the `Session_Log`.
    #[must_use]
    pub const fn kind_name(&self) -> &'static str {
        match self {
            Self::Header { .. } => "header",
            Self::Observation { .. } => "observation",
            Self::Marker { .. } => "marker",
            Self::Anomaly { .. } => "anomaly",
            Self::Error { .. } => "error",
            Self::Exception { .. } => "exception",
            Self::SkippedHook { .. } => "skipped-hook",
            Self::Overlap { .. } => "overlap",
            Self::Dropped { .. } => "dropped",
            Self::Close { .. } => "close",
        }
    }
}

/// Payload of a `marker` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerData {
    pub number: u64,
}

/// Payload of an `anomaly` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnomalyData {
    pub reason: String,
}

/// Payload of an `error` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorData {
    pub message: String,
}

/// Payload of an `exception` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExceptionData {
    pub hook: String,
    pub traceback: String,
}

/// Payload of a `skipped-hook` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedHookData {
    pub hook: String,
    pub reason: String,
}

/// Payload of an `overlap` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlapData {
    pub hook: String,
    pub owners: Vec<String>,
}

/// Payload of a `dropped` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DroppedData {
    pub hook: String,
    pub count: u64,
    pub window: u64,
}

/// One validation error, located by its 1-based line in the `Session_Log`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogError {
    pub line: usize,
    pub message: String,
}

/// A `Session_Log` with no closing record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Truncation {
    /// Sequence number of the last valid record, or `None` when no record parsed.
    pub last_seq: Option<u64>,
}

/// Result of validating a `Session_Log`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LogReport {
    /// Records that parsed, in file order.
    pub records: Vec<Record>,
    /// Errors with their line numbers.
    pub errors: Vec<LogError>,
    /// Set when the log has no closing record.
    pub truncated: Option<Truncation>,
}

impl LogReport {
    /// True when there are no errors and the log has a closing record.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty() && self.truncated.is_none()
    }
}

/// Counts of `Session_Log` records for `probe-check`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogSummary {
    /// Record count per probe name.
    pub by_probe: BTreeMap<String, u64>,
    /// Record count per `kind` string.
    pub by_kind: BTreeMap<String, u64>,
    /// Number of `error` records.
    pub errors: u64,
    /// Number of `anomaly` records.
    pub anomalies: u64,
    /// Number of `observation` records marked `layout_unverified`.
    pub layout_unverified: u64,
    /// Number of `skipped-hook` records.
    pub skipped_hooks: u64,
    /// Number of `dropped` records.
    pub dropped_records: u64,
}

/// Validates the header, each record, the sequence, and the closing record.
///
/// The first line must be a `header` record with every field required by
/// Requirement 7.2, `seq` 0, and `probe` set to `session`. Every later line
/// must be a valid record. Sequence numbers must be strictly increasing.
/// A log without a `close` record is reported as truncated with the last
/// valid sequence number.
#[must_use]
pub fn validate_log(text: &str) -> LogReport {
    let mut report = LogReport::default();
    let mut previous_seq: Option<u64> = None;
    let mut last_seq: Option<u64> = None;
    let mut saw_close = false;
    let mut saw_any_line = false;

    for (index, line) in text.lines().enumerate() {
        let line_number = index + 1;
        saw_any_line = true;

        let record: Record = match serde_json::from_str(line) {
            Ok(record) => record,
            Err(error) => {
                report.errors.push(LogError {
                    line: line_number,
                    message: format!("invalid record: {error}"),
                });
                continue;
            }
        };

        if line_number == 1 {
            match &record.body {
                RecordBody::Header { .. } => {
                    if record.seq != 0 {
                        report.errors.push(LogError {
                            line: line_number,
                            message: format!(
                                "session header must have seq 0, found {}",
                                record.seq
                            ),
                        });
                    }
                    if record.probe != "session" {
                        report.errors.push(LogError {
                            line: line_number,
                            message: format!(
                                "session header probe must be `session`, found `{}`",
                                record.probe
                            ),
                        });
                    }
                }
                other => {
                    report.errors.push(LogError {
                        line: line_number,
                        message: format!(
                            "first record must be a session header, found `{}`",
                            other.kind_name()
                        ),
                    });
                }
            }
        }

        if let Some(previous) = previous_seq
            && record.seq <= previous
        {
            report.errors.push(LogError {
                line: line_number,
                message: format!(
                    "sequence number {} is not greater than previous sequence number {previous}",
                    record.seq
                ),
            });
        }
        previous_seq = Some(record.seq);
        last_seq = Some(record.seq);
        saw_close |= matches!(&record.body, RecordBody::Close { .. });
        report.records.push(record);
    }

    if !saw_any_line {
        report.errors.push(LogError {
            line: 1,
            message: "missing session header".to_string(),
        });
    }

    if !saw_close {
        report.truncated = Some(Truncation { last_seq });
    }

    report
}

/// Counts records by probe and kind, plus the special record counts.
#[must_use]
pub fn summarize(records: &[Record]) -> LogSummary {
    let mut summary = LogSummary::default();

    for record in records {
        increment(&mut summary.by_probe, &record.probe);
        increment(&mut summary.by_kind, record.body.kind_name());

        match &record.body {
            RecordBody::Observation {
                layout_unverified: Some(true),
                ..
            } => summary.layout_unverified += 1,
            RecordBody::Anomaly { .. } => summary.anomalies += 1,
            RecordBody::Error { .. } => summary.errors += 1,
            RecordBody::SkippedHook { .. } => summary.skipped_hooks += 1,
            RecordBody::Dropped { .. } => summary.dropped_records += 1,
            _ => {}
        }
    }

    summary
}

fn increment(counts: &mut BTreeMap<String, u64>, key: &str) {
    *counts.entry(key.to_owned()).or_insert(0) += 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn object(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            _ => panic!("expected a JSON object"),
        }
    }

    fn header() -> Record {
        Record {
            seq: 0,
            t: "2026-12-06T15:00:00Z".to_string(),
            probe: "session".to_string(),
            body: RecordBody::Header {
                schema: 1,
                session_id: "20261206T150000Z-3fa2".to_string(),
                game_build: "187408".to_string(),
                nmspy: "187080.0".to_string(),
                pymhf: "0.2.5".to_string(),
                build_mismatch: true,
                probes: vec!["take_trace".to_string()],
                started_at: "2026-12-06T15:00:00Z".to_string(),
            },
        }
    }

    fn sample_records() -> Vec<Record> {
        let t = || "2026-12-06T15:00:01Z".to_string();
        vec![
            header(),
            Record {
                seq: 1,
                t: t(),
                probe: "take_trace".to_string(),
                body: RecordBody::Observation {
                    data: object(json!({ "store": 2, "before": 10 })),
                    layout_unverified: Some(true),
                    thread: Some(4242),
                    on_game_thread: Some(true),
                    marker: Some(1),
                },
            },
            Record {
                seq: 2,
                t: t(),
                probe: "take_trace".to_string(),
                body: RecordBody::Marker {
                    data: MarkerData { number: 1 },
                },
            },
            Record {
                seq: 3,
                t: t(),
                probe: "take_trace".to_string(),
                body: RecordBody::Anomaly {
                    data: AnomalyData {
                        reason: "negative length".to_string(),
                    },
                },
            },
            Record {
                seq: 4,
                t: t(),
                probe: "take_trace".to_string(),
                body: RecordBody::Error {
                    data: ErrorData {
                        message: "output path escapes the session directory".to_string(),
                    },
                },
            },
            Record {
                seq: 5,
                t: t(),
                probe: "take_trace".to_string(),
                body: RecordBody::Exception {
                    data: ExceptionData {
                        hook: "nmspy.cGcInventoryStore.Add".to_string(),
                        traceback: "Traceback (most recent call last): ...".to_string(),
                    },
                },
            },
            Record {
                seq: 6,
                t: t(),
                probe: "take_trace".to_string(),
                body: RecordBody::SkippedHook {
                    data: SkippedHookData {
                        hook: "nmspy.cGcInventoryStore.Remove".to_string(),
                        reason: "ambiguous".to_string(),
                    },
                },
            },
            Record {
                seq: 7,
                t: t(),
                probe: "take_trace".to_string(),
                body: RecordBody::Overlap {
                    data: OverlapData {
                        hook: "nmspy.cGcInventoryStore.Add".to_string(),
                        owners: vec!["QuickTransferAll/ADD".to_string()],
                    },
                },
            },
            Record {
                seq: 8,
                t: t(),
                probe: "take_trace".to_string(),
                body: RecordBody::Dropped {
                    data: DroppedData {
                        hook: "nmspy.cGcInventoryStore.Add".to_string(),
                        count: 12,
                        window: 41,
                    },
                },
            },
            Record {
                seq: 9,
                t: t(),
                probe: "session".to_string(),
                body: RecordBody::Close {
                    ended_at: "2026-12-06T15:10:00Z".to_string(),
                    observation_count: 1,
                },
            },
        ]
    }

    fn render(records: &[Record]) -> String {
        records
            .iter()
            .map(|record| serde_json::to_string(record).expect("record serializes"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn valid_log_has_no_errors_and_expected_summary() {
        let records = sample_records();
        let report = validate_log(&render(&records));

        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.truncated.is_none());
        assert!(report.is_valid());
        assert_eq!(report.records, records);

        let summary = summarize(&report.records);
        assert_eq!(summary.by_probe.get("session"), Some(&2));
        assert_eq!(summary.by_probe.get("take_trace"), Some(&8));
        assert_eq!(summary.by_kind.get("header"), Some(&1));
        assert_eq!(summary.by_kind.get("observation"), Some(&1));
        assert_eq!(summary.by_kind.get("skipped-hook"), Some(&1));
        assert_eq!(summary.by_kind.get("close"), Some(&1));
        assert_eq!(summary.errors, 1);
        assert_eq!(summary.anomalies, 1);
        assert_eq!(summary.layout_unverified, 1);
        assert_eq!(summary.skipped_hooks, 1);
        assert_eq!(summary.dropped_records, 1);
    }

    #[test]
    fn bad_json_line_is_reported_with_its_line_number() {
        let records = sample_records();
        let mut lines: Vec<String> = records
            .iter()
            .map(|record| serde_json::to_string(record).expect("record serializes"))
            .collect();
        lines[1] = "{not json".to_string();

        let report = validate_log(&lines.join("\n"));

        assert_eq!(report.errors.len(), 1);
        assert_eq!(report.errors[0].line, 2);
        assert!(report.truncated.is_none());
        assert_eq!(report.records.len(), records.len() - 1);
    }

    #[test]
    fn out_of_order_seq_reports_the_first_bad_line() {
        let mut records = sample_records();
        records[2].seq = records[1].seq;

        let report = validate_log(&render(&records));

        assert_eq!(report.errors.len(), 1);
        assert_eq!(report.errors[0].line, 3);
        assert!(report.errors[0].message.contains("not greater"));
        assert!(report.truncated.is_none());
    }

    #[test]
    fn missing_header_field_is_reported_on_line_one() {
        let records = sample_records();
        let mut lines: Vec<String> = records
            .iter()
            .map(|record| serde_json::to_string(record).expect("record serializes"))
            .collect();
        let mut header_json: Value = serde_json::from_str(&lines[0]).expect("header is JSON");
        header_json
            .as_object_mut()
            .expect("header is an object")
            .remove("nmspy");
        lines[0] = serde_json::to_string(&header_json).expect("header serializes");

        let report = validate_log(&lines.join("\n"));

        assert_eq!(report.errors.len(), 1);
        assert_eq!(report.errors[0].line, 1);
        assert!(report.errors[0].message.contains("nmspy"));
        assert!(report.truncated.is_none());
    }

    #[test]
    fn missing_close_record_is_truncated_with_last_seq() {
        let mut records = sample_records();
        records.pop();

        let report = validate_log(&render(&records));

        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.truncated, Some(Truncation { last_seq: Some(8) }));
        assert!(!report.is_valid());
    }
}
