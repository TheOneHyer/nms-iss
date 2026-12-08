//! Integration tests for read-only `SessionCatalog` discovery and attachment.
//!
//! Every fixture lives under a fresh `tempfile::TempDir`; these tests never
//! touch the real game, saves, backup folders, or the Probe virtual
//! environment. They assert the design's session states and the read-only
//! boundary: discovery creates and deletes nothing, `session.json` and the
//! first `session.jsonl` record are only read, and a metadata `backup_dir` is
//! displayed without ever being opened.
//!
//! Covers Requirements 2.1-2.9, 15.1, and 15.2.

use std::fs;
use std::path::{Path, PathBuf};

use iss_companion::session_io::AttachError;
use iss_companion::{AttachmentMode, ChecklistSelection, SessionCatalog};
use iss_logic::companion_session::{
    ChecklistDefinitionSummary, IdentityMismatch, IdentitySource, LocationError,
    MetadataFieldError, SessionEntry, SessionEntryState, SessionHeader, SessionMetadata,
};
use iss_logic::session_log::{Record, RecordBody};
use serde_json::{Value, json};

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";

fn definitions() -> Vec<ChecklistDefinitionSummary> {
    ["take_trace", "reach_watch", "inventory_layout"]
        .into_iter()
        .map(|probe| ChecklistDefinitionSummary::new(probe, vec![probe.to_owned()]))
        .collect()
}

fn metadata_text(session_id: &str, probes: &[&str], backup_dir: Option<&str>) -> String {
    let mut value = json!({
        "schema": 1,
        "session_id": session_id,
        "started_at": STARTED_AT,
        "game_build": "187408",
        "nmspy": "187080.0",
        "pymhf": "0.2.5",
        "build_mismatch": true,
        "probes": probes,
        "eligibility": {
            "probe.take_trace.Take": { "status": "unique", "target_valid": true }
        },
        "future_field": { "preserved": true }
    });
    if let Some(backup_dir) = backup_dir {
        value["backup_dir"] = Value::String(backup_dir.to_owned());
    }
    value.to_string()
}

fn metadata_with_schema(session_id: &str, probes: &[&str], schema: u32) -> String {
    let mut value: Value =
        serde_json::from_str(&metadata_text(session_id, probes, None)).expect("metadata JSON");
    value["schema"] = json!(schema);
    value.to_string()
}

fn header_text(session_id: &str, probes: &[&str]) -> String {
    let record = Record {
        seq: 0,
        t: STARTED_AT.to_owned(),
        probe: "session".to_owned(),
        body: RecordBody::Header {
            schema: 1,
            session_id: session_id.to_owned(),
            game_build: "187408".to_owned(),
            nmspy: "187080.0".to_owned(),
            pymhf: "0.2.5".to_owned(),
            build_mismatch: true,
            probes: probes.iter().map(|probe| (*probe).to_owned()).collect(),
            started_at: STARTED_AT.to_owned(),
        },
    };
    serde_json::to_string(&record).expect("header serializes")
}

fn log_text(session_id: &str, probes: &[&str]) -> String {
    format!("{}\n", header_text(session_id, probes))
}

fn write_session(
    root: &Path,
    directory_name: &str,
    metadata: Option<&str>,
    log: Option<&str>,
) -> PathBuf {
    let session = root.join(directory_name);
    fs::create_dir_all(&session).expect("session directory");
    if let Some(metadata) = metadata {
        fs::write(session.join("session.json"), metadata).expect("metadata");
    }
    if let Some(log) = log {
        fs::write(session.join("session.jsonl"), log).expect("log");
    }
    session
}

fn entry<'a>(catalog: &'a SessionCatalog, directory_name: &str) -> &'a SessionEntry {
    catalog
        .entries()
        .iter()
        .find(|entry| entry.directory_name == directory_name)
        .expect("catalog entry")
}

fn set_read_only(path: &Path, read_only: bool) {
    let mut permissions = fs::metadata(path).expect("file metadata").permissions();
    permissions.set_readonly(read_only);
    fs::set_permissions(path, permissions).expect("set read-only");
}

/// Restores write permission on drop so `TempDir` cleanup cannot be blocked by
/// a failed assertion.
struct ReadOnlyGuard {
    path: PathBuf,
    original: fs::Permissions,
}

impl ReadOnlyGuard {
    fn set(path: &Path) -> Self {
        let original = fs::metadata(path).expect("file metadata").permissions();
        set_read_only(path, true);
        Self {
            path: path.to_path_buf(),
            original,
        }
    }
}

impl Drop for ReadOnlyGuard {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.path, self.original.clone());
    }
}

/// A path/kind/content snapshot that does not follow directory links.
fn snapshot(root: &Path) -> Vec<(String, &'static str, Vec<u8>)> {
    fn walk(base: &Path, directory: &Path, entries: &mut Vec<(String, &'static str, Vec<u8>)>) {
        let mut children = fs::read_dir(directory)
            .expect("fixture directory")
            .map(|child| child.expect("fixture entry"))
            .collect::<Vec<_>>();
        children.sort_by_key(fs::DirEntry::file_name);
        for child in children {
            let path = child.path();
            let relative = path
                .strip_prefix(base)
                .expect("fixture path stays under its root")
                .to_string_lossy()
                .replace('\\', "/");
            let file_type = fs::symlink_metadata(&path)
                .expect("fixture metadata")
                .file_type();
            if file_type.is_symlink() {
                entries.push((relative, "link", Vec::new()));
            } else if file_type.is_dir() {
                entries.push((relative, "dir", Vec::new()));
                walk(base, &path, entries);
            } else {
                entries.push((
                    relative,
                    "file",
                    fs::read(&path).expect("fixture file contents"),
                ));
            }
        }
    }

    let mut entries = Vec::new();
    if root.exists() {
        walk(root, root, &mut entries);
    }
    entries
}

#[cfg(windows)]
fn create_directory_link(link: &Path, target: &Path) -> bool {
    if std::os::windows::fs::symlink_dir(target, link).is_ok() {
        return true;
    }
    // A junction needs no symlink privilege and is the reparse-point escape
    // fixture on ordinary Windows developer machines.
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .status();
    matches!(status, Ok(status) if status.success())
        && fs::symlink_metadata(link).is_ok_and(|metadata| metadata.file_type().is_symlink())
}

#[cfg(unix)]
fn create_directory_link(link: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[test]
fn missing_output_root_is_empty_and_is_not_created() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("probes-output");
    let before = snapshot(temp.path());

    let mut catalog = SessionCatalog::new(&root, definitions());
    assert!(!catalog.root_available());
    assert!(catalog.error().is_none());
    assert_eq!(catalog.entries(), []);

    catalog.refresh().expect("missing root refreshes");
    assert!(!root.exists(), "the catalog must not create the root");
    assert_eq!(snapshot(temp.path()), before);
}

#[test]
fn valid_session_is_ready_and_metadata_and_header_stay_read_only() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("output");
    fs::create_dir(&root).expect("output root");
    let backup_dir = temp.path().join("metadata-backup-not-created");
    let backup_text = backup_dir.to_string_lossy().into_owned();
    let session = write_session(
        &root,
        SESSION_ID,
        Some(&metadata_text(
            SESSION_ID,
            &["take_trace"],
            Some(&backup_text),
        )),
        Some(&log_text(SESSION_ID, &["take_trace"])),
    );
    let metadata_path = session.join("session.json");
    let log_path = session.join("session.jsonl");
    let _metadata_read_only = ReadOnlyGuard::set(&metadata_path);
    let _log_read_only = ReadOnlyGuard::set(&log_path);
    let before = snapshot(&root);

    let catalog = SessionCatalog::new(&root, definitions());
    let session_entry = entry(&catalog, SESSION_ID);

    assert_eq!(session_entry.state, SessionEntryState::Ready);
    assert_eq!(session_entry.session_id(), Some(SESSION_ID));
    assert_eq!(session_entry.start_time(), Some(STARTED_AT));
    assert_eq!(session_entry.backup_dir(), Some(backup_text.as_str()));
    assert!(
        !backup_dir.exists(),
        "discovery must not create the backup directory"
    );
    assert_eq!(session_entry.loaded_probes, vec!["take_trace".to_owned()]);
    assert_eq!(
        session_entry.supported_probes,
        vec!["take_trace".to_owned()]
    );
    assert_eq!(session_entry.unsupported_probes, Vec::<String>::new());

    let metadata: &SessionMetadata = session_entry.metadata.as_ref().expect("metadata");
    assert_eq!(metadata.game_build, "187408");
    assert_eq!(metadata.nmspy, "187080.0");
    assert_eq!(metadata.pymhf, "0.2.5");
    assert!(metadata.build_mismatch);
    assert_eq!(
        metadata.unknown_field("future_field"),
        Some(&json!({ "preserved": true }))
    );
    let header: &SessionHeader = session_entry.header.as_ref().expect("header");
    assert_eq!(header.session_id, SESSION_ID);
    assert_eq!(header.game_build, metadata.game_build);
    assert_eq!(header.nmspy, metadata.nmspy);
    assert_eq!(header.pymhf, metadata.pymhf);
    assert_eq!(header.build_mismatch, metadata.build_mismatch);
    assert_eq!(session_entry.header_mismatches, Vec::new());
    assert_eq!(catalog.entry_directory(session_entry), session);

    assert_eq!(
        snapshot(&root),
        before,
        "discovery must not create, delete, or modify session files"
    );
    assert!(
        fs::metadata(&metadata_path)
            .expect("metadata metadata")
            .permissions()
            .readonly()
    );
    assert!(
        fs::metadata(&log_path)
            .expect("log metadata")
            .permissions()
            .readonly()
    );
}

#[test]
fn waiting_for_log_allows_preparation_without_creating_the_log() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("output");
    fs::create_dir(&root).expect("output root");
    let session = write_session(
        &root,
        SESSION_ID,
        Some(&metadata_text(SESSION_ID, &["take_trace"], None)),
        None,
    );
    let before = snapshot(&root);

    let mut catalog = SessionCatalog::new(&root, definitions());
    let session_entry = entry(&catalog, SESSION_ID);
    assert_eq!(session_entry.state, SessionEntryState::WaitingForLog);
    assert!(session_entry.metadata.is_some());
    assert!(session_entry.header.is_none());
    assert!(session_entry.state.allows_preparation());
    assert!(!session_entry.state.allows_new_run());

    let attachment = catalog
        .attach(session_entry, None)
        .expect("preparation is allowed");
    assert_eq!(attachment.mode, AttachmentMode::PrepareWithoutLog);
    assert_eq!(attachment.probe, "take_trace");

    catalog.refresh().expect("refresh");
    assert!(
        !session.join("session.jsonl").exists(),
        "the catalog must not create the Session_Log"
    );
    assert_eq!(snapshot(&root), before);
}

#[test]
fn malformed_metadata_names_the_problem_and_preserves_the_readable_header() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("output");
    fs::create_dir(&root).expect("output root");
    let session = write_session(
        &root,
        SESSION_ID,
        Some("{ this is not JSON"),
        Some(&log_text(SESSION_ID, &["take_trace"])),
    );
    let before = snapshot(&root);

    let catalog = SessionCatalog::new(&root, definitions());
    let session_entry = entry(&catalog, SESSION_ID);

    assert_eq!(session_entry.state, SessionEntryState::MalformedMetadata);
    assert!(session_entry.metadata.is_none());
    assert!(
        session_entry
            .metadata_errors
            .iter()
            .any(|error| { error.field == "$root" && error.message.contains("invalid JSON") })
    );
    assert!(
        session_entry.header.is_some(),
        "an independently readable Session_Log stays reviewable"
    );
    assert!(session_entry.state.is_read_only());
    assert!(matches!(
        catalog.attach(session_entry, None),
        Err(AttachError::StateNotAttachable(
            SessionEntryState::MalformedMetadata
        ))
    ));
    assert_eq!(snapshot(&root), before);
    assert!(session.join("session.jsonl").exists());
}

#[test]
fn missing_metadata_is_named_and_does_not_hide_the_log() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("output");
    fs::create_dir(&root).expect("output root");
    let session = write_session(
        &root,
        SESSION_ID,
        None,
        Some(&log_text(SESSION_ID, &["take_trace"])),
    );
    let before = snapshot(&root);

    let catalog = SessionCatalog::new(&root, definitions());
    let session_entry = entry(&catalog, SESSION_ID);

    assert_eq!(session_entry.state, SessionEntryState::MalformedMetadata);
    assert_eq!(
        session_entry.metadata_errors,
        vec![MetadataFieldError::new(
            "session.json",
            "session.json is missing"
        )]
    );
    assert!(session_entry.header.is_some());
    assert_eq!(snapshot(&root), before);
    assert!(!session.join("session.json").exists());
}

#[test]
fn unsupported_metadata_schema_is_a_malformed_field_not_a_ready_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("output");
    fs::create_dir(&root).expect("output root");
    write_session(
        &root,
        SESSION_ID,
        Some(&metadata_with_schema(SESSION_ID, &["take_trace"], 2)),
        Some(&log_text(SESSION_ID, &["take_trace"])),
    );
    let before = snapshot(&root);

    let catalog = SessionCatalog::new(&root, definitions());
    let session_entry = entry(&catalog, SESSION_ID);

    assert_eq!(session_entry.state, SessionEntryState::MalformedMetadata);
    assert!(session_entry.metadata.is_none());
    assert!(session_entry.metadata_errors.iter().any(|error| {
        error.field == "schema" && error.message.contains("unsupported schema 2")
    }));
    assert!(session_entry.header.is_some());
    assert_eq!(snapshot(&root), before);
}

#[test]
fn missing_malformed_and_inconsistent_headers_are_integrity_gaps_not_ready_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("output");
    fs::create_dir(&root).expect("output root");
    let empty_header = "20261206T150000Z-empt";
    let malformed_header = "20261206T150000Z-bad1";
    let inconsistent_header = "20261206T150000Z-head";
    let other_header_id = "20261206T150000Z-othr";

    write_session(
        &root,
        empty_header,
        Some(&metadata_text(empty_header, &["take_trace"], None)),
        Some(""),
    );
    write_session(
        &root,
        malformed_header,
        Some(&metadata_text(malformed_header, &["take_trace"], None)),
        Some("not-json\n"),
    );
    write_session(
        &root,
        inconsistent_header,
        Some(&metadata_text(inconsistent_header, &["take_trace"], None)),
        Some(&log_text(other_header_id, &["take_trace"])),
    );
    let before = snapshot(&root);

    let catalog = SessionCatalog::new(&root, definitions());

    for (directory_name, expected_error) in [
        (empty_header, "session.jsonl is empty"),
        (malformed_header, "invalid session header record"),
    ] {
        let session_entry = entry(&catalog, directory_name);
        assert_eq!(
            session_entry.state,
            SessionEntryState::HeaderMismatch,
            "{directory_name}"
        );
        assert!(session_entry.metadata.is_some(), "{directory_name}");
        assert!(session_entry.header.is_none(), "{directory_name}");
        assert!(
            session_entry
                .header_error
                .as_deref()
                .is_some_and(|error| error.contains(expected_error)),
            "{directory_name}: {:?}",
            session_entry.header_error
        );
        assert!(!session_entry.state.allows_new_run(), "{directory_name}");
        assert!(
            session_entry.state.allows_integrity_gap_run(),
            "{directory_name}"
        );
        let attachment = catalog
            .attach(session_entry, None)
            .expect("a readable log may be reviewed as an integrity gap");
        assert_eq!(attachment.mode, AttachmentMode::IntegrityGap);
        assert!(!attachment.mode.allows_observations());
    }

    let session_entry = entry(&catalog, inconsistent_header);
    assert_eq!(session_entry.state, SessionEntryState::HeaderMismatch);
    assert_eq!(session_entry.identity.directory, inconsistent_header);
    assert_eq!(
        session_entry.identity.metadata.as_deref(),
        Some(inconsistent_header)
    );
    assert_eq!(
        session_entry.identity.header.as_deref(),
        Some(other_header_id)
    );
    assert!(
        session_entry
            .header_mismatches
            .iter()
            .any(|mismatch| mismatch.field == "session_id")
    );
    let attachment = catalog
        .attach(session_entry, None)
        .expect("inconsistent evidence remains reviewable");
    assert_eq!(attachment.mode, AttachmentMode::IntegrityGap);

    assert_eq!(
        snapshot(&root),
        before,
        "header review must not create, delete, or modify session files"
    );
}

#[test]
fn unsupported_probe_is_named_and_no_other_checklist_is_substituted() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("output");
    fs::create_dir(&root).expect("output root");
    write_session(
        &root,
        SESSION_ID,
        Some(&metadata_text(SESSION_ID, &["future_probe"], None)),
        Some(&log_text(SESSION_ID, &["future_probe"])),
    );
    let before = snapshot(&root);

    let catalog = SessionCatalog::new(&root, definitions());
    let session_entry = entry(&catalog, SESSION_ID);

    assert_eq!(session_entry.state, SessionEntryState::UnsupportedProbe);
    assert_eq!(session_entry.loaded_probes, vec!["future_probe".to_owned()]);
    assert_eq!(session_entry.supported_probes, Vec::<String>::new());
    assert_eq!(
        session_entry.unsupported_probes,
        vec!["future_probe".to_owned()]
    );
    assert_eq!(
        session_entry.compatible_checklists,
        Vec::<ChecklistDefinitionSummary>::new()
    );
    assert!(session_entry.state.is_read_only());
    assert!(matches!(
        catalog.attach(session_entry, None),
        Err(AttachError::StateNotAttachable(
            SessionEntryState::UnsupportedProbe
        ))
    ));
    assert_eq!(snapshot(&root), before);
}

#[test]
fn multi_probe_session_requires_an_explicit_compatible_checklist_and_probe() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("output");
    fs::create_dir(&root).expect("output root");
    let session = write_session(
        &root,
        SESSION_ID,
        Some(&metadata_text(
            SESSION_ID,
            &["take_trace", "reach_watch"],
            None,
        )),
        Some(&log_text(SESSION_ID, &["take_trace", "reach_watch"])),
    );
    let before = snapshot(&root);

    let catalog = SessionCatalog::new(&root, definitions());
    let session_entry = entry(&catalog, SESSION_ID);
    assert_eq!(session_entry.state, SessionEntryState::Ready);
    assert_eq!(
        session_entry.compatible_checklists,
        definitions()[..2].to_vec()
    );

    match catalog.attach(session_entry, None) {
        Err(AttachError::ChecklistSelectionRequired {
            loaded_probes,
            compatible_checklists,
        }) => {
            assert_eq!(
                loaded_probes,
                vec!["take_trace".to_owned(), "reach_watch".to_owned()]
            );
            assert_eq!(
                compatible_checklists,
                vec!["take_trace".to_owned(), "reach_watch".to_owned()]
            );
        }
        other => panic!("expected an explicit-selection error, got {other:?}"),
    }

    let attachment = catalog
        .attach(
            session_entry,
            Some(&ChecklistSelection::checklist_only("reach_watch")),
        )
        .expect("compatible explicit selection");
    assert_eq!(attachment.probe, "reach_watch");
    assert_eq!(attachment.checklist.name, "reach_watch");
    assert_eq!(attachment.mode, AttachmentMode::NewRun);

    let attachment = catalog
        .attach(
            session_entry,
            Some(&ChecklistSelection::for_probe("take_trace", "take_trace")),
        )
        .expect("explicit Probe context");
    assert_eq!(attachment.probe, "take_trace");

    assert!(!session.join("companion").exists());
    assert_eq!(snapshot(&root), before);
}

#[test]
fn identity_mismatch_names_directory_metadata_and_header_values() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("output");
    fs::create_dir(&root).expect("output root");
    let directory_name = "directory-session";
    write_session(
        &root,
        directory_name,
        Some(&metadata_text("metadata-session", &["take_trace"], None)),
        Some(&log_text("header-session", &["take_trace"])),
    );
    let before = snapshot(&root);

    let catalog = SessionCatalog::new(&root, definitions());
    let session_entry = entry(&catalog, directory_name);

    assert_eq!(session_entry.state, SessionEntryState::IdentityMismatch);
    assert_eq!(session_entry.identity.directory, directory_name);
    assert_eq!(
        session_entry.identity.metadata.as_deref(),
        Some("metadata-session")
    );
    assert_eq!(
        session_entry.identity.header.as_deref(),
        Some("header-session")
    );
    assert_eq!(
        session_entry.identity.mismatches(),
        vec![
            IdentityMismatch {
                left: IdentitySource::DirectoryName,
                left_value: directory_name.to_owned(),
                right: IdentitySource::Metadata,
                right_value: "metadata-session".to_owned(),
            },
            IdentityMismatch {
                left: IdentitySource::Metadata,
                left_value: "metadata-session".to_owned(),
                right: IdentitySource::Header,
                right_value: "header-session".to_owned(),
            },
            IdentityMismatch {
                left: IdentitySource::DirectoryName,
                left_value: directory_name.to_owned(),
                right: IdentitySource::Header,
                right_value: "header-session".to_owned(),
            },
        ]
    );
    assert!(
        session_entry
            .header_mismatches
            .iter()
            .any(|mismatch| mismatch.field == "session_id")
    );
    assert!(session_entry.state.is_read_only());
    assert!(matches!(
        catalog.attach(
            session_entry,
            Some(&ChecklistSelection::checklist_only("take_trace"))
        ),
        Err(AttachError::StateNotAttachable(
            SessionEntryState::IdentityMismatch
        ))
    ));
    assert_eq!(snapshot(&root), before);
}

#[test]
fn outside_root_directory_link_is_invalid_and_its_target_is_untouched() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("output");
    let outside = temp.path().join("outside");
    fs::create_dir(&root).expect("output root");
    let target = write_session(
        &outside,
        SESSION_ID,
        Some(&metadata_text(SESSION_ID, &["take_trace"], None)),
        Some(&log_text(SESSION_ID, &["take_trace"])),
    );
    let link = root.join(SESSION_ID);
    if !create_directory_link(&link, &target) {
        eprintln!("SKIPPED: the platform did not permit a directory-link fixture");
        return;
    }
    let root_before = snapshot(&root);
    let outside_before = snapshot(&outside);

    let catalog = SessionCatalog::new(&root, definitions());
    let session_entry = entry(&catalog, SESSION_ID);

    assert_eq!(session_entry.state, SessionEntryState::InvalidLocation);
    assert!(session_entry.metadata.is_none());
    assert!(session_entry.header.is_none());
    let location_error: &LocationError = session_entry
        .location_error
        .as_ref()
        .expect("invalid location");
    let canonical_entry_path = fs::canonicalize(&root)
        .expect("canonical output root")
        .join(SESSION_ID);
    assert_eq!(
        location_error.path,
        canonical_entry_path.display().to_string()
    );
    assert!(location_error.reason.contains("not an immediate child"));

    let selection = catalog
        .classify_selected_directory(&link)
        .expect_err("the picker path must reject the same escape");
    assert_eq!(selection.path, link.display().to_string());
    assert!(selection.reason.contains("outside"));

    assert_eq!(snapshot(&root), root_before);
    assert_eq!(snapshot(&outside), outside_before);
}

#[test]
fn backup_dir_is_displayed_but_never_opened_or_created() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("output");
    fs::create_dir(&root).expect("output root");

    // Any attempt to open this backup path as a directory fails because its
    // parent is a regular file. A catalog that touched `backup_dir` therefore
    // could not complete this otherwise valid discovery.
    let blocker = temp.path().join("backup-blocker");
    fs::write(&blocker, b"regular file; a child path cannot be opened").expect("blocker");
    let backup_dir = blocker.join("NMS-20261206T150000Z");
    let backup_text = backup_dir.to_string_lossy().into_owned();
    let session = write_session(
        &root,
        SESSION_ID,
        Some(&metadata_text(
            SESSION_ID,
            &["take_trace"],
            Some(&backup_text),
        )),
        Some(&log_text(SESSION_ID, &["take_trace"])),
    );
    let before = snapshot(&root);
    let blocker_before = fs::read(&blocker).expect("blocker contents");

    let catalog = SessionCatalog::new(&root, definitions());
    let session_entry = entry(&catalog, SESSION_ID);

    assert_eq!(session_entry.state, SessionEntryState::Ready);
    assert_eq!(
        session_entry.backup_dir(),
        Some(backup_text.as_str()),
        "backup_dir is preserved for display"
    );
    assert!(
        fs::metadata(&backup_dir).is_err(),
        "backup_dir must remain an unopenable path"
    );
    assert_eq!(
        fs::read(&blocker).expect("blocker contents"),
        blocker_before
    );
    assert_eq!(snapshot(&root), before);
    assert!(!session.join("companion").exists());
}
