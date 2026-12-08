//! Integration coverage for the task 10.2 live log/integrity view.
//!
//! Fixtures are synthetic session directories under `tempfile::TempDir`. The
//! tests exercise the real catalog, run store, tail poller, and view-model
//! projection; no game, save, backup, Probe venv, or real session is touched.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use iss_companion::app::{CompanionApp, CompanionConfig};
use iss_companion::ui::log_view::{LogViewState, NEW_OBSERVATIONS_AVAILABLE, probe_check_command};
use iss_logic::companion_tail::{TailStatus, TruncationReason};
use iss_logic::session_log::{
    AnomalyData, DroppedData, ErrorData, MarkerData, Record, RecordBody, SkippedHookData,
};
use serde_json::{Map, json};

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";
const ENDED_AT: &str = "2026-12-06T15:05:00Z";

const DEFINITION_TOML: &str = r#"
schema = 1
name = "test_probe"
version = 1
title = "Synthetic test checklist"
probes = ["test_probe"]
source = "docs/testing/probe-sessions.md#synthetic-test"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.snapshot]
label = "F6 synthetic snapshot"
kind = "observation"
probe = "test_probe"
group = "none"
id_pointer = "/data/snapshot"
context_pointers = ["/data/snapshot"]

[[selectors.snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[[steps]]
id = "observe"
order = 10
phase = "procedure"
title = "Synthetic observation"
instruction = "Press F8 and F6 in game; the Companion only observes."
next_action = "Review the live log and integrity counts."
expected = ["One marker", "One snapshot"]
required_markers = 1
source = "docs/testing/probe-sessions.md#synthetic-observe"

[[steps.observations]]
selector = "snapshot"
min_count = 1
"#;

struct Fixture {
    _temp: tempfile::TempDir,
    output: PathBuf,
    checklists: PathBuf,
    repo_root: PathBuf,
    log_path: PathBuf,
}

impl Fixture {
    fn new(log_text: String) -> Self {
        let temp = tempfile::tempdir().expect("temp fixture root");
        let repo_root = temp.path().to_path_buf();
        let output = repo_root.join("probes").join("output");
        let session_dir = output.join(SESSION_ID);
        let checklists = repo_root.join("checklists");
        fs::create_dir_all(&session_dir).expect("session directory");
        fs::create_dir_all(&checklists).expect("checklist directory");
        fs::write(checklists.join("test_probe.toml"), DEFINITION_TOML).expect("checklist");
        let log_path = session_dir.join("session.jsonl");
        fs::write(&log_path, log_text).expect("session log");
        let metadata = json!({
            "schema": 1,
            "session_id": SESSION_ID,
            "started_at": STARTED_AT,
            "game_build": "187408",
            "nmspy": "187080.0",
            "pymhf": "0.2.5",
            "build_mismatch": false,
            "probes": ["test_probe"],
            "backup_dir": repo_root.join("backup-must-never-be-created"),
        });
        fs::write(session_dir.join("session.json"), metadata.to_string()).expect("metadata");
        Self {
            _temp: temp,
            output,
            checklists,
            repo_root,
            log_path,
        }
    }

    fn app(&self) -> CompanionApp {
        CompanionApp::new(
            CompanionConfig::new(&self.output, &self.checklists, &self.repo_root)
                .with_initial_session(Some(SESSION_ID.to_owned())),
        )
    }

    fn open_app(&self) -> CompanionApp {
        let mut app = self.app();
        app.set_checklist_choice("test_probe");
        app.try_open_selected_run().expect("open synthetic run");
        app
    }

    fn append(&self, text: &str) {
        let mut writer = OpenOptions::new()
            .append(true)
            .open(&self.log_path)
            .expect("append writer");
        writer.write_all(text.as_bytes()).expect("append bytes");
        writer.flush().expect("flush");
    }
}

fn record_line(seq: u64, probe: &str, body: RecordBody) -> String {
    let record = Record {
        seq,
        t: STARTED_AT.to_owned(),
        probe: probe.to_owned(),
        body,
    };
    let mut line = serde_json::to_string(&record).expect("record JSON");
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
            build_mismatch: false,
            probes: vec!["test_probe".to_owned()],
            started_at: STARTED_AT.to_owned(),
        },
    )
}

fn observation_line(seq: u64, snapshot: u64, layout_unverified: bool) -> String {
    record_line(
        seq,
        "test_probe",
        RecordBody::Observation {
            data: Map::from_iter([
                ("record".to_owned(), json!("snapshot-complete")),
                ("snapshot".to_owned(), json!(snapshot)),
            ]),
            layout_unverified: Some(layout_unverified),
            thread: None,
            on_game_thread: None,
            marker: None,
        },
    )
}

fn marker_line(seq: u64, number: u64) -> String {
    record_line(
        seq,
        "test_probe",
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

fn damaged_log() -> String {
    let layout_unverified = observation_line(1, 1, true);
    let anomaly = record_line(
        2,
        "test_probe",
        RecordBody::Anomaly {
            data: AnomalyData {
                reason: "fixture anomaly".to_owned(),
            },
        },
    );
    let error = record_line(
        3,
        "test_probe",
        RecordBody::Error {
            data: ErrorData {
                message: "fixture error".to_owned(),
            },
        },
    );
    let skipped = record_line(
        4,
        "test_probe",
        RecordBody::SkippedHook {
            data: SkippedHookData {
                hook: "nmspy.example.hook".to_owned(),
                reason: "ambiguous".to_owned(),
            },
        },
    );
    let dropped = record_line(
        5,
        "test_probe",
        RecordBody::Dropped {
            data: DroppedData {
                hook: "nmspy.example.hook".to_owned(),
                count: 2,
                window: 1,
            },
        },
    );
    format!(
        "{}{}{}{}{}{}{}{}{}{}{}{}",
        header_line(),
        layout_unverified,
        anomaly,
        error,
        skipped,
        dropped,
        "{not valid json}\n",
        observation_line(6, 2, false),
        observation_line(5, 3, false),
        marker_line(7, 3),
        observation_line(8, 4, false),
        close_line(9, 2),
    )
}

#[test]
fn damaged_log_exposes_counts_details_close_and_independent_observations() {
    let fixture = Fixture::new(damaged_log());
    let app = fixture.open_app();
    let view = app.live_log_view().expect("live log view");

    assert_eq!(view.status, TailStatus::Malformed);
    assert!(view.status_text.contains("malformed"));
    assert_ne!(view.last_update, "none");

    let expected_counts = [
        ("errors", 1),
        ("anomalies", 1),
        ("layout-unverified", 1),
        ("skipped-hooks", 1),
        ("dropped", 1),
        ("malformed", 1),
        ("out-of-order", 1),
    ];
    for (id, count) in expected_counts {
        let category = view.category(id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(category.count, count, "{id} count");
        assert!(
            !category.details.is_empty(),
            "{id} must expose available details"
        );
    }

    let malformed = &view.category("malformed").expect("malformed").details[0];
    assert_eq!(malformed.line, Some(7));
    assert!(malformed.byte_range.is_some());
    assert!(malformed.text.contains("not valid json"));

    let out_of_order = &view.category("out-of-order").expect("out-of-order").details[0];
    assert_eq!(out_of_order.line, Some(9));
    assert!(out_of_order.byte_range.is_some());
    assert!(out_of_order.text.contains('5'));
    assert!(out_of_order.text.contains('6'));

    assert!(
        view.category("skipped-hooks")
            .expect("skipped")
            .note
            .is_some()
    );
    assert_eq!(
        view.category("skipped-hooks")
            .expect("skipped")
            .note
            .expect("note"),
        "Skipped hooks are not observations."
    );

    assert!(view.close.closed);
    assert_eq!(view.close.ended_at.as_deref(), Some(ENDED_AT));
    assert_eq!(view.close.observation_count, Some(2));
    assert_eq!(view.close.observed_observations, Some(4));
    assert!(view.close.text.contains(ENDED_AT));
    assert!(view.close.text.contains("2 observation(s) declared"));

    assert!(view.latest_marker.observed);
    assert_eq!(view.latest_marker.number, Some(3));
    let snapshot = view
        .snapshots
        .iter()
        .find(|snapshot| snapshot.selector_id == "snapshot")
        .expect("snapshot selector view");
    assert!(snapshot.observed);
    assert_eq!(snapshot.records[0].seq, 8);
    assert_eq!(snapshot.records[0].id.as_deref(), Some("4"));
    assert_ne!(
        view.latest_marker.seq,
        snapshot.records.first().map(|record| record.seq),
        "marker and snapshot stay independent"
    );
}

#[test]
fn pause_holds_only_the_display_while_the_real_tail_keeps_reading() {
    let initial = format!("{}{}", header_line(), observation_line(1, 1, false));
    let fixture = Fixture::new(initial);
    let mut app = fixture.open_app();
    let before = app.live_log_view().expect("view");
    assert_eq!(before.displayed_records, 2);
    assert_eq!(before.total_records, 2);

    app.set_log_paused(true);
    assert_eq!(
        app.tail_status().map(|status| status.status),
        Some(TailStatus::Paused)
    );

    fixture.append(&observation_line(2, 2, false));
    app.poll_tail_now();

    let paused = app.live_log_view().expect("paused view");
    assert!(paused.paused);
    assert_eq!(paused.displayed_records, 2, "display count is held");
    assert_eq!(paused.total_records, 3, "the tail kept reading");
    assert_eq!(paused.pending_new, 1);
    assert!(paused.new_observations_available);
    assert!(NEW_OBSERVATIONS_AVAILABLE.contains("new observations available"));
    assert_eq!(
        app.active_run().expect("run").tail.tail().records().len(),
        3
    );
    assert_eq!(
        app.active_run()
            .expect("run")
            .tail
            .tail()
            .records()
            .last()
            .map(|record| record.seq),
        Some(2)
    );

    app.show_latest_log_records();
    let resumed = app.live_log_view().expect("resumed view");
    assert!(!resumed.paused);
    assert_eq!(resumed.displayed_records, 3);
    assert_eq!(resumed.pending_new, 0);
    assert!(!resumed.new_observations_available);
}

#[test]
fn scrolled_away_indicator_does_not_change_displayed_records() {
    let initial = format!("{}{}", header_line(), observation_line(1, 1, false));
    let fixture = Fixture::new(initial);
    let mut app = fixture.open_app();
    app.set_log_following(false);
    fixture.append(&observation_line(2, 2, false));
    app.poll_tail_now();

    let view = app.live_log_view().expect("view");
    assert!(!view.following);
    assert_eq!(view.displayed_records, 3, "all records stay renderable");
    assert!(view.new_observations_available);
    assert_eq!(view.pending_new, 1);

    app.set_log_following(true);
    let following = app.live_log_view().expect("following view");
    assert!(following.following);
    assert!(!following.new_observations_available);
    assert_eq!(following.pending_new, 0);
}

#[test]
fn truncation_view_identifies_affected_ranges_and_preserves_records() {
    let original = format!(
        "{}{}{}",
        header_line(),
        observation_line(1, 1, false),
        observation_line(2, 2, false)
    );
    let fixture = Fixture::new(original);
    let mut app = fixture.open_app();
    assert_eq!(app.live_log_view().expect("view").total_records, 3);

    let shortened = format!("{}{}", header_line(), observation_line(1, 1, false));
    fs::write(&fixture.log_path, shortened).expect("shrink log");
    app.poll_tail_now();

    let view = app.live_log_view().expect("truncated view");
    assert_eq!(view.status, TailStatus::Truncated);
    let truncation = view.truncation.as_ref().expect("truncation details");
    assert_eq!(truncation.reason, TruncationReason::Shrunk);
    assert!(truncation.byte_range.is_some());
    assert!(truncation.line_ranges.iter().any(|range| range.contains(3)));
    assert_eq!(view.total_records, 3, "captured records are preserved");
    assert!(!view.close.closed);
    assert!(view.close.text.contains("open or incomplete"));
}

#[test]
fn probe_check_command_is_exact_display_copy_text_only() {
    let fixture = Fixture::new(format!(
        "{}{}",
        header_line(),
        observation_line(1, 1, false)
    ));
    let app = fixture.open_app();
    let expected = format!("./dev probe-check \"probes/output/{SESSION_ID}/session.jsonl\"");
    assert_eq!(
        app.probe_check_command().as_deref(),
        Some(expected.as_str())
    );
    let view = app.live_log_view().expect("view");
    assert_eq!(view.probe_check_command.as_deref(), Some(expected.as_str()));
    assert!(view.probe_check_note.contains("does not run probe-check"));

    let direct = probe_check_command(&fixture.repo_root, &fixture.log_path);
    assert_eq!(direct, expected);
}

#[test]
fn live_log_panel_renders_headless_without_a_window() {
    let fixture = Fixture::new(format!(
        "{}{}",
        header_line(),
        observation_line(1, 1, false)
    ));
    let mut app = fixture.open_app();
    let context = eframe::egui::Context::default();
    let mut output = context.run_ui(eframe::egui::RawInput::default(), |ui| {
        iss_companion::ui::log_view::show(&mut app, ui);
    });
    output.textures_delta.clear();
    assert!(app.live_log_view().is_some());
}

#[test]
fn log_view_state_methods_are_explicit_and_do_not_touch_the_tail() {
    let mut state = LogViewState::new();
    state.set_paused(true, 7);
    state.observe_new_records(4);
    assert_eq!(state.visible_count(11), 7);
    assert!(state.new_observations_available());
    state.show_latest(11);
    assert_eq!(state.visible_count(11), 11);
    assert!(!state.is_paused());
}

#[test]
fn no_run_still_exposes_the_selected_session_command_without_running_it() {
    let fixture = Fixture::new(header_line());
    let app = fixture.app();
    assert!(app.active_run().is_none());
    let before = fs::read(&fixture.log_path).expect("log bytes before command display");
    let command = app.probe_check_command().expect("selected session command");
    assert_eq!(
        command,
        format!("./dev probe-check \"probes/output/{SESSION_ID}/session.jsonl\"")
    );
    assert!(app.live_log_view().is_none());
    assert_eq!(
        fs::read(&fixture.log_path).expect("log bytes after command display"),
        before,
        "displaying the command must not execute it or touch the log"
    );
}
