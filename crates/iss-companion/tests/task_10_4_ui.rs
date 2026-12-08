//! Integration coverage for task 10.4 screenshot and completion UI state.
//!
//! Fixtures are synthetic temp directories. Clipboard/file-picker access is
//! explicitly invoked through fake platform adapters; the tests verify no
//! implicit reads, durable `Run_Record` writes, retry behavior, completion
//! policy, persistence ordering, and reopen-on-edit.

use std::cell::Cell;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use iss_companion::app::{CompanionApp, CompanionConfig};
use iss_companion::platform::{ClipboardImageError, ClipboardImages, FilePicker, RgbaImage};
use iss_logic::companion_run::{CompletionStatus, GapKind, RUN_RECORD_FILE, RunRecord};
use iss_logic::session_log::{MarkerData, Record, RecordBody};
use serde_json::{Map, json};

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";

const DEFINITION_TOML: &str = r#"
schema = 1
name = "task_10_4_probe"
version = 1
title = "Task 10.4 synthetic checklist"
probes = ["task_10_4_probe"]
source = "docs/testing/probe-sessions.md#task-10-4"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.snapshot]
label = "F6 snapshot"
kind = "observation"
probe = "task_10_4_probe"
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
instruction = "Observe the synthetic state."
next_action = "Record evidence and complete explicitly."
source = "docs/testing/probe-sessions.md#task-10-4"
required_markers = 1

[[steps.observations]]
selector = "snapshot"
min_count = 1
expected_id = 1

[[steps.screenshots]]
id = "grid-shot"
prompt = "Capture the synthetic grid."
association = "snapshot"
required = false

[[steps]]
id = "persistence-save"
order = 900
phase = "persistence-save"
title = "Final save"
instruction = "Save the synthetic state."
next_action = "Reload."
source = "docs/testing/probe-sessions.md#task-10-4-persistence"

[[steps]]
id = "persistence-reload"
order = 910
phase = "persistence-reload"
title = "Final reload"
instruction = "Reload the synthetic state."
next_action = "Dump."
source = "docs/testing/probe-sessions.md#task-10-4-persistence"

[[steps]]
id = "persistence-dump"
order = 920
phase = "persistence-dump"
title = "Final dump"
instruction = "Dump the synthetic log."
next_action = "Compare."
source = "docs/testing/probe-sessions.md#task-10-4-persistence"

[[steps]]
id = "persistence-compare"
order = 930
phase = "persistence-compare"
title = "Final compare"
instruction = "Compare the synthetic state."
next_action = "Complete the run."
source = "docs/testing/probe-sessions.md#task-10-4-persistence"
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
    fn new(close: bool) -> Self {
        let temp = tempfile::tempdir().expect("temp fixture");
        let output = temp.path().join("probes").join("output");
        let session = output.join(SESSION_ID);
        let checklists = temp.path().join("checklists");
        let repo_root = temp.path().join("repo");
        fs::create_dir_all(&session).expect("session dir");
        fs::create_dir_all(&checklists).expect("checklist dir");
        fs::create_dir_all(&repo_root).expect("repo dir");
        fs::write(checklists.join("task_10_4_probe.toml"), DEFINITION_TOML).expect("definition");
        let metadata = json!({
            "schema": 1,
            "session_id": SESSION_ID,
            "started_at": STARTED_AT,
            "game_build": "187408",
            "nmspy": "187080.0",
            "pymhf": "0.2.5",
            "build_mismatch": false,
            "probes": ["task_10_4_probe"],
            "backup_dir": temp.path().join("must-not-be-created")
        });
        let metadata_path = session.join("session.json");
        let log_path = session.join("session.jsonl");
        fs::write(&metadata_path, metadata.to_string()).expect("metadata");
        let mut log = format!(
            "{}{}{}",
            record_line(0, "session", header_body()),
            record_line(
                1,
                "task_10_4_probe",
                RecordBody::Marker {
                    data: MarkerData { number: 7 }
                }
            ),
            snapshot_line(2, 1)
        );
        if close {
            log.push_str(&record_line(
                3,
                "session",
                RecordBody::Close {
                    ended_at: "2026-12-06T15:05:00Z".to_owned(),
                    observation_count: 1,
                },
            ));
        }
        fs::write(&log_path, log).expect("log");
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
        app.set_checklist_choice("task_10_4_probe");
        app.try_open_selected_run().expect("open synthetic run");
        app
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
        probes: vec!["task_10_4_probe".to_owned()],
        started_at: STARTED_AT.to_owned(),
    }
}

fn snapshot_line(seq: u64, snapshot: u64) -> String {
    record_line(
        seq,
        "task_10_4_probe",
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

fn png_bytes() -> Vec<u8> {
    use image::ImageEncoder as _;

    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&[1, 2, 3, 255], 1, 1, image::ExtendedColorType::Rgba8)
        .expect("png");
    bytes
}

struct FakeClipboard {
    result: Result<RgbaImage, ClipboardImageError>,
    reads: Cell<usize>,
}

impl FakeClipboard {
    fn image() -> Self {
        Self {
            result: Ok(RgbaImage::new(1, 1, vec![1, 2, 3, 255]).expect("rgba")),
            reads: Cell::new(0),
        }
    }

    fn missing() -> Self {
        Self {
            result: Err(ClipboardImageError::NoImage),
            reads: Cell::new(0),
        }
    }
}

impl ClipboardImages for FakeClipboard {
    fn paste_image(&self) -> Result<RgbaImage, ClipboardImageError> {
        self.reads.set(self.reads.get() + 1);
        self.result.clone()
    }
}

struct FakePicker {
    path: PathBuf,
    requests: Cell<usize>,
}

impl FilePicker for FakePicker {
    fn pick_image_file(&self) -> Option<PathBuf> {
        self.requests.set(self.requests.get() + 1);
        Some(self.path.clone())
    }
}

fn record_path(app: &CompanionApp) -> PathBuf {
    app.active_run()
        .expect("active run")
        .store
        .run_paths()
        .record_path()
}

fn complete_all_steps(app: &mut CompanionApp) {
    for step_id in [
        "persistence-save",
        "persistence-reload",
        "persistence-dump",
        "persistence-compare",
    ] {
        app.complete_step_completed(step_id)
            .unwrap_or_else(|error| panic!("complete {step_id}: {error}"));
    }
}

fn annotate_required_observation(app: &mut CompanionApp) {
    app.navigate_to_step("observe").expect("observe");
    app.begin_annotation_action("marker");
    app.set_annotation_dialog_label("Required marker".to_owned());
    app.confirm_annotation_dialog().expect("marker annotation");
    app.begin_annotation_action("snapshot");
    app.set_annotation_dialog_label("Required snapshot".to_owned());
    app.confirm_annotation_dialog()
        .expect("snapshot annotation");
}

#[test]
fn screenshot_paste_is_explicit_and_saves_relative_evidence() {
    let fixture = Fixture::new(true);
    let mut app = fixture.app();
    app.navigate_to_step("observe").expect("observe");
    let clipboard = FakeClipboard::image();
    assert_eq!(clipboard.reads.get(), 0);
    let panel = app.screenshot_panel_view().expect("screenshot panel");
    assert_eq!(
        clipboard.reads.get(),
        0,
        "rendering the panel must not read"
    );
    assert!(panel.can_import, "one existing snapshot is selected");
    assert_eq!(panel.selected_prompt.as_deref(), Some("grid-shot"));
    assert_eq!(panel.references.len(), 1);

    let metadata_before = fs::read(&fixture.metadata_path).expect("metadata bytes");
    app.set_screenshot_caption("observe", "Synthetic grid caption".to_owned());
    app.paste_screenshot_with("observe", &clipboard)
        .expect("explicit paste");
    assert_eq!(clipboard.reads.get(), 1);
    let log_before = fs::read(&fixture.log_path).expect("log bytes");

    let panel = app.screenshot_panel_view().expect("panel after import");
    assert_eq!(panel.saved.len(), 1);
    let saved = &panel.saved[0];
    assert!(saved.saved);
    assert!(saved.relative_path.starts_with("companion/"));
    assert!(saved.relative_path.contains("/screenshots/"));
    assert_eq!(saved.caption, "Synthetic grid caption");
    assert_eq!(saved.save_status, "saved");
    assert_eq!(saved.source, "clipboard");
    let destination = fixture.output.join(SESSION_ID).join(&saved.relative_path);
    assert!(destination.is_file(), "saved evidence file exists");
    assert_eq!(
        fs::read(&fixture.log_path).expect("log unchanged"),
        log_before,
        "screenshot import must not alter session.jsonl"
    );
    let persisted = RunRecord::parse(&fs::read_to_string(record_path(&app)).expect("run record"))
        .expect("valid run record");
    assert_eq!(persisted.steps[0].screenshots.len(), 1);
    assert_eq!(
        persisted.steps[0].screenshots[0].caption.as_deref(),
        Some("Synthetic grid caption")
    );
    assert_eq!(
        fs::read(&fixture.metadata_path).expect("metadata unchanged"),
        metadata_before
    );
}

#[test]
fn screenshot_file_picker_opens_only_on_request_and_failure_retry_uses_new_name() {
    let fixture = Fixture::new(true);
    let mut app = fixture.app();
    app.navigate_to_step("observe").expect("observe");
    let source = fixture.temp.path().join("source.png");
    fs::write(&source, png_bytes()).expect("source");
    let picker = FakePicker {
        path: source.clone(),
        requests: Cell::new(0),
    };
    assert_eq!(picker.requests.get(), 0);
    assert!(
        app.pick_screenshot_file_with("observe", &picker)
            .expect("pick")
    );
    assert_eq!(picker.requests.get(), 1);
    let first_name = app.screenshot_panel_view().expect("panel").saved[0]
        .relative_path
        .clone();

    let missing = FakeClipboard::missing();
    let error = app
        .paste_screenshot_with("observe", &missing)
        .expect_err("missing clipboard image fails");
    assert!(error.contains("clipboard"));
    assert_eq!(missing.reads.get(), 1);
    let failure = app
        .screenshot_panel_view()
        .expect("panel")
        .failures
        .into_iter()
        .next()
        .expect("failure record");
    assert!(failure.retry_available);
    assert_eq!(
        app.active_run()
            .expect("run")
            .record
            .step("observe")
            .expect("step")
            .screenshots
            .len(),
        1
    );

    let retry = FakeClipboard::image();
    app.retry_screenshot_failure_with(&failure.id, &retry)
        .expect("retry with fresh name");
    let panel = app.screenshot_panel_view().expect("panel after retry");
    assert_eq!(panel.saved.len(), 2);
    let second = panel
        .saved
        .iter()
        .find(|saved| saved.relative_path != first_name)
        .expect("new screenshot name");
    assert_ne!(second.relative_path, first_name);
    assert_eq!(retry.reads.get(), 1);
}

#[test]
fn completion_requires_explicit_actions_and_persistence_order() {
    let fixture = Fixture::new(false);
    let mut app = fixture.app();
    let error = app
        .complete_step_completed("persistence-reload")
        .expect_err("reload cannot precede save");
    assert!(error.contains("persistence") || error.contains("save"));
    let run = &app.active_run().expect("run").record;
    assert_eq!(
        run.step("persistence-reload").expect("reload").status,
        CompletionStatus::NotStarted
    );
    assert!(
        run.step("persistence-reload")
            .expect("reload")
            .anomalies
            .iter()
            .any(|anomaly| anomaly.description.contains("persistence order"))
    );
    let gaps = app.run_gap_summary().expect("gap summary");
    assert!(gaps.iter().any(|gap| gap.kind == GapKind::MissingClose));

    app.complete_step_completed("persistence-save")
        .expect("save can complete after the deviation was recorded");
    app.complete_step_with_reason(
        "persistence-reload",
        "recorded earlier out of order".to_owned(),
    )
    .expect("reload now follows save; the anomaly remains a gap");
    app.complete_step_completed("persistence-dump")
        .expect("dump after reload");
    app.complete_step_completed("persistence-compare")
        .expect("compare after dump");
    annotate_required_observation(&mut app);
    let completed = app.complete_step_completed("observe");
    assert!(completed.is_ok(), "{completed:?}");
    let view = app.run_completion_view().expect("run completion");
    assert!(
        view.persistence_order_valid,
        "the corrected sequence is valid; the earlier deviation remains an anomaly"
    );
    assert!(!view.offer.allows_completed());
    assert!(view.offer.allows_completed_with_gaps());
    assert!(
        view.gap_summary
            .iter()
            .any(|gap| gap.kind == GapKind::PersistenceOrder)
    );
    let error = app
        .complete_run_completed()
        .expect_err("open/incomplete session and anomaly gaps block completed");
    assert_ne!(error, "");
    app.complete_run_with_reason("open log and recorded persistence deviation".to_owned())
        .expect("explicit completed-with-gaps");
    assert_eq!(
        app.active_run().expect("run").record.completion,
        CompletionStatus::CompletedWithGaps
    );

    app.set_notes_editor_text("observe", "edited after completion".to_owned());
    app.save_notes("observe").expect("edit reopens");
    let run = &app.active_run().expect("run").record;
    assert_eq!(
        run.step("observe").expect("observe").status,
        CompletionStatus::InProgress
    );
    assert_eq!(run.completion, CompletionStatus::Reopened);
    assert_eq!(run.completion_revisions.len(), 2);
}

#[test]
fn closed_clean_run_completes_and_reopens_through_existing_model() {
    let fixture = Fixture::new(true);
    let mut app = fixture.app();
    annotate_required_observation(&mut app);
    app.complete_step_completed("observe")
        .expect("complete observe");
    complete_all_steps(&mut app);
    app.complete_run_completed().expect("completed run");
    assert_eq!(
        app.active_run().expect("run").record.completion,
        CompletionStatus::Completed
    );
    assert!(
        app.save_status_text()
            .is_some_and(|status| status.contains("saved"))
    );
    let path = record_path(&app);
    let persisted = RunRecord::parse(&fs::read_to_string(&path).expect("record"))
        .expect("valid persisted record");
    assert_eq!(persisted.completion, CompletionStatus::Completed);

    app.set_notes_editor_text("observe", "post-completion correction".to_owned());
    app.save_notes("observe").expect("save correction");
    let run = &app.active_run().expect("run").record;
    assert_eq!(run.completion, CompletionStatus::Reopened);
    assert_eq!(
        run.step("observe").expect("observe").status,
        CompletionStatus::InProgress
    );
    assert_eq!(run.completion_revisions.len(), 2);
    assert_eq!(
        run.step("observe").expect("observe").status_revisions.len(),
        1
    );
}

#[test]
fn headless_render_includes_screenshot_and_completion_controls() {
    let fixture = Fixture::new(true);
    let mut app = fixture.app();
    app.navigate_to_step("observe").expect("observe");
    let context = eframe::egui::Context::default();
    let mut rendered = false;
    let mut output = context.run_ui(eframe::egui::RawInput::default(), |ui| {
        iss_companion::ui::render(&mut app, ui);
        rendered = true;
    });
    output.textures_delta.clear();
    assert!(rendered);
    assert!(app.screenshot_panel_view().is_some());
    assert!(app.step_completion_view().is_some());
    assert!(app.run_completion_view().is_some());
}

#[test]
fn session_inputs_are_never_modified_by_completion_or_screenshots() {
    let fixture = Fixture::new(true);
    let metadata_before = fs::read(&fixture.metadata_path).expect("metadata");
    let log_before = fs::read(&fixture.log_path).expect("log");
    let mut app = fixture.app();
    app.navigate_to_step("observe").expect("observe");
    let clipboard = FakeClipboard::image();
    app.paste_screenshot_with("observe", &clipboard)
        .expect("screenshot");
    annotate_required_observation(&mut app);
    app.complete_step_completed("observe").expect("complete");
    complete_all_steps(&mut app);
    app.complete_run_completed().expect("complete run");
    assert_eq!(
        fs::read(&fixture.metadata_path).expect("metadata after"),
        metadata_before
    );
    assert_eq!(fs::read(&fixture.log_path).expect("log after"), log_before);
    let mut writer = OpenOptions::new()
        .append(true)
        .open(&fixture.log_path)
        .expect("append remains possible");
    writer
        .write_all(b"")
        .expect("writer can still append after Companion reads");
    assert!(record_path(&app).is_file());
    assert!(record_path(&app).ends_with(RUN_RECORD_FILE));
}

#[allow(dead_code)]
fn write_source(path: &Path) {
    fs::write(path, png_bytes()).expect("source image");
}

#[test]
fn checklist_mismatch_opens_read_only_or_explicit_migration_without_writes() {
    let fixture = Fixture::new(true);
    let mut app = fixture.app();
    app.navigate_to_step("observe").expect("observe");
    let old_record_path = record_path(&app);
    let old_bytes = fs::read(&old_record_path).expect("old record bytes");
    let old_run_id = app.active_run().expect("run").record.run_id.clone();
    let changed = DEFINITION_TOML.replace("version = 1", "version = 2");
    fs::write(fixture.checklists.join("task_10_4_probe.toml"), changed).expect("v2 definition");

    let mut review_app = fixture.app();
    review_app
        .try_open_selected_run()
        .expect("incompatible run opens review");
    let review = review_app.run_review_view().expect("review view");
    assert_eq!(review.run_id, old_run_id);
    assert!(review.migration_available);
    assert!(review_app.active_run().is_none());
    review_app
        .open_run_review_read_only()
        .expect("read-only review");
    assert!(review_app.run_access_view().expect("access").read_only);
    review_app.set_notes_editor_text("observe", "must not persist".to_owned());
    assert!(review_app.save_notes("observe").is_err());
    assert_eq!(
        fs::read(&old_record_path).expect("old record after read-only"),
        old_bytes,
        "read-only review must not write the old record"
    );

    let mut migration_app = fixture.app();
    migration_app
        .try_open_selected_run()
        .expect("incompatible run opens review");
    migration_app
        .start_explicit_migration()
        .expect("explicit migration");
    let migrated = &migration_app.active_run().expect("migrated run").record;
    assert_ne!(migrated.run_id, old_run_id);
    assert_eq!(
        migrated.supersedes_run_id.as_deref(),
        Some(old_run_id.as_str())
    );
    assert_eq!(
        fs::read(&old_record_path).expect("old record after migration"),
        old_bytes,
        "migration must preserve the old record"
    );
    assert!(
        migration_app
            .active_notice()
            .is_some_and(|notice| notice.contains("no evidence was copied"))
    );
}

#[test]
fn damaged_run_requires_confirmation_and_recovers_into_fresh_run() {
    let fixture = Fixture::new(true);
    let app = fixture.app();
    let old_run_id = app.active_run().expect("run").record.run_id.clone();
    let old_record_path = record_path(&app);
    let valid = app
        .active_run()
        .expect("run")
        .record
        .to_json()
        .expect("record json");
    let damaged = format!("{valid}\n{{\"trailing\":true}}");
    fs::write(&old_record_path, &damaged).expect("damage current record");

    let mut recovered_app = fixture.app();
    recovered_app
        .try_open_selected_run()
        .expect("damaged run opens recovery review");
    let recovery = recovered_app.recovery_review_view().expect("recovery view");
    assert!(recovery.can_recover);
    assert!(recovery.recoverable_range.is_some());
    assert!(recovered_app.active_run().is_none());
    recovered_app
        .confirm_recovery()
        .expect("confirmed recovery");
    let active = recovered_app.active_run().expect("recovered active run");
    assert_ne!(active.record.run_id, old_run_id);
    assert_eq!(
        active.record.supersedes_run_id.as_deref(),
        Some(old_run_id.as_str())
    );
    assert!(!active.is_read_only());
    assert_eq!(
        fs::read_to_string(&old_record_path).expect("damaged record preserved"),
        damaged,
        "the damaged current file must remain untouched"
    );
    let old_dir = old_record_path.parent().expect("old run dir");
    assert!(
        fs::read_dir(old_dir)
            .expect("old run dir entries")
            .filter_map(Result::ok)
            .any(|entry| entry
                .file_name()
                .to_string_lossy()
                .starts_with("run-record.recovery-")),
        "a separate recovery record must be written"
    );
}
