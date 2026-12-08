//! Headless egui integration coverage for task 10.7.
//!
//! Every frame uses the real `CompanionApp`/`eframe::App::ui` path with an
//! in-memory `egui::Context`. AccessKit supplies accessible-name, role, bounds,
//! and focus assertions; synthetic egui key/scroll events supply input. No
//! window, OS hotkey, input hook, OS input synthesis, or screen capture is used.
//! Session files, checklists, `Run_Records`, and screenshots live in tempdirs.

#![allow(clippy::too_many_lines)]

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use eframe::App as _;
use eframe::egui::{self, Context, Event, Key, Modifiers, Pos2, Rect, Vec2};
use iss_companion::app::{CompanionApp, CompanionConfig};
use iss_companion::platform::{AppLocalKeys, ClipboardImageError, ClipboardImages, RgbaImage};
use iss_logic::companion_run::CrossCheckOutcome;
use iss_logic::session_log::{MarkerData, Record, RecordBody};
use serde_json::{Map, json};

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";
const PHYSICAL_SIZE: [f32; 2] = [1280.0, 720.0];
const SCALES: [f32; 3] = [1.0, 1.5, 2.0];

const DEFINITION_TOML: &str = r#"
schema = 1
name = "headless_probe"
version = 1
title = "Headless GUI synthetic checklist"
probes = ["headless_probe"]
source = "docs/testing/probe-sessions.md#headless-gui"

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
id = "preflight"
order = 10
phase = "preflight"
title = "Headless preflight"
instruction = "Read the complete synthetic preflight instruction."
next_action = "Continue to the observation step."
expected = ["A synthetic verified backup"]
source = "docs/testing/probe-sessions.md#headless-preflight"

[[steps.fields]]
id = "session.game-build"
label = "Game_Build"
type = "string"
required = true
source = "metadata"
metadata_pointer = "/game_build"
help = "Session_Metadata source value."

[[steps]]
id = "observe"
order = 20
phase = "procedure"
title = "Observe and annotate"
instruction = "Press F8 and F6 in game, then Alt+Tab to annotate. The Companion only reads the synthetic Session_Log."
next_action = "Annotate the marker and snapshot, enter the user-observed values, and complete explicitly."
expected = ["One game-produced Marker", "One synthetic Probe_Snapshot"]
required_markers = 1
allow_not_covered = true
source = "docs/testing/probe-sessions.md#headless-observe"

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
id = "observation.note"
label = "Observed layout note"
type = "text"
required = false
source = "user"
help = "User-observed free-form note."

[[steps.fields]]
id = "exosuit.capacity"
label = "Probe capacity"
type = "integer"
required = false
source = "log"
selector = "snapshot"
value_pointer = "/data/capacity"
help = "Session_Log-derived value."

[[steps.screenshots]]
id = "grid-shot"
prompt = "Capture the synthetic grid through an explicit user clipboard paste."
association = "snapshot"
required = false

[[steps.cross_checks]]
id = "capacity"
ui_prompt = "Read the exosuit capacity from the game UI."
probe_prompt = "Inspect the F6 snapshot capacity."
selector = "snapshot"
value_pointer = "/data/capacity"
required_reference = true
outcomes = ["match", "mismatch", "unresolved", "not-observed"]

[[steps]]
id = "persistence-save"
order = 900
phase = "persistence-save"
title = "Final save"
instruction = "Save the dedicated synthetic test state."
next_action = "Reload the dedicated synthetic test state."
source = "docs/testing/probe-sessions.md#headless-persistence"

[[steps]]
id = "persistence-reload"
order = 910
phase = "persistence-reload"
title = "Final reload"
instruction = "Reload the dedicated synthetic test state."
next_action = "Dump the synthetic Session_Log."
source = "docs/testing/probe-sessions.md#headless-persistence"

[[steps]]
id = "persistence-dump"
order = 920
phase = "persistence-dump"
title = "Final dump"
instruction = "Dump the synthetic Session_Log."
next_action = "Compare the final state."
source = "docs/testing/probe-sessions.md#headless-persistence"

[[steps]]
id = "persistence-compare"
order = 930
phase = "persistence-compare"
title = "Final compare"
instruction = "Compare the reloaded synthetic state."
next_action = "Complete the run explicitly."
source = "docs/testing/probe-sessions.md#headless-persistence"
"#;

struct Fixture {
    _temp: tempfile::TempDir,
    output: PathBuf,
    checklists: PathBuf,
    repo_root: PathBuf,
    log_path: PathBuf,
    metadata_path: PathBuf,
}

impl Fixture {
    fn new(padding_markers: usize) -> Self {
        let temp = tempfile::tempdir().expect("temp fixture root");
        let output = temp.path().join("probes").join("output");
        let session_dir = output.join(SESSION_ID);
        let checklists = temp.path().join("checklists");
        let repo_root = temp.path().join("repo");
        fs::create_dir_all(&session_dir).expect("session directory");
        fs::create_dir_all(&checklists).expect("checklist directory");
        fs::create_dir_all(&repo_root).expect("repo directory");
        fs::write(checklists.join("headless_probe.toml"), DEFINITION_TOML)
            .expect("synthetic checklist");

        let metadata_path = session_dir.join("session.json");
        let log_path = session_dir.join("session.jsonl");
        let metadata = json!({
            "schema": 1,
            "session_id": SESSION_ID,
            "started_at": STARTED_AT,
            "game_build": "187408",
            "nmspy": "187080.0",
            "pymhf": "0.2.5",
            "build_mismatch": false,
            "probes": ["headless_probe"],
            "backup_dir": temp.path().join("backup-must-never-be-created"),
        });
        fs::write(&metadata_path, metadata.to_string()).expect("session metadata");

        let mut log = String::new();
        log.push_str(&record_line(0, "session", header_body()));
        log.push_str(&marker_line(1, 7));
        log.push_str(&snapshot_line(2, 1, 48));
        for index in 0..padding_markers {
            let seq = u64::try_from(index).expect("small fixture") + 3;
            log.push_str(&marker_line(seq, 100 + seq));
        }
        fs::write(&log_path, log).expect("session log");

        Self {
            _temp: temp,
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
        app.set_monitor_work_areas(Vec::new());
        app.set_checklist_choice("headless_probe");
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

fn snapshot_line(seq: u64, snapshot: u64, capacity: u64) -> String {
    record_line(
        seq,
        "headless_probe",
        RecordBody::Observation {
            data: Map::from_iter([
                ("record".to_owned(), json!("snapshot-complete")),
                ("snapshot".to_owned(), json!(snapshot)),
                ("capacity".to_owned(), json!(capacity)),
            ]),
            layout_unverified: Some(false),
            thread: None,
            on_game_thread: None,
            marker: None,
        },
    )
}

fn key_event(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::default(),
    }
}

fn shift_tab_event() -> Event {
    Event::Key {
        key: Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::SHIFT,
    }
}

fn key_release(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers,
    }
}

fn key_tap(key: Key) -> Vec<Event> {
    vec![key_event(key), key_release(key, Modifiers::default())]
}

fn shift_tab_tap() -> Vec<Event> {
    vec![shift_tab_event(), key_release(Key::Tab, Modifiers::SHIFT)]
}

struct Harness {
    app: CompanionApp,
    ctx: Context,
    frame: eframe::Frame,
    wrap_mode: Option<egui::TextWrapMode>,
    input_focused: bool,
    keyboard_input_before_app: bool,
    events_before_app: Vec<Event>,
}

impl Harness {
    fn new(app: CompanionApp) -> Self {
        let ctx = Context::default();
        ctx.enable_accesskit();
        Self {
            app,
            ctx,
            frame: eframe::Frame::_new_kittest(),
            wrap_mode: None,
            input_focused: false,
            keyboard_input_before_app: false,
            events_before_app: Vec::new(),
        }
    }

    fn run(&mut self, scale: f32, focused: bool, events: Vec<Event>) -> egui::FullOutput {
        self.ctx.set_pixels_per_point(scale);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(PHYSICAL_SIZE[0] / scale, PHYSICAL_SIZE[1] / scale),
            )),
            focused,
            events,
            ..egui::RawInput::default()
        };
        let app = &mut self.app;
        let frame = &mut self.frame;
        let mut wrap_mode: Option<egui::TextWrapMode> = None;
        let mut input_focused = false;
        let mut keyboard_input_before_app = false;
        let mut events_before_app = Vec::new();
        let mut output = self.ctx.run_ui(input, |ui| {
            input_focused = ui.input(|input| input.focused);
            keyboard_input_before_app = ui.ctx().egui_wants_keyboard_input();
            events_before_app = ui.input(|input| input.events.clone());
            app.ui(ui, frame);
            wrap_mode = ui.style().wrap_mode;
        });
        self.wrap_mode = wrap_mode;
        self.input_focused = input_focused;
        self.keyboard_input_before_app = keyboard_input_before_app;
        self.events_before_app = events_before_app;
        output.textures_delta.clear();
        output
    }

    fn warm(&mut self, scale: f32) -> egui::FullOutput {
        // Scale changes apply at the start of a pass. Two passes make the
        // logical screen rectangle and pixels_per_point assertions explicit.
        let _ = self.run(scale, true, Vec::new());
        self.run(scale, true, Vec::new())
    }
}

fn accesskit_update(output: &egui::FullOutput) -> &egui::accesskit::TreeUpdate {
    output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("AccessKit enabled for every headless frame")
}

fn accesskit_nodes(
    output: &egui::FullOutput,
) -> &[(egui::accesskit::NodeId, egui::accesskit::Node)] {
    &accesskit_update(output).nodes
}

fn node_label(node: &egui::accesskit::Node) -> Option<&str> {
    node.label()
}

/// Text labels in egui 0.38 expose their text through `value()`; widget
/// accessible names use `label()`. Both are needed for non-color status and
/// log-row assertions.
fn node_text(node: &egui::accesskit::Node) -> Option<&str> {
    node.label().or_else(|| node.value())
}

fn focused_id(output: &egui::FullOutput) -> egui::accesskit::NodeId {
    accesskit_update(output).focus
}

fn focused_node(output: &egui::FullOutput) -> Option<&egui::accesskit::Node> {
    let update = accesskit_update(output);
    update
        .nodes
        .iter()
        .find(|(id, _)| *id == update.focus)
        .map(|(_, node)| node)
}

fn focused_label(output: &egui::FullOutput) -> Option<&str> {
    focused_node(output).and_then(node_label)
}

fn find_node_id(output: &egui::FullOutput, label: &str) -> egui::accesskit::NodeId {
    accesskit_nodes(output)
        .iter()
        .find(|(_, node)| node_label(node) == Some(label))
        .map_or_else(
            || {
                let labels = all_labels(output);
                panic!("missing AccessKit node `{label}`; labels: {labels:?}")
            },
            |(id, _)| *id,
        )
}

fn all_labels(output: &egui::FullOutput) -> Vec<String> {
    accesskit_nodes(output)
        .iter()
        .filter_map(|(_, node)| node_label(node).map(str::to_owned))
        .collect()
}

fn joined_labels(output: &egui::FullOutput) -> String {
    accesskit_nodes(output)
        .iter()
        .filter_map(|(_, node)| node_text(node))
        .collect::<Vec<_>>()
        .join("\n")
}

fn focus_request(output: &egui::FullOutput, label: &str) -> Event {
    Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Focus,
        target_node: find_node_id(output, label),
        target_tree: egui::accesskit::TreeId::ROOT,
        data: None,
    })
}

fn find_node_id_starting_with(output: &egui::FullOutput, prefix: &str) -> egui::accesskit::NodeId {
    accesskit_nodes(output)
        .iter()
        .find(|(_, node)| node_text(node).is_some_and(|text| text.starts_with(prefix)))
        .map_or_else(
            || panic!("missing AccessKit node starting with `{prefix}`"),
            |(id, _)| *id,
        )
}

fn scroll_into_view_request(output: &egui::FullOutput, label_prefix: &str) -> Event {
    Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::ScrollIntoView,
        target_node: find_node_id_starting_with(output, label_prefix),
        target_tree: egui::accesskit::TreeId::ROOT,
        data: None,
    })
}

/// Enabled AccessKit input nodes are the real tab-reachable control set.
fn focusable_nodes(output: &egui::FullOutput) -> Vec<(egui::accesskit::NodeId, String)> {
    accesskit_nodes(output)
        .iter()
        .filter(|(_, node)| {
            egui::accessibility::is_input(node.role())
                && !node.is_disabled()
                && node.supports_action(egui::accesskit::Action::Focus)
        })
        .map(|(id, node)| {
            (
                *id,
                node_label(node)
                    .unwrap_or_else(|| panic!("focusable {:?} has no accessible name", node.role()))
                    .to_owned(),
            )
        })
        .collect()
}

fn assert_all_input_nodes_have_names(output: &egui::FullOutput) {
    for (_, node) in accesskit_nodes(output) {
        if egui::accessibility::is_input(node.role()) {
            let name = node_label(node).unwrap_or("").trim();
            assert!(
                !name.is_empty(),
                "interactive AccessKit role {:?} has no accessible name",
                node.role()
            );
        }
    }
}

fn assert_label_present(output: &egui::FullOutput, expected: &str) {
    assert!(
        all_labels(output).iter().any(|label| label == expected),
        "missing accessible name `{expected}`"
    );
}

fn assert_text_present(output: &egui::FullOutput, expected: &str) {
    let labels = joined_labels(output);
    assert!(
        labels.contains(expected),
        "missing visible text `{expected}` in accessibility tree"
    );
}

fn annotation_action_labels(app: &CompanionApp) -> Vec<String> {
    let run = app.active_run().expect("active run");
    let step_title = run
        .definition
        .steps
        .iter()
        .find(|step| step.id == run.current_step)
        .map(|step| step.title.as_str())
        .expect("current step title");
    let keys = AppLocalKeys::from_definition(&run.definition);
    ["marker", "snapshot"]
        .into_iter()
        .map(|id| {
            let action = keys.bindings().action(id).expect("annotation action");
            format!("{}, step {step_title}", action.accessible_name())
        })
        .collect()
}

fn required_control_labels(app: &CompanionApp) -> Vec<String> {
    let mut labels = vec![
        "Session".to_owned(),
        "Refresh sessions".to_owned(),
        "Open folder...".to_owned(),
        "Review existing Run_Records".to_owned(),
        "Compatible checklist".to_owned(),
        "Open / resume checklist run".to_owned(),
        "Previous step".to_owned(),
        "Next step".to_owned(),
        "Revisit step 1: Headless preflight".to_owned(),
        "Revisit step 2: Observe and annotate".to_owned(),
        "Revisit step 3: Final save".to_owned(),
        "Revisit step 4: Final reload".to_owned(),
        "Revisit step 5: Final dump".to_owned(),
        "Revisit step 6: Final compare".to_owned(),
        "Pause live log".to_owned(),
        "Copy probe-check command".to_owned(),
        "Screenshot step".to_owned(),
        "Screenshot prompt".to_owned(),
        "Screenshot observation reference".to_owned(),
        "Screenshot caption".to_owned(),
        "Paste screenshot from clipboard".to_owned(),
        "Choose screenshot image file".to_owned(),
        "Per-step notes".to_owned(),
        "Visible exosuit columns (required) field".to_owned(),
        "Visible exosuit columns unit".to_owned(),
        "Observed layout note field".to_owned(),
        "Not-covered reason".to_owned(),
        "Cross_Check capacity game UI value".to_owned(),
        "Cross_Check capacity discrepancy note".to_owned(),
        "Cross_Check capacity outcome match: not selected".to_owned(),
        "Cross_Check capacity outcome mismatch: not selected".to_owned(),
        "Cross_Check capacity outcome unresolved: not selected".to_owned(),
        "Cross_Check capacity outcome not-observed: not selected".to_owned(),
        "Refresh probe value".to_owned(),
        "Save Cross_Check".to_owned(),
        "Anomaly timestamp".to_owned(),
        "Anomaly checklist step".to_owned(),
        "Anomaly description".to_owned(),
        "Anomaly effect on evidence coverage".to_owned(),
        "Anomaly observation reference".to_owned(),
        "Anomaly resolved".to_owned(),
        "Save anomaly".to_owned(),
        "Revision history".to_owned(),
        "Step complete-with-gaps reason".to_owned(),
        "Complete step with gaps".to_owned(),
        "Mark step not covered".to_owned(),
        "Run completed-with-gaps reason".to_owned(),
    ];
    labels.extend(annotation_action_labels(app));
    labels
}

fn assert_focus_reachable(
    harness: &mut Harness,
    scale: f32,
    required_labels: &[String],
) -> egui::FullOutput {
    let baseline = harness.warm(scale);
    assert_all_input_nodes_have_names(&baseline);
    let expected = focusable_nodes(&baseline);
    assert!(
        expected.len() >= 40,
        "the real headless UI should expose a substantial focusable control set"
    );

    let mut required_ids = Vec::new();
    for label in required_labels {
        let id = find_node_id(&baseline, label);
        let (_, node) = accesskit_nodes(&baseline)
            .iter()
            .find(|(node_id, _)| *node_id == id)
            .expect("required node remains in tree");
        assert!(
            egui::accessibility::is_input(node.role())
                && !node.is_disabled()
                && node.supports_action(egui::accesskit::Action::Focus),
            "required control `{label}` is not keyboard-focusable"
        );
        required_ids.push((id, label.clone()));
    }

    let mut current = harness.run(scale, true, key_tap(Key::Tab));
    let mut forward = BTreeSet::new();
    forward.insert(focused_id(&current));
    for _ in 1..expected.len() + 6 {
        current = harness.run(scale, true, key_tap(Key::Tab));
        forward.insert(focused_id(&current));
    }
    for (id, label) in &expected {
        assert!(forward.contains(id), "Tab did not reach `{label}` ({id:?})");
    }
    for (id, label) in &required_ids {
        assert!(
            forward.contains(id),
            "Tab did not reach required action `{label}`"
        );
    }

    let expected_backward = focusable_nodes(&current);
    let mut backward = BTreeSet::new();
    for _ in 0..expected_backward.len() + 6 {
        current = harness.run(scale, true, shift_tab_tap());
        backward.insert(focused_id(&current));
    }
    for (id, label) in &expected_backward {
        assert!(
            backward.contains(id),
            "Shift+Tab did not reach `{label}` ({id:?})"
        );
    }
    for (id, label) in &required_ids {
        assert!(
            backward.contains(id),
            "Shift+Tab did not reach required action `{label}`"
        );
    }
    current
}

fn assert_action_focusable_and_reachable(harness: &mut Harness, scale: f32, label: &str) {
    let output = harness.warm(scale);
    let id = find_node_id(&output, label);
    let node = accesskit_nodes(&output)
        .iter()
        .find(|(node_id, _)| *node_id == id)
        .map(|(_, node)| node)
        .expect("action node");
    assert!(
        !node.is_disabled() && node.supports_action(egui::accesskit::Action::Focus),
        "`{label}` should be enabled and keyboard-focusable"
    );
    let expected = focusable_nodes(&output).len();
    let mut current = harness.run(scale, true, key_tap(Key::Tab));
    let mut reached = focused_id(&current) == id;
    if !reached {
        for _ in 1..expected + 6 {
            current = harness.run(scale, true, key_tap(Key::Tab));
            if focused_id(&current) == id {
                reached = true;
                break;
            }
        }
    }
    assert!(reached, "Tab did not reach `{label}`");
}

fn fill_required_evidence(app: &mut CompanionApp) {
    app.navigate_to_step("preflight").expect("preflight");
    let _ = app.field_editor_views("preflight");
    app.save_field("preflight", "session.game-build")
        .expect("metadata field");

    app.navigate_to_step("observe").expect("observe");
    app.begin_annotation_action("marker");
    app.set_annotation_dialog_label("Required synthetic Marker".to_owned());
    app.confirm_annotation_dialog().expect("marker annotation");
    app.begin_annotation_action("snapshot");
    app.set_annotation_dialog_label("Required synthetic Probe_Snapshot".to_owned());
    app.confirm_annotation_dialog()
        .expect("snapshot annotation");

    app.set_field_editor_text("observe", "exosuit.columns", "4".to_owned());
    app.set_field_editor_unit("observe", "exosuit.columns", "slots".to_owned());
    app.save_field("observe", "exosuit.columns")
        .expect("user field");
    let _ = app.cross_check_editor_views("observe");
    app.set_cross_check_ui_text("observe", "capacity", "48".to_owned());
    app.set_cross_check_outcome("observe", "capacity", CrossCheckOutcome::Match);
    app.save_cross_check("observe", "capacity")
        .expect("Cross_Check");

    let view = app.step_completion_view().expect("step completion");
    assert!(
        view.can_complete,
        "required evidence should make step ready; gaps={:?}",
        view.gap_summary
    );
    assert!(!view.can_complete_with_gaps);
}

fn make_run_completion_ready(app: &mut CompanionApp) {
    fill_required_evidence(app);
    app.complete_step_completed("preflight")
        .expect("preflight complete");
    app.complete_step_completed("observe")
        .expect("observe complete");
    for step in [
        "persistence-save",
        "persistence-reload",
        "persistence-dump",
        "persistence-compare",
    ] {
        app.complete_step_completed(step)
            .unwrap_or_else(|error| panic!("complete {step}: {error}"));
    }
    app.set_run_completion_reason_text("headless fixture records session gaps".to_owned());
    app.navigate_to_step("observe").expect("observe");
    let view = app.run_completion_view().expect("run completion");
    assert!(view.offer.allows_completed_with_gaps());
}

struct FakeClipboard {
    image: RgbaImage,
}

impl ClipboardImages for FakeClipboard {
    fn paste_image(&self) -> Result<RgbaImage, ClipboardImageError> {
        Ok(self.image.clone())
    }
}

#[test]
fn accesskit_names_non_color_statuses_and_no_hover_content_are_exposed() {
    let fixture = Fixture::new(0);
    let mut app = fixture.app();
    app.set_notes_editor_text("observe", "unsaved headless note".to_owned());
    app.set_field_editor_text("observe", "exosuit.columns", "not-a-number".to_owned());
    app.set_cross_check_outcome("observe", "capacity", CrossCheckOutcome::Mismatch);
    app.set_log_paused(true);
    let mut harness = Harness::new(app);
    let output = harness.warm(1.0);

    assert_all_input_nodes_have_names(&output);
    for label in [
        "Session",
        "Compatible checklist",
        "Per-step notes",
        "Visible exosuit columns (required) field",
        "Paste screenshot from clipboard",
        "Choose screenshot image file",
        "Save notes",
        "Save not-covered reason",
        "Save anomaly",
        "Mark step complete",
        "Complete step with gaps",
        "Complete run",
        "Complete run with gaps",
    ] {
        assert_label_present(&output, label);
    }
    for text in [
        "Annotations only; no input is sent to NMS.",
        "App-local: active only while the Companion window is focused.",
        "Latest game-produced Marker",
        "Latest Probe_Snapshot",
        "Instruction",
        "Next action",
        "Run status:",
        "UNSAVED",
        "required",
        "Validation:",
        "not-started",
        "paused",
        "mismatch",
    ] {
        assert_text_present(&output, text);
    }

    for status in harness.app.status_texts() {
        assert!(status.is_color_independent(), "{status:?} relies on color");
        assert_ne!(status.display_text().trim(), "");
        assert!(
            !status.text.trim().is_empty() || !status.symbol.trim().is_empty(),
            "status must keep a text label or accessible symbol"
        );
    }
    let save_status = harness.app.save_status_text().expect("save status");
    assert!(save_status.contains("UNSAVED"));
    assert!(harness.app.validate_accessibility().is_ok());
}

#[test]
fn tab_and_shift_tab_reach_every_real_focusable_control() {
    let fixture = Fixture::new(0);
    let mut harness = Harness::new(fixture.app());
    let required = required_control_labels(&harness.app);
    let _ = assert_focus_reachable(&mut harness, 1.0, &required);
}

#[test]
fn required_actions_remain_reachable_at_100_150_and_200_percent() {
    for scale in SCALES {
        let fixture = Fixture::new(0);
        let mut harness = Harness::new(fixture.app());
        let output = harness.warm(scale);
        assert!(
            (harness.ctx.pixels_per_point() - scale).abs() < 0.001,
            "headless native scale should be {scale}, got {}",
            harness.ctx.pixels_per_point()
        );
        assert_eq!(
            harness.wrap_mode,
            Some(egui::TextWrapMode::Wrap),
            "the real UI must enable wrapping at {scale}"
        );
        assert!(
            accesskit_nodes(&output)
                .iter()
                .filter(|(_, node)| node.role() == egui::accesskit::Role::ScrollBar)
                .count()
                >= 3,
            "wrapped/scrollable layout regions must expose scroll bars at {scale}"
        );
        let required = required_control_labels(&harness.app);
        let _ = assert_focus_reachable(&mut harness, scale, &required);

        let ready_fixture = Fixture::new(0);
        let mut ready = Harness::new(ready_fixture.app());
        fill_required_evidence(&mut ready.app);
        assert_action_focusable_and_reachable(&mut ready, scale, "Mark step complete");

        let run_fixture = Fixture::new(0);
        let mut run_ready = Harness::new(run_fixture.app());
        make_run_completion_ready(&mut run_ready.app);
        assert_action_focusable_and_reachable(&mut run_ready, scale, "Complete run with gaps");
    }
}

fn has_focus_stroke(shape: &egui::Shape, color: egui::Color32, width: f32) -> bool {
    match shape {
        egui::Shape::Rect(rect) => rect.stroke.width >= width && rect.stroke.color == color,
        egui::Shape::Vec(shapes) => shapes
            .iter()
            .any(|shape| has_focus_stroke(shape, color, width)),
        _ => false,
    }
}

#[test]
fn focused_widget_paints_the_persistent_high_contrast_focus_indicator() {
    let fixture = Fixture::new(0);
    let mut harness = Harness::new(fixture.app());
    let mut output = harness.warm(1.0);
    let mut focused_refresh = false;
    for _ in 0..12 {
        output = harness.run(1.0, true, key_tap(Key::Tab));
        if focused_label(&output) == Some("Refresh sessions") {
            focused_refresh = true;
            break;
        }
    }
    assert!(focused_refresh, "Tab should focus Refresh sessions");

    let expected_color = iss_companion::ui::accessibility::focus_color(&harness.ctx);
    let (expected_width, contrast) = iss_companion::focus_indicator();
    assert_eq!(expected_width, 3.0);
    assert!(contrast >= 4.5);
    let style = harness.ctx.global_style();
    assert!(style.visuals.widgets.active.bg_stroke.width >= expected_width);
    assert_eq!(style.visuals.widgets.active.bg_stroke.color, expected_color);

    assert!(
        output.shapes.iter().any(|clipped| has_focus_stroke(
            &clipped.shape,
            expected_color,
            expected_width
        )),
        "the focused frame must paint the explicit focus outline"
    );
}

#[test]
fn hotkeys_require_focus_refresh_and_confirmation_without_session_writes() {
    let fixture = Fixture::new(0);
    let mut harness = Harness::new(fixture.app());
    let _ = harness.warm(1.0);
    let initial = fixture.session_bytes();

    // A key delivered while the Companion window is unfocused is not handled.
    let _ = harness.run(1.0, false, key_tap(Key::F8));
    assert!(harness.app.annotation_dialog().is_none());
    assert_eq!(fixture.session_bytes(), initial);

    // Focused F8 performs the real refresh, resolves the current Marker, and
    // opens a confirmation dialog; it does not write an annotation yet.
    let _ = harness.run(1.0, true, Vec::new());
    let _ = harness.run(1.0, true, key_tap(Key::F8));
    let dialog = harness.app.annotation_dialog().unwrap_or_else(|| {
        let direct = harness
            .app
            .handle_annotation_key_event(&key_event(Key::F8), true, false);
        panic!(
            "focused F8 did not open a dialog; direct={direct}; after_direct={:?}; status={:?}; egui_focus={:?}; keyboard={}; input_focused={}; keyboard_before={}; events={:?}",
            harness.app.annotation_dialog(),
            harness.app.status_message(),
            harness.ctx.memory(egui::Memory::focused),
            harness.ctx.egui_wants_keyboard_input(),
            harness.input_focused,
            harness.keyboard_input_before_app,
            harness.events_before_app
        )
    });
    assert_eq!(dialog.action.selector, "marker");
    assert!(dialog.proposal.is_some());
    assert_eq!(
        harness
            .app
            .active_run()
            .expect("run")
            .record
            .step("observe")
            .map_or(0, |step| step.annotations.len()),
        0,
        "a hotkey must not save before confirmation"
    );
    assert_eq!(fixture.session_bytes(), initial);

    // A second key while the modal is open is ignored in the real app loop,
    // and the direct gate call covers the same state without text focus.
    let before_modal = harness.app.annotation_dialog();
    let _ = harness.run(1.0, true, key_tap(Key::F8));
    assert_eq!(harness.app.annotation_dialog(), before_modal);
    assert!(
        !harness
            .app
            .handle_annotation_key_event(&key_event(Key::F8), true, false)
    );
    assert_eq!(harness.app.annotation_dialog(), before_modal);

    // Modal keyboard traversal stays within the dialog controls.
    let modal = harness.run(1.0, true, Vec::new());
    assert!(
        accesskit_nodes(&modal)
            .iter()
            .any(|(_, node)| node.role() == egui::accesskit::Role::Dialog
                && node_label(node) == Some("Confirm annotation"))
    );
    let mut modal_labels = BTreeSet::new();
    let mut escaped_modal = Vec::new();
    let mut modal_sequence = Vec::new();
    let mut frame;
    for index in 0..12 {
        frame = harness.run(1.0, true, key_tap(Key::Tab));
        let label = focused_label(&frame).unwrap_or("<no AccessKit focus>");
        modal_sequence.push((index, label.to_owned()));
        modal_labels.insert(label.to_owned());
        if !(label == "Annotation label"
            || label == "Confirm annotation"
            || label == "Leave association unresolved"
            || label == "Cancel"
            || label == "<no AccessKit focus>"
            || label.starts_with("Annotation candidate "))
        {
            escaped_modal.push((index, label.to_owned()));
        }
    }
    assert!(
        escaped_modal.is_empty(),
        "modal focus escaped: {escaped_modal:?}; sequence={modal_sequence:?}"
    );
    assert!(modal_labels.contains("Annotation label"));
    assert!(modal_labels.contains("Confirm annotation"));
    // egui's modal scope/backdrop has one focus stop without an AccessKit
    // input node. It is still inside the modal: it follows Cancel and the next
    // Tab returns to the annotation label, never to a background control.
    for pair in modal_sequence.windows(2) {
        if pair[0].1 == "<no AccessKit focus>" {
            assert_eq!(pair[1].1, "Annotation label");
        }
    }

    // Escape dismisses the modal and returns to the normal focus scope.
    let _ = harness.run(1.0, true, key_tap(Key::Escape));
    assert!(harness.app.annotation_dialog().is_none());
    let mut focus_returned = false;
    for _ in 0..4 {
        frame = harness.run(1.0, true, key_tap(Key::Tab));
        if focused_label(&frame).is_some() {
            focus_returned = true;
            break;
        }
    }
    assert!(focus_returned, "Tab must escape the dismissed modal");

    // Text-entry state suppresses the app-local annotation key in the real
    // eframe app loop.
    let notes_frame = harness.run(1.0, true, Vec::new());
    let focus_notes = focus_request(&notes_frame, "Per-step notes");
    let notes_frame = harness.run(1.0, true, vec![focus_notes]);
    assert_eq!(focused_label(&notes_frame), Some("Per-step notes"));
    let _ = harness.run(
        1.0,
        true,
        vec![Event::Text("typed while F8 must be inert".to_owned())],
    );
    let _ = harness.run(1.0, true, key_tap(Key::F8));
    assert!(harness.app.annotation_dialog().is_none());
    assert!(
        harness
            .app
            .notes_editor_text("observe")
            .contains("typed while F8 must be inert")
    );

    // The synchronous refresh sees a newly appended game-produced Marker.
    // The direct event method deterministically captures the previously
    // displayed target; the frame path above exercises the same handler.
    let refreshed_fixture = Fixture::new(0);
    let mut refreshed = CompanionApp::new(
        CompanionConfig::new(
            &refreshed_fixture.output,
            &refreshed_fixture.checklists,
            &refreshed_fixture.repo_root,
        )
        .with_initial_session(Some(SESSION_ID.to_owned())),
    );
    refreshed.set_monitor_work_areas(Vec::new());
    refreshed.set_checklist_choice("headless_probe");
    refreshed
        .try_open_selected_run()
        .expect("open refresh fixture");
    refreshed.navigate_to_step("observe").expect("observe");
    refreshed_fixture.append(&marker_line(3, 8));
    let before_refresh = refreshed_fixture.session_bytes();
    assert!(
        refreshed.handle_annotation_key_event(&key_event(Key::F8), true, false),
        "focused F8 should be consumed"
    );
    let dialog = refreshed.annotation_dialog().expect("refreshed dialog");
    assert!(
        dialog.previous.is_some(),
        "the pre-refresh target must be shown when it changed"
    );
    let proposal = dialog.proposal.clone().expect("refreshed proposal");
    assert!(
        proposal.reference_text().contains("Marker #8"),
        "refresh must resolve the newly appended Marker, got {}",
        proposal.reference_text()
    );
    assert!(
        dialog
            .message
            .as_deref()
            .is_some_and(|message| message.contains("confirm the new target")),
        "a changed target requires fresh confirmation"
    );
    let selected_candidate = dialog
        .candidates
        .iter()
        .position(|candidate| candidate.reference_text() == proposal.reference_text())
        .expect("the refreshed target must be an explicit candidate");
    assert_eq!(
        refreshed
            .active_run()
            .expect("run")
            .record
            .step("observe")
            .map_or(0, |step| step.annotations.len()),
        0
    );
    assert_eq!(refreshed_fixture.session_bytes(), before_refresh);

    refreshed.set_annotation_candidate(Some(selected_candidate));
    refreshed.set_annotation_dialog_label("Confirmed Marker annotation".to_owned());
    refreshed
        .confirm_annotation_dialog()
        .expect("explicit confirmation");
    assert_eq!(
        refreshed
            .active_run()
            .expect("run")
            .record
            .step("observe")
            .map_or(0, |step| step.annotations.len()),
        1,
        "confirmation writes only the Run_Record annotation"
    );
    assert_eq!(refreshed_fixture.session_bytes(), before_refresh);

    // F6 uses the same gate for the Probe_Snapshot annotation action.
    refreshed.close_annotation_dialog();
    let mut f6 = Harness::new(refreshed);
    let _ = f6.warm(1.0);
    let before_f6 = refreshed_fixture.session_bytes();
    let _ = f6.run(1.0, true, key_tap(Key::F6));
    let dialog = f6.app.annotation_dialog().expect("F6 dialog");
    assert_eq!(dialog.action.selector, "snapshot");
    assert!(dialog.proposal.is_some());
    assert_eq!(refreshed_fixture.session_bytes(), before_f6);
}

#[test]
fn appended_records_preserve_scroll_editor_buffers_and_focus() {
    let fixture = Fixture::new(40);
    let mut harness = Harness::new(fixture.app());
    let mut output = harness.warm(1.0);

    // Move the real log ScrollArea away from the live bottom with an
    // AccessKit scroll action, then confirm the app considers the user to be
    // reading history.
    let scroll_event = scroll_into_view_request(&output, "line 1 ");
    let _ = harness.run(1.0, true, vec![scroll_event]);
    for _ in 0..3 {
        output = harness.warm(1.0);
    }
    assert!(
        !harness
            .app
            .active_run()
            .expect("run")
            .log_view
            .is_following(),
        "the AccessKit scroll must leave the log in reading-history mode; log={:?}",
        harness
            .app
            .live_log_view()
            .map(|view| (view.total_records, view.displayed_records))
    );
    assert!(
        harness.app.active_run().expect("run").log_view.scroll_y() > 0.0,
        "the real ScrollArea offset must be readable and non-zero"
    );

    // Focus and type into the real notes editor.
    let focus_notes = focus_request(&output, "Per-step notes");
    let notes_focus = harness.run(1.0, true, vec![focus_notes]);
    assert_eq!(focused_label(&notes_focus), Some("Per-step notes"));
    let _ = harness.run(
        1.0,
        true,
        vec![Event::Text("in-progress headless note".to_owned())],
    );
    let typed = harness.warm(1.0);
    assert_eq!(
        harness.app.notes_editor_text("observe"),
        "in-progress headless note"
    );
    assert_eq!(focused_label(&typed), Some("Per-step notes"));

    harness
        .app
        .set_field_editor_text("observe", "exosuit.columns", "17".to_owned());
    harness
        .app
        .set_cross_check_ui_text("observe", "capacity", "47".to_owned());
    harness.app.set_cross_check_discrepancy_note(
        "observe",
        "capacity",
        "preserve this draft while the log grows".to_owned(),
    );

    let focus_before = focused_id(&typed);
    let scroll_y_before = harness.app.active_run().expect("run").log_view.scroll_y();

    fixture.append(&marker_line(43, 500));
    fixture.append(&snapshot_line(44, 2, 49));
    harness.app.poll_tail_now();
    let live = harness.app.live_log_view().expect("live log view");
    assert!(live.new_observations_available);
    assert_eq!(live.pending_new, 2);

    let after = harness.run(1.0, true, Vec::new());
    assert_text_present(&after, "new observations available (2)");
    assert_eq!(focused_id(&after), focus_before, "focus must not move");
    assert_eq!(focused_label(&after), Some("Per-step notes"));
    assert_eq!(
        harness.app.notes_editor_text("observe"),
        "in-progress headless note"
    );
    assert_eq!(
        harness.app.field_editor_text("observe", "exosuit.columns"),
        "17"
    );
    let cross_checks = harness.app.cross_check_editor_views("observe");
    assert_eq!(cross_checks[0].ui_text, "47");
    assert_eq!(
        cross_checks[0].discrepancy_note,
        "preserve this draft while the log grows"
    );

    let scroll_y_after = harness.app.active_run().expect("run").log_view.scroll_y();
    assert!(
        (scroll_y_after - scroll_y_before).abs() < 0.01,
        "log scroll moved from {scroll_y_before} to {scroll_y_after}"
    );
    assert!(
        harness
            .app
            .active_run()
            .is_some_and(|run| run.log_view.pending_new() == 2)
    );
}

#[test]
fn screenshot_caption_and_preview_are_keyboard_reviewable() {
    let fixture = Fixture::new(0);
    let mut app = fixture.app();
    let clipboard = FakeClipboard {
        image: RgbaImage::new(2, 2, vec![9; 16]).expect("RGBA image"),
    };
    app.paste_screenshot_with("observe", &clipboard)
        .expect("explicit screenshot import");
    let screenshot_id = app.screenshot_panel_view().expect("screenshot panel").saved[0]
        .id
        .clone();
    let caption_label = format!("Caption for screenshot {screenshot_id}");
    let mut harness = Harness::new(app);
    let output = harness.warm(1.0);
    assert_label_present(&output, &caption_label);
    assert_label_present(&output, "Save screenshot caption");
    assert!(
        accesskit_nodes(&output)
            .iter()
            .any(|(_, node)| node.role() == egui::accesskit::Role::Image
                && node_label(node).is_some_and(|label| label.starts_with("Screenshot preview: "))),
        "preview must have accessible alt text"
    );

    let focus_caption = focus_request(&output, &caption_label);
    let focused = harness.run(1.0, true, vec![focus_caption]);
    assert_eq!(focused_label(&focused), Some(caption_label.as_str()));
    let _ = harness.run(1.0, true, vec![Event::Text("keyboard caption".to_owned())]);
    assert_eq!(
        harness
            .app
            .saved_screenshot_caption("observe", &screenshot_id),
        "keyboard caption"
    );

    let save_focused = harness.run(1.0, true, key_tap(Key::Tab));
    assert_eq!(
        focused_label(&save_focused),
        Some("Save screenshot caption")
    );
    let _ = harness.run(1.0, true, key_tap(Key::Enter));
    let record = &harness.app.active_run().expect("run").record;
    let saved = &record
        .step("observe")
        .expect("observe")
        .screenshots
        .iter()
        .find(|shot| shot.id == screenshot_id)
        .expect("saved screenshot");
    assert_eq!(saved.caption.as_deref(), Some("keyboard caption"));

    let rendered = harness.warm(1.0);
    assert!(
        accesskit_nodes(&rendered)
            .iter()
            .any(|(_, node)| node.role() == egui::accesskit::Role::Image
                && node_label(node) == Some("Screenshot preview: keyboard caption")),
        "saved caption must become the preview's accessible name"
    );
}
