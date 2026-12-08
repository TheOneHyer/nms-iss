//! Integration coverage for task 10.3 editors.
//!
//! The fixture is a synthetic session and checklist in a temporary directory.
//! The tests drive the real app methods and `RunStore`, assert that the
//! `Session_Log` is never modified, and verify that user-entered buffers survive
//! tail updates and step navigation.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use eframe::egui::{Event, Key, Modifiers};
use iss_companion::app::{CompanionApp, CompanionConfig};
use iss_logic::companion_checklist::FieldSource;
use iss_logic::companion_run::{
    CompletionStatus, CrossCheckOutcome, Provenance, RUN_RECORD_FILE, RunRecord,
};
use iss_logic::session_log::{MarkerData, Record, RecordBody};
use serde_json::{Map, json};

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";

const DEFINITION_TOML: &str = r#"
schema = 1
name = "editor_probe"
version = 1
title = "Editor synthetic checklist"
probes = ["editor_probe"]
source = "docs/testing/probe-sessions.md#synthetic-editor"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.snapshot]
label = "F6 editor snapshot"
kind = "observation"
probe = "editor_probe"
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
title = "Preflight"
instruction = "Prepare the synthetic session."
next_action = "Continue to observation."
source = "docs/testing/probe-sessions.md#synthetic-editor"

[[steps]]
id = "observe"
order = 20
phase = "procedure"
title = "Observe and annotate"
instruction = "Press F8 and F6 in game, then Alt+Tab to annotate."
next_action = "Record the fields, Cross_Check, and any anomaly."
expected = ["One marker", "One snapshot"]
required_markers = 1
allow_not_covered = true
source = "docs/testing/probe-sessions.md#synthetic-editor"

[[steps.observations]]
selector = "snapshot"
min_count = 1
expected_id = 1

[[steps.fields]]
id = "exosuit.columns"
label = "Visible exosuit columns"
type = "integer"
required = true
source = "user"
unit = "slots"
min = 1
max = 20
help = "Read the column count from the game UI."

[[steps.fields]]
id = "session.game-build"
label = "Game_Build"
type = "string"
required = true
source = "metadata"
metadata_pointer = "/game_build"
help = "Session metadata source value."

[[steps.fields]]
id = "exosuit.capacity"
label = "Probe capacity"
type = "integer"
required = false
source = "log"
selector = "snapshot"
value_pointer = "/data/capacity"
help = "Probe-side source value."

[[steps.cross_checks]]
id = "capacity"
ui_prompt = "Read the exosuit capacity from the game UI."
probe_prompt = "Inspect the F6 snapshot capacity."
selector = "snapshot"
value_pointer = "/data/capacity"
required_reference = true
outcomes = ["match", "mismatch", "unresolved", "not-observed"]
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
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp fixture root");
        let output = temp.path().join("probes").join("output");
        let session_dir = output.join(SESSION_ID);
        let checklists = temp.path().join("checklists");
        let repo_root = temp.path().join("repo");
        fs::create_dir_all(&session_dir).expect("session dir");
        fs::create_dir_all(&checklists).expect("checklist dir");
        fs::create_dir_all(&repo_root).expect("repo dir");
        fs::write(checklists.join("editor_probe.toml"), DEFINITION_TOML).expect("checklist");
        let backup_dir = temp.path().join("backup-must-never-be-created");
        let metadata = json!({
            "schema": 1,
            "session_id": SESSION_ID,
            "started_at": STARTED_AT,
            "game_build": "187408",
            "nmspy": "187080.0",
            "pymhf": "0.2.5",
            "build_mismatch": false,
            "probes": ["editor_probe"],
            "backup_dir": backup_dir,
        });
        let metadata_path = session_dir.join("session.json");
        let log_path = session_dir.join("session.jsonl");
        fs::write(&metadata_path, metadata.to_string()).expect("metadata");
        fs::write(
            &log_path,
            format!(
                "{}{}{}",
                record_line(0, "session", header_body()),
                record_line(
                    1,
                    "editor_probe",
                    RecordBody::Marker {
                        data: MarkerData { number: 7 }
                    }
                ),
                snapshot_line(2, 1, 48, false)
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

    fn app(&self) -> CompanionApp {
        let config = CompanionConfig::new(&self.output, &self.checklists, &self.repo_root)
            .with_initial_session(Some(SESSION_ID.to_owned()));
        let mut app = CompanionApp::new(config);
        app.set_checklist_choice("editor_probe");
        app.try_open_selected_run().expect("open synthetic run");
        app.navigate_to_step("observe").expect("observe step");
        app
    }
}

fn header_body() -> RecordBody {
    RecordBody::Header {
        schema: 1,
        session_id: SESSION_ID.to_owned(),
        game_build: "187408".to_owned(),
        nmspy: "187080.0".to_owned(),
        pymhf: "0.2.5".to_owned(),
        build_mismatch: false,
        probes: vec!["editor_probe".to_owned()],
        started_at: STARTED_AT.to_owned(),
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

fn snapshot_line(seq: u64, snapshot: u64, capacity: u64, layout_unverified: bool) -> String {
    record_line(
        seq,
        "editor_probe",
        RecordBody::Observation {
            data: Map::from_iter([
                ("record".to_owned(), json!("snapshot-complete")),
                ("snapshot".to_owned(), json!(snapshot)),
                ("capacity".to_owned(), json!(capacity)),
            ]),
            layout_unverified: Some(layout_unverified),
            thread: None,
            on_game_thread: None,
            marker: None,
        },
    )
}

fn append(log_path: &PathBuf, lines: &str) {
    let mut writer = OpenOptions::new()
        .append(true)
        .open(log_path)
        .expect("append writer");
    writer.write_all(lines.as_bytes()).expect("append records");
    writer.flush().expect("flush");
}

fn record_path(app: &CompanionApp) -> PathBuf {
    app.active_run()
        .expect("active run")
        .store
        .run_paths()
        .record_path()
}

#[test]
fn annotation_actions_refresh_confirm_and_never_modify_the_log() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    let log_before = fs::read(&fixture.log_path).expect("log bytes");

    app.begin_annotation_action("marker");
    let dialog = app.annotation_dialog().expect("marker dialog");
    assert_eq!(dialog.step.id, "observe");
    assert!(dialog.proposal.is_some());
    assert_eq!(dialog.selected_candidate, Some(0));
    app.set_annotation_dialog_label("Stable-world marker".to_owned());
    app.confirm_annotation_dialog().expect("confirm marker");

    app.begin_annotation_action("snapshot");
    let dialog = app.annotation_dialog().expect("snapshot dialog");
    assert_eq!(dialog.candidates.len(), 1);
    app.set_annotation_dialog_label("Stable-world snapshot".to_owned());
    app.confirm_annotation_dialog().expect("confirm snapshot");

    let run = &app.active_run().expect("active run").record;
    let step = run.step("observe").expect("observe step");
    assert_eq!(step.annotations.len(), 2);
    assert!(step.annotations.iter().any(|annotation| {
        annotation.label == "Stable-world marker"
            && annotation.reference.kind == "marker"
            && annotation.reference.records[0].id == Some(json!(7))
    }));
    assert!(step.annotations.iter().any(|annotation| {
        annotation.label == "Stable-world snapshot"
            && annotation.reference.selector == "snapshot"
            && annotation.reference.records[0].id == Some(json!(1))
    }));
    assert_eq!(
        fs::read(&fixture.log_path).expect("log bytes after"),
        log_before,
        "annotation must never write Session_Log records"
    );
}

#[test]
fn changed_targets_and_ambiguity_require_explicit_confirmation_or_unresolved() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    // Append while the displayed target is still the old snapshot. The
    // mandatory refresh must show the changed target before saving.
    append(
        &fixture.log_path,
        &format!(
            "{}{}",
            record_line(
                3,
                "editor_probe",
                RecordBody::Marker {
                    data: MarkerData { number: 8 }
                }
            ),
            snapshot_line(4, 1, 49, true)
        ),
    );
    app.begin_annotation_action("snapshot");
    let dialog = app.annotation_dialog().expect("changed-target dialog");
    assert!(dialog.previous.is_some(), "changed target is shown");
    assert!(
        dialog
            .message
            .as_deref()
            .is_some_and(|message| message.contains("differs"))
    );
    app.set_annotation_dialog_label("Changed snapshot".to_owned());
    assert_eq!(dialog.candidates.len(), 2);
    app.set_annotation_candidate(Some(0));
    app.confirm_annotation_dialog().expect("confirm new target");

    // Two snapshot-1 records are both plausible for the declared expected id.
    app.begin_annotation_action("snapshot");
    let dialog = app.annotation_dialog().expect("ambiguous dialog");
    assert_eq!(dialog.candidates.len(), 2);
    assert_eq!(dialog.selected_candidate, None);
    app.set_annotation_dialog_label("Ambiguous snapshot".to_owned());
    let error = app
        .confirm_annotation_dialog()
        .expect_err("no silent candidate choice");
    assert!(error.contains("select a candidate"));
    app.set_annotation_candidate(Some(1));
    app.confirm_annotation_dialog().expect("explicit candidate");

    app.begin_annotation_action("snapshot");
    app.set_annotation_dialog_label("Unresolved snapshot".to_owned());
    app.save_unresolved_annotation()
        .expect("explicit unresolved association");
    let step = app
        .active_run()
        .expect("active run")
        .record
        .step("observe")
        .expect("step");
    let unresolved = step
        .annotations
        .iter()
        .find(|annotation| annotation.label == "Unresolved snapshot")
        .expect("unresolved annotation");
    assert!(unresolved.reference.is_empty());
    assert_ne!(unresolved.revisions.len(), 0);
    assert!(
        step.annotations
            .iter()
            .all(|annotation| annotation.reference.records.len() <= 1)
    );

    let unresolved_id = unresolved.id.clone();
    app.begin_edit_annotation("observe", &unresolved_id);
    let dialog = app.annotation_dialog().expect("edit unresolved dialog");
    assert!(dialog.proposal.is_none());
    assert_eq!(dialog.candidates.len(), 2);
    app.set_annotation_candidate(Some(0));
    app.confirm_annotation_dialog()
        .expect("resolve the previously unresolved association");
    let step = app
        .active_run()
        .expect("active run")
        .record
        .step("observe")
        .expect("step");
    let corrected = step
        .annotations
        .iter()
        .find(|annotation| annotation.id == unresolved_id)
        .expect("corrected annotation");
    assert!(!corrected.reference.is_empty());
    assert_ne!(corrected.revisions.len(), 0);
}

#[test]
fn app_local_f8_uses_the_same_confirmation_gate_only_when_focused() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    let event = Event::Key {
        key: Key::F8,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::default(),
    };
    assert!(!app.handle_annotation_key_event(&event, false, false));
    assert!(app.annotation_dialog().is_none());
    assert!(app.handle_annotation_key_event(&event, true, false));
    let dialog = app.annotation_dialog().expect("F8 dialog");
    assert_eq!(dialog.action.selector, "marker");
    assert!(dialog.proposal.is_some());
    assert!(!app.handle_annotation_key_event(&event, true, true));
}

#[test]
fn notes_fields_and_not_covered_reasons_survive_updates_and_keep_revisions() {
    let fixture = Fixture::new();
    let mut app = fixture.app();

    app.set_notes_editor_text("observe", "in-progress note".to_owned());
    assert!(app.notes_editor_dirty("observe"));
    assert!(
        app.save_status_text()
            .is_some_and(|status| status.contains("UNSAVED"))
    );
    app.poll_tail_now();
    app.navigate_to_step("preflight").expect("navigate away");
    app.navigate_to_step("observe").expect("navigate back");
    assert_eq!(app.notes_editor_text("observe"), "in-progress note");
    app.save_notes("observe").expect("save notes");

    app.set_field_editor_text("observe", "exosuit.columns", "not-a-number".to_owned());
    let view = app
        .field_editor_views("observe")
        .into_iter()
        .find(|field| field.field_id == "exosuit.columns")
        .expect("columns field");
    assert!(!view.valid);
    assert!(view.errors.iter().any(|error| error.contains("integer")));
    let error = app
        .save_field("observe", "exosuit.columns")
        .expect_err("invalid text is saved for correction");
    assert!(error.contains("retained"));
    let step = app
        .active_run()
        .expect("active run")
        .record
        .step("observe")
        .expect("step");
    assert_eq!(step.fields["exosuit.columns"].value, json!("not-a-number"));

    app.set_field_editor_text("observe", "exosuit.columns", "4".to_owned());
    app.save_field("observe", "exosuit.columns")
        .expect("valid field");
    let step = app
        .active_run()
        .expect("active run")
        .record
        .step("observe")
        .expect("step");
    assert_eq!(step.fields["exosuit.columns"].value, json!(4));
    assert_eq!(step.fields["exosuit.columns"].provenance, Provenance::User);
    assert_ne!(step.fields["exosuit.columns"].revisions.len(), 0);
    assert_eq!(step.notes, "in-progress note");
    assert_ne!(step.revisions.len(), 0);

    let views = app.field_editor_views("observe");
    let metadata = views
        .iter()
        .find(|field| field.field_id == "session.game-build")
        .expect("metadata field");
    assert_eq!(metadata.text, "187408");
    assert_eq!(metadata.provenance, Provenance::Metadata);
    assert_eq!(metadata.source, FieldSource::Metadata);
    app.save_field("observe", "session.game-build")
        .expect("metadata field");
    let log = views
        .iter()
        .find(|field| field.field_id == "exosuit.capacity")
        .expect("log field");
    assert_eq!(log.text, "48");
    assert_eq!(log.provenance, Provenance::Log);
    assert!(log.reference.is_some());
    app.save_field("observe", "exosuit.capacity")
        .expect("log field");

    // The saved log-derived value stays stable when later tail records arrive.
    append(&fixture.log_path, &snapshot_line(5, 2, 99, false));
    app.poll_tail_now();
    app.navigate_to_step("preflight").expect("navigate away");
    app.navigate_to_step("observe").expect("navigate back");
    let views = app.field_editor_views("observe");
    let log = views
        .iter()
        .find(|field| field.field_id == "exosuit.capacity")
        .expect("log field after tail");
    assert_eq!(log.text, "48");
    assert_eq!(log.provenance, Provenance::Log);

    app.set_not_covered_editor_text("observe", "   ".to_owned());
    assert!(app.save_not_covered_reason("observe").is_err());
    app.set_not_covered_editor_text("observe", "weather prevented the view".to_owned());
    app.save_not_covered_reason("observe")
        .expect("not-covered reason");
    let step = app
        .active_run()
        .expect("active run")
        .record
        .step("observe")
        .expect("step");
    assert_eq!(
        step.not_covered_reason.as_deref(),
        Some("weather prevented the view")
    );
}

#[test]
fn cross_check_editor_is_user_selected_and_survives_tail_updates() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    let view = app
        .cross_check_editor_views("observe")
        .into_iter()
        .next()
        .expect("cross check");
    assert_eq!(view.prompt.id, "capacity");
    assert_eq!(view.observation_state, "observed");
    assert_eq!(view.probe_value_text.as_deref(), Some("48"));
    assert_eq!(view.outcome, None, "no automatic outcome selection");

    app.set_cross_check_ui_text("observe", "capacity", "47".to_owned());
    app.set_cross_check_discrepancy_note(
        "observe",
        "capacity",
        "UI and probe differ by one".to_owned(),
    );
    app.set_cross_check_outcome("observe", "capacity", CrossCheckOutcome::Mismatch);
    app.save_cross_check("observe", "capacity")
        .expect("save cross check");

    let step = app
        .active_run()
        .expect("active run")
        .record
        .step("observe")
        .expect("step");
    let record = step.cross_check("capacity").expect("cross check record");
    assert_eq!(record.ui_value, Some(json!("47")));
    assert_eq!(record.probe_value, Some(json!(48)));
    assert_eq!(record.outcome, Some(CrossCheckOutcome::Mismatch));
    assert_eq!(
        record.reference.as_ref().expect("reference").selector,
        "snapshot"
    );
    assert_ne!(record.revisions.len(), 0);

    append(&fixture.log_path, &snapshot_line(6, 2, 99, false));
    app.poll_tail_now();
    app.navigate_to_step("preflight").expect("navigate away");
    app.navigate_to_step("observe").expect("navigate back");
    let view = app
        .cross_check_editor_views("observe")
        .into_iter()
        .next()
        .expect("cross check after tail");
    assert_eq!(view.ui_text, "47");
    assert_eq!(view.outcome, Some(CrossCheckOutcome::Mismatch));
    assert_eq!(view.probe_value_text.as_deref(), Some("48"));
}

#[test]
fn anomaly_create_edit_move_and_revision_history_are_durable() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    let view = app.anomaly_editor_view();
    assert_ne!(view.references.len(), 0);
    app.set_anomaly_timestamp("2026-12-06T15:10:00Z".to_owned());
    app.set_anomaly_step("observe".to_owned());
    app.set_anomaly_description("Unexpected inventory flash".to_owned());
    app.set_anomaly_effect("One snapshot is unusable".to_owned());
    app.set_anomaly_reference(Some(view.references[0].1.clone()));
    app.save_anomaly().expect("create anomaly");

    let (anomaly_id, reference) = {
        let step = app
            .active_run()
            .expect("active run")
            .record
            .step("observe")
            .expect("step");
        assert_eq!(step.anomalies.len(), 1);
        let anomaly = &step.anomalies[0];
        assert_eq!(anomaly.description, "Unexpected inventory flash");
        assert!(anomaly.reference.is_some());
        (anomaly.id.clone(), anomaly.reference.clone())
    };
    app.begin_anomaly_edit("observe", &anomaly_id);
    app.set_anomaly_description("Corrected description".to_owned());
    app.set_anomaly_step("preflight".to_owned());
    app.set_anomaly_correction_reason("typo in step and wording".to_owned());
    app.save_anomaly().expect("edit anomaly");

    let record = &app.active_run().expect("active run").record;
    assert_eq!(record.step("observe").expect("observe").anomalies.len(), 0);
    let anomaly = &record.step("preflight").expect("preflight").anomalies[0];
    assert_eq!(anomaly.description, "Corrected description");
    assert_eq!(anomaly.reference, reference);
    assert_eq!(anomaly.revisions.len(), 1);
    assert!(
        anomaly.revisions[0]
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("typo"))
    );
}

#[test]
fn current_step_editors_render_headlessly_without_panicking() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    app.begin_annotation_action("marker");
    app.set_annotation_dialog_label("Rendered marker".to_owned());
    app.confirm_annotation_dialog().expect("annotation");
    app.set_notes_editor_text("observe", "rendered note".to_owned());
    let context = eframe::egui::Context::default();
    let mut rendered = false;
    let mut output = context.run_ui(eframe::egui::RawInput::default(), |ui| {
        iss_companion::ui::render(&mut app, ui);
        rendered = true;
    });
    output.textures_delta.clear();
    assert!(rendered);
    assert!(app.active_run().is_some());
}

#[test]
fn saves_go_through_run_store_and_status_reflects_saved_and_unsaved() {
    let fixture = Fixture::new();
    let mut app = fixture.app();
    let metadata_before = fs::read(&fixture.metadata_path).expect("metadata bytes");
    app.set_notes_editor_text("observe", "unsaved buffer".to_owned());
    assert!(
        app.save_status_text()
            .is_some_and(|status| status.contains("UNSAVED"))
    );
    app.save_notes("observe").expect("save notes");
    assert!(
        app.save_status_text()
            .is_some_and(|status| status.contains("saved"))
    );

    let path = record_path(&app);
    assert!(path.ends_with(RUN_RECORD_FILE));
    let persisted =
        RunRecord::parse(&fs::read_to_string(&path).expect("run record")).expect("valid record");
    assert_eq!(
        persisted.step("observe").expect("observe").notes,
        "unsaved buffer"
    );
    assert_eq!(
        persisted.step("observe").expect("observe").status,
        CompletionStatus::NotStarted
    );
    assert!(
        !fixture
            .temp
            .path()
            .join("backup-must-never-be-created")
            .exists()
    );
    assert_eq!(
        fs::read(&fixture.metadata_path).expect("metadata bytes after"),
        metadata_before,
        "editor saves must not modify session.json"
    );
}
