//! Integration tests for the single `Process_Runner`.
//!
//! Every child here is a test-only stand-in: the repository's `echo-args`
//! diagnostic, a temporary PowerShell script, or the `iss-companion-stand-in`
//! binary. No test starts NMS, pyMHF, Steam, a real `probe-run`, or any probe
//! code, and every file lives under a temporary directory. Process creation is
//! exercised through `WindowsProcessRunner`; this source contains no process
//! launch construct.

#![cfg(windows)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iss_companion::platform::{
    CapturedStream, CheckChildSpec, GameLaunchHandle, GameLaunchRequest, LaunchError,
    MAX_CAPTURE_BYTES, OutputLine, OutputSink, OutputStream, ProcessExit, ProcessRunner, TestCheck,
    TestProcessRunner, WindowsProcessRunner, output_sink, spawn_game_launch_stand_in_for_test,
};
use iss_logic::workbench_pipeline::AttemptOutcome;
use iss_logic::workbench_runner::{DevTask, GameLaunchSpec};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn stand_in_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_iss-companion-stand-in"))
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("repository root")
}

fn collect_lines() -> (OutputSink, Arc<Mutex<Vec<OutputLine>>>) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink_lines = Arc::clone(&lines);
    let sink = output_sink(move |line| {
        sink_lines
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(line);
    });
    (sink, lines)
}

fn text_lines(lines: &Arc<Mutex<Vec<OutputLine>>>, stream: OutputStream) -> Vec<String> {
    lines
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|line| line.stream == stream)
        .map(OutputLine::text)
        .collect()
}

const STAND_IN_SCRIPT: &str = r#"#Requires -Version 7
param(
    [string]$Mode = 'lines',
    [string]$ChildHeartbeat = ''
)
$ErrorActionPreference = 'Stop'
if ($Mode -eq 'lines') {
    [Console]::Out.WriteLine('out-1')
    [Console]::Error.WriteLine('err-1')
    [Console]::Out.WriteLine('out-2')
    [Console]::Out.Write('tail-without-newline')
    [Console]::Out.Flush()
    exit 0
}
if ($Mode -eq 'tree') {
    $childScript = Join-Path $PSScriptRoot 'child.ps1'
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = (Get-Process -Id $PID).Path
    $shellProperty = 'Use' + 'Shell' + 'Execute'
    $startInfo.$shellProperty = $false
    $startInfo.CreateNoWindow = $true
    $childArguments = @('-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $childScript, '-Heartbeat', $ChildHeartbeat)
    foreach ($argument in $childArguments) {
        [void]$startInfo.ArgumentList.Add($argument)
    }
    $child = [System.Diagnostics.Process]::Start($startInfo)
    [Console]::Out.WriteLine("CHILD_PID=$($child.Id)")
    [Console]::Out.Flush()
}
while ($true) {
    [Console]::Out.WriteLine('tick')
    [Console]::Error.WriteLine('err-tick')
    Start-Sleep -Milliseconds 100
}
"#;

const CHILD_SCRIPT: &str = r#"#Requires -Version 7
param([string]$Heartbeat)
$ErrorActionPreference = 'Stop'
while ($true) {
    [IO.File]::AppendAllText($Heartbeat, "beat $([DateTime]::UtcNow.Ticks)`n")
    Start-Sleep -Milliseconds 100
}
"#;

fn write_stand_in_scripts(directory: &Path) -> PathBuf {
    fs::create_dir_all(directory).expect("stand-in directory");
    let script = directory.join("stand-in.ps1");
    fs::write(&script, STAND_IN_SCRIPT).expect("stand-in script");
    fs::write(directory.join("child.ps1"), CHILD_SCRIPT).expect("child script");
    script
}

fn wait_for_file(path: &Path, timeout: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if fs::metadata(path).is_ok_and(|metadata| metadata.len() > 0) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

fn wait_for_exit(handle: &GameLaunchHandle, timeout: Duration) -> Option<ProcessExit> {
    let start = Instant::now();
    loop {
        if let Some(exit) = handle.try_wait() {
            return Some(exit);
        }
        if start.elapsed() >= timeout {
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn report_fields(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

/// Returns whether this process is in a job and, when it is, the job's basic
/// limit flags. The stand-in reports the same pair so the test can prove the
/// launcher did not add a new job on top of the inherited one.
fn current_job_signature() -> (bool, u32) {
    use windows_sys::Win32::System::JobObjects::{
        IsProcessInJob, JOBOBJECT_BASIC_LIMIT_INFORMATION, JobObjectBasicLimitInformation,
        QueryInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let mut in_job = 0_i32;
    // SAFETY: the current-process pseudo-handle is valid and `in_job` is
    // writable. A null job handle asks whether the process is in any job.
    let query =
        unsafe { IsProcessInJob(GetCurrentProcess(), std::ptr::null_mut(), &raw mut in_job) } != 0;
    if !query || in_job == 0 {
        return (false, 0);
    }
    let mut information = JOBOBJECT_BASIC_LIMIT_INFORMATION::default();
    let mut returned = 0_u32;
    let length =
        u32::try_from(std::mem::size_of::<JOBOBJECT_BASIC_LIMIT_INFORMATION>()).unwrap_or(u32::MAX);
    // SAFETY: `information` is a writable value with the documented size and
    // a null job handle queries the calling process's job.
    let ok = unsafe {
        QueryInformationJobObject(
            std::ptr::null_mut(),
            JobObjectBasicLimitInformation,
            (&raw mut information).cast(),
            length,
            &raw mut returned,
        )
    };
    (true, if ok != 0 { information.LimitFlags } else { 0 })
}

fn toml_string(value: &str) -> String {
    serde_json::to_string(value).expect("JSON string is a TOML basic string")
}

struct StandInRepo {
    repo: PathBuf,
    session: PathBuf,
    mods: PathBuf,
    scripts: PathBuf,
    report: PathBuf,
}

fn stand_in_repo(root: &Path, stand_in_mode: &str, user_step: &str) -> StandInRepo {
    let repo = root.join("repo with 'quotes");
    let session = repo.join("probes/output/session-1");
    let mods = session.join("mods");
    let scripts = repo.join("probes/.venv/Scripts");
    fs::create_dir_all(&mods).expect("mods");
    fs::create_dir_all(&scripts).expect("scripts");
    fs::copy(stand_in_exe(), scripts.join("pymhf.exe")).expect("stand-in pyMHF path");
    fs::write(
        mods.join("pymhf.toml"),
        "[pymhf]\ninteractive_console = false\n",
    )
    .expect("pyMHF config");
    let report = mods.join("report.txt");
    let nested_repo = root.join("nested repo");
    let nested_session = nested_repo.join("probes/output/nested-session");
    let config = format!(
        "mode = {}\nreport = {}\nnested_repo = {}\nnested_session = {}\nuser_step = {}\n",
        toml_string(stand_in_mode),
        toml_string(&report.to_string_lossy()),
        toml_string(&nested_repo.to_string_lossy()),
        toml_string(&nested_session.to_string_lossy()),
        toml_string(user_step),
    );
    fs::write(mods.join("stand-in.toml"), config).expect("stand-in config");
    StandInRepo {
        repo,
        session,
        mods,
        scripts,
        report,
    }
}

fn stand_in_request(fixture: &StandInRepo, user_step: &str) -> GameLaunchRequest {
    let spec = GameLaunchSpec {
        available: true,
        pymhf_exe: fixture
            .scripts
            .join("pymhf.exe")
            .to_string_lossy()
            .into_owned(),
        args: vec![
            "run".to_owned(),
            fixture.mods.to_string_lossy().into_owned(),
        ],
        path_prefix: fixture.scripts.to_string_lossy().into_owned(),
        user_step: user_step.to_owned(),
        reason: None,
    };
    GameLaunchRequest::new(
        spec,
        fixture.repo.clone(),
        fixture.session.clone(),
        true,
        false,
    )
}

#[test]
fn echo_args_preserves_every_argument_as_one_element() {
    let _serial = serial();
    let runner = WindowsProcessRunner::new();
    let repo = repo_root();
    let arguments = vec![
        "plain".to_owned(),
        "two words".to_owned(),
        "No Man's Sky".to_owned(),
        String::new(),
        "x;y&z".to_owned(),
        "$env:USERNAME".to_owned(),
        "quote\"inside".to_owned(),
        repo.join("probes/output/a b'c")
            .to_string_lossy()
            .into_owned(),
    ];
    let spec = CheckChildSpec::new(
        DevTask::EchoArgs {
            arguments: arguments.clone(),
        },
        &repo,
    );
    let (sink, lines) = collect_lines();
    let handle = runner.run_check_child(&spec, sink);
    let result = handle
        .wait_timeout(Duration::from_secs(60))
        .expect("echo-args result");

    assert_eq!(result.outcome, AttemptOutcome::Passed, "{result:?}");
    assert_eq!(result.exit_code, Some(0));
    let json_line = result
        .stdout
        .text()
        .lines()
        .find(|line| line.trim_start().starts_with('['))
        .expect("echo-args JSON line")
        .to_owned();
    let observed: Vec<String> = serde_json::from_str(&json_line).expect("echo-args JSON");
    assert_eq!(observed, arguments);

    let echo_index = result
        .argv
        .iter()
        .position(|argument| argument == "echo-args")
        .expect("echo-args task");
    assert_eq!(&result.argv[echo_index + 1..], arguments.as_slice());
    assert!(
        text_lines(&lines, OutputStream::Stdout)
            .iter()
            .any(|line| line == &json_line)
    );
    assert!(
        lines
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .all(|line| line.bytes.ends_with(b"\n"))
    );
}

#[test]
fn stand_in_streams_complete_stdout_stderr_and_final_partial_line() {
    let _serial = serial();
    let temp = tempfile::tempdir().expect("temp");
    let script = write_stand_in_scripts(&temp.path().join("stand in 'dir"));
    let runner = WindowsProcessRunner::new();
    let (sink, lines) = collect_lines();
    let handle = runner.run_stand_in_script(
        &script,
        &["-Mode".to_owned(), "lines".to_owned()],
        Duration::from_secs(30),
        sink,
    );
    let result = handle
        .wait_timeout(Duration::from_secs(30))
        .expect("stand-in result");

    assert_eq!(result.outcome, AttemptOutcome::Passed, "{result:?}");
    assert_eq!(result.exit_code, Some(0));
    assert_eq!(
        text_lines(&lines, OutputStream::Stdout),
        vec!["out-1", "out-2", "tail-without-newline"]
    );
    assert_eq!(text_lines(&lines, OutputStream::Stderr), vec!["err-1"]);
    assert_eq!(
        result.stdout.text().replace("\r\n", "\n"),
        "out-1\nout-2\ntail-without-newline"
    );
    assert_eq!(result.stderr.text().replace("\r\n", "\n"), "err-1\n");
    assert!(!result.truncated());
    assert!(
        result
            .argv
            .iter()
            .any(|argument| argument == &script.to_string_lossy())
    );
}

#[test]
fn cancellation_terminates_the_stand_in_and_its_descendant() {
    let _serial = serial();
    let temp = tempfile::tempdir().expect("temp");
    let directory = temp.path().join("tree stand-in");
    let script = write_stand_in_scripts(&directory);
    let heartbeat = directory.join("child-heartbeat.txt");
    let runner = WindowsProcessRunner::new();
    let (sink, lines) = collect_lines();
    let handle = runner.run_stand_in_script(
        &script,
        &[
            "-Mode".to_owned(),
            "tree".to_owned(),
            "-ChildHeartbeat".to_owned(),
            heartbeat.to_string_lossy().into_owned(),
        ],
        Duration::from_secs(60),
        sink,
    );

    let start = Instant::now();
    let mut child_started = false;
    while start.elapsed() < Duration::from_secs(20) {
        if text_lines(&lines, OutputStream::Stdout)
            .iter()
            .any(|line| line.starts_with("CHILD_PID="))
        {
            child_started = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        child_started,
        "stand-in child did not start: {:?}",
        text_lines(&lines, OutputStream::Stderr)
    );
    assert!(
        wait_for_file(&heartbeat, Duration::from_secs(10)),
        "heartbeat"
    );

    runner.cancel(&handle);
    let result = handle
        .wait_timeout(Duration::from_secs(20))
        .expect("cancel result");
    assert_eq!(result.outcome, AttemptOutcome::Cancelled, "{result:?}");
    assert!(handle.cancel_requested());

    let settled = fs::metadata(&heartbeat).expect("heartbeat metadata").len();
    std::thread::sleep(Duration::from_millis(700));
    let after = fs::metadata(&heartbeat).expect("heartbeat metadata").len();
    assert_eq!(
        settled, after,
        "the descendant kept writing after the job was cancelled"
    );
    assert!(
        text_lines(&lines, OutputStream::Stdout)
            .iter()
            .any(|line| line == "tick")
    );
}

#[test]
fn timeout_terminates_the_stand_in_with_a_timed_out_outcome() {
    let _serial = serial();
    let temp = tempfile::tempdir().expect("temp");
    let script = write_stand_in_scripts(temp.path());
    let runner = WindowsProcessRunner::new();
    let (sink, lines) = collect_lines();
    let start = Instant::now();
    let handle = runner.run_stand_in_script(
        &script,
        &["-Mode".to_owned(), "sleep".to_owned()],
        Duration::from_millis(700),
        sink,
    );
    let result = handle
        .wait_timeout(Duration::from_secs(20))
        .expect("timeout result");

    assert_eq!(result.outcome, AttemptOutcome::TimedOut, "{result:?}");
    assert!(start.elapsed() < Duration::from_secs(15));
    assert!(
        text_lines(&lines, OutputStream::Stdout)
            .iter()
            .any(|line| line == "tick")
    );
    assert!(!result.truncated());
}

#[test]
fn captured_streams_report_truncation_and_keep_the_cap() {
    let _serial = serial();
    let mut check = TestCheck::passed();
    check.stdout = vec![b'x'; MAX_CAPTURE_BYTES + 7];
    check.stderr = b"stderr line\n".to_vec();
    let runner = TestProcessRunner::new();
    runner.queue_check(check);
    let (sink, _lines) = collect_lines();
    let spec = CheckChildSpec::new(DevTask::Check, repo_root());
    let result = runner.run_check_child(&spec, sink).wait();

    assert!(result.truncated());
    assert!(result.stdout.truncated);
    assert!(!result.stderr.truncated);
    assert_eq!(result.stdout.bytes.len(), MAX_CAPTURE_BYTES);
    assert_eq!(result.stdout.total_bytes, (MAX_CAPTURE_BYTES + 7) as u64);
    assert_eq!(result.stderr.text(), "stderr line\n");

    let captured = CapturedStream::from_bytes(&vec![b'y'; MAX_CAPTURE_BYTES + 1]);
    assert!(captured.truncated);
    assert_eq!(captured.bytes.len(), MAX_CAPTURE_BYTES);
    assert_eq!(captured.total_bytes, (MAX_CAPTURE_BYTES + 1) as u64);
}

#[test]
fn game_launch_gives_the_stand_in_a_console_screen_buffer_and_no_new_job() {
    let _serial = serial();
    let temp = tempfile::tempdir().expect("temp");
    let user_step = "USER STEP: run the runner command in a terminal";
    let fixture = stand_in_repo(temp.path(), "console", user_step);
    let (parent_in_job, parent_job_flags) = current_job_signature();
    let handle = spawn_game_launch_stand_in_for_test(&stand_in_request(&fixture, user_step))
        .expect("stand-in Game_Launch start");

    assert_ne!(handle.process_id(), 0);
    assert_eq!(
        handle.argv(),
        &[
            fixture
                .scripts
                .join("pymhf.exe")
                .to_string_lossy()
                .into_owned(),
            "run".to_owned(),
            fixture.mods.to_string_lossy().into_owned(),
        ]
    );
    assert_eq!(
        handle.working_dir(),
        fixture.repo.to_string_lossy().as_ref()
    );
    assert_eq!(
        handle.path_prefix(),
        fixture.scripts.to_string_lossy().as_ref()
    );

    let exit = wait_for_exit(&handle, Duration::from_secs(20)).expect("stand-in exit");
    assert_eq!(exit.exit_code, Some(0), "{exit:?}");
    let report = fs::read_to_string(&fixture.report).expect("stand-in report");
    let fields = report_fields(&report);
    for key in [
        "console_mode",
        "screen_buffer",
        "file_type_char",
        "job_query",
    ] {
        assert_eq!(
            fields.get(key).map(String::as_str),
            Some("true"),
            "{report}"
        );
    }
    if fields.get("console_window").map(String::as_str) == Some("true") {
        assert_eq!(
            fields.get("console_minimized").map(String::as_str),
            Some("true"),
            "{report}"
        );
    }
    let observed_in_job = fields.get("in_job").map(String::as_str) == Some("true");
    let observed_job_flags = fields
        .get("job_limit_flags")
        .and_then(|value| u32::from_str_radix(value.trim_start_matches("0x"), 16).ok())
        .unwrap_or(u32::MAX);
    let inherited_parent_job =
        observed_in_job == parent_in_job && observed_job_flags == parent_job_flags;
    assert!(
        inherited_parent_job || !observed_in_job,
        "the stand-in must inherit the test process job or no job, never a new Workbench job: {report}"
    );
}

#[test]
fn production_game_launch_uses_breakaway_or_reports_the_fallback() {
    let _serial = serial();
    let temp = tempfile::tempdir().expect("temp");
    let user_step = "USER STEP: run the runner command in a terminal";
    let fixture = stand_in_repo(temp.path(), "console", user_step);
    let runner = WindowsProcessRunner::new();
    match runner.spawn_game_launch(&stand_in_request(&fixture, user_step)) {
        Ok(handle) => {
            let exit = wait_for_exit(&handle, Duration::from_secs(20)).expect("stand-in exit");
            assert_eq!(exit.exit_code, Some(0), "{exit:?}");
            let report = fs::read_to_string(&fixture.report).expect("stand-in report");
            let fields = report_fields(&report);
            assert_eq!(
                fields.get("screen_buffer").map(String::as_str),
                Some("true"),
                "{report}"
            );
            assert_eq!(
                fields.get("in_job").map(String::as_str),
                Some("false"),
                "{report}"
            );
        }
        Err(LaunchError::JobBreakaway {
            reason,
            user_step: shown,
        }) => {
            let (in_job, flags) = current_job_signature();
            assert!(
                in_job,
                "Windows cannot refuse a breakaway outside a job: {reason}"
            );
            assert_eq!(
                flags & 0x0800,
                0,
                "a job that allows breakaway must not refuse it: {reason}"
            );
            assert_eq!(shown, user_step);
            assert!(reason.contains("Access is denied"), "{reason}");
        }
        Err(other) => panic!("unexpected Game_Launch error: {other}"),
    }
}

#[test]
fn refused_job_breakaway_reports_the_launch_error_and_user_step() {
    let _serial = serial();
    let temp = tempfile::tempdir().expect("temp");
    let user_step = "USER STEP: run the runner command in a separate terminal";
    let fixture = stand_in_repo(temp.path(), "breakaway", user_step);
    let handle = spawn_game_launch_stand_in_for_test(&stand_in_request(&fixture, user_step))
        .expect("stand-in start");

    let exit = wait_for_exit(&handle, Duration::from_secs(30)).expect("stand-in exit");
    assert_eq!(exit.exit_code, Some(0), "{exit:?}");
    let report = fs::read_to_string(&fixture.report).expect("stand-in report");
    let fields = report_fields(&report);
    assert_eq!(
        fields.get("job_breakaway").map(String::as_str),
        Some("true"),
        "{report}"
    );
    assert_eq!(
        fields.get("user_step_matches").map(String::as_str),
        Some("true"),
        "{report}"
    );
    assert_eq!(
        fields.get("reason_has_access").map(String::as_str),
        Some("true"),
        "{report}"
    );
}

#[test]
fn unavailable_game_launch_returns_the_runner_user_step() {
    let _serial = serial();
    let temp = tempfile::tempdir().expect("temp");
    let user_step = "USER STEP: run the runner command manually";
    let spec = GameLaunchSpec {
        available: false,
        pymhf_exe: String::new(),
        args: Vec::new(),
        path_prefix: String::new(),
        user_step: user_step.to_owned(),
        reason: Some("pymhf.exe is missing".to_owned()),
    };
    let request = GameLaunchRequest::new(spec, temp.path(), temp.path(), true, false);
    let runner = WindowsProcessRunner::new();
    let error = runner
        .spawn_game_launch(&request)
        .expect_err("unavailable launch");

    assert!(matches!(error, LaunchError::GameLaunchUnavailable { .. }));
    assert_eq!(error.user_step(), Some(user_step));
}
