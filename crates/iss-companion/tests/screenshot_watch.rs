//! Integration tests for task 17.1 screenshot-folder discovery, watching, and
//! tray attachment.
//!
//! All fixtures are synthetic `tempfile` trees. Known folders, Steam account
//! directories, directory listings, and process launches are injected; no test
//! reads or writes real Steam, Pictures, Videos, game, save, backup, or Probe
//! output paths. Original source trees are SHA-256 hashed before and after the
//! watch/attach flows to prove the files are never modified.
//!
//! Covers Requirements 14.1-14.9, 15.1-15.11, 24.1, and 24.2.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iss_companion::platform::{
    FilesystemDirectoryLister, KnownFolder, TestKnownFolderResolver, TestProcessRunner,
};
use iss_companion::screenshots::watch::{
    CandidateStatus, ScreenshotWatch, SourceAvailability, TestScreenshotLister, TrayContext,
    WatchSource, discover_screenshot_sources_with,
};
use iss_companion::{CandidateMeta, CompanionApp, CompanionConfig};
use iss_logic::companion_checklist::{ChecklistDefinition, ChecklistStep, Phase, ScreenshotPrompt};
use iss_logic::companion_run::{NavigationEntry, ScreenshotSourceKind};
use iss_logic::companion_selector::{ObservationRecord, ObservationReference};
use iss_logic::workbench_screenshot::{CandidateRejection, CandidateState, is_candidate};
use serde_json::{Map, json};
use sha2::{Digest, Sha256};

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const PROBE: &str = "watch_probe";
const STEP_ID: &str = "capture";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";
const OBSERVED_AT: &str = "2026-12-06T15:02:00Z";
const SESSION_START_MS: u64 = 1_796_569_200_000;
const WATCH_INTERVAL: Duration = Duration::from_secs(1);

fn meta(file_name: &str, capture_ms: u64, size: u64, modified_ms: u64) -> CandidateMeta {
    CandidateMeta::new(file_name, capture_ms, size, modified_ms)
}

fn candidate_source(kind: ScreenshotSourceKind, path: &Path) -> WatchSource {
    WatchSource::new(kind, path)
}

fn screenshot_prompt(id: &str, association: &str) -> ScreenshotPrompt {
    ScreenshotPrompt {
        id: id.to_owned(),
        prompt: format!("Capture the {id} view."),
        association: association.to_owned(),
        required: false,
    }
}

fn checklist_step(id: &str, order: u32, prompts: Vec<ScreenshotPrompt>) -> ChecklistStep {
    ChecklistStep {
        id: id.to_owned(),
        order,
        phase: Phase::Procedure,
        title: format!("Step {id}"),
        instruction: "Capture the synthetic observation.".to_owned(),
        next_action: "Attach the screenshot.".to_owned(),
        source: "docs/testing/probe-sessions.md#1-inventory_layout".to_owned(),
        expected: Vec::new(),
        required_markers: 0,
        observations: Vec::new(),
        fields: Vec::new(),
        screenshots: prompts,
        cross_checks: Vec::new(),
        allow_not_covered: false,
    }
}

fn definition(steps: Vec<ChecklistStep>) -> ChecklistDefinition {
    ChecklistDefinition {
        schema: 2,
        name: "watch_probe".to_owned(),
        version: 1,
        title: "Screenshot watch fixture".to_owned(),
        probes: vec![PROBE.to_owned()],
        source: "docs/testing/probe-sessions.md#1-inventory_layout".to_owned(),
        selectors: BTreeMap::new(),
        steps,
    }
}

fn observation(selector: &str, at: &str, seq: u64) -> ObservationReference {
    ObservationReference {
        session_id: SESSION_ID.to_owned(),
        selector: selector.to_owned(),
        probe: PROBE.to_owned(),
        kind: "observation".to_owned(),
        records: vec![ObservationRecord {
            seq,
            line: usize::try_from(seq + 1).expect("line number"),
            t: at.to_owned(),
            id: Some(json!(seq)),
            context: BTreeMap::new(),
        }],
        marker: None,
        layout_unverified: false,
    }
}

fn navigation() -> Vec<NavigationEntry> {
    vec![NavigationEntry::new(STARTED_AT, STEP_ID)]
}

fn system_time_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

fn hash_tree(root: &Path) -> String {
    fn update(hasher: &mut Sha256, base: &Path, path: &Path) {
        let relative = path
            .strip_prefix(base)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let metadata = fs::symlink_metadata(path).expect("fixture metadata");
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        if metadata.file_type().is_symlink() {
            hasher.update(b"link");
            return;
        }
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

fn make_dir(path: &Path) {
    fs::create_dir_all(path).expect("create synthetic directory");
}

#[test]
fn discovery_uses_injected_known_folders_and_temp_steam_tree() {
    let temp = tempfile::tempdir().expect("temp source root");
    let sources = temp.path().join("sources");
    let steam = sources.join("Steam");
    let account = steam.join("userdata").join("123");
    let steam_shots = account
        .join("760")
        .join("remote")
        .join("275850")
        .join("screenshots");
    let no_shots_account = steam.join("userdata").join("456");
    let windows_shots = sources.join("Pictures").join("Screenshots");
    let captures = sources.join("Videos").join("Captures");
    make_dir(&steam_shots);
    make_dir(&no_shots_account);
    make_dir(&windows_shots);
    make_dir(&captures);
    let known = TestKnownFolderResolver::new()
        .with_folder(KnownFolder::Screenshots, &windows_shots)
        .with_folder(KnownFolder::Captures, &captures)
        .with_unavailable(KnownFolder::Videos);
    let before = hash_tree(&sources);

    let discovered =
        discover_screenshot_sources_with(Some(&steam), &known, &FilesystemDirectoryLister)
            .expect("synthetic discovery succeeds");

    assert_eq!(
        discovered,
        vec![
            iss_companion::platform::ScreenshotFolderSource::new(
                ScreenshotSourceKind::WindowsScreenshots,
                &windows_shots,
            ),
            iss_companion::platform::ScreenshotFolderSource::new(
                ScreenshotSourceKind::Captures,
                &captures,
            ),
            iss_companion::platform::ScreenshotFolderSource::new(
                ScreenshotSourceKind::Steam,
                &steam_shots,
            ),
        ]
    );
    assert_eq!(hash_tree(&sources), before, "discovery is read-only");
}

#[test]
fn disabled_sources_are_not_listed_and_enabling_starts_a_fresh_baseline() {
    let temp = tempfile::tempdir().expect("temp sources");
    let folder = temp.path().join("Screenshots");
    make_dir(&folder);
    let old = meta("already-there.png", SESSION_START_MS, 10, SESSION_START_MS);
    let lister = TestScreenshotLister::new().with_listing(&folder, [old]);
    let disabled =
        WatchSource::with_enabled(ScreenshotSourceKind::WindowsScreenshots, &folder, false);
    let mut watch = ScreenshotWatch::with_sources(Arc::new(lister.clone()), [disabled]);
    watch.begin_session(SESSION_ID, SESSION_START_MS);

    let report = watch.poll_at(Instant::now(), SESSION_START_MS, None);
    assert_eq!(report.listed_sources, Vec::<PathBuf>::new());
    assert_eq!(lister.total_calls(), 0);
    let status = watch.source_status(&folder).expect("source status");
    assert_eq!(status.availability, SourceAvailability::Disabled);
    assert_eq!(status.availability.reason(), Some("disabled by the user"));

    watch.set_sources([candidate_source(
        ScreenshotSourceKind::WindowsScreenshots,
        &folder,
    )]);
    let now = Instant::now();
    watch.poll_at(now, SESSION_START_MS, None);
    watch.poll_at(now + WATCH_INTERVAL, SESSION_START_MS + 1_000, None);
    watch.poll_at(now + WATCH_INTERVAL * 2, SESSION_START_MS + 2_000, None);

    assert_eq!(lister.call_count(&folder), 3);
    assert!(
        watch.pending_candidates().is_empty(),
        "the first enabled listing is the baseline, so its existing file is not a candidate"
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn baseline_then_stable_size_and_mtime_produce_candidates() {
    let temp = tempfile::tempdir().expect("temp sources");
    let folder = temp.path().join("Screenshots");
    make_dir(&folder);
    let baseline_file = meta("old.png", SESSION_START_MS, 1, SESSION_START_MS);
    let lister = TestScreenshotLister::new().with_listing(&folder, [baseline_file.clone()]);
    let mut watch = ScreenshotWatch::with_sources(
        Arc::new(lister.clone()),
        [candidate_source(
            ScreenshotSourceKind::WindowsScreenshots,
            &folder,
        )],
    );
    watch.begin_session(SESSION_ID, SESSION_START_MS);
    let now = Instant::now();
    watch.poll_at(now, SESSION_START_MS, None);

    let stable = meta(
        "stable.png",
        SESSION_START_MS + 61_000,
        100,
        SESSION_START_MS + 61_000,
    );
    let size_first = meta(
        "size.png",
        SESSION_START_MS + 62_000,
        100,
        SESSION_START_MS + 62_000,
    );
    let mut size_changed = size_first.clone();
    size_changed.size = 101;
    let mtime_first = meta(
        "mtime.png",
        SESSION_START_MS + 63_000,
        200,
        SESSION_START_MS + 63_000,
    );
    let mut mtime_changed = mtime_first.clone();
    mtime_changed.modified_unix_ms += 1;

    lister.set_listing(
        &folder,
        [
            baseline_file.clone(),
            stable.clone(),
            size_first,
            mtime_first,
        ],
    );
    assert!(
        watch
            .poll_at(now + WATCH_INTERVAL, SESSION_START_MS + 1_000, None)
            .new_candidates
            .is_empty(),
        "first sighting only awaits stability"
    );

    lister.set_listing(
        &folder,
        [
            baseline_file.clone(),
            stable.clone(),
            size_changed.clone(),
            mtime_changed.clone(),
        ],
    );
    let report = watch.poll_at(now + WATCH_INTERVAL * 2, SESSION_START_MS + 2_000, None);
    assert_eq!(
        report.new_candidates.len(),
        1,
        "only stable.png is eligible"
    );
    let candidate = watch
        .pending_candidates()
        .into_iter()
        .find(|candidate| candidate.file_name() == "stable.png")
        .expect("stable candidate");
    assert_eq!(candidate.status, CandidateStatus::Pending);

    let report = watch.poll_at(now + WATCH_INTERVAL * 3, SESSION_START_MS + 3_000, None);
    assert_eq!(
        report.new_candidates.len(),
        2,
        "changed files become candidates only after their new metadata is stable"
    );
    let names: Vec<String> = watch
        .pending_candidates()
        .into_iter()
        .map(|candidate| candidate.file_name().to_owned())
        .collect();
    assert!(names.contains(&"stable.png".to_owned()));
    assert!(names.contains(&"size.png".to_owned()));
    assert!(names.contains(&"mtime.png".to_owned()));
    assert!(!names.contains(&"old.png".to_owned()));

    // If a pending file changes again, it is no longer the stable candidate.
    let mut size_changed_again = size_changed;
    size_changed_again.size += 1;
    lister.set_listing(
        &folder,
        [baseline_file, stable, size_changed_again, mtime_changed],
    );
    watch.poll_at(now + WATCH_INTERVAL * 4, SESSION_START_MS + 4_000, None);
    assert!(
        watch
            .pending_candidates()
            .iter()
            .all(|candidate| candidate.file_name() != "size.png"),
        "a pending candidate disappears when its size changes"
    );
}

#[test]
fn unsupported_extensions_and_old_captures_are_rejected_by_reason() {
    let baseline = ["old.png"];
    let old_capture = meta("old-capture.png", SESSION_START_MS - 60_001, 10, 1);
    let boundary = meta("boundary.png", SESSION_START_MS - 60_000, 10, 1);
    for name in ["shot.bmp", "shot.png.exe", "shot", "shot.jpeg "] {
        let current = meta(name, SESSION_START_MS, 10, 1);
        assert_eq!(
            is_candidate(&current, &baseline, SESSION_START_MS, Some(&current)),
            CandidateState::Ineligible(CandidateRejection::UnsupportedExtension),
            "{name}"
        );
    }
    assert_eq!(
        is_candidate(
            &old_capture,
            &baseline,
            SESSION_START_MS,
            Some(&old_capture)
        ),
        CandidateState::Ineligible(CandidateRejection::CapturedBeforeSessionWindow)
    );
    assert_eq!(
        is_candidate(&boundary, &baseline, SESSION_START_MS, Some(&boundary)),
        CandidateState::Eligible
    );

    let temp = tempfile::tempdir().expect("temp sources");
    let folder = temp.path().join("Captures");
    make_dir(&folder);
    let lister = TestScreenshotLister::new().with_listing(&folder, Vec::new());
    let mut watch = ScreenshotWatch::with_sources(
        Arc::new(lister.clone()),
        [candidate_source(ScreenshotSourceKind::Captures, &folder)],
    );
    watch.begin_session(SESSION_ID, SESSION_START_MS);
    let now = Instant::now();
    watch.poll_at(now, SESSION_START_MS, None);
    lister.set_listing(
        &folder,
        [
            meta("unsupported.gif", SESSION_START_MS + 1_000, 10, 1),
            meta("too-old.png", SESSION_START_MS - 60_001, 10, 1),
            meta("new.jpeg", SESSION_START_MS + 1_000, 10, 1),
        ],
    );
    watch.poll_at(now + WATCH_INTERVAL, SESSION_START_MS + 1_000, None);
    let report = watch.poll_at(now + WATCH_INTERVAL * 2, SESSION_START_MS + 2_000, None);
    assert_eq!(report.new_candidates.len(), 1);
    assert_eq!(
        watch.pending_candidates()[0].file_name(),
        "new.jpeg",
        "only the supported, in-window image is offered"
    );
}

#[test]
fn pending_candidates_can_be_dismissed_without_reappearing_or_copying() {
    let temp = tempfile::tempdir().expect("temp sources");
    let source_root = temp.path().join("sources");
    let folder = source_root.join("Screenshots");
    make_dir(&folder);
    let original_path = folder.join("shot.png");
    let original_bytes = b"original screenshot bytes";
    fs::write(&original_path, original_bytes).expect("original source");
    let capture = SESSION_START_MS + 1_000;
    let original_meta = meta(
        "shot.png",
        capture,
        u64::try_from(original_bytes.len()).expect("length"),
        capture,
    );
    let before = hash_tree(&source_root);
    let lister = TestScreenshotLister::new().with_listing(&folder, Vec::new());
    let mut watch = ScreenshotWatch::with_sources(
        Arc::new(lister.clone()),
        [candidate_source(
            ScreenshotSourceKind::WindowsScreenshots,
            &folder,
        )],
    );
    watch.begin_session(SESSION_ID, SESSION_START_MS);
    let now = Instant::now();
    watch.poll_at(now, SESSION_START_MS, None);
    lister.set_listing(&folder, [original_meta.clone()]);
    watch.poll_at(now + WATCH_INTERVAL, SESSION_START_MS + 1_000, None);
    let id = watch
        .poll_at(now + WATCH_INTERVAL * 2, SESSION_START_MS + 2_000, None)
        .new_candidates
        .pop()
        .expect("pending candidate");
    assert_eq!(
        watch.candidate(&id).expect("candidate").status,
        CandidateStatus::Pending
    );

    watch.dismiss(&id).expect("dismiss candidate");
    assert_eq!(watch.pending_candidates(), Vec::new());
    assert_eq!(
        watch.candidate(&id).expect("history").status,
        CandidateStatus::Dismissed
    );

    for step in 3..6 {
        watch.poll_at(
            now + WATCH_INTERVAL * step,
            SESSION_START_MS + u64::from(step) * 1_000,
            None,
        );
        assert_eq!(watch.pending_candidates(), Vec::new());
        assert_eq!(watch.candidates().len(), 1);
        assert_eq!(
            watch.candidate(&id).expect("history").status,
            CandidateStatus::Dismissed
        );
    }
    assert_eq!(hash_tree(&source_root), before, "dismissal copies nothing");
}

#[test]
fn tray_suggestions_require_a_unique_step_prompt_and_observation() {
    let temp = tempfile::tempdir().expect("temp sources");
    let folder = temp.path().join("SteamShots");
    make_dir(&folder);
    let capture = SESSION_START_MS + 30_000;
    let candidate_meta = meta("capture.png", capture, 100, capture);
    let lister = TestScreenshotLister::new().with_listing(&folder, Vec::new());
    let mut watch = ScreenshotWatch::with_sources(
        Arc::new(lister.clone()),
        [candidate_source(ScreenshotSourceKind::Steam, &folder)],
    );
    watch.begin_session(SESSION_ID, SESSION_START_MS);
    let step = checklist_step(STEP_ID, 100, vec![screenshot_prompt("grid", "snapshot")]);
    let checklist = definition(vec![step.clone()]);
    let first = observation("snapshot", "2026-12-06T15:00:29Z", 1);
    let second = observation("snapshot", "2026-12-06T15:00:15Z", 2);
    let nav = navigation();
    let now = Instant::now();

    let unique_context = TrayContext {
        navigation_history: &nav,
        observations: std::slice::from_ref(&first),
        definition: &checklist,
    };
    watch.poll_at(now, SESSION_START_MS, Some(unique_context));
    lister.set_listing(&folder, [candidate_meta.clone()]);
    watch.poll_at(
        now + WATCH_INTERVAL,
        SESSION_START_MS + 1_000,
        Some(unique_context),
    );
    let id = watch
        .poll_at(
            now + WATCH_INTERVAL * 2,
            SESSION_START_MS + 2_000,
            Some(unique_context),
        )
        .new_candidates
        .pop()
        .expect("candidate");
    let candidate = watch.candidate(&id).expect("candidate");
    assert_eq!(candidate.suggested_step.as_deref(), Some(STEP_ID));
    assert_eq!(candidate.suggested_prompt_id.as_deref(), Some("grid"));
    assert_eq!(candidate.suggested_reference.as_ref(), Some(&first));
    assert_eq!(candidate.selected_step.as_deref(), Some(STEP_ID));
    assert!(candidate.attach_ready());
    assert!(!candidate.user_changed_suggestion);

    // A second plausible observation makes the same candidate ambiguous and
    // removes the automatic target; the user must choose.
    let ambiguous_observations = vec![first.clone(), second.clone()];
    let ambiguous_context = TrayContext {
        navigation_history: &nav,
        observations: &ambiguous_observations,
        definition: &checklist,
    };
    watch.poll_at(
        now + WATCH_INTERVAL * 3,
        SESSION_START_MS + 3_000,
        Some(ambiguous_context),
    );
    let candidate = watch.candidate(&id).expect("candidate");
    assert_eq!(candidate.suggestions.len(), 2);
    assert!(!candidate.attach_ready());
    assert_eq!(candidate.selected_step.as_deref(), Some(STEP_ID));
    assert_eq!(candidate.selected_prompt_id, None);
    assert_eq!(candidate.selected_reference, None);

    watch
        .select_candidate_suggestion(&id, 1)
        .expect("choose the second suggestion");
    let candidate = watch.candidate(&id).expect("candidate");
    assert!(candidate.attach_ready());
    assert!(candidate.user_changed_suggestion);
    assert_eq!(
        candidate.selected_reference.as_ref(),
        Some(&candidate.suggestions[1].reference)
    );

    // Two prompts for one observation remain ambiguous too.
    let mut two_prompt_step = step;
    two_prompt_step
        .screenshots
        .push(screenshot_prompt("context", "snapshot"));
    let two_prompt_definition = definition(vec![two_prompt_step]);
    let one_observation = vec![first];
    let two_prompt_context = TrayContext {
        navigation_history: &nav,
        observations: &one_observation,
        definition: &two_prompt_definition,
    };
    watch.poll_at(
        now + WATCH_INTERVAL * 4,
        SESSION_START_MS + 4_000,
        Some(two_prompt_context),
    );
    let candidate = watch.candidate(&id).expect("candidate");
    assert_eq!(candidate.suggestions.len(), 2);
    assert!(
        !candidate.attach_ready(),
        "the old selection no longer matches the new prompt set"
    );
    watch
        .select_candidate_suggestion(&id, 0)
        .expect("choose a prompt after the context change");
    let candidate = watch.candidate(&id).expect("candidate");
    assert!(candidate.attach_ready());
    assert!(candidate.user_changed_suggestion);
}

struct AppFixture {
    _temp: tempfile::TempDir,
    output: PathBuf,
    checklists: PathBuf,
    repo_root: PathBuf,
    source_root: PathBuf,
}

impl AppFixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp app fixture");
        let output = temp.path().join("probes").join("output");
        let session = output.join(SESSION_ID);
        let checklists = temp.path().join("checklists");
        let repo_root = temp.path().join("repo");
        let source_root = temp.path().join("sources");
        make_dir(&session);
        make_dir(&checklists);
        make_dir(&repo_root);
        make_dir(&source_root);
        fs::write(checklists.join("watch_probe.toml"), CHECKLIST_TOML).expect("checklist");
        let metadata = json!({
            "schema": 1,
            "session_id": SESSION_ID,
            "started_at": STARTED_AT,
            "game_build": "187408",
            "nmspy": "187080.0",
            "pymhf": "0.2.5",
            "build_mismatch": false,
            "probes": [PROBE],
        });
        fs::write(session.join("session.json"), metadata.to_string()).expect("metadata");
        fs::write(
            session.join("session.jsonl"),
            format!("{}{}", header_line(), observation_line()),
        )
        .expect("session log");
        Self {
            _temp: temp,
            output,
            checklists,
            repo_root,
            source_root,
        }
    }

    fn app(&self) -> CompanionApp {
        let config = CompanionConfig::new(&self.output, &self.checklists, &self.repo_root)
            .with_initial_session(Some(SESSION_ID.to_owned()));
        let mut app = CompanionApp::new(config);
        app.set_checklist_choice(PROBE);
        app.try_open_selected_run().expect("open synthetic run");
        app.navigate_to_step(STEP_ID).expect("select capture step");
        // Keep correlation independent of the wall clock used by the app's
        // normal navigation action.
        let run = app.active_run_mut().expect("active run");
        run.record.navigation_history.clear();
        run.record
            .navigation_history
            .push(NavigationEntry::new(STARTED_AT, STEP_ID));
        app
    }
}

const CHECKLIST_TOML: &str = r#"schema = 2
name = "watch_probe"
version = 1
title = "Screenshot watch fixture"
probes = ["watch_probe"]
source = "docs/testing/probe-sessions.md#1-inventory_layout"

[selectors.snapshot]
label = "Snapshot"
kind = "observation"
probe = "watch_probe"
group = "none"
id_pointer = "/data/snapshot"
context_pointers = ["/data/snapshot"]

[[selectors.snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[[steps]]
id = "capture"
order = 100
phase = "procedure"
title = "Capture the grid"
instruction = "Press the synthetic snapshot key and take a screenshot."
next_action = "Attach the screenshot to the snapshot."
source = "docs/testing/probe-sessions.md#1-inventory_layout"

[[steps.screenshots]]
id = "grid"
prompt = "Capture the grid."
association = "snapshot"
required = false
"#;

fn header_line() -> String {
    let record = iss_logic::session_log::Record {
        seq: 0,
        t: STARTED_AT.to_owned(),
        probe: "session".to_owned(),
        body: iss_logic::session_log::RecordBody::Header {
            schema: 1,
            session_id: SESSION_ID.to_owned(),
            game_build: "187408".to_owned(),
            nmspy: "187080.0".to_owned(),
            pymhf: "0.2.5".to_owned(),
            build_mismatch: false,
            probes: vec![PROBE.to_owned()],
            started_at: STARTED_AT.to_owned(),
        },
    };
    let mut line = serde_json::to_string(&record).expect("header JSON");
    line.push('\n');
    line
}

fn observation_line() -> String {
    let record = iss_logic::session_log::Record {
        seq: 1,
        t: OBSERVED_AT.to_owned(),
        probe: PROBE.to_owned(),
        body: iss_logic::session_log::RecordBody::Observation {
            data: Map::from_iter([
                ("record".to_owned(), json!("snapshot-complete")),
                ("snapshot".to_owned(), json!(1)),
            ]),
            layout_unverified: Some(false),
            thread: None,
            on_game_thread: None,
            marker: None,
        },
    };
    let mut line = serde_json::to_string(&record).expect("observation JSON");
    line.push('\n');
    line
}

#[test]
#[allow(clippy::too_many_lines)]
fn one_click_attach_copies_bytes_and_metadata_without_opening_a_folder() {
    let fixture = AppFixture::new();
    let steam_shots = fixture
        .source_root
        .join("Steam")
        .join("userdata")
        .join("123")
        .join("760")
        .join("remote")
        .join("275850")
        .join("screenshots");
    make_dir(&steam_shots);
    let source_path = steam_shots.join("capture.png");
    let bytes = png_bytes();
    fs::write(&source_path, &bytes).expect("source image");
    let capture_ms = SESSION_START_MS + 120_000;
    set_known_times(&source_path, UNIX_EPOCH + Duration::from_millis(capture_ms));
    let source_before = hash_tree(&fixture.source_root);

    let mut app = fixture.app();
    let runner = Arc::new(TestProcessRunner::new());
    app.set_shared_process_runner(runner.clone())
        .expect("inject process runner");
    let lister = TestScreenshotLister::new().with_listing(&steam_shots, Vec::new());
    app.set_screenshot_lister(lister.clone());
    app.add_screenshot_source(&steam_shots, ScreenshotSourceKind::Steam)
        .expect("configure synthetic Steam source");

    let now = Instant::now();
    app.poll_screenshot_watch_at(now, SESSION_START_MS);
    lister.set_listing(
        &steam_shots,
        [meta(
            "capture.png",
            capture_ms,
            u64::try_from(bytes.len()).expect("length"),
            capture_ms,
        )],
    );
    app.poll_screenshot_watch_at(now + WATCH_INTERVAL, SESSION_START_MS + 1_000);
    app.poll_screenshot_watch_at(now + WATCH_INTERVAL * 2, SESSION_START_MS + 2_000);

    let candidate = app
        .screenshot_candidates()
        .into_iter()
        .find(|candidate| candidate.file_name() == "capture.png")
        .expect("unique tray candidate");
    assert!(candidate.attach_ready());
    assert_eq!(candidate.suggested_step.as_deref(), Some(STEP_ID));
    assert_eq!(candidate.suggested_prompt_id.as_deref(), Some("grid"));
    let expected_source_meta = candidate.source_meta();
    let candidate_id = candidate.id.clone();
    assert!(
        runner.opened_folders().is_empty(),
        "watching and tray suggestions must not open Explorer"
    );

    app.attach_screenshot_candidate(&candidate_id)
        .expect("one-click attach");

    let run = &app.active_run().expect("active run").record;
    let evidence = run
        .step(STEP_ID)
        .expect("capture step")
        .screenshots
        .first()
        .expect("copied screenshot evidence");
    let evidence_id = evidence.id.clone();
    assert_eq!(evidence.byte_length, bytes.len() as u64);
    assert_eq!(evidence.source, "capture.png");
    assert_eq!(evidence.screenshot_source, Some(expected_source_meta));
    let destination = fixture
        .output
        .join(SESSION_ID)
        .join(&evidence.relative_path);
    assert_eq!(
        fs::read(&destination).expect("copied evidence"),
        bytes,
        "one-click attach copies the original bytes"
    );

    let history = app.screenshot_candidate_history();
    let attached = history
        .iter()
        .find(|candidate| candidate.id == candidate_id)
        .expect("attached history");
    assert_eq!(attached.status, CandidateStatus::Attached);
    assert_eq!(
        attached.attached_evidence_id.as_deref(),
        Some(evidence_id.as_str())
    );
    assert_eq!(
        hash_tree(&fixture.source_root),
        source_before,
        "polling and attaching never modify originals"
    );
    assert!(
        runner.opened_folders().is_empty(),
        "attach must not open Explorer automatically"
    );

    app.open_screenshot_source_folder(&steam_shots)
        .expect("explicit user folder open");
    assert_eq!(
        runner.opened_folders(),
        vec![steam_shots.to_string_lossy().into_owned()],
        "only the explicit user action reaches the process runner"
    );
    assert_eq!(hash_tree(&fixture.source_root), source_before);
}
