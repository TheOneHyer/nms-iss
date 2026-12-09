//! Integration tests for guided Pipeline orchestration.
//!
//! Every fixture lives under a fresh `tempfile::TempDir` and every child is an
//! injected [`TestProcessRunner`] result. No test starts a real `probe-run`,
//! PowerShell, NMS, pyMHF, or Steam, and none reads or writes the real Probe
//! output, Workbench state, game, saves, or backups.
//!
//! They cover stop-at-first-failure ordering, append-only Attempts, the
//! `Build_Mismatch` gate, attach-and-create on a passed real run, the
//! byte-identical Pipeline record copy with its SHA-256, malformed-result
//! attach refusal, and the `target/` self-lock guard with a stubbed staged
//! build.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use iss_companion::pipeline::{
    BUILD_MISMATCH_CONFIRMATION_TEXT, CHECK_SELF_LOCK_MESSAGE, PipelineClock, PipelineController,
    PipelineError,
};
use iss_companion::platform::{OutputStream, TestCheck, TestProcessRunner};
use iss_companion::safety::{SafetyRoots, SessionPaths};
use iss_companion::state_store::{
    PIPELINE_OUTPUT_DIRECTORY, PipelineTransferNote, RUN_PIPELINE_RECORD_FILE,
    TRANSFER_NOTE_SCHEMA, WorkbenchStateStore,
};
use iss_companion::{RunTimestamp, classify_workbench_executable};
use iss_logic::companion_checklist::{DefinitionId, sha256_hex};
use iss_logic::companion_run::{PipelineRecordReference, RunRecord};
use iss_logic::workbench_pipeline::{AttemptOutcome, PipelineStep, latest_attempt};
use iss_logic::workbench_runner::{
    DevTask, GameLaunchSpec, RUNNER_JSON_PREFIX, RUNNER_RESULT_SCHEMA, RunnerFailureCode,
    RunnerResult,
};

const PROBE: &str = "inventory_layout";
const SESSION_ID: &str = "20261206T150000Z-3fa2";
const RUN_ID: &str = "20261206T151000.123Z-1234-0";
const CREATED_AT: &str = "2026-12-06T15:10:00.123Z";
const FIXED_CLOCK_MS: u64 = 1_700_000_000_000;

struct Fixture {
    _temp: tempfile::TempDir,
    repo: PathBuf,
    output: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("temp Pipeline fixture");
        let repo = temp.path().join("repo");
        let output = temp.path().join("output");
        let session = output.join(SESSION_ID);
        fs::create_dir_all(&repo).expect("repository root");
        fs::create_dir_all(&session).expect("session directory");
        fs::write(
            session.join("session.json"),
            format!("{{\"schema\":1,\"session_id\":\"{SESSION_ID}\",\"probes\":[\"{PROBE}\"]}}"),
        )
        .expect("session metadata");
        fs::write(session.join("session.jsonl"), b"").expect("session log");
        Self {
            _temp: temp,
            repo,
            output,
        }
    }

    fn controller(&self, runner: Arc<TestProcessRunner>) -> PipelineController {
        let state = WorkbenchStateStore::open(&self.repo, &[]).expect("state store");
        PipelineController::new(
            &self.repo,
            &self.output,
            state,
            runner,
            PipelineClock::new(|| RunTimestamp::from_unix_ms(FIXED_CLOCK_MS)),
        )
        .expect("Pipeline controller")
    }

    fn session_paths(&self) -> SessionPaths {
        SessionPaths::new(
            &self.output,
            SESSION_ID,
            &SafetyRoots::from_roots(&[], None),
        )
        .expect("session paths")
    }

    fn write_stub(&self, relative: &str) -> PathBuf {
        let path = self.repo.join(relative);
        fs::create_dir_all(path.parent().expect("stub parent")).expect("stub directory");
        fs::write(&path, b"stub Workbench executable").expect("stub executable");
        path
    }
}

fn result_line(result: &RunnerResult) -> String {
    format!(
        "{RUNNER_JSON_PREFIX}{}",
        serde_json::to_string(result).expect("runner result serializes")
    )
}

fn dry_run_result(allow_build_mismatch: bool) -> RunnerResult {
    RunnerResult {
        schema: RUNNER_RESULT_SCHEMA,
        stage: "ready".to_owned(),
        success: true,
        exit_code: 0,
        dry_run: true,
        failure_code: None,
        failure_reason: None,
        game_build: Some("187408".to_owned()),
        nmspy: Some("187080.0".to_owned()),
        build_mismatch: false,
        allow_build_mismatch,
        probes: vec![PROBE.to_owned()],
        session_id: None,
        session_dir: None,
        backup_dir: None,
        mods_dir: None,
        game_launch: None,
    }
}

fn build_mismatch_result() -> RunnerResult {
    RunnerResult {
        stage: "build-mismatch".to_owned(),
        success: false,
        exit_code: 2,
        dry_run: true,
        failure_code: Some(RunnerFailureCode::BuildMismatch),
        failure_reason: Some("Game_Build and nmspy differ".to_owned()),
        build_mismatch: true,
        ..dry_run_result(false)
    }
}

fn real_run_result(fixture: &Fixture, allow_build_mismatch: bool) -> RunnerResult {
    let session_dir = fixture.output.join(SESSION_ID);
    let mods_dir = session_dir.join("mods");
    let pymhf_exe = fixture
        .repo
        .join("probes")
        .join(".venv")
        .join("Scripts")
        .join("pymhf.exe");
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
        build_mismatch: allow_build_mismatch,
        allow_build_mismatch,
        probes: vec![PROBE.to_owned()],
        session_id: Some(SESSION_ID.to_owned()),
        session_dir: Some(session_dir.to_string_lossy().into_owned()),
        backup_dir: Some(
            fixture
                .repo
                .join("verified-backup")
                .to_string_lossy()
                .into_owned(),
        ),
        mods_dir: Some(mods_dir.to_string_lossy().into_owned()),
        game_launch: Some(GameLaunchSpec {
            available: true,
            pymhf_exe: pymhf_exe.to_string_lossy().into_owned(),
            args: vec!["run".to_owned(), mods_dir.to_string_lossy().into_owned()],
            path_prefix: pymhf_exe
                .parent()
                .expect("pymhf parent")
                .to_string_lossy()
                .into_owned(),
            user_step: "manual pyMHF fallback".to_owned(),
            reason: None,
        }),
    }
}

fn sample_run_record() -> RunRecord {
    RunRecord::new(
        RUN_ID,
        SESSION_ID,
        DefinitionId {
            name: PROBE.to_owned(),
            version: 2,
            schema: 2,
            sha256: "a".repeat(64),
        },
        PROBE,
        "test",
        CREATED_AT,
    )
}

fn select_and_pass_preflight(controller: &mut PipelineController) {
    controller.select_probe(PROBE).expect("select Probe");
    controller
        .acknowledge_preflight("NMS closed; dedicated Test_Save identified; only its slot loads.")
        .expect("pre-flight acknowledgment");
}

fn pass_check_and_test_probes(controller: &mut PipelineController, runner: &TestProcessRunner) {
    runner.queue_check(TestCheck::passed());
    controller.run_check().expect("start check");
    assert_eq!(
        controller.poll().expect("poll check").completed_step,
        Some(PipelineStep::Check)
    );

    runner.queue_check(TestCheck::passed());
    controller.run_test_probes().expect("start test-probes");
    assert_eq!(
        controller.poll().expect("poll test-probes").completed_step,
        Some(PipelineStep::TestProbes)
    );
}

fn pass_dry_run(controller: &mut PipelineController, runner: &TestProcessRunner, allow: bool) {
    runner.queue_check(
        TestCheck::passed().with_line(OutputStream::Stdout, &result_line(&dry_run_result(allow))),
    );
    controller.run_dry_run().expect("start dry run");
    let poll = controller.poll().expect("poll dry run");
    assert_eq!(poll.completed_step, Some(PipelineStep::DryRun));
    let attempt = latest_attempt(controller.record().expect("record"), PipelineStep::DryRun)
        .expect("dry-run attempt");
    assert_eq!(attempt.outcome, AttemptOutcome::Passed);
}

#[test]
fn failure_stops_later_actions_and_retries_append_attempts() {
    let fixture = Fixture::new();
    let runner = Arc::new(TestProcessRunner::new());
    let mut controller = fixture.controller(runner.clone());
    select_and_pass_preflight(&mut controller);

    runner.queue_check(TestCheck::failed(9).with_line(OutputStream::Stderr, "check exploded"));
    controller.run_check().expect("start failing check");
    let poll = controller.poll().expect("poll failing check");
    assert_eq!(poll.completed_step, Some(PipelineStep::Check));
    assert!(poll.notice.is_some());
    assert_eq!(controller.failure_tail(), &["check exploded".to_owned()]);
    assert_eq!(runner.check_requests().len(), 1);

    let error = controller
        .run_test_probes()
        .expect_err("test-probes is blocked by the failed check");
    assert!(matches!(
        error,
        PipelineError::NotEnabled {
            step: PipelineStep::TestProbes,
            ..
        }
    ));
    let error = controller
        .run_dry_run()
        .expect_err("dry run is blocked by the failed check");
    assert!(matches!(
        error,
        PipelineError::NotEnabled {
            step: PipelineStep::DryRun,
            ..
        }
    ));
    assert_eq!(
        runner.check_requests().len(),
        1,
        "no later action may start after a failure"
    );

    let before = controller.record().expect("record").clone();
    let failed_attempt = before
        .attempts
        .iter()
        .find(|attempt| attempt.step == PipelineStep::Check)
        .cloned()
        .expect("failed check attempt");
    assert_eq!(failed_attempt.outcome, AttemptOutcome::Failed);
    assert_eq!(failed_attempt.exit_code, Some(9));

    runner.queue_check(TestCheck::passed());
    controller.run_check().expect("retry check");
    let _ = controller.poll().expect("poll retry");

    let after = controller.record().expect("record");
    assert_eq!(after.attempts.len(), before.attempts.len() + 1);
    assert_eq!(
        after
            .attempts
            .iter()
            .find(|attempt| attempt.step == PipelineStep::Check)
            .expect("original check attempt"),
        &failed_attempt,
        "retrying must not edit the earlier Attempt"
    );
    assert_eq!(
        latest_attempt(after, PipelineStep::Check)
            .expect("latest check")
            .outcome,
        AttemptOutcome::Passed
    );

    let pipeline_id = after.pipeline_id.clone();
    let stored = controller
        .state()
        .load_pipeline_record(&pipeline_id)
        .expect("load stored Pipeline")
        .expect("stored Pipeline exists");
    assert_eq!(stored.attempts, after.attempts);

    runner.queue_check(TestCheck::passed());
    controller
        .run_test_probes()
        .expect("test-probes is enabled after the retry passes");
    let _ = controller.poll().expect("poll test-probes");
    assert_eq!(runner.check_requests().len(), 3);
}

#[test]
fn build_mismatch_gates_the_dry_run_and_real_run_reuses_its_choice() {
    let fixture = Fixture::new();
    let runner = Arc::new(TestProcessRunner::new());
    let mut controller = fixture.controller(runner.clone());
    select_and_pass_preflight(&mut controller);
    pass_check_and_test_probes(&mut controller, &runner);

    let mismatch = build_mismatch_result();
    runner
        .queue_check(TestCheck::failed(2).with_line(OutputStream::Stdout, &result_line(&mismatch)));
    controller.run_dry_run().expect("start dry run");
    let _ = controller.poll().expect("poll mismatched dry run");

    let dry_attempt = latest_attempt(controller.record().expect("record"), PipelineStep::DryRun)
        .expect("dry-run attempt");
    assert_eq!(dry_attempt.outcome, AttemptOutcome::Failed);
    assert_eq!(
        dry_attempt.failure_code,
        Some(RunnerFailureCode::BuildMismatch)
    );
    assert_eq!(controller.notice(), Some(BUILD_MISMATCH_CONFIRMATION_TEXT));

    let requests_before = runner.check_requests().len();
    let error = controller
        .run_dry_run()
        .expect_err("Build_Mismatch must be confirmed first");
    assert!(matches!(
        error,
        PipelineError::BuildMismatchConfirmationRequired
    ));
    assert_eq!(runner.check_requests().len(), requests_before);

    controller
        .confirm_build_mismatch("Continue only for a per-hook-checked session.")
        .expect("confirm Build_Mismatch");
    let record = controller.record().expect("record");
    assert!(record.allow_build_mismatch);
    assert_eq!(record.build_mismatch_confirmations.len(), 1);
    assert_eq!(record.build_mismatch_confirmations[0].game_build, "187408");
    assert_eq!(record.build_mismatch_confirmations[0].nmspy, "187080.0");

    runner.queue_check(
        TestCheck::passed().with_line(OutputStream::Stdout, &result_line(&dry_run_result(true))),
    );
    controller
        .run_dry_run()
        .expect("retry dry run with -AllowBuildMismatch");
    let _ = controller.poll().expect("poll passing dry run");
    let dry_request = runner
        .check_requests()
        .last()
        .cloned()
        .expect("dry-run request");
    assert_eq!(
        dry_request.task,
        DevTask::ProbeRun {
            probe: PROBE.to_owned(),
            allow_build_mismatch: true,
            dry_run: true,
        }
    );
    assert!(dry_request.task.arguments().contains(&"-DryRun".to_owned()));
    assert!(
        dry_request
            .task
            .arguments()
            .contains(&"-AllowBuildMismatch".to_owned())
    );
    assert!(
        controller
            .record()
            .expect("record")
            .step_enabled(PipelineStep::RealRun)
    );

    controller.confirm_real_run().expect("confirm real run");
    runner.queue_check(TestCheck::passed().with_line(
        OutputStream::Stdout,
        &result_line(&real_run_result(&fixture, true)),
    ));
    controller.run_real().expect("start real run");
    let poll = controller.poll().expect("poll real run");
    let pass = poll.real_run.expect("validated real-run attach plan");
    assert_eq!(pass.plan.session_id, SESSION_ID);
    assert_eq!(pass.result.probes, vec![PROBE.to_owned()]);
    assert!(pass.result.allow_build_mismatch);

    let real_request = runner
        .check_requests()
        .last()
        .cloned()
        .expect("real-run request");
    assert_eq!(
        real_request.task,
        DevTask::ProbeRun {
            probe: PROBE.to_owned(),
            allow_build_mismatch: true,
            dry_run: false,
        }
    );
    let real_arguments = real_request.task.arguments();
    assert!(!real_arguments.contains(&"-DryRun".to_owned()));
    assert!(
        real_arguments.contains(&"-AllowBuildMismatch".to_owned()),
        "the real run must reuse the dry-run Build_Mismatch choice"
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn passed_real_run_attaches_and_copies_pipeline_byte_identically_with_sha256() {
    let fixture = Fixture::new();
    let runner = Arc::new(TestProcessRunner::new());
    let mut controller = fixture.controller(runner.clone());
    select_and_pass_preflight(&mut controller);
    pass_check_and_test_probes(&mut controller, &runner);
    pass_dry_run(&mut controller, &runner, false);

    controller.confirm_real_run().expect("confirm real run");
    runner.queue_check(TestCheck::passed().with_line(
        OutputStream::Stdout,
        &result_line(&real_run_result(&fixture, false)),
    ));
    controller.run_real().expect("start real run");
    let poll = controller.poll().expect("poll real run");
    let pass = poll.real_run.expect("validated real-run attach plan");
    assert_eq!(pass.plan.session_id, SESSION_ID);
    assert_eq!(
        pass.plan.session_dir,
        fixture
            .output
            .join(SESSION_ID)
            .to_string_lossy()
            .into_owned()
    );
    assert_eq!(
        controller
            .runner_result_for(PipelineStep::RealRun)
            .expect("stored runner result"),
        &pass.result
    );
    assert!(controller.game_launch_spec().is_some());

    let paths = fixture.session_paths();
    let mut run_record = sample_run_record();
    let pipeline_id = controller.record().expect("record").pipeline_id.clone();
    let source_before = fs::read(
        controller
            .state()
            .pipeline_record_path(&pipeline_id)
            .expect("source path"),
    )
    .expect("source Pipeline bytes");

    let transfer = controller
        .complete_run_record(&paths, &mut run_record)
        .expect("create Run_Record and copy Pipeline");

    let copied = fs::read(&transfer.copy_path).expect("copied Pipeline bytes");
    let source_after = fs::read(&transfer.source_path).expect("source after copy");
    assert_ne!(
        source_after, source_before,
        "complete_run_record appends its passed Run_Record-create attempt before copying"
    );
    assert_eq!(copied, source_after, "the copy must be byte-identical");
    assert_eq!(
        fs::read(&transfer.source_path).expect("source after copy"),
        source_after,
        "copying must not rewrite the state-directory original"
    );
    assert_eq!(transfer.sha256, sha256_hex(&source_after));
    assert_eq!(
        run_record
            .pipeline
            .as_ref()
            .and_then(|summary| summary.record.clone()),
        Some(PipelineRecordReference {
            path: format!("pipeline/{RUN_PIPELINE_RECORD_FILE}"),
            sha256: sha256_hex(&source_after),
        })
    );

    let note: PipelineTransferNote =
        serde_json::from_slice(&fs::read(&transfer.transfer_note_path).expect("transfer note"))
            .expect("transfer note JSON");
    assert_eq!(note.schema, TRANSFER_NOTE_SCHEMA);
    assert_eq!(note.pipeline_id, pipeline_id);
    assert_eq!(note.session_id, SESSION_ID);
    assert_eq!(note.run_id, RUN_ID);
    assert_eq!(note.path, format!("pipeline/{RUN_PIPELINE_RECORD_FILE}"));
    assert_eq!(note.sha256, transfer.sha256);

    assert!(
        !transfer.outputs.is_empty(),
        "Attempt output must be copied with the Pipeline record"
    );
    let output_directory = controller
        .state()
        .pipeline_outputs_directory_for_record(controller.record().expect("record"))
        .expect("output directory");
    assert_eq!(
        output_directory
            .canonicalize()
            .expect("canonical output directory"),
        fixture
            .repo
            .join(".iss")
            .join("workbench")
            .join(PIPELINE_OUTPUT_DIRECTORY)
            .join(&pipeline_id)
            .canonicalize()
            .expect("canonical expected output directory")
    );
    for output in &transfer.outputs {
        let source = fs::read(output_directory.join(&output.name)).expect("source output");
        let copied = fs::read(&output.path).expect("copied output");
        assert_eq!(copied, source, "copied output {}", output.name);
        assert_eq!(output.sha256, sha256_hex(&source));
    }
}

#[test]
fn malformed_real_run_result_refuses_attach_and_run_record_creation() {
    let fixture = Fixture::new();
    let runner = Arc::new(TestProcessRunner::new());
    let mut controller = fixture.controller(runner.clone());
    select_and_pass_preflight(&mut controller);
    pass_check_and_test_probes(&mut controller, &runner);
    pass_dry_run(&mut controller, &runner, false);

    controller.confirm_real_run().expect("confirm real run");
    runner.queue_check(
        TestCheck::passed()
            .with_line(OutputStream::Stdout, "ISS-PROBE-RUN-JSON not-json")
            .with_line(OutputStream::Stdout, "DONE rc=0"),
    );
    controller.run_real().expect("start real run");
    let poll = controller.poll().expect("poll malformed real run");

    assert!(
        poll.real_run.is_none(),
        "a malformed result must not attach"
    );
    let attempt = latest_attempt(controller.record().expect("record"), PipelineStep::RealRun)
        .expect("real-run attempt");
    assert_eq!(attempt.outcome, AttemptOutcome::Failed);
    assert!(
        controller
            .runner_result_for(PipelineStep::RealRun)
            .is_none()
    );
    assert!(
        controller
            .notice()
            .is_some_and(|notice| notice.contains("Runner_Result")),
        "the failure must explain the malformed result: {:?}",
        controller.notice()
    );

    let paths = fixture.session_paths();
    let mut run_record = sample_run_record();
    let error = controller
        .complete_run_record(&paths, &mut run_record)
        .expect_err("Run_Record creation stays disabled without a validated real run");
    assert!(matches!(
        error,
        PipelineError::NotEnabled {
            step: PipelineStep::RunRecordCreate,
            ..
        }
    ));
    assert!(run_record.pipeline.is_none());
    assert!(
        !paths.session_dir().join("companion").exists(),
        "a refused attach must not create a Run_Directory"
    );
}

#[test]
fn workbench_under_target_disables_check_and_staged_build_enables_it() {
    let fixture = Fixture::new();
    let target_exe = fixture.write_stub("target/debug/iss-companion.exe");
    let staged_exe = fixture.write_stub(".iss/workbench/build/debug/iss-companion.exe");
    let elsewhere_exe = fixture.write_stub("elsewhere/iss-companion.exe");

    let runner = Arc::new(TestProcessRunner::new());
    let mut controller = fixture.controller(runner.clone());
    select_and_pass_preflight(&mut controller);

    controller.set_workbench_executable(&target_exe);
    assert_eq!(
        classify_workbench_executable(
            &fixture.repo,
            &PathBuf::from(format!(r"\\?\{}", target_exe.display()))
        ),
        iss_companion::WorkbenchExecutableLocation::DefaultTarget
    );
    assert!(!controller.check_step_available());
    let reason = controller
        .check_step_unavailable_reason()
        .expect("target executable blocks check");
    assert!(reason.contains("./dev workbench"));
    assert_eq!(reason, CHECK_SELF_LOCK_MESSAGE);
    let error = controller
        .run_check()
        .expect_err("the target build must not run ./dev check");
    assert!(matches!(error, PipelineError::CheckSelfLock { .. }));
    assert_eq!(runner.check_requests(), Vec::new());

    controller.set_workbench_executable(&staged_exe);
    assert_eq!(
        classify_workbench_executable(&fixture.repo, &staged_exe),
        iss_companion::WorkbenchExecutableLocation::StagedBuild
    );
    assert!(controller.check_step_available());
    runner.queue_check(TestCheck::passed());
    controller
        .run_check()
        .expect("the staged build may run ./dev check");
    assert_eq!(runner.check_requests().len(), 1);
    assert_eq!(
        controller.poll().expect("poll check").completed_step,
        Some(PipelineStep::Check)
    );

    controller.set_workbench_executable(&elsewhere_exe);
    assert_eq!(
        classify_workbench_executable(&fixture.repo, &elsewhere_exe),
        iss_companion::WorkbenchExecutableLocation::Elsewhere
    );
    assert!(controller.check_step_available());
}

#[test]
fn real_run_result_with_mismatched_session_directory_is_rejected() {
    let fixture = Fixture::new();
    let runner = Arc::new(TestProcessRunner::new());
    let mut controller = fixture.controller(runner.clone());
    select_and_pass_preflight(&mut controller);
    pass_check_and_test_probes(&mut controller, &runner);
    pass_dry_run(&mut controller, &runner, false);

    let mut result = real_run_result(&fixture, false);
    result.session_dir = Some(
        fixture
            .output
            .join("20261206T150000Z-ffff")
            .to_string_lossy()
            .into_owned(),
    );
    controller.confirm_real_run().expect("confirm real run");
    runner.queue_check(TestCheck::passed().with_line(OutputStream::Stdout, &result_line(&result)));
    controller.run_real().expect("start real run");
    let poll = controller.poll().expect("poll rejected real run");

    assert!(poll.real_run.is_none());
    let attempt = latest_attempt(controller.record().expect("record"), PipelineStep::RealRun)
        .expect("real-run attempt");
    assert_eq!(attempt.outcome, AttemptOutcome::Failed);
    let notice = controller.notice().expect("rejection notice");
    assert!(
        notice.contains("Session_Directory") || notice.contains("session id"),
        "unexpected rejection notice: {notice}"
    );
    assert!(!fixture.output.join(SESSION_ID).join("companion").exists());
}

#[test]
fn pipeline_attempt_arguments_keep_paths_with_spaces_and_apostrophes() {
    let temp = tempfile::tempdir().expect("temp path fixture");
    let repo = temp.path().join("repo with space and ' apostrophe");
    let output = temp.path().join("output with space");
    fs::create_dir_all(&repo).expect("repository");
    fs::create_dir_all(&output).expect("output");
    let runner = Arc::new(TestProcessRunner::new());
    let state = WorkbenchStateStore::open(&repo, &[]).expect("state store");
    let mut controller = PipelineController::new(
        &repo,
        &output,
        state,
        runner.clone(),
        PipelineClock::new(|| RunTimestamp::from_unix_ms(FIXED_CLOCK_MS)),
    )
    .expect("controller");
    select_and_pass_preflight(&mut controller);

    runner.queue_check(TestCheck::passed());
    controller.run_check().expect("start check");
    let request = runner
        .check_requests()
        .last()
        .cloned()
        .expect("check request");
    assert_eq!(request.repo_root, repo);
    let dev_script = repo
        .join("tools")
        .join("dev.ps1")
        .to_string_lossy()
        .into_owned();
    assert!(request.argv().contains(&dev_script));
    assert!(request.argv().contains(&"check".to_owned()));
    let _ = controller.poll().expect("poll check");
}
