//! Headless theme and status-badge integration coverage for task 18.2.
//!
//! Every frame uses the real `CompanionApp`/eframe path or the real
//! `ui::theme::status_badge` renderer with an in-memory `egui::Context`. The
//! context uses `MissingGlyphPolicy::Panic`, so any visible character the
//! loaded fonts cannot draw fails the test instead of rendering tofu. Light,
//! Dark, and a synthetic Windows high-contrast palette are exercised at 100,
//! 150, and 200 percent text size. No window, screen capture, global hotkey,
//! real session, or real settings path is used.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use eframe::App as _;
use eframe::egui::{self, Context, Pos2, Rect, Vec2};
use iss_companion::app::{CompanionApp, CompanionConfig};
use iss_companion::platform::{FontSet, SystemColors, SystemTheme, TestThemeSource, ThemeSnapshot};
use iss_companion::ui::theme::{self, BASE_BODY_FONT_SIZE};
use iss_logic::companion_run::CompletionStatus;
use iss_logic::session_log::{MarkerData, Record, RecordBody};
use iss_logic::workbench_state::{Spacing, WorkbenchSettings};
use iss_logic::workbench_theme::{self, BadgeShape, Theme, status_label};
use serde_json::{Map, json};

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";
const SCREEN_SIZE: [f32; 2] = [1280.0, 900.0];
const TEXT_SIZES: [u16; 3] = [100, 150, 200];

const DEFINITION_TOML: &str = r#"
schema = 1
name = "headless_theme_probe"
version = 1
title = "Headless theme synthetic checklist"
probes = ["headless_theme_probe"]
source = "docs/testing/probe-sessions.md#headless-theme"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.snapshot]
label = "F6 synthetic snapshot"
kind = "observation"
probe = "headless_theme_probe"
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
title = "Observe theme"
instruction = "Observe the synthetic theme and status badges."
next_action = "Review the accessible status labels."
required_markers = 1
source = "docs/testing/probe-sessions.md#headless-theme"

[[steps.observations]]
selector = "snapshot"
min_count = 1

[[steps]]
id = "review"
order = 20
phase = "procedure"
title = "Review status"
instruction = "Review a second synthetic step."
next_action = "Finish the synthetic review."
source = "docs/testing/probe-sessions.md#headless-theme"

[[steps]]
id = "persistence-save"
order = 900
phase = "persistence-save"
title = "Final save"
instruction = "Save the synthetic state."
next_action = "Reload the synthetic state."
source = "docs/testing/probe-sessions.md#headless-theme"

[[steps]]
id = "persistence-reload"
order = 910
phase = "persistence-reload"
title = "Final reload"
instruction = "Reload the synthetic state."
next_action = "Dump the synthetic state."
source = "docs/testing/probe-sessions.md#headless-theme"

[[steps]]
id = "persistence-dump"
order = 920
phase = "persistence-dump"
title = "Final dump"
instruction = "Dump the synthetic state."
next_action = "Compare the synthetic state."
source = "docs/testing/probe-sessions.md#headless-theme"

[[steps]]
id = "persistence-compare"
order = 930
phase = "persistence-compare"
title = "Final compare"
instruction = "Compare the synthetic state."
next_action = "Complete the synthetic run."
source = "docs/testing/probe-sessions.md#headless-theme"
"#;

const STATUSES: [CompletionStatus; 9] = [
    CompletionStatus::NotStarted,
    CompletionStatus::InProgress,
    CompletionStatus::Reopened,
    CompletionStatus::Completed,
    CompletionStatus::CompletedWithGaps,
    CompletionStatus::Complete,
    CompletionStatus::CompleteWithGaps,
    CompletionStatus::NotCovered,
    CompletionStatus::Blocked,
];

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

struct Fixture {
    _temp: tempfile::TempDir,
    output: PathBuf,
    checklists: PathBuf,
    repo_root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp fixture root");
        let output = temp.path().join("probes").join("output");
        let session_dir = output.join(SESSION_ID);
        let checklists = temp.path().join("checklists");
        let repo_root = temp.path().join("repo");
        fs::create_dir_all(&session_dir).expect("session directory");
        fs::create_dir_all(&checklists).expect("checklist directory");
        fs::create_dir_all(&repo_root).expect("repo directory");
        fs::write(
            checklists.join("headless_theme_probe.toml"),
            DEFINITION_TOML,
        )
        .expect("synthetic checklist");

        let metadata = json!({
            "schema": 1,
            "session_id": SESSION_ID,
            "started_at": STARTED_AT,
            "game_build": "187408",
            "nmspy": "187080.0",
            "pymhf": "0.2.5",
            "build_mismatch": false,
            "probes": ["headless_theme_probe"],
            "backup_dir": temp.path().join("backup-must-never-be-created"),
        });
        fs::write(session_dir.join("session.json"), metadata.to_string())
            .expect("session metadata");
        let log = format!(
            "{}{}{}",
            record_line(0, "session", header_body()),
            record_line(
                1,
                "headless_theme_probe",
                RecordBody::Marker {
                    data: MarkerData { number: 7 },
                },
            ),
            snapshot_line(2, 1, 48),
        );
        fs::write(session_dir.join("session.jsonl"), log).expect("session log");

        Self {
            _temp: temp,
            output,
            checklists,
            repo_root,
        }
    }

    fn app(&self) -> CompanionApp {
        let config = CompanionConfig::new(&self.output, &self.checklists, &self.repo_root)
            .with_initial_session(Some(SESSION_ID.to_owned()));
        let mut app = CompanionApp::new(config);
        app.set_monitor_work_areas(Vec::new());
        app.set_font_set(FontSet::bundled());
        app.set_checklist_choice("headless_theme_probe");
        app.try_open_selected_run().expect("open synthetic run");
        app.navigate_to_step("observe").expect("observe step");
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
        probes: vec!["headless_theme_probe".to_owned()],
        started_at: STARTED_AT.to_owned(),
    }
}

fn snapshot_line(seq: u64, snapshot: u64, capacity: u64) -> String {
    record_line(
        seq,
        "headless_theme_probe",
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

fn apply_case(app: &mut CompanionApp, case: ThemeCase, text_size_percent: u16) {
    app.set_theme_source(TestThemeSource::from_snapshot(case.snapshot));
    app.set_theme_choice(case.theme).expect("persist theme");
    app.set_text_size_percent(text_size_percent)
        .expect("persist text size");
    app.set_spacing(Spacing::Normal).expect("persist spacing");
}

fn set_status(app: &mut CompanionApp, step_id: &str, status: CompletionStatus) {
    app.active_run_mut()
        .expect("active run")
        .record
        .ensure_step(step_id)
        .set_status(STARTED_AT, status, None);
}

fn set_varied_statuses(app: &mut CompanionApp) {
    set_status(app, "observe", CompletionStatus::InProgress);
    set_status(app, "review", CompletionStatus::NotStarted);
    set_status(app, "persistence-save", CompletionStatus::Complete);
    set_status(
        app,
        "persistence-reload",
        CompletionStatus::CompleteWithGaps,
    );
    set_status(app, "persistence-dump", CompletionStatus::NotCovered);
    set_status(app, "persistence-compare", CompletionStatus::Blocked);
}

struct Harness {
    app: CompanionApp,
    ctx: Context,
    frame: eframe::Frame,
}

impl Harness {
    fn new(app: CompanionApp) -> Self {
        let ctx = Context::default();
        ctx.enable_accesskit();
        ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Panic);
        Self {
            app,
            ctx,
            frame: eframe::Frame::_new_kittest(),
        }
    }

    fn run(&mut self) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(SCREEN_SIZE[0], SCREEN_SIZE[1]),
            )),
            focused: true,
            ..egui::RawInput::default()
        };
        let app = &mut self.app;
        let frame = &mut self.frame;
        let mut output = self.ctx.run_ui(input, |ui| app.ui(ui, frame));
        output.textures_delta.clear();
        output
    }

    fn warm(&mut self) -> egui::FullOutput {
        let _ = self.run();
        self.run()
    }
}

fn accesskit_nodes(
    output: &egui::FullOutput,
) -> &[(egui::accesskit::NodeId, egui::accesskit::Node)] {
    &output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("AccessKit enabled for every headless frame")
        .nodes
}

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

fn assert_app_theme(output: &egui::FullOutput, ctx: &Context, case: ThemeCase, text_size: u16) {
    assert_eq!(
        ctx.missing_glyph_policy(),
        egui::MissingGlyphPolicy::Panic,
        "the missing-glyph policy must stay at fail"
    );
    assert_eq!(workbench_theme::check_palette(&case.palette), Vec::new());
    let palette = theme::active_palette(ctx).expect("theme applied to the egui context");
    assert_eq!(palette, case.palette);
    assert_eq!(palette.name, case.name);

    let metrics = theme::active_metrics(ctx);
    assert_eq!(metrics.text_size_percent, text_size);
    let expected_body = BASE_BODY_FONT_SIZE * f32::from(text_size) / 100.0;
    assert!((metrics.body_font_size - expected_body).abs() < 0.001);

    let style = ctx.global_style();
    assert_eq!(
        style.visuals.panel_fill,
        theme::color32(case.palette.background)
    );
    assert_eq!(
        style.visuals.override_text_color,
        Some(theme::color32(case.palette.text))
    );
    assert_eq!(
        style.text_styles[&egui::TextStyle::Body].size,
        expected_body,
        "body font size must follow the user text-size setting"
    );
    assert_ascii_accessible_text(output);
}

fn badge_frame(case: ThemeCase, status: CompletionStatus) -> egui::FullOutput {
    let ctx = Context::default();
    ctx.enable_accesskit();
    ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Panic);
    let settings = WorkbenchSettings {
        theme: case.theme,
        ..WorkbenchSettings::default()
    };
    let mut applied = None;
    theme::apply(
        &ctx,
        &settings,
        case.snapshot,
        &FontSet::bundled(),
        0,
        &mut applied,
    );
    assert_eq!(
        ctx.missing_glyph_policy(),
        egui::MissingGlyphPolicy::Panic,
        "applying fonts must not weaken the missing-glyph policy"
    );
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(320.0, 120.0))),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        let _ = theme::status_badge(ui, status);
    });
    output.textures_delta.clear();
    assert_eq!(ctx.missing_glyph_policy(), egui::MissingGlyphPolicy::Panic);
    output
}

fn badge_vector_shapes(output: &egui::FullOutput) -> Vec<egui::Shape> {
    output
        .shapes
        .iter()
        .map(|clipped| clipped.shape.clone())
        .filter(|shape| !matches!(shape, egui::Shape::Noop | egui::Shape::Text(_)))
        .collect()
}

#[test]
fn workbench_views_render_at_all_text_sizes_in_light_dark_and_high_contrast() {
    for case in theme_cases() {
        for text_size in TEXT_SIZES {
            let fixture = Fixture::new();
            let mut app = fixture.app();
            apply_case(&mut app, case, text_size);
            set_varied_statuses(&mut app);
            let mut harness = Harness::new(app);
            let output = harness.warm();

            assert_app_theme(&output, &harness.ctx, case, text_size);
            assert!(
                all_labels(&output)
                    .iter()
                    .any(|label| label == "Status: In progress"),
                "{} at {text_size}% must expose the current step status as text",
                case.name
            );
            for expected in [
                "Not started",
                "In progress",
                "Done",
                "Done with gaps",
                "Not covered",
                "Blocked",
            ] {
                assert!(
                    joined_text(&output).contains(expected),
                    "{} at {text_size}% must show the status words `{expected}`",
                    case.name
                );
            }
            assert!(
                all_labels(&output).iter().any(|label| label == "Settings"),
                "{} at {text_size}% must render the settings view",
                case.name
            );
        }
    }
}

#[test]
fn status_badges_have_distinct_vector_shapes_and_text_in_every_theme() {
    let mut shape_ids = BTreeSet::new();
    for status in STATUSES {
        let label = status_label(status);
        assert_ne!(label, "");
        assert!(label.is_ascii());
        assert!(shape_ids.insert(badge_shape_id_for(status)));
    }
    assert_eq!(shape_ids.len(), STATUSES.len());

    // The step and run variants share words, so their silhouettes must not
    // rely on color or on a glyph to distinguish them.
    assert_eq!(
        status_label(CompletionStatus::Completed),
        status_label(CompletionStatus::Complete)
    );
    assert_ne!(
        badge_shape_id_for(CompletionStatus::Completed),
        badge_shape_id_for(CompletionStatus::Complete)
    );
    assert_eq!(
        status_label(CompletionStatus::CompletedWithGaps),
        status_label(CompletionStatus::CompleteWithGaps)
    );
    assert_ne!(
        badge_shape_id_for(CompletionStatus::CompletedWithGaps),
        badge_shape_id_for(CompletionStatus::CompleteWithGaps)
    );

    for case in theme_cases() {
        let mut rendered = Vec::new();
        for status in STATUSES {
            let output = badge_frame(case, status);
            let expected_name = format!("Status: {}", status_label(status));
            let status_node = accesskit_nodes(&output)
                .iter()
                .find(|(_, node)| {
                    node.role() == egui::accesskit::Role::Status
                        && node.label() == Some(expected_name.as_str())
                })
                .map(|(_, node)| node);
            assert!(
                status_node.is_some(),
                "{} must expose `{expected_name}` as an AccessKit status",
                case.name
            );
            assert!(
                joined_text(&output).contains(status_label(status)),
                "{} must paint the status words `{}` next to the shape",
                case.name,
                status_label(status)
            );
            assert_ascii_accessible_text(&output);

            let shapes = badge_vector_shapes(&output);
            assert!(
                !shapes.is_empty(),
                "{} must paint a vector badge for {status:?}, not a font glyph",
                case.name
            );
            rendered.push((status, shapes));
        }

        for (index, (left_status, left_shapes)) in rendered.iter().enumerate() {
            for (right_status, right_shapes) in &rendered[index + 1..] {
                assert_ne!(
                    left_shapes, right_shapes,
                    "{} must paint distinct badge silhouettes for {left_status:?} and {right_status:?}",
                    case.name
                );
            }
        }
    }
}

#[test]
fn synthetic_high_contrast_palette_uses_system_colors_and_passes_contrast() {
    let case = theme_cases()
        .into_iter()
        .find(|case| case.name == "high-contrast")
        .expect("high-contrast case");
    let palette = case.palette;
    let colors = case.snapshot.colors;
    assert_eq!(palette.background, colors.window);
    assert_eq!(palette.surface, colors.button_face);
    assert_eq!(palette.text, colors.window_text);
    assert_eq!(palette.muted_text, colors.gray_text);
    assert_eq!(palette.border, colors.window_frame);
    assert_eq!(palette.badge, colors.hot_light);
    assert_eq!(palette.focus, colors.highlight);
    assert_eq!(workbench_theme::check_palette(&palette), Vec::new());
}

#[test]
fn every_badge_shape_variant_is_covered_by_the_renderer() {
    // Keeps the headless matrix tied to the pure shape enumeration: a new
    // BadgeShape variant must be rendered and checked, not silently skipped.
    let covered = STATUSES
        .iter()
        .map(|status| BadgeShape::for_status(*status).shape_id())
        .collect::<BTreeSet<_>>();
    let all = BadgeShape::ALL
        .into_iter()
        .map(BadgeShape::shape_id)
        .collect::<BTreeSet<_>>();
    assert_eq!(covered, all);
}

fn badge_shape_id_for(status: CompletionStatus) -> &'static str {
    iss_companion::ui::theme::badge_shape_id(status)
}
