//! Integration and headless egui coverage for the live log/integrity view.
//!
//! Fixtures are synthetic session directories under `tempfile::TempDir`. The
//! tests exercise the real catalog, run store, tail poller, view-model
//! projection, and virtualized rendering; no game, save, backup, Probe venv,
//! real session, or real Probe output is touched. Task 19.2 acceptance coverage
//! maps to Requirements 16.3, 16.5, 16.6, 16.8, and 24.5.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use iss_companion::app::{CompanionApp, CompanionConfig};
use iss_companion::ui::log_view::{
    LogFilter, LogViewState, NEW_OBSERVATIONS_AVAILABLE, RECORD_LIST_MIN_HEIGHT_SHARE,
    probe_check_command,
};
use iss_logic::companion_tail::{TailStatus, TruncationReason};
use iss_logic::session_log::{
    AnomalyData, DroppedData, ErrorData, MarkerData, Record, RecordBody, SkippedHookData,
};
use iss_logic::workbench_state::LogPlacement;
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
    let log_state = app.active_run().expect("active run").log_view.clone();
    assert_eq!(log_state.total_row_count(), 2, "two fixture records");
    assert!(
        log_state.rendered_row_count() > 0,
        "virtualized rows must be laid out; layout={:?}",
        log_state.layout()
    );
    assert!(
        log_state.record_height_share() >= 0.70,
        "record list must receive at least 70 percent; layout={:?}",
        log_state.layout()
    );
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
fn marker_log(count: u64) -> String {
    let mut log = header_line();
    for seq in 1..=count {
        log.push_str(&marker_line(seq, 1_000 + seq));
    }
    log
}

fn filter_fixture_log() -> String {
    format!(
        "{}{}{}{}{}",
        header_line(),
        marker_line(1, 1),
        observation_line(2, 1, true),
        marker_line(3, 2),
        observation_line(4, 2, false),
    )
}

fn render_log_view_frame(
    app: &mut CompanionApp,
    context: &eframe::egui::Context,
    events: Vec<eframe::egui::Event>,
) -> eframe::egui::FullOutput {
    let input = eframe::egui::RawInput {
        screen_rect: Some(eframe::egui::Rect::from_min_size(
            eframe::egui::Pos2::ZERO,
            eframe::egui::Vec2::new(1200.0, 800.0),
        )),
        events,
        ..eframe::egui::RawInput::default()
    };
    let mut output = context.run_ui(input, |ui| {
        iss_companion::ui::log_view::show(app, ui);
    });
    output.textures_delta.clear();
    output
}

fn render_log_view_in_context(
    app: &mut CompanionApp,
    context: &eframe::egui::Context,
) -> eframe::egui::FullOutput {
    let mut output = render_log_view_frame(app, context, Vec::new());
    for _ in 0..2 {
        output = render_log_view_frame(app, context, Vec::new());
    }
    output
}

fn render_log_view(app: &mut CompanionApp) {
    let context = eframe::egui::Context::default();
    render_log_view_in_context(app, &context);
}

fn accesskit_text(node: &eframe::egui::accesskit::Node) -> Option<&str> {
    node.label().or_else(|| node.value())
}

fn accesskit_action_starting_with(
    output: &eframe::egui::FullOutput,
    prefix: &str,
    action: eframe::egui::accesskit::Action,
) -> eframe::egui::Event {
    let update = output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("AccessKit is enabled for Log_Viewer frames");
    let target = update
        .nodes
        .iter()
        .find(|(_, node)| accesskit_text(node).is_some_and(|text| text.starts_with(prefix)))
        .map_or_else(
            || {
                let labels = update
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| accesskit_text(node))
                    .collect::<Vec<_>>();
                panic!("missing AccessKit node starting with `{prefix}`; labels: {labels:?}")
            },
            |(id, _)| *id,
        );
    eframe::egui::Event::AccessKitActionRequest(eframe::egui::accesskit::ActionRequest {
        action,
        target_node: target,
        target_tree: eframe::egui::accesskit::TreeId::ROOT,
        data: None,
    })
}

fn assert_text_contains(output: &eframe::egui::FullOutput, expected: &str) {
    let update = output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("AccessKit is enabled for Log_Viewer frames");
    let text = update
        .nodes
        .iter()
        .filter_map(|(_, node)| accesskit_text(node))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        text.contains(expected),
        "missing visible text `{expected}` in AccessKit tree"
    );
}

fn assert_disclosure_expanded(output: &eframe::egui::FullOutput, prefix: &str) {
    let update = output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("AccessKit is enabled for Log_Viewer frames");
    let (_, node) = update
        .nodes
        .iter()
        .find(|(_, node)| accesskit_text(node).is_some_and(|text| text.starts_with(prefix)))
        .unwrap_or_else(|| panic!("missing disclosure `{prefix}`"));
    assert_eq!(
        node.is_expanded(),
        Some(true),
        "`{prefix}` must be open for the expanded-details layout check"
    );
}

fn assert_record_height_share(state: &LogViewState, context: &str) {
    assert!(
        state.record_height_share() >= RECORD_LIST_MIN_HEIGHT_SHARE,
        "{context}: record list must keep at least 70 percent; share={}; layout={:?}",
        state.record_height_share(),
        state.layout()
    );
}

fn scroll_log_into_history(
    app: &mut CompanionApp,
    context: &eframe::egui::Context,
) -> LogViewState {
    let mut output = render_log_view_in_context(app, context);
    for _ in 0..24 {
        let event = accesskit_action_starting_with(
            &output,
            "line ",
            eframe::egui::accesskit::Action::ScrollUp,
        );
        let _ = render_log_view_frame(app, context, vec![event]);
        output = render_log_view_in_context(app, context);
        let state = app.active_run().expect("active run").log_view.clone();
        if !state.is_following() && state.scroll_y() > 0.0 {
            // AccessKit scrolling can animate/settle over several frames. Sample
            // the new records only after the user's scroll itself is stable.
            let mut previous = state.scroll_y();
            for _ in 0..24 {
                let _ = render_log_view_in_context(app, context);
                let settled = app.active_run().expect("active run").log_view.clone();
                if (settled.scroll_y() - previous).abs() < 0.01 {
                    return settled;
                }
                previous = settled.scroll_y();
            }
            panic!("log scroll did not settle after leaving the live bottom");
        }
    }
    panic!(
        "real AccessKit scrolling must leave the live bottom: layout={:?}",
        app.active_run().expect("active run").log_view.layout()
    );
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
#[test]
fn virtualized_row_count_depends_on_viewport_not_total_records() {
    // Requirements: 16.8, 24.5
    let mut states = Vec::new();
    for count in [120_u64, 1_200, 12_000] {
        let fixture = Fixture::new(marker_log(count));
        let mut app = fixture.open_app();
        render_log_view(&mut app);
        let state = app.active_run().expect("run").log_view.clone();
        assert_eq!(
            state.total_row_count(),
            usize::try_from(count).expect("test count fits usize") + 1
        );
        assert!(state.rendered_row_count() > 0);
        assert!(state.rendered_row_count() < state.total_row_count());
        let viewport_bound = (state.layout().record_list_height / 24.0).ceil() as usize + 2;
        assert!(
            state.rendered_row_count() <= viewport_bound,
            "rows must stay bounded by the viewport, not the total; layout={:?}",
            state.layout()
        );
        assert_record_height_share(&state, "virtualized record list");
        states.push((count, state.rendered_row_count()));
    }

    assert_eq!(
        states[0].1, states[1].1,
        "hundreds and thousands of records must lay out the same viewport rows"
    );
    assert_eq!(
        states[1].1, states[2].1,
        "row layout must be independent of the total record count"
    );
}

#[test]
fn record_list_keeps_seventy_percent_with_collapsible_details_open() {
    // Requirements: 16.3, 24.5
    let fixture = Fixture::new(damaged_log());
    let mut app = fixture.open_app();
    let context = eframe::egui::Context::default();
    context.enable_accesskit();

    let _ = render_log_view_in_context(&mut app, &context);
    let closed = app.active_run().expect("active run").log_view.clone();
    assert_record_height_share(&closed, "collapsed details");

    for prefix in [
        "Latest game-produced Marker / Latest Probe_Snapshot",
        "Integrity:",
        "Selected record JSON",
    ] {
        let output = render_log_view_in_context(&mut app, &context);
        let event =
            accesskit_action_starting_with(&output, prefix, eframe::egui::accesskit::Action::Click);
        let _ = render_log_view_frame(&mut app, &context, vec![event]);
        let opened = render_log_view_in_context(&mut app, &context);
        assert_disclosure_expanded(&opened, prefix);
    }

    let open = app.active_run().expect("active run").log_view.clone();
    assert_record_height_share(&open, "expanded details");
    assert!(
        (open.layout().record_list_height - closed.layout().record_list_height).abs() < 0.01,
        "opening collapsible details must not take height from the records; closed={:?}, open={:?}",
        closed.layout(),
        open.layout()
    );
}

#[test]
fn filters_cover_kind_probe_marker_interval_current_step_and_raw_json() {
    // Requirements: 16.6, 24.5
    let fixture = Fixture::new(filter_fixture_log());
    let app = fixture.open_app();
    let view = app.live_log_view().expect("live log view");

    assert_eq!(view.filtered_indices(&LogFilter::default()).len(), 5);

    let markers = LogFilter {
        kind: Some("marker".to_owned()),
        ..LogFilter::default()
    };
    let marker_indices = view.filtered_indices(&markers);
    assert_eq!(marker_indices.len(), 2);
    assert!(
        marker_indices
            .iter()
            .all(|index| view.entries[*index].kind == "marker")
    );

    let probe = LogFilter {
        probe: Some("test_probe".to_owned()),
        ..LogFilter::default()
    };
    assert_eq!(view.filtered_indices(&probe).len(), 4);

    let interval = LogFilter {
        marker_interval: Some(1),
        ..LogFilter::default()
    };
    let interval_indices = view.filtered_indices(&interval);
    assert_eq!(interval_indices.len(), 2);
    assert!(
        interval_indices
            .iter()
            .all(|index| view.entries[*index].marker_interval == Some(1))
    );

    let current_step = LogFilter {
        current_step_only: true,
        ..LogFilter::default()
    };
    let current_indices = view.filtered_indices(&current_step);
    assert_eq!(current_indices.len(), 4);
    assert!(
        current_indices
            .iter()
            .all(|index| view.entries[*index].current_step_observation)
    );

    let summary_search = LogFilter {
        search: "marker #1".to_owned(),
        ..LogFilter::default()
    };
    assert_eq!(view.filtered_indices(&summary_search).len(), 1);

    let raw_json_search = LogFilter {
        search: r#""layout_unverified":true"#.to_owned(),
        ..LogFilter::default()
    };
    let raw_indices = view.filtered_indices(&raw_json_search);
    assert_eq!(raw_indices.len(), 1);
    assert_eq!(view.entries[raw_indices[0]].seq, 2);

    let case_insensitive = LogFilter {
        search: "SNAPSHOT-COMPLETE".to_owned(),
        ..LogFilter::default()
    };
    assert_eq!(view.filtered_indices(&case_insensitive).len(), 2);
}

#[test]
fn filters_and_search_narrow_the_virtualized_rows_in_headless_frames() {
    // Requirements: 16.6, 16.8, 24.5
    let fixture = Fixture::new(filter_fixture_log());
    let mut app = fixture.open_app();
    let cases = [
        (LogFilter::default(), 5, "all records"),
        (
            LogFilter {
                kind: Some("marker".to_owned()),
                ..LogFilter::default()
            },
            2,
            "kind filter",
        ),
        (
            LogFilter {
                probe: Some("test_probe".to_owned()),
                ..LogFilter::default()
            },
            4,
            "probe filter",
        ),
        (
            LogFilter {
                marker_interval: Some(1),
                ..LogFilter::default()
            },
            2,
            "marker interval filter",
        ),
        (
            LogFilter {
                current_step_only: true,
                ..LogFilter::default()
            },
            4,
            "Current_Step filter",
        ),
        (
            LogFilter {
                search: "MARKER #1".to_owned(),
                ..LogFilter::default()
            },
            1,
            "case-insensitive summary search",
        ),
        (
            LogFilter {
                search: r#""LAYOUT_UNVERIFIED":TRUE"#.to_owned(),
                ..LogFilter::default()
            },
            1,
            "case-insensitive raw JSON search",
        ),
    ];

    for (filter, expected, label) in cases {
        app.log_browser_mut().filter = filter;
        render_log_view(&mut app);
        let state = &app.active_run().expect("active run").log_view;
        assert_eq!(state.total_row_count(), expected, "{label}");
        assert_eq!(state.rendered_row_count(), expected, "{label}");
    }
}

#[test]
fn log_viewer_placement_and_size_persist_in_workbench_settings() {
    let fixture = Fixture::new(header_line());
    let mut app = fixture.app();
    assert!(
        app.pipeline().is_some(),
        "the temp Workbench state store should be available: {:?}",
        app.pipeline_error()
    );
    assert_eq!(app.log_viewer_settings().placement, LogPlacement::Right);
    assert!(
        app.log_viewer_settings().size_percent >= 40,
        "the default right dock must meet the 40 percent minimum"
    );

    app.set_log_viewer_placement(LogPlacement::Bottom)
        .expect("persist bottom placement");
    app.set_log_viewer_size_percent(55)
        .expect("persist dock size");
    assert_eq!(app.log_viewer_settings().placement, LogPlacement::Bottom);
    assert_eq!(app.log_viewer_settings().size_percent, 55);

    let reloaded = fixture.app();
    assert_eq!(
        reloaded.log_viewer_settings().placement,
        LogPlacement::Bottom
    );
    assert_eq!(reloaded.log_viewer_settings().size_percent, 55);
}

#[test]
fn record_rows_carry_monospace_projection_and_complete_json() {
    let fixture = Fixture::new(format!("{}{}", header_line(), observation_line(1, 7, true)));
    let app = fixture.open_app();
    let view = app.live_log_view().expect("live log view");
    let entry = view
        .entries
        .iter()
        .find(|entry| entry.seq == 1)
        .expect("observation row");

    let line = entry.display_line();
    assert!(line.contains("seq 1"));
    assert!(line.contains("UTC 2026-12-06T15:00:00Z"));
    assert!(line.contains("observation"));
    assert!(line.contains("Probe `test_probe`"));
    assert!(line.contains("snapshot-complete"));

    let json: serde_json::Value =
        serde_json::from_str(&entry.raw_json).expect("complete record JSON");
    assert_eq!(json["seq"], 1);
    assert_eq!(json["kind"], "observation");
    assert_eq!(json["data"]["snapshot"], 7);
    assert_eq!(json["layout_unverified"], true);
}
#[test]
fn record_rows_escape_characters_missing_from_the_monospace_font() {
    let fixture = Fixture::new(format!(
        "{}{}",
        header_line(),
        record_line(
            1,
            "test_probe",
            RecordBody::Anomaly {
                data: AnomalyData {
                    reason: "bad \u{10ffff}".to_owned(),
                },
            },
        )
    ));
    let app = fixture.open_app();
    let view = app.live_log_view().expect("live log view");
    let entry = view
        .entries
        .iter()
        .find(|entry| entry.seq == 1)
        .expect("anomaly row");
    let context = eframe::egui::Context::default();
    let escaped = iss_companion::ui::theme::escape_for_family(
        &context,
        &entry.display_line(),
        eframe::egui::FontFamily::Monospace,
    );
    assert!(
        escaped.contains("[U+10FFFF]"),
        "an undrawable data character must become a code-point escape: {escaped}"
    );
}
#[test]
fn following_mode_tracks_new_records_without_a_pending_indicator() {
    // Requirements: 16.5, 24.5
    let fixture = Fixture::new(marker_log(200));
    let mut app = fixture.open_app();
    let context = eframe::egui::Context::default();
    context.enable_accesskit();
    let _ = render_log_view_in_context(&mut app, &context);

    let before = app.active_run().expect("active run").log_view.clone();
    assert!(before.is_following());
    assert!(before.scroll_y() > 0.0);
    assert_eq!(before.pending_new(), 0);

    fixture.append(&marker_line(201, 1_201));
    app.poll_tail_now();
    let live = app.live_log_view().expect("live log view");
    assert_eq!(
        live.pending_new, 0,
        "following mode has no held-back records"
    );
    assert!(!live.new_observations_available);

    let _ = render_log_view_in_context(&mut app, &context);
    let after = app.active_run().expect("active run").log_view.clone();
    assert!(
        after.is_following(),
        "the live bottom remains the reading position"
    );
    assert_eq!(after.pending_new(), 0);
    assert!(
        after.scroll_y() > before.scroll_y(),
        "follow mode advances to the new bottom: before={}, after={}",
        before.scroll_y(),
        after.scroll_y()
    );
}

#[test]
fn paused_mode_holds_scroll_y_and_counts_new_records() {
    // Requirements: 16.5, 24.5
    let fixture = Fixture::new(marker_log(200));
    let mut app = fixture.open_app();
    let context = eframe::egui::Context::default();
    context.enable_accesskit();
    let _ = render_log_view_in_context(&mut app, &context);
    app.set_log_paused(true);
    let _ = render_log_view_in_context(&mut app, &context);

    let paused = app.active_run().expect("active run").log_view.clone();
    assert!(paused.is_paused());
    let scroll_y = paused.scroll_y();
    assert!(scroll_y > 0.0);

    fixture.append(&marker_line(201, 1_201));
    fixture.append(&marker_line(202, 1_202));
    app.poll_tail_now();
    let live = app.live_log_view().expect("paused live log view");
    assert_eq!(
        live.displayed_records, 201,
        "the captured display count is held"
    );
    assert_eq!(live.total_records, 203, "the real tail keeps reading");
    assert_eq!(live.pending_new, 2);
    assert!(live.new_observations_available);

    let _ = render_log_view_in_context(&mut app, &context);
    let after = app.active_run().expect("active run").log_view.clone();
    assert!(after.is_paused());
    assert_eq!(after.pending_new(), 2);
    assert_eq!(after.total_row_count(), 201, "held rows stay rendered");
    assert!(
        (after.scroll_y() - scroll_y).abs() < 0.01,
        "pause must not move the reading position: before={scroll_y}, after={}",
        after.scroll_y()
    );
}

#[test]
fn scrolled_away_mode_holds_scroll_y_and_exposes_new_record_indicator() {
    // Requirements: 16.5, 24.5
    let fixture = Fixture::new(marker_log(200));
    let mut app = fixture.open_app();
    let context = eframe::egui::Context::default();
    context.enable_accesskit();
    let before = scroll_log_into_history(&mut app, &context);
    let scroll_y = before.scroll_y();

    fixture.append(&marker_line(201, 1_201));
    app.poll_tail_now();
    let live = app.live_log_view().expect("scrolled live log view");
    assert!(!live.following);
    assert_eq!(live.pending_new, 1);
    assert!(live.new_observations_available);
    assert_eq!(
        live.displayed_records, live.total_records,
        "scrolling away keeps all records available without moving the viewport"
    );

    let output = render_log_view_in_context(&mut app, &context);
    assert_text_contains(&output, NEW_OBSERVATIONS_AVAILABLE);
    let after = app.active_run().expect("active run").log_view.clone();
    assert!(!after.is_following());
    assert_eq!(after.pending_new(), 1);
    assert!(
        (after.scroll_y() - scroll_y).abs() < 0.01,
        "new records must not move a scrolled-away reading position: before={scroll_y}, after={}; before_layout={:?}; after_layout={:?}",
        after.scroll_y(),
        before.layout(),
        after.layout()
    );
}
