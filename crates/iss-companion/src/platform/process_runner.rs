//! The single `Process_Runner` module.
//!
//! Every child process the Workbench starts comes from this module and from
//! the fixed [`AllowlistedCommand`] vocabulary: a `Dev_Task` through the
//! verified full 64-bit PowerShell 7 path, the runner-produced `Game_Launch`,
//! or one user-requested Explorer folder open. Arguments are passed as a
//! vector; no shell command string is built for a shell to interpret.
//!
//! `Check` children run with piped stdout and stderr, no console window, and a
//! per-child kill-on-close job object. Cancelling or timing out terminates the
//! job, which terminates the whole child tree. The `Game_Launch` is different
//! by design: it gets its own new console, is not redirected, is never placed
//! in a job, and has no operation here that can stop or signal it. Opening a
//! folder starts Explorer without waiting for it.
//!
//! Nothing in this module inspects another process, reads or writes another
//! process's memory, registers a global hotkey, or captures a screen.

use std::collections::VecDeque;
use std::fmt;
use std::fs;
use std::io;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use iss_logic::workbench_pipeline::AttemptOutcome;
use iss_logic::workbench_runner::{
    AllowlistedCommand, DevTask, EXPLORER_EXE, GameLaunchSpec, POWERSHELL_7_X64,
};

use crate::safety::SafetyRoots;

/// Timeout for the `check` `Dev_Task`.
pub const CHECK_TIMEOUT: Duration = Duration::from_mins(30);
/// Timeout for `test-probes` and a dry-run `probe-run`.
pub const STANDARD_TIMEOUT: Duration = Duration::from_mins(15);
/// Timeout for a real `probe-run`.
pub const REAL_RUN_TIMEOUT: Duration = Duration::from_mins(60);
/// Timeout for `probe-check`.
pub const PROBE_CHECK_TIMEOUT: Duration = Duration::from_mins(10);
/// Timeout for the test-only `echo-args` command.
pub const ECHO_ARGS_TIMEOUT: Duration = Duration::from_mins(1);

/// Maximum bytes retained per stdout or stderr stream.
pub const MAX_CAPTURE_BYTES: usize = 16 * 1024 * 1024;

const POLL_INTERVAL: Duration = Duration::from_millis(25);
const READ_CHUNK_BYTES: usize = 8192;
const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
const PE32_PLUS_MAGIC: u16 = 0x020b;

static NEXT_CHECK_ID: AtomicU64 = AtomicU64::new(1);

/// Returns the required timeout for one `Dev_Task`.
#[must_use]
pub const fn timeout_for(task: &DevTask) -> Duration {
    match task {
        DevTask::Check => CHECK_TIMEOUT,
        DevTask::TestProbes | DevTask::ProbeRun { dry_run: true, .. } => STANDARD_TIMEOUT,
        DevTask::ProbeRun { dry_run: false, .. } => REAL_RUN_TIMEOUT,
        DevTask::ProbeCheck { .. } => PROBE_CHECK_TIMEOUT,
        DevTask::EchoArgs { .. } => ECHO_ARGS_TIMEOUT,
    }
}

/// One stdout or stderr line received from a `Check_Child`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputLine {
    /// Stream that produced the line.
    pub stream: OutputStream,
    /// Complete line bytes, including the line ending when present.
    pub bytes: Vec<u8>,
}

impl OutputLine {
    /// Creates a line from raw bytes.
    #[must_use]
    pub fn new(stream: OutputStream, bytes: Vec<u8>) -> Self {
        Self { stream, bytes }
    }

    /// Creates a text line with one trailing newline.
    #[must_use]
    pub fn text_line(stream: OutputStream, text: &str) -> Self {
        let mut bytes = text.as_bytes().to_vec();
        if !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
        Self { stream, bytes }
    }

    /// Lossy UTF-8 text without the trailing line ending.
    #[must_use]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes)
            .trim_end_matches(['\r', '\n'])
            .to_owned()
    }
}

/// Which standard stream produced an [`OutputLine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutputStream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

impl OutputStream {
    /// Stable stream label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        }
    }
}

impl fmt::Display for OutputStream {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Bytes retained from one child stream.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CapturedStream {
    /// Retained bytes, capped at [`MAX_CAPTURE_BYTES`].
    pub bytes: Vec<u8>,
    /// Total bytes produced by the child, including bytes not retained.
    pub total_bytes: u64,
    /// True when the child produced more than [`MAX_CAPTURE_BYTES`].
    pub truncated: bool,
    /// Read failure, when the stream could not be drained completely.
    pub read_error: Option<String>,
}

impl CapturedStream {
    fn push(&mut self, chunk: &[u8]) {
        self.total_bytes = self
            .total_bytes
            .saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        let remaining = MAX_CAPTURE_BYTES.saturating_sub(self.bytes.len());
        if remaining > 0 {
            self.bytes
                .extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        }
        self.truncated |= self.total_bytes > MAX_CAPTURE_BYTES as u64;
    }

    /// Builds a captured stream from test or fixture bytes.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut captured = Self::default();
        captured.push(bytes);
        captured
    }

    /// Retained bytes as lossy UTF-8 text.
    #[must_use]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// A `Dev_Task` child to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckChildSpec {
    /// Allowlisted task; `EchoArgs` is the test-only diagnostic.
    pub task: DevTask,
    /// Repository root, used as the working directory and to build
    /// `<repo>\tools\dev.ps1`.
    pub repo_root: PathBuf,
    /// Time before the job is terminated and the outcome is `timed-out`.
    pub timeout: Duration,
}

impl CheckChildSpec {
    /// Builds a spec with the required timeout for `task`.
    #[must_use]
    pub fn new(task: DevTask, repo_root: impl Into<PathBuf>) -> Self {
        let timeout = timeout_for(&task);
        Self {
            task,
            repo_root: repo_root.into(),
            timeout,
        }
    }

    /// Overrides the timeout. Intended for tests of the timeout path.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The allowlisted command for this child.
    #[must_use]
    pub fn command(&self) -> AllowlistedCommand {
        AllowlistedCommand::from(self.task.clone())
    }

    /// Arguments after the verified PowerShell executable.
    #[must_use]
    pub fn arguments(&self) -> Vec<String> {
        self.command().arguments(&self.repo_root_text())
    }

    /// Full argument vector including the standard 64-bit PowerShell path.
    #[must_use]
    pub fn argv(&self) -> Vec<String> {
        self.command().argv(&self.repo_root_text())
    }

    /// Repository root as text for the pure argument builder.
    #[must_use]
    pub fn repo_root_text(&self) -> String {
        self.repo_root.to_string_lossy().into_owned()
    }
}

/// The recorded result of one `Check_Child`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckChildResult {
    /// Allowlisted command that was started.
    pub command: AllowlistedCommand,
    /// Full argument vector, including the executable.
    pub argv: Vec<String>,
    /// Working directory.
    pub cwd: String,
    /// RFC 3339 start time.
    pub started_at: String,
    /// RFC 3339 end time.
    pub ended_at: String,
    /// Process exit code, when a process started and exited.
    pub exit_code: Option<i32>,
    /// Terminal outcome.
    pub outcome: AttemptOutcome,
    /// Retained stdout bytes.
    pub stdout: CapturedStream,
    /// Retained stderr bytes.
    pub stderr: CapturedStream,
    /// Launch or supervision failure detail.
    pub error: Option<String>,
}

impl CheckChildResult {
    fn launch_error(
        command: AllowlistedCommand,
        argv: Vec<String>,
        cwd: String,
        started_at: String,
        error: impl Into<String>,
    ) -> Self {
        Self {
            command,
            argv,
            cwd,
            started_at,
            ended_at: now_rfc3339(),
            exit_code: None,
            outcome: AttemptOutcome::LaunchError,
            stdout: CapturedStream::default(),
            stderr: CapturedStream::default(),
            error: Some(error.into()),
        }
    }

    /// True when either retained stream exceeded the 16 MiB evidence limit.
    #[must_use]
    pub fn truncated(&self) -> bool {
        self.stdout.truncated || self.stderr.truncated
    }
}

/// A refused process launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    /// PowerShell is missing, is not 64-bit x86-64, or is in a 32-bit
    /// `Program Files (x86)` directory.
    PowerShell { path: String, reason: String },
    /// A `Check_Child` could not be started or supervised.
    CheckChild { path: String, reason: String },
    /// The runner reported the `Game_Launch` unavailable.
    GameLaunchUnavailable { reason: String, user_step: String },
    /// A `Game_Launch` precondition failed.
    GameLaunchPrecheck {
        check: &'static str,
        reason: String,
        user_step: String,
    },
    /// Windows refused the job breakaway, so no `Game_Launch` started.
    JobBreakaway { reason: String, user_step: String },
    /// A folder could not be authorized or Explorer could not be started.
    FolderOpen { path: String, reason: String },
}

impl LaunchError {
    /// Path associated with the failure, when there is one.
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::PowerShell { path, .. }
            | Self::CheckChild { path, .. }
            | Self::FolderOpen { path, .. } => Some(path),
            Self::GameLaunchUnavailable { .. }
            | Self::GameLaunchPrecheck { .. }
            | Self::JobBreakaway { .. } => None,
        }
    }

    /// Human-readable failure reason.
    #[must_use]
    pub fn reason(&self) -> &str {
        match self {
            Self::PowerShell { reason, .. }
            | Self::CheckChild { reason, .. }
            | Self::GameLaunchUnavailable { reason, .. }
            | Self::GameLaunchPrecheck { reason, .. }
            | Self::JobBreakaway { reason, .. }
            | Self::FolderOpen { reason, .. } => reason,
        }
    }

    /// Manual fallback command for a failed `Game_Launch`.
    #[must_use]
    pub fn user_step(&self) -> Option<&str> {
        match self {
            Self::GameLaunchUnavailable { user_step, .. }
            | Self::GameLaunchPrecheck { user_step, .. }
            | Self::JobBreakaway { user_step, .. } => Some(user_step),
            Self::PowerShell { .. } | Self::CheckChild { .. } | Self::FolderOpen { .. } => None,
        }
    }

    /// True when Windows refused the job breakaway.
    #[must_use]
    pub const fn is_job_breakaway(&self) -> bool {
        matches!(self, Self::JobBreakaway { .. })
    }
}

impl fmt::Display for LaunchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PowerShell { path, reason } => {
                write!(
                    formatter,
                    "PowerShell 7 launch refused for {path}: {reason}"
                )
            }
            Self::CheckChild { path, reason } => {
                write!(formatter, "check child launch failed for {path}: {reason}")
            }
            Self::GameLaunchUnavailable { reason, .. } => {
                write!(formatter, "Game_Launch unavailable: {reason}")
            }
            Self::GameLaunchPrecheck { check, reason, .. } => {
                write!(formatter, "Game_Launch pre-check {check} failed: {reason}")
            }
            Self::JobBreakaway { reason, .. } => {
                write!(formatter, "Game_Launch job breakaway was refused: {reason}")
            }
            Self::FolderOpen { path, reason } => {
                write!(formatter, "cannot open folder {path}: {reason}")
            }
        }
    }
}

impl std::error::Error for LaunchError {}

/// A folder the user may open in Explorer.
///
/// Construction verifies that the folder exists, is readable, and does not
/// resolve under a `Protected_Root`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedReadPath {
    path: PathBuf,
}

impl AuthorizedReadPath {
    /// Authorizes an existing, readable folder for an explicit user open.
    pub fn authorize(
        path: impl Into<PathBuf>,
        safety_roots: &SafetyRoots,
    ) -> Result<Self, LaunchError> {
        let path = path.into();
        let text = path.to_string_lossy().into_owned();
        if text.is_empty() || !path.is_absolute() {
            return Err(LaunchError::FolderOpen {
                path: text,
                reason: "the folder must be a non-empty absolute path".to_owned(),
            });
        }
        if safety_roots.classify(&text) == iss_logic::path_guard::Decision::Ask {
            return Err(LaunchError::FolderOpen {
                path: text,
                reason: "the folder is under a protected game, saves, or backup root".to_owned(),
            });
        }
        let metadata = fs::metadata(&path).map_err(|error| LaunchError::FolderOpen {
            path: text.clone(),
            reason: format!("cannot inspect the folder: {error}"),
        })?;
        if !metadata.is_dir() {
            return Err(LaunchError::FolderOpen {
                path: text,
                reason: "the path is not a directory".to_owned(),
            });
        }
        fs::read_dir(&path).map_err(|error| LaunchError::FolderOpen {
            path: text.clone(),
            reason: format!("cannot read the folder: {error}"),
        })?;
        Ok(Self { path })
    }

    /// Authorized folder path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Everything required to start the runner-produced `Game_Launch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameLaunchRequest {
    /// Launch specification from the real `Runner_Result`.
    pub spec: GameLaunchSpec,
    /// Repository root, used as the working directory.
    pub repo_root: PathBuf,
    /// `Session_Directory` that owns `mods`.
    pub session_dir: PathBuf,
    /// True only when the `Run_Record` has been saved.
    pub run_record_saved: bool,
    /// True when a `Game_Launch` is already recorded for this session.
    pub already_launched: bool,
}

impl GameLaunchRequest {
    /// Creates a launch request.
    #[must_use]
    pub fn new(
        spec: GameLaunchSpec,
        repo_root: impl Into<PathBuf>,
        session_dir: impl Into<PathBuf>,
        run_record_saved: bool,
        already_launched: bool,
    ) -> Self {
        Self {
            spec,
            repo_root: repo_root.into(),
            session_dir: session_dir.into(),
            run_record_saved,
            already_launched,
        }
    }
}

/// The observed end of a `Game_Launch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessExit {
    /// RFC 3339 time at which the exit was observed.
    pub ended_at: String,
    /// Exit code, or `None` when it could not be read.
    pub exit_code: Option<i32>,
    /// Observation error, when the exit code could not be read.
    pub error: Option<String>,
}

/// A running or finished `Game_Launch`.
///
/// There is deliberately no operation to stop, signal, suspend, or write to
/// the process. Dropping this value only closes the Workbench's observation
/// handle; it does not end the game.
#[derive(Debug, Clone)]
pub struct GameLaunchHandle {
    spec: GameLaunchSpec,
    argv: Vec<String>,
    working_dir: String,
    process_id: u32,
    started_at: String,
    observation: Arc<Mutex<Option<ProcessExit>>>,
    source: Arc<ProcessSource>,
}

#[derive(Debug)]
enum ProcessSource {
    #[cfg(windows)]
    Handle(ProcessHandle),
    Running,
    Exited(ProcessExit),
}

impl GameLaunchHandle {
    /// Creates a handle for a synthetic test process.
    #[must_use]
    pub fn synthetic(
        spec: GameLaunchSpec,
        argv: Vec<String>,
        working_dir: impl Into<String>,
        process_id: u32,
        started_at: impl Into<String>,
        exit: Option<ProcessExit>,
    ) -> Self {
        let source = exit.map_or(ProcessSource::Running, ProcessSource::Exited);
        Self {
            spec,
            argv,
            working_dir: working_dir.into(),
            process_id,
            started_at: started_at.into(),
            observation: Arc::new(Mutex::new(None)),
            source: Arc::new(source),
        }
    }

    /// The runner-produced launch specification.
    #[must_use]
    pub fn spec(&self) -> &GameLaunchSpec {
        &self.spec
    }

    /// Full argument vector, including the pyMHF executable.
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    /// Working directory used for the launch.
    #[must_use]
    pub fn working_dir(&self) -> &str {
        &self.working_dir
    }

    /// Directory prepended to the child's `PATH`.
    #[must_use]
    pub fn path_prefix(&self) -> &str {
        &self.spec.path_prefix
    }

    /// Process id reported by Windows.
    #[must_use]
    pub const fn process_id(&self) -> u32 {
        self.process_id
    }

    /// RFC 3339 start time.
    #[must_use]
    pub fn started_at(&self) -> &str {
        &self.started_at
    }

    /// Returns the exit when it is already observable, without blocking.
    #[must_use]
    pub fn try_wait(&self) -> Option<ProcessExit> {
        if let Some(exit) = lock_unpoison(&self.observation).clone() {
            return Some(exit);
        }
        let observed = match &*self.source {
            #[cfg(windows)]
            ProcessSource::Handle(process) => process.try_exit(),
            ProcessSource::Running => None,
            ProcessSource::Exited(exit) => Some(exit.clone()),
        };
        if let Some(exit) = &observed {
            *lock_unpoison(&self.observation) = Some(exit.clone());
        }
        observed
    }

    /// Waits for the process to exit when this handle owns a real process.
    ///
    /// A synthetic running handle returns `None` immediately because there is
    /// no process to wait for.
    #[must_use]
    pub fn wait(&self) -> Option<ProcessExit> {
        if let Some(exit) = self.try_wait() {
            return Some(exit);
        }
        #[cfg(windows)]
        if let ProcessSource::Handle(process) = &*self.source {
            process.wait_blocking();
            return self.try_wait();
        }
        None
    }

    /// True while no exit has been observed.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.try_wait().is_none()
    }
}

#[cfg(windows)]
#[derive(Debug)]
struct ProcessHandle {
    handle: OwnedHandle,
}

#[cfg(windows)]
impl ProcessHandle {
    fn try_exit(&self) -> Option<ProcessExit> {
        use windows_sys::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};

        // SAFETY: the handle is owned by `self` and remains open for this call.
        let wait = unsafe { WaitForSingleObject(self.handle.raw(), 0) };
        if wait == WAIT_TIMEOUT {
            return None;
        }
        if wait == WAIT_FAILED {
            return Some(ProcessExit {
                ended_at: now_rfc3339(),
                exit_code: None,
                error: Some(format!(
                    "waiting for the Game_Launch failed: {}",
                    io::Error::last_os_error()
                )),
            });
        }
        if wait != WAIT_OBJECT_0 {
            return Some(ProcessExit {
                ended_at: now_rfc3339(),
                exit_code: None,
                error: Some(format!("unexpected wait result {wait}")),
            });
        }

        let mut code = 0_u32;
        // SAFETY: `code` is a writable u32 and the process handle is owned.
        let ok = unsafe { GetExitCodeProcess(self.handle.raw(), &raw mut code) };
        if ok == 0 {
            return Some(ProcessExit {
                ended_at: now_rfc3339(),
                exit_code: None,
                error: Some(format!(
                    "reading the Game_Launch exit code failed: {}",
                    io::Error::last_os_error()
                )),
            });
        }
        Some(ProcessExit {
            ended_at: now_rfc3339(),
            exit_code: Some(i32::from_ne_bytes(code.to_ne_bytes())),
            error: None,
        })
    }

    fn wait_blocking(&self) {
        use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};

        // SAFETY: the handle is owned by `self` and remains open for this call.
        unsafe { WaitForSingleObject(self.handle.raw(), INFINITE) };
    }
}

/// Callback invoked with each complete child output line.
pub type OutputSink = Arc<dyn Fn(OutputLine) + Send + Sync + 'static>;

/// Wraps a closure as an [`OutputSink`].
#[must_use]
pub fn output_sink<F>(callback: F) -> OutputSink
where
    F: Fn(OutputLine) + Send + Sync + 'static,
{
    Arc::new(callback)
}

/// Starts and supervises allowlisted child processes.
pub trait ProcessRunner {
    /// Starts a `Check_Child` and returns immediately.
    fn run_check_child(&self, spec: &CheckChildSpec, sink: OutputSink) -> CheckHandle;

    /// Requests cancellation of a running `Check_Child`.
    fn cancel(&self, handle: &CheckHandle);

    /// Starts the runner-produced `Game_Launch`.
    fn spawn_game_launch(
        &self,
        request: &GameLaunchRequest,
    ) -> Result<GameLaunchHandle, LaunchError>;

    /// Opens one authorized folder in Explorer without waiting for Explorer.
    fn open_folder(&self, folder: &AuthorizedReadPath) -> Result<(), LaunchError>;
}

#[derive(Debug)]
struct CheckShared {
    result: Mutex<Option<CheckChildResult>>,
    cancel_requested: Arc<AtomicBool>,
    done: Condvar,
}

impl CheckShared {
    fn new() -> Self {
        Self {
            result: Mutex::new(None),
            cancel_requested: Arc::new(AtomicBool::new(false)),
            done: Condvar::new(),
        }
    }

    fn finish(&self, result: CheckChildResult) {
        *lock_unpoison(&self.result) = Some(result);
        self.done.notify_all();
    }
}

/// Handle to a running or completed `Check_Child`.
#[derive(Debug, Clone)]
pub struct CheckHandle {
    id: u64,
    command: AllowlistedCommand,
    argv: Vec<String>,
    cwd: String,
    started_at: String,
    shared: Arc<CheckShared>,
    #[cfg(windows)]
    job: Option<Arc<JobHandle>>,
}

impl CheckHandle {
    fn completed(
        command: AllowlistedCommand,
        argv: Vec<String>,
        cwd: String,
        started_at: String,
        result: CheckChildResult,
    ) -> Self {
        let shared = Arc::new(CheckShared::new());
        *lock_unpoison(&shared.result) = Some(result);
        Self {
            id: next_check_id(),
            command,
            argv,
            cwd,
            started_at,
            shared,
            #[cfg(windows)]
            job: None,
        }
    }

    /// Unique local handle id.
    #[must_use]
    pub const fn id(&self) -> u64 {
        self.id
    }

    /// Allowlisted command for this attempt.
    #[must_use]
    pub fn command(&self) -> &AllowlistedCommand {
        &self.command
    }

    /// Full argument vector, including the executable.
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    /// Working directory.
    #[must_use]
    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// RFC 3339 start time.
    #[must_use]
    pub fn started_at(&self) -> &str {
        &self.started_at
    }

    /// Returns the result when the child has ended.
    #[must_use]
    pub fn result(&self) -> Option<CheckChildResult> {
        lock_unpoison(&self.shared.result).clone()
    }

    /// True while the child has not ended.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.result().is_none()
    }

    /// Blocks until the child has ended and returns its result.
    #[must_use]
    pub fn wait(&self) -> CheckChildResult {
        let mut result = lock_unpoison(&self.shared.result);
        loop {
            if let Some(value) = result.as_ref() {
                return value.clone();
            }
            result = self
                .shared
                .done
                .wait(result)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    /// Waits up to `timeout` for the result.
    #[must_use]
    pub fn wait_timeout(&self, timeout: Duration) -> Option<CheckChildResult> {
        let start = std::time::Instant::now();
        let mut result = lock_unpoison(&self.shared.result);
        loop {
            if let Some(value) = result.as_ref() {
                return Some(value.clone());
            }
            let remaining = timeout.checked_sub(start.elapsed())?;
            let (next, wait) = self
                .shared
                .done
                .wait_timeout(result, remaining)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            result = next;
            if wait.timed_out() && result.is_none() {
                return None;
            }
        }
    }

    /// Requests cancellation by terminating the job.
    pub fn request_cancel(&self) {
        self.shared.cancel_requested.store(true, Ordering::SeqCst);
        #[cfg(windows)]
        if let Some(job) = &self.job {
            let _ = job.terminate();
        }
    }

    /// True when cancellation has been requested.
    #[must_use]
    pub fn cancel_requested(&self) -> bool {
        self.shared.cancel_requested.load(Ordering::SeqCst)
    }
}

fn next_check_id() -> u64 {
    NEXT_CHECK_ID.fetch_add(1, Ordering::Relaxed)
}

fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_rfc3339() -> String {
    use crate::run_store::{RunClock, SystemRunClock};

    RunClock::now(&SystemRunClock).text
}

/// A test double with injected check outcomes, launch results, and lines.
#[derive(Debug, Default)]
pub struct TestProcessRunner {
    state: Mutex<TestState>,
}

#[derive(Debug, Default)]
struct TestState {
    checks: VecDeque<TestCheck>,
    game_launches: VecDeque<Result<GameLaunchHandle, LaunchError>>,
    folder_opens: VecDeque<Result<(), LaunchError>>,
    check_requests: Vec<CheckChildSpec>,
    game_launch_requests: Vec<GameLaunchRequest>,
    opened_folders: Vec<String>,
    cancelled: Vec<u64>,
}

/// One injected `Check_Child` result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestCheck {
    /// Lines streamed to the sink, in order.
    pub lines: Vec<OutputLine>,
    /// Injected terminal outcome.
    pub outcome: AttemptOutcome,
    /// Injected exit code.
    pub exit_code: Option<i32>,
    /// Injected stdout bytes.
    pub stdout: Vec<u8>,
    /// Injected stderr bytes.
    pub stderr: Vec<u8>,
    /// Injected truncation flag for both streams.
    pub truncated: bool,
    /// Injected launch error detail.
    pub error: Option<String>,
}

impl Default for TestCheck {
    fn default() -> Self {
        Self::passed()
    }
}

impl TestCheck {
    /// A successful check with exit code 0.
    #[must_use]
    pub fn passed() -> Self {
        Self {
            lines: Vec::new(),
            outcome: AttemptOutcome::Passed,
            exit_code: Some(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
            truncated: false,
            error: None,
        }
    }

    /// A failed check with `exit_code`.
    #[must_use]
    pub fn failed(exit_code: i32) -> Self {
        Self {
            outcome: AttemptOutcome::Failed,
            exit_code: Some(exit_code),
            ..Self::passed()
        }
    }

    /// A launch error with no process.
    #[must_use]
    pub fn launch_error(reason: impl Into<String>) -> Self {
        Self {
            outcome: AttemptOutcome::LaunchError,
            exit_code: None,
            error: Some(reason.into()),
            ..Self::passed()
        }
    }

    /// Appends one streamed line and its bytes to the matching stream.
    #[must_use]
    pub fn with_line(mut self, stream: OutputStream, text: &str) -> Self {
        let line = OutputLine::text_line(stream, text);
        match stream {
            OutputStream::Stdout => self.stdout.extend_from_slice(&line.bytes),
            OutputStream::Stderr => self.stderr.extend_from_slice(&line.bytes),
        }
        self.lines.push(line);
        self
    }

    /// Sets explicit stdout bytes.
    #[must_use]
    pub fn with_stdout(mut self, bytes: Vec<u8>) -> Self {
        self.stdout = bytes;
        self
    }

    /// Sets explicit stderr bytes.
    #[must_use]
    pub fn with_stderr(mut self, bytes: Vec<u8>) -> Self {
        self.stderr = bytes;
        self
    }
}

impl TestProcessRunner {
    /// Creates an empty test runner.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues the next `Check_Child` result.
    pub fn queue_check(&self, check: TestCheck) {
        lock_unpoison(&self.state).checks.push_back(check);
    }

    /// Queues the next `Game_Launch` result.
    pub fn queue_game_launch(&self, result: Result<GameLaunchHandle, LaunchError>) {
        lock_unpoison(&self.state).game_launches.push_back(result);
    }

    /// Queues the next folder-open result.
    pub fn queue_folder_open(&self, result: Result<(), LaunchError>) {
        lock_unpoison(&self.state).folder_opens.push_back(result);
    }

    /// Requests received for `Check_Child` starts.
    #[must_use]
    pub fn check_requests(&self) -> Vec<CheckChildSpec> {
        lock_unpoison(&self.state).check_requests.clone()
    }

    /// Requests received for `Game_Launch` starts.
    #[must_use]
    pub fn game_launch_requests(&self) -> Vec<GameLaunchRequest> {
        lock_unpoison(&self.state).game_launch_requests.clone()
    }

    /// Folder paths passed to `open_folder`.
    #[must_use]
    pub fn opened_folders(&self) -> Vec<String> {
        lock_unpoison(&self.state).opened_folders.clone()
    }

    /// Handles passed to `cancel`.
    #[must_use]
    pub fn cancelled(&self) -> Vec<u64> {
        lock_unpoison(&self.state).cancelled.clone()
    }
}

impl ProcessRunner for TestProcessRunner {
    fn run_check_child(&self, spec: &CheckChildSpec, sink: OutputSink) -> CheckHandle {
        let check = {
            let mut state = lock_unpoison(&self.state);
            state.check_requests.push(spec.clone());
            state.checks.pop_front().unwrap_or_default()
        };

        for line in &check.lines {
            sink(line.clone());
        }

        let command = spec.command();
        let argv = spec.argv();
        let started_at = now_rfc3339();
        let mut stdout = CapturedStream::from_bytes(&check.stdout);
        let mut stderr = CapturedStream::from_bytes(&check.stderr);
        if check.truncated {
            stdout.truncated = true;
            stderr.truncated = true;
        }
        let result = CheckChildResult {
            command: command.clone(),
            argv: argv.clone(),
            cwd: spec.repo_root_text(),
            started_at: started_at.clone(),
            ended_at: now_rfc3339(),
            exit_code: check.exit_code,
            outcome: check.outcome,
            stdout,
            stderr,
            error: check.error,
        };
        CheckHandle::completed(command, argv, spec.repo_root_text(), started_at, result)
    }

    fn cancel(&self, handle: &CheckHandle) {
        handle.request_cancel();
        lock_unpoison(&self.state).cancelled.push(handle.id());
    }

    fn spawn_game_launch(
        &self,
        request: &GameLaunchRequest,
    ) -> Result<GameLaunchHandle, LaunchError> {
        let queued = {
            let mut state = lock_unpoison(&self.state);
            state.game_launch_requests.push(request.clone());
            state.game_launches.pop_front()
        };
        queued.unwrap_or_else(|| {
            let mut argv = vec![request.spec.pymhf_exe.clone()];
            argv.extend(request.spec.args.clone());
            Ok(GameLaunchHandle::synthetic(
                request.spec.clone(),
                argv,
                request.repo_root.to_string_lossy().into_owned(),
                4242,
                now_rfc3339(),
                None,
            ))
        })
    }

    fn open_folder(&self, folder: &AuthorizedReadPath) -> Result<(), LaunchError> {
        let queued = {
            let mut state = lock_unpoison(&self.state);
            state
                .opened_folders
                .push(folder.path().to_string_lossy().into_owned());
            state.folder_opens.pop_front()
        };
        queued.unwrap_or(Ok(()))
    }
}

#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPowerShell {
    path: PathBuf,
}

#[cfg(windows)]
impl VerifiedPowerShell {
    /// Verified executable path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Verifies the PowerShell executable used for every `Check_Child`.
///
/// The path must be absolute, must not be under `Program Files (x86)`, and must
/// name a present 64-bit x86-64 PE image.
#[cfg(windows)]
pub fn verify_powershell_path(path: &Path) -> Result<VerifiedPowerShell, LaunchError> {
    let text = path.to_string_lossy().into_owned();
    if !path.is_absolute() {
        return Err(LaunchError::PowerShell {
            path: text,
            reason: "the PowerShell path must be absolute".to_owned(),
        });
    }
    if path.components().any(|component| {
        component
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case("Program Files (x86)")
    }) {
        return Err(LaunchError::PowerShell {
            path: text,
            reason: "the 32-bit Program Files (x86) directory is refused".to_owned(),
        });
    }
    let metadata = fs::metadata(path).map_err(|error| LaunchError::PowerShell {
        path: text.clone(),
        reason: format!("the PowerShell executable is unavailable: {error}"),
    })?;
    if !metadata.is_file() {
        return Err(LaunchError::PowerShell {
            path: text,
            reason: "the PowerShell path is not a file".to_owned(),
        });
    }
    let bytes = fs::read(path).map_err(|error| LaunchError::PowerShell {
        path: text.clone(),
        reason: format!("the PowerShell executable cannot be read: {error}"),
    })?;
    match pe_architecture(&bytes) {
        Some((IMAGE_FILE_MACHINE_AMD64, PE32_PLUS_MAGIC)) => Ok(VerifiedPowerShell {
            path: path.to_path_buf(),
        }),
        _ => Err(LaunchError::PowerShell {
            path: text,
            reason: "the executable is not a 64-bit x86-64 PE image".to_owned(),
        }),
    }
}

/// Reads the COFF machine and optional-header magic from a PE image.
#[must_use]
fn pe_architecture(bytes: &[u8]) -> Option<(u16, u16)> {
    if bytes.len() < 0x40 || bytes.get(..2)? != b"MZ" {
        return None;
    }
    let pe_offset = u32::from_le_bytes(bytes.get(0x3c..0x40)?.try_into().ok()?);
    let pe_offset = usize::try_from(pe_offset).ok()?;
    let header_end = pe_offset.checked_add(26)?;
    if bytes.len() < header_end || bytes.get(pe_offset..pe_offset.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let machine_start = pe_offset.checked_add(4)?;
    let machine = u16::from_le_bytes(
        bytes
            .get(machine_start..machine_start.checked_add(2)?)?
            .try_into()
            .ok()?,
    );
    let magic_start = pe_offset.checked_add(24)?;
    let magic = u16::from_le_bytes(
        bytes
            .get(magic_start..magic_start.checked_add(2)?)?
            .try_into()
            .ok()?,
    );
    Some((machine, magic))
}

/// Windows `Process_Runner`.
#[cfg(windows)]
#[derive(Debug, Clone)]
pub struct WindowsProcessRunner {
    powershell_path: PathBuf,
    active_check: Arc<Mutex<Option<CheckHandle>>>,
}

#[cfg(windows)]
impl WindowsProcessRunner {
    /// Uses the standard 64-bit PowerShell 7 path.
    #[must_use]
    pub fn new() -> Self {
        Self {
            powershell_path: PathBuf::from(POWERSHELL_7_X64),
            active_check: Arc::new(Mutex::new(None)),
        }
    }

    /// Uses a caller-selected PowerShell path, still subject to the same
    /// absolute-path, directory, and 64-bit PE checks.
    #[must_use]
    pub fn with_powershell_path(path: impl Into<PathBuf>) -> Self {
        Self {
            powershell_path: path.into(),
            active_check: Arc::new(Mutex::new(None)),
        }
    }

    /// Path this runner verifies before each `Check_Child` launch.
    #[must_use]
    pub fn powershell_path(&self) -> &Path {
        &self.powershell_path
    }

    /// Verifies the configured PowerShell executable.
    pub fn verify_powershell(&self) -> Result<VerifiedPowerShell, LaunchError> {
        verify_powershell_path(&self.powershell_path)
    }

    /// Test-only launcher for a synthetic stand-in script.
    ///
    /// It runs the verified 64-bit PowerShell 7 with `-File <script>` under the
    /// same job-object supervision, streaming, cancellation, and timeout as a
    /// `Check_Child`. The script path and every argument remain separate process
    /// arguments. This is intentionally not part of the production
    /// [`ProcessRunner`] trait or the `Allowlisted_Command` vocabulary.
    #[doc(hidden)]
    #[must_use]
    pub fn run_stand_in_script(
        &self,
        script: &Path,
        arguments: &[String],
        timeout: Duration,
        sink: OutputSink,
    ) -> CheckHandle {
        let started_at = now_rfc3339();
        let script_text = script.to_string_lossy().into_owned();
        let command = AllowlistedCommand::EchoArgs {
            arguments: std::iter::once(script_text.clone())
                .chain(arguments.iter().cloned())
                .collect(),
        };
        let cwd = script.parent().map_or_else(
            || script_text.clone(),
            |parent| parent.to_string_lossy().into_owned(),
        );
        let mut argv = vec![self.powershell_path.to_string_lossy().into_owned()];
        argv.extend(command.task_arguments());
        start_exclusive(
            self,
            command,
            cwd,
            argv,
            started_at,
            |verified, started_at| {
                start_stand_in_script(verified, script, arguments, timeout, sink, started_at)
            },
        )
    }
}

#[cfg(windows)]
impl Default for WindowsProcessRunner {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
impl ProcessRunner for WindowsProcessRunner {
    fn run_check_child(&self, spec: &CheckChildSpec, sink: OutputSink) -> CheckHandle {
        let started_at = now_rfc3339();
        let command = spec.command();
        let cwd = spec.repo_root_text();
        let mut argv = vec![self.powershell_path.to_string_lossy().into_owned()];
        argv.extend(spec.arguments());
        start_exclusive(
            self,
            command,
            cwd,
            argv,
            started_at,
            |verified, started_at| start_check_child(verified, spec, sink, started_at),
        )
    }

    fn cancel(&self, handle: &CheckHandle) {
        handle.request_cancel();
    }

    fn spawn_game_launch(
        &self,
        request: &GameLaunchRequest,
    ) -> Result<GameLaunchHandle, LaunchError> {
        spawn_game_launch_windows(request)
    }

    fn open_folder(&self, folder: &AuthorizedReadPath) -> Result<(), LaunchError> {
        open_folder_windows(folder)
    }
}

/// Starts one child at a time, recording launch failures as completed handles.
#[cfg(windows)]
fn start_exclusive<F>(
    runner: &WindowsProcessRunner,
    command: AllowlistedCommand,
    cwd: String,
    argv: Vec<String>,
    started_at: String,
    start: F,
) -> CheckHandle
where
    F: FnOnce(&VerifiedPowerShell, &str) -> Result<CheckHandle, LaunchError>,
{
    let mut active = lock_unpoison(&runner.active_check);
    if let Some(running) = active.as_ref()
        && running.is_running()
    {
        let result = CheckChildResult::launch_error(
            command.clone(),
            argv.clone(),
            cwd.clone(),
            started_at.clone(),
            format!(
                "check child {} is still running; no second Check_Child may start",
                running.id()
            ),
        );
        return CheckHandle::completed(command, argv, cwd, started_at, result);
    }
    match runner
        .verify_powershell()
        .and_then(|verified| start(&verified, &started_at))
    {
        Ok(handle) => {
            *active = Some(handle.clone());
            handle
        }
        Err(error) => {
            let result = CheckChildResult::launch_error(
                command.clone(),
                argv.clone(),
                cwd.clone(),
                started_at.clone(),
                error.to_string(),
            );
            CheckHandle::completed(command, argv, cwd, started_at, result)
        }
    }
}

#[cfg(windows)]
fn start_check_child(
    verified: &VerifiedPowerShell,
    spec: &CheckChildSpec,
    sink: OutputSink,
    started_at: &str,
) -> Result<CheckHandle, LaunchError> {
    if !spec.repo_root.is_absolute() || !spec.repo_root.is_dir() {
        return Err(LaunchError::CheckChild {
            path: spec.repo_root_text(),
            reason: "the repository root is not an existing absolute directory".to_owned(),
        });
    }

    let command = spec.command();
    let arguments = command.arguments(&spec.repo_root_text());
    let mut argv = vec![verified.path().to_string_lossy().into_owned()];
    argv.extend(arguments.iter().cloned());
    start_verified_child(
        verified,
        spec.repo_root_text(),
        command,
        &arguments,
        argv,
        spec.timeout,
        sink,
        started_at,
    )
}

#[cfg(windows)]
fn start_stand_in_script(
    verified: &VerifiedPowerShell,
    script: &Path,
    arguments: &[String],
    timeout: Duration,
    sink: OutputSink,
    started_at: &str,
) -> Result<CheckHandle, LaunchError> {
    let script_text = script.to_string_lossy().into_owned();
    if !script.is_absolute()
        || !script.is_file()
        || script.extension().and_then(|extension| extension.to_str()) != Some("ps1")
    {
        return Err(LaunchError::CheckChild {
            path: script_text,
            reason: "the stand-in must be an existing absolute .ps1 file".to_owned(),
        });
    }

    let mut child_arguments = vec![
        "-NoLogo".to_owned(),
        "-NoProfile".to_owned(),
        "-NonInteractive".to_owned(),
        "-ExecutionPolicy".to_owned(),
        "Bypass".to_owned(),
        "-File".to_owned(),
        script_text.clone(),
    ];
    child_arguments.extend(arguments.iter().cloned());
    let mut argv = vec![verified.path().to_string_lossy().into_owned()];
    argv.extend(child_arguments.iter().cloned());
    let cwd = script.parent().map_or_else(
        || script_text.clone(),
        |parent| parent.to_string_lossy().into_owned(),
    );
    let command = AllowlistedCommand::EchoArgs {
        arguments: std::iter::once(script_text)
            .chain(arguments.iter().cloned())
            .collect(),
    };
    start_verified_child(
        verified,
        cwd,
        command,
        &child_arguments,
        argv,
        timeout,
        sink,
        started_at,
    )
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn start_verified_child(
    verified: &VerifiedPowerShell,
    cwd: String,
    command: AllowlistedCommand,
    arguments: &[String],
    argv: Vec<String>,
    timeout: Duration,
    sink: OutputSink,
    started_at: &str,
) -> Result<CheckHandle, LaunchError> {
    use std::process::{Command, Stdio};

    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    use std::os::windows::process::CommandExt;

    let job =
        Arc::new(
            JobHandle::create_kill_on_close().map_err(|error| LaunchError::CheckChild {
                path: verified.path().to_string_lossy().into_owned(),
                reason: format!("cannot create the kill-on-close job object: {error}"),
            })?,
        );

    let mut child = Command::new(verified.path())
        .args(arguments)
        .current_dir(Path::new(&cwd))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| LaunchError::CheckChild {
            path: verified.path().to_string_lossy().into_owned(),
            reason: format!("cannot start PowerShell: {error}"),
        })?;

    if let Err(error) = job.assign(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(LaunchError::CheckChild {
            path: verified.path().to_string_lossy().into_owned(),
            reason: format!("cannot assign the child to its job object: {error}"),
        });
    }

    let shared = Arc::new(CheckShared::new());
    let handle = CheckHandle {
        id: next_check_id(),
        command: command.clone(),
        argv: argv.clone(),
        cwd: cwd.clone(),
        started_at: started_at.to_owned(),
        shared: Arc::clone(&shared),
        job: Some(Arc::clone(&job)),
    };

    let worker = CheckWorker {
        child,
        job,
        timeout,
        cancel_requested: Arc::clone(&shared.cancel_requested),
        sink,
        command,
        argv,
        cwd,
        started_at: started_at.to_owned(),
    };
    std::thread::spawn(move || {
        let result = worker.run();
        shared.finish(result);
    });
    Ok(handle)
}

#[cfg(windows)]
struct CheckWorker {
    child: std::process::Child,
    job: Arc<JobHandle>,
    timeout: Duration,
    cancel_requested: Arc<AtomicBool>,
    sink: OutputSink,
    command: AllowlistedCommand,
    argv: Vec<String>,
    cwd: String,
    started_at: String,
}

#[cfg(windows)]
impl CheckWorker {
    fn run(mut self) -> CheckChildResult {
        use std::process::ExitStatus;

        let started = std::time::Instant::now();
        let stdout = self.child.stdout.take();
        let stderr = self.child.stderr.take();
        let stdout_reader = stdout.map(|stream| {
            let sink = Arc::clone(&self.sink);
            std::thread::spawn(move || read_stream(stream, OutputStream::Stdout, &sink))
        });
        let stderr_reader = stderr.map(|stream| {
            let sink = Arc::clone(&self.sink);
            std::thread::spawn(move || read_stream(stream, OutputStream::Stderr, &sink))
        });

        let mut stop_outcome: Option<AttemptOutcome> = None;
        let mut wait_error: Option<String> = None;
        let status: Option<ExitStatus> = loop {
            if stop_outcome.is_none() {
                stop_outcome = if self.cancel_requested.load(Ordering::SeqCst) {
                    Some(AttemptOutcome::Cancelled)
                } else if started.elapsed() >= self.timeout {
                    Some(AttemptOutcome::TimedOut)
                } else {
                    None
                };
                if stop_outcome.is_some()
                    && let Err(error) = self.job.terminate()
                {
                    wait_error = Some(format!("terminating the job failed: {error}"));
                    let _ = self.child.kill();
                }
            }

            match self.child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => std::thread::sleep(POLL_INTERVAL),
                Err(error) => {
                    wait_error = Some(format!("waiting for the child failed: {error}"));
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break None;
                }
            }
        };

        let stdout = stdout_reader
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        let stderr = stderr_reader
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        let exit_code = status.as_ref().and_then(ExitStatus::code);
        let outcome = stop_outcome.unwrap_or_else(|| match &status {
            Some(status) if status.success() => AttemptOutcome::Passed,
            _ => AttemptOutcome::Failed,
        });

        CheckChildResult {
            command: self.command,
            argv: self.argv,
            cwd: self.cwd,
            started_at: self.started_at,
            ended_at: now_rfc3339(),
            exit_code,
            outcome,
            stdout,
            stderr,
            error: wait_error,
        }
    }
}

#[cfg(windows)]
fn read_stream<R: Read>(mut reader: R, stream: OutputStream, sink: &OutputSink) -> CapturedStream {
    let mut captured = CapturedStream::default();
    let mut pending = Vec::new();
    let mut chunk = [0_u8; READ_CHUNK_BYTES];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => {
                captured.push(&chunk[..count]);
                pending.extend_from_slice(&chunk[..count]);
                let mut start = 0;
                while let Some(position) = pending[start..].iter().position(|byte| *byte == b'\n') {
                    let end = start + position + 1;
                    let line = OutputLine::new(stream, pending[start..end].to_vec());
                    deliver_line(sink, line);
                    start = end;
                }
                if start > 0 {
                    pending.drain(..start);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                captured.read_error = Some(error.to_string());
                break;
            }
        }
    }
    if !pending.is_empty() {
        deliver_line(sink, OutputLine::new(stream, pending));
    }
    captured
}

#[cfg(windows)]
fn deliver_line(sink: &OutputSink, line: OutputLine) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sink(line)));
}

#[cfg(windows)]
#[derive(Debug)]
struct OwnedHandle(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl OwnedHandle {
    fn new(handle: windows_sys::Win32::Foundation::HANDLE) -> Option<Self> {
        if handle.is_null() {
            None
        } else {
            Some(Self(handle))
        }
    }

    const fn raw(&self) -> windows_sys::Win32::Foundation::HANDLE {
        self.0
    }
}

#[cfg(windows)]
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;

        // SAFETY: `self.0` is an owned handle that has not been closed.
        unsafe { CloseHandle(self.0) };
    }
}

// SAFETY: an owned Windows handle can be used and closed from any thread. The
// job and process operations used here are thread-safe.
#[cfg(windows)]
unsafe impl Send for OwnedHandle {}
// SAFETY: see the `Send` justification above.
#[cfg(windows)]
unsafe impl Sync for OwnedHandle {}

#[cfg(windows)]
#[derive(Debug)]
struct JobHandle {
    handle: OwnedHandle,
}

#[cfg(windows)]
impl JobHandle {
    fn create_kill_on_close() -> io::Result<Self> {
        use std::mem::size_of;
        use std::ptr;

        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };

        // SAFETY: null name and attributes request an unnamed job with default
        // security. The returned handle is owned by `OwnedHandle`.
        let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        let handle = OwnedHandle::new(handle).ok_or_else(io::Error::last_os_error)?;
        let mut information = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        information.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let length =
            u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).unwrap_or(u32::MAX);
        // SAFETY: `information` is a writable value with the documented size,
        // and `handle` is owned. The call does not retain the pointer.
        let ok = unsafe {
            SetInformationJobObject(
                handle.raw(),
                JobObjectExtendedLimitInformation,
                (&raw const information).cast(),
                length,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { handle })
    }

    fn assign(&self, child: &std::process::Child) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;

        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;

        // SAFETY: both handles are owned and valid for the duration of the
        // synchronous call.
        let ok = unsafe { AssignProcessToJobObject(self.handle.raw(), child.as_raw_handle()) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn terminate(&self) -> io::Result<()> {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;

        // SAFETY: the job handle is owned and valid. Terminating the job is the
        // documented cancellation operation for this child tree.
        let ok = unsafe { TerminateJobObject(self.handle.raw(), 1) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Creation flags for the `Game_Launch`: a new console and process group, a
/// breakaway from any job containing the Workbench, and the explicit Unicode
/// environment block.
#[cfg(windows)]
const GAME_LAUNCH_CREATION_FLAGS: u32 = windows_sys::Win32::System::Threading::CREATE_NEW_CONSOLE
    | windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP
    | windows_sys::Win32::System::Threading::CREATE_BREAKAWAY_FROM_JOB
    | windows_sys::Win32::System::Threading::CREATE_UNICODE_ENVIRONMENT;

#[cfg(windows)]
fn spawn_game_launch_windows(request: &GameLaunchRequest) -> Result<GameLaunchHandle, LaunchError> {
    spawn_game_launch_with_flags(request, GAME_LAUNCH_CREATION_FLAGS)
}

/// Test-only stand-in launcher.
///
/// It uses the same console, stdio, environment, and `CreateProcessW` path as
/// the `Game_Launch`, but omits `CREATE_BREAKAWAY_FROM_JOB` so a test host whose
/// own job forbids breakaway can still exercise the child side of the launch.
/// It is compiled only for debug builds and is never used by production code.
#[cfg(all(windows, debug_assertions))]
#[doc(hidden)]
pub fn spawn_game_launch_stand_in_for_test(
    request: &GameLaunchRequest,
) -> Result<GameLaunchHandle, LaunchError> {
    use windows_sys::Win32::System::Threading::CREATE_BREAKAWAY_FROM_JOB;

    spawn_game_launch_with_flags(
        request,
        GAME_LAUNCH_CREATION_FLAGS & !CREATE_BREAKAWAY_FROM_JOB,
    )
}

#[cfg(windows)]
fn spawn_game_launch_with_flags(
    request: &GameLaunchRequest,
    creation_flags: u32,
) -> Result<GameLaunchHandle, LaunchError> {
    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;
    use windows_sys::Win32::System::Threading::CreateProcessW;

    verify_game_launch(request)?;
    let spec = &request.spec;
    let mut argv = vec![spec.pymhf_exe.clone()];
    argv.extend(spec.args.iter().cloned());
    let command_line = windows_command_line(&argv);
    let application = wide_null(&spec.pymhf_exe);
    let working_dir = request.repo_root.to_string_lossy().into_owned();
    let current_directory = wide_null(&working_dir);
    let environment = environment_block(&spec.path_prefix);
    let mut startup: windows_sys::Win32::System::Threading::STARTUPINFOW =
        unsafe { std::mem::zeroed() };
    startup.cb = u32::try_from(std::mem::size_of_val(&startup)).unwrap_or(u32::MAX);
    startup.dwFlags = windows_sys::Win32::System::Threading::STARTF_USESHOWWINDOW;
    startup.wShowWindow =
        u16::try_from(windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWMINNOACTIVE).unwrap_or(7);
    let mut information = windows_sys::Win32::System::Threading::PROCESS_INFORMATION::default();

    // SAFETY: all pointers reference live, null-terminated wide buffers; the
    // environment block is double-null terminated; and `information` is
    // writable. No Workbench handle is inherited and no job is assigned.
    let ok = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command_line.as_ptr().cast_mut(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            creation_flags,
            environment.as_ptr().cast(),
            current_directory.as_ptr(),
            &raw const startup,
            &raw mut information,
        )
    };
    if ok == 0 {
        let error = io::Error::last_os_error();
        let reason = format!("Windows could not start pyMHF: {error}");
        if error.raw_os_error() == Some(i32::try_from(ERROR_ACCESS_DENIED).unwrap_or(5)) {
            return Err(LaunchError::JobBreakaway {
                reason,
                user_step: spec.user_step.clone(),
            });
        }
        return Err(LaunchError::GameLaunchPrecheck {
            check: "process creation",
            reason,
            user_step: spec.user_step.clone(),
        });
    }

    // The thread handle is not needed for observation; the process handle is
    // retained so the Workbench can record exit evidence while it runs.
    // SAFETY: CreateProcessW returned a valid thread handle.
    unsafe { windows_sys::Win32::Foundation::CloseHandle(information.hThread) };
    let Some(process) = OwnedHandle::new(information.hProcess) else {
        return Err(LaunchError::GameLaunchPrecheck {
            check: "process handle",
            reason: "Windows returned no process handle for the Game_Launch".to_owned(),
            user_step: spec.user_step.clone(),
        });
    };

    Ok(GameLaunchHandle {
        spec: spec.clone(),
        argv,
        working_dir,
        process_id: information.dwProcessId,
        started_at: now_rfc3339(),
        observation: Arc::new(Mutex::new(None)),
        source: Arc::new(ProcessSource::Handle(ProcessHandle { handle: process })),
    })
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GameLaunchCheck {
    RepoRoot,
    PymhfPath,
    ModsDirectory,
    InteractiveConsole,
    RunRecordSaved,
    AlreadyLaunched,
}

#[cfg(windows)]
impl GameLaunchCheck {
    const fn label(self) -> &'static str {
        match self {
            Self::RepoRoot => "repository root",
            Self::PymhfPath => "pyMHF path",
            Self::ModsDirectory => "mods directory",
            Self::InteractiveConsole => "interactive console",
            Self::RunRecordSaved => "run record",
            Self::AlreadyLaunched => "existing launch",
        }
    }
}

#[cfg(windows)]
fn verify_game_launch(request: &GameLaunchRequest) -> Result<(), LaunchError> {
    verify_game_launch_with(request, |path| {
        fs::canonicalize(path).map_err(|error| error.to_string())
    })
}

#[cfg(windows)]
#[allow(clippy::too_many_lines)]
fn verify_game_launch_with<F>(
    request: &GameLaunchRequest,
    canonicalize: F,
) -> Result<(), LaunchError>
where
    F: Fn(&Path) -> Result<PathBuf, String>,
{
    let spec = &request.spec;
    let fail = |check: GameLaunchCheck, reason: String| LaunchError::GameLaunchPrecheck {
        check: check.label(),
        reason,
        user_step: spec.user_step.clone(),
    };

    if !spec.available {
        return Err(LaunchError::GameLaunchUnavailable {
            reason: spec
                .reason
                .clone()
                .unwrap_or_else(|| "the runner did not provide a Game_Launch".to_owned()),
            user_step: spec.user_step.clone(),
        });
    }
    if !request.repo_root.is_absolute() || !request.repo_root.is_dir() {
        return Err(fail(
            GameLaunchCheck::RepoRoot,
            "the repository root is not an existing absolute directory".to_owned(),
        ));
    }

    let expected_scripts = request
        .repo_root
        .join("probes")
        .join(".venv")
        .join("Scripts");
    let expected_pymhf = expected_scripts.join("pymhf.exe");
    let observed_pymhf = PathBuf::from(&spec.pymhf_exe);
    if !same_path(&observed_pymhf, &expected_pymhf, &canonicalize) {
        return Err(fail(
            GameLaunchCheck::PymhfPath,
            format!(
                "the pyMHF path must be {}; the runner reported {}",
                expected_pymhf.display(),
                observed_pymhf.display()
            ),
        ));
    }
    if !observed_pymhf.is_file() {
        return Err(fail(
            GameLaunchCheck::PymhfPath,
            format!("{} does not exist", observed_pymhf.display()),
        ));
    }
    if !same_path(
        Path::new(&spec.path_prefix),
        &expected_scripts,
        &canonicalize,
    ) {
        return Err(fail(
            GameLaunchCheck::PymhfPath,
            format!(
                "the PATH prefix must be {}; the runner reported {}",
                expected_scripts.display(),
                spec.path_prefix
            ),
        ));
    }

    let expected_mods = request.session_dir.join("mods");
    let observed_mods = spec
        .args
        .get(1)
        .map_or_else(|| PathBuf::from(""), PathBuf::from);
    if spec.args.len() != 2
        || spec.args.first().map(String::as_str) != Some("run")
        || !same_path(&observed_mods, &expected_mods, &canonicalize)
    {
        return Err(fail(
            GameLaunchCheck::ModsDirectory,
            format!(
                "the launch must be `run {}`; the runner reported {:?}",
                expected_mods.display(),
                spec.args
            ),
        ));
    }
    let config_path = expected_mods.join("pymhf.toml");
    let config_text =
        fs::read_to_string(&config_path).map_err(|error| LaunchError::GameLaunchPrecheck {
            check: GameLaunchCheck::InteractiveConsole.label(),
            reason: format!("cannot read {}: {error}", config_path.display()),
            user_step: spec.user_step.clone(),
        })?;
    let config: toml::Value =
        toml::from_str(&config_text).map_err(|error| LaunchError::GameLaunchPrecheck {
            check: GameLaunchCheck::InteractiveConsole.label(),
            reason: format!("cannot parse {}: {error}", config_path.display()),
            user_step: spec.user_step.clone(),
        })?;
    let interactive = config
        .get("pymhf")
        .and_then(toml::Value::as_table)
        .and_then(|table| table.get("interactive_console"))
        .and_then(toml::Value::as_bool);
    if interactive != Some(false) {
        return Err(fail(
            GameLaunchCheck::InteractiveConsole,
            format!(
                "{} must set interactive_console = false",
                config_path.display()
            ),
        ));
    }
    if !request.run_record_saved {
        return Err(fail(
            GameLaunchCheck::RunRecordSaved,
            "the Run_Record must be saved before the Game_Launch".to_owned(),
        ));
    }
    if request.already_launched {
        return Err(fail(
            GameLaunchCheck::AlreadyLaunched,
            "a Game_Launch is already recorded for this session".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn same_path<F>(left: &Path, right: &Path, canonicalize: &F) -> bool
where
    F: Fn(&Path) -> Result<PathBuf, String>,
{
    match (canonicalize(left), canonicalize(right)) {
        (Ok(left), Ok(right)) => left
            .to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy()),
        _ => left
            .to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy()),
    }
}

#[cfg(windows)]
fn open_folder_windows(folder: &AuthorizedReadPath) -> Result<(), LaunchError> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    let path = folder.path().to_string_lossy().into_owned();
    let mut child = Command::new(EXPLORER_EXE)
        .arg(folder.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| LaunchError::FolderOpen {
            path: path.clone(),
            reason: format!("cannot start Explorer: {error}"),
        })?;
    // Do not wait: Explorer is a user-visible window, not a tracked child.
    let _ = child.try_wait();
    Ok(())
}

#[cfg(windows)]
fn wide_null(text: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;

    std::ffi::OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
fn environment_block(path_prefix: &str) -> Vec<u16> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStrExt;

    let old_path = std::env::var_os("PATH").unwrap_or_default();
    let mut new_path = OsString::from(path_prefix);
    if !path_prefix.is_empty() {
        new_path.push(";");
    }
    new_path.push(old_path);

    let mut variables: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(name, _)| !name.to_string_lossy().starts_with('='))
        .filter(|(name, _)| !name.to_string_lossy().eq_ignore_ascii_case("PATH"))
        .collect();
    variables.push((OsString::from("PATH"), new_path));
    variables.sort_by(|(left, _), (right, _)| {
        left.to_string_lossy()
            .to_uppercase()
            .cmp(&right.to_string_lossy().to_uppercase())
    });

    let mut block = Vec::new();
    for (name, value) in variables {
        if name.is_empty() {
            continue;
        }
        block.extend(name.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

/// Builds a Windows command line from an argument vector.
///
/// This is not a shell command line: it is the single string the Windows
/// process-creation API requires, produced from separate arguments with the
/// standard C-runtime quoting rules. `CreateProcessW` receives the executable
/// separately as `lpApplicationName`.
#[cfg(windows)]
fn windows_command_line(argv: &[String]) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;

    let mut text = String::new();
    for (index, argument) in argv.iter().enumerate() {
        if index > 0 {
            text.push(' ');
        }
        append_windows_argument(&mut text, argument);
    }
    std::ffi::OsStr::new(&text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
fn append_windows_argument(output: &mut String, argument: &str) {
    if !argument.is_empty()
        && !argument
            .chars()
            .any(|character| character == ' ' || character == '\t' || character == '"')
    {
        output.push_str(argument);
        return;
    }

    output.push('"');
    let mut backslashes = 0_usize;
    for character in argument.chars() {
        match character {
            '\\' => backslashes += 1,
            '"' => {
                output.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                output.push('"');
                backslashes = 0;
            }
            _ => {
                output.extend(std::iter::repeat_n('\\', backslashes));
                output.push(character);
                backslashes = 0;
            }
        }
    }
    output.extend(std::iter::repeat_n('\\', backslashes * 2));
    output.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> PathBuf {
        PathBuf::from(r"C:\Repos\No Man's Sky\ISS O'Clock")
    }

    #[test]
    fn task_timeouts_match_the_runner_contract() {
        assert_eq!(timeout_for(&DevTask::Check), CHECK_TIMEOUT);
        assert_eq!(timeout_for(&DevTask::TestProbes), STANDARD_TIMEOUT);
        assert_eq!(
            timeout_for(&DevTask::ProbeRun {
                probe: "inventory_layout".to_owned(),
                allow_build_mismatch: false,
                dry_run: true,
            }),
            STANDARD_TIMEOUT
        );
        assert_eq!(
            timeout_for(&DevTask::ProbeRun {
                probe: "inventory_layout".to_owned(),
                allow_build_mismatch: true,
                dry_run: false,
            }),
            REAL_RUN_TIMEOUT
        );
        assert_eq!(
            timeout_for(&DevTask::ProbeCheck {
                session_log: "session.jsonl".to_owned()
            }),
            PROBE_CHECK_TIMEOUT
        );
        assert_eq!(
            timeout_for(&DevTask::EchoArgs {
                arguments: Vec::new()
            }),
            ECHO_ARGS_TIMEOUT
        );
    }

    #[test]
    fn check_child_arguments_use_powershell_switches_and_exact_paths() {
        let spec = CheckChildSpec::new(
            DevTask::ProbeRun {
                probe: "inventory_layout".to_owned(),
                allow_build_mismatch: true,
                dry_run: false,
            },
            repo(),
        );
        let arguments = spec.arguments();
        assert_eq!(
            arguments,
            vec![
                "-NoLogo".to_owned(),
                "-NoProfile".to_owned(),
                "-NonInteractive".to_owned(),
                "-ExecutionPolicy".to_owned(),
                "Bypass".to_owned(),
                "-File".to_owned(),
                repo().join("tools").join("dev.ps1").display().to_string(),
                "probe-run".to_owned(),
                "-Probes".to_owned(),
                "inventory_layout".to_owned(),
                "-ResultJson".to_owned(),
                "-AllowBuildMismatch".to_owned(),
            ]
        );
        assert_eq!(spec.timeout, REAL_RUN_TIMEOUT);
        assert_eq!(spec.argv()[0], POWERSHELL_7_X64);
    }

    #[test]
    fn captured_stream_caps_bytes_but_counts_everything() {
        let mut captured = CapturedStream::default();
        captured.push(&vec![b'a'; MAX_CAPTURE_BYTES]);
        assert_eq!(captured.bytes.len(), MAX_CAPTURE_BYTES);
        assert!(!captured.truncated);
        captured.push(b"bc");
        assert_eq!(captured.bytes.len(), MAX_CAPTURE_BYTES);
        assert_eq!(captured.total_bytes, MAX_CAPTURE_BYTES as u64 + 2);
        assert!(captured.truncated);
    }

    #[test]
    fn pe_architecture_reads_machine_and_magic() {
        let mut bytes = vec![0_u8; 0x100];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&0x80_u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x84..0x86].copy_from_slice(&IMAGE_FILE_MACHINE_AMD64.to_le_bytes());
        bytes[0x98..0x9a].copy_from_slice(&PE32_PLUS_MAGIC.to_le_bytes());

        assert_eq!(
            pe_architecture(&bytes),
            Some((IMAGE_FILE_MACHINE_AMD64, PE32_PLUS_MAGIC))
        );
        assert_eq!(pe_architecture(&bytes[..0x40]), None);
        assert_eq!(pe_architecture(b"not a pe"), None);
    }

    #[test]
    fn output_lines_keep_bytes_and_trim_for_display() {
        let line = OutputLine::text_line(OutputStream::Stdout, "hello");
        assert_eq!(line.bytes, b"hello\n");
        assert_eq!(line.text(), "hello");
        let crlf = OutputLine::new(OutputStream::Stderr, b"oops\r\n".to_vec());
        assert_eq!(crlf.text(), "oops");
    }

    #[test]
    fn test_runner_streams_lines_and_returns_injected_outcomes() {
        let runner = TestProcessRunner::new();
        runner.queue_check(
            TestCheck::passed()
                .with_line(OutputStream::Stdout, "first")
                .with_line(OutputStream::Stderr, "second"),
        );
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink_lines = Arc::clone(&lines);
        let sink: OutputSink = Arc::new(move |line| {
            lock_unpoison(&sink_lines).push(line);
        });
        let spec = CheckChildSpec::new(DevTask::Check, repo());
        let handle = runner.run_check_child(&spec, sink);
        let result = handle.wait();

        assert_eq!(result.outcome, AttemptOutcome::Passed);
        assert_eq!(result.exit_code, Some(0));
        assert_eq!(result.stdout.text(), "first\n");
        assert_eq!(result.stderr.text(), "second\n");
        assert_eq!(lock_unpoison(&lines).len(), 2);
        assert_eq!(runner.check_requests(), vec![spec]);
    }

    #[test]
    fn test_runner_records_launch_errors_and_folder_opens() {
        let runner = TestProcessRunner::new();
        runner.queue_check(TestCheck::launch_error("missing PowerShell"));
        let spec = CheckChildSpec::new(DevTask::Check, repo());
        let handle = runner.run_check_child(&spec, Arc::new(|_| {}));
        let result = handle.wait();
        assert_eq!(result.outcome, AttemptOutcome::LaunchError);
        assert_eq!(result.error.as_deref(), Some("missing PowerShell"));

        let error = LaunchError::FolderOpen {
            path: "C:\\shots".to_owned(),
            reason: "unavailable".to_owned(),
        };
        runner.queue_folder_open(Err(error.clone()));
        let temp = tempfile::tempdir().expect("temp folder");
        let folder =
            AuthorizedReadPath::authorize(temp.path(), &SafetyRoots::from_roots(&[], None))
                .expect("authorized");
        assert_eq!(runner.open_folder(&folder), Err(error));
        assert_eq!(
            runner.opened_folders(),
            vec![temp.path().display().to_string()]
        );
    }

    #[test]
    fn launch_error_exposes_path_reason_and_user_step() {
        let breakaway = LaunchError::JobBreakaway {
            reason: "access denied".to_owned(),
            user_step: "run the command".to_owned(),
        };
        assert!(breakaway.is_job_breakaway());
        assert_eq!(breakaway.user_step(), Some("run the command"));
        assert_eq!(breakaway.path(), None);

        let powershell = LaunchError::PowerShell {
            path: "pwsh.exe".to_owned(),
            reason: "missing".to_owned(),
        };
        assert_eq!(powershell.path(), Some("pwsh.exe"));
        assert_eq!(powershell.reason(), "missing");
    }

    #[cfg(windows)]
    #[test]
    fn windows_command_line_round_trips_tricky_arguments() {
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

        let argv = vec![
            repo()
                .join("probes/.venv/Scripts/pymhf.exe")
                .display()
                .to_string(),
            "run".to_owned(),
            repo()
                .join("probes/output/a b'c/mods")
                .display()
                .to_string(),
            String::new(),
            "trailing\\".to_owned(),
            "quote\"inside".to_owned(),
        ];
        let command_line = windows_command_line(&argv);
        let mut count = 0_i32;
        // SAFETY: `command_line` is a null-terminated wide string and `count`
        // is writable; the returned array is freed with LocalFree.
        let parsed = unsafe { CommandLineToArgvW(command_line.as_ptr(), &raw mut count) };
        assert!(!parsed.is_null());
        let count = usize::try_from(count).expect("non-negative argument count");
        let mut round_tripped = Vec::new();
        for index in 0..count {
            // SAFETY: CommandLineToArgvW returned `count` valid wide strings.
            let pointer = unsafe { *parsed.add(index) };
            let mut length = 0_usize;
            // SAFETY: the string is null-terminated by the API.
            unsafe {
                while *pointer.add(length) != 0 {
                    length += 1;
                }
            }
            // SAFETY: `length` counts initialized u16 values.
            let slice = unsafe { std::slice::from_raw_parts(pointer, length) };
            round_tripped.push(String::from_utf16_lossy(slice));
        }
        // SAFETY: `parsed` came from CommandLineToArgvW.
        unsafe { LocalFree(parsed.cast()) };
        assert_eq!(round_tripped, argv);
    }

    #[cfg(windows)]
    #[test]
    fn powershell_verification_rejects_missing_and_wrong_architecture() {
        let temp = tempfile::tempdir().expect("temp PowerShell tree");
        let missing = temp.path().join("pwsh.exe");
        let error = verify_powershell_path(&missing).expect_err("missing");
        assert!(matches!(error, LaunchError::PowerShell { .. }));
        assert!(error.reason().contains("unavailable"));

        let mut bytes = vec![0_u8; 0x100];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&0x80_u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x84..0x86].copy_from_slice(&0x014c_u16.to_le_bytes());
        bytes[0x98..0x9a].copy_from_slice(&0x010b_u16.to_le_bytes());
        let x86 = temp.path().join("x86.exe");
        fs::write(&x86, &bytes).expect("write x86 PE");
        let error = verify_powershell_path(&x86).expect_err("x86");
        assert!(error.reason().contains("64-bit x86-64"));

        let x86_dir = temp
            .path()
            .join("Program Files (x86)")
            .join("PowerShell")
            .join("pwsh.exe");
        let error = verify_powershell_path(&x86_dir).expect_err("x86 directory");
        assert!(error.reason().contains("Program Files (x86)"));
    }

    #[cfg(windows)]
    #[test]
    fn a_second_check_child_is_refused_while_one_is_running() {
        let runner = WindowsProcessRunner::new();
        let running = CheckHandle {
            id: 77,
            command: AllowlistedCommand::Check,
            argv: Vec::new(),
            cwd: String::new(),
            started_at: "2026-12-08T00:00:00.000Z".to_owned(),
            shared: Arc::new(CheckShared::new()),
            job: None,
        };
        *lock_unpoison(&runner.active_check) = Some(running);

        let handle = runner.run_check_child(
            &CheckChildSpec::new(DevTask::Check, repo()),
            Arc::new(|_| {}),
        );
        let result = handle.wait();
        assert_eq!(result.outcome, AttemptOutcome::LaunchError);
        assert!(result.error.expect("error").contains("still running"));
    }

    #[cfg(windows)]
    #[test]
    fn installed_powershell_is_verified_by_default() {
        let runner = WindowsProcessRunner::new();
        let verified = runner.verify_powershell().expect("installed pwsh");
        assert_eq!(verified.path(), Path::new(POWERSHELL_7_X64));
    }

    #[cfg(windows)]
    #[test]
    fn game_launch_prechecks_require_session_paths_and_noninteractive_console() {
        let temp = tempfile::tempdir().expect("temp repo");
        let repo_root = temp.path();
        let session = repo_root.join("probes/output/session-1");
        let mods = session.join("mods");
        let scripts = repo_root.join("probes/.venv/Scripts");
        fs::create_dir_all(&mods).expect("mods");
        fs::create_dir_all(&scripts).expect("scripts");
        fs::write(scripts.join("pymhf.exe"), b"stand-in").expect("pymhf");
        fs::write(
            mods.join("pymhf.toml"),
            "[pymhf]\ninteractive_console = false\n",
        )
        .expect("config");
        let spec = GameLaunchSpec {
            available: true,
            pymhf_exe: scripts.join("pymhf.exe").display().to_string(),
            args: vec!["run".to_owned(), mods.display().to_string()],
            path_prefix: scripts.display().to_string(),
            user_step: "manual command".to_owned(),
            reason: None,
        };
        let request = GameLaunchRequest::new(spec.clone(), repo_root, &session, true, false);
        assert_eq!(verify_game_launch(&request), Ok(()));

        let unsaved = GameLaunchRequest::new(spec.clone(), repo_root, &session, false, false);
        assert!(matches!(
            verify_game_launch(&unsaved),
            Err(LaunchError::GameLaunchPrecheck {
                check: "run record",
                ..
            })
        ));

        let relaunch = GameLaunchRequest::new(spec.clone(), repo_root, &session, true, true);
        assert!(matches!(
            verify_game_launch(&relaunch),
            Err(LaunchError::GameLaunchPrecheck {
                check: "existing launch",
                ..
            })
        ));

        fs::write(
            mods.join("pymhf.toml"),
            "[pymhf]\ninteractive_console = true\n",
        )
        .expect("config");
        assert!(matches!(
            verify_game_launch(&request),
            Err(LaunchError::GameLaunchPrecheck {
                check: "interactive console",
                ..
            })
        ));

        let mut wrong_args = spec;
        wrong_args.args = vec!["run".to_owned(), "C:\\elsewhere".to_owned()];
        let wrong = GameLaunchRequest::new(wrong_args, repo_root, &session, true, false);
        assert!(matches!(
            verify_game_launch(&wrong),
            Err(LaunchError::GameLaunchPrecheck {
                check: "mods directory",
                ..
            })
        ));
    }
}
