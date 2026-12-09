//! `Probe_Runner` results, attach validation, and allowlisted commands.
//!
//! The Workbench never parses the runner's human-readable output to discover a
//! session. `tools/probe-run.ps1 -ResultJson` writes one prefixed JSON object
//! per line; [`parse_runner_line`] accepts only those lines and ignores every
//! other stdout line, including the final `DONE rc=<n>`.
//!
//! This module is pure: it performs no process, filesystem, registry, or
//! Windows work. [`AllowlistedCommand`] is the single vocabulary from which the
//! `Process_Runner` may build a child process. It stores argument vectors, never
//! a command line for a shell to interpret, so paths containing spaces,
//! apostrophes, or shell metacharacters remain one exact argument each.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::companion_path::{PathPolicy, validate_session_id};

/// Prefix on every machine-readable `Probe_Runner` stdout line.
pub const RUNNER_JSON_PREFIX: &str = "ISS-PROBE-RUN-JSON ";

/// Alias used by callers that name the line prefix rather than the JSON.
pub const RUNNER_LINE_PREFIX: &str = RUNNER_JSON_PREFIX;

/// Schema version written in `Runner_Event` and `Runner_Result` objects.
pub const RUNNER_RESULT_SCHEMA: u32 = 1;

/// Schema version written in `Runner_Event` objects.
pub const RUNNER_EVENT_SCHEMA: u32 = RUNNER_RESULT_SCHEMA;

/// Standard 64-bit PowerShell 7 path required for `Dev_Task` children.
pub const POWERSHELL_7_X64: &str = r"C:\Program Files\PowerShell\7\pwsh.exe";

/// Windows Explorer path used for an explicit `Folder_Open` action.
pub const EXPLORER_EXE: &str = r"C:\Windows\explorer.exe";

/// The runner failure codes written by `probe-run -ResultJson`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunnerFailureCode {
    /// The doctor gate failed.
    Doctor,
    /// An NMS.rs, ASI, or `winhttp.dll` loader conflict was found.
    Loader,
    /// The installed `Game_Build` and nmspy differ.
    BuildMismatch,
    /// Signature resolution or the signature gate failed.
    Signature,
    /// NMS was already running.
    RunningGame,
    /// A Probe name was invalid or unavailable.
    ProbeName,
    /// Save backup failed or produced no usable backup.
    Backup,
    /// Session validation or writing failed.
    SessionWrite,
}

impl RunnerFailureCode {
    /// Every failure code in gate order.
    pub const ALL: [Self; 8] = [
        Self::Doctor,
        Self::Loader,
        Self::BuildMismatch,
        Self::Signature,
        Self::RunningGame,
        Self::ProbeName,
        Self::Backup,
        Self::SessionWrite,
    ];

    /// The stable failure-code label written by `probe-run -ResultJson`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Doctor => "doctor",
            Self::Loader => "loader",
            Self::BuildMismatch => "build-mismatch",
            Self::Signature => "signature",
            Self::RunningGame => "running-game",
            Self::ProbeName => "probe-name",
            Self::Backup => "backup",
            Self::SessionWrite => "session-write",
        }
    }

    /// Parses a runner failure-code label.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|code| code.as_str() == text)
    }
}

impl fmt::Display for RunnerFailureCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One `Runner_Event` line emitted when a `Probe_Runner` stage begins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerEvent {
    /// Runner protocol schema.
    pub schema: u32,
    /// Stage that is beginning, such as `doctor` or `ready`.
    pub stage: String,
    /// True when the runner is still on its successful path.
    pub success: bool,
    /// Failure code when the stage started a failure path.
    #[serde(default)]
    pub failure_code: Option<RunnerFailureCode>,
}

/// The runner-produced pyMHF `Game_Launch` specification.
///
/// This is data, not a shell command. `args` is passed directly as the child
/// argument vector and `pymhf_exe` as its executable. `user_step` is display
/// text only and is never executed by the Workbench.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameLaunchSpec {
    /// False when the runner could not find `pymhf.exe`.
    pub available: bool,
    /// Absolute path to `probes\.venv\Scripts\pymhf.exe`.
    pub pymhf_exe: String,
    /// Argument vector, normally `run` followed by the absolute mods directory.
    #[serde(default)]
    pub args: Vec<String>,
    /// Directory to prepend to the child's `PATH`.
    #[serde(default)]
    pub path_prefix: String,
    /// Human-readable `USER STEP:` command for manual fallback.
    #[serde(default)]
    pub user_step: String,
    /// Why the launch is unavailable, when `available` is false.
    #[serde(default)]
    pub reason: Option<String>,
}

impl GameLaunchSpec {
    /// True when the runner found the pyMHF executable.
    #[must_use]
    pub const fn is_available(&self) -> bool {
        self.available
    }

    /// The exact argument vector to pass after [`Self::pymhf_exe`].
    #[must_use]
    pub fn argument_vector(&self) -> Vec<String> {
        self.args.clone()
    }
}

/// The final `Runner_Result` line produced by `probe-run -ResultJson`.
///
/// The four booleans are protocol fields written by the PowerShell runner;
/// they are kept as explicit booleans so the JSON contract stays exact.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerResult {
    /// Runner protocol schema.
    pub schema: u32,
    /// Last stage the runner reached.
    pub stage: String,
    /// True only when the runner passed its gates.
    pub success: bool,
    /// Process exit code reported by the runner.
    pub exit_code: i32,
    /// True when this was a `-DryRun`.
    pub dry_run: bool,
    /// Failure code, or null on success.
    #[serde(default)]
    pub failure_code: Option<RunnerFailureCode>,
    /// Human-readable failure reason, or null on success.
    #[serde(default)]
    pub failure_reason: Option<String>,
    /// `Game_Build` observed by the doctor, when available.
    #[serde(default)]
    pub game_build: Option<String>,
    /// Installed nmspy version observed by the doctor, when available.
    #[serde(default)]
    pub nmspy: Option<String>,
    /// Whether the installed nmspy differs from `Game_Build`.
    pub build_mismatch: bool,
    /// Whether `-AllowBuildMismatch` was authorized.
    pub allow_build_mismatch: bool,
    /// Probe names associated with the run.
    pub probes: Vec<String>,
    /// Session id assigned or planned by the runner.
    #[serde(default)]
    pub session_id: Option<String>,
    /// `Session_Directory` assigned or planned by the runner.
    #[serde(default)]
    pub session_dir: Option<String>,
    /// Verified backup directory, when a real run reached the backup.
    #[serde(default)]
    pub backup_dir: Option<String>,
    /// Session `mods` directory, when the runner reached session files.
    #[serde(default)]
    pub mods_dir: Option<String>,
    /// `Game_Launch` specification, or null when the runner did not plan one.
    #[serde(default)]
    pub game_launch: Option<GameLaunchSpec>,
}

/// A successfully validated real-run attach plan.
///
/// Every session-identifying value comes from the `Runner_Result`; none is
/// inferred from a user selection or from the process command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachPlan {
    /// Session id from the `Runner_Result`.
    pub session_id: String,
    /// `Session_Directory` from the `Runner_Result`, which is the direct child of
    /// the configured output root named by `session_id`.
    pub session_dir: String,
    /// Verified backup directory from the `Runner_Result`.
    pub backup_dir: Option<String>,
    /// Session `mods` directory from the `Runner_Result`.
    pub mods_dir: Option<String>,
    /// The runner-produced `Game_Launch` specification.
    pub game_launch: GameLaunchSpec,
}

/// Why a `Runner_Result` cannot be used to attach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunnerRejectionReason {
    /// The runner reported `success = false`.
    UnsuccessfulResult,
    /// The `Runner_Result` has no session id.
    MissingSessionId,
    /// The `Runner_Result` has no `Session_Directory`.
    MissingSessionDirectory,
    /// The session id is not one safe path component.
    InvalidSessionId,
    /// The `Session_Directory` is not the direct child named by the session id.
    SessionDirectoryMismatch,
    /// The `Runner_Result` has no `Game_Launch` specification.
    MissingGameLaunch,
}

impl RunnerRejectionReason {
    /// Stable machine-readable reason label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnsuccessfulResult => "unsuccessful-result",
            Self::MissingSessionId => "missing-session-id",
            Self::MissingSessionDirectory => "missing-session-directory",
            Self::InvalidSessionId => "invalid-session-id",
            Self::SessionDirectoryMismatch => "session-directory-mismatch",
            Self::MissingGameLaunch => "missing-game-launch",
        }
    }
}

impl fmt::Display for RunnerRejectionReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A refused `Runner_Result` with the expected and observed identity values.
///
/// `expected_session_id` is the `Runner_Result`'s id and
/// `expected_session_dir` is the direct child of the configured output root
/// with that name. `observed_session_dir` is exactly what the runner reported,
/// and `observed_session_id` is the final path component of that directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerRejection {
    /// Why the result was refused.
    pub reason: RunnerRejectionReason,
    /// Human-readable detail for the refusal.
    pub detail: String,
    /// Session id expected from the `Runner_Result`.
    pub expected_session_id: Option<String>,
    /// Session id observed as the `Session_Directory`'s final component.
    pub observed_session_id: Option<String>,
    /// Direct child of the output root expected from the session id.
    pub expected_session_dir: Option<String>,
    /// `Session_Directory` exactly as reported by the runner.
    pub observed_session_dir: Option<String>,
}

impl fmt::Display for RunnerRejection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: {} (expected session id {:?}, observed session id {:?}, expected directory {:?}, observed directory {:?})",
            self.reason,
            self.detail,
            self.expected_session_id,
            self.observed_session_id,
            self.expected_session_dir,
            self.observed_session_dir
        )
    }
}

impl std::error::Error for RunnerRejection {}

/// One successfully decoded prefixed runner line.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RunnerLine {
    /// The final `Runner_Result`.
    Result(RunnerResult),
    /// A stage event.
    Event(RunnerEvent),
}

impl RunnerLine {
    /// Returns the final result when this line is a `Runner_Result`.
    #[must_use]
    pub const fn as_result(&self) -> Option<&RunnerResult> {
        match self {
            Self::Result(result) => Some(result),
            Self::Event(_) => None,
        }
    }

    /// Returns the stage event when this line is a `Runner_Event`.
    #[must_use]
    pub const fn as_event(&self) -> Option<&RunnerEvent> {
        match self {
            Self::Event(event) => Some(event),
            Self::Result(_) => None,
        }
    }
}

/// Decodes one `Probe_Runner` stdout line.
///
/// Only a line beginning with exactly [`RUNNER_JSON_PREFIX`] is considered.
/// Human-readable text, `DONE rc=<n>`, malformed JSON, and prefixed lines that
/// are neither a `Runner_Event` nor a `Runner_Result` return `None`.
#[must_use]
pub fn parse_runner_line(line: &str) -> Option<RunnerLine> {
    let payload = line.strip_prefix(RUNNER_JSON_PREFIX)?;
    serde_json::from_str(payload).ok()
}

/// Returns the final path component of a Windows or slash-separated path.
fn observed_path_component(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|component| !component.is_empty())
        .map(str::to_owned)
}

/// Joins an output root and a session id for display without normalizing the
/// caller's path text.
fn expected_direct_child(output_root: &str, session_id: &str) -> String {
    if output_root.is_empty() {
        return session_id.to_owned();
    }
    let separator = if output_root.ends_with(['/', '\\']) {
        ""
    } else if output_root.contains('/') && !output_root.contains('\\') {
        "/"
    } else {
        "\\"
    };
    format!("{output_root}{separator}{session_id}")
}

/// Validates a real `Runner_Result` before the Workbench attaches to its session.
///
/// The result must be successful with a zero exit code, carry a session id and
/// `Session_Directory`, have that directory as the direct child of
/// `output_root` named by the id, and carry a `Game_Launch` specification. A
/// `success = true` value paired with a nonzero exit code is inconsistent and
/// is rejected as unsuccessful. A `Game_Launch` may itself be marked
/// unavailable by the runner (for example when `pymhf.exe` is missing); that
/// is still a valid `Runner_Result` and is handled by the `Game_Launch` prechecks.
///
/// The `Session_Metadata` id comparison in Requirement 7.7 is performed by the
/// application after it reads `session.json`, using
/// [`crate::companion_session::compare_identity`].
#[allow(clippy::result_large_err)]
pub fn validate_result(
    result: &RunnerResult,
    output_root: &str,
) -> Result<AttachPlan, RunnerRejection> {
    let expected_session_id = result.session_id.clone();
    let observed_session_id = result
        .session_dir
        .as_deref()
        .and_then(observed_path_component);
    let expected_session_dir = result
        .session_id
        .as_deref()
        .map(|session_id| expected_direct_child(output_root, session_id));
    let observed_session_dir = result.session_dir.clone();

    let reject = |reason, detail: String| RunnerRejection {
        reason,
        detail,
        expected_session_id: expected_session_id.clone(),
        observed_session_id: observed_session_id.clone(),
        expected_session_dir: expected_session_dir.clone(),
        observed_session_dir: observed_session_dir.clone(),
    };

    if !result.success || result.exit_code != 0 {
        let detail = if result.success {
            format!(
                "probe-run reported success with inconsistent exit code {}",
                result.exit_code
            )
        } else {
            format!(
                "probe-run reported failure {:?} with exit code {}",
                result.failure_code, result.exit_code
            )
        };
        return Err(reject(RunnerRejectionReason::UnsuccessfulResult, detail));
    }

    let Some(session_id) = result.session_id.as_deref() else {
        return Err(reject(
            RunnerRejectionReason::MissingSessionId,
            "the `Runner_Result` has no session_id".to_owned(),
        ));
    };
    let Some(session_dir) = result.session_dir.as_deref() else {
        return Err(reject(
            RunnerRejectionReason::MissingSessionDirectory,
            "the `Runner_Result` has no session_dir".to_owned(),
        ));
    };

    if let Err(error) = validate_session_id(session_id) {
        return Err(reject(
            RunnerRejectionReason::InvalidSessionId,
            format!("invalid session id {session_id:?}: {}", error.reason()),
        ));
    }

    let policy = PathPolicy::new(output_root, session_dir, &[]).map_err(|error| {
        reject(
            RunnerRejectionReason::SessionDirectoryMismatch,
            format!(
                "the `Runner_Result` `Session_Directory` is not the direct child of {output_root:?} named by {session_id:?}: {}",
                error.reason()
            ),
        )
    })?;
    if !policy.session_id().eq_ignore_ascii_case(session_id) {
        return Err(reject(
            RunnerRejectionReason::SessionDirectoryMismatch,
            format!(
                "the `Runner_Result` session id {session_id:?} does not match its `Session_Directory` name {:?}",
                policy.session_id()
            ),
        ));
    }

    let Some(game_launch) = result.game_launch.clone() else {
        return Err(reject(
            RunnerRejectionReason::MissingGameLaunch,
            "the `Runner_Result` has no game_launch specification".to_owned(),
        ));
    };

    Ok(AttachPlan {
        session_id: session_id.to_owned(),
        session_dir: session_dir.to_owned(),
        backup_dir: result.backup_dir.clone(),
        mods_dir: result.mods_dir.clone(),
        game_launch,
    })
}

/// One repository `Dev_Task` the Workbench may run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevTask {
    /// `check`.
    Check,
    /// `test-probes`.
    TestProbes,
    /// `probe-run` with exactly one Probe and the machine-readable result.
    ProbeRun {
        /// The one Probe name, passed as one argument.
        probe: String,
        /// Add `-AllowBuildMismatch`.
        allow_build_mismatch: bool,
        /// Add `-DryRun`.
        dry_run: bool,
    },
    /// `probe-check <session-log> --format json`.
    ProbeCheck {
        /// Attached `Session_Log` path, passed as one argument.
        session_log: String,
    },
    /// Test/diagnostic argument echo. Production pipeline code never creates
    /// this variant; the `Test_Suite` uses it to verify argument preservation.
    EchoArgs {
        /// Values to pass after `echo-args`, each as one argument.
        arguments: Vec<String>,
    },
}

impl DevTask {
    /// The stable `tools/dev.ps1` task name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::TestProbes => "test-probes",
            Self::ProbeRun { .. } => "probe-run",
            Self::ProbeCheck { .. } => "probe-check",
            Self::EchoArgs { .. } => "echo-args",
        }
    }

    /// Arguments that follow the task name.
    #[must_use]
    pub fn arguments(&self) -> Vec<String> {
        match self {
            Self::Check | Self::TestProbes => Vec::new(),
            Self::ProbeRun {
                probe,
                allow_build_mismatch,
                dry_run,
            } => {
                let mut arguments = vec![
                    "-Probes".to_owned(),
                    probe.clone(),
                    "-ResultJson".to_owned(),
                ];
                if *allow_build_mismatch {
                    arguments.push("-AllowBuildMismatch".to_owned());
                }
                if *dry_run {
                    arguments.push("-DryRun".to_owned());
                }
                arguments
            }
            Self::ProbeCheck { session_log } => vec![
                session_log.clone(),
                "--format".to_owned(),
                "json".to_owned(),
            ],
            Self::EchoArgs { arguments } => arguments.clone(),
        }
    }

    /// Converts this task into the `Allowlisted_Command` vocabulary.
    #[must_use]
    pub fn allowlisted(self) -> AllowlistedCommand {
        AllowlistedCommand::from(self)
    }
}

/// A command the `Process_Runner` is allowed to start.
///
/// There is no variant for an arbitrary executable or command string. `Dev_Task`
/// children use the fixed 64-bit PowerShell 7 entry point; `Game_Launch` uses
/// only the `Runner_Result` specification; `Folder_Open` uses Explorer on one
/// folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AllowlistedCommand {
    /// `check` `Dev_Task`.
    Check,
    /// `test-probes` `Dev_Task`.
    TestProbes,
    /// `probe-run` `Dev_Task`.
    ProbeRun {
        /// The one Probe name.
        probe: String,
        /// Add `-AllowBuildMismatch`.
        allow_build_mismatch: bool,
        /// Add `-DryRun`.
        dry_run: bool,
    },
    /// `probe-check` `Dev_Task`.
    ProbeCheck {
        /// Attached `Session_Log` path.
        session_log: String,
    },
    /// Test/diagnostic argument echo through `tools/dev.ps1`.
    EchoArgs {
        /// Arguments to pass after `echo-args`.
        arguments: Vec<String>,
    },
    /// The runner-produced `Game_Launch`.
    GameLaunch(GameLaunchSpec),
    /// One explicit, user-requested Explorer folder open.
    OpenFolder {
        /// The folder to show in Explorer.
        folder: String,
    },
}

impl From<DevTask> for AllowlistedCommand {
    fn from(task: DevTask) -> Self {
        match task {
            DevTask::Check => Self::Check,
            DevTask::TestProbes => Self::TestProbes,
            DevTask::ProbeRun {
                probe,
                allow_build_mismatch,
                dry_run,
            } => Self::ProbeRun {
                probe,
                allow_build_mismatch,
                dry_run,
            },
            DevTask::ProbeCheck { session_log } => Self::ProbeCheck { session_log },
            DevTask::EchoArgs { arguments } => Self::EchoArgs { arguments },
        }
    }
}

impl AllowlistedCommand {
    /// The `Dev_Task` name for a `Dev_Task` child, or `None` for `Game_Launch` and
    /// `Folder_Open`.
    #[must_use]
    pub const fn task_name(&self) -> Option<&'static str> {
        match self {
            Self::Check => Some("check"),
            Self::TestProbes => Some("test-probes"),
            Self::ProbeRun { .. } => Some("probe-run"),
            Self::ProbeCheck { .. } => Some("probe-check"),
            Self::EchoArgs { .. } => Some("echo-args"),
            Self::GameLaunch(_) | Self::OpenFolder { .. } => None,
        }
    }

    /// The arguments after the `Dev_Task` name, or the `Game_Launch`/`Folder_Open`
    /// argument vector.
    #[must_use]
    pub fn task_arguments(&self) -> Vec<String> {
        match self {
            Self::Check | Self::TestProbes => Vec::new(),
            Self::ProbeRun {
                probe,
                allow_build_mismatch,
                dry_run,
            } => DevTask::ProbeRun {
                probe: probe.clone(),
                allow_build_mismatch: *allow_build_mismatch,
                dry_run: *dry_run,
            }
            .arguments(),
            Self::ProbeCheck { session_log } => DevTask::ProbeCheck {
                session_log: session_log.clone(),
            }
            .arguments(),
            Self::EchoArgs { arguments } => arguments.clone(),
            Self::GameLaunch(spec) => spec.args.clone(),
            Self::OpenFolder { folder } => vec![folder.clone()],
        }
    }

    /// Builds the complete argument vector for the child process, excluding
    /// its executable.
    ///
    /// `Dev_Task` arguments begin with the fixed PowerShell switches and the
    /// repository's `tools/dev.ps1` path. Each input value remains a separate
    /// element; no quoting or shell string is constructed.
    #[must_use]
    pub fn arguments(&self, repo_root: &str) -> Vec<String> {
        match self {
            Self::Check
            | Self::TestProbes
            | Self::ProbeRun { .. }
            | Self::ProbeCheck { .. }
            | Self::EchoArgs { .. } => {
                let task = self.task_name().unwrap_or_default();
                let task_arguments = self.task_arguments();
                let mut arguments = vec![
                    "-NoLogo".to_owned(),
                    "-NoProfile".to_owned(),
                    "-NonInteractive".to_owned(),
                    "-ExecutionPolicy".to_owned(),
                    "Bypass".to_owned(),
                    "-File".to_owned(),
                    repo_file(repo_root, "tools", "dev.ps1"),
                    task.to_owned(),
                ];
                arguments.extend(task_arguments);
                arguments
            }
            Self::GameLaunch(spec) => spec.args.clone(),
            Self::OpenFolder { folder } => vec![folder.clone()],
        }
    }

    /// Alias for [`Self::arguments`].
    #[must_use]
    pub fn args(&self, repo_root: &str) -> Vec<String> {
        self.arguments(repo_root)
    }

    /// The executable path for this command.
    #[must_use]
    pub fn executable(&self) -> &str {
        match self {
            Self::Check
            | Self::TestProbes
            | Self::ProbeRun { .. }
            | Self::ProbeCheck { .. }
            | Self::EchoArgs { .. } => POWERSHELL_7_X64,
            Self::GameLaunch(spec) => &spec.pymhf_exe,
            Self::OpenFolder { .. } => EXPLORER_EXE,
        }
    }

    /// Builds `[executable, arguments...]` without a shell command string.
    #[must_use]
    pub fn argv(&self, repo_root: &str) -> Vec<String> {
        let arguments = self.arguments(repo_root);
        let mut argv = Vec::with_capacity(1 + arguments.len());
        argv.push(self.executable().to_owned());
        argv.extend(arguments);
        argv
    }
}

/// Builds the child argument vector for an `Allowlisted_Command`.
///
/// This is the free-function form of [`AllowlistedCommand::arguments`].
#[must_use]
pub fn build_arguments(command: &AllowlistedCommand, repo_root: &str) -> Vec<String> {
    command.arguments(repo_root)
}

/// Builds `[executable, arguments...]` for an `Allowlisted_Command`.
#[must_use]
pub fn build_command(command: &AllowlistedCommand, repo_root: &str) -> Vec<String> {
    command.argv(repo_root)
}

/// Joins a repository-relative child path while preserving the repository
/// path text and using its slash style.
fn repo_file(repo_root: &str, first: &str, second: &str) -> String {
    let slash_style = repo_root.contains('/') && !repo_root.contains('\\');
    let separator = if slash_style { "/" } else { "\\" };
    let first = if slash_style {
        first.replace('\\', "/")
    } else {
        first.to_owned()
    };
    let second = if slash_style {
        second.replace('\\', "/")
    } else {
        second.to_owned()
    };

    if repo_root.is_empty() {
        format!("{first}{separator}{second}")
    } else if repo_root.ends_with(['/', '\\']) {
        format!("{repo_root}{first}{separator}{second}")
    } else {
        format!("{repo_root}{separator}{first}{separator}{second}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO: &str = r"C:\Repos\No Man's Sky\ISS O'Clock";
    const OUTPUT: &str = r"C:\Repos\No Man's Sky\ISS O'Clock\probes\output";
    const SESSION_ID: &str = "20261208T120000Z-3fa2";

    fn game_launch() -> GameLaunchSpec {
        GameLaunchSpec {
            available: true,
            pymhf_exe: format!(r"{REPO}\probes\.venv\Scripts\pymhf.exe"),
            args: vec!["run".to_owned(), format!(r"{OUTPUT}\{SESSION_ID}\mods")],
            path_prefix: format!(r"{REPO}\probes\.venv\Scripts"),
            user_step: "$env:Path = '...'; & 'pymhf.exe' run 'mods'".to_owned(),
            reason: None,
        }
    }

    fn successful_result() -> RunnerResult {
        RunnerResult {
            schema: RUNNER_RESULT_SCHEMA,
            stage: "ready".to_owned(),
            success: true,
            exit_code: 0,
            dry_run: false,
            failure_code: None,
            failure_reason: None,
            game_build: Some("187408".to_owned()),
            nmspy: Some("187080.0".to_owned()),
            build_mismatch: true,
            allow_build_mismatch: true,
            probes: vec!["inventory_layout".to_owned()],
            session_id: Some(SESSION_ID.to_owned()),
            session_dir: Some(format!(r"{OUTPUT}\{SESSION_ID}")),
            backup_dir: Some(r"C:\Users\tester\NMS-Save-Backups\NMS-20261208T115900Z".to_owned()),
            mods_dir: Some(format!(r"{OUTPUT}\{SESSION_ID}\mods")),
            game_launch: Some(game_launch()),
        }
    }

    #[test]
    fn failure_codes_map_to_runner_labels() {
        let expected = [
            (RunnerFailureCode::Doctor, "doctor"),
            (RunnerFailureCode::Loader, "loader"),
            (RunnerFailureCode::BuildMismatch, "build-mismatch"),
            (RunnerFailureCode::Signature, "signature"),
            (RunnerFailureCode::RunningGame, "running-game"),
            (RunnerFailureCode::ProbeName, "probe-name"),
            (RunnerFailureCode::Backup, "backup"),
            (RunnerFailureCode::SessionWrite, "session-write"),
        ];

        assert_eq!(
            RunnerFailureCode::ALL.as_slice(),
            expected.map(|(code, _)| code)
        );
        for (code, label) in expected {
            assert_eq!(code.as_str(), label);
            assert_eq!(RunnerFailureCode::parse(label), Some(code));
            assert_eq!(
                serde_json::to_string(&code).expect("failure code serializes"),
                format!("\"{label}\"")
            );
            let decoded: RunnerFailureCode =
                serde_json::from_str(&format!("\"{label}\"")).expect("failure code parses");
            assert_eq!(decoded, code);
        }
        assert_eq!(RunnerFailureCode::parse("build_mismatch"), None);
    }

    #[test]
    fn mixed_stdout_decodes_only_prefixed_runner_lines() {
        let event = RunnerEvent {
            schema: RUNNER_EVENT_SCHEMA,
            stage: "doctor".to_owned(),
            success: true,
            failure_code: None,
        };
        let result = successful_result();
        let event_line = format!(
            "{RUNNER_JSON_PREFIX}{}",
            serde_json::to_string(&event).expect("event serializes")
        );
        let result_line = format!(
            "{RUNNER_JSON_PREFIX}{}",
            serde_json::to_string(&result).expect("result serializes")
        );
        let stream = [
            "Running Doctor precondition checks.",
            "ISS-PROBE-RUN-JSON not-json",
            "prefix ISS-PROBE-RUN-JSON {\"schema\":1}",
            event_line.as_str(),
            "DONE rc=0",
            result_line.as_str(),
        ];

        let decoded = stream
            .into_iter()
            .filter_map(parse_runner_line)
            .collect::<Vec<_>>();

        assert_eq!(
            decoded,
            vec![RunnerLine::Event(event), RunnerLine::Result(result)]
        );
        assert_eq!(parse_runner_line("DONE rc=0"), None);
        assert_eq!(parse_runner_line("ISS-PROBE-RUN-JSON "), None);
    }

    #[test]
    fn mixed_stream_result_preserves_paths_exactly() {
        let mut result = successful_result();
        result.session_id = Some("session 'quoted' value".to_owned());
        // Use a valid direct-child path for validation separately; this parse
        // test only proves that path text survives the JSON protocol.
        let line = format!(
            "{RUNNER_JSON_PREFIX}{}",
            serde_json::to_string(&result).expect("result serializes")
        );

        let Some(RunnerLine::Result(decoded)) = parse_runner_line(&line) else {
            panic!("prefixed result should decode");
        };
        assert_eq!(
            decoded.session_id.as_deref(),
            Some("session 'quoted' value")
        );
        let expected_pymhf = format!(r"{REPO}\probes\.venv\Scripts\pymhf.exe");
        assert_eq!(
            decoded
                .game_launch
                .as_ref()
                .map(|launch| launch.pymhf_exe.as_str()),
            Some(expected_pymhf.as_str())
        );
    }

    #[test]
    fn validate_result_accepts_the_direct_child_session() {
        let result = successful_result();
        let plan = validate_result(&result, OUTPUT).expect("valid result attaches");

        assert_eq!(plan.session_id, SESSION_ID);
        assert_eq!(plan.session_dir, format!(r"{OUTPUT}\{SESSION_ID}"));
        assert_eq!(plan.backup_dir, result.backup_dir);
        assert_eq!(plan.game_launch, result.game_launch.expect("launch"));
    }

    #[test]
    fn validate_result_rejection_carries_expected_and_observed_values() {
        let mut result = successful_result();
        result.session_dir = Some(format!(r"{OUTPUT}\other-session"));

        let rejection = validate_result(&result, OUTPUT).expect_err("mismatched directory");

        assert_eq!(
            rejection.reason,
            RunnerRejectionReason::SessionDirectoryMismatch
        );
        assert_eq!(rejection.expected_session_id.as_deref(), Some(SESSION_ID));
        assert_eq!(
            rejection.observed_session_id.as_deref(),
            Some("other-session")
        );
        assert_eq!(
            rejection.expected_session_dir,
            Some(format!(r"{OUTPUT}\{SESSION_ID}"))
        );
        assert_eq!(
            rejection.observed_session_dir,
            Some(format!(r"{OUTPUT}\other-session"))
        );
    }

    #[test]
    fn validate_result_rejects_failed_and_launchless_results() {
        let mut failed = successful_result();
        failed.success = false;
        failed.exit_code = 1;
        failed.failure_code = Some(RunnerFailureCode::BuildMismatch);
        assert_eq!(
            validate_result(&failed, OUTPUT)
                .expect_err("failed result")
                .reason,
            RunnerRejectionReason::UnsuccessfulResult
        );

        let mut no_launch = successful_result();
        no_launch.game_launch = None;
        assert_eq!(
            validate_result(&no_launch, OUTPUT)
                .expect_err("missing launch")
                .reason,
            RunnerRejectionReason::MissingGameLaunch
        );

        let mut unavailable = successful_result();
        let launch = unavailable.game_launch.as_mut().expect("launch");
        launch.available = false;
        launch.reason = Some("pyMHF executable not found".to_owned());
        assert!(
            validate_result(&unavailable, OUTPUT).is_ok(),
            "an unavailable launch spec is still a valid runner result"
        );
    }

    #[test]
    fn allowlisted_arguments_preserve_paths_and_probe_names() {
        let probe = "probe 'name' with spaces";
        let command = AllowlistedCommand::ProbeRun {
            probe: probe.to_owned(),
            allow_build_mismatch: true,
            dry_run: true,
        };
        let arguments = command.arguments(REPO);

        assert!(arguments.iter().any(|argument| argument == probe));
        assert!(arguments.iter().any(|argument| argument == "-ResultJson"));
        assert!(
            arguments
                .iter()
                .any(|argument| argument == "-AllowBuildMismatch")
        );
        assert!(arguments.iter().any(|argument| argument == "-DryRun"));
        assert!(
            arguments
                .iter()
                .any(|argument| { argument == &format!(r"{REPO}\tools\dev.ps1") })
        );
        assert!(!arguments.iter().any(|argument| argument.contains("& '")));
    }

    #[test]
    fn game_launch_arguments_use_the_runner_vector_without_a_shell() {
        let launch = game_launch();
        let command = AllowlistedCommand::GameLaunch(launch.clone());

        assert_eq!(command.arguments(REPO), launch.args);
        assert_eq!(
            command.argv(REPO),
            vec![
                launch.pymhf_exe.clone(),
                launch.args[0].clone(),
                launch.args[1].clone()
            ]
        );
        assert_eq!(command.executable(), launch.pymhf_exe);
    }

    #[test]
    fn echo_args_keeps_each_value_as_one_argument() {
        let raw = vec![
            REPO.to_owned(),
            "O'Brien ; $HOME ` whoami `".to_owned(),
            "two words".to_owned(),
        ];
        let command = AllowlistedCommand::EchoArgs {
            arguments: raw.clone(),
        };
        let arguments = command.arguments(REPO);

        for value in raw {
            assert_eq!(
                arguments
                    .iter()
                    .filter(|argument| **argument == value)
                    .count(),
                1
            );
        }
    }
}
