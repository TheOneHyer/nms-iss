//! Headless GUI coverage for task 21.2 of `probe-workbench`.
//!
//! Each frame runs the real `CompanionApp::ui` path in an in-memory
//! `egui::Context` with `MissingGlyphPolicy::Panic`. Keyboard input is synthetic
//! egui key events, and AccessKit supplies names, bounds, focus, and disabled
//! state. Child processes go to `TestProcessRunner`, and the screenshot watcher
//! lists an injected directory. Every fixture lives in a `tempfile` tree and the
//! theme source is injected, so no test opens a window, captures the screen,
//! reads the real OS theme, or starts NMS, pyMHF, Steam, or a real `probe-run`.
//!
//! Text size is the Workbench setting, set to 100, 150, and 200 percent. The
//! Windows display scale is egui's pixels-per-point. The matrix tests run it at
//! 100, 150, and 200 percent, which at 200 percent also exercises the
//! single-column reflow below 720 logical points.
//!
//! Covers Requirements 13.1, 24.1, 24.2, and 24.5. Requirement 24.5's matrix
//! covers the Light, Dark, and synthetic high-contrast palettes.

#![allow(clippy::too_many_lines)]

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::App as _;
use eframe::egui::{self, Context, Event, Key, Modifiers, Pos2, Rect, Vec2};
use iss_companion::app::{CompanionApp, CompanionConfig};
use iss_companion::platform::{
    AppLocalKeys, FontSet, OutputStream, SystemColors, SystemTheme, TestCheck, TestProcessRunner,
    TestThemeSource, ThemeSnapshot,
};
use iss_companion::screenshots::watch::TestScreenshotLister;
use iss_companion::ui::accessibility;
use iss_companion::ui::pipeline::{APP_LOCAL_REGISTRATION_NOTICE, pipeline_view};
use iss_companion::ui::theme;
use iss_companion::{ANNOTATIONS_ONLY_NOTICE, CandidateMeta, FOCUS_SCOPE_NOTICE, PreflightDraft};
use iss_logic::companion_run::{NavigationEntry, RegistrationProvenance, ScreenshotSourceKind};
use iss_logic::session_log::{MarkerData, Record, RecordBody};
use iss_logic::workbench_registration::RecordSource;
use iss_logic::workbench_runner::{
    DevTask, RUNNER_JSON_PREFIX, RUNNER_RESULT_SCHEMA, RunnerFailureCode, RunnerResult,
};
use iss_logic::workbench_theme::{self, Theme};
use serde_json::{Map, json};

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";
/// Inside the tray's correlation window for a capture 120 s after session start.
const SNAPSHOT_AT: &str = "2026-12-06T15:01:00Z";
const PROBE: &str = "gui_probe";
const PHYSICAL_SIZE: [f32; 2] = [1280.0, 720.0];
const SCALES: [f32; 3] = [1.0, 1.5, 2.0];
const TEXT_SIZES: [u16; 3] = [100, 150, 200];
/// 2026-12-06T15:00:00Z in Unix milliseconds.
const SESSION_START_MS: u64 = 1_796_569_200_000;
const WATCH_INTERVAL: Duration = Duration::from_secs(1);
const TARGET_MIN_POINTS: f32 = 24.0;
const FOCUS_MIN_WIDTH: f32 = 2.0;
/// Frames allowed for a keyboard focus scroll to bring a control into view.
const FOCUS_SCROLL_FRAMES: usize = 60;
const NOTE_EDITOR: &str = "Per-step notes";
const PREFLIGHT_LABELS: [&str; 3] = [
    "NMS is closed",
    "The dedicated Test_Save is identified",
    "Only that Test_Save slot will be loaded",
];

const DEFINITION_TOML: &str = r#"
schema = 1
name = "gui_probe"
version = 1
title = "Pipeline and tray synthetic checklist"
probes = ["gui_probe"]
source = "docs/testing/probe-sessions.md#gui-pipeline-tray"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.snapshot]
label = "F6 synthetic snapshot"
kind = "observation"
probe = "gui_probe"
group = "none"
id_pointer = "/data/snapshot"
context_pointers = ["/data/snapshot"]

[[selectors.snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[[steps]]
id = "observe"
order = 20
phase = "procedure"
title = "Observe and annotate"
instruction = "Press F8 and F6 in game, then return to the Workbench."
next_action = "Review the registrations and attach the screenshot."
expected = ["One game-produced Marker", "One synthetic Probe_Snapshot"]
required_markers = 1
source = "docs/testing/probe-sessions.md#gui-pipeline-tray"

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
instruction = "Save the dedicated synthetic test state."
next_action = "Reload the synthetic test state."
source = "docs/testing/probe-sessions.md#gui-pipeline-tray"

[[steps]]
id = "persistence-reload"
order = 910
phase = "persistence-reload"
title = "Final reload"
instruction = "Reload the dedicated synthetic test state."
next_action = "Dump the synthetic Session_Log."
source = "docs/testing/probe-sessions.md#gui-pipeline-tray"

[[steps]]
id = "persistence-dump"
order = 920
phase = "persistence-dump"
title = "Final dump"
instruction = "Dump the synthetic Session_Log."
next_action = "Compare the synthetic state."
source = "docs/testing/probe-sessions.md#gui-pipeline-tray"

[[steps]]
id = "persistence-compare"
order = 930
phase = "persistence-compare"
title = "Final compare"
instruction = "Compare the reloaded synthetic state."
next_action = "Complete the synthetic run."
source = "docs/testing/probe-sessions.md#gui-pipeline-tray"
"#;

struct Fixture {
    _temp: tempfile::TempDir,
    output: PathBuf,
    checklists: PathBuf,
    repo_root: PathBuf,
    source_root: PathBuf,
    backup_dir: PathBuf,
    metadata_path: PathBuf,
    log_path: PathBuf,
}

impl Fixture {
    fn new(initial_records: &str) -> Self {
        let temp = tempfile::tempdir().expect("temp fixture root");
        let output = temp.path().join("probes").join("output");
        let session_dir = output.join(SESSION_ID);
        let checklists = temp.path().join("checklists");
        let repo_root = temp.path().join("repo");
        let source_root = temp.path().join("sources");
        let backup_dir = temp.path().join("backup-must-never-be-created");
        for directory in [&session_dir, &checklists, &repo_root, &source_root] {
            make_dir(directory);
        }
        fs::write(checklists.join("gui_probe.toml"), DEFINITION_TOML).expect("synthetic checklist");
        let metadata_path = session_dir.join("session.json");
        let metadata = json!({
            "schema": 1,
            "session_id": SESSION_ID,
            "started_at": STARTED_AT,
            "game_build": "187408",
            "nmspy": "187080.0",
            "pymhf": "0.2.5",
            "build_mismatch": false,
            "probes": [PROBE],
            "backup_dir": backup_dir,
        });
        fs::write(&metadata_path, metadata.to_string()).expect("session metadata");
        let log_path = session_dir.join("session.jsonl");
        fs::write(&log_path, format!("{}{initial_records}", header_line())).expect("session log");
        Self {
            _temp: temp,
            output,
            checklists,
            repo_root,
            source_root,
            backup_dir,
            metadata_path,
            log_path,
        }
    }

    /// Opens the synthetic run. The `Process_Runner`, theme source, fonts, and
    /// monitor geometry are injected, so no real process, OS theme, or monitor
    /// is queried during these flows.
    fn app(&self, runner: Arc<TestProcessRunner>) -> CompanionApp {
        let config = CompanionConfig::new(&self.output, &self.checklists, &self.repo_root)
            .with_initial_session(Some(SESSION_ID.to_owned()));
        let mut app = CompanionApp::new(config);
        app.set_shared_process_runner(runner)
            .expect("injected Process_Runner");
        app.set_theme_source(TestThemeSource::from_snapshot(ThemeSnapshot::new(
            SystemTheme::Light,
            false,
            SystemColors::default(),
        )));
        app.set_font_set(FontSet::bundled());
        app.set_monitor_work_areas(Vec::new());
        app.set_checklist_choice(PROBE);
        app.try_open_selected_run().expect("open synthetic run");
        app.navigate_to_step("observe").expect("observe step");
        app
    }

    fn append(&self, text: &str) {
        let mut writer = OpenOptions::new()
            .append(true)
            .open(&self.log_path)
            .expect("append synthetic Session_Log");
        writer.write_all(text.as_bytes()).expect("append records");
        writer.flush().expect("flush synthetic records");
    }

    fn session_bytes(&self) -> (Vec<u8>, Vec<u8>) {
        (
            fs::read(&self.metadata_path).expect("metadata bytes"),
            fs::read(&self.log_path).expect("log bytes"),
        )
    }

    fn steam_screenshots(&self) -> PathBuf {
        self.source_root
            .join("Steam")
            .join("userdata")
            .join("123")
            .join("760")
            .join("remote")
            .join("275850")
            .join("screenshots")
    }
}

fn record_line(seq: u64, at: &str, probe: &str, body: RecordBody) -> String {
    let record = Record {
        seq,
        t: at.to_owned(),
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
        STARTED_AT,
        "session",
        RecordBody::Header {
            schema: 1,
            session_id: SESSION_ID.to_owned(),
            game_build: "187408".to_owned(),
            nmspy: "187080.0".to_owned(),
            pymhf: "0.2.5".to_owned(),
            build_mismatch: false,
            probes: vec![PROBE.to_owned()],
            started_at: STARTED_AT.to_owned(),
        },
    )
}

fn marker_line(seq: u64, number: u64) -> String {
    record_line(
        seq,
        STARTED_AT,
        PROBE,
        RecordBody::Marker {
            data: MarkerData { number },
        },
    )
}

fn snapshot_line(seq: u64, snapshot: u64, at: &str) -> String {
    record_line(
        seq,
        at,
        PROBE,
        RecordBody::Observation {
            data: Map::from_iter([
                ("record".to_owned(), json!("snapshot-complete")),
                ("snapshot".to_owned(), json!(snapshot)),
                ("capacity".to_owned(), json!(48)),
            ]),
            layout_unverified: Some(false),
            thread: None,
            on_game_thread: None,
            marker: None,
        },
    )
}

/// One synthetic frame source. Every frame runs the real app and keeps the
/// missing-glyph policy at fail, so an undrawable character panics the test.
struct Harness {
    app: CompanionApp,
    ctx: Context,
    frame: eframe::Frame,
    scale: f32,
}

impl Harness {
    fn new(app: CompanionApp, scale: f32) -> Self {
        let ctx = Context::default();
        ctx.enable_accesskit();
        ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Panic);
        Self {
            app,
            ctx,
            frame: eframe::Frame::_new_kittest(),
            scale,
        }
    }

    /// Runs one frame. The window is focused or unfocused as `focused` says.
    fn run(&mut self, focused: bool, events: Vec<Event>) -> egui::FullOutput {
        self.ctx.set_pixels_per_point(self.scale);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(PHYSICAL_SIZE[0] / self.scale, PHYSICAL_SIZE[1] / self.scale),
            )),
            focused,
            events,
            ..egui::RawInput::default()
        };
        let app = &mut self.app;
        let frame = &mut self.frame;
        let mut output = self.ctx.run_ui(input, |ui| app.ui(ui, frame));
        output.textures_delta.clear();
        output
    }

    /// Two frames, so the first frame's layout settles before assertions.
    fn warm(&mut self) -> egui::FullOutput {
        let _ = self.run(true, Vec::new());
        self.run(true, Vec::new())
    }
}

fn key_press(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::default(),
    }
}

fn key_release(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: Modifiers::default(),
    }
}

fn key_tap(key: Key) -> Vec<Event> {
    vec![key_press(key), key_release(key)]
}

/// Presses a key and returns a settled frame, so the result of the activation
/// is visible in the returned output.
fn press(harness: &mut Harness, key: Key) -> egui::FullOutput {
    let _ = harness.run(true, key_tap(key));
    harness.run(true, Vec::new())
}

fn accesskit_update(output: &egui::FullOutput) -> &egui::accesskit::TreeUpdate {
    output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("AccessKit is enabled for every headless frame")
}

fn accesskit_nodes(
    output: &egui::FullOutput,
) -> &[(egui::accesskit::NodeId, egui::accesskit::Node)] {
    &accesskit_update(output).nodes
}

/// Labels name controls. Text widgets expose their words as `value`.
fn node_text(node: &egui::accesskit::Node) -> Option<&str> {
    node.label().or_else(|| node.value())
}

fn all_labels(output: &egui::FullOutput) -> Vec<String> {
    accesskit_nodes(output)
        .iter()
        .filter_map(|(_, node)| node.label().map(str::to_owned))
        .collect()
}

fn joined_text(output: &egui::FullOutput) -> String {
    accesskit_nodes(output)
        .iter()
        .filter_map(|(_, node)| node_text(node))
        .collect::<Vec<_>>()
        .join("\n")
}

fn focused_id(output: &egui::FullOutput) -> egui::accesskit::NodeId {
    accesskit_update(output).focus
}

fn focused_label(output: &egui::FullOutput) -> Option<&str> {
    let update = accesskit_update(output);
    update
        .nodes
        .iter()
        .find(|(id, _)| *id == update.focus)
        .and_then(|(_, node)| node.label())
}

fn find_node<'a>(output: &'a egui::FullOutput, label: &str) -> &'a egui::accesskit::Node {
    accesskit_nodes(output)
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .map_or_else(
            || {
                panic!(
                    "missing AccessKit node `{label}`; labels: {:?}",
                    all_labels(output)
                )
            },
            |(_, node)| node,
        )
}

fn find_node_id(output: &egui::FullOutput, label: &str) -> egui::accesskit::NodeId {
    accesskit_nodes(output)
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .map_or_else(
            || {
                panic!(
                    "missing AccessKit node `{label}`; labels: {:?}",
                    all_labels(output)
                )
            },
            |(id, _)| *id,
        )
}

fn focus_request(output: &egui::FullOutput, label: &str) -> Event {
    Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Focus,
        target_node: find_node_id(output, label),
        target_tree: egui::accesskit::TreeId::ROOT,
        data: None,
    })
}

/// Enabled AccessKit input nodes are the keyboard-reachable control set.
fn focusable_nodes(output: &egui::FullOutput) -> Vec<(egui::accesskit::NodeId, String)> {
    accesskit_nodes(output)
        .iter()
        .filter(|(_, node)| {
            egui::accessibility::is_input(node.role())
                && !node.is_disabled()
                && node.supports_action(egui::accesskit::Action::Focus)
        })
        .map(|(id, node)| (*id, node.label().unwrap_or("").to_owned()))
        .collect()
}

fn has_label(output: &egui::FullOutput, label: &str) -> bool {
    accesskit_nodes(output)
        .iter()
        .any(|(_, node)| node.label() == Some(label))
}

fn is_disabled(output: &egui::FullOutput, label: &str) -> bool {
    find_node(output, label).is_disabled()
}

fn assert_disabled(output: &egui::FullOutput, label: &str) {
    assert!(
        is_disabled(output, label),
        "`{label}` must be disabled at this point"
    );
}

fn assert_enabled(output: &egui::FullOutput, label: &str) {
    let node = find_node(output, label);
    assert!(
        !node.is_disabled() && node.supports_action(egui::accesskit::Action::Focus),
        "`{label}` must be enabled and keyboard-focusable"
    );
}

fn assert_text(output: &egui::FullOutput, expected: &str) {
    assert!(
        joined_text(output).contains(expected),
        "missing visible text `{expected}`"
    );
}

fn assert_input_names(output: &egui::FullOutput) {
    for (_, node) in accesskit_nodes(output) {
        if egui::accessibility::is_input(node.role()) {
            let name = node.label().unwrap_or("").trim();
            assert!(
                !name.is_empty(),
                "interactive {:?} has no accessible name",
                node.role()
            );
        }
    }
}

fn assert_ascii_accessible_text(output: &egui::FullOutput) {
    for (_, node) in accesskit_nodes(output) {
        if let Some(text) = node_text(node) {
            assert!(
                text.is_ascii(),
                "Workbench-authored accessible text must be printable ASCII, got {text:?}"
            );
        }
    }
}

#[allow(clippy::cast_possible_truncation)]
fn accesskit_rect(rect: egui::accesskit::Rect) -> Rect {
    Rect::from_min_max(
        Pos2::new(rect.x0 as f32, rect.y0 as f32),
        Pos2::new(rect.x1 as f32, rect.y1 as f32),
    )
}

fn node_rect(node: &egui::accesskit::Node) -> Rect {
    let bounds = node
        .bounds()
        .unwrap_or_else(|| panic!("AccessKit node {:?} has no bounds", node.label()));
    accesskit_rect(bounds)
}

/// Every enabled interactive target is at least 24 by 24 logical points.
fn assert_enabled_targets_are_24_points(output: &egui::FullOutput, context: &str) {
    for (_, node) in accesskit_nodes(output) {
        if !egui::accessibility::is_input(node.role()) || node.is_disabled() {
            continue;
        }
        let Some(bounds) = node.bounds() else {
            continue;
        };
        let rect = accesskit_rect(bounds);
        assert!(
            rect.width() >= TARGET_MIN_POINTS && rect.height() >= TARGET_MIN_POINTS,
            "{context}: target `{}` ({:?}) is only {} by {} points",
            node.label().unwrap_or("<unnamed>"),
            node.role(),
            rect.width(),
            rect.height()
        );
    }
}

/// A focus outline is a stroke at least 2 points thick in the focus color that
/// overlaps the focused control and is inside its clip rectangle.
fn outline_is_visible(shape: &egui::Shape, color: egui::Color32, target: Rect, clip: Rect) -> bool {
    match shape {
        egui::Shape::Vec(children) => children
            .iter()
            .any(|child| outline_is_visible(child, color, target, clip)),
        egui::Shape::Rect(rect) => {
            let bounds = shape.visual_bounding_rect();
            rect.stroke.width >= FOCUS_MIN_WIDTH
                && rect.stroke.color == color
                && bounds.intersects(target)
                && bounds.intersects(clip)
        }
        _ => false,
    }
}

fn focus_outline_is_painted(ctx: &Context, output: &egui::FullOutput, label: &str) -> bool {
    let target = node_rect(find_node(output, label));
    let color = accessibility::focus_color(ctx);
    output
        .shapes
        .iter()
        .any(|clipped| outline_is_visible(&clipped.shape, color, target, clipped.clip_rect))
}

fn assert_focus_is_painted(ctx: &Context, output: &egui::FullOutput, label: &str) {
    assert!(
        focus_outline_is_painted(ctx, output, label),
        "focused `{label}` must paint a {FOCUS_MIN_WIDTH}-point focus outline inside its visible area"
    );
}

/// Moves focus with Tab until `label` is focused. Then it runs frames until the
/// focused control's outline is painted in its visible clip area, because a
/// keyboard focus scroll is animated over several frames.
fn tab_to(harness: &mut Harness, label: &str) -> egui::FullOutput {
    let mut output = harness.run(true, Vec::new());
    let budget = focusable_nodes(&output).len() + 8;
    let mut reached = false;
    for _ in 0..budget {
        output = harness.run(true, key_tap(Key::Tab));
        if focused_label(&output) == Some(label) {
            reached = true;
            break;
        }
    }
    assert!(
        reached,
        "Tab did not reach `{label}`; last focus was {:?}",
        focused_label(&output)
    );
    for _ in 0..FOCUS_SCROLL_FRAMES {
        if focus_outline_is_painted(&harness.ctx, &output, label) {
            break;
        }
        output = harness.run(true, Vec::new());
        assert_eq!(
            focused_label(&output),
            Some(label),
            "focus left `{label}` while it scrolled into view"
        );
    }
    assert_focus_is_painted(&harness.ctx, &output, label);
    output
}

/// Tabs to `label`, asserts its outline is painted, and activates it with Enter.
fn activate_by_keyboard(harness: &mut Harness, label: &str) -> egui::FullOutput {
    let output = tab_to(harness, label);
    assert_focus_is_painted(&harness.ctx, &output, label);
    press(harness, Key::Enter)
}

/// Selects the Pipeline Probe, toggles each pre-flight checkbox with Space, and
/// acknowledges the pre-flight checks. Every step is keyboard-only.
fn select_probe_and_acknowledge_by_keyboard(harness: &mut Harness) {
    let _ = activate_by_keyboard(harness, "Select Pipeline Probe");
    assert_eq!(
        pipeline_view(&harness.app).expect("Pipeline view").probe,
        PROBE
    );
    for label in PREFLIGHT_LABELS {
        let output = tab_to(harness, label);
        assert_focus_is_painted(&harness.ctx, &output, label);
        let _ = press(harness, Key::Space);
    }
    assert!(
        harness.app.preflight_draft().is_complete(),
        "Space must toggle every pre-flight checkbox"
    );
    let _ = activate_by_keyboard(harness, "Acknowledge pre-flight checks");
    let output = harness.warm();
    assert_enabled(&output, "Run ./dev check");
}

fn requested_tasks(runner: &TestProcessRunner) -> Vec<DevTask> {
    runner
        .check_requests()
        .into_iter()
        .map(|spec| spec.task)
        .collect()
}

fn result_line(result: &RunnerResult) -> String {
    format!(
        "{RUNNER_JSON_PREFIX}{}",
        serde_json::to_string(result).expect("runner result serializes")
    )
}

fn dry_run_result(allow_build_mismatch: bool) -> RunnerResult {
    RunnerResult {
        schema: RUNNER_RESULT_SCHEMA,
        stage: "ready".to_owned(),
        success: true,
        exit_code: 0,
        dry_run: true,
        failure_code: None,
        failure_reason: None,
        game_build: Some("187408".to_owned()),
        nmspy: Some("187080.0".to_owned()),
        build_mismatch: false,
        allow_build_mismatch,
        probes: vec![PROBE.to_owned()],
        session_id: None,
        session_dir: None,
        backup_dir: None,
        mods_dir: None,
        game_launch: None,
    }
}

fn build_mismatch_result() -> RunnerResult {
    RunnerResult {
        stage: "build-mismatch".to_owned(),
        success: false,
        exit_code: 2,
        failure_code: Some(RunnerFailureCode::BuildMismatch),
        failure_reason: Some("Game_Build and nmspy differ".to_owned()),
        build_mismatch: true,
        ..dry_run_result(false)
    }
}

fn step_statuses(app: &CompanionApp) -> Vec<String> {
    app.active_run()
        .expect("active run")
        .record
        .steps
        .iter()
        .map(|step| format!("{:?}", step.status))
        .collect()
}

/// The annotation button names exactly as the current step renders them.
fn annotation_button_labels(app: &CompanionApp) -> Vec<String> {
    let run = app.active_run().expect("active run");
    let title = run
        .definition
        .steps
        .iter()
        .find(|step| step.id == run.current_step)
        .map(|step| step.title.clone())
        .expect("current step title");
    let keys = AppLocalKeys::from_definition(&run.definition);
    ["marker", "snapshot"]
        .into_iter()
        .map(|id| {
            let action = keys.bindings().action(id).expect("annotation action");
            format!("{}, step {title}", action.accessible_name())
        })
        .collect()
}

/// Checks that a background record or candidate left focus, step state, the
/// annotation dialog, and the note buffer exactly as the user left them.
fn assert_focus_and_status_unchanged(
    harness: &mut Harness,
    output: &egui::FullOutput,
    focused_before: egui::accesskit::NodeId,
    statuses_before: &[String],
    context: &str,
) {
    assert_eq!(focused_id(output), focused_before, "{context}: focus moved");
    assert_eq!(
        focused_label(output),
        Some(NOTE_EDITOR),
        "{context}: focus left the note editor"
    );
    assert_eq!(
        step_statuses(&harness.app),
        statuses_before,
        "{context}: a step changed status"
    );
    assert!(
        harness.app.annotation_dialog().is_none(),
        "{context}: an annotation dialog opened"
    );
    assert!(
        !harness.app.take_annotation_dialog_focus_request(),
        "{context}: a focus request was queued for the annotation dialog"
    );
    assert_eq!(
        harness.app.notes_editor_text("observe"),
        "draft kept",
        "{context}: the note buffer changed"
    );
}

/// Focuses the per-step note editor and types a draft. Background records and
/// candidates must leave both the focus and this draft unchanged.
fn focus_note_editor_with_draft(harness: &mut Harness) -> egui::accesskit::NodeId {
    let mut output = harness.warm();
    if has_label(&output, "Current step tab") {
        // Narrow layouts render one tab at a time. The note editor and the
        // screenshot tray are on the Current step tab, so select it by keyboard.
        output = activate_by_keyboard(harness, "Current step tab");
    }
    let output = harness.run(true, vec![focus_request(&output, NOTE_EDITOR)]);
    assert_eq!(focused_label(&output), Some(NOTE_EDITOR));
    let _ = harness.run(true, vec![Event::Text("draft kept".to_owned())]);
    let output = harness.run(true, Vec::new());
    focused_id(&output)
}

fn reset_navigation(app: &mut CompanionApp) {
    let run = app.active_run_mut().expect("active run");
    run.record.navigation_history.clear();
    run.record
        .navigation_history
        .push(NavigationEntry::new(STARTED_AT, "observe"));
}

fn make_dir(path: &Path) {
    fs::create_dir_all(path).expect("create synthetic directory");
}

fn system_time_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

fn png_bytes() -> Vec<u8> {
    use image::ImageEncoder as _;

    let image = image::ImageBuffer::from_pixel(3, 2, image::Rgba([12, 34, 56, 255]));
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(image.as_raw(), 3, 2, image::ExtendedColorType::Rgba8)
        .expect("encode synthetic PNG");
    bytes
}

fn set_known_times(path: &Path, time: SystemTime) {
    let times = fs::FileTimes::new().set_accessed(time).set_modified(time);
    #[cfg(windows)]
    let times = {
        use std::os::windows::fs::FileTimesExt;
        times.set_created(time)
    };
    let file = fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open fixture to set times");
    file.set_times(times).expect("set fixture times");
}

/// SHA-256 over every relative path, size, timestamp, and byte of a tree, so
/// the test proves a source folder was not modified.
fn hash_tree(root: &Path) -> String {
    use sha2::{Digest, Sha256};

    fn update(hasher: &mut Sha256, base: &Path, path: &Path) {
        let relative = path
            .strip_prefix(base)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let metadata = fs::symlink_metadata(path).expect("fixture metadata");
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        if metadata.is_dir() {
            hasher.update(b"dir");
            let mut children: Vec<PathBuf> = fs::read_dir(path)
                .expect("fixture directory")
                .map(|entry| entry.expect("fixture entry").path())
                .collect();
            children.sort();
            for child in children {
                update(hasher, base, &child);
            }
            return;
        }
        hasher.update(b"file");
        hasher.update(metadata.len().to_le_bytes());
        if let Ok(modified) = metadata.modified() {
            hasher.update(system_time_ms(modified).to_le_bytes());
        }
        hasher.update(fs::read(path).expect("fixture file bytes"));
    }

    let mut hasher = Sha256::new();
    update(&mut hasher, root, root);
    let digest = hasher.finalize();
    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(&mut text, "{byte:02x}").expect("write digest hex");
    }
    text
}

#[derive(Debug, Clone, Copy)]
struct ThemeCase {
    name: &'static str,
    theme: Theme,
    snapshot: ThemeSnapshot,
    palette: workbench_theme::Palette,
}

fn theme_cases() -> [ThemeCase; 3] {
    let high_contrast_colors = SystemColors::new(
        workbench_theme::Rgb::new(0, 0, 0),
        workbench_theme::Rgb::new(255, 255, 255),
        workbench_theme::Rgb::new(255, 255, 255),
        workbench_theme::Rgb::new(20, 20, 20),
        workbench_theme::Rgb::new(255, 255, 255),
        workbench_theme::Rgb::new(255, 255, 0),
        workbench_theme::Rgb::new(0, 0, 0),
        workbench_theme::Rgb::new(230, 230, 230),
        workbench_theme::Rgb::new(0, 255, 255),
    );
    [
        ThemeCase {
            name: "light",
            theme: Theme::Light,
            snapshot: ThemeSnapshot::new(SystemTheme::Dark, false, SystemColors::default()),
            palette: workbench_theme::LIGHT_PALETTE,
        },
        ThemeCase {
            name: "dark",
            theme: Theme::Dark,
            snapshot: ThemeSnapshot::new(SystemTheme::Light, false, SystemColors::default()),
            palette: workbench_theme::DARK_PALETTE,
        },
        ThemeCase {
            name: "high-contrast",
            theme: Theme::Light,
            snapshot: ThemeSnapshot::new(SystemTheme::Dark, true, high_contrast_colors),
            palette: theme::palette_from_system(high_contrast_colors),
        },
    ]
}

fn apply_theme(app: &mut CompanionApp, case: ThemeCase, text_size: u16) {
    app.set_theme_source(TestThemeSource::from_snapshot(case.snapshot));
    app.set_theme_choice(case.theme).expect("persist theme");
    app.set_text_size_percent(text_size)
        .expect("persist text size");
}

/// Keyboard-only Pipeline run from probe selection through the dry run, at each
/// text size. The real run is reviewed and reached but never confirmed, and the
/// `Game_Launch` stays disabled and unreachable.
#[test]
#[allow(clippy::too_many_lines)]
fn pipeline_runs_gated_steps_from_the_keyboard_at_each_text_size() {
    for text_size in TEXT_SIZES {
        let fixture = Fixture::new("");
        let runner = Arc::new(TestProcessRunner::new());
        let mut app = fixture.app(Arc::clone(&runner));
        app.set_text_size_percent(text_size).expect("text size");
        let before = fixture.session_bytes();
        let mut harness = Harness::new(app, 1.0);
        let output = harness.warm();
        assert_input_names(&output);
        assert!(
            pipeline_view(&harness.app).is_none(),
            "the Pipeline starts only after a Probe is selected"
        );
        assert!(
            !has_label(&output, "Run ./dev check"),
            "no step action exists before the Probe is selected"
        );

        select_probe_and_acknowledge_by_keyboard(&mut harness);
        let output = harness.warm();
        assert_text(&output, "./dev check [not started]");
        assert_enabled_targets_are_24_points(&output, &format!("{text_size}% text"));

        runner.queue_check(TestCheck::passed());
        let output = activate_by_keyboard(&mut harness, "Run ./dev check");
        assert_text(&output, "./dev check [passed]");

        runner.queue_check(TestCheck::passed());
        let output = activate_by_keyboard(&mut harness, "Run ./dev test-probes");
        assert_text(&output, "./dev test-probes [passed]");

        runner.queue_check(
            TestCheck::passed()
                .with_line(OutputStream::Stdout, &result_line(&dry_run_result(false))),
        );
        let output = activate_by_keyboard(&mut harness, "Run dry-run probe-run");
        assert_text(&output, "Dry-run probe-run [passed]");

        let tasks = requested_tasks(&runner);
        assert_eq!(tasks.len(), 3, "check, test-probes, and dry run only");
        assert_eq!(tasks[0], DevTask::Check);
        assert_eq!(tasks[1], DevTask::TestProbes);
        assert!(
            matches!(&tasks[2], DevTask::ProbeRun { probe, .. } if probe == PROBE),
            "the dry run must name the one Probe: {:?}",
            tasks[2]
        );

        // Reviewing the real run shows its confirmation and starts nothing.
        let _ = activate_by_keyboard(&mut harness, "Review real probe-run");
        let output = harness.warm();
        assert_text(&output, "Confirm and run real probe-run");
        assert_eq!(
            requested_tasks(&runner).len(),
            3,
            "reviewing the real probe-run must not start it"
        );
        let output = tab_to(&mut harness, "Confirm and run real probe-run");
        assert_enabled(&output, "Confirm and run real probe-run");

        // No real run has passed, so the Game_Launch stays disabled, and Tab
        // must never reach it.
        assert_disabled(&output, "Start Game_Launch");
        let mut current = output;
        let budget = focusable_nodes(&current).len() + 8;
        for _ in 0..budget {
            current = harness.run(true, key_tap(Key::Tab));
            assert_ne!(
                focused_label(&current),
                Some("Start Game_Launch"),
                "a disabled Game_Launch must not be keyboard-reachable"
            );
        }

        assert!(
            runner.game_launch_requests().is_empty(),
            "no Game_Launch is started by the Pipeline"
        );
        assert!(
            runner.opened_folders().is_empty(),
            "no Explorer window is opened by the Pipeline"
        );
        assert!(!fixture.backup_dir.exists(), "no backup is created");
        assert_eq!(
            fixture.session_bytes(),
            before,
            "the Pipeline never writes the Session_Directory before the real run"
        );
    }
}

/// The `Build_Mismatch` gate is confirmed from the keyboard, and the real run
/// stays disabled until that confirmation.
#[test]
#[allow(clippy::too_many_lines)]
fn build_mismatch_gate_is_confirmed_from_the_keyboard_before_the_real_run() {
    for text_size in TEXT_SIZES {
        let fixture = Fixture::new("");
        let runner = Arc::new(TestProcessRunner::new());
        let mut app = fixture.app(Arc::clone(&runner));
        app.set_text_size_percent(text_size).expect("text size");
        let mut harness = Harness::new(app, 1.0);
        let _ = harness.warm();
        select_probe_and_acknowledge_by_keyboard(&mut harness);

        runner.queue_check(TestCheck::passed());
        let _ = activate_by_keyboard(&mut harness, "Run ./dev check");
        runner.queue_check(TestCheck::passed());
        let _ = activate_by_keyboard(&mut harness, "Run ./dev test-probes");
        runner.queue_check(
            TestCheck::failed(2)
                .with_line(OutputStream::Stdout, &result_line(&build_mismatch_result())),
        );
        let output = activate_by_keyboard(&mut harness, "Run dry-run probe-run");
        assert_text(&output, "Dry-run probe-run [failed]");
        assert_disabled(&output, "Review real probe-run");

        let _ = activate_by_keyboard(
            &mut harness,
            "Confirm Build_Mismatch and allow -AllowBuildMismatch",
        );
        let mismatch = pipeline_view(&harness.app)
            .expect("Pipeline view")
            .build_mismatch
            .expect("Build_Mismatch view");
        assert!(mismatch.confirmed, "Enter must record the confirmation");
        let output = harness.warm();
        assert_eq!(
            requested_tasks(&runner).len(),
            3,
            "confirming Build_Mismatch starts no process"
        );
        assert_disabled(&output, "Review real probe-run");

        // The dry run is rerun with -AllowBuildMismatch, and the real run waits
        // for that passed dry run.
        runner.queue_check(
            TestCheck::passed()
                .with_line(OutputStream::Stdout, &result_line(&dry_run_result(true))),
        );
        let output = activate_by_keyboard(&mut harness, "Run dry-run probe-run");
        assert_text(&output, "Dry-run probe-run [passed]");
        let tasks = requested_tasks(&runner);
        assert_eq!(
            tasks.len(),
            4,
            "the confirmed dry run is the fourth request"
        );
        assert!(
            matches!(
                &tasks[3],
                DevTask::ProbeRun {
                    probe,
                    allow_build_mismatch: true,
                    dry_run: true,
                } if probe == PROBE
            ),
            "the rerun must add -AllowBuildMismatch: {:?}",
            tasks[3]
        );
        let output = harness.warm();
        assert_enabled(&output, "Review real probe-run");
    }
}

/// Live records that arrive while the Workbench is unfocused, and a later record
/// while focused, neither request focus nor complete a step, and they never
/// start a Pipeline step.
#[test]
#[allow(clippy::too_many_lines)]
fn auto_registration_and_new_records_never_request_focus_or_complete_a_step() {
    for text_size in TEXT_SIZES {
        let fixture = Fixture::new("");
        let runner = Arc::new(TestProcessRunner::new());
        let mut app = fixture.app(Arc::clone(&runner));
        app.set_text_size_percent(text_size).expect("text size");
        let mut harness = Harness::new(app, 1.0);
        let focused_before = focus_note_editor_with_draft(&mut harness);
        let statuses_before = step_statuses(&harness.app);

        fixture.append(&format!(
            "{}{}",
            marker_line(1, 7),
            snapshot_line(2, 1, STARTED_AT)
        ));
        harness.app.poll_tail_now();
        let _ = harness.run(false, Vec::new());
        let output = harness.run(false, Vec::new());
        assert_focus_and_status_unchanged(
            &mut harness,
            &output,
            focused_before,
            &statuses_before,
            "unfocused live records",
        );
        assert_eq!(
            harness.app.record_source(1),
            Some(RecordSource::Live),
            "the new marker is Live"
        );
        let ledger = harness.app.registration_ledger();
        assert!(
            ledger.registrations().iter().any(|registration| {
                registration.reference.kind == "marker"
                    && registration.provenance == RegistrationProvenance::AutoRegistered
            }),
            "the unique live marker auto-registers"
        );
        assert!(
            ledger.registrations().iter().any(|registration| {
                registration.reference.selector == "snapshot"
                    && registration.provenance == RegistrationProvenance::AutoRegistered
            }),
            "the unique live snapshot auto-registers"
        );
        assert!(
            harness.app.pending_observations().is_empty(),
            "every unique live target is registered, not pending"
        );

        // A second marker has no free required slot and waits as pending.
        fixture.append(&marker_line(3, 8));
        harness.app.poll_tail_now();
        let output = harness.run(true, Vec::new());
        assert_focus_and_status_unchanged(
            &mut harness,
            &output,
            focused_before,
            &statuses_before,
            "focused later record",
        );
        let pending = harness.app.pending_observations();
        assert_eq!(pending.len(), 1, "the second marker waits as pending");
        assert!(!pending[0].backlog, "a live record is not Backlog");
        assert!(
            runner.check_requests().is_empty(),
            "new records never start a Pipeline step"
        );
        assert!(
            runner.game_launch_requests().is_empty(),
            "new records never start a Game_Launch"
        );
    }
}

/// Records read while attaching are Backlog. They wait as pending and never
/// take focus or complete a step.
#[test]
fn backlog_records_at_attach_never_request_focus_or_complete_a_step() {
    for text_size in TEXT_SIZES {
        let initial = format!("{}{}", marker_line(1, 7), snapshot_line(2, 1, STARTED_AT));
        let fixture = Fixture::new(&initial);
        let runner = Arc::new(TestProcessRunner::new());
        let mut app = fixture.app(Arc::clone(&runner));
        app.set_text_size_percent(text_size).expect("text size");
        let mut harness = Harness::new(app, 1.0);
        let focused_before = focus_note_editor_with_draft(&mut harness);
        let statuses_before = step_statuses(&harness.app);

        let output = harness.run(true, Vec::new());
        assert_focus_and_status_unchanged(
            &mut harness,
            &output,
            focused_before,
            &statuses_before,
            "attach catch-up",
        );
        let pending = harness.app.pending_observations();
        assert_eq!(
            pending.len(),
            2,
            "both catch-up observations wait as pending"
        );
        assert!(pending.iter().all(|observation| observation.backlog));
        assert!(
            harness.app.registration_ledger().registrations().is_empty(),
            "Backlog records are never registered"
        );
    }
}

/// F8 and F6 act only while the window is focused and no text is being typed.
/// Their equivalent buttons open the same confirmation from the keyboard, and
/// confirmation is the only step that writes a registration.
#[test]
#[allow(clippy::too_many_lines)]
fn app_local_actions_follow_window_and_text_focus_at_each_text_size() {
    for text_size in TEXT_SIZES {
        let initial = format!("{}{}", marker_line(1, 7), snapshot_line(2, 1, STARTED_AT));
        let fixture = Fixture::new(&initial);
        let runner = Arc::new(TestProcessRunner::new());
        let mut app = fixture.app(runner);
        app.set_text_size_percent(text_size).expect("text size");
        let before = fixture.session_bytes();
        let mut harness = Harness::new(app, 1.0);
        let output = harness.warm();
        assert_text(&output, FOCUS_SCOPE_NOTICE);
        assert_text(&output, ANNOTATIONS_ONLY_NOTICE);
        assert_text(&output, APP_LOCAL_REGISTRATION_NOTICE);
        let labels = annotation_button_labels(&harness.app);
        assert_eq!(labels.len(), 2, "one button per App_Local_Hotkey action");

        // An unfocused window ignores both keys.
        let _ = harness.run(false, key_tap(Key::F8));
        let _ = harness.run(false, key_tap(Key::F6));
        assert!(
            harness.app.annotation_dialog().is_none(),
            "an unfocused window must not act on App_Local_Hotkeys"
        );
        assert_eq!(fixture.session_bytes(), before);

        // Typing in the note editor keeps both keys inert.
        let _ = focus_note_editor_with_draft(&mut harness);
        let _ = harness.run(true, key_tap(Key::F8));
        let _ = harness.run(true, key_tap(Key::F6));
        assert!(
            harness.app.annotation_dialog().is_none(),
            "text entry must keep App_Local_Hotkeys inert"
        );

        // Focus moves to a button that accepts no text. Tab could land on
        // another text field, so the test requests the button's focus directly.
        let output = harness.run(true, Vec::new());
        let output = harness.run(true, vec![focus_request(&output, "Refresh sessions")]);
        assert_eq!(focused_label(&output), Some("Refresh sessions"));
        let _ = harness.run(true, key_tap(Key::F8));
        let Some(dialog) = harness.app.annotation_dialog() else {
            panic!(
                "F8 with a focused button did not open the confirmation; status={:?}; wants_keyboard={}; focused={:?}",
                harness.app.status_message(),
                harness.ctx.egui_wants_keyboard_input(),
                harness.ctx.memory(egui::Memory::focused)
            );
        };
        assert_eq!(dialog.action.selector, "marker");
        let _ = press(&mut harness, Key::Escape);
        assert!(harness.app.annotation_dialog().is_none());
        assert_eq!(fixture.session_bytes(), before);

        // The equivalent button opens the same confirmation from the keyboard.
        let _ = activate_by_keyboard(&mut harness, &labels[0]);
        let dialog = harness
            .app
            .annotation_dialog()
            .expect("the marker button opens the confirmation");
        assert_eq!(dialog.action.selector, "marker");
        let output = tab_to(&mut harness, "Confirm annotation");
        assert_focus_is_painted(&harness.ctx, &output, "Confirm annotation");
        let _ = press(&mut harness, Key::Enter);
        assert!(harness.app.annotation_dialog().is_none());
        let annotations = harness
            .app
            .active_run()
            .expect("active run")
            .record
            .step("observe")
            .expect("observe step")
            .annotations
            .clone();
        assert_eq!(annotations.len(), 1, "confirmation saves one annotation");
        assert_eq!(annotations[0].provenance, RegistrationProvenance::User);
        assert_eq!(
            fixture.session_bytes(),
            before,
            "confirmation writes the Run_Record only"
        );

        // The Probe_Snapshot button follows the same gate.
        let _ = activate_by_keyboard(&mut harness, &labels[1]);
        let dialog = harness
            .app
            .annotation_dialog()
            .expect("the snapshot button opens its confirmation");
        assert_eq!(dialog.action.selector, "snapshot");
        let _ = press(&mut harness, Key::Escape);
        let _ = harness.run(true, key_tap(Key::F6));
        assert_eq!(
            harness
                .app
                .annotation_dialog()
                .map(|dialog| dialog.action.selector),
            Some("snapshot".to_owned()),
            "F6 with a focused window opens the Probe_Snapshot confirmation"
        );
        assert_eq!(fixture.session_bytes(), before);
    }
}

/// The Pipeline is a visible, focusable target set with painted focus and
/// 24-point targets at every theme, scale, and text size. Status words are
/// text, not color.
#[test]
#[allow(clippy::too_many_lines)]
fn pipeline_targets_and_focus_stay_visible_across_themes_scales_and_text_sizes() {
    for case in theme_cases() {
        assert_eq!(
            workbench_theme::check_palette(&case.palette),
            Vec::new(),
            "{} palette must pass contrast",
            case.name
        );
        for scale in SCALES {
            for text_size in TEXT_SIZES {
                let context = format!("{} theme, {scale:.1} scale, {text_size}% text", case.name);
                let fixture = Fixture::new("");
                let runner = Arc::new(TestProcessRunner::new());
                let mut app = fixture.app(runner);
                apply_theme(&mut app, case, text_size);
                app.select_pipeline_probe(PROBE)
                    .expect("select Pipeline Probe");
                app.set_preflight_draft(PreflightDraft {
                    nms_closed: true,
                    test_save_identified: true,
                    only_test_slot: true,
                });
                app.acknowledge_pipeline_preflight_checked()
                    .expect("pre-flight acknowledgment");
                let mut harness = Harness::new(app, scale);
                let output = harness.warm();
                assert_input_names(&output);
                assert_ascii_accessible_text(&output);
                assert_enabled_targets_are_24_points(&output, &context);
                assert_text(&output, "./dev check [not started]");
                assert_disabled(&output, "Start Game_Launch");
                // Requirement 18.7: tabs replace the columns exactly below 720 points.
                let narrow = iss_companion::is_single_column(PHYSICAL_SIZE[0] / scale);
                assert_eq!(
                    has_label(&output, "Current step tab"),
                    narrow,
                    "{context}: the tab layout must follow the 720-point breakpoint"
                );
                for label in ["Select Pipeline Probe", "NMS is closed"] {
                    let output = tab_to(&mut harness, label);
                    assert_focus_is_painted(&harness.ctx, &output, label);
                }
                let output = tab_to(&mut harness, "Run ./dev check");
                assert_focus_is_painted(&harness.ctx, &output, "Run ./dev check");
                assert_enabled(&output, "Run ./dev check");
            }
        }
    }
}

/// Candidates that appear while a note editor has focus never take focus or
/// open a folder. The tray attachment is reachable and activated from the
/// keyboard at each scale and text size.
#[test]
#[allow(clippy::too_many_lines)]
fn screenshot_candidates_never_take_focus_and_attach_from_the_keyboard() {
    for scale in SCALES {
        for text_size in TEXT_SIZES {
            let fixture = Fixture::new(&snapshot_line(1, 1, SNAPSHOT_AT));
            let runner = Arc::new(TestProcessRunner::new());
            let mut app = fixture.app(Arc::clone(&runner));
            app.set_text_size_percent(text_size).expect("text size");
            reset_navigation(&mut app);
            let folder = fixture.steam_screenshots();
            make_dir(&folder);
            let source_path = folder.join("capture.png");
            let bytes = png_bytes();
            fs::write(&source_path, &bytes).expect("synthetic source screenshot");
            let capture_ms = SESSION_START_MS + 120_000;
            set_known_times(&source_path, UNIX_EPOCH + Duration::from_millis(capture_ms));
            let source_before = hash_tree(&fixture.source_root);

            let lister = TestScreenshotLister::new().with_listing(&folder, Vec::new());
            app.set_screenshot_lister(lister.clone());
            app.add_screenshot_source(&folder, ScreenshotSourceKind::Steam)
                .expect("configure synthetic Steam source");
            let mut harness = Harness::new(app, scale);
            let focused_before = focus_note_editor_with_draft(&mut harness);

            // Two stable listings make the file a candidate.
            let now = Instant::now();
            harness.app.poll_screenshot_watch_at(now, SESSION_START_MS);
            let length = u64::try_from(bytes.len()).expect("length");
            lister.set_listing(
                &folder,
                [CandidateMeta::new(
                    "capture.png",
                    capture_ms,
                    length,
                    capture_ms,
                )],
            );
            harness
                .app
                .poll_screenshot_watch_at(now + WATCH_INTERVAL, SESSION_START_MS + 1_000);
            harness
                .app
                .poll_screenshot_watch_at(now + WATCH_INTERVAL * 2, SESSION_START_MS + 2_000);

            let output = harness.run(false, Vec::new());
            assert_eq!(
                focused_id(&output),
                focused_before,
                "an unfocused candidate arrival must not move focus"
            );
            let output = harness.run(true, Vec::new());
            assert_eq!(
                focused_id(&output),
                focused_before,
                "a candidate arrival must not move focus"
            );
            assert_eq!(
                focused_label(&output),
                Some(NOTE_EDITOR),
                "focus stayed in the note editor"
            );
            assert_text(&output, "capture.png");
            assert_eq!(harness.app.screenshot_candidates().len(), 1);
            assert!(
                runner.opened_folders().is_empty(),
                "a candidate must not open Explorer"
            );
            assert_enabled_targets_are_24_points(&output, &format!("{text_size}% text"));

            let output = tab_to(&mut harness, "Attach screenshot candidate");
            assert_enabled(&output, "Attach screenshot candidate");
            assert_focus_is_painted(&harness.ctx, &output, "Attach screenshot candidate");
            let output = press(&mut harness, Key::Enter);
            assert_text(&output, "No new screenshot candidates");
            assert!(
                harness
                    .app
                    .screenshot_candidates()
                    .iter()
                    .all(|candidate| candidate.file_name() != "capture.png"),
                "the attached candidate leaves the tray"
            );

            let run = harness.app.active_run().expect("active run");
            let evidence = run
                .record
                .step("observe")
                .expect("observe step")
                .screenshots
                .first()
                .expect("copied screenshot evidence");
            assert_eq!(evidence.source, "capture.png");
            assert!(evidence.screenshot_source.is_some());
            let destination = fixture
                .output
                .join(SESSION_ID)
                .join(&evidence.relative_path);
            assert_eq!(
                fs::read(&destination).expect("copied evidence"),
                bytes,
                "keyboard attach copies the original bytes"
            );
            assert_eq!(
                hash_tree(&fixture.source_root),
                source_before,
                "watching and attaching never modify the source folder"
            );
            assert!(
                runner.opened_folders().is_empty(),
                "attach must not open Explorer"
            );
        }
    }
}
