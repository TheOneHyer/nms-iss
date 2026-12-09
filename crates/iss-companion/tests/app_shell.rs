//! Integration coverage for the eframe shell's non-GUI behavior.
//!
//! Every fixture is synthetic and lives under a fresh `tempfile::TempDir`.
//! The tests use the real catalog, checklist loader, run store, and tail
//! poller against temporary session files; they never read a real Probe
//! session, game installation, save, backup, or Probe virtual environment.
//!
//! Covers the Requirement 5.1-5.8, 2.3, 7.8, and 16.10 behavior that can be
//! exercised without a window: explicit navigation, restore of the last
//! selected step, independent latest observations, persistence phase
//! display, and the rule that navigation/log activity never completes a step.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use iss_companion::app::{CompanionApp, CompanionConfig};
use iss_companion::ui::model::{
    CurrentStepView, PERSISTENCE_CLEANUP_WARNING, PERSISTENCE_SEQUENCE, PhaseView,
    SessionIdentityView, status_symbol, step_rows,
};
use iss_logic::companion_checklist::Phase;
use iss_logic::companion_run::{CompletionStatus, RUN_RECORD_FILE, RunRecord};
use iss_logic::session_log::{MarkerData, Record, RecordBody};
use serde_json::{Map, json};

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";

const DEFINITION_TOML: &str = r#"
schema = 1
name = "test_probe"
version = 1
title = "Synthetic test checklist"
probes = ["test_probe", "other_probe"]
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
id = "preflight"
order = 10
phase = "preflight"
title = "Synthetic preflight"
instruction = "Read the full preflight instruction."
next_action = "Continue to the synthetic observation."
expected = ["A verified backup"]
source = "docs/testing/probe-sessions.md#synthetic-preflight"

[[steps]]
id = "observe"
order = 20
phase = "procedure"
title = "Synthetic observation"
instruction = "Press F8 and then F6 in game; the Companion only observes."
next_action = "Annotate the latest marker and snapshot."
expected = ["One marker", "One snapshot"]
required_markers = 1
source = "docs/testing/probe-sessions.md#synthetic-observe"

[[steps.observations]]
selector = "snapshot"
min_count = 1
expected_id = 1

[[steps.screenshots]]
id = "grid-shot"
prompt = "Capture the synthetic grid."
association = "snapshot"
required = false

[[steps.cross_checks]]
id = "capacity"
ui_prompt = "Read the synthetic capacity."
probe_prompt = "Inspect the synthetic snapshot capacity."
selector = "snapshot"
value_pointer = "/data/capacity"
required_reference = true
outcomes = ["match", "mismatch", "unresolved", "not-observed"]

[[steps]]
id = "persistence-save"
order = 900
phase = "persistence-save"
title = "Synthetic final save"
instruction = "Save the test slot."
next_action = "Reload the test slot."
source = "docs/testing/probe-sessions.md#synthetic-persistence"

[[steps]]
id = "persistence-reload"
order = 910
phase = "persistence-reload"
title = "Synthetic final reload"
instruction = "Reload the test slot."
next_action = "Dump the session log."
source = "docs/testing/probe-sessions.md#synthetic-persistence"

[[steps]]
id = "persistence-dump"
order = 920
phase = "persistence-dump"
title = "Synthetic final dump"
instruction = "Dump the session log."
next_action = "Compare with the pre-save state."
source = "docs/testing/probe-sessions.md#synthetic-persistence"

[[steps]]
id = "persistence-compare"
order = 930
phase = "persistence-compare"
title = "Synthetic final compare"
instruction = "Compare the after state with the before state."
next_action = "Finish the checklist."
source = "docs/testing/probe-sessions.md#synthetic-persistence"
"#;

struct Fixture {
    temp: tempfile::TempDir,
    output: PathBuf,
    checklists: PathBuf,
    repo_root: PathBuf,
    log_path: PathBuf,
    metadata_path: PathBuf,
}

impl Fixture {
    fn new(probes: &[&str]) -> Self {
        let temp = tempfile::tempdir().expect("temp fixture root");
        let output = temp.path().join("probes").join("output");
        let session_dir = output.join(SESSION_ID);
        let checklists = temp.path().join("checklists");
        let repo_root = temp.path().join("repo");
        fs::create_dir_all(&session_dir).expect("session directory");
        fs::create_dir_all(&checklists).expect("checklist directory");
        fs::create_dir_all(&repo_root).expect("repo directory");
        fs::write(checklists.join("test_probe.toml"), DEFINITION_TOML).expect("checklist");

        let metadata_path = session_dir.join("session.json");
        let log_path = session_dir.join("session.jsonl");
        let backup_dir = temp.path().join("backup-must-never-be-created");
        let metadata = json!({
            "schema": 1,
            "session_id": SESSION_ID,
            "started_at": STARTED_AT,
            "game_build": "187408",
            "nmspy": "187080.0",
            "pymhf": "0.2.5",
            "build_mismatch": false,
            "probes": probes,
            "backup_dir": backup_dir,
        });
        fs::write(&metadata_path, metadata.to_string()).expect("metadata");
        fs::write(
            &log_path,
            format!(
                "{}{}{}",
                header_line(probes),
                marker_line(1, 7),
                snapshot_line(2, 1)
            ),
        )
        .expect("session log");
        Self {
            temp,
            output,
            checklists,
            repo_root,
            log_path,
            metadata_path,
        }
    }

    fn config(&self) -> CompanionConfig {
        CompanionConfig::new(&self.output, &self.checklists, &self.repo_root)
            .with_initial_session(Some(SESSION_ID.to_owned()))
    }

    fn app(&self) -> CompanionApp {
        CompanionApp::new(self.config())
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

fn header_line(probes: &[&str]) -> String {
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
            probes: probes.iter().map(|probe| (*probe).to_owned()).collect(),
            started_at: STARTED_AT.to_owned(),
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

fn snapshot_line(seq: u64, snapshot: u64) -> String {
    record_line(
        seq,
        "test_probe",
        RecordBody::Observation {
            data: Map::from_iter([
                ("record".to_owned(), json!("snapshot-complete")),
                ("snapshot".to_owned(), json!(snapshot)),
            ]),
            layout_unverified: Some(false),
            thread: None,
            on_game_thread: None,
            marker: None,
        },
    )
}

fn open_app(fixture: &Fixture) -> CompanionApp {
    let mut app = fixture.app();
    app.set_checklist_choice("test_probe");
    app.try_open_selected_run().expect("open synthetic run");
    app
}

#[test]
fn session_identity_is_read_only_and_checklist_prompts_are_visible() {
    let fixture = Fixture::new(&["test_probe"]);
    let app = open_app(&fixture);
    let entry = app.selected_entry().expect("selected entry");
    let identity = SessionIdentityView::from_entry(
        entry,
        app.selected_session_dir().as_deref().expect("session dir"),
    );
    assert!(identity.values.iter().any(|value| {
        value.label == "Backup directory"
            && value.value.contains("backup-must-never-be-created")
            && value
                .note
                .as_deref()
                .is_some_and(|note| note.contains("never opens"))
    }));
    assert!(
        !fixture
            .temp
            .path()
            .join("backup-must-never-be-created")
            .exists(),
        "the displayed backup_dir must not be opened or created"
    );

    let preflight = app.current_step_view().expect("preflight view");
    let supplemental = preflight
        .supplemental_snapshot
        .as_ref()
        .expect("a checklist-level snapshot selector");
    assert_eq!(supplemental.selector_id, "snapshot");
    assert_ne!(supplemental.kind, "marker");
    assert!(supplemental.observed);

    let mut app = app;
    app.navigate_to_step("observe")
        .expect("navigate to observe");
    let view = app.current_step_view().expect("current step view");
    assert_eq!(view.number, 2);
    assert_eq!(view.total, 6);
    assert_eq!(view.title, "Synthetic observation");
    assert_eq!(
        view.source_anchor,
        "docs/testing/probe-sessions.md#synthetic-observe"
    );
    assert_eq!(
        view.checklist_source,
        "docs/testing/probe-sessions.md#synthetic-test"
    );
    assert_eq!(view.required_markers, 1);
    assert_eq!(view.expected.len(), 2);
    assert_eq!(view.screenshots.len(), 1);
    assert_eq!(view.screenshots[0].prompt, "Capture the synthetic grid.");
    assert_eq!(view.cross_checks.len(), 1);
    assert_eq!(view.cross_checks[0].id, "capacity");
    assert_eq!(view.cross_checks[0].value_pointer, "/data/capacity");
    assert!(
        view.latest_marker.observed,
        "latest raw marker is independent"
    );
    assert_eq!(view.latest_marker.number, Some(7));
    assert!(view.observations[0].latest.observed);
    assert_eq!(view.observations[0].count_status, "1 record(s) observed");
    assert_eq!(view.observations[0].expected_id_status, "match");
}

#[test]
fn navigation_is_explicit_preserves_evidence_and_restores_on_resume() {
    let fixture = Fixture::new(&["test_probe"]);
    let mut app = open_app(&fixture);
    let metadata_before = fs::read(&fixture.metadata_path).expect("metadata bytes");
    let log_before = fs::read(&fixture.log_path).expect("log bytes");

    app.navigate_to_step("observe").expect("navigate");
    let run = &mut app.active_run_mut().expect("active run").record;
    let step = run.ensure_step("observe");
    step.set_notes(STARTED_AT, "retained evidence".to_owned(), None);
    step.set_status(STARTED_AT, CompletionStatus::Complete, None);

    app.navigate_to_step("persistence-save")
        .expect("navigate away");
    app.navigate_to_step("observe").expect("revisit");
    let run = &app.active_run().expect("active run").record;
    let step = run.step("observe").expect("observe step");
    assert_eq!(step.status, CompletionStatus::Complete);
    assert_eq!(step.notes, "retained evidence");
    assert_eq!(run.current_step, "observe");

    let record_path = app
        .active_run()
        .expect("active run")
        .store
        .run_paths()
        .record_path();
    assert!(record_path.ends_with(RUN_RECORD_FILE));
    let persisted = RunRecord::parse(&fs::read_to_string(&record_path).expect("run record"))
        .expect("valid run record");
    assert_eq!(persisted.current_step, "observe");
    assert_eq!(
        persisted.step("observe").expect("persisted step").status,
        CompletionStatus::Complete
    );
    assert_eq!(
        fs::read(&fixture.metadata_path).expect("metadata bytes"),
        metadata_before,
        "navigation must not modify session.json"
    );
    assert_eq!(
        fs::read(&fixture.log_path).expect("log bytes"),
        log_before,
        "navigation must not modify session.jsonl"
    );

    let mut resumed = fixture.app();
    resumed
        .try_open_selected_run()
        .expect("resume the same checklist");
    assert_eq!(
        resumed.active_run().expect("resumed run").current_step,
        "observe"
    );
    assert!(
        resumed
            .active_notice()
            .is_some_and(|notice| notice.contains("last explicitly selected step")),
        "resume must restore the explicitly selected step"
    );
    assert_eq!(
        resumed
            .active_run()
            .expect("resumed run")
            .record
            .step("observe")
            .expect("observe")
            .status,
        CompletionStatus::Complete
    );
}

#[test]
fn log_activity_updates_observations_without_completing_a_step() {
    let fixture = Fixture::new(&["test_probe"]);
    let mut app = open_app(&fixture);
    app.navigate_to_step("observe").expect("navigate");
    let before = app.active_run().expect("active run").record.clone();

    let mut writer = OpenOptions::new()
        .append(true)
        .open(&fixture.log_path)
        .expect("append writer");
    writer
        .write_all(format!("{}{}", marker_line(3, 8), snapshot_line(4, 2)).as_bytes())
        .expect("append records");
    writer.flush().expect("flush");
    app.poll_tail_now();

    let after = &app.active_run().expect("active run").record;
    assert_eq!(after.current_step, before.current_step);
    for (before_step, after_step) in before.steps.iter().zip(&after.steps) {
        assert_eq!(after_step.status, before_step.status);
        assert_eq!(after_step.fields, before_step.fields);
        assert_eq!(after_step.notes, before_step.notes);
        assert_eq!(after_step.cross_checks, before_step.cross_checks);
    }
    let registered = &after.step("observe").expect("observe").annotations;
    assert!(
        registered.iter().any(|annotation| annotation.provenance
            == iss_logic::companion_run::RegistrationProvenance::AutoRegistered),
        "live game-produced records should auto-register without completing the step"
    );
    for step in &after.steps {
        assert_eq!(step.status, CompletionStatus::NotStarted);
    }
    let view = app.current_step_view().expect("current view");
    assert_eq!(view.latest_marker.number, Some(8));
    assert_eq!(
        view.observations[0].latest.records[0].id.as_deref(),
        Some("2")
    );
}

#[test]
fn multi_probe_session_requires_explicit_checklist_and_probe_context() {
    let fixture = Fixture::new(&["test_probe", "other_probe"]);
    let mut app = fixture.app();
    assert!(app.draft().checklist_name.is_none());
    assert!(
        app.try_open_selected_run().is_err(),
        "multi-Probe sessions must not auto-select a checklist"
    );

    app.set_checklist_choice("test_probe");
    assert!(app.draft().probe.is_none());
    assert!(
        app.try_open_selected_run().is_err(),
        "a checklist covering multiple loaded Probes needs explicit Probe context"
    );

    app.set_probe_choice("other_probe");
    app.try_open_selected_run().expect("explicit Probe context");
    let run = &app.active_run().expect("active run").record;
    assert_eq!(run.probe, "other_probe");
    assert_eq!(run.checklist.name, "test_probe");
}

#[test]
fn persistence_phases_are_distinct_and_show_the_cleanup_warning() {
    let fixture = Fixture::new(&["test_probe"]);
    let mut app = open_app(&fixture);
    let rows = step_rows(
        &app.active_run().expect("active run").definition,
        &app.active_run().expect("active run").record,
        "preflight",
    );
    assert_eq!(rows.len(), 6);
    assert_eq!(
        rows.iter()
            .filter(|row| row.phase.is_persistence)
            .map(|row| row.phase.label)
            .collect::<Vec<_>>(),
        vec!["final save", "final reload", "final dump", "final compare"]
    );
    assert_eq!(
        PERSISTENCE_SEQUENCE,
        [
            "persistence-save",
            "persistence-reload",
            "persistence-dump",
            "persistence-compare"
        ]
    );
    for (phase, expected) in [
        (Phase::PersistenceSave, "final save"),
        (Phase::PersistenceReload, "final reload"),
        (Phase::PersistenceDump, "final dump"),
        (Phase::PersistenceCompare, "final compare"),
    ] {
        let view = PhaseView::new(phase);
        assert!(view.is_persistence);
        assert_eq!(view.label, expected);
    }

    app.navigate_to_step("persistence-compare")
        .expect("navigate to final compare");
    let view: CurrentStepView = app.current_step_view().expect("current step view");
    assert!(view.phase.is_persistence);
    assert_eq!(view.phase.persistence_position, Some(4));
    assert_eq!(view.cleanup_warning, Some(PERSISTENCE_CLEANUP_WARNING));
}

#[test]
fn step_rows_use_text_and_symbols_plus_gap_counts() {
    let fixture = Fixture::new(&["test_probe"]);
    let app = open_app(&fixture);
    let run = app.active_run().expect("active run");
    let rows = step_rows(&run.definition, &run.record, "preflight");
    let first = &rows[0];
    assert_eq!(first.status, CompletionStatus::NotStarted);
    assert_eq!(first.status_text(), "not-started");
    assert_eq!(
        first.status_symbol,
        status_symbol(CompletionStatus::NotStarted)
    );
    let observe = rows
        .iter()
        .find(|row| row.step_id == "observe")
        .expect("observe row");
    assert!(observe.gap_count >= 3, "marker/snapshot gaps are visible");
    assert!(observe.required_gap_count >= 1);
}

#[test]
fn accessibility_model_covers_controls_and_non_color_statuses() {
    let fixture = Fixture::new(&["test_probe"]);
    let mut app = open_app(&fixture);
    app.navigate_to_step("observe").expect("navigate");

    let view = app.accessibility_view();
    assert!(view.all_controls_have_names());
    assert!(view.focus_reaches_every_control());
    assert!(view.statuses_are_color_independent());
    assert!(view.focus_order.dialog_is_contained());
    assert_eq!(app.required_view_elements().len(), 6);
    assert!(
        app.status_texts()
            .iter()
            .all(iss_companion::StatusText::is_color_independent)
    );

    let before = app.notes_editor_text("observe");
    app.poll_tail_now();
    assert_eq!(app.notes_editor_text("observe"), before);
    assert!(app.validate_accessibility().is_ok());

    app.begin_annotation_action("marker");
    assert!(app.annotation_dialog().is_some());
    let dialog_view = app.accessibility_view();
    assert!(dialog_view.focus_order.is_dialog_open());
    assert!(dialog_view.focus_order.dialog_is_contained());
    assert!(!dialog_view.focus_order.contains("session-selector"));
    assert!(app.validate_accessibility().is_ok());
}

#[test]
fn ui_placement_is_saved_only_with_a_run_and_validated_against_monitors() {
    let fixture = Fixture::new(&["test_probe"]);
    let mut app = fixture.app();
    let placement = iss_logic::companion_run::UiPlacement::new(
        "DISPLAY1".to_owned(),
        [0, 0, 1920, 1040],
        [100, 80, 1280, 900],
    );
    assert!(
        !app.save_ui_placement(placement.clone()),
        "no Run_Record means no placement write"
    );
    assert!(app.saved_ui_placement().is_none());

    app.set_monitor_work_areas(vec![iss_companion::platform::MonitorWorkArea::new(
        "DISPLAY1".to_owned(),
        [0, 0, 1920, 1040],
        true,
    )]);
    app.set_checklist_choice("test_probe");
    app.try_open_selected_run().expect("open run");
    assert!(app.save_ui_placement(placement.clone()));
    let record_path = app
        .active_run()
        .expect("active run")
        .store
        .run_paths()
        .record_path();
    let persisted = RunRecord::parse(&fs::read_to_string(record_path).expect("run record"))
        .expect("valid run record");
    assert_eq!(persisted.ui_placement, Some(placement));
    assert!(
        app.placement_decision()
            .is_some_and(|decision| decision.is_restored())
    );

    let offscreen = iss_logic::companion_run::UiPlacement::new(
        "DISPLAY1".to_owned(),
        [0, 0, 4000, 1040],
        [2000, 80, 1280, 900],
    );
    assert!(app.save_ui_placement(offscreen));
    let decision = app.placement_decision().expect("placement decision");
    assert!(!decision.is_restored());
    assert_eq!(
        decision.reason(),
        iss_companion::PlacementReason::OutsideWorkArea
    );
    assert_eq!(decision.monitor, "DISPLAY1");
    assert_eq!(decision.rect, [320, 70, 1280, 900]);
}
