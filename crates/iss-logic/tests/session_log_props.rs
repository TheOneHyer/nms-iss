// Feature: diagnosis-probes, Property 13: Session log round trip
//! Property test for `Session_Log` JSON Lines round trips.

use iss_logic::session_log::{
    AnomalyData, DroppedData, ErrorData, ExceptionData, LogSummary, MarkerData, OverlapData,
    Record, RecordBody, SkippedHookData, Truncation, summarize, validate_log,
};
use proptest::prelude::*;
use serde_json::{Map, Value};

type Entry = (String, String, RecordBody);

fn probe_name() -> impl Strategy<Value = String> {
    prop_oneof![
        prop::sample::select(&[
            "take_trace",
            "reach_watch",
            "inventory_layout",
            "picker_scroll",
            "item_names",
            "entry_points",
        ])
        .prop_map(str::to_owned),
        "[a-z][a-z0-9_]{0,12}",
    ]
}

fn record_probe() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => probe_name(),
        1 => Just("session".to_owned()),
    ]
}

fn probe_list() -> impl Strategy<Value = Vec<String>> {
    prop::collection::btree_set(probe_name(), 1..5).prop_map(|names| names.into_iter().collect())
}

fn timestamp() -> impl Strategy<Value = String> {
    (
        2020u32..2035,
        1u32..=12,
        1u32..=28,
        0u32..24,
        0u32..60,
        0u32..60,
    )
        .prop_map(|(year, month, day, hour, minute, second)| {
            format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
        })
}

fn session_id() -> impl Strategy<Value = String> {
    (0u32..24, 0u32..60, 0u32..60, any::<u16>()).prop_map(|(hour, minute, second, suffix)| {
        format!("20261206T{hour:02}{minute:02}{second:02}Z-{suffix:04x}")
    })
}

fn version() -> impl Strategy<Value = String> {
    (0u32..1_000_000, 0u32..100, 0u32..100)
        .prop_map(|(major, minor, patch)| format!("{major}.{minor}.{patch}"))
}

fn json_key() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_]{0,12}"
}

fn json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(Value::from),
        any::<String>().prop_map(Value::String),
    ];

    leaf.prop_recursive(3, 32, 4, |inner| {
        let array = prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array);
        let object = prop::collection::vec((json_key(), inner), 0..4)
            .prop_map(|entries| Value::Object(entries.into_iter().collect()));
        prop_oneof![array, object]
    })
}

fn data_object() -> impl Strategy<Value = Map<String, Value>> {
    prop::collection::vec((json_key(), json_value()), 0..5)
        .prop_map(|entries| entries.into_iter().collect())
}

fn observation_body() -> impl Strategy<Value = RecordBody> {
    (
        data_object(),
        prop::option::of(any::<bool>()),
        prop::option::of(any::<u64>()),
        prop::option::of(any::<bool>()),
        prop::option::of(any::<u64>()),
    )
        .prop_map(
            |(data, layout_unverified, thread, on_game_thread, marker)| RecordBody::Observation {
                data,
                layout_unverified,
                thread,
                on_game_thread,
                marker,
            },
        )
}

fn marker_body() -> impl Strategy<Value = RecordBody> {
    any::<u64>().prop_map(|number| RecordBody::Marker {
        data: MarkerData { number },
    })
}

fn anomaly_body() -> impl Strategy<Value = RecordBody> {
    any::<String>().prop_map(|reason| RecordBody::Anomaly {
        data: AnomalyData { reason },
    })
}

fn error_body() -> impl Strategy<Value = RecordBody> {
    any::<String>().prop_map(|message| RecordBody::Error {
        data: ErrorData { message },
    })
}

fn exception_body() -> impl Strategy<Value = RecordBody> {
    (any::<String>(), any::<String>()).prop_map(|(hook, traceback)| RecordBody::Exception {
        data: ExceptionData { hook, traceback },
    })
}

fn skipped_hook_body() -> impl Strategy<Value = RecordBody> {
    (any::<String>(), any::<String>()).prop_map(|(hook, reason)| RecordBody::SkippedHook {
        data: SkippedHookData { hook, reason },
    })
}

fn overlap_body() -> impl Strategy<Value = RecordBody> {
    (
        any::<String>(),
        prop::collection::vec(any::<String>(), 0..5),
    )
        .prop_map(|(hook, owners)| RecordBody::Overlap {
            data: OverlapData { hook, owners },
        })
}

fn dropped_body() -> impl Strategy<Value = RecordBody> {
    (any::<String>(), any::<u64>(), any::<u64>()).prop_map(|(hook, count, window)| {
        RecordBody::Dropped {
            data: DroppedData {
                hook,
                count,
                window,
            },
        }
    })
}

fn arbitrary_body() -> impl Strategy<Value = RecordBody> {
    prop_oneof![
        5 => observation_body(),
        1 => marker_body(),
        1 => anomaly_body(),
        1 => error_body(),
        1 => exception_body(),
        1 => skipped_hook_body(),
        1 => overlap_body(),
        1 => dropped_body(),
    ]
}

fn entry(body: impl Strategy<Value = RecordBody>) -> impl Strategy<Value = Entry> {
    (record_probe(), timestamp(), body)
}

fn arbitrary_entry() -> impl Strategy<Value = Entry> {
    entry(arbitrary_body())
}

fn mandatory_entries() -> impl Strategy<Value = Vec<Entry>> {
    (
        entry(observation_body()),
        entry(marker_body()),
        entry(anomaly_body()),
        entry(error_body()),
        entry(exception_body()),
        entry(skipped_hook_body()),
        entry(overlap_body()),
        entry(dropped_body()),
    )
        .prop_map(
            |(observation, marker, anomaly, error, exception, skipped_hook, overlap, dropped)| {
                vec![
                    observation,
                    marker,
                    anomaly,
                    error,
                    exception,
                    skipped_hook,
                    overlap,
                    dropped,
                ]
            },
        )
}

fn session_entries() -> impl Strategy<Value = Vec<Entry>> {
    (
        mandatory_entries(),
        prop::collection::vec(arbitrary_entry(), 0..24),
    )
        .prop_map(|(mut mandatory, extra)| {
            mandatory.extend(extra);
            mandatory
        })
}

fn header_record() -> impl Strategy<Value = Record> {
    (
        session_id(),
        "[0-9]{1,9}",
        version(),
        version(),
        any::<bool>(),
        probe_list(),
        timestamp(),
    )
        .prop_map(
            |(session_id, game_build, nmspy, pymhf, build_mismatch, probes, started_at)| Record {
                seq: 0,
                t: started_at.clone(),
                probe: "session".to_owned(),
                body: RecordBody::Header {
                    schema: 1,
                    session_id,
                    game_build,
                    nmspy,
                    pymhf,
                    build_mismatch,
                    probes,
                    started_at,
                },
            },
        )
}

fn session_records() -> impl Strategy<Value = Vec<Record>> {
    (header_record(), session_entries(), timestamp(), timestamp()).prop_map(
        |(header, entries, close_t, ended_at)| {
            let observation_count = u64::try_from(
                entries
                    .iter()
                    .filter(|(_, _, body)| matches!(body, RecordBody::Observation { .. }))
                    .count(),
            )
            .expect("the number of generated observations fits in u64");

            let mut records = Vec::with_capacity(entries.len() + 2);
            records.push(header);

            let mut seq = 1u64;
            for (probe, t, body) in entries {
                records.push(Record {
                    seq,
                    t,
                    probe,
                    body,
                });
                seq += 1;
            }

            records.push(Record {
                seq,
                t: close_t,
                probe: "session".to_owned(),
                body: RecordBody::Close {
                    ended_at,
                    observation_count,
                },
            });
            records
        },
    )
}

fn expected_summary(records: &[Record]) -> LogSummary {
    let mut summary = LogSummary::default();
    for record in records {
        *summary.by_probe.entry(record.probe.clone()).or_insert(0) += 1;
        *summary
            .by_kind
            .entry(record.body.kind_name().to_owned())
            .or_insert(0) += 1;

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

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 7.2, 7.3, 11.1**
    #[test]
    fn session_log_round_trip(records in session_records()) {
        let text = records
            .iter()
            .map(|record| serde_json::to_string(record).expect("generated record serializes"))
            .collect::<Vec<_>>()
            .join("\n");

        let report = validate_log(&text);
        prop_assert!(report.errors.is_empty(), "{:?}", report.errors);
        prop_assert!(report.truncated.is_none(), "{:?}", report.truncated);
        prop_assert!(report.is_valid());
        prop_assert_eq!(&report.records, &records);
        prop_assert_eq!(summarize(&report.records), expected_summary(&records));
    }
}
// Feature: diagnosis-probes, Property 14: Session log corruption is located
// Property test for locating corruption in a `Session_Log`.

#[derive(Debug, Clone)]
enum Corruption {
    /// Replace the 1-based line with invalid JSON.
    BadJson { line: usize },
    /// Remove a required common field from the 1-based line.
    MissingRequiredField { line: usize, field: &'static str },
    /// Swap the sequence numbers of two non-header records (0-based indexes).
    SwapSeq { first: usize, second: usize },
    /// Drop the closing record.
    RemoveClose,
}

#[derive(Debug)]
struct CorruptedSession {
    records: Vec<Record>,
    corruption: Corruption,
}

fn required_common_field() -> impl Strategy<Value = &'static str> {
    prop::sample::select(&["seq", "t", "probe", "kind"])
}

fn corruption(line_count: usize) -> impl Strategy<Value = Corruption> {
    let line = 1..=line_count;
    // Index 0 is the header, whose seq is checked separately; the sequence rule
    // starts at the second record.
    let swap_index = 1..line_count;

    prop_oneof![
        3 => line.clone().prop_map(|line| Corruption::BadJson { line }),
        3 => (line, required_common_field())
            .prop_map(|(line, field)| Corruption::MissingRequiredField { line, field }),
        3 => (swap_index.clone(), swap_index)
            .prop_filter("swap distinct records", |(first, second)| first != second)
            .prop_map(|(first, second)| Corruption::SwapSeq { first, second }),
        1 => Just(Corruption::RemoveClose),
    ]
}

fn corrupted_session() -> impl Strategy<Value = CorruptedSession> {
    session_records().prop_flat_map(|records| {
        let corruption = corruption(records.len());
        (Just(records), corruption).prop_map(|(records, corruption)| CorruptedSession {
            records,
            corruption,
        })
    })
}

fn render_record_lines(records: &[Record]) -> Vec<String> {
    records
        .iter()
        .map(|record| serde_json::to_string(record).expect("generated record serializes"))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 11.2, 11.3, 11.4**
    #[test]
    fn session_log_corruption_is_located(case in corrupted_session()) {
        let CorruptedSession { mut records, corruption } = case;

        match corruption {
            Corruption::BadJson { line } => {
                let mut lines = render_record_lines(&records);
                lines[line - 1] = "{not json".to_owned();

                let report = validate_log(&lines.join("\n"));

                prop_assert!(!report.errors.is_empty());
                prop_assert!(
                    report.errors.iter().all(|error| error.line == line),
                    "{:?}",
                    report.errors
                );
                prop_assert_eq!(report.errors[0].line, line);
            }
            Corruption::MissingRequiredField { line, field } => {
                let mut lines = render_record_lines(&records);
                let mut value: Value = serde_json::from_str(&lines[line - 1])
                    .expect("generated record is JSON");
                let removed = value
                    .as_object_mut()
                    .expect("generated record is an object")
                    .remove(field);
                prop_assert!(
                    removed.is_some(),
                    "required field {field} was absent from the generated record"
                );
                lines[line - 1] =
                    serde_json::to_string(&value).expect("mutated record serializes");

                let report = validate_log(&lines.join("\n"));

                prop_assert!(!report.errors.is_empty());
                prop_assert!(
                    report.errors.iter().all(|error| error.line == line),
                    "{:?}",
                    report.errors
                );
                prop_assert_eq!(report.errors[0].line, line);
            }
            Corruption::SwapSeq { first, second } => {
                let mut seqs: Vec<u64> = records.iter().map(|record| record.seq).collect();
                seqs.swap(first, second);
                let first_out_of_order = (1..seqs.len())
                    .find(|&index| seqs[index] <= seqs[index - 1])
                    .expect("swapping distinct sequence numbers breaks the order");

                for (record, seq) in records.iter_mut().zip(seqs.iter().copied()) {
                    record.seq = seq;
                }
                let report = validate_log(&render_record_lines(&records).join("\n"));

                prop_assert!(!report.errors.is_empty());
                prop_assert!(
                    report.errors[0].message.contains("not greater"),
                    "{:?}",
                    report.errors
                );
                prop_assert_eq!(report.errors[0].line, first_out_of_order + 1);
            }
            Corruption::RemoveClose => {
                let mut lines = render_record_lines(&records);
                lines.pop();

                let report = validate_log(&lines.join("\n"));

                prop_assert!(report.errors.is_empty(), "{:?}", report.errors);
                prop_assert_eq!(
                    report.truncated,
                    Some(Truncation {
                        last_seq: Some(records[records.len() - 2].seq),
                    })
                );
                prop_assert!(!report.is_valid());
            }
        }
    }
}
// Feature: diagnosis-probes, Property 15: Summary counts equal a fold over records
// Property test for `Session_Log` summary counts.

use std::collections::BTreeMap;

/// Independent kind labels so the fold does not rely on `RecordBody::kind_name`.
fn folded_kind(body: &RecordBody) -> &'static str {
    match body {
        RecordBody::Header { .. } => "header",
        RecordBody::Observation { .. } => "observation",
        RecordBody::Marker { .. } => "marker",
        RecordBody::Anomaly { .. } => "anomaly",
        RecordBody::Error { .. } => "error",
        RecordBody::Exception { .. } => "exception",
        RecordBody::SkippedHook { .. } => "skipped-hook",
        RecordBody::Overlap { .. } => "overlap",
        RecordBody::Dropped { .. } => "dropped",
        RecordBody::Close { .. } => "close",
    }
}

#[derive(Debug, Default)]
struct FoldedCounts {
    by_probe: BTreeMap<String, u64>,
    by_kind: BTreeMap<String, u64>,
    errors: u64,
    anomalies: u64,
    layout_unverified: u64,
    skipped_hooks: u64,
    dropped_records: u64,
}

/// A plain fold over the generated records, independent of `summarize`.
fn fold_counts(records: &[Record]) -> FoldedCounts {
    records
        .iter()
        .fold(FoldedCounts::default(), |mut counts, record| {
            *counts.by_probe.entry(record.probe.clone()).or_insert(0) += 1;
            *counts
                .by_kind
                .entry(folded_kind(&record.body).to_owned())
                .or_insert(0) += 1;

            match &record.body {
                RecordBody::Observation {
                    layout_unverified: Some(true),
                    ..
                } => counts.layout_unverified += 1,
                RecordBody::Anomaly { .. } => counts.anomalies += 1,
                RecordBody::Error { .. } => counts.errors += 1,
                RecordBody::SkippedHook { .. } => counts.skipped_hooks += 1,
                RecordBody::Dropped { .. } => counts.dropped_records += 1,
                _ => {}
            }

            counts
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 11.5**
    #[test]
    fn summary_counts_equal_a_fold_over_records(records in session_records()) {
        let summary = summarize(&records);
        let folded = fold_counts(&records);

        prop_assert_eq!(summary.by_probe, folded.by_probe);
        prop_assert_eq!(summary.by_kind, folded.by_kind);
        prop_assert_eq!(summary.errors, folded.errors);
        prop_assert_eq!(summary.anomalies, folded.anomalies);
        prop_assert_eq!(summary.layout_unverified, folded.layout_unverified);
        prop_assert_eq!(summary.skipped_hooks, folded.skipped_hooks);
        prop_assert_eq!(summary.dropped_records, folded.dropped_records);
    }
}
