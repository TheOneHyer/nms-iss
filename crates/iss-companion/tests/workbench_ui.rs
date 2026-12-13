//! Headless coverage for task 21.1: Pipeline UI state, `Auto_Registration`,
//! `Session_End`, and the automatic/on-demand `Probe_Output_Checker`.
//!
//! Every fixture is a synthetic tempdir. No game, save, real Probe output,
//! `.venv`, or real child process is used.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use iss_companion::app::{CompanionApp, CompanionConfig};
use iss_companion::platform::{OutputStream, TestCheck, TestProcessRunner};
use iss_companion::ui::pipeline::pipeline_view;
use iss_logic::companion_run::{
    CheckerTrigger, CompletionStatus, RegistrationProvenance, SessionEndCause,
};
use iss_logic::session_log::{MarkerData, Record, RecordBody};
use iss_logic::workbench_pipeline::PipelineStep;
use iss_logic::workbench_registration::RecordSource;
use iss_logic::workbench_state::Spacing;
use iss_logic::workbench_theme::Theme;
use serde_json::{Map, json};

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";

const DEFINITION_TOML: &str = r#"
schema = 1
name = "headless_probe"
version = 1
title = "Headless Pipeline synthetic checklist"
probes = ["headless_probe"]
source = "docs/testing/probe-sessions.md#headless-pipeline"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.snapshot]
label = "F6 synthetic snapshot"
kind = "observation"
probe = "headless_probe"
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
title = "Observe"
instruction = "Press F8 and F6 in game."
next_action = "Review auto-registration."
expected = ["One marker", "One snapshot"]
required_markers = 1
source = "docs/testing/probe-sessions.md#headless-pipeline"

[[steps.observations]]
selector = "snapshot"
min_count = 1
expected_id = 1

[[steps]]
id = "persistence-save"
order = 900
phase = "persistence-save"
title = "Save"
instruction = "Save."
next_action = "Reload."
source = "docs/testing/probe-sessions.md#headless-pipeline"

[[steps]]
id = "persistence-reload"
order = 910
phase = "persistence-reload"
title = "Reload"
instruction = "Reload."
next_action = "Dump."
source = "docs/testing/probe-sessions.md#headless-pipeline"

[[steps]]
id = "persistence-dump"
order = 920
phase = "persistence-dump"
title = "Dump"
instruction = "Dump."
next_action = "Compare."
source = "docs/testing/probe-sessions.md#headless-pipeline"

[[steps]]
id = "persistence-compare"
order = 930
phase = "persistence-compare"
title = "Compare"
instruction = "Compare."
next_action = "Done."
source = "docs/testing/probe-sessions.md#headless-pipeline"
"#;

struct Fixture {
    _temp: tempfile::TempDir,
    output: PathBuf,
    checklists: PathBuf,
    repo: PathBuf,
    log_path: PathBuf,
}

impl Fixture {
    fn new(initial_records: &[String]) -> Self {
        let temp = tempfile::tempdir().expect("temp fixture");
        let output = temp.path().join("probes").join("output");
        let session_dir = output.join(SESSION_ID);
        let checklists = temp.path().join("checklists");
        let repo = temp.path().join("repo");
        fs::create_dir_all(&session_dir).expect("session dir");
        fs::create_dir_all(&checklists).expect("checklists dir");
        fs::create_dir_all(&repo).expect("repo dir");
        fs::write(checklists.join("headless_probe.toml"), DEFINITION_TOML)
            .expect("synthetic checklist");
        let metadata = json!({
            "schema": 1,
            "session_id": SESSION_ID,
            "started_at": STARTED_AT,
            "game_build": "187408",
            "nmspy": "187080.0",
            "pymhf": "0.2.5",
            "build_mismatch": false,
            "probes": ["headless_probe"],
        });
        fs::write(session_dir.join("session.json"), metadata.to_string()).expect("metadata");
        let mut log = record_line(0, "session", header_body());
        for record in initial_records {
            log.push_str(record);
        }
        fs::write(session_dir.join("session.jsonl"), log).expect("session log");
        Self {
            _temp: temp,
            output,
            checklists,
            repo,
            log_path: session_dir.join("session.jsonl"),
        }
    }

    fn app(&self) -> CompanionApp {
        let mut app = CompanionApp::new(
            CompanionConfig::new(&self.output, &self.checklists, &self.repo)
                .with_initial_session(Some(SESSION_ID.to_owned())),
        );
        app.set_monitor_work_areas(Vec::new());
        app.set_checklist_choice("headless_probe");
        app.try_open_selected_run().expect("open run");
        app.navigate_to_step("observe").expect("observe");
        app
    }

    fn app_with_runner(&self, runner: Arc<TestProcessRunner>) -> CompanionApp {
        let mut app = CompanionApp::new(
            CompanionConfig::new(&self.output, &self.checklists, &self.repo)
                .with_initial_session(Some(SESSION_ID.to_owned())),
        );
        app.set_shared_process_runner(runner).expect("test runner");
        app.set_monitor_work_areas(Vec::new());
        app.set_checklist_choice("headless_probe");
        app.try_open_selected_run().expect("open run");
        app.navigate_to_step("observe").expect("observe");
        app
    }

    fn append(&self, text: &str) {
        let mut writer = OpenOptions::new()
            .append(true)
            .open(&self.log_path)
            .expect("append log");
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

fn header_body() -> RecordBody {
    RecordBody::Header {
        schema: 1,
        session_id: SESSION_ID.to_owned(),
        game_build: "187408".to_owned(),
        nmspy: "187080.0".to_owned(),
        pymhf: "0.2.5".to_owned(),
        build_mismatch: false,
        probes: vec!["headless_probe".to_owned()],
        started_at: STARTED_AT.to_owned(),
    }
}

fn marker_line(seq: u64, number: u64) -> String {
    record_line(
        seq,
        "headless_probe",
        RecordBody::Marker {
            data: MarkerData { number },
        },
    )
}

fn snapshot_line(seq: u64, snapshot: u64) -> String {
    record_line(
        seq,
        "headless_probe",
        RecordBody::Observation {
            data: Map::from_iter([
                ("record".to_owned(), json!("snapshot-complete")),
                ("snapshot".to_owned(), json!(snapshot)),
                ("capacity".to_owned(), json!(48)),
            ]),
            layout_unverified: Some(false),
            thread: Some(1),
            on_game_thread: Some(true),
            marker: None,
        },
    )
}

fn close_line(seq: u64) -> String {
    record_line(
        seq,
        "session",
        RecordBody::Close {
            ended_at: STARTED_AT.to_owned(),
            observation_count: 1,
        },
    )
}

#[test]
fn pipeline_view_uses_step_enablement_and_explicit_actions() {
    let fixture = Fixture::new(&[]);
    let mut app = fixture.app();
    app.select_pipeline_probe("headless_probe")
        .expect("select Pipeline Probe");
    let view = pipeline_view(&app).expect("Pipeline view");
    assert_eq!(view.probe, "headless_probe");
    assert!(view.steps[PipelineStep::ProbeSelection.index()].enabled);
    assert!(view.steps[PipelineStep::Preflight.index()].enabled);
    assert!(!view.steps[PipelineStep::Check.index()].enabled);

    app.set_preflight_draft(iss_companion::PreflightDraft {
        nms_closed: true,
        test_save_identified: true,
        only_test_slot: true,
    });
    app.acknowledge_pipeline_preflight_checked()
        .expect("pre-flight acknowledgment");
    let view = pipeline_view(&app).expect("Pipeline view");
    assert!(view.steps[PipelineStep::Check.index()].enabled);
    assert!(!view.steps[PipelineStep::RealRun.index()].enabled);
}

#[test]
fn live_records_auto_register_without_completing_the_step() {
    let fixture = Fixture::new(&[]);
    let mut app = fixture.app();
    fixture.append(&format!("{}{}", marker_line(1, 7), snapshot_line(2, 1)));
    app.poll_tail_now();

    assert_eq!(app.record_source(1), Some(RecordSource::Live));
    assert_eq!(app.record_source(2), Some(RecordSource::Live));
    let ledger = app.registration_ledger();
    assert!(ledger.registrations().iter().any(|registration| {
        registration.reference.kind == "marker"
            && registration.provenance == RegistrationProvenance::AutoRegistered
            && registration.rule.is_some()
    }));
    assert!(
        ledger
            .registrations()
            .iter()
            .any(|registration| registration.reference.selector == "snapshot")
    );
    for step in &app.active_run().expect("run").record.steps {
        assert_eq!(step.status, CompletionStatus::NotStarted);
    }
    assert!(
        app.pending_observations().is_empty(),
        "unique live targets should register, not stay pending"
    );

    app.undo_registration(
        &ledger
            .registrations()
            .iter()
            .find(|registration| registration.reference.kind == "marker")
            .expect("marker registration")
            .reference,
        Some("test undo".to_owned()),
    )
    .expect("undo");
    let ledger = app.registration_ledger();
    assert!(ledger.pending().iter().any(|pending| !pending.backlog));
    assert_eq!(ledger.superseded().len(), 1);
}

#[test]
fn catch_up_records_are_backlog_pending_and_never_registered() {
    let fixture = Fixture::new(&[marker_line(1, 7), snapshot_line(2, 1)]);
    let app = fixture.app();
    let pending = app.pending_observations();
    assert_eq!(pending.len(), 2, "both catch-up observations are pending");
    assert!(pending.iter().all(|pending| pending.backlog));
    assert!(
        app.active_run()
            .expect("run")
            .record
            .steps
            .iter()
            .all(|step| step.annotations.is_empty())
    );
}

#[test]
fn session_end_runs_probe_check_and_records_real_output() {
    let fixture = Fixture::new(&[]);
    let runner = Arc::new(TestProcessRunner::new());
    runner.queue_check(
        TestCheck::passed().with_line(
            OutputStream::Stdout,
            r#"{"valid":true,"records":2,"by_probe":{},"by_kind":{},"errors":0,"anomalies":0,"layout_unverified":0,"skipped_hooks":0,"dropped_records":0,"validation_errors":[],"truncated":false,"last_seq":null}"#,
        ),
    );
    let mut app = fixture.app();
    app.set_shared_process_runner(runner).expect("test runner");
    fixture.append(&close_line(1));
    app.poll_tail_now();

    let end = app.session_end().expect("Session_End recorded");
    assert_eq!(end.cause, SessionEndCause::CloseRecord);
    let results = app.checker_results();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].trigger, CheckerTrigger::SessionEnd);
    assert_eq!(results[0].exit_code, 0);
    assert!(
        results[0]
            .report
            .as_ref()
            .is_some_and(|report| report.valid)
    );
    assert!(
        app.checker_status_text()
            .is_some_and(|status| status.contains("passed"))
    );
    let run_dir = app
        .active_run()
        .expect("run")
        .store
        .run_paths()
        .run_dir()
        .to_path_buf();
    assert!(run_dir.join(&results[0].raw_stdout_ref).is_file());
    assert!(run_dir.join(&results[0].raw_stderr_ref).is_file());
}

#[test]
fn on_demand_probe_check_runs_on_request() {
    let fixture = Fixture::new(&[]);
    let runner = Arc::new(TestProcessRunner::new());
    runner.queue_check(TestCheck::failed(1).with_line(OutputStream::Stdout, "not json"));
    let mut app = fixture.app();
    app.set_shared_process_runner(runner).expect("test runner");
    app.run_probe_check_on_demand().expect("start checker");
    app.poll_background_work();
    let result = app.latest_checker_result().expect("checker result");
    assert_eq!(result.trigger, CheckerTrigger::OnDemand);
    assert!(result.report.is_none());
    assert_eq!(result.exit_code, 1);
    assert!(
        app.checker_status_text()
            .is_some_and(|status| status.contains("checker error")),
        "status was {:?}",
        app.checker_status_text()
    );
}

#[test]
fn screenshot_tray_view_is_empty_without_candidates() {
    let fixture = Fixture::new(&[]);
    let app = fixture.app();
    let view = iss_companion::ui::screenshot_tray::tray_view(&app);
    assert_eq!(
        view.candidates,
        [] as [iss_companion::ui::screenshot_tray::TrayCandidateView; 0]
    );
}

#[test]
fn checker_status_becomes_stale_after_the_log_changes() {
    let fixture = Fixture::new(&[]);
    let runner = Arc::new(TestProcessRunner::new());
    runner.queue_check(TestCheck::passed().with_line(
        OutputStream::Stdout,
        r#"{"valid":true,"records":1,"by_probe":{},"by_kind":{},"errors":0,"anomalies":0,"layout_unverified":0,"skipped_hooks":0,"dropped_records":0,"validation_errors":[],"truncated":false,"last_seq":null}"#,
    ));
    let mut app = fixture.app();
    app.set_shared_process_runner(runner).expect("test runner");
    app.run_probe_check_on_demand().expect("start checker");
    app.poll_background_work();
    assert!(
        app.checker_status_text()
            .is_some_and(|status| status.contains("passed"))
    );

    fixture.append(&marker_line(1, 8));
    app.poll_tail_now();
    assert!(
        app.checker_status_text()
            .is_some_and(|status| status.contains("stale")),
        "status was {:?}",
        app.checker_status_text()
    );
}

#[test]
fn attach_with_a_current_checker_result_does_not_run_it_again() {
    let fixture = Fixture::new(&[close_line(1)]);
    let runner = Arc::new(TestProcessRunner::new());
    runner.queue_check(TestCheck::passed().with_line(
        OutputStream::Stdout,
        r#"{"valid":true,"records":2,"by_probe":{},"by_kind":{},"errors":0,"anomalies":0,"layout_unverified":0,"skipped_hooks":0,"dropped_records":0,"validation_errors":[],"truncated":false,"last_seq":null}"#,
    ));
    let mut app = fixture.app_with_runner(Arc::clone(&runner));
    app.poll_tail_now();
    assert_eq!(app.checker_results().len(), 1);
    assert_eq!(runner.check_requests().len(), 1);
    drop(app);

    let mut reopened = fixture.app_with_runner(Arc::clone(&runner));
    reopened.poll_tail_now();
    assert_eq!(reopened.checker_results().len(), 1);
    assert_eq!(
        runner.check_requests().len(),
        1,
        "a current Checker_Result must not be duplicated on attach"
    );
}

#[test]
fn undo_history_survives_reopening_the_run() {
    let fixture = Fixture::new(&[]);
    let mut app = fixture.app();
    fixture.append(&format!("{}{}", marker_line(1, 7), snapshot_line(2, 1)));
    app.poll_tail_now();
    let marker = app
        .registration_ledger()
        .registrations()
        .iter()
        .find(|registration| registration.reference.kind == "marker")
        .expect("marker registration")
        .reference
        .clone();
    app.undo_registration(&marker, Some("test undo".to_owned()))
        .expect("undo");
    drop(app);

    let reopened = fixture.app();
    let ledger = reopened.registration_ledger();
    assert!(
        ledger
            .pending()
            .iter()
            .any(|pending| pending.reference == marker)
    );
    assert!(
        ledger
            .superseded()
            .iter()
            .any(|entry| entry.registration.reference == marker)
    );
}

#[test]
fn reassignment_revisions_survive_reopening_the_run() {
    let fixture = Fixture::new(&[]);
    let mut app = fixture.app();
    fixture.append(&marker_line(1, 7));
    app.poll_tail_now();
    let marker = app
        .registration_ledger()
        .registrations()
        .iter()
        .find(|registration| registration.reference.kind == "marker")
        .expect("marker registration")
        .reference
        .clone();
    app.reassign_registration(&marker, "persistence-save", Some("wrong step".to_owned()))
        .expect("reassign");
    drop(app);

    let reopened = fixture.app();
    let ledger = reopened.registration_ledger();
    let registration = ledger
        .current_registration(&marker)
        .expect("restored registration");
    assert_eq!(registration.step_id, "persistence-save");
    assert_eq!(registration.provenance, RegistrationProvenance::User);
    assert_eq!(registration.revisions.len(), 1);
    assert_eq!(registration.revisions[0].previous_step, "observe");
    assert_eq!(
        registration.revisions[0].new_step.as_deref(),
        Some("persistence-save")
    );
}

#[test]
fn another_run_game_launch_is_detected_for_the_session_directory() {
    let fixture = Fixture::new(&[]);
    let app = fixture.app();
    let session_dir = app
        .active_run()
        .expect("run")
        .store
        .paths()
        .session_dir()
        .to_path_buf();
    let other = session_dir.join("companion").join("other-run");
    fs::create_dir_all(&other).expect("other run dir");
    fs::write(
        other.join("run-record.json"),
        r#"{"game_launch":{"process_id":1234}}"#,
    )
    .expect("other run record");
    assert!(
        app.session_directory_has_game_launch(&session_dir)
            .expect("scan run records")
    );
}

#[test]
fn open_log_status_shows_the_last_record_age() {
    let fixture = Fixture::new(&[]);
    let app = fixture.app();
    let last_update = app
        .tail_status()
        .and_then(|status| status.last_update_unix_ms)
        .expect("last record time");
    let view = app.status_bar_view_at(last_update + 12_000);
    assert!(
        view.log_state.contains("last record 12s ago"),
        "{}",
        view.log_state
    );
}

#[test]
fn app_local_registration_cannot_duplicate_an_auto_registered_observation() {
    let fixture = Fixture::new(&[]);
    let mut app = fixture.app();
    fixture.append(&marker_line(1, 7));
    app.poll_tail_now();
    assert_eq!(app.registration_ledger().registrations().len(), 1);

    app.navigate_to_step("persistence-save").expect("navigate");
    app.begin_annotation_action("marker");
    assert!(app.annotation_dialog().is_some());
    let error = app
        .confirm_annotation_dialog()
        .expect_err("cross-step duplicate must be rejected");
    assert!(error.contains("already registered"), "{error}");
    assert_eq!(app.registration_ledger().registrations().len(), 1);
}

#[test]
fn theme_text_size_and_spacing_persist_in_workbench_settings() {
    let fixture = Fixture::new(&[]);
    let mut app = fixture.app();
    app.set_theme_choice(Theme::Dark).expect("theme");
    app.set_text_size_percent(150).expect("text size");
    app.set_spacing(Spacing::Wide).expect("spacing");
    drop(app);

    let reopened = fixture.app();
    let settings = reopened.workbench_settings();
    assert_eq!(settings.theme, Theme::Dark);
    assert_eq!(settings.text_size_percent, 150);
    assert_eq!(settings.spacing, Spacing::Wide);
}

fn _unused_path(path: &Path) -> &Path {
    path
}

fn render_pipeline_frame(
    ctx: &egui::Context,
    app: &mut CompanionApp,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::Vec2::new(1200.0, 900.0),
        )),
        events,
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| iss_companion::ui::pipeline::show(app, ui));
    output.textures_delta.clear();
    output
}

fn accesskit_button(output: &egui::FullOutput, label: &str) -> egui::accesskit::NodeId {
    let update = output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("AccessKit is enabled for headless frames");
    update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .map_or_else(|| panic!("missing AccessKit node `{label}`"), |(id, _)| *id)
}

/// Activates a node through the AccessKit action path, as an assistive tool does.
fn accesskit_click(target: egui::accesskit::NodeId) -> egui::Event {
    egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_node: target,
        target_tree: egui::accesskit::TreeId::ROOT,
        data: None,
    })
}

/// The Pipeline probe choice must be held between frames. The popup item is
/// picked in one frame, and Select Pipeline Probe is activated in a later frame,
/// so the Select action has to apply the stored choice rather than the probe the
/// Pipeline already recorded.
#[test]
fn pipeline_probe_choice_is_held_until_select_is_activated() {
    let fixture = Fixture::new(&[]);
    let second = DEFINITION_TOML.replace("headless_probe", "second_probe");
    fs::write(fixture.checklists.join("second_probe.toml"), second).expect("second checklist");
    let mut app = fixture.app();
    app.select_pipeline_probe("headless_probe")
        .expect("select Pipeline Probe");

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let first = render_pipeline_frame(&ctx, &mut app, Vec::new());
    let select = accesskit_button(&first, "Select Pipeline Probe");
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("pipeline-probe-choice"),
            "second_probe".to_owned(),
        );
    });
    let _ = render_pipeline_frame(&ctx, &mut app, vec![accesskit_click(select)]);

    assert_eq!(
        pipeline_view(&app).expect("Pipeline view").probe,
        "second_probe"
    );
}
