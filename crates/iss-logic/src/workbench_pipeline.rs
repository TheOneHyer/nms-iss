//! Guided `Pipeline` state for the Probe Workbench.
//!
//! The Pipeline is a pure, ordered state machine. It has no clock, focus,
//! `Session_Log`, process, or filesystem input: callers record explicit user
//! actions and process results, and this module decides which action may be
//! activated next. In particular there is no transition that completes a step
//! because time passed, the window changed focus, or a log record arrived.
//!
//! The normal order is [`PipelineStep::ALL`]. The conditional
//! [`PipelineStep::BuildMismatchConfirm`] step becomes required only when the
//! latest dry-run attempt reported [`RunnerFailureCode::BuildMismatch`]. It is
//! the remediation step for that failed dry run, so it is reachable after that
//! specific failure even though later normal steps remain blocked.

use serde::{Deserialize, Serialize};

pub use crate::companion_run::PipelineRecordReference as CopyRef;
pub use crate::workbench_runner::RunnerFailureCode;

/// The only schema version written for a `Pipeline_Record`.
pub const PIPELINE_RECORD_SCHEMA: u32 = 1;

/// Ordered stages of the guided Probe session preparation.
///
/// Declaration order is the Pipeline order. Do not reorder variants.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum PipelineStep {
    /// Select the one Probe associated with the Pipeline.
    #[default]
    ProbeSelection,
    /// Acknowledge NMS closed, the `Test_Save`, and the slot restriction.
    Preflight,
    /// Run the `check` `Dev_Task`.
    Check,
    /// Run the `test-probes` `Dev_Task`.
    TestProbes,
    /// Run `probe-run` with `-DryRun`.
    DryRun,
    /// Explicitly accept the recorded `Build_Mismatch` state.
    BuildMismatchConfirm,
    /// Run the real `probe-run` that writes the backup and `Session_Directory`.
    RealRun,
    /// Create the `Run_Record` and copy the Pipeline evidence.
    RunRecordCreate,
    /// Start the runner-produced pyMHF `Game_Launch`.
    GameLaunch,
    /// Attach to the new `Session_Log`.
    Attach,
}

impl PipelineStep {
    /// Every Pipeline step in activation order.
    pub const ALL: [Self; 10] = [
        Self::ProbeSelection,
        Self::Preflight,
        Self::Check,
        Self::TestProbes,
        Self::DryRun,
        Self::BuildMismatchConfirm,
        Self::RealRun,
        Self::RunRecordCreate,
        Self::GameLaunch,
        Self::Attach,
    ];

    /// The stable identifier used in records and checklist `pipeline` fields.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProbeSelection => "probe-selection",
            Self::Preflight => "preflight",
            Self::Check => "check",
            Self::TestProbes => "test-probes",
            Self::DryRun => "dry-run",
            Self::BuildMismatchConfirm => "build-mismatch-confirm",
            Self::RealRun => "real-run",
            Self::RunRecordCreate => "run-record-create",
            Self::GameLaunch => "game-launch",
            Self::Attach => "attach",
        }
    }

    /// Parses a stable Pipeline step identifier.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|step| step.as_str() == text)
    }

    /// Zero-based position in Pipeline order.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::ProbeSelection => 0,
            Self::Preflight => 1,
            Self::Check => 2,
            Self::TestProbes => 3,
            Self::DryRun => 4,
            Self::BuildMismatchConfirm => 5,
            Self::RealRun => 6,
            Self::RunRecordCreate => 7,
            Self::GameLaunch => 8,
            Self::Attach => 9,
        }
    }
}

impl std::fmt::Display for PipelineStep {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The outcome of one Pipeline Attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttemptOutcome {
    /// The Attempt has started and has not ended.
    #[default]
    Running,
    /// The Attempt completed successfully.
    Passed,
    /// The Attempt completed with a failure.
    Failed,
    /// The Attempt exceeded its timeout.
    TimedOut,
    /// The user cancelled the Attempt.
    Cancelled,
    /// The `Process_Runner` could not start the Attempt.
    LaunchError,
}

impl AttemptOutcome {
    /// The stable outcome label used in records.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::TimedOut => "timed-out",
            Self::Cancelled => "cancelled",
            Self::LaunchError => "launch-error",
        }
    }

    /// True only for the successful terminal outcome.
    #[must_use]
    pub const fn is_passed(self) -> bool {
        matches!(self, Self::Passed)
    }
}

impl std::fmt::Display for AttemptOutcome {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One execution of a [`PipelineStep`].
///
/// Attempts are appended in order. A later Attempt never edits an earlier one;
/// `latest_attempt` is therefore the last matching entry in
/// [`PipelineRecord::attempts`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    /// The Pipeline step this Attempt executed.
    pub step: PipelineStep,
    /// Exact argument vector passed to the process or action.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Working directory used for the Attempt.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cwd: String,
    /// RFC 3339 start time supplied by the caller.
    pub started_at: String,
    /// RFC 3339 end time, absent while running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    /// Process exit code, absent when no process exited or the step has no
    /// process.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Recorded outcome.
    pub outcome: AttemptOutcome,
    /// Run-directory or state-directory reference for stdout evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout_ref: Option<String>,
    /// Run-directory or state-directory reference for stderr evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr_ref: Option<String>,
    /// True when either stored output stream was truncated.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// Runner failure code, when this Attempt came from a failed
    /// `RunnerResult`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_code: Option<RunnerFailureCode>,
}

impl Default for Attempt {
    fn default() -> Self {
        Self {
            step: PipelineStep::ProbeSelection,
            args: Vec::new(),
            cwd: String::new(),
            started_at: String::new(),
            ended_at: None,
            exit_code: None,
            outcome: AttemptOutcome::Running,
            stdout_ref: None,
            stderr_ref: None,
            truncated: false,
            failure_code: None,
        }
    }
}

impl Attempt {
    /// Creates an Attempt with the required identity and current outcome.
    #[must_use]
    pub fn new(step: PipelineStep, outcome: AttemptOutcome, started_at: impl Into<String>) -> Self {
        Self {
            step,
            started_at: started_at.into(),
            outcome,
            ..Self::default()
        }
    }

    /// Creates a passed Attempt for a user or process step.
    #[must_use]
    pub fn passed(step: PipelineStep) -> Self {
        Self::new(step, AttemptOutcome::Passed, "")
    }

    /// Creates a failed Attempt carrying a runner failure code.
    #[must_use]
    pub fn failed(step: PipelineStep, failure_code: RunnerFailureCode) -> Self {
        Self {
            step,
            outcome: AttemptOutcome::Failed,
            failure_code: Some(failure_code),
            ..Self::default()
        }
    }

    /// Adds the runner failure code to an Attempt.
    #[must_use]
    pub fn with_failure_code(mut self, failure_code: RunnerFailureCode) -> Self {
        self.failure_code = Some(failure_code);
        self
    }
}

impl From<&Attempt> for Attempt {
    fn from(attempt: &Attempt) -> Self {
        attempt.clone()
    }
}

/// The user's pre-flight acknowledgment.
///
/// The three booleans record the explicit checks from Requirement 4.8. The
/// exact displayed confirmation and its time are retained as evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct PreflightAck {
    /// NMS is closed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nms_closed: bool,
    /// The dedicated `Test_Save` from `docs/testing/test-save.md` is identified.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test_save_identified: bool,
    /// Only the recorded `Test_Save` slot will be loaded.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_test_slot: bool,
    /// Exact confirmation text shown to the user.
    pub text: String,
    /// RFC 3339 time at which the user confirmed.
    pub at: String,
}

impl PreflightAck {
    /// Creates an acknowledgment in which all three pre-flight checks are
    /// confirmed.
    #[must_use]
    pub fn confirmed(text: impl Into<String>, at: impl Into<String>) -> Self {
        Self {
            nms_closed: true,
            test_save_identified: true,
            only_test_slot: true,
            text: text.into(),
            at: at.into(),
        }
    }

    /// True only when every required pre-flight check was confirmed.
    #[must_use]
    pub const fn is_complete(&self) -> bool {
        self.nms_closed && self.test_save_identified && self.only_test_slot
    }
}

/// One explicit `Build_Mismatch` confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Confirmation {
    /// Exact warning and confirmation text shown to the user.
    pub text: String,
    /// `Game_Build` displayed in the warning.
    pub game_build: String,
    /// nmspy version displayed in the warning.
    pub nmspy: String,
    /// RFC 3339 time at which the user confirmed.
    pub at: String,
}

impl Confirmation {
    /// Creates a `Build_Mismatch` confirmation.
    #[must_use]
    pub fn new(
        text: impl Into<String>,
        game_build: impl Into<String>,
        nmspy: impl Into<String>,
        at: impl Into<String>,
    ) -> Self {
        Self {
            text: text.into(),
            game_build: game_build.into(),
            nmspy: nmspy.into(),
            at: at.into(),
        }
    }
}

/// Durable state of one guided Pipeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PipelineRecord {
    /// Pipeline record schema version.
    pub schema: u32,
    /// Stable id for this Pipeline.
    pub pipeline_id: String,
    /// The one Probe associated with this Pipeline.
    pub probe: String,
    /// Whether the user authorized `-AllowBuildMismatch`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_build_mismatch: bool,
    /// Recorded pre-flight acknowledgment, when the user supplied it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preflight: Option<PreflightAck>,
    /// Append-only `Build_Mismatch` confirmations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub build_mismatch_confirmations: Vec<Confirmation>,
    /// Append-only Attempt history.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attempts: Vec<Attempt>,
    /// RFC 3339 creation time supplied by the caller.
    pub created_at: String,
    /// RFC 3339 last-update time supplied by the caller.
    pub updated_at: String,
    /// Directory holding this Pipeline's Attempt output.
    pub outputs_dir: String,
    /// Copy location and SHA-256 after transfer to a `Run_Directory`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied_to: Option<CopyRef>,
}

impl Default for PipelineRecord {
    fn default() -> Self {
        Self {
            schema: PIPELINE_RECORD_SCHEMA,
            pipeline_id: String::new(),
            probe: String::new(),
            allow_build_mismatch: false,
            preflight: None,
            build_mismatch_confirmations: Vec::new(),
            attempts: Vec::new(),
            created_at: String::new(),
            updated_at: String::new(),
            outputs_dir: String::new(),
            copied_to: None,
        }
    }
}

impl PipelineRecord {
    /// Creates an empty Pipeline for one Probe. The caller supplies the id,
    /// output directory, and time so the state machine stays pure.
    #[must_use]
    pub fn new(
        pipeline_id: impl Into<String>,
        probe: impl Into<String>,
        outputs_dir: impl Into<String>,
        at: impl Into<String>,
    ) -> Self {
        let at = at.into();
        Self {
            schema: PIPELINE_RECORD_SCHEMA,
            pipeline_id: pipeline_id.into(),
            probe: probe.into(),
            outputs_dir: outputs_dir.into(),
            created_at: at.clone(),
            updated_at: at,
            ..Self::default()
        }
    }

    /// The required steps at the current state.
    #[must_use]
    pub fn required_steps(&self) -> Vec<PipelineStep> {
        required_steps(self)
    }

    /// True when this step's action control is enabled at the current state.
    #[must_use]
    pub fn step_enabled(&self, step: PipelineStep) -> bool {
        step_enabled(self, step)
    }

    /// The first step that can be acted on now, if any.
    #[must_use]
    pub fn next_actionable(&self) -> Option<PipelineStep> {
        next_actionable(self)
    }

    /// Appends an Attempt without modifying any earlier Attempt.
    pub fn append_attempt(&mut self, attempt: impl Into<Attempt>) {
        append_attempt(self, attempt);
    }

    /// Returns the latest Attempt for `step`, if one exists.
    #[must_use]
    pub fn latest_attempt(&self, step: PipelineStep) -> Option<&Attempt> {
        latest_attempt(self, step)
    }

    /// Records the pre-flight acknowledgment.
    pub fn acknowledge_preflight(&mut self, acknowledgment: PreflightAck) {
        self.preflight = Some(acknowledgment);
    }

    /// Records a `Build_Mismatch` confirmation and authorizes the matching
    /// `-AllowBuildMismatch` dry run.
    pub fn confirm_build_mismatch(&mut self, confirmation: Confirmation) {
        self.build_mismatch_confirmations.push(confirmation);
        self.allow_build_mismatch = true;
    }

    /// Starts an independent Pipeline for a different Probe.
    ///
    /// `self` is left unchanged. The returned record has fresh runtime state;
    /// the caller may replace the deterministic successor id, output
    /// directory, and timestamps before persisting it.
    #[must_use]
    pub fn change_probe(&self, new_probe: impl Into<String>) -> Self {
        change_probe(self, new_probe)
    }
}

/// Returns the latest Attempt for `step` by append order.
#[must_use]
pub fn latest_attempt(record: &PipelineRecord, step: PipelineStep) -> Option<&Attempt> {
    record
        .attempts
        .iter()
        .rev()
        .find(|attempt| attempt.step == step)
}

/// True when the latest dry-run Attempt failed with the `Build_Mismatch` code.
#[must_use]
pub fn build_mismatch_required(record: &PipelineRecord) -> bool {
    latest_attempt(record, PipelineStep::DryRun).is_some_and(|attempt| {
        !attempt.outcome.is_passed()
            && attempt.failure_code == Some(RunnerFailureCode::BuildMismatch)
    })
}

/// True when a `Build_Mismatch` confirmation has been recorded.
#[must_use]
pub fn build_mismatch_confirmed(record: &PipelineRecord) -> bool {
    !record.build_mismatch_confirmations.is_empty()
}

/// Returns the steps that must pass before later steps are enabled.
///
/// [`PipelineStep::BuildMismatchConfirm`] appears only while the latest dry
/// run requires it. Its position is between [`PipelineStep::DryRun`] and
/// [`PipelineStep::RealRun`].
#[must_use]
pub fn required_steps(record: &PipelineRecord) -> Vec<PipelineStep> {
    let mismatch = build_mismatch_required(record);
    PipelineStep::ALL
        .into_iter()
        .filter(|step| *step != PipelineStep::BuildMismatchConfirm || mismatch)
        .collect()
}

/// True when every required step before `step` has a latest passed Attempt.
fn earlier_required_passed(record: &PipelineRecord, step: PipelineStep) -> bool {
    required_steps(record)
        .into_iter()
        .take_while(|required| *required < step)
        .all(|required| {
            latest_attempt(record, required).is_some_and(|attempt| attempt.outcome.is_passed())
        })
}

/// True when every required step before the `Build_Mismatch` confirmation has
/// passed, treating the current build-mismatch dry run as the gate being
/// remediated.
fn build_mismatch_predecessors_passed(record: &PipelineRecord) -> bool {
    required_steps(record)
        .into_iter()
        .take_while(|required| *required < PipelineStep::DryRun)
        .all(|required| {
            latest_attempt(record, required).is_some_and(|attempt| attempt.outcome.is_passed())
        })
}

/// Returns true exactly when `step` may be activated at the current state.
///
/// For ordinary steps, every earlier required step's latest Attempt must be
/// passed. For [`PipelineStep::RealRun`] and later steps, a required
/// `Build_Mismatch` must also carry an explicit confirmation.
///
/// [`PipelineStep::BuildMismatchConfirm`] is the exception that makes the
/// Pipeline recoverable: after a dry run fails specifically with
/// `Build_Mismatch`, it is enabled when all earlier gates passed and no
/// confirmation exists yet. It does not require the failed dry run to be
/// passed, because that would make the confirmation unreachable.
#[must_use]
pub fn step_enabled(record: &PipelineRecord, step: PipelineStep) -> bool {
    if step == PipelineStep::BuildMismatchConfirm {
        return build_mismatch_required(record)
            && !build_mismatch_confirmed(record)
            && build_mismatch_predecessors_passed(record);
    }

    if !earlier_required_passed(record, step) {
        return false;
    }

    if step > PipelineStep::BuildMismatchConfirm
        && build_mismatch_required(record)
        && !build_mismatch_confirmed(record)
    {
        return false;
    }

    true
}

/// Returns the first step the user can act on now.
///
/// Already-passed steps are skipped. A failed step remains the next action so
/// the user can retry it. When the latest dry run failed with `Build_Mismatch`,
/// the required confirmation takes precedence over retrying that dry run.
#[must_use]
pub fn next_actionable(record: &PipelineRecord) -> Option<PipelineStep> {
    if step_enabled(record, PipelineStep::BuildMismatchConfirm) {
        return Some(PipelineStep::BuildMismatchConfirm);
    }

    PipelineStep::ALL.into_iter().find(|step| {
        if !step_enabled(record, *step) {
            return false;
        }
        !latest_attempt(record, *step).is_some_and(|attempt| attempt.outcome.is_passed())
    })
}

/// Appends an Attempt, preserving every earlier Attempt exactly.
pub fn append_attempt(record: &mut PipelineRecord, attempt: impl Into<Attempt>) {
    record.attempts.push(attempt.into());
}

/// Keeps `record` unchanged and returns an independent Pipeline for
/// `new_probe`.
///
/// The new record has no Attempts, pre-flight acknowledgment, confirmations,
/// or copy reference, and starts with `Build_Mismatch` authorization cleared.
/// Its id is a deterministic successor of the old id and its timestamps start
/// from the old record's `updated_at`; the caller can replace those values
/// before saving. No elapsed-time, focus, or log input participates.
#[must_use]
pub fn change_probe(record: &PipelineRecord, new_probe: impl Into<String>) -> PipelineRecord {
    let pipeline_id = if record.pipeline_id.is_empty() {
        "pipeline-2".to_owned()
    } else {
        format!("{}-2", record.pipeline_id)
    };
    let at = record.updated_at.clone();

    PipelineRecord {
        schema: PIPELINE_RECORD_SCHEMA,
        pipeline_id,
        probe: new_probe.into(),
        allow_build_mismatch: false,
        preflight: None,
        build_mismatch_confirmations: Vec::new(),
        attempts: Vec::new(),
        created_at: at.clone(),
        updated_at: at,
        outputs_dir: record.outputs_dir.clone(),
        copied_to: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "2026-12-08T10:00:00Z";

    fn record() -> PipelineRecord {
        PipelineRecord::new("pipeline-1", "inventory_layout", "pipeline/out", AT)
    }

    fn pass(record: &mut PipelineRecord, step: PipelineStep) {
        record.append_attempt(Attempt::passed(step));
    }

    fn pass_normal_predecessors_through_test_probes(record: &mut PipelineRecord) {
        pass(record, PipelineStep::ProbeSelection);
        pass(record, PipelineStep::Preflight);
        pass(record, PipelineStep::Check);
        pass(record, PipelineStep::TestProbes);
    }

    fn build_mismatch_dry_run(record: &mut PipelineRecord) {
        pass_normal_predecessors_through_test_probes(record);
        record.append_attempt(Attempt::failed(
            PipelineStep::DryRun,
            RunnerFailureCode::BuildMismatch,
        ));
    }

    fn confirm_mismatch(record: &mut PipelineRecord) {
        record.confirm_build_mismatch(Confirmation::new(
            "Continue with a build-mismatch session.",
            "187408",
            "187080.0",
            AT,
        ));
    }

    #[test]
    fn pipeline_step_order_and_labels_match_the_design() {
        let expected = [
            (PipelineStep::ProbeSelection, "probe-selection"),
            (PipelineStep::Preflight, "preflight"),
            (PipelineStep::Check, "check"),
            (PipelineStep::TestProbes, "test-probes"),
            (PipelineStep::DryRun, "dry-run"),
            (PipelineStep::BuildMismatchConfirm, "build-mismatch-confirm"),
            (PipelineStep::RealRun, "real-run"),
            (PipelineStep::RunRecordCreate, "run-record-create"),
            (PipelineStep::GameLaunch, "game-launch"),
            (PipelineStep::Attach, "attach"),
        ];

        assert_eq!(PipelineStep::ALL.as_slice(), expected.map(|(step, _)| step));
        for (index, (step, label)) in expected.into_iter().enumerate() {
            assert_eq!(step.index(), index);
            assert_eq!(step.as_str(), label);
            assert_eq!(PipelineStep::parse(label), Some(step));
        }
        assert_eq!(PipelineStep::parse("unknown"), None);
    }

    #[test]
    fn enablement_table_requires_each_previous_required_step() {
        let mut record = record();

        assert!(step_enabled(&record, PipelineStep::ProbeSelection));
        assert!(!step_enabled(&record, PipelineStep::Preflight));
        assert_eq!(next_actionable(&record), Some(PipelineStep::ProbeSelection));

        let normal_steps = [
            PipelineStep::ProbeSelection,
            PipelineStep::Preflight,
            PipelineStep::Check,
            PipelineStep::TestProbes,
            PipelineStep::DryRun,
            PipelineStep::RealRun,
            PipelineStep::RunRecordCreate,
            PipelineStep::GameLaunch,
            PipelineStep::Attach,
        ];

        for (index, step) in normal_steps.into_iter().enumerate() {
            assert!(
                step_enabled(&record, step),
                "{step} should be enabled after {index} passes"
            );
            pass(&mut record, step);
            if let Some(next) = normal_steps.get(index + 1) {
                assert!(
                    step_enabled(&record, *next),
                    "{next} should enable after {step} passes"
                );
            }
        }

        assert_eq!(next_actionable(&record), None);
    }

    #[test]
    fn latest_attempt_controls_enablement_not_an_earlier_pass() {
        let mut record = record();
        pass_normal_predecessors_through_test_probes(&mut record);
        pass(&mut record, PipelineStep::DryRun);

        assert!(step_enabled(&record, PipelineStep::RealRun));

        record.append_attempt(Attempt::new(
            PipelineStep::Check,
            AttemptOutcome::Running,
            AT,
        ));

        assert!(!step_enabled(&record, PipelineStep::RealRun));
        assert!(!step_enabled(&record, PipelineStep::GameLaunch));
        assert_eq!(next_actionable(&record), Some(PipelineStep::Check));
    }

    #[test]
    fn failed_step_stays_actionable_and_blocks_later_steps() {
        let mut record = record();
        pass(&mut record, PipelineStep::ProbeSelection);
        pass(&mut record, PipelineStep::Preflight);
        record.append_attempt(Attempt::new(
            PipelineStep::Check,
            AttemptOutcome::Failed,
            AT,
        ));

        assert!(step_enabled(&record, PipelineStep::Check));
        assert!(!step_enabled(&record, PipelineStep::TestProbes));
        assert_eq!(next_actionable(&record), Some(PipelineStep::Check));
    }

    #[test]
    fn append_attempt_preserves_complete_history() {
        let mut record = record();
        let first = Attempt::new(PipelineStep::ProbeSelection, AttemptOutcome::Failed, AT);
        let second = Attempt::passed(PipelineStep::ProbeSelection);

        record.append_attempt(first.clone());
        record.append_attempt(&second);

        assert_eq!(record.attempts, vec![first, second]);
        assert_eq!(
            latest_attempt(&record, PipelineStep::ProbeSelection).map(|attempt| attempt.outcome),
            Some(AttemptOutcome::Passed)
        );
    }

    #[test]
    fn build_mismatch_step_is_conditional_and_reachable_after_its_failure() {
        let mut normal = record();
        pass_normal_predecessors_through_test_probes(&mut normal);
        pass(&mut normal, PipelineStep::DryRun);

        assert!(!build_mismatch_required(&normal));
        assert!(
            !normal
                .required_steps()
                .contains(&PipelineStep::BuildMismatchConfirm)
        );
        assert!(!step_enabled(&normal, PipelineStep::BuildMismatchConfirm));

        let mut failed = record();
        build_mismatch_dry_run(&mut failed);

        assert!(build_mismatch_required(&failed));
        assert!(
            failed
                .required_steps()
                .contains(&PipelineStep::BuildMismatchConfirm)
        );
        assert!(step_enabled(&failed, PipelineStep::BuildMismatchConfirm));
        assert_eq!(
            next_actionable(&failed),
            Some(PipelineStep::BuildMismatchConfirm)
        );
        assert!(!step_enabled(&failed, PipelineStep::RealRun));
        assert!(!step_enabled(&failed, PipelineStep::Attach));
    }

    #[test]
    fn build_mismatch_confirmation_is_required_before_later_steps() {
        let mut record = record();
        build_mismatch_dry_run(&mut record);
        confirm_mismatch(&mut record);

        assert!(build_mismatch_confirmed(&record));
        assert!(!step_enabled(&record, PipelineStep::BuildMismatchConfirm));
        assert!(!step_enabled(&record, PipelineStep::RealRun));

        // The confirmed action produces the step's passed Attempt.
        pass(&mut record, PipelineStep::BuildMismatchConfirm);
        assert!(!step_enabled(&record, PipelineStep::RealRun));

        // The user reruns the dry run with -AllowBuildMismatch; once it passes,
        // the conditional confirmation step is no longer required.
        record.append_attempt(Attempt::passed(PipelineStep::DryRun));
        assert!(!build_mismatch_required(&record));
        assert!(step_enabled(&record, PipelineStep::RealRun));
    }

    #[test]
    fn build_mismatch_confirmation_without_passed_step_does_not_unlock_real_run() {
        let mut record = record();
        build_mismatch_dry_run(&mut record);
        confirm_mismatch(&mut record);

        // Only the confirmation was recorded; the conditional step has no
        // latest passed Attempt, so RealRun remains disabled.
        assert!(!step_enabled(&record, PipelineStep::RealRun));
    }

    #[test]
    fn change_probe_leaves_old_record_untouched_and_starts_fresh() {
        let mut old = record();
        old.acknowledge_preflight(PreflightAck::confirmed("confirmed", AT));
        confirm_mismatch(&mut old);
        pass(&mut old, PipelineStep::ProbeSelection);
        let original = old.clone();

        let next = change_probe(&old, "reach_watch");

        assert_eq!(old, original);
        assert_ne!(next.pipeline_id, old.pipeline_id);
        assert_eq!(next.probe, "reach_watch");
        assert_eq!(next.schema, PIPELINE_RECORD_SCHEMA);
        assert!(!next.allow_build_mismatch);
        assert_eq!(next.preflight, None);
        assert_eq!(next.build_mismatch_confirmations, Vec::new());
        assert_eq!(next.attempts, Vec::new());
        assert_eq!(next.copied_to, None);
    }

    #[test]
    fn preflight_ack_requires_all_three_confirmations() {
        let incomplete = PreflightAck {
            nms_closed: true,
            test_save_identified: true,
            only_test_slot: false,
            text: "partial".to_owned(),
            at: AT.to_owned(),
        };
        assert!(!incomplete.is_complete());

        let complete = PreflightAck::confirmed("all confirmed", AT);
        assert!(complete.is_complete());
    }
}
