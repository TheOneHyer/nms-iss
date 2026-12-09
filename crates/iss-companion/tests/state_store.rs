//! Integration tests for the Workbench state store.
//!
//! Every fixture lives under a fresh `tempfile::TempDir`: a synthetic
//! repository root, its `.iss/workbench/` state directory, and a synthetic
//! `Session_Directory`. The tests never touch the real repository state, game,
//! saves, backups, Probe output, or `probes/.venv`.
//!
//! They cover atomic replacement (including a failed replace that preserves
//! the previous complete file), malformed-settings fallback without
//! modifying the stored bytes, unauthorized-path refusal, and the
//! byte-preserving Pipeline record copy plus its transfer note.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use iss_companion::safety::{SafetyRoots, SessionPaths};
use iss_companion::state_store::{
    PipelineTransferNote, RUN_PIPELINE_DIRECTORY, RUN_PIPELINE_RECORD_FILE, StateStoreError,
    TRANSFER_NOTE_SCHEMA, WorkbenchStateStore,
};
use iss_companion::{AtomicReplace, PlatformAtomicReplace};
use iss_logic::companion_checklist::{DefinitionId, sha256_hex};
use iss_logic::companion_run::{PipelineRecordReference, RunRecord};
use iss_logic::workbench_pipeline::{PIPELINE_RECORD_SCHEMA, PipelineRecord};
use iss_logic::workbench_state::{LogPlacement, LogViewerSettings, WorkbenchSettings};
use iss_logic::workbench_theme::Theme;

mod reparse_fixture;

#[cfg(windows)]
use reparse_fixture::create_directory_link;

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const RUN_ID: &str = "20261206T151000.123Z-1234-0";
const CREATED_AT: &str = "2026-12-06T15:10:00.123Z";
const AT: &str = "2026-12-08T10:00:00Z";

struct Fixture {
    _temp: tempfile::TempDir,
    repo: PathBuf,
    output: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp Workbench state fixture");
        let repo = temp.path().join("repo");
        let output = temp.path().join("output");
        let session = output.join(SESSION_ID);
        fs::create_dir_all(&repo).expect("repository root");
        fs::create_dir_all(&session).expect("session directory");
        Self {
            _temp: temp,
            repo,
            output,
        }
    }

    fn store(&self) -> WorkbenchStateStore {
        WorkbenchStateStore::open(&self.repo, &[]).expect("open state store")
    }

    fn session_paths(&self) -> SessionPaths {
        SessionPaths::new(
            &self.output,
            SESSION_ID,
            &SafetyRoots::from_roots(&[], None),
        )
        .expect("session paths")
    }

    fn state_directory(&self) -> PathBuf {
        self.repo.join(".iss").join("workbench")
    }

    fn settings_path(&self) -> PathBuf {
        self.state_directory().join("settings.json")
    }
}

fn sample_pipeline() -> PipelineRecord {
    let mut record = PipelineRecord::new(
        "pipeline-1",
        "inventory_layout",
        "pipelines/pipeline-1-output",
        AT,
    );
    record.allow_build_mismatch = true;
    record.append_attempt(iss_logic::workbench_pipeline::Attempt::passed(
        iss_logic::workbench_pipeline::PipelineStep::Check,
    ));
    record
}

fn sample_run_record() -> RunRecord {
    RunRecord::new(
        RUN_ID,
        SESSION_ID,
        DefinitionId {
            name: "inventory_layout".to_owned(),
            version: 2,
            schema: 2,
            sha256: "a".repeat(64),
        },
        "inventory_layout",
        "test",
        CREATED_AT,
    )
}

#[derive(Debug)]
struct FailingReplace;

impl AtomicReplace for FailingReplace {
    fn replace(&self, _source: &Path, _destination: &Path) -> io::Result<()> {
        Err(io::Error::other("injected replace failure"))
    }
}

#[test]
fn settings_are_replaced_atomically_and_malformed_bytes_are_preserved() {
    let fixture = Fixture::new();
    let store = fixture.store();

    let first = WorkbenchSettings::default();
    let first_receipt = store.save_settings(&first).expect("first save");
    assert_eq!(first_receipt.path, store.settings_path());
    assert!(!fixture.settings_path().with_extension("json.tmp").exists());

    let second = WorkbenchSettings {
        theme: Theme::Light,
        text_size_percent: 150,
        spacing: iss_logic::workbench_state::Spacing::Wide,
        log_viewer: LogViewerSettings {
            placement: LogPlacement::Bottom,
            size_percent: 55,
        },
        ..WorkbenchSettings::default()
    };
    let _ = store.save_settings(&second).expect("replacement save");

    let bytes = fs::read(fixture.settings_path()).expect("stored settings");
    let loaded = store.load_settings().expect("load settings");
    assert!(loaded.existed);
    assert!(!loaded.used_defaults());
    assert_eq!(loaded.settings(), &second);
    assert_eq!(
        serde_json::from_slice::<WorkbenchSettings>(&bytes).expect("complete JSON"),
        second
    );

    let malformed = b"{ this is not complete settings JSON";
    fs::write(fixture.settings_path(), malformed).expect("malformed fixture");
    let loaded = store
        .load_settings()
        .expect("malformed settings use defaults");
    assert!(loaded.existed);
    assert!(loaded.used_defaults());
    assert_eq!(loaded.settings(), &WorkbenchSettings::default());
    assert!(loaded.error().is_some_and(|error| !error.is_empty()));
    assert_eq!(
        fs::read(fixture.settings_path()).expect("malformed bytes remain"),
        malformed
    );
}

#[test]
fn a_failed_replace_keeps_the_previous_complete_file_and_a_retry_succeeds() {
    let fixture = Fixture::new();
    let store = fixture.store();

    let original = WorkbenchSettings::default();
    let _ = store.save_settings(&original).expect("original save");
    let original_bytes = fs::read(fixture.settings_path()).expect("original bytes");

    let replacement = WorkbenchSettings {
        theme: Theme::Light,
        ..WorkbenchSettings::default()
    };
    let failing = fixture.store().with_replacer(FailingReplace);
    let error = failing
        .save_settings(&replacement)
        .expect_err("injected replace failure");
    assert!(matches!(
        error,
        StateStoreError::Io {
            action: "atomically replace Workbench state",
            ..
        }
    ));
    assert_eq!(
        fs::read(fixture.settings_path()).expect("old file survives"),
        original_bytes
    );

    // The interrupted temp file is preserved, so the retry uses a fresh
    // exclusive temporary name and then replaces the destination.
    let temp_artifacts: Vec<_> = fs::read_dir(fixture.state_directory())
        .expect("state directory")
        .map(|entry| entry.expect("entry").file_name())
        .filter(|name| name.to_string_lossy().contains(".tmp"))
        .collect();
    assert_eq!(temp_artifacts.len(), 1);

    let retry = fixture.store().with_replacer(PlatformAtomicReplace);
    let _ = retry.save_settings(&replacement).expect("retry save");
    let loaded = retry.load_settings().expect("load replacement");
    assert_eq!(loaded.settings(), &replacement);
}

#[test]
fn unauthorized_paths_and_unsafe_pipeline_ids_are_refused_without_writes() {
    let fixture = Fixture::new();
    let store = fixture.store();

    let outside = fixture.repo.join("outside.json");
    let error = store
        .authorize_write_path(&outside)
        .expect_err("outside state directory");
    assert!(
        matches!(
            error,
            StateStoreError::StatePath(ref error)
                if error.check() == iss_logic::workbench_state::StatePathCheck::Containment
        ),
        "{error:?}"
    );
    assert!(!outside.exists());

    let protected_name = fixture
        .state_directory()
        .join("HelloGames")
        .join("settings.json");
    let error = store
        .authorize_write_path(&protected_name)
        .expect_err("protected name pattern");
    assert!(
        matches!(
            error,
            StateStoreError::StatePath(ref error)
                if error.check() == iss_logic::workbench_state::StatePathCheck::ProtectedRoot
        ),
        "{error:?}"
    );

    let repo_text = fixture.repo.to_string_lossy().into_owned();
    let error = WorkbenchStateStore::open(&fixture.repo, &[repo_text.as_str()])
        .expect_err("state directory under a protected repository root");
    assert!(
        matches!(
            error,
            StateStoreError::StatePath(ref error)
                if error.check() == iss_logic::workbench_state::StatePathCheck::ProtectedRoot
        ),
        "{error:?}"
    );

    for bad_id in ["", "..\\escape", "bad/id", "bad:id", "trailing."] {
        let error = store
            .pipeline_record_path(bad_id)
            .expect_err("unsafe Pipeline id");
        assert!(
            matches!(error, StateStoreError::InvalidPipelineId { .. }),
            "{bad_id:?}: {error:?}"
        );
    }
    assert!(!fixture.repo.join("escape").exists());
}

#[test]
fn pipeline_records_round_trip_and_copy_preserves_original_bytes() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let record = sample_pipeline();
    assert_eq!(record.schema, PIPELINE_RECORD_SCHEMA);

    let receipt = store.save_pipeline_record(&record).expect("save Pipeline");
    let source_path = receipt.path.clone();
    let original_bytes = fs::read(&source_path).expect("original Pipeline bytes");
    assert_eq!(
        store
            .load_pipeline_record("pipeline-1")
            .expect("load Pipeline")
            .as_ref(),
        Some(&record)
    );
    assert!(
        store
            .load_pipeline_record("missing")
            .expect("missing")
            .is_none()
    );

    let paths = fixture.session_paths();
    let mut run_record = sample_run_record();
    let transfer = store
        .copy_pipeline_to_run_record("pipeline-1", &paths, &mut run_record)
        .expect("copy Pipeline into run");

    let copied_bytes = fs::read(&transfer.copy_path).expect("copied Pipeline bytes");
    assert_eq!(copied_bytes, original_bytes);
    assert_eq!(
        fs::read(&source_path).expect("source after copy"),
        original_bytes,
        "the state-directory original must not be rewritten"
    );
    assert_eq!(transfer.sha256, sha256_hex(&original_bytes));

    let expected_reference = PipelineRecordReference {
        path: format!("{RUN_PIPELINE_DIRECTORY}/{RUN_PIPELINE_RECORD_FILE}"),
        sha256: sha256_hex(&original_bytes),
    };
    assert_eq!(transfer.record_reference(), expected_reference);
    assert_eq!(
        run_record
            .pipeline
            .as_ref()
            .and_then(|summary| summary.record.as_ref()),
        Some(&expected_reference)
    );
    assert_eq!(
        run_record
            .pipeline
            .as_ref()
            .map(|summary| summary.probe.as_str()),
        Some("inventory_layout")
    );

    let note_bytes = fs::read(&transfer.transfer_note_path).expect("transfer note");
    let note: PipelineTransferNote =
        serde_json::from_slice(&note_bytes).expect("transfer note JSON");
    assert_eq!(note.schema, TRANSFER_NOTE_SCHEMA);
    assert_eq!(note.pipeline_id, "pipeline-1");
    assert_eq!(note.session_id, SESSION_ID);
    assert_eq!(note.run_id, RUN_ID);
    assert_eq!(note.path, expected_reference.path);
    assert_eq!(note.sha256, expected_reference.sha256);

    // The transfer note is not a Pipeline record and must not appear in the
    // not-yet-attached listing.
    let listed = store.list_pipeline_records().expect("list Pipelines");
    assert_eq!(listed, vec![record]);
}

#[cfg(windows)]
#[test]
fn a_reparse_point_pipeline_directory_is_refused_before_writing() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let _ = store
        .save_settings(&WorkbenchSettings::default())
        .expect("create state directory");

    let outside = fixture.repo.join("outside-target");
    fs::create_dir_all(&outside).expect("outside target");
    let pipelines = store.pipelines_directory();
    if !create_directory_link(&pipelines, &outside) {
        // The fixture cannot create a reparse point in this environment.
        return;
    }

    let error = store
        .save_pipeline_record(&sample_pipeline())
        .expect_err("reparse ancestor must be refused");
    assert!(
        matches!(
            error,
            StateStoreError::StatePath(ref error)
                if error.check() == iss_logic::workbench_state::StatePathCheck::ReparsePoint
        ),
        "{error:?}"
    );
    assert!(
        fs::read_dir(&outside)
            .expect("outside target listing")
            .next()
            .is_none(),
        "no Pipeline bytes may be written through the reparse point"
    );
}

#[test]
fn missing_state_directory_is_not_created_by_reads() {
    let fixture = Fixture::new();
    let store = fixture.store();

    let loaded = store.load_settings().expect("missing settings");
    assert!(!loaded.existed);
    assert_eq!(loaded.settings(), &WorkbenchSettings::default());
    assert_eq!(
        store.list_pipeline_records().expect("empty list"),
        Vec::<PipelineRecord>::new()
    );
    assert!(!fixture.state_directory().exists());
}
