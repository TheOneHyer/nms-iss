#![allow(clippy::doc_markdown)]

//! Guided Probe Pipeline orchestration for the Probe Workbench.
//!
//! This module binds the pure [`iss_logic::workbench_pipeline`] state machine
//! to the single [`ProcessRunner`] and the durable
//! [`WorkbenchStateStore`]. Every process start is an explicit call made from
//! a user action; no elapsed-time, focus, or log transition starts a step.
//!
//! The controller keeps one current [`PipelineRecord`], streams each
//! Check_Child line into a bounded in-memory capture, persists the complete
//! captured streams in the state-directory `pipeline/` folder, and writes a
//! sidecar truncation note when the 16 MiB per-stream limit was reached. A
//! real `probe-run` is parsed only from `ISS-PROBE-RUN-JSON` lines. The final
//! result must agree with the process exit code and the configured output
//! root before the application is allowed to attach.
//!
//! The controller never starts NMS, pyMHF, Steam, or a non-allowlisted
//! command. The Game_Launch itself remains a separate, explicit action.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

use iss_logic::companion_run::{
    GameLaunchRecord, PipelineConfirmation, PipelineStepSummary, PipelineSummary, PymhfLogFile,
    RunRecord,
};
use iss_logic::workbench_pipeline::{
    Attempt, AttemptOutcome, Confirmation, PipelineRecord, PipelineStep, PreflightAck,
    append_attempt, build_mismatch_confirmed, build_mismatch_required, latest_attempt,
};
use iss_logic::workbench_runner::{
    AttachPlan, DevTask, GameLaunchSpec, RUNNER_RESULT_SCHEMA, RunnerEvent, RunnerFailureCode,
    RunnerLine, RunnerResult, parse_runner_line, validate_result,
};

use crate::platform::{
    CapturedStream, CheckChildResult, CheckChildSpec, CheckHandle, GameLaunchHandle, OutputLine,
    OutputStream, ProcessRunner, output_sink,
};
use crate::run_store::{RunClock, RunIdGenerator, RunTimestamp, SystemRunClock};
use crate::safety::SessionPaths;
use crate::state_store::{
    PIPELINE_OUTPUT_DIRECTORY, PipelineTransfer, RUN_PIPELINE_DIRECTORY, SettingsRead,
    StateStoreError, StateWriteReceipt, WorkbenchStateStore,
};

/// Confirmation text for a `Build_Mismatch` decision.
pub const BUILD_MISMATCH_CONFIRMATION_TEXT: &str = "Continue with -AllowBuildMismatch only for a per-hook-checked session; layout_unverified records cannot alone confirm a fact.";
/// Confirmation text for the real run that writes the backup and session.
pub const REAL_RUN_CONFIRMATION_TEXT: &str = "Run the real probe-run: it runs the doctor, signature, and loader gates, refuses while NMS.exe runs, creates a verified save backup under %USERPROFILE%\\NMS-Save-Backups, and creates the Session_Directory.";
/// User step shown when the probe virtual environment is missing.
pub const PROBE_ENV_USER_STEP: &str = "./dev probe-env";
/// Number of trailing output lines retained for a failed Attempt.
pub const FAILURE_TAIL_LINES: usize = 40;
/// Runner stages at which a real run can no longer be cancelled.
const CANCEL_WITHHELD_STAGES: [&str; 3] = ["backup", "session-files", "ready"];

/// Shown when the running Workbench is inside the default `target/` tree.
pub const CHECK_SELF_LOCK_MESSAGE: &str = "the Workbench is running from the workspace target directory; ./dev check cannot replace the running executable. Restart it with ./dev workbench.";

const RUNNER_RESULT_SUFFIX: &str = "runner-result.json";
const TRUNCATION_SUFFIX: &str = ".truncation.txt";

/// Where the running Workbench executable sits relative to the repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkbenchExecutableLocation {
    /// Inside the default `<repo>/target/` build tree.
    DefaultTarget,
    /// Inside the staged `<repo>/.iss/workbench/build/` tree.
    StagedBuild,
    /// Anywhere else, including an installed or copied executable.
    Elsewhere,
}

/// Classifies the running executable for the `./dev check` self-lock guard.
///
/// The default target directory is the tree that `./dev check` rebuilds, so a
/// running executable inside it cannot be replaced on Windows. The staged
/// build exists specifically to avoid that lock and is therefore not blocked.
#[must_use]
pub fn classify_workbench_executable(
    repo_root: &Path,
    executable: &Path,
) -> WorkbenchExecutableLocation {
    let executable = normalize_for_compare(executable);
    let target = normalize_for_compare(&repo_root.join("target"));
    let staged = normalize_for_compare(&repo_root.join(".iss").join("workbench").join("build"));
    if path_is_within(&executable, &target) {
        WorkbenchExecutableLocation::DefaultTarget
    } else if path_is_within(&executable, &staged) {
        WorkbenchExecutableLocation::StagedBuild
    } else {
        WorkbenchExecutableLocation::Elsewhere
    }
}

/// Case-insensitive, separator-normalized absolute path text.
fn normalize_for_compare(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('/', "\\").to_lowercase();
    // `current_exe` and canonicalization may return extended-length paths.
    if let Some(rest) = text.strip_prefix("\\\\?\\unc\\") {
        text = format!("\\\\{rest}");
    } else if let Some(rest) = text
        .strip_prefix("\\\\?\\")
        .or_else(|| text.strip_prefix("\\\\.\\"))
    {
        text = rest.to_owned();
    }
    let mut segments: Vec<&str> = Vec::new();
    for segment in text.split('\\') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.last().is_some_and(|last| *last != "..") {
                    segments.pop();
                } else {
                    segments.push("..");
                }
            }
            other => segments.push(other),
        }
    }
    let joined = segments.join("\\");
    // Preserve the leading separator of absolute Windows and UNC paths.
    if text.starts_with("\\\\") {
        format!("\\\\{joined}")
    } else {
        joined
    }
}

fn path_is_within(path: &str, root: &str) -> bool {
    if root.is_empty() {
        return false;
    }
    path == root || path.starts_with(&format!("{root}\\"))
}

/// A shared clock adapter so the controller can pass the same injected clock
/// to run-id generation and record timestamps.
#[derive(Clone)]
pub struct PipelineClock {
    inner: Arc<dyn RunClock>,
}

impl PipelineClock {
    /// Wraps a caller-supplied clock.
    #[must_use]
    pub fn new(clock: impl RunClock + 'static) -> Self {
        Self {
            inner: Arc::new(clock),
        }
    }

    /// Returns the current injected time.
    #[must_use]
    pub fn now(&self) -> RunTimestamp {
        self.inner.now()
    }
}

impl Default for PipelineClock {
    fn default() -> Self {
        Self::new(SystemRunClock)
    }
}

impl RunClock for PipelineClock {
    fn now(&self) -> RunTimestamp {
        self.inner.now()
    }
}

/// Explicit user confirmation for the real `probe-run` action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealRunConfirmation {
    /// Exact confirmation text shown to the user.
    pub text: String,
    /// RFC 3339 confirmation time.
    pub at: String,
}

impl RealRunConfirmation {
    /// Creates a non-empty confirmation.
    #[must_use]
    pub fn new(text: impl Into<String>, at: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            at: at.into(),
        }
    }
}

/// A validated real-run attach plan and the runner result that produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealRunPass {
    /// Values taken only from the real `Runner_Result`.
    pub plan: AttachPlan,
    /// The complete runner result.
    pub result: RunnerResult,
    /// Index of the real-run Attempt in the Pipeline record.
    pub attempt_index: usize,
}

/// What one non-blocking poll completed.
#[derive(Debug, Clone, Default)]
pub struct PipelinePoll {
    /// Step whose process ended during this poll, if any.
    pub completed_step: Option<PipelineStep>,
    /// Present only when a real `probe-run` passed validation and is ready to
    /// attach. The application creates the Run_Record and performs the
    /// metadata identity check.
    pub real_run: Option<RealRunPass>,
    /// User-facing notice for the completed step.
    pub notice: Option<String>,
}

/// A failed Pipeline operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineError {
    /// State-directory persistence or authorization failed.
    State(StateStoreError),
    /// No Pipeline exists yet; select a Probe first.
    NoPipeline,
    /// The requested step is not enabled by the pure state machine.
    NotEnabled {
        /// Requested step.
        step: PipelineStep,
        /// Why the action is currently unavailable.
        reason: String,
    },
    /// Another Check_Child is already running.
    AlreadyRunning { step: PipelineStep },
    /// No Check_Child is running.
    NotRunning,
    /// The running executable sits in `target/`, so `./dev check` would try to
    /// replace it while Windows has it locked.
    CheckSelfLock { reason: String },
    /// A Build_Mismatch dry run must be explicitly confirmed first.
    BuildMismatchConfirmationRequired,
    /// The real run needs its explicit confirmation first.
    RealRunConfirmationRequired,
    /// No passed dry run exists to copy the real-run flags from.
    NoPassedDryRun,
    /// The real run's `-AllowBuildMismatch` value cannot be established.
    UnknownDryRunFlags,
    /// Cancellation is withheld once the real runner reaches the backup.
    CancelWithheld { stage: String },
    /// The runner result cannot be used.
    RunnerResult(String),
    /// The session could not be attached.
    Attach(String),
}

impl fmt::Display for PipelineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::State(error) => write!(formatter, "{error}"),
            Self::NoPipeline => formatter.write_str("select a Probe before starting the Pipeline"),
            Self::NotEnabled { step, reason } => {
                write!(formatter, "Pipeline step `{step}` is not enabled: {reason}")
            }
            Self::AlreadyRunning { step } => {
                write!(formatter, "Pipeline step `{step}` is already running")
            }
            Self::NotRunning => formatter.write_str("no Check_Child is running"),
            Self::CheckSelfLock { reason } => formatter.write_str(reason),
            Self::BuildMismatchConfirmationRequired => formatter.write_str(
                "the dry run reported Build_Mismatch; record the explicit Build_Mismatch confirmation before retrying with -AllowBuildMismatch",
            ),
            Self::RealRunConfirmationRequired => formatter.write_str(
                "the real probe-run must be explicitly confirmed before it starts",
            ),
            Self::NoPassedDryRun => {
                formatter.write_str("no passed dry-run Attempt is available for the real run")
            }
            Self::UnknownDryRunFlags => formatter.write_str(
                "the latest passed dry-run Attempt has no argument vector; its -AllowBuildMismatch value cannot be reused",
            ),
            Self::CancelWithheld { stage } => write!(
                formatter,
                "cancel is unavailable after the real probe-run reached `{stage}`: the verified backup and session files are being written"
            ),
            Self::RunnerResult(reason) => write!(formatter, "Runner_Result rejected: {reason}"),
            Self::Attach(reason) => write!(formatter, "session attach refused: {reason}"),
        }
    }
}

impl std::error::Error for PipelineError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::State(error) => Some(error),
            _ => None,
        }
    }
}

impl From<StateStoreError> for PipelineError {
    fn from(error: StateStoreError) -> Self {
        Self::State(error)
    }
}

#[derive(Debug, Clone, Default)]
struct RunnerCapture {
    result: Option<RunnerResult>,
    events: Vec<RunnerEvent>,
    latest_stage: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct LiveCapture {
    lines: Vec<OutputLine>,
    pending_ui: Vec<OutputLine>,
    runner: RunnerCapture,
}

#[derive(Debug)]
struct ActiveCheck {
    step: PipelineStep,
    attempt_index: usize,
    handle: CheckHandle,
    capture: Arc<Mutex<LiveCapture>>,
}

/// The Pipeline controller. It owns one current Pipeline and the injected
/// Process_Runner, clock, and state store used by the application and tests.
pub struct PipelineController {
    repo_root: PathBuf,
    output_root: PathBuf,
    state: WorkbenchStateStore,
    runner: Arc<dyn ProcessRunner>,
    clock: PipelineClock,
    records: Vec<PipelineRecord>,
    current_index: Option<usize>,
    active: Option<ActiveCheck>,
    runner_results: BTreeMap<usize, RunnerResult>,
    real_run_confirmation: Option<RealRunConfirmation>,
    pending_real_run: Option<RealRunPass>,
    last_notice: Option<String>,
    last_failure_tail: Vec<String>,
    next_id_counter: u64,
    run_id_counter: u64,
    workbench_executable: Option<PathBuf>,
}

impl PipelineController {
    /// Opens the state store's Pipeline records and restores the most recently
    /// updated unfinished Pipeline. No record is created until a Probe is
    /// selected.
    pub fn new(
        repo_root: impl Into<PathBuf>,
        output_root: impl Into<PathBuf>,
        state: WorkbenchStateStore,
        runner: Arc<dyn ProcessRunner>,
        clock: PipelineClock,
    ) -> Result<Self, PipelineError> {
        let records = state.list_pipeline_records()?;
        let current_index = latest_unfinished_index(&records, |pipeline_id| {
            state
                .pipeline_transfer_note_path(pipeline_id)
                .is_ok_and(|path| path.exists())
        });
        let mut controller = Self {
            repo_root: repo_root.into(),
            output_root: output_root.into(),
            state,
            runner,
            clock,
            records,
            current_index,
            active: None,
            runner_results: BTreeMap::new(),
            real_run_confirmation: None,
            pending_real_run: None,
            last_notice: None,
            last_failure_tail: Vec::new(),
            next_id_counter: 0,
            run_id_counter: 0,
            workbench_executable: std::env::current_exe().ok(),
        };
        controller.hydrate_runner_results()?;
        Ok(controller)
    }

    /// Creates a controller around an explicit Pipeline record. Intended for
    /// tests and for resume operations that already selected a record.
    pub fn with_record(
        repo_root: impl Into<PathBuf>,
        output_root: impl Into<PathBuf>,
        state: WorkbenchStateStore,
        runner: Arc<dyn ProcessRunner>,
        clock: PipelineClock,
        record: PipelineRecord,
    ) -> Self {
        let current_index = Some(0);
        let mut controller = Self {
            repo_root: repo_root.into(),
            output_root: output_root.into(),
            state,
            runner,
            clock,
            records: vec![record],
            current_index,
            active: None,
            runner_results: BTreeMap::new(),
            real_run_confirmation: None,
            pending_real_run: None,
            last_notice: None,
            last_failure_tail: Vec::new(),
            next_id_counter: 0,
            run_id_counter: 0,
            workbench_executable: std::env::current_exe().ok(),
        };
        let _ = controller.hydrate_runner_results();
        controller
    }

    /// Returns the current Pipeline, if a Probe has been selected.
    #[must_use]
    pub fn record(&self) -> Option<&PipelineRecord> {
        self.current_index.and_then(|index| self.records.get(index))
    }

    /// Returns all preserved Pipeline records, including old Probes.
    #[must_use]
    pub fn records(&self) -> &[PipelineRecord] {
        &self.records
    }

    /// Returns the state store used by this controller.
    #[must_use]
    pub const fn state(&self) -> &WorkbenchStateStore {
        &self.state
    }

    /// Reads Workbench settings from the state store without modifying a
    /// malformed file.
    pub fn load_settings(&self) -> Result<SettingsRead, StateStoreError> {
        self.state.load_settings()
    }

    /// Atomically persists validated Workbench settings through the state
    /// store's path policy.
    pub fn save_settings(
        &self,
        settings: &iss_logic::workbench_state::WorkbenchSettings,
    ) -> Result<StateWriteReceipt, StateStoreError> {
        self.state.save_settings(settings)
    }

    /// Replaces the injected Process_Runner. This is refused while a child is
    /// running so a started process always keeps its original supervisor.
    pub fn set_runner(&mut self, runner: Arc<dyn ProcessRunner>) -> Result<(), PipelineError> {
        if self.active.is_some() {
            return Err(PipelineError::AlreadyRunning {
                step: self
                    .active
                    .as_ref()
                    .map_or(PipelineStep::ProbeSelection, |active| active.step),
            });
        }
        self.runner = runner;
        Ok(())
    }

    /// Replaces the injected clock before any child is running.
    pub fn set_clock(&mut self, clock: PipelineClock) -> Result<(), PipelineError> {
        if let Some(active) = &self.active {
            return Err(PipelineError::AlreadyRunning { step: active.step });
        }
        self.clock = clock;
        Ok(())
    }

    /// Sets the executable path used by the `./dev check` self-lock guard.
    /// Intended for tests; production uses [`std::env::current_exe`].
    pub fn set_workbench_executable(&mut self, executable: impl Into<PathBuf>) {
        self.workbench_executable = Some(executable.into());
    }

    /// The executable path used by the self-lock guard.
    #[must_use]
    pub fn workbench_executable(&self) -> Option<&Path> {
        self.workbench_executable.as_deref()
    }

    /// Returns why `./dev check` is disabled, or `None` when it may run.
    ///
    /// A Workbench started from the default `target/` tree cannot be rebuilt
    /// by the check child while it is running, so the step is disabled with
    /// the instruction to restart through `./dev workbench`. A staged build
    /// under `.iss/workbench/build` and any executable outside `target/`
    /// leave the step enabled.
    #[must_use]
    pub fn check_step_unavailable_reason(&self) -> Option<String> {
        let executable = self.workbench_executable.as_deref()?;
        (classify_workbench_executable(&self.repo_root, executable)
            == WorkbenchExecutableLocation::DefaultTarget)
            .then(|| CHECK_SELF_LOCK_MESSAGE.to_owned())
    }

    /// True when the `./dev check` action may run.
    #[must_use]
    pub fn check_step_available(&self) -> bool {
        self.check_step_unavailable_reason().is_none()
    }

    /// The latest user-facing notice, if any.
    #[must_use]
    pub fn notice(&self) -> Option<&str> {
        self.last_notice.as_deref()
    }

    /// The last 40 output lines for the latest failed Attempt.
    #[must_use]
    pub fn failure_tail(&self) -> &[String] {
        &self.last_failure_tail
    }

    /// True while a Check_Child is running.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.active.is_some()
    }

    /// The running step, if any.
    #[must_use]
    pub fn running_step(&self) -> Option<PipelineStep> {
        self.active.as_ref().map(|active| active.step)
    }

    /// True when the running real-run child can still be cancelled.
    #[must_use]
    pub fn cancel_allowed(&self) -> bool {
        let Some(active) = &self.active else {
            return false;
        };
        if active.step != PipelineStep::RealRun {
            return true;
        }
        let stage = lock_unpoison(&active.capture)
            .runner
            .latest_stage
            .clone()
            .unwrap_or_default();
        !CANCEL_WITHHELD_STAGES.contains(&stage.as_str())
    }

    /// Drains streamed lines for the UI. The underlying capture remains
    /// available for durable evidence.
    pub fn drain_output(&mut self) -> Vec<OutputLine> {
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let mut capture = lock_unpoison(&active.capture);
        std::mem::take(&mut capture.pending_ui)
    }

    /// Returns the latest parsed runner result for `step`.
    #[must_use]
    pub fn runner_result_for(&self, step: PipelineStep) -> Option<&RunnerResult> {
        let record = self.record()?;
        record
            .attempts
            .iter()
            .enumerate()
            .rev()
            .find(|(_, attempt)| attempt.step == step)
            .and_then(|(index, _)| self.runner_results.get(&index))
    }

    /// Returns the runner-produced Game_Launch specification for the latest
    /// real run, only when that real-run Attempt passed validation.
    #[must_use]
    pub fn game_launch_spec(&self) -> Option<&GameLaunchSpec> {
        let record = self.record()?;
        let attempt = latest_attempt(record, PipelineStep::RealRun)?;
        if !attempt.outcome.is_passed() {
            return None;
        }
        self.runner_result_for(PipelineStep::RealRun)
            .and_then(|result| result.game_launch.as_ref())
    }

    /// Rebuilds the attach plan for a real run that passed before a restart
    /// but has not yet produced a Run_Record. The application still performs
    /// the metadata identity check and creates the Run_Record.
    #[must_use]
    pub fn pending_real_run_from_record(&self) -> Option<RealRunPass> {
        let record = self.record()?;
        if latest_attempt(record, PipelineStep::RunRecordCreate)
            .is_some_and(|attempt| attempt.outcome.is_passed())
        {
            return None;
        }
        if self
            .state
            .pipeline_transfer_note_path(&record.pipeline_id)
            .is_ok_and(|path| path.exists())
        {
            return None;
        }
        let (attempt_index, attempt) = record
            .attempts
            .iter()
            .enumerate()
            .rev()
            .find(|(_, attempt)| attempt.step == PipelineStep::RealRun)?;
        if !attempt.outcome.is_passed() {
            return None;
        }
        let result = self.runner_results.get(&attempt_index)?.clone();
        if result.dry_run
            || result.probes.len() != 1
            || result.probes[0] != record.probe
            || attempt.exit_code != Some(result.exit_code)
        {
            return None;
        }
        let plan = validate_result(&result, &self.output_root.to_string_lossy()).ok()?;
        Some(RealRunPass {
            plan,
            result,
            attempt_index,
        })
    }

    /// Selects a Probe. A different Probe preserves the old Pipeline and
    /// starts a fresh one.
    pub fn select_probe(&mut self, probe: impl Into<String>) -> Result<(), PipelineError> {
        let at = self.clock.now().text;
        self.select_probe_at(probe, at)
    }

    /// Selects a Probe with an explicit timestamp.
    pub fn select_probe_at(
        &mut self,
        probe: impl Into<String>,
        at: impl Into<String>,
    ) -> Result<(), PipelineError> {
        let probe = probe.into();
        if probe.trim().is_empty() {
            return Err(PipelineError::Attach("the Probe name is empty".to_owned()));
        }
        if let Some(active) = &self.active {
            return Err(PipelineError::AlreadyRunning { step: active.step });
        }
        let at = at.into();
        self.real_run_confirmation = None;
        let current_transferred = self.record().is_some_and(|record| {
            self.state
                .pipeline_transfer_note_path(&record.pipeline_id)
                .is_ok_and(|path| path.exists())
        });
        let changed = current_transferred
            || self
                .record()
                .is_some_and(|record| !record.probe.is_empty() && record.probe != probe);

        if changed {
            let old = self.record().cloned().unwrap_or_default();
            let mut fresh = old.change_probe(probe.clone());
            fresh.pipeline_id = self.next_pipeline_id();
            fresh.outputs_dir = format!("{PIPELINE_OUTPUT_DIRECTORY}/{}", fresh.pipeline_id);
            fresh.created_at.clone_from(&at);
            fresh.updated_at.clone_from(&at);
            self.records.push(fresh);
            self.current_index = Some(self.records.len() - 1);
            self.runner_results.clear();
            self.real_run_confirmation = None;
            self.pending_real_run = None;
        } else if self.current_index.is_none() {
            let id = self.next_pipeline_id();
            let record = PipelineRecord::new(
                id.clone(),
                probe,
                format!("{PIPELINE_OUTPUT_DIRECTORY}/{id}"),
                at.clone(),
            );
            self.records.push(record);
            self.current_index = Some(self.records.len() - 1);
        }

        self.append_instant_attempt(PipelineStep::ProbeSelection, AttemptOutcome::Passed, at)?;
        Ok(())
    }

    /// Records the pre-flight acknowledgment and its passed step Attempt.
    pub fn acknowledge_preflight(&mut self, text: impl Into<String>) -> Result<(), PipelineError> {
        let at = self.clock.now().text;
        self.acknowledge_preflight_at(PreflightAck::confirmed(text, at.clone()), at)
    }

    /// Records a complete pre-flight acknowledgment with an explicit time.
    pub fn acknowledge_preflight_at(
        &mut self,
        acknowledgment: PreflightAck,
        at: impl Into<String>,
    ) -> Result<(), PipelineError> {
        if !acknowledgment.is_complete() {
            return Err(PipelineError::NotEnabled {
                step: PipelineStep::Preflight,
                reason: "all three pre-flight checks must be confirmed".to_owned(),
            });
        }
        self.ensure_enabled(PipelineStep::Preflight)?;
        let at = at.into();
        let record = self.record_mut()?;
        record.acknowledge_preflight(acknowledgment);
        append_attempt(
            record,
            instant_attempt(PipelineStep::Preflight, AttemptOutcome::Passed, &at),
        );
        self.touch_and_save(at)
    }

    /// Starts `./dev check`.
    pub fn run_check(&mut self) -> Result<(), PipelineError> {
        if let Some(reason) = self.check_step_unavailable_reason() {
            return Err(PipelineError::CheckSelfLock { reason });
        }
        self.start_dev_task(PipelineStep::Check, DevTask::Check)
    }

    /// Starts `./dev test-probes`.
    pub fn run_test_probes(&mut self) -> Result<(), PipelineError> {
        self.start_dev_task(PipelineStep::TestProbes, DevTask::TestProbes)
    }

    /// Starts the dry-run `probe-run`, adding `-AllowBuildMismatch` only after
    /// the explicit confirmation.
    pub fn run_dry_run(&mut self) -> Result<(), PipelineError> {
        let record = self.record().ok_or(PipelineError::NoPipeline)?;
        self.ensure_enabled(PipelineStep::DryRun)?;
        if build_mismatch_required(record) && !build_mismatch_confirmed(record) {
            return Err(PipelineError::BuildMismatchConfirmationRequired);
        }
        let probe = record.probe.clone();
        let allow_build_mismatch = record.allow_build_mismatch;
        self.real_run_confirmation = None;
        self.start_dev_task(
            PipelineStep::DryRun,
            DevTask::ProbeRun {
                probe,
                allow_build_mismatch,
                dry_run: true,
            },
        )
    }

    /// Records the explicit Build_Mismatch confirmation using the values from
    /// the latest dry-run result, then completes the conditional step.
    pub fn confirm_build_mismatch(&mut self, text: impl Into<String>) -> Result<(), PipelineError> {
        let result = self
            .runner_result_for(PipelineStep::DryRun)
            .cloned()
            .ok_or(PipelineError::BuildMismatchConfirmationRequired)?;
        let game_build = result.game_build.unwrap_or_default();
        let nmspy = result.nmspy.unwrap_or_default();
        self.confirm_build_mismatch_with(text, game_build, nmspy)
    }

    /// Records a Build_Mismatch confirmation with explicit displayed values.
    pub fn confirm_build_mismatch_with(
        &mut self,
        text: impl Into<String>,
        game_build: impl Into<String>,
        nmspy: impl Into<String>,
    ) -> Result<(), PipelineError> {
        let at = self.clock.now().text;
        self.confirm_build_mismatch_at(text, game_build, nmspy, at)
    }

    /// Records a Build_Mismatch confirmation with explicit values and time.
    pub fn confirm_build_mismatch_at(
        &mut self,
        text: impl Into<String>,
        game_build: impl Into<String>,
        nmspy: impl Into<String>,
        at: impl Into<String>,
    ) -> Result<(), PipelineError> {
        let record = self.record().ok_or(PipelineError::NoPipeline)?;
        if !build_mismatch_required(record) {
            return Err(PipelineError::NotEnabled {
                step: PipelineStep::BuildMismatchConfirm,
                reason: "the latest dry run did not fail with Build_Mismatch".to_owned(),
            });
        }
        if !iss_logic::workbench_pipeline::step_enabled(record, PipelineStep::BuildMismatchConfirm)
        {
            return Err(PipelineError::NotEnabled {
                step: PipelineStep::BuildMismatchConfirm,
                reason: "an earlier required step has not passed".to_owned(),
            });
        }
        let at = at.into();
        let confirmation = Confirmation::new(text, game_build, nmspy, at.clone());
        let record = self.record_mut()?;
        record.confirm_build_mismatch(confirmation);
        append_attempt(
            record,
            instant_attempt(
                PipelineStep::BuildMismatchConfirm,
                AttemptOutcome::Passed,
                &at,
            ),
        );
        self.touch_and_save(at)
    }

    /// Records the explicit real-run confirmation. The real run still has to
    /// be activated separately.
    pub fn confirm_real_run(&mut self) -> Result<(), PipelineError> {
        self.confirm_real_run_with(REAL_RUN_CONFIRMATION_TEXT)
    }

    /// Records a real-run confirmation with explicit text.
    pub fn confirm_real_run_with(&mut self, text: impl Into<String>) -> Result<(), PipelineError> {
        let at = self.clock.now().text;
        self.confirm_real_run_at(text, at)
    }

    /// Records a real-run confirmation with explicit text and time.
    pub fn confirm_real_run_at(
        &mut self,
        text: impl Into<String>,
        at: impl Into<String>,
    ) -> Result<(), PipelineError> {
        let text = text.into();
        if text.trim().is_empty() {
            return Err(PipelineError::RealRunConfirmationRequired);
        }
        self.ensure_enabled(PipelineStep::RealRun)?;
        self.real_run_confirmation = Some(RealRunConfirmation::new(text, at));
        Ok(())
    }

    /// Starts the real `probe-run` using the same Probe and
    /// `-AllowBuildMismatch` value as the latest passed dry run.
    pub fn run_real(&mut self) -> Result<(), PipelineError> {
        if self.real_run_confirmation.is_none() {
            return Err(PipelineError::RealRunConfirmationRequired);
        }
        let record = self.record().ok_or(PipelineError::NoPipeline)?;
        self.ensure_enabled(PipelineStep::RealRun)?;
        let dry = latest_attempt(record, PipelineStep::DryRun)
            .filter(|attempt| attempt.outcome.is_passed())
            .ok_or(PipelineError::NoPassedDryRun)?;
        let allow_build_mismatch = dry_run_allow_build_mismatch(dry)?;
        let probe = dry_run_probe(dry)?;
        if probe != record.probe {
            return Err(PipelineError::RunnerResult(format!(
                "the latest passed dry run used Probe {probe:?}, but the Pipeline uses {:?}",
                record.probe
            )));
        }
        let started = self.start_dev_task(
            PipelineStep::RealRun,
            DevTask::ProbeRun {
                probe,
                allow_build_mismatch,
                dry_run: false,
            },
        );
        if started.is_ok() {
            self.real_run_confirmation = None;
        }
        started
    }

    /// Requests cancellation of the running Check_Child, unless the real
    /// runner has already reached the backup stage.
    pub fn cancel(&mut self) -> Result<(), PipelineError> {
        let active = self.active.as_ref().ok_or(PipelineError::NotRunning)?;
        if !active.handle.is_running() {
            return Err(PipelineError::NotRunning);
        }
        if !self.cancel_allowed() {
            let stage = lock_unpoison(&active.capture)
                .runner
                .latest_stage
                .clone()
                .unwrap_or_else(|| "backup".to_owned());
            return Err(PipelineError::CancelWithheld { stage });
        }
        self.runner.cancel(&active.handle);
        Ok(())
    }

    /// Polls the running Check_Child. A completed real run that validates is
    /// returned as a [`RealRunPass`]; the application still has to check the
    /// session metadata identity and create the Run_Record.
    #[allow(clippy::too_many_lines)]
    pub fn poll(&mut self) -> Result<PipelinePoll, PipelineError> {
        let Some(active) = self.active.take() else {
            return Ok(PipelinePoll {
                completed_step: None,
                real_run: None,
                notice: self.last_notice.clone(),
            });
        };
        let Some(result) = active.handle.result() else {
            self.active = Some(active);
            return Ok(PipelinePoll::default());
        };
        let step = active.step;
        let capture = lock_unpoison(&active.capture).clone();
        let mut attempt = self
            .record()
            .and_then(|record| record.attempts.get(active.attempt_index))
            .cloned()
            .unwrap_or_else(|| {
                Attempt::new(step, AttemptOutcome::Running, result.started_at.clone())
            });

        let mut failure_code = None;
        let mut failure_reason = result.error.clone();
        let mut real_run_pass = None;

        let mut outcome = match step {
            PipelineStep::Check | PipelineStep::TestProbes => {
                if result.outcome == AttemptOutcome::Passed && result.exit_code == Some(0) {
                    AttemptOutcome::Passed
                } else if result.outcome == AttemptOutcome::Passed {
                    AttemptOutcome::Failed
                } else {
                    result.outcome
                }
            }
            PipelineStep::DryRun | PipelineStep::RealRun => {
                if matches!(
                    result.outcome,
                    AttemptOutcome::Cancelled
                        | AttemptOutcome::TimedOut
                        | AttemptOutcome::LaunchError
                ) {
                    result.outcome
                } else {
                    let expected_dry_run = step == PipelineStep::DryRun;
                    let process_passed =
                        result.outcome == AttemptOutcome::Passed && result.exit_code == Some(0);
                    let mut problems = Vec::new();
                    let parsed = capture.runner.result.clone();
                    if let Some(parsed_result) = &parsed {
                        self.runner_results
                            .insert(active.attempt_index, parsed_result.clone());
                        if parsed_result.schema != RUNNER_RESULT_SCHEMA {
                            problems.push(format!(
                            "Runner_Result schema {} is not supported (expected {RUNNER_RESULT_SCHEMA})",
                            parsed_result.schema
                        ));
                        }
                        if parsed_result.success && parsed_result.failure_code.is_some() {
                            problems.push(
                                "Runner_Result reports success with a failure_code".to_owned(),
                            );
                        }
                        if Some(parsed_result.exit_code) != result.exit_code {
                            problems.push(format!(
                                "Runner_Result exit_code {} disagrees with process exit code {:?}",
                                parsed_result.exit_code, result.exit_code
                            ));
                        }
                        if parsed_result.dry_run != expected_dry_run {
                            problems.push(format!(
                                "Runner_Result dry_run={} does not match the {} Attempt",
                                parsed_result.dry_run,
                                if expected_dry_run {
                                    "dry-run"
                                } else {
                                    "real-run"
                                }
                            ));
                        }
                        if parsed_result.probes.len() != 1
                            || parsed_result.probes[0]
                                != self.record().map_or("", |record| record.probe.as_str())
                        {
                            problems.push(format!(
                                "Runner_Result probes {:?} do not match Pipeline Probe {:?}",
                                parsed_result.probes,
                                self.record().map(|record| record.probe.as_str())
                            ));
                        }
                        let expected_allow_build_mismatch = attempt
                            .args
                            .iter()
                            .any(|argument| argument == "-AllowBuildMismatch");
                        if parsed_result.allow_build_mismatch != expected_allow_build_mismatch {
                            problems.push(format!(
                            "Runner_Result allow_build_mismatch={} disagrees with the {} Attempt argument list",
                            parsed_result.allow_build_mismatch,
                            if expected_dry_run { "dry-run" } else { "real-run" }
                        ));
                        }
                        failure_code = parsed_result.failure_code;
                        if let Some(reason) = &parsed_result.failure_reason {
                            failure_reason = Some(reason.clone());
                        }
                    } else {
                        problems.push(
                            "the Runner_Result is missing or malformed in the child output"
                                .to_owned(),
                        );
                    }

                    let outcome = if expected_dry_run {
                        if process_passed
                            && problems.is_empty()
                            && parsed
                                .as_ref()
                                .is_some_and(|value| value.success && value.exit_code == 0)
                        {
                            AttemptOutcome::Passed
                        } else {
                            AttemptOutcome::Failed
                        }
                    } else if process_passed
                        && problems.is_empty()
                        && parsed
                            .as_ref()
                            .is_some_and(|value| value.success && value.exit_code == 0)
                    {
                        match parsed.as_ref() {
                            Some(parsed_result) => {
                                match validate_result(
                                    parsed_result,
                                    &self.output_root.to_string_lossy(),
                                ) {
                                    Ok(plan) => {
                                        let pass = RealRunPass {
                                            plan,
                                            result: parsed_result.clone(),
                                            attempt_index: active.attempt_index,
                                        };
                                        real_run_pass = Some(pass.clone());
                                        self.pending_real_run = Some(pass);
                                        AttemptOutcome::Passed
                                    }
                                    Err(rejection) => {
                                        problems.push(rejection.to_string());
                                        AttemptOutcome::Failed
                                    }
                                }
                            }
                            None => AttemptOutcome::Failed,
                        }
                    } else {
                        AttemptOutcome::Failed
                    };

                    if !problems.is_empty() {
                        failure_reason = Some(problems.join("; "));
                    } else if failure_reason.is_none() {
                        failure_reason = Some(format!(
                            "Runner_Result did not pass for the {} Attempt",
                            step.as_str()
                        ));
                    }
                    outcome
                }
            }
            _ => {
                if result.outcome == AttemptOutcome::Passed {
                    AttemptOutcome::Passed
                } else {
                    result.outcome
                }
            }
        };

        attempt.outcome = outcome;
        attempt.exit_code = result.exit_code;
        attempt.ended_at = Some(result.ended_at.clone());
        attempt.failure_code = failure_code;
        attempt.truncated = result.truncated();
        attempt.stdout_ref = None;
        attempt.stderr_ref = None;
        let output_error = self
            .store_attempt_output(active.attempt_index, step, &result, &mut attempt)
            .err();
        if let Some(error) = &output_error {
            if outcome == AttemptOutcome::Passed {
                outcome = AttemptOutcome::Failed;
                attempt.outcome = outcome;
            }
            failure_reason = Some(format!("Pipeline evidence could not be stored: {error}"));
            if real_run_pass.is_some() {
                real_run_pass = None;
                self.pending_real_run = None;
            }
        }

        let updated_at = self.clock.now().text;
        if let Some(record) = self.record_mut_opt() {
            if let Some(slot) = record.attempts.get_mut(active.attempt_index) {
                *slot = attempt;
            }
            record.updated_at = updated_at;
        }
        self.save_current()?;

        let notice = if let Some(error) = &output_error {
            Some(format!("Pipeline evidence could not be stored: {error}"))
        } else {
            self.notice_for(step, outcome, &result, failure_reason.as_deref())
        };
        self.last_notice.clone_from(&notice);
        if outcome == AttemptOutcome::Passed {
            self.last_failure_tail.clear();
        } else {
            self.last_failure_tail = failure_tail(&capture.lines, &result);
        }

        Ok(PipelinePoll {
            completed_step: Some(step),
            real_run: real_run_pass,
            notice,
        })
    }

    /// Marks the Run_Record creation step after the application has created
    /// the Run_Record and copied the Pipeline record and output.
    pub fn complete_run_record(
        &mut self,
        session_paths: &SessionPaths,
        run_record: &mut RunRecord,
    ) -> Result<PipelineTransfer, PipelineError> {
        let at = self.clock.now().text;
        let record = self.record().ok_or(PipelineError::NoPipeline)?;
        if !iss_logic::workbench_pipeline::step_enabled(record, PipelineStep::RunRecordCreate) {
            return Err(PipelineError::NotEnabled {
                step: PipelineStep::RunRecordCreate,
                reason: "the real probe-run has not passed".to_owned(),
            });
        }

        {
            let record = self.record_mut()?;
            append_attempt(
                record,
                instant_attempt(PipelineStep::RunRecordCreate, AttemptOutcome::Passed, &at),
            );
        }
        self.touch_and_save(at)?;

        let mut summary = self
            .record()
            .map_or_else(PipelineSummary::default, pipeline_summary);
        run_record.pipeline = Some(summary.clone());
        let pipeline_id = self
            .record()
            .map(|record| record.pipeline_id.clone())
            .ok_or(PipelineError::NoPipeline)?;
        match self
            .state
            .copy_pipeline_to_run_record(&pipeline_id, session_paths, run_record)
        {
            Ok(transfer) => {
                summary.record = Some(transfer.record_reference());
                run_record.pipeline = Some(summary);
                self.pending_real_run = None;
                Ok(transfer)
            }
            Err(error) => {
                let reason = error.to_string();
                let _ = self.mark_run_record_failed(reason);
                Err(PipelineError::State(error))
            }
        }
    }

    /// Records a failed Run_Record creation/attach step without creating a
    /// session run.
    pub fn mark_run_record_failed(
        &mut self,
        reason: impl Into<String>,
    ) -> Result<(), PipelineError> {
        let at = self.clock.now().text;
        self.mark_run_record_failed_at(reason, at)
    }

    /// Records a failed Run_Record creation/attach step with an explicit time.
    pub fn mark_run_record_failed_at(
        &mut self,
        reason: impl Into<String>,
        at: impl Into<String>,
    ) -> Result<(), PipelineError> {
        let at = at.into();
        let reason = reason.into();
        let (attempt_index, output_directory) = {
            let record = self.record().ok_or(PipelineError::NoPipeline)?;
            (
                record.attempts.len(),
                self.state.pipeline_outputs_directory_for_record(record)?,
            )
        };
        let error_name = format!("attempt-{attempt_index:04}-run-record-create.error.txt");
        let _ =
            self.state
                .write_pipeline_output_at(&output_directory, &error_name, reason.as_bytes());
        let mut attempt =
            instant_attempt(PipelineStep::RunRecordCreate, AttemptOutcome::Failed, &at);
        attempt.stdout_ref = None;
        attempt.stderr_ref = Some(format!("{RUN_PIPELINE_DIRECTORY}/{error_name}"));
        let record = self.record_mut()?;
        append_attempt(record, attempt);
        record.updated_at = at;
        self.save_current()
    }

    /// Builds the schema-2 Pipeline summary for a Run_Record.
    #[must_use]
    pub fn summary(&self) -> Option<PipelineSummary> {
        self.record().map(pipeline_summary)
    }

    /// Records an external Pipeline step (Game_Launch or attach) as passed.
    ///
    /// The process or application has already completed the action; this
    /// appends an Attempt without starting a child. It never bypasses the
    /// ordered action controls.
    pub fn mark_external_step_passed(
        &mut self,
        step: PipelineStep,
        at: impl Into<String>,
    ) -> Result<(), PipelineError> {
        let at = at.into();
        if latest_attempt(self.record().ok_or(PipelineError::NoPipeline)?, step)
            .is_some_and(|attempt| attempt.outcome.is_passed())
        {
            return Ok(());
        }
        let record = self.record_mut()?;
        append_attempt(record, instant_attempt(step, AttemptOutcome::Passed, &at));
        self.touch_and_save(at)
    }

    /// Allocates a run id from the injected clock, keeping retries within one
    /// controller deterministic and unique.
    pub fn next_run_id(&mut self) -> String {
        let mut generator =
            RunIdGenerator::with_parts(self.clock.clone(), std::process::id(), self.run_id_counter);
        let id = generator.next_id();
        self.run_id_counter = self.run_id_counter.saturating_add(1);
        id
    }

    /// Builds the Game_Launch record from a runner-produced handle. A nonzero
    /// exit code is evidence only and never changes a Pipeline outcome.
    #[must_use]
    pub fn game_launch_record(handle: &GameLaunchHandle) -> GameLaunchRecord {
        let exit = handle.try_wait();
        GameLaunchRecord {
            args: handle.spec().args.clone(),
            path_prefix: handle.path_prefix().to_owned(),
            working_dir: handle.working_dir().to_owned(),
            process_id: handle.process_id(),
            started_at: handle.started_at().to_owned(),
            ended_at: exit.as_ref().map(|exit| exit.ended_at.clone()),
            exit_code: exit.and_then(|exit| exit.exit_code),
            pymhf_logs: Vec::new(),
        }
    }

    /// Refreshes the observed Game_Launch end state without treating a
    /// nonzero exit code as a failed session.
    pub fn refresh_game_launch_exit(record: &mut RunRecord, handle: &GameLaunchHandle) {
        let Some(exit) = handle.try_wait() else {
            return;
        };
        if let Some(launch) = record.game_launch.as_mut() {
            launch.ended_at = Some(exit.ended_at);
            launch.exit_code = exit.exit_code;
        }
    }

    /// Records the pyMHF log files present in the Session_Directory at
    /// Session_End. The files are listed and statted only, never opened for
    /// writing.
    pub fn record_pymhf_logs(
        record: &mut RunRecord,
        session_dir: &Path,
    ) -> Result<(), PipelineError> {
        let Some(launch) = record.game_launch.as_mut() else {
            return Ok(());
        };
        let mut logs = Vec::new();
        let entries = match std::fs::read_dir(session_dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                launch.pymhf_logs.clear();
                return Ok(());
            }
            Err(error) => {
                return Err(PipelineError::Attach(format!(
                    "cannot list pyMHF logs in {}: {error}",
                    session_dir.display()
                )));
            }
        };
        for entry in entries {
            let entry = entry.map_err(|error| {
                PipelineError::Attach(format!(
                    "cannot list pyMHF logs in {}: {error}",
                    session_dir.display()
                ))
            })?;
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("log"))
            {
                continue;
            }
            let metadata = entry.metadata().map_err(|error| {
                PipelineError::Attach(format!(
                    "cannot inspect pyMHF log {}: {error}",
                    path.display()
                ))
            })?;
            if !metadata.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let modified = metadata.modified().map_or_else(
                |_| "unknown".to_owned(),
                |time| {
                    let millis = time.duration_since(UNIX_EPOCH).map_or(0, |duration| {
                        u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
                    });
                    RunTimestamp::from_unix_ms(millis).text
                },
            );
            logs.push(PymhfLogFile {
                name,
                size: metadata.len(),
                modified,
            });
        }
        logs.sort_by(|left, right| left.name.cmp(&right.name));
        launch.pymhf_logs = logs;
        Ok(())
    }

    fn start_dev_task(&mut self, step: PipelineStep, task: DevTask) -> Result<(), PipelineError> {
        if let Some(active) = &self.active {
            return Err(PipelineError::AlreadyRunning { step: active.step });
        }
        self.ensure_enabled(step)?;
        if step == PipelineStep::RealRun {
            self.pending_real_run = None;
        }
        let spec = CheckChildSpec::new(task, &self.repo_root);
        let capture = Arc::new(Mutex::new(LiveCapture::default()));
        let sink_capture = Arc::clone(&capture);
        let sink = output_sink(move |line| {
            let mut capture = lock_unpoison(&sink_capture);
            if let Some(parsed) = parse_runner_line(&line.text()) {
                match parsed {
                    RunnerLine::Result(result) => {
                        capture.runner.latest_stage = Some(result.stage.clone());
                        capture.runner.result = Some(result);
                    }
                    RunnerLine::Event(event) => {
                        capture.runner.latest_stage = Some(event.stage.clone());
                        capture.runner.events.push(event);
                    }
                }
            }
            capture.pending_ui.push(line.clone());
            capture.lines.push(line);
        });

        let handle = self.runner.run_check_child(&spec, sink);
        let started_at = self.clock.now().text;
        let attempt_index = self.record().map_or(0, |record| record.attempts.len());
        let mut attempt = Attempt::new(step, AttemptOutcome::Running, started_at);
        attempt.args = handle.argv().to_vec();
        attempt.cwd = handle.cwd().into();
        attempt.stdout_ref = Some(output_reference(attempt_index, step, OutputStream::Stdout));
        attempt.stderr_ref = Some(output_reference(attempt_index, step, OutputStream::Stderr));
        let updated_at = self.clock.now().text;
        let record = self.record_mut()?;
        append_attempt(record, attempt);
        record.updated_at = updated_at;
        self.save_current()?;

        self.active = Some(ActiveCheck {
            step,
            attempt_index,
            handle,
            capture,
        });
        Ok(())
    }

    fn store_attempt_output(
        &self,
        attempt_index: usize,
        step: PipelineStep,
        result: &CheckChildResult,
        attempt: &mut Attempt,
    ) -> Result<(), PipelineError> {
        let record = self.record().ok_or(PipelineError::NoPipeline)?;
        let output_directory = self.state.pipeline_outputs_directory_for_record(record)?;
        let stdout_name = output_file_name(attempt_index, step, OutputStream::Stdout);
        let stderr_name = output_file_name(attempt_index, step, OutputStream::Stderr);
        let _ = self.state.write_pipeline_output_at(
            &output_directory,
            &stdout_name,
            &result.stdout.bytes,
        )?;
        let _ = self.state.write_pipeline_output_at(
            &output_directory,
            &stderr_name,
            &result.stderr.bytes,
        )?;
        if let Some(note) = truncation_note(OutputStream::Stdout, &result.stdout) {
            let _ = self.state.write_pipeline_output_at(
                &output_directory,
                &format!("{stdout_name}{TRUNCATION_SUFFIX}"),
                note.as_bytes(),
            )?;
        }
        if let Some(note) = truncation_note(OutputStream::Stderr, &result.stderr) {
            let _ = self.state.write_pipeline_output_at(
                &output_directory,
                &format!("{stderr_name}{TRUNCATION_SUFFIX}"),
                note.as_bytes(),
            )?;
        }
        if matches!(step, PipelineStep::DryRun | PipelineStep::RealRun)
            && let Some(runner_result) = self.runner_results.get(&attempt_index)
        {
            let bytes = serde_json::to_vec_pretty(runner_result)
                .map_err(|error| PipelineError::RunnerResult(error.to_string()))?;
            let name = format!(
                "attempt-{attempt_index:04}-{}-{RUNNER_RESULT_SUFFIX}",
                step.as_str()
            );
            let _ = self
                .state
                .write_pipeline_output_at(&output_directory, &name, &bytes)?;
        }
        attempt.stdout_ref = Some(format!("{RUN_PIPELINE_DIRECTORY}/{stdout_name}"));
        attempt.stderr_ref = Some(format!("{RUN_PIPELINE_DIRECTORY}/{stderr_name}"));
        Ok(())
    }

    fn notice_for(
        &self,
        step: PipelineStep,
        outcome: AttemptOutcome,
        result: &CheckChildResult,
        failure_reason: Option<&str>,
    ) -> Option<String> {
        if outcome == AttemptOutcome::Passed {
            return None;
        }
        if step == PipelineStep::TestProbes && result.exit_code == Some(4) {
            return Some(format!(
                "the probe virtual environment is missing; run {PROBE_ENV_USER_STEP} and then retry test-probes"
            ));
        }
        if step == PipelineStep::DryRun
            && result.outcome != AttemptOutcome::Cancelled
            && result.outcome != AttemptOutcome::TimedOut
            && self
                .record()
                .and_then(|record| latest_attempt(record, PipelineStep::DryRun))
                .and_then(|attempt| attempt.failure_code)
                == Some(RunnerFailureCode::BuildMismatch)
        {
            return Some(BUILD_MISMATCH_CONFIRMATION_TEXT.to_owned());
        }
        failure_reason.map(str::to_owned).or_else(|| {
            Some(match result.exit_code {
                Some(code) => format!("{} failed with exit code {code}", step.as_str()),
                None => format!("{} ended with outcome {outcome}", step.as_str()),
            })
        })
    }

    fn ensure_enabled(&self, step: PipelineStep) -> Result<(), PipelineError> {
        let record = self.record().ok_or(PipelineError::NoPipeline)?;
        if iss_logic::workbench_pipeline::step_enabled(record, step) {
            Ok(())
        } else {
            Err(PipelineError::NotEnabled {
                step,
                reason: "an earlier required step has not passed".to_owned(),
            })
        }
    }

    fn record_mut(&mut self) -> Result<&mut PipelineRecord, PipelineError> {
        let index = self.current_index.ok_or(PipelineError::NoPipeline)?;
        self.records.get_mut(index).ok_or(PipelineError::NoPipeline)
    }

    fn record_mut_opt(&mut self) -> Option<&mut PipelineRecord> {
        let index = self.current_index?;
        self.records.get_mut(index)
    }

    fn append_instant_attempt(
        &mut self,
        step: PipelineStep,
        outcome: AttemptOutcome,
        at: String,
    ) -> Result<(), PipelineError> {
        let record = self.record_mut()?;
        append_attempt(record, instant_attempt(step, outcome, &at));
        self.touch_and_save(at)
    }

    fn touch_and_save(&mut self, at: String) -> Result<(), PipelineError> {
        if let Some(record) = self.record_mut_opt() {
            record.updated_at = at;
        }
        self.save_current()
    }

    fn save_current(&mut self) -> Result<(), PipelineError> {
        let Some(record) = self.record().cloned() else {
            return Ok(());
        };
        let _ = self.state.save_pipeline_record(&record)?;
        Ok(())
    }

    fn next_pipeline_id(&mut self) -> String {
        let now = self.clock.now();
        let id = format!(
            "pipeline-{}-{}-{}",
            now.unix_ms,
            std::process::id(),
            self.next_id_counter
        );
        self.next_id_counter = self.next_id_counter.saturating_add(1);
        id
    }

    fn hydrate_runner_results(&mut self) -> Result<(), PipelineError> {
        let Some(record) = self.record() else {
            return Ok(());
        };
        let output_directory = self.state.pipeline_outputs_directory_for_record(record)?;
        let names = self.state.list_pipeline_outputs_at(&output_directory)?;
        for name in names {
            if !name.ends_with(RUNNER_RESULT_SUFFIX) {
                continue;
            }
            let Some(index) = attempt_index_from_output(&name) else {
                continue;
            };
            let Some(bytes) = self
                .state
                .read_pipeline_output_at(&output_directory, &name)?
            else {
                continue;
            };
            if let Ok(result) = serde_json::from_slice::<RunnerResult>(&bytes) {
                self.runner_results.insert(index, result);
            }
        }
        Ok(())
    }
}

fn instant_attempt(step: PipelineStep, outcome: AttemptOutcome, at: &str) -> Attempt {
    let mut attempt = Attempt::new(step, outcome, at);
    attempt.ended_at = Some(at.to_owned());
    attempt
}

fn dry_run_probe(attempt: &Attempt) -> Result<String, PipelineError> {
    if attempt.args.is_empty() {
        return Err(PipelineError::UnknownDryRunFlags);
    }
    let mut arguments = attempt.args.iter();
    while let Some(argument) = arguments.next() {
        if argument == "-Probes" {
            return arguments
                .next()
                .cloned()
                .ok_or(PipelineError::UnknownDryRunFlags);
        }
    }
    Err(PipelineError::UnknownDryRunFlags)
}

fn dry_run_allow_build_mismatch(attempt: &Attempt) -> Result<bool, PipelineError> {
    if attempt.args.is_empty() {
        return Err(PipelineError::UnknownDryRunFlags);
    }
    Ok(attempt
        .args
        .iter()
        .any(|argument| argument == "-AllowBuildMismatch"))
}

fn output_file_name(attempt_index: usize, step: PipelineStep, stream: OutputStream) -> String {
    format!(
        "attempt-{attempt_index:04}-{}.{}.txt",
        step.as_str(),
        stream.as_str()
    )
}

fn output_reference(attempt_index: usize, step: PipelineStep, stream: OutputStream) -> String {
    format!(
        "{RUN_PIPELINE_DIRECTORY}/{}",
        output_file_name(attempt_index, step, stream)
    )
}

fn truncation_note(stream: OutputStream, captured: &CapturedStream) -> Option<String> {
    if !captured.truncated && captured.read_error.is_none() {
        return None;
    }
    let mut note = format!(
        "{} evidence note: retained {} of {} bytes (limit {} bytes).",
        stream.as_str(),
        captured.bytes.len(),
        captured.total_bytes,
        crate::platform::MAX_CAPTURE_BYTES
    );
    if captured.truncated {
        note.push_str(" The stream was truncated at the evidence limit.");
    }
    if let Some(error) = &captured.read_error {
        note.push_str(" Read error: ");
        note.push_str(error);
    }
    note.push('\n');
    Some(note)
}

fn failure_tail(lines: &[OutputLine], result: &CheckChildResult) -> Vec<String> {
    let mut text: Vec<String> = lines.iter().map(OutputLine::text).collect();
    if text.is_empty() {
        text.extend(result.stdout.text().lines().map(str::to_owned));
        text.extend(result.stderr.text().lines().map(str::to_owned));
    }
    let start = text.len().saturating_sub(FAILURE_TAIL_LINES);
    text.split_off(start)
}

fn attempt_index_from_output(name: &str) -> Option<usize> {
    let rest = name.strip_prefix("attempt-")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn latest_unfinished_index(
    records: &[PipelineRecord],
    is_transferred: impl Fn(&str) -> bool,
) -> Option<usize> {
    records
        .iter()
        .enumerate()
        .filter(|(_, record)| {
            record.copied_to.is_none() && !is_transferred(record.pipeline_id.as_str())
        })
        .max_by(|(left_index, left), (right_index, right)| {
            left.updated_at
                .cmp(&right.updated_at)
                .then_with(|| left_index.cmp(right_index))
        })
        .map(|(index, _)| index)
}

/// Builds the compact Pipeline summary stored in a schema-2 Run_Record.
#[must_use]
pub fn pipeline_summary(record: &PipelineRecord) -> PipelineSummary {
    let mut steps = Vec::new();
    for step in PipelineStep::ALL {
        if let Some(attempt) = latest_attempt(record, step) {
            steps.push(PipelineStepSummary {
                step: step.as_str().to_owned(),
                outcome: attempt.outcome.as_str().to_owned(),
            });
        }
    }
    let mut confirmations = Vec::new();
    if let Some(preflight) = &record.preflight {
        confirmations.push(PipelineConfirmation {
            kind: "preflight".to_owned(),
            at: preflight.at.clone(),
            text: preflight.text.clone(),
            game_build: None,
            nmspy: None,
            allow_build_mismatch: false,
        });
    }
    for confirmation in &record.build_mismatch_confirmations {
        confirmations.push(PipelineConfirmation {
            kind: "build-mismatch".to_owned(),
            at: confirmation.at.clone(),
            text: confirmation.text.clone(),
            game_build: Some(confirmation.game_build.clone()),
            nmspy: Some(confirmation.nmspy.clone()),
            allow_build_mismatch: record.allow_build_mismatch,
        });
    }
    PipelineSummary {
        probe: record.probe.clone(),
        steps,
        confirmations,
        record: None,
    }
}

fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_uses_latest_attempt_and_preserves_confirmations() {
        let mut record = PipelineRecord::new(
            "pipeline-1",
            "inventory_layout",
            "pipeline/pipeline-1",
            "2026-12-08T10:00:00Z",
        );
        record.append_attempt(Attempt::new(
            PipelineStep::Check,
            AttemptOutcome::Failed,
            "2026-12-08T10:00:00Z",
        ));
        record.append_attempt(Attempt::passed(PipelineStep::Check));
        record.acknowledge_preflight(PreflightAck::confirmed(
            "preflight confirmed",
            "2026-12-08T10:01:00Z",
        ));
        record.confirm_build_mismatch(Confirmation::new(
            "continue",
            "187408",
            "187080.0",
            "2026-12-08T10:02:00Z",
        ));

        let summary = pipeline_summary(&record);
        assert_eq!(summary.probe, "inventory_layout");
        assert_eq!(
            summary.steps,
            vec![PipelineStepSummary {
                step: "check".to_owned(),
                outcome: "passed".to_owned()
            }]
        );
        assert_eq!(summary.confirmations.len(), 2);
        assert_eq!(summary.confirmations[0].kind, "preflight");
        assert_eq!(summary.confirmations[1].kind, "build-mismatch");
        assert!(summary.confirmations[1].allow_build_mismatch);
    }

    #[test]
    fn output_names_are_stable_and_parse_attempt_indexes() {
        let name = output_file_name(7, PipelineStep::RealRun, OutputStream::Stdout);
        assert_eq!(name, "attempt-0007-real-run.stdout.txt");
        assert_eq!(
            output_reference(7, PipelineStep::RealRun, OutputStream::Stderr),
            "pipeline/attempt-0007-real-run.stderr.txt"
        );
        assert_eq!(attempt_index_from_output(&name), Some(7));
        assert_eq!(attempt_index_from_output("other.txt"), None);
    }

    #[test]
    fn dry_run_flags_come_from_the_recorded_argument_vector() {
        let mut attempt = Attempt::passed(PipelineStep::DryRun);
        assert_eq!(
            dry_run_allow_build_mismatch(&attempt),
            Err(PipelineError::UnknownDryRunFlags)
        );
        attempt.args = vec!["-AllowBuildMismatch".to_owned()];
        assert_eq!(dry_run_allow_build_mismatch(&attempt), Ok(true));
        attempt.args = vec!["-DryRun".to_owned()];
        assert_eq!(dry_run_allow_build_mismatch(&attempt), Ok(false));
    }

    #[test]
    fn only_real_runs_lose_cancel_at_the_backup_stage() {
        assert!(!CANCEL_WITHHELD_STAGES.contains(&"doctor"));
        assert!(CANCEL_WITHHELD_STAGES.contains(&"backup"));
        assert!(CANCEL_WITHHELD_STAGES.contains(&"session-files"));
        assert!(CANCEL_WITHHELD_STAGES.contains(&"ready"));
    }
}
