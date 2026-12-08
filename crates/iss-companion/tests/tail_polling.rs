//! Integration tests for the real read-only `Session_Log` tail poller.
//!
//! Every fixture lives under a fresh `tempfile::TempDir`; these tests never
//! touch the real game, saves, backup folders, or Probe virtual environment.
//! The poller is driven through its injected clock/tick sources with real
//! files and real append handles, not mocks. The assertions cover the tail
//! contract: appended bytes are read once, split UTF-8/JSON lines are deferred
//! until complete, malformed and out-of-order lines are located, open/closed
//! state stays honest, and truncation, replacement, and unreadable logs stop
//! continuous tailing while preserving the bytes and records already captured.
//!
//! Covers Requirements 6.1-6.10, 15.3, and 17.4.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use iss_companion::{TailEvent, TailPollEvent, TailPoller, TailStatus, TailTime, TruncationReason};
use iss_logic::session_log::{
    AnomalyData, DroppedData, ErrorData, MarkerData, Record, RecordBody, SkippedHookData,
};
use serde_json::{Map, json};

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";
const ENDED_AT: &str = "2026-12-06T15:05:00Z";

fn record_line(seq: u64, probe: &str, body: RecordBody) -> String {
    let record = Record {
        seq,
        t: STARTED_AT.to_owned(),
        probe: probe.to_owned(),
        body,
    };
    let mut line = serde_json::to_string(&record).expect("record serializes");
    line.push('\n');
    line
}

fn header_line() -> String {
    record_line(
        0,
        "session",
        RecordBody::Header {
            schema: 1,
            session_id: SESSION_ID.to_owned(),
            game_build: "187408".to_owned(),
            nmspy: "187080.0".to_owned(),
            pymhf: "0.2.5".to_owned(),
            build_mismatch: true,
            probes: vec!["take_trace".to_owned()],
            started_at: STARTED_AT.to_owned(),
        },
    )
}

fn observation_line(seq: u64, value: &str) -> String {
    let data = Map::from_iter([("value".to_owned(), json!(value))]);
    record_line(
        seq,
        "take_trace",
        RecordBody::Observation {
            data,
            layout_unverified: None,
            thread: None,
            on_game_thread: None,
            marker: None,
        },
    )
}

fn marker_line(seq: u64, number: u64) -> String {
    record_line(
        seq,
        "take_trace",
        RecordBody::Marker {
            data: MarkerData { number },
        },
    )
}

fn close_line(seq: u64, observation_count: u64) -> String {
    record_line(
        seq,
        "session",
        RecordBody::Close {
            ended_at: ENDED_AT.to_owned(),
            observation_count,
        },
    )
}

fn append_bytes(path: &Path, bytes: &[u8]) {
    let mut writer = OpenOptions::new()
        .append(true)
        .open(path)
        .expect("open append writer");
    writer.write_all(bytes).expect("append bytes");
    writer.flush().expect("flush append writer");
}

fn subslice_position(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn tail_event(event: &TailPollEvent) -> Option<&TailEvent> {
    event.as_tail()
}

fn temp_log() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().expect("tempdir");
    let log = temp.path().join("session.jsonl");
    (temp, log)
}

fn integrity_record_lines() -> String {
    let layout_unverified = record_line(
        2,
        "take_trace",
        RecordBody::Observation {
            data: Map::from_iter([("snapshot".to_owned(), json!(1))]),
            layout_unverified: Some(true),
            thread: None,
            on_game_thread: None,
            marker: None,
        },
    );
    let anomaly = record_line(
        3,
        "take_trace",
        RecordBody::Anomaly {
            data: AnomalyData {
                reason: "fixture anomaly".to_owned(),
            },
        },
    );
    let error = record_line(
        4,
        "take_trace",
        RecordBody::Error {
            data: ErrorData {
                message: "fixture error".to_owned(),
            },
        },
    );
    let skipped = record_line(
        5,
        "take_trace",
        RecordBody::SkippedHook {
            data: SkippedHookData {
                hook: "nmspy.example.hook".to_owned(),
                reason: "ambiguous".to_owned(),
            },
        },
    );
    let dropped = record_line(
        6,
        "take_trace",
        RecordBody::Dropped {
            data: DroppedData {
                hook: "nmspy.example.hook".to_owned(),
                count: 2,
                window: 1,
            },
        },
    );
    format!("{layout_unverified}{anomaly}{error}{skipped}{dropped}")
}

#[test]
fn append_after_tail_reads_only_new_bytes_and_preserves_session_content() {
    let (_temp, log) = temp_log();
    let initial = format!(
        "{}{}{}",
        header_line(),
        observation_line(1, "before"),
        marker_line(2, 1)
    );
    fs::write(&log, &initial).expect("initial log");

    let mut poller = TailPoller::new(&log);
    let first = poller.poll_once_at(TailTime::from_unix_ms(1_000));
    assert_eq!(first.status(), TailStatus::Live);
    assert_eq!(first.bytes_read, initial.len() as u64);
    assert_eq!(poller.tail().records().len(), 3);
    assert!(
        first
            .events
            .iter()
            .any(|event| matches!(tail_event(event), Some(TailEvent::Header { line: 1, .. })))
    );

    let appended = format!("{}{}", observation_line(3, "after"), marker_line(4, 2));
    append_bytes(&log, appended.as_bytes());

    let second = poller.poll_once_at(TailTime::from_unix_ms(1_250));
    assert_eq!(second.bytes_read, appended.len() as u64);
    assert_eq!(
        second
            .records()
            .map(|record| record.seq)
            .collect::<Vec<_>>(),
        vec![3, 4]
    );
    assert_eq!(poller.tail().records().len(), 5);

    let unchanged = poller.poll_once_at(TailTime::from_unix_ms(1_500));
    assert_eq!(unchanged.bytes_read, 0);
    assert_eq!(unchanged.events, [] as [TailPollEvent; 0]);
    assert_eq!(
        fs::read(&log).expect("session bytes"),
        format!("{initial}{appended}").as_bytes(),
        "polling must not rewrite or truncate the Session_Log"
    );
}

#[test]
fn split_multibyte_character_is_deferred_until_complete() {
    let (_temp, log) = temp_log();
    let header = header_line();
    let observation = observation_line(1, "h\u{e9}llo \u{1f980} \u{4e16}\u{754c}");
    let expected = format!("{header}{observation}").into_bytes();
    let crab = "\u{1f980}".as_bytes();
    let crab_offset = subslice_position(observation.as_bytes(), crab).expect("crab in JSON");
    let split = header.len() + crab_offset + 2; // inside the four-byte crab

    fs::write(&log, &expected[..split]).expect("first byte chunk");
    let mut poller = TailPoller::new(&log);

    let first = poller.poll_once_at(TailTime::from_unix_ms(0));
    assert_eq!(first.bytes_read, split as u64);
    assert_eq!(poller.tail().records().len(), 1, "header only");
    assert_eq!(
        poller.tail().pending(),
        &expected[header.len()..split],
        "the incomplete UTF-8 sequence stays pending"
    );
    assert_eq!(poller.tail().counters().malformed, 0);
    assert_eq!(poller.tail().errors(), []);

    let still_pending = poller.poll_once_at(TailTime::from_unix_ms(250));
    assert_eq!(still_pending.bytes_read, 0);
    assert_eq!(poller.tail().records().len(), 1);
    assert_eq!(poller.tail().errors(), []);

    append_bytes(&log, &expected[split..]);
    let completed = poller.poll_once_at(TailTime::from_unix_ms(500));
    assert_eq!(completed.bytes_read, (expected.len() - split) as u64);
    assert_eq!(poller.tail().records().len(), 2);
    assert_eq!(poller.tail().pending(), &[] as &[u8]);
    assert_eq!(poller.tail().counters().malformed, 0);
    assert_eq!(poller.tail().errors(), []);
    assert_eq!(completed.status(), TailStatus::Live);
    assert_eq!(fs::read(&log).expect("session bytes"), expected);
}

#[test]
fn split_json_and_trailing_partial_complete_without_malformed_errors() {
    let (_temp, log) = temp_log();
    let header = header_line();
    let observation = observation_line(1, "split-json-value");
    let marker = br#""value":"split-json-value""#;
    let marker_offset =
        subslice_position(observation.as_bytes(), marker).expect("JSON value in observation");
    let split = header.len() + marker_offset + 5; // inside the JSON key

    let complete = format!("{header}{observation}");
    fs::write(&log, &complete.as_bytes()[..split]).expect("partial JSON line");
    let mut poller = TailPoller::new(&log);

    let first = poller.poll_once_at(TailTime::from_unix_ms(0));
    assert_eq!(poller.tail().records().len(), 1);
    assert_eq!(
        poller.tail().pending(),
        &complete.as_bytes()[header.len()..split]
    );
    assert_eq!(poller.tail().counters().malformed, 0);
    assert_eq!(poller.tail().errors(), []);
    assert!(
        first
            .events
            .iter()
            .all(|event| !matches!(tail_event(event), Some(TailEvent::Error(_)))),
        "a trailing partial line is not permanently classified as malformed"
    );

    // No new bytes: the partial line must remain deferred, not be re-parsed.
    let waiting = poller.poll_once_at(TailTime::from_unix_ms(250));
    assert_eq!(waiting.bytes_read, 0);
    assert_eq!(poller.tail().counters().malformed, 0);

    append_bytes(&log, &complete.as_bytes()[split..]);
    let completed = poller.poll_once_at(TailTime::from_unix_ms(500));
    assert_eq!(completed.status(), TailStatus::Live);
    assert_eq!(poller.tail().records().len(), 2);
    assert_eq!(poller.tail().counters().malformed, 0);
    assert_eq!(poller.tail().pending(), &[] as &[u8]);

    let after = poller.poll_once_at(TailTime::from_unix_ms(750));
    assert_eq!(after.bytes_read, 0);
    assert_eq!(
        poller.tail().records().len(),
        2,
        "the completed line parses exactly once"
    );
    assert_eq!(fs::read(&log).expect("session bytes"), complete.as_bytes());
}

#[test]
fn missing_log_waits_without_creating_it_then_tails_new_creation() {
    let (_temp, log) = temp_log();
    let mut poller = TailPoller::new(&log);

    let waiting = poller.poll_once_at(TailTime::from_unix_ms(0));
    assert!(waiting.is_waiting());
    assert!(!waiting.log_present);
    assert!(waiting.events.is_empty(), "initial waiting is the baseline");
    assert!(poller.tail().truncation().is_none());
    assert!(!log.exists(), "the poller must not create the Session_Log");

    let created = format!("{}{}", header_line(), observation_line(1, "created"));
    fs::write(&log, &created).expect("create log after waiting");

    let live = poller.poll_once_at(TailTime::from_unix_ms(250));
    assert!(live.log_present);
    assert_eq!(live.status(), TailStatus::Live);
    assert_eq!(live.bytes_read, created.len() as u64);
    assert_eq!(poller.tail().records().len(), 2);
    let transition = live
        .events
        .iter()
        .find_map(TailPollEvent::status_transition)
        .expect("waiting to live transition");
    assert_eq!(transition.previous, TailStatus::Waiting);
    assert_eq!(transition.current, TailStatus::Live);
    assert_eq!(fs::read(&log).expect("session bytes"), created.as_bytes());
}

#[test]
fn malformed_and_out_of_order_lines_are_located_and_later_records_survive() {
    let (_temp, log) = temp_log();
    let malformed_json = "{not valid json}\n";
    let missing_field =
        "{\"seq\":2,\"probe\":\"take_trace\",\"kind\":\"observation\",\"data\":{}}\n";
    let initial = format!(
        "{}{}{}{}{}{}",
        header_line(),
        malformed_json,
        missing_field,
        observation_line(5, "seq-5"),
        observation_line(4, "seq-4"),
        observation_line(6, "seq-6")
    );
    fs::write(&log, &initial).expect("log with malformed lines");

    let mut poller = TailPoller::new(&log);
    let outcome = poller.poll_once_at(TailTime::from_unix_ms(0));

    assert_eq!(outcome.status(), TailStatus::Malformed);
    assert_eq!(poller.tail().counters().malformed, 2);
    assert_eq!(poller.tail().counters().out_of_order, 1);
    assert_eq!(
        poller
            .tail()
            .malformed_errors()
            .map(|error| error.line)
            .collect::<Vec<_>>(),
        vec![2, 3]
    );
    assert!(
        poller
            .tail()
            .malformed_errors()
            .all(|error| error.context.is_some() && error.byte_range.is_some()),
        "malformed errors carry available context and byte ranges"
    );
    let violation = poller
        .tail()
        .first_out_of_order()
        .expect("first sequence violation");
    assert_eq!(violation.line, 5);
    assert_eq!(violation.previous(), 5);
    assert_eq!(violation.found(), 4);

    let error_lines = outcome
        .events
        .iter()
        .filter_map(|event| match tail_event(event) {
            Some(TailEvent::Error(error)) => Some(error.line),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        error_lines,
        vec![2, 3, 5],
        "malformed errors and the out-of-order violation each carry their line"
    );
    assert!(outcome.events.iter().any(|event| matches!(
        tail_event(event),
        Some(TailEvent::SequenceViolation(violation)) if violation.line == 5
    )));

    // Complete lines after the damage are still processed.
    assert_eq!(
        poller
            .tail()
            .records()
            .iter()
            .map(|record| record.seq)
            .collect::<Vec<_>>(),
        vec![0, 5, 4, 6]
    );

    append_bytes(&log, observation_line(7, "after-damage").as_bytes());
    let later = poller.poll_once_at(TailTime::from_unix_ms(250));
    assert_eq!(later.status(), TailStatus::Malformed);
    assert_eq!(
        poller.tail().records().last().map(|record| record.seq),
        Some(7)
    );
    assert_eq!(poller.tail().counters().malformed, 2);
    assert_eq!(poller.tail().counters().out_of_order, 1);
    assert_eq!(
        fs::read_to_string(&log).expect("session text"),
        format!("{initial}{}", observation_line(7, "after-damage"))
    );
}

#[test]
fn missing_close_is_open_and_incomplete() {
    let (_temp, log) = temp_log();
    let open_log = format!("{}{}", header_line(), observation_line(1, "observed"));
    fs::write(&log, &open_log).expect("open log");

    let mut poller = TailPoller::new(&log);
    let open = poller.poll_once_at(TailTime::from_unix_ms(0));
    assert_eq!(open.status(), TailStatus::Live);
    assert!(poller.tail().open_or_incomplete());
    assert!(!poller.tail().is_complete());
    assert!(!poller.tail().is_closed());
    assert_eq!(poller.tail().ended_at(), None);
    assert_eq!(poller.tail().close_observation_count(), None);
    assert_eq!(poller.tail().closes(), []);
    assert_eq!(fs::read_to_string(&log).expect("session text"), open_log);
}

#[test]
fn valid_close_reports_end_state_and_integrity_counters() {
    let (_temp, log) = temp_log();
    fs::write(
        &log,
        format!("{}{}", header_line(), observation_line(1, "observed")),
    )
    .expect("open log");

    let mut poller = TailPoller::new(&log);
    assert_eq!(
        poller.poll_once_at(TailTime::from_unix_ms(0)).status(),
        TailStatus::Live
    );

    let remainder = format!("{}{}", integrity_record_lines(), close_line(7, 2));
    append_bytes(&log, remainder.as_bytes());

    let closed = poller.poll_once_at(TailTime::from_unix_ms(250));
    assert_eq!(closed.status(), TailStatus::Closed);
    assert!(poller.tail().is_complete());
    assert!(!poller.tail().open_or_incomplete());
    assert_eq!(poller.tail().ended_at(), Some(ENDED_AT));
    assert_eq!(poller.tail().close_observation_count(), Some(2));
    assert_eq!(poller.tail().observed_observations(), 2);

    let close = closed
        .events
        .iter()
        .find_map(|event| match tail_event(event) {
            Some(TailEvent::Close(close)) => Some(close),
            _ => None,
        })
        .expect("close event");
    assert_eq!(close.line, 8);
    assert_eq!(close.ended_at, ENDED_AT);
    assert_eq!(close.observation_count, 2);
    assert_eq!(close.observed_observations, 2);
    assert!(closed.events.iter().any(|event| matches!(
        tail_event(event),
        Some(TailEvent::Record { line: 8, record }) if matches!(record.body, RecordBody::Close { .. })
    )));

    let counters = poller.tail().counters();
    assert_eq!(counters.errors, 1);
    assert_eq!(counters.anomalies, 1);
    assert_eq!(counters.layout_unverified, 1);
    assert_eq!(counters.skipped_hooks, 1);
    assert_eq!(counters.dropped, 1);
    assert_eq!(counters.malformed, 0);
    assert_eq!(counters.out_of_order, 0);
    assert_eq!(poller.tail().layout_unverified_records().len(), 1);
    assert_eq!(poller.tail().skipped_hooks().len(), 1);
    assert_eq!(poller.tail().error_records().len(), 1);
    assert_eq!(poller.tail().anomaly_records().len(), 1);
    assert_eq!(
        fs::read_to_string(&log).expect("session text"),
        format!(
            "{}{}{remainder}",
            header_line(),
            observation_line(1, "observed")
        )
    );
}

#[test]
fn truncation_stops_continuous_tailing_and_preserves_captured_records() {
    let (_temp, log) = temp_log();
    let original = format!(
        "{}{}{}",
        header_line(),
        observation_line(1, "first"),
        observation_line(2, "second")
    );
    fs::write(&log, &original).expect("original log");

    let mut poller = TailPoller::new(&log);
    assert_eq!(
        poller.poll_once_at(TailTime::from_unix_ms(0)).status(),
        TailStatus::Live
    );
    assert_eq!(poller.tail().records().len(), 3);

    let shortened = format!("{}{}", header_line(), observation_line(1, "first"));
    fs::write(&log, &shortened).expect("shrink log in place");
    let outcome = poller.poll_once_at(TailTime::from_unix_ms(250));

    assert_eq!(outcome.status(), TailStatus::Truncated);
    let info = outcome.truncation().expect("truncation event");
    assert_eq!(info.reason, TruncationReason::Shrunk);
    assert_eq!(info.previous_offset, original.len() as u64);
    assert_eq!(info.new_length, Some(shortened.len() as u64));
    assert_eq!(
        info.byte_range,
        Some(iss_companion::ByteRange::new(
            shortened.len() as u64,
            original.len() as u64
        ))
    );
    assert!(
        info.line_ranges
            .iter()
            .any(|range| range.contains(3) && range.reason.contains("previously read")),
        "the removed line is identified: {info:?}"
    );
    assert_eq!(
        poller.tail().records().len(),
        3,
        "already captured records survive truncation"
    );

    // New bytes after the discontinuity are not presented as continuous.
    append_bytes(&log, observation_line(3, "after-truncation").as_bytes());
    let after = poller.poll_once_at(TailTime::from_unix_ms(500));
    assert_eq!(after.status(), TailStatus::Truncated);
    assert_eq!(after.bytes_read, 0);
    assert_eq!(poller.tail().records().len(), 3);
    assert_eq!(
        fs::read_to_string(&log).expect("session text"),
        format!("{shortened}{}", observation_line(3, "after-truncation"))
    );
}

#[test]
fn replacement_stops_continuous_tailing_and_preserves_old_generation() {
    let (temp, log) = temp_log();
    let replacement = temp.path().join("replacement.jsonl");
    let original = format!("{}{}", header_line(), observation_line(1, "original"));
    let replacement_text = format!(
        "{}{}{}",
        header_line(),
        observation_line(1, "replacement"),
        observation_line(2, "extra")
    );
    fs::write(&log, &original).expect("original log");
    // Create the replacement while the original exists so file identity must
    // differ even when the filesystem reuses names.
    fs::write(&replacement, &replacement_text).expect("replacement log");

    let mut poller = TailPoller::new(&log);
    assert_eq!(
        poller.poll_once_at(TailTime::from_unix_ms(0)).status(),
        TailStatus::Live
    );

    fs::remove_file(&log).expect("remove original");
    fs::rename(&replacement, &log).expect("install replacement");
    let outcome = poller.poll_once_at(TailTime::from_unix_ms(250));

    assert_eq!(outcome.status(), TailStatus::Truncated);
    let info = outcome.truncation().expect("replacement event");
    assert_eq!(info.reason, TruncationReason::Replaced);
    assert!(info.previous_identity.is_some());
    assert!(info.new_identity.is_some());
    assert_ne!(info.previous_identity, info.new_identity);
    assert_eq!(
        poller.tail().records()[1].seq,
        1,
        "the old generation's records are preserved"
    );
    assert_eq!(poller.tail().records().len(), 2);
    assert_eq!(
        fs::read_to_string(&log).expect("session text"),
        replacement_text
    );
}

#[test]
fn unreadable_log_stops_continuous_tailing_and_preserves_evidence() {
    let (_temp, log) = temp_log();
    let original = format!("{}{}", header_line(), observation_line(1, "captured"));
    fs::write(&log, &original).expect("original log");

    let mut poller = TailPoller::new(&log);
    assert_eq!(
        poller.poll_once_at(TailTime::from_unix_ms(0)).status(),
        TailStatus::Live
    );

    // A directory at the log path makes the read-only open/read fail without
    // relying on platform-specific permission bits.
    fs::remove_file(&log).expect("remove log");
    fs::create_dir(&log).expect("directory at log path");
    let unreadable = poller.poll_once_at(TailTime::from_unix_ms(250));

    assert_eq!(unreadable.status(), TailStatus::Truncated);
    let info = unreadable.truncation().expect("unreadable event");
    assert_eq!(info.reason, TruncationReason::Unreadable);
    assert_eq!(poller.tail().records().len(), 2);
    assert!(
        info.message.contains("session log"),
        "the unreadable reason identifies the session log: {}",
        info.message
    );
    assert!(
        info.line_ranges
            .iter()
            .any(|range| range.reason.contains("unreadable")),
        "the affected line is identified: {info:?}"
    );

    // Restoring a readable path does not silently resume a continuous stream.
    fs::remove_dir(&log).expect("remove directory");
    let restored = format!(
        "{}{}{}",
        header_line(),
        observation_line(1, "captured"),
        observation_line(2, "not-continuous")
    );
    fs::write(&log, &restored).expect("restore log");
    let after = poller.poll_once_at(TailTime::from_unix_ms(500));
    assert_eq!(after.status(), TailStatus::Truncated);
    assert_eq!(after.bytes_read, 0);
    assert_eq!(poller.tail().records().len(), 2);
    assert_eq!(fs::read_to_string(&log).expect("session text"), restored);
}

#[test]
fn injected_clock_and_tick_drive_pause_and_stale_without_sleeps() {
    use std::cell::Cell;
    use std::rc::Rc;

    let (_temp, log) = temp_log();
    fs::write(&log, header_line()).expect("header log");

    let now = Rc::new(Cell::new(0_u64));
    let clock_now = Rc::clone(&now);
    let tick_count = Rc::new(Cell::new(0_u8));
    let ticker_count = Rc::clone(&tick_count);
    let mut poller = TailPoller::with_sources(
        &log,
        move || TailTime::from_unix_ms(clock_now.get()),
        move || {
            let count = ticker_count.get();
            ticker_count.set(count.saturating_add(1));
            count == 0
        },
    );

    let events = poller.run();
    assert_eq!(tick_count.get(), 2, "the ticker stops without sleeping");
    assert_eq!(poller.tail().records().len(), 1);
    assert!(
        events
            .iter()
            .any(|event| matches!(tail_event(event), Some(TailEvent::Header { .. })))
    );

    now.set(31_000);
    assert_eq!(poller.poll_once().status(), TailStatus::Stale);

    poller.set_paused(true);
    append_bytes(&log, observation_line(1, "while-paused").as_bytes());
    let paused = poller.poll_once();
    assert_eq!(paused.status(), TailStatus::Paused);
    assert_eq!(
        poller.tail().records().len(),
        2,
        "pause does not stop the underlying read"
    );

    now.set(31_250);
    poller.set_paused(false);
    assert_eq!(poller.poll_once().status(), TailStatus::Live);
}

#[cfg(windows)]
#[test]
fn writer_can_keep_appending_while_poller_reads_with_shared_access() {
    use std::os::windows::fs::OpenOptionsExt;

    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

    let (_temp, log) = temp_log();
    let initial = format!("{}{}", header_line(), observation_line(1, "before-share"));
    fs::write(&log, &initial).expect("initial log");

    // Hold an append handle for the whole test. It permits read sharing but
    // denies other writers, so the poller must open read-only and leave the
    // writer's handle usable for every later append.
    let mut writer = OpenOptions::new()
        .append(true)
        .share_mode(FILE_SHARE_READ)
        .open(&log)
        .expect("writer holds append handle");
    let mut poller = TailPoller::new(&log);

    let first = poller.poll_once_at(TailTime::from_unix_ms(0));
    assert!(first.log_present);
    assert_eq!(first.status(), TailStatus::Live);
    assert_eq!(first.bytes_read, initial.len() as u64);

    let first_append = observation_line(2, "first-append");
    writer
        .write_all(first_append.as_bytes())
        .expect("append while poller reads");
    writer.flush().expect("flush first append");
    let second = poller.poll_once_at(TailTime::from_unix_ms(250));
    assert_eq!(second.bytes_read, first_append.len() as u64);
    assert_eq!(
        poller.tail().records().last().map(|record| record.seq),
        Some(2)
    );

    let second_append = marker_line(3, 7);
    writer
        .write_all(second_append.as_bytes())
        .expect("writer still appends after repeated polls");
    writer.flush().expect("flush second append");
    let third = poller.poll_once_at(TailTime::from_unix_ms(500));
    assert_eq!(third.bytes_read, second_append.len() as u64);
    assert_eq!(
        poller.tail().records().last().map(|record| record.seq),
        Some(3)
    );
    assert_eq!(
        fs::read_to_string(&log).expect("session text"),
        format!("{initial}{first_append}{second_append}"),
        "the poller leaves the appended session bytes intact"
    );

    drop(writer);
}

#[cfg(windows)]
#[test]
fn open_sharing_violation_is_unreadable_and_preserves_records() {
    use std::os::windows::fs::OpenOptionsExt;

    let (_temp, log) = temp_log();
    let original = format!("{}{}", header_line(), observation_line(1, "before-lock"));
    fs::write(&log, &original).expect("initial log");

    let mut poller = TailPoller::new(&log);
    assert_eq!(
        poller.poll_once_at(TailTime::from_unix_ms(0)).status(),
        TailStatus::Live
    );

    // Deny every later open, including the poller's read-only shared open.
    let blocker = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&log)
        .expect("exclusive handle opens before the poller");
    let outcome = poller.poll_once_at(TailTime::from_unix_ms(250));

    assert_eq!(outcome.status(), TailStatus::Truncated);
    let info = outcome.truncation().expect("unreadable event");
    assert_eq!(info.reason, TruncationReason::Unreadable);
    assert_eq!(poller.tail().records().len(), 2);
    assert!(
        info.message.contains("read-only"),
        "the open failure is reported read-only: {}",
        info.message
    );
    assert!(
        info.line_ranges
            .iter()
            .any(|range| range.reason.contains("unreadable")),
        "the affected line is identified: {info:?}"
    );

    drop(blocker);
    append_bytes(&log, observation_line(2, "after-lock").as_bytes());
    let after = poller.poll_once_at(TailTime::from_unix_ms(500));
    assert_eq!(after.status(), TailStatus::Truncated);
    assert_eq!(after.bytes_read, 0);
    assert_eq!(poller.tail().records().len(), 2);
    assert_eq!(
        fs::read_to_string(&log).expect("session text"),
        format!("{original}{}", observation_line(2, "after-lock"))
    );
}
