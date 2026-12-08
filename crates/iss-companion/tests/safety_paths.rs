//! Integration tests for the real `iss-companion` write-safety boundary.
//!
//! Every fixture lives under a fresh `tempfile::TempDir`. Protected game,
//! saves, and backup locations are temp stand-ins, never the real paths. The
//! tests exercise the public `SafetyRoots`/`SessionPaths` API and assert that
//! canonical output-root/direct-child rules, parent traversal, sibling
//! prefixes, protected roots, metadata `backup_dir`, and junction/reparse-point
//! escapes fail closed. Session inputs are held read-only and checked to stay
//! byte-for-byte unchanged.

use std::fs;
use std::path::{Path, PathBuf};

use iss_companion::safety::{SafetyCheck, SafetyError, SafetyRoots, SessionPaths};
use iss_companion::session_io::{ChecklistDefinitionSummary, SessionCatalog, SessionEntryState};
use iss_companion::{TailPoller, TailTime};
use iss_logic::companion_path::PathCheck;
use iss_logic::path_guard::Decision;
use iss_logic::session_log::{Record, RecordBody};
use serde_json::json;

const SESSION_ID: &str = "20261206T150000Z-3fa2";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";

struct SessionFixture {
    temp: tempfile::TempDir,
    output: PathBuf,
    session: PathBuf,
}

impl SessionFixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp output root");
        let output = temp.path().join("output");
        let session = output.join(SESSION_ID);
        fs::create_dir_all(&session).expect("session directory");
        Self {
            temp,
            output,
            session,
        }
    }

    fn temp_root(&self) -> &Path {
        self.temp.path()
    }

    fn paths(&self, roots: &SafetyRoots) -> SessionPaths {
        SessionPaths::new(&self.output, SESSION_ID, roots).expect("valid session paths")
    }

    fn empty_roots() -> SafetyRoots {
        SafetyRoots::from_roots(&[], None)
    }
}

fn definitions() -> Vec<ChecklistDefinitionSummary> {
    vec![ChecklistDefinitionSummary::new(
        "take_trace",
        vec!["take_trace".to_owned()],
    )]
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
    });
    if let Some(backup_dir) = backup_dir {
        value["backup_dir"] = json!(backup_dir);
    }
    value.to_string()
}

fn header_text(session_id: &str, probes: &[&str]) -> String {
    serde_json::to_string(&Record {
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
    })
    .expect("header serializes")
}

fn log_text(session_id: &str, probes: &[&str]) -> String {
    format!("{}\n", header_text(session_id, probes))
}

fn directory_names(directory: &Path) -> Vec<String> {
    let mut names = fs::read_dir(directory)
        .expect("fixture directory")
        .map(|entry| {
            entry
                .expect("fixture entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect::<Vec<_>>();
    names.sort();
    names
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

/// Opens an input file while denying every later writer. A Companion that
/// opened it with write or delete access would fail the operation.
#[cfg(windows)]
fn hold_denying_writes(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;

    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .expect("open input with write/delete sharing denied")
}

#[cfg(not(windows))]
fn hold_denying_writes(path: &Path) -> fs::File {
    fs::File::open(path).expect("open input read-only")
}

#[cfg(windows)]
fn create_directory_link(link: &Path, target: &Path) -> bool {
    if std::os::windows::fs::symlink_dir(target, link).is_ok() {
        return true;
    }
    // A junction needs no symlink privilege and is the reparse-point fixture
    // on ordinary Windows developer machines.
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status();
    matches!(status, Ok(status) if status.success())
        && fs::symlink_metadata(link).is_ok()
        && link.is_dir()
}

#[cfg(unix)]
fn create_directory_link(link: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(not(any(windows, unix)))]
fn create_directory_link(_link: &Path, _target: &Path) -> bool {
    false
}

fn expect_refusal<T: std::fmt::Debug>(
    label: &str,
    result: Result<T, SafetyError>,
    expected: PathCheck,
) {
    let error = result.expect_err(label);
    assert_eq!(
        error.check(),
        SafetyCheck::Path(expected),
        "{label}: {error}"
    );
    assert!(!error.path().is_empty(), "{label}: path must be named");
    assert!(!error.reason().is_empty(), "{label}: reason must be named");
    assert_ne!(
        error.remediation(),
        "",
        "{label}: remediation must be named"
    );
}

/// Every Companion write kind shares one confinement decision, so an escape
/// must be refused for the run record, atomic temp, recovery, and screenshot.
fn assert_all_writes_refused(paths: &SessionPaths, destination: &Path, expected: PathCheck) {
    expect_refusal(
        "run record",
        paths.authorize_run_record(destination),
        expected,
    );
    expect_refusal(
        "atomic temp",
        paths.authorize_run_record_temp(destination),
        expected,
    );
    expect_refusal("recovery", paths.authorize_recovery(destination), expected);
    expect_refusal(
        "screenshot",
        paths.authorize_screenshot(destination),
        expected,
    );
}

#[test]
fn absolute_parent_and_sibling_prefix_escapes_are_refused() {
    let fixture = SessionFixture::new();
    let roots = SessionFixture::empty_roots();
    let paths = fixture.paths(&roots);

    let escape = fixture.output.join("escape");
    let sibling = fixture.output.join(format!("{SESSION_ID}-evil"));
    fs::create_dir(&escape).expect("escape directory");
    fs::create_dir(&sibling).expect("sibling directory");

    let cases = [
        ("absolute outside", escape.join("run-record.json")),
        (
            "absolute sibling session",
            fixture.output.join("other-session").join("run-record.json"),
        ),
        (
            "parent traversal",
            PathBuf::from(r"..\escape\run-record.json"),
        ),
        (
            "nested parent traversal",
            PathBuf::from(r"companion\..\..\escape\run-record.json"),
        ),
        ("sibling prefix", sibling.join("run-record.json")),
        (
            "sibling prefix through parent",
            PathBuf::from(format!(r"..\{SESSION_ID}-evil\run-record.json")),
        ),
        ("Session_Directory itself", PathBuf::from(".")),
    ];

    for (label, destination) in &cases {
        let error = paths.authorize_run_record(destination).expect_err(label);
        assert_eq!(
            error.check(),
            SafetyCheck::Path(PathCheck::Containment),
            "{label}: {error}"
        );
        assert!(!error.path().is_empty(), "{label}: path must be named");
        assert_all_writes_refused(&paths, destination, PathCheck::Containment);
    }

    // A dot-segment path is judged by its resolved target, not rejected
    // blindly: this one stays inside the Session_Directory.
    let inside = PathBuf::from(format!(r"..\{SESSION_ID}\companion\run-1\run-record.json"));
    let authorized = paths
        .authorize_run_record(&inside)
        .expect("canonical target remains inside the session");
    assert_eq!(
        authorized.relative().as_str(),
        "companion/run-1/run-record.json"
    );

    assert!(!escape.join("run-record.json").exists());
    assert!(!sibling.join("run-record.json").exists());
    assert!(!fixture.output.join("other-session").exists());
}

#[test]
fn output_root_and_session_identity_rules_are_enforced() {
    let roots = SessionFixture::empty_roots();
    let temp = tempfile::tempdir().expect("tempdir");
    let missing_output = temp.path().join("missing-output");

    let error = SessionPaths::new(&missing_output, SESSION_ID, &roots)
        .expect_err("missing output root must fail");
    assert_eq!(error.check(), SafetyCheck::Path(PathCheck::OutputRoot));
    assert_eq!(error.path(), missing_output.display().to_string());

    let file_output = temp.path().join("output-file");
    fs::write(&file_output, b"not a directory").expect("output file");
    let error = SessionPaths::new(&file_output, SESSION_ID, &roots)
        .expect_err("a file is not an output root");
    assert_eq!(error.check(), SafetyCheck::Path(PathCheck::OutputRoot));

    let output = temp.path().join("output");
    fs::create_dir(&output).expect("output root");
    let error = SessionPaths::new(&output, SESSION_ID, &roots)
        .expect_err("missing session directory must fail");
    assert_eq!(
        error.check(),
        SafetyCheck::Path(PathCheck::SessionDirectory)
    );

    fs::create_dir(output.join(SESSION_ID)).expect("session directory");
    for invalid in [
        "",
        ".",
        "..",
        "a/b",
        "a\\b",
        "C:session",
        "CON",
        "trailing.",
    ] {
        let error = SessionPaths::new(&output, invalid, &roots)
            .expect_err("invalid session id must fail before filesystem access");
        assert_eq!(
            error.check(),
            SafetyCheck::Path(PathCheck::SessionId),
            "{invalid:?}"
        );
    }

    // Another valid directory does not make the requested mismatched id
    // attachable.
    fs::create_dir(output.join("20261206T150000Z-ffff")).expect("other session");
    let error = SessionPaths::new(&output, "20261206T150000Z-eeee", &roots)
        .expect_err("requested id must name an existing direct child");
    assert_eq!(
        error.check(),
        SafetyCheck::Path(PathCheck::SessionDirectory)
    );

    let paths = SessionPaths::new(&output, SESSION_ID, &roots).expect("valid session");
    assert_eq!(paths.session_id(), SESSION_ID);
    assert_eq!(
        paths.session_dir(),
        fs::canonicalize(output.join(SESSION_ID)).expect("canonical session")
    );
}

#[test]
fn game_saves_backup_and_metadata_backup_roots_are_never_write_targets() {
    let temp = tempfile::tempdir().expect("tempdir");
    let game = temp.path().join("game-install");
    let saves = temp.path().join("saves-folder");
    let backups = temp.path().join("backup-folder");
    let metadata_backup = temp.path().join("metadata-backup");

    let root_texts = [
        game.to_string_lossy().into_owned(),
        saves.to_string_lossy().into_owned(),
        backups.to_string_lossy().into_owned(),
    ];
    let root_refs = root_texts.iter().map(String::as_str).collect::<Vec<_>>();
    let metadata_text = metadata_backup.to_string_lossy().into_owned();
    let roots = SafetyRoots::from_roots(&root_refs, Some(&metadata_text));

    // Classification is text-only: the roots need not exist and are not
    // opened. A look-alike sibling prefix remains allowed.
    for root in [&game, &saves, &backups, &metadata_backup] {
        assert_eq!(
            roots.classify(&root.to_string_lossy()),
            Decision::Ask,
            "{}",
            root.display()
        );
        assert_eq!(
            roots.classify(
                &root
                    .join("output/session/run-record.json")
                    .to_string_lossy()
            ),
            Decision::Ask,
            "{}",
            root.display()
        );
        let look_alike = PathBuf::from(format!("{}-archive", root.display()));
        assert_eq!(
            roots.classify(&look_alike.to_string_lossy()),
            Decision::Allow,
            "{}",
            look_alike.display()
        );
    }

    for (label, root) in [
        ("game", &game),
        ("saves", &saves),
        ("backup", &backups),
        ("metadata backup_dir", &metadata_backup),
    ] {
        let output = root.join("output");
        let session = output.join(SESSION_ID);
        fs::create_dir_all(session.join("companion").join("run-1").join("screenshots"))
            .expect("session tree");
        let paths = SessionPaths::new(&output, SESSION_ID, &roots)
            .expect("SessionPaths construction does not write");

        for destination in [
            PathBuf::from("companion/run-1/run-record.json"),
            PathBuf::from("companion/run-1/run-record.json.tmp"),
            PathBuf::from("companion/run-1/run-record.recovery-20261206T151500Z.json"),
            PathBuf::from("companion/run-1/screenshots/shot.png"),
        ] {
            assert_all_writes_refused(&paths, &destination, PathCheck::ForbiddenRoot);
        }

        // A direct absolute target at the protected root is refused by the
        // containment check before any write.
        let direct = root.join("direct-run-record.json");
        assert_all_writes_refused(&paths, &direct, PathCheck::Containment);
        assert!(!direct.exists(), "{label}: no direct write may occur");
        assert!(
            !session.join("companion/run-1/run-record.json").exists(),
            "{label}: authorization must not create evidence"
        );
    }
}

#[test]
fn protected_name_patterns_block_temp_stand_ins() {
    for name in ["HelloGames", "No Man's Sky", "NMS-Save-Backups"] {
        let temp = tempfile::tempdir().expect("tempdir");
        let output = temp.path().join(name).join("output");
        let session = output.join(SESSION_ID);
        fs::create_dir_all(&session).expect("session directory");
        let roots = SafetyRoots::from_roots(&[], None);
        let paths = SessionPaths::new(&output, SESSION_ID, &roots)
            .expect("SessionPaths construction does not write");

        assert_eq!(
            roots.classify(&session.to_string_lossy()),
            Decision::Ask,
            "{name}"
        );
        assert_all_writes_refused(
            &paths,
            Path::new("companion/run-1/run-record.json"),
            PathCheck::ForbiddenRoot,
        );
        assert_all_writes_refused(
            &paths,
            Path::new("companion/run-1/screenshots/shot.png"),
            PathCheck::ForbiddenRoot,
        );
        assert!(!session.join("companion").exists());
    }
}

#[test]
fn metadata_backup_dir_is_classified_without_being_opened() {
    let temp = tempfile::tempdir().expect("tempdir");
    let blocker = temp.path().join("backup-blocker");
    fs::write(&blocker, b"regular file; a child path cannot be opened").expect("blocker");
    let backup_dir = blocker.join("NMS-20261206T150000Z");
    let backup_text = backup_dir.to_string_lossy().into_owned();

    let roots = SafetyRoots::from_roots(&[], Some(&backup_text));

    assert_eq!(roots.roots(), std::slice::from_ref(&backup_text));
    assert_eq!(
        roots.classify(&backup_dir.join("run-record.json").to_string_lossy()),
        Decision::Ask
    );
    assert!(
        fs::metadata(&backup_dir).is_err(),
        "the unopenable metadata backup_dir must remain untouched"
    );
    assert_eq!(
        fs::read(&blocker).expect("blocker contents"),
        b"regular file; a child path cannot be opened"
    );

    let fixture = SessionFixture::new();
    let paths = SessionPaths::new(&fixture.output, SESSION_ID, &roots).expect("valid session");
    assert!(
        paths
            .authorize_run_record(Path::new("companion/run-1/run-record.json"))
            .is_ok(),
        "an unrelated metadata backup_dir must not block normal session writes"
    );
    let direct = backup_dir.join("run-record.json");
    assert_all_writes_refused(&paths, &direct, PathCheck::Containment);
    assert!(!backup_dir.exists());
}

#[test]
fn junction_and_reparse_escapes_fail_closed() {
    let fixture = SessionFixture::new();
    let outside = fixture.temp_root().join("junction-target");
    fs::create_dir(&outside).expect("outside target");
    let outside_file = outside.join("existing.txt");
    fs::write(&outside_file, b"outside evidence").expect("outside file");
    let link = fixture.session.join("linked-outside");

    if !create_directory_link(&link, &outside) {
        eprintln!(
            "SKIPPED: the platform did not permit a junction/reparse-point fixture; \
             the junction escape case was not exercised"
        );
        return;
    }

    let roots = SessionFixture::empty_roots();
    let paths = fixture.paths(&roots);
    for destination in [
        PathBuf::from("linked-outside"),
        PathBuf::from("linked-outside/new-record.json"),
        PathBuf::from("linked-outside/existing.txt"),
        link.join("absolute-record.json"),
    ] {
        assert_all_writes_refused(&paths, &destination, PathCheck::Containment);
    }
    assert_eq!(
        fs::read(&outside_file).expect("outside file"),
        b"outside evidence"
    );
    assert_eq!(directory_names(&outside), vec!["existing.txt".to_owned()]);

    // A link whose resolved directory name differs from the requested id is
    // a mismatched session identity, not an attachable Session_Directory.
    let alias = fixture.output.join("alias-session");
    if create_directory_link(&alias, &fixture.session) {
        let error = SessionPaths::new(&fixture.output, "alias-session", &roots)
            .expect_err("resolved directory name must match the requested id");
        assert_eq!(
            error.check(),
            SafetyCheck::Path(PathCheck::SessionDirectory)
        );
        assert!(error.reason().contains("does not match"));
    } else {
        eprintln!("SKIPPED: could not create the mismatched-id directory link");
    }

    // A link whose resolved directory has the requested name but is nested
    // below another directory is still not the output root's direct child.
    let nested_temp = tempfile::tempdir().expect("tempdir");
    let output = nested_temp.path().join("output");
    let target = output.join("nested").join(SESSION_ID);
    fs::create_dir_all(&target).expect("nested target");
    let direct_child_link = output.join(SESSION_ID);
    if create_directory_link(&direct_child_link, &target) {
        let error = SessionPaths::new(&output, SESSION_ID, &roots)
            .expect_err("a nested resolved Session_Directory is not a direct child");
        assert_eq!(
            error.check(),
            SafetyCheck::Path(PathCheck::SessionDirectory)
        );
    } else {
        eprintln!("SKIPPED: could not create the direct-child directory link");
    }
}

#[test]
fn session_inputs_are_opened_read_only_and_never_modified() {
    let temp = tempfile::tempdir().expect("tempdir");
    let output = temp.path().join("output");
    let session = output.join(SESSION_ID);
    fs::create_dir_all(&session).expect("session directory");
    let backup_dir = temp.path().join("metadata-backup-not-created");
    let backup_text = backup_dir.to_string_lossy().into_owned();
    let metadata = metadata_text(SESSION_ID, &["take_trace"], Some(&backup_text));
    let log = log_text(SESSION_ID, &["take_trace"]);
    let metadata_path = session.join("session.json");
    let log_path = session.join("session.jsonl");
    fs::write(&metadata_path, &metadata).expect("metadata");
    fs::write(&log_path, &log).expect("log");

    let metadata_before = fs::read(&metadata_path).expect("metadata bytes");
    let log_before = fs::read(&log_path).expect("log bytes");
    let names_before = directory_names(&session);
    let _metadata_read_only = ReadOnlyGuard::set(&metadata_path);
    let _log_read_only = ReadOnlyGuard::set(&log_path);
    let _metadata_handle = hold_denying_writes(&metadata_path);
    let _log_handle = hold_denying_writes(&log_path);

    let roots = SafetyRoots::from_roots(&[], Some(&backup_text));
    let paths = SessionPaths::new(&output, SESSION_ID, &roots).expect("valid session paths");
    let catalog = SessionCatalog::new(&output, definitions());
    let entry = catalog
        .entries()
        .iter()
        .find(|entry| entry.directory_name == SESSION_ID)
        .expect("catalog entry");
    assert_eq!(entry.state, SessionEntryState::Ready);
    assert_eq!(entry.backup_dir(), Some(backup_text.as_str()));
    let attachment = catalog.attach(entry, None).expect("compatible attachment");
    assert_eq!(attachment.probe, "take_trace");

    let mut poller = TailPoller::new(&log_path);
    let outcome = poller.poll_once_at(TailTime::from_unix_ms(1_000));
    assert!(outcome.log_present);
    assert_eq!(outcome.bytes_read, log.len() as u64);

    let authorized = paths
        .authorize_run_record(Path::new("companion/run-1/run-record.json"))
        .expect("normal evidence destination");
    assert_eq!(
        authorized.relative().as_str(),
        "companion/run-1/run-record.json"
    );

    // Session_Metadata and Session_Log are read-only inputs even when they are
    // the explicit write destination.
    for name in ["session.json", "session.jsonl", "SESSION.JSON"] {
        assert_all_writes_refused(&paths, Path::new(name), PathCheck::ProtectedSessionFile);
    }

    assert_eq!(
        fs::read(&metadata_path).expect("metadata bytes"),
        metadata_before
    );
    assert_eq!(fs::read(&log_path).expect("log bytes"), log_before);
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
    assert_eq!(
        directory_names(&session),
        names_before,
        "discovery, tailing, and authorization must not create or delete session files"
    );
    assert!(
        !backup_dir.exists(),
        "the metadata backup_dir must not be opened or created"
    );
}
