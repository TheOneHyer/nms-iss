//! Integration tests for the real durable `Run_Record` store.
//!
//! Every fixture lives in a fresh `tempfile::TempDir`. The tests use the real
//! filesystem for current, temporary, recovery, and session files, and inject
//! failures through `RunStoreIo`/`AtomicReplace` for serialization, temp
//! create, write, flush, sync, close, replace, and read boundaries. They never
//! touch the game, saves, backup folders, or `probes/.venv`.
//!
//! Covers Requirements 10.5, 10.6, 10.7, 10.8, 10.9, 15.6, 15.7, and 17.9.
//! Screenshot *import* behavior is covered by task 9.4; this suite only uses
//! screenshot references that already belong to a `Run_Record`.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use iss_companion::safety::{SafetyRoots, SessionPaths};
use iss_companion::{
    AtomicReplace, CurrentRecord, FsRunStoreIo, PlatformAtomicReplace, RunStore, RunStoreError,
    RunStoreIo, RunTimestamp, TempFileWriter, TempInspection, merge_resume,
};
use iss_logic::companion_checklist::DefinitionId;
use iss_logic::companion_run::{
    Annotation, Anomaly, CompletionStatus, CrossCheckRecord, Gap, GapKind, ObservationRecordRef,
    ObservationReference, PreservedFileKind, Provenance, RUN_RECORD_FILE, RUN_RECORD_TEMP_FILE,
    RecoveryError, RunRecord, SaveStatus, ScreenshotEvidence, ScreenshotFormat, StepRun,
    TempFileState, WriteStage,
};
use serde_json::json;

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const RUN_ID: &str = "20261206T151000.123Z-1234-0";
const OTHER_RUN_ID: &str = "20261206T151000.123Z-1234-1";
const CREATED_AT: &str = "2026-12-06T15:10:00.123Z";
const OLD_EDIT_AT: &str = "2026-12-06T15:12:00.000Z";
const NEW_EDIT_AT: &str = "2026-12-06T15:20:00.000Z";
const FIXED_MS: u64 = 1_796_569_800_123;

struct Fixture {
    _temp: tempfile::TempDir,
    paths: SessionPaths,
    session_inputs: Vec<(PathBuf, Vec<u8>)>,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp output root");
        let output = temp.path().join("output");
        let session = output.join(SESSION_ID);
        fs::create_dir_all(&session).expect("session directory");
        let metadata_path = session.join("session.json");
        let log_path = session.join("session.jsonl");
        fs::write(
            &metadata_path,
            br#"{"schema":1,"session_id":"20261206T150000Z-3fa2","probes":["inventory_layout"]}"#,
        )
        .expect("session metadata fixture");
        fs::write(&log_path, b"{\"seq\":0,\"probe\":\"session\"}\n").expect("session log fixture");
        let session_inputs = vec![
            (
                metadata_path.clone(),
                fs::read(&metadata_path).expect("metadata bytes"),
            ),
            (log_path.clone(), fs::read(&log_path).expect("log bytes")),
        ];
        let paths = SessionPaths::new(&output, SESSION_ID, &SafetyRoots::from_roots(&[], None))
            .expect("valid session paths");
        Self {
            _temp: temp,
            paths,
            session_inputs,
        }
    }

    fn store(&self) -> RunStore {
        self.store_with_io(FsRunStoreIo::default())
    }

    fn store_with_io(&self, io_layer: impl RunStoreIo + 'static) -> RunStore {
        RunStore::with_sources(
            self.paths.clone(),
            RUN_ID,
            || RunTimestamp::from_unix_ms(FIXED_MS),
            io_layer,
        )
        .expect("run store")
    }

    fn other_store(&self) -> RunStore {
        RunStore::with_sources(
            self.paths.clone(),
            OTHER_RUN_ID,
            || RunTimestamp::from_unix_ms(FIXED_MS),
            FsRunStoreIo::default(),
        )
        .expect("other run store")
    }

    fn assert_session_inputs_unchanged(&self) {
        for (path, expected) in &self.session_inputs {
            assert_eq!(
                &fs::read(path).expect("session input still readable"),
                expected,
                "{} must stay unchanged",
                path.display()
            );
        }
    }
}

fn definition() -> DefinitionId {
    DefinitionId {
        name: "inventory_layout".to_owned(),
        version: 1,
        schema: 1,
        sha256: "a".repeat(64),
    }
}

fn reference() -> ObservationReference {
    ObservationReference::new(
        SESSION_ID,
        "inventory_snapshot",
        "inventory_layout",
        "observation",
    )
    .with_record(ObservationRecordRef::new(42, 43, "2026-12-06T15:02:03.456Z").with_id(json!(3)))
}

fn record() -> RunRecord {
    let mut record = RunRecord::new(
        RUN_ID,
        SESSION_ID,
        definition(),
        "inventory_layout",
        "0.1.0",
        CREATED_AT,
    );
    let mut step = StepRun::new("stable-world");
    step.status = CompletionStatus::InProgress;
    step.set_field(
        "exosuit.columns",
        json!(10),
        Provenance::User,
        OLD_EDIT_AT,
        None,
    );
    step.set_notes(OLD_EDIT_AT, "old note".to_owned(), None);
    step.add_annotation(Annotation::new(
        "a-1".to_owned(),
        "Stable-world F6".to_owned(),
        reference(),
    ));
    record.current_step.clone_from(&step.step_id);
    record.steps.push(step);
    record
}

fn changed_record(old: &RunRecord) -> RunRecord {
    let mut new = old.clone();
    new.touch(NEW_EDIT_AT);
    let step = new.step_mut("stable-world").expect("step");
    step.set_field(
        "exosuit.columns",
        json!(11),
        Provenance::User,
        NEW_EDIT_AT,
        Some("recount".to_owned()),
    );
    step.set_notes(
        NEW_EDIT_AT,
        "new note".to_owned(),
        Some("clarification".to_owned()),
    );
    new
}

fn read_record(path: &Path) -> RunRecord {
    RunRecord::parse(&fs::read_to_string(path).expect("record text")).expect("valid record")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Serialize,
    Create,
    Write,
    Flush,
    Sync,
    Close,
    Replace,
    ReadCurrent,
}

struct FaultIo {
    fault: Fault,
    inner: FsRunStoreIo,
}

impl FaultIo {
    fn new(fault: Fault) -> Self {
        Self {
            fault,
            inner: FsRunStoreIo::default(),
        }
    }
}

impl RunStoreIo for FaultIo {
    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        self.inner.create_dir_all(path)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        if self.fault == Fault::ReadCurrent
            && path.file_name().and_then(|name| name.to_str()) == Some(RUN_RECORD_FILE)
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected current-record read failure",
            ));
        }
        self.inner.read(path)
    }

    fn create_exclusive(&self, path: &Path) -> io::Result<Box<dyn TempFileWriter>> {
        if self.fault == Fault::Create {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected temp-create failure",
            ));
        }
        let inner = self.inner.create_exclusive(path)?;
        if matches!(
            self.fault,
            Fault::Write | Fault::Flush | Fault::Sync | Fault::Close
        ) {
            Ok(Box::new(FaultWriter {
                inner,
                fault: self.fault,
                wrote_partial: false,
            }))
        } else {
            Ok(inner)
        }
    }

    fn serialize_record(&self, record: &RunRecord) -> Result<Vec<u8>, String> {
        if self.fault == Fault::Serialize {
            return Err("injected serialization failure".to_owned());
        }
        record
            .to_json()
            .map(String::into_bytes)
            .map_err(|error| error.to_string())
    }

    fn replace(&self, source: &Path, destination: &Path) -> io::Result<()> {
        if self.fault == Fault::Replace {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected replace failure",
            ));
        }
        self.inner.replace(source, destination)
    }
}

struct FaultWriter {
    inner: Box<dyn TempFileWriter>,
    fault: Fault,
    wrote_partial: bool,
}

impl Write for FaultWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.fault == Fault::Write {
            if !self.wrote_partial {
                self.wrote_partial = true;
                let prefix_len = buffer.len().min(11);
                self.inner.write_all(&buffer[..prefix_len])?;
            }
            return Err(io::Error::other("injected write failure"));
        }
        self.inner.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.fault == Fault::Flush {
            self.inner.flush()?;
            return Err(io::Error::other("injected flush failure"));
        }
        self.inner.flush()
    }
}

impl TempFileWriter for FaultWriter {
    fn sync_all(&mut self) -> io::Result<()> {
        if self.fault == Fault::Sync {
            self.inner.sync_all()?;
            return Err(io::Error::other("injected sync failure"));
        }
        self.inner.sync_all()
    }

    fn close(self: Box<Self>) -> io::Result<()> {
        if self.fault == Fault::Close {
            return Err(io::Error::other("injected close failure"));
        }
        let this = *self;
        this.inner.close()
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn interruption_at_every_write_stage_keeps_old_record_and_allows_retry() {
    let cases = [
        (
            Fault::Serialize,
            WriteStage::Serialize,
            false,
            false,
            TempFileState::Absent,
        ),
        (
            Fault::Create,
            WriteStage::Write,
            true,
            false,
            TempFileState::Partial,
        ),
        (
            Fault::Write,
            WriteStage::Write,
            true,
            true,
            TempFileState::Partial,
        ),
        (
            Fault::Flush,
            WriteStage::Flush,
            true,
            true,
            TempFileState::Complete,
        ),
        (
            Fault::Sync,
            WriteStage::Flush,
            true,
            true,
            TempFileState::Complete,
        ),
        (
            Fault::Close,
            WriteStage::Flush,
            true,
            true,
            TempFileState::Complete,
        ),
        (
            Fault::Replace,
            WriteStage::Replace,
            true,
            true,
            TempFileState::Complete,
        ),
    ];

    for (fault, expected_stage, has_temp_path, temp_exists, expected_temp_state) in cases {
        let fixture = Fixture::new();
        let store = fixture.store();
        let old = record();
        assert!(store.save(&old).is_saved(), "{fault:?}: old save");
        let old_bytes = fs::read(store.run_paths().record_path()).expect("old bytes");
        let new = changed_record(&old);

        let failing = fixture.store_with_io(FaultIo::new(fault));
        let outcome = failing.save(&new);
        let label = format!("{fault:?}");

        assert!(outcome.is_unsaved(), "{label}");
        assert!(!outcome.is_saved(), "{label}");
        assert_eq!(outcome.status(), SaveStatus::Unsaved, "{label}");
        assert_eq!(outcome.failed_stage(), Some(expected_stage), "{label}");
        assert_eq!(outcome.current_record(), Some(&old), "{label}");
        assert_eq!(outcome.in_memory(), &new, "{label}");
        assert_eq!(outcome.temp_file(), expected_temp_state, "{label}");
        assert!(outcome.saved_at.is_none(), "{label}: no early save time");
        assert!(outcome.unsaved_reason().is_some(), "{label}");
        assert_eq!(
            fs::read(failing.run_paths().record_path()).expect("old current"),
            old_bytes,
            "{label}: old complete record must remain current"
        );

        let preserved_temp = if has_temp_path {
            let temp_path = outcome.temp_path.as_ref().expect("temp path named");
            assert_eq!(temp_path.exists(), temp_exists, "{label}: temp existence");
            temp_exists.then(|| {
                let bytes = fs::read(temp_path).expect("interrupted temp bytes");
                if expected_temp_state == TempFileState::Complete {
                    assert_eq!(
                        bytes,
                        new.to_json().expect("new json").into_bytes(),
                        "{label}: complete interrupted temp"
                    );
                } else {
                    assert!(
                        bytes.len() < new.to_json().expect("new json").len(),
                        "{label}: partial temp must not be presented as complete"
                    );
                }
                (temp_path.clone(), bytes)
            })
        } else {
            assert!(outcome.temp_path.is_none(), "{label}");
            None
        };

        let retry = fixture.store();
        let retried = retry.save(outcome.in_memory());
        assert!(
            retried.is_saved(),
            "{label}: {:?}",
            retried.unsaved_reason()
        );
        assert!(retried.saved_at.is_some(), "{label}");
        assert_eq!(retried.temp_file(), TempFileState::Removed, "{label}");
        assert_eq!(
            read_record(&retry.run_paths().record_path()),
            new,
            "{label}: retry must make the in-memory record current"
        );
        if let Some((temp_path, bytes)) = preserved_temp {
            assert_eq!(
                fs::read(&temp_path).expect("preserved interrupted temp"),
                bytes,
                "{label}: retry must not overwrite interrupted temp evidence"
            );
        }
        fixture.assert_session_inputs_unchanged();
    }
}

#[test]
fn retry_does_not_report_saved_before_replace_succeeds() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let old = record();
    assert!(store.save(&old).is_saved());
    let new = changed_record(&old);

    let replace_calls = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&replace_calls);
    let retrying = RunStore::with_sources(
        fixture.paths.clone(),
        RUN_ID,
        || RunTimestamp::from_unix_ms(FIXED_MS),
        FsRunStoreIo::new(move |source: &Path, destination: &Path| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(io::Error::other("injected first replace failure"))
            } else {
                PlatformAtomicReplace.replace(source, destination)
            }
        }),
    )
    .expect("retry store");

    let first = retrying.save(&new);
    assert!(first.is_unsaved());
    assert_eq!(first.failed_stage(), Some(WriteStage::Replace));
    assert!(first.saved_at.is_none(), "no success before replace");
    assert_eq!(first.current_record(), Some(&old));
    assert_eq!(first.in_memory(), &new);
    assert_eq!(replace_calls.load(Ordering::SeqCst), 1);
    let interrupted = first.temp_path.expect("interrupted temp");
    let interrupted_bytes = fs::read(&interrupted).expect("interrupted bytes");

    let second = retrying.save(&new);
    assert!(second.is_saved(), "{:?}", second.unsaved_reason());
    assert!(second.saved_at.is_some());
    assert_eq!(second.current_record(), Some(&new));
    assert_eq!(replace_calls.load(Ordering::SeqCst), 2);
    assert_eq!(read_record(&retrying.run_paths().record_path()), new);
    assert_eq!(
        fs::read(&interrupted).expect("preserved interrupted temp"),
        interrupted_bytes,
        "the successful retry must use a fresh temp name"
    );
    fixture.assert_session_inputs_unchanged();
}

#[test]
fn malformed_current_and_temp_are_preserved_and_recovery_needs_confirmation() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let old = record();
    assert!(store.save(&old).is_saved());
    let old_json = old.to_json().expect("old json");
    let current_path = store.run_paths().record_path();
    let temp_path = store.run_paths().temp_path();
    let damaged_current = format!("{old_json}\n{{\"trailing\":");
    let damaged_temp = b"{\"schema\":1".to_vec();
    fs::write(&current_path, &damaged_current).expect("damaged current");
    fs::write(&temp_path, &damaged_temp).expect("damaged temp");

    let mut loaded = store.load().expect("load damaged artifacts");
    let CurrentRecord::Malformed(damaged) = &loaded.current else {
        panic!("expected malformed current record");
    };
    assert_eq!(
        damaged
            .recoverable_range
            .as_ref()
            .expect("recoverable range")
            .start_line,
        1
    );
    assert_eq!(damaged.recoverable_record.as_ref(), Some(&old));
    assert_eq!(loaded.temp_files.len(), 1);
    assert!(matches!(
        loaded.temp_files[0].inspection,
        TempInspection::Malformed { .. }
    ));
    assert!(loaded.recovery_plan.requires_confirmation());
    assert!(
        loaded
            .recovery_plan
            .preserved(PreservedFileKind::MalformedRecord)
            .is_some()
    );
    assert!(
        loaded
            .recovery_plan
            .preserved(PreservedFileKind::InterruptedTemp)
            .is_some()
    );

    let new = changed_record(&old);
    let save = store.save(&new);
    assert!(save.is_unsaved());
    assert!(matches!(
        save.error,
        Some(RunStoreError::RecoveryRequired { .. })
    ));
    assert!(save.saved_at.is_none());
    assert_eq!(
        fs::read(&current_path).expect("current preserved"),
        damaged_current.as_bytes()
    );
    assert_eq!(fs::read(&temp_path).expect("temp preserved"), damaged_temp);

    let unconfirmed = store
        .recover(&loaded.recovery_plan, &new)
        .expect_err("unconfirmed recovery");
    assert_eq!(
        unconfirmed,
        RunStoreError::Recovery(RecoveryError::ConfirmationRequired)
    );
    assert_eq!(
        fs::read(&current_path).expect("current preserved"),
        damaged_current.as_bytes()
    );
    assert_eq!(fs::read(&temp_path).expect("temp preserved"), damaged_temp);

    loaded.recovery_plan.confirm();
    let recovered = store
        .recover(&loaded.recovery_plan, &new)
        .expect("confirmed recovery");
    assert!(recovered.is_saved(), "{:?}", recovered.error);
    assert!(recovered.saved_at.is_some());
    assert_eq!(recovered.preserved_files.len(), 2);
    assert_eq!(read_record(&recovered.recovery_path), new);
    assert_eq!(
        fs::read(&current_path).expect("current preserved"),
        damaged_current.as_bytes(),
        "recovery must not replace the damaged current file"
    );
    assert_eq!(
        fs::read(&temp_path).expect("temp preserved"),
        damaged_temp,
        "recovery must not delete or overwrite the interrupted temp"
    );
    assert!(
        matches!(store.resume(), Err(RunStoreError::RecoveryRequired { .. })),
        "the damaged current file must not be silently replaced"
    );
    let resumed = store
        .resume_from(recovered.in_memory().clone())
        .expect("explicit recovery resume");
    assert_eq!(resumed.record, new);
    fixture.assert_session_inputs_unchanged();
}

#[test]
fn complete_interrupted_temp_is_recoverable_only_after_confirmation() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let damaged_current = b"{broken".to_vec();
    let new = changed_record(&record());
    let complete_temp = new.to_json().expect("new json").into_bytes();
    let current_path = store.run_paths().record_path();
    let temp_path = store.run_paths().temp_path();
    fs::create_dir_all(store.run_paths().run_dir()).expect("run directory");
    fs::write(&current_path, &damaged_current).expect("damaged current");
    fs::write(&temp_path, &complete_temp).expect("complete interrupted temp");

    let mut loaded = store.load().expect("load");
    assert!(loaded.recoverable_record().is_some());
    assert!(matches!(
        loaded.temp_files[0].inspection,
        TempInspection::Valid(_)
    ));
    assert!(loaded.recovery_plan.recoverable_range.is_some());
    assert!(loaded.recovery_plan.requires_confirmation());
    let error = store
        .recover_with_loaded(&loaded)
        .expect_err("unconfirmed recovery");
    assert_eq!(
        error,
        RunStoreError::Recovery(RecoveryError::ConfirmationRequired)
    );

    loaded.recovery_plan.confirm();
    let recovered = store
        .recover_with_loaded(&loaded)
        .expect("confirmed recovery");
    assert!(recovered.is_saved(), "{:?}", recovered.error);
    assert_eq!(read_record(&recovered.recovery_path), new);
    assert_eq!(
        fs::read(&current_path).expect("current preserved"),
        damaged_current
    );
    assert_eq!(fs::read(&temp_path).expect("temp preserved"), complete_temp);
    fixture.assert_session_inputs_unchanged();
}

#[test]
fn valid_current_with_leftover_temps_saves_without_touching_interrupted_files() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let old = record();
    assert!(store.save(&old).is_saved());
    let new = changed_record(&old);
    let run_dir = store.run_paths().run_dir();
    let canonical_temp = store.run_paths().temp_path();
    let alternate_temp = run_dir.join(format!("{RUN_RECORD_TEMP_FILE}.interrupted"));
    let canonical_bytes = b"partial canonical temp".to_vec();
    let alternate_bytes = b"complete alternate temp".to_vec();
    fs::write(&canonical_temp, &canonical_bytes).expect("canonical temp");
    fs::write(&alternate_temp, &alternate_bytes).expect("alternate temp");

    let loaded = store.load().expect("load");
    assert!(matches!(loaded.current, CurrentRecord::Valid(_)));
    assert_eq!(loaded.temp_files.len(), 2);
    assert!(loaded.recovery_plan.requires_confirmation());

    let saved = store.save(&new);
    assert!(saved.is_saved(), "{:?}", saved.unsaved_reason());
    assert_eq!(saved.current_record(), Some(&new));
    assert!(saved.saved_at.is_some());
    assert_eq!(saved.temp_file(), TempFileState::Removed);
    let recovery_plan = saved.recovery_plan.expect("leftover evidence reported");
    assert!(recovery_plan.requires_confirmation());
    assert_eq!(read_record(&store.run_paths().record_path()), new);
    assert_eq!(
        fs::read(&canonical_temp).expect("canonical temp preserved"),
        canonical_bytes
    );
    assert_eq!(
        fs::read(&alternate_temp).expect("alternate temp preserved"),
        alternate_bytes
    );
    assert_ne!(
        saved.temp_path.as_deref(),
        Some(canonical_temp.as_path()),
        "the occupied canonical temp must be skipped"
    );
    assert!(
        saved.temp_path.as_ref().is_some_and(|path| !path.exists()),
        "the successful retry temp is removed by replace"
    );
    fixture.assert_session_inputs_unchanged();
}

#[test]
fn unreadable_current_is_preserved_and_blocks_save_until_recovery() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let old = record();
    assert!(store.save(&old).is_saved());
    let old_bytes = fs::read(store.run_paths().record_path()).expect("old bytes");

    let failing = fixture.store_with_io(FaultIo::new(Fault::ReadCurrent));
    let loaded = failing.load().expect("load reports unreadable current");
    assert!(matches!(loaded.current, CurrentRecord::Unreadable { .. }));
    assert!(loaded.recovery_plan.requires_confirmation());
    assert!(
        loaded
            .recovery_plan
            .preserved(PreservedFileKind::MalformedRecord)
            .is_some()
    );

    let outcome = failing.save(&changed_record(&old));
    assert!(outcome.is_unsaved());
    assert!(matches!(
        outcome.error,
        Some(RunStoreError::RecoveryRequired { .. })
    ));
    assert!(outcome.saved_at.is_none());
    assert!(
        outcome.recovery_plan.is_some(),
        "the unreadable current must be preserved for recovery"
    );
    assert_eq!(
        fs::read(failing.run_paths().record_path()).expect("old bytes"),
        old_bytes,
        "read failure must not lead to an overwrite"
    );
    fixture.assert_session_inputs_unchanged();
}

#[test]
fn checklist_name_version_schema_and_hash_mismatches_are_never_silently_merged() {
    let original = definition();
    let changed_cases = [
        (
            "name",
            DefinitionId {
                name: "another_checklist".to_owned(),
                ..original.clone()
            },
        ),
        (
            "version",
            DefinitionId {
                version: 2,
                ..original.clone()
            },
        ),
        (
            "schema",
            DefinitionId {
                schema: 2,
                ..original.clone()
            },
        ),
        (
            "hash",
            DefinitionId {
                sha256: "b".repeat(64),
                ..original.clone()
            },
        ),
    ];

    for (label, changed) in changed_cases {
        assert!(!original.matches(&changed), "{label}");
        let fixture = Fixture::new();
        let store = fixture.store();
        let old = record();
        assert!(store.save(&old).is_saved(), "{label}");
        let before = fs::read(store.run_paths().record_path()).expect("old bytes");

        // Read-only review still works against the recorded identity, but it
        // must not rewrite the old record under the new definition.
        let loaded = store.load().expect("load");
        assert_eq!(loaded.record(), Some(&old), "{label}");
        let resumed = store.resume().expect("read-only resume");
        assert_eq!(resumed.record.checklist, original, "{label}");
        let mut review_copy = resumed.record;

        let mut incoming = old.clone();
        incoming.checklist = changed;
        let error = merge_resume(&mut review_copy, &incoming).expect_err("mismatch");
        assert!(
            matches!(
                error,
                RunStoreError::Identity {
                    field: "checklist",
                    ..
                }
            ),
            "{label}: {error}"
        );
        assert_eq!(
            review_copy, old,
            "{label}: merge must not mutate the record"
        );
        assert_eq!(
            fs::read(store.run_paths().record_path()).expect("old bytes"),
            before,
            "{label}: read-only review must not rewrite the record"
        );
        fixture.assert_session_inputs_unchanged();
    }
}

#[test]
fn explicit_new_run_can_supersede_an_old_checklist_without_rewriting_it() {
    let fixture = Fixture::new();
    let old_store = fixture.store();
    let old = record();
    assert!(old_store.save(&old).is_saved());
    let old_bytes = fs::read(old_store.run_paths().record_path()).expect("old bytes");
    let new_definition = DefinitionId {
        name: "inventory_layout".to_owned(),
        version: 2,
        schema: 1,
        sha256: "c".repeat(64),
    };
    assert!(!old.checklist.matches(&new_definition));

    let mut migrated = changed_record(&old);
    migrated.run_id = OTHER_RUN_ID.to_owned();
    migrated.checklist = new_definition.clone();
    migrated.supersedes_run_id = Some(RUN_ID.to_owned());
    let new_store = fixture.other_store();
    let saved = new_store.save(&migrated);
    assert!(saved.is_saved(), "{:?}", saved.unsaved_reason());
    assert_eq!(
        read_record(&new_store.run_paths().record_path())
            .supersedes_run_id
            .as_deref(),
        Some(RUN_ID)
    );
    assert_eq!(
        read_record(&new_store.run_paths().record_path()).checklist,
        new_definition
    );
    assert_eq!(
        fs::read(old_store.run_paths().record_path()).expect("old bytes"),
        old_bytes,
        "the old checklist record must remain intact"
    );
    assert_eq!(old_store.resume().expect("old resume").record, old);
    fixture.assert_session_inputs_unchanged();
}

#[test]
#[allow(clippy::too_many_lines)]
fn restart_resume_deduplicates_evidence_and_keeps_revision_history() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let mut record = record();
    let reference_a = reference();
    let reference_b = ObservationReference::new(
        SESSION_ID,
        "inventory_snapshot",
        "inventory_layout",
        "observation",
    )
    .with_record(ObservationRecordRef::new(43, 44, "2026-12-06T15:02:04.456Z").with_id(json!(4)));

    let step = record.step_mut("stable-world").expect("step");
    step.set_field(
        "exosuit.columns",
        json!(11),
        Provenance::User,
        NEW_EDIT_AT,
        Some("recount".to_owned()),
    );
    step.set_notes(
        NEW_EDIT_AT,
        "corrected note".to_owned(),
        Some("typo".to_owned()),
    );
    step.annotations = vec![
        Annotation::new(
            "a-1".to_owned(),
            "same label".to_owned(),
            reference_a.clone(),
        ),
        Annotation::new(
            "a-2".to_owned(),
            "same label".to_owned(),
            reference_a.clone(),
        ),
        Annotation::new(
            "a-1".to_owned(),
            "duplicate id".to_owned(),
            reference_b.clone(),
        ),
        Annotation::new(
            "a-4".to_owned(),
            "distinct label".to_owned(),
            reference_a.clone(),
        ),
        Annotation::new(
            "a-5".to_owned(),
            "other observation".to_owned(),
            reference_b,
        ),
    ];

    let mut first_screenshot = ScreenshotEvidence::new(
        "s-1".to_owned(),
        format!("companion/{RUN_ID}/screenshots/first.png"),
        NEW_EDIT_AT.to_owned(),
        123,
        ScreenshotFormat::Png,
    );
    first_screenshot.reference = Some(reference_a.clone());
    let mut duplicate_path = first_screenshot.clone();
    duplicate_path.id = "s-2".to_owned();
    let mut duplicate_id = first_screenshot.clone();
    duplicate_id.relative_path = format!("companion/{RUN_ID}/screenshots/other.png");
    let mut fourth_screenshot = first_screenshot.clone();
    fourth_screenshot.id = "s-4".to_owned();
    fourth_screenshot.relative_path = format!("companion/{RUN_ID}/screenshots/fourth.png");
    step.screenshots = vec![
        first_screenshot,
        duplicate_path,
        duplicate_id,
        fourth_screenshot,
    ];

    let mut first_cross_check = CrossCheckRecord::new(
        "cc-1".to_owned(),
        "capacity".to_owned(),
        "UI capacity".to_owned(),
    );
    first_cross_check.reference = Some(reference_a.clone());
    let mut duplicate_prompt = first_cross_check.clone();
    duplicate_prompt.id = "cc-2".to_owned();
    let mut other_prompt =
        CrossCheckRecord::new("cc-3".to_owned(), "slots".to_owned(), "UI slots".to_owned());
    other_prompt.reference = Some(reference_a);
    step.cross_checks = vec![first_cross_check, duplicate_prompt, other_prompt];

    step.anomalies = vec![
        Anomaly::new(
            "an-1".to_owned(),
            OLD_EDIT_AT.to_owned(),
            "first anomaly".to_owned(),
            "gap".to_owned(),
        ),
        Anomaly::new(
            "an-1".to_owned(),
            NEW_EDIT_AT.to_owned(),
            "duplicate id".to_owned(),
            "gap".to_owned(),
        ),
        Anomaly::new(
            "an-2".to_owned(),
            NEW_EDIT_AT.to_owned(),
            "second anomaly".to_owned(),
            "gap".to_owned(),
        ),
    ];
    step.gaps = vec![
        Gap::new(
            "g-1".to_owned(),
            GapKind::MissingObservation,
            "one observation".to_owned(),
        ),
        Gap::new(
            "g-1".to_owned(),
            GapKind::MissingObservation,
            "duplicate id".to_owned(),
        ),
        Gap::new(
            "g-2".to_owned(),
            GapKind::MissingClose,
            "close record".to_owned(),
        ),
    ];

    assert!(store.save(&record).is_saved());
    let bytes_with_duplicates = fs::read(store.run_paths().record_path()).expect("saved bytes");

    let first_resume = store.resume().expect("first restart resume");
    assert_eq!(first_resume.dedupe.removed_annotations, 2);
    assert_eq!(first_resume.dedupe.removed_screenshots, 2);
    assert_eq!(first_resume.dedupe.removed_cross_checks, 1);
    assert_eq!(first_resume.dedupe.removed_anomalies, 1);
    assert_eq!(first_resume.dedupe.removed_gaps, 1);
    assert_eq!(first_resume.dedupe.duplicate_steps, Vec::<String>::new());
    let step = first_resume.record.step("stable-world").expect("step");
    assert_eq!(
        step.annotations
            .iter()
            .map(|annotation| annotation.id.as_str())
            .collect::<Vec<_>>(),
        vec!["a-1", "a-4", "a-5"]
    );
    assert_eq!(step.screenshots.len(), 2);
    assert_eq!(step.cross_checks.len(), 2);
    assert_eq!(step.anomalies.len(), 2);
    assert_eq!(step.gaps.len(), 2);
    assert_eq!(
        step.fields.get("exosuit.columns").expect("field").value,
        json!(11)
    );
    assert_eq!(
        step.fields
            .get("exosuit.columns")
            .expect("field")
            .revisions
            .len(),
        1,
        "the correction history must survive resume"
    );
    assert_eq!(step.notes, "corrected note");
    assert!(
        !step.revisions.is_empty(),
        "notes/status history must survive"
    );
    assert_eq!(
        fs::read(store.run_paths().record_path()).expect("saved bytes"),
        bytes_with_duplicates,
        "resume must deduplicate in memory without rewriting the file"
    );

    assert!(store.save(&first_resume.record).is_saved());
    let deduped_bytes = fs::read(store.run_paths().record_path()).expect("deduped bytes");
    assert_ne!(deduped_bytes, bytes_with_duplicates);

    let restarted = fixture.store();
    let second_resume = restarted.resume().expect("second restart resume");
    assert!(second_resume.dedupe.is_clean());
    assert_eq!(second_resume.record, first_resume.record);
    assert!(!second_resume.record.has_duplicate_evidence_ids());
    assert_eq!(
        second_resume.record.evidence_items(),
        first_resume.record.evidence_items()
    );
    fixture.assert_session_inputs_unchanged();
}
