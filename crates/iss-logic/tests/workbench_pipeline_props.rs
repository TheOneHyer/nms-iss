// Feature: probe-workbench, Property 1: Pipeline enablement and append-only history
//! Property 1: Pipeline enablement and append-only history.
//!
//! **Validates: Requirements 4.3, 4.4, 4.5, 4.7, 4.9, 7.1, 7.2**
//!
//! Generated Pipelines contain arbitrary Append, confirmation,
//! pre-flight, and elapsed-time operations. After every operation a step is
//! enabled exactly when every earlier required step has a latest passed
//! `Attempt` and, once the latest dry run reports `Build_Mismatch`, the
//! `Build_Mismatch` confirmation is recorded. Appending preserves every
//! earlier `Attempt`, a non-passed latest `Attempt` blocks every later
//! ordinary step, and changing the Probe leaves the old record untouched
//! while starting an independent record. Only caller-supplied timestamps and
//! path/id text are varied: elapsed time is data, so it cannot change
//! enablement.

use iss_logic::workbench_pipeline::{
    Attempt, AttemptOutcome, Confirmation, PIPELINE_RECORD_SCHEMA, PipelineRecord, PipelineStep,
    PreflightAck, RunnerFailureCode, append_attempt, build_mismatch_confirmed,
    build_mismatch_required, change_probe, latest_attempt, next_actionable, required_steps,
    step_enabled,
};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;

const CASES: u32 = 256;
const AT: &str = "2026-12-08T10:00:00Z";

fn step() -> impl Strategy<Value = PipelineStep> {
    prop::sample::select(PipelineStep::ALL.to_vec())
}

fn outcome() -> impl Strategy<Value = AttemptOutcome> {
    prop_oneof![
        5 => Just(AttemptOutcome::Passed),
        1 => Just(AttemptOutcome::Running),
        1 => Just(AttemptOutcome::Failed),
        1 => Just(AttemptOutcome::TimedOut),
        1 => Just(AttemptOutcome::Cancelled),
        1 => Just(AttemptOutcome::LaunchError),
    ]
}

fn failure_code() -> impl Strategy<Value = RunnerFailureCode> {
    prop::sample::select(vec![
        RunnerFailureCode::Doctor,
        RunnerFailureCode::Loader,
        RunnerFailureCode::BuildMismatch,
        RunnerFailureCode::Signature,
        RunnerFailureCode::RunningGame,
        RunnerFailureCode::ProbeName,
        RunnerFailureCode::Backup,
        RunnerFailureCode::SessionWrite,
    ])
}

fn timestamp() -> impl Strategy<Value = String> {
    (0_u32..86_400, 0_u32..1_000).prop_map(|(seconds, millis)| {
        format!(
            "2026-12-08T{:02}:{:02}:{:02}.{:03}Z",
            seconds / 3_600,
            (seconds / 60) % 60,
            seconds % 60,
            millis
        )
    })
}

fn attempt() -> impl Strategy<Value = Attempt> {
    (
        step(),
        outcome(),
        prop::option::of(failure_code()),
        prop::collection::vec("[A-Za-z0-9 _./'\\\\-]{0,24}", 0..3),
        "[A-Za-z0-9 _./'\\\\:-]{0,40}",
        prop::option::of(any::<i32>()),
        any::<bool>(),
    )
        .prop_map(
            |(step, outcome, failure_code, args, cwd, exit_code, truncated)| Attempt {
                step,
                args,
                cwd,
                started_at: AT.to_owned(),
                ended_at: None,
                exit_code,
                outcome,
                stdout_ref: None,
                stderr_ref: None,
                truncated,
                failure_code,
            },
        )
}

fn confirmation() -> impl Strategy<Value = Confirmation> {
    (
        "[A-Za-z0-9 .,;:!?()/-]{0,64}",
        "[0-9]{0,10}",
        "[0-9.]{0,12}",
        timestamp(),
    )
        .prop_map(|(text, game_build, nmspy, at)| Confirmation::new(text, game_build, nmspy, at))
}

fn preflight() -> impl Strategy<Value = PreflightAck> {
    (
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        "[A-Za-z0-9 .,;:!?()/-]{0,64}",
        timestamp(),
    )
        .prop_map(
            |(nms_closed, test_save_identified, only_test_slot, text, at)| PreflightAck {
                nms_closed,
                test_save_identified,
                only_test_slot,
                text,
                at,
            },
        )
}

#[derive(Debug, Clone)]
enum Op {
    Append(Attempt),
    Confirm(Confirmation),
    Preflight(PreflightAck),
    Touch(String),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        5 => attempt().prop_map(Op::Append),
        2 => confirmation().prop_map(Op::Confirm),
        1 => preflight().prop_map(Op::Preflight),
        1 => timestamp().prop_map(Op::Touch),
    ]
}

fn probe_name() -> impl Strategy<Value = String> {
    prop::sample::select(vec![
        "inventory_layout",
        "reach_watch",
        "take_trace",
        "picker_scroll",
        "item_names",
        "entry_points",
    ])
    .prop_map(str::to_owned)
}

fn scenario() -> impl Strategy<Value = (String, String, String, Vec<Op>)> {
    (
        "[a-z][a-z0-9_-]{0,16}",
        probe_name(),
        "[A-Za-z0-9 _./'\\\\-]{0,32}",
        prop::collection::vec(op(), 0..20),
    )
}

/// One Attempt for each normal predecessor of the dry run.
fn dry_run_predecessors() -> impl Strategy<Value = Vec<Attempt>> {
    prop::collection::vec((outcome(), prop::option::of(failure_code())), 4..=4).prop_map(|states| {
        [
            PipelineStep::ProbeSelection,
            PipelineStep::Preflight,
            PipelineStep::Check,
            PipelineStep::TestProbes,
        ]
        .into_iter()
        .zip(states)
        .map(|(step, (outcome, failure_code))| {
            let mut attempt = Attempt::new(step, outcome, AT);
            attempt.failure_code = failure_code;
            attempt
        })
        .collect()
    })
}

/// Independent model of the design's `Build_Mismatch` trigger.
fn reference_mismatch_required(record: &PipelineRecord) -> bool {
    latest_attempt(record, PipelineStep::DryRun).is_some_and(|attempt| {
        !attempt.outcome.is_passed()
            && attempt.failure_code == Some(RunnerFailureCode::BuildMismatch)
    })
}

/// The conditional confirmation step is required only while the latest dry
/// run reports the mismatch.
fn reference_required_steps(record: &PipelineRecord) -> Vec<PipelineStep> {
    let mismatch = reference_mismatch_required(record);
    PipelineStep::ALL
        .into_iter()
        .filter(|step| *step != PipelineStep::BuildMismatchConfirm || mismatch)
        .collect()
}

/// Reference enablement derived from Requirement 4.3 and the
/// `Build_Mismatch` gate, including the reachable-confirmation exception.
fn reference_enabled(record: &PipelineRecord, step: PipelineStep) -> bool {
    let mismatch = reference_mismatch_required(record);
    let confirmed = !record.build_mismatch_confirmations.is_empty();
    let required = reference_required_steps(record);
    let passed = |candidate: PipelineStep| {
        latest_attempt(record, candidate).is_some_and(|attempt| attempt.outcome.is_passed())
    };

    if step == PipelineStep::BuildMismatchConfirm {
        return mismatch
            && !confirmed
            && required
                .iter()
                .take_while(|candidate| **candidate < PipelineStep::DryRun)
                .all(|candidate| passed(*candidate));
    }

    let earlier_passed = required
        .iter()
        .take_while(|candidate| **candidate < step)
        .all(|candidate| passed(*candidate));
    earlier_passed && !(step > PipelineStep::BuildMismatchConfirm && mismatch && !confirmed)
}

/// Checks enablement, blocking, the confirmation gate, and `next_actionable`
/// against the reference model.
fn check_enablement(record: &PipelineRecord) -> Result<(), TestCaseError> {
    let mismatch = reference_mismatch_required(record);
    prop_assert_eq!(build_mismatch_required(record), mismatch);
    prop_assert_eq!(
        build_mismatch_confirmed(record),
        !record.build_mismatch_confirmations.is_empty()
    );

    let required = reference_required_steps(record);
    prop_assert_eq!(required_steps(record), required.clone());

    for step in PipelineStep::ALL {
        let enabled = step_enabled(record, step);
        prop_assert_eq!(
            enabled,
            reference_enabled(record, step),
            "enablement mismatch for {}",
            step
        );

        let expected_latest = record
            .attempts
            .iter()
            .rev()
            .find(|attempt| attempt.step == step);
        prop_assert_eq!(latest_attempt(record, step), expected_latest);

        if step == PipelineStep::BuildMismatchConfirm {
            if enabled {
                prop_assert!(mismatch);
                prop_assert!(!build_mismatch_confirmed(record));
            }
            continue;
        }

        // Requirement 4.3: an enabled ordinary step has every earlier
        // required step's latest Attempt passed.
        let all_earlier_passed = required
            .iter()
            .take_while(|candidate| **candidate < step)
            .all(|candidate| {
                latest_attempt(record, *candidate)
                    .is_some_and(|attempt| attempt.outcome.is_passed())
            });
        if !all_earlier_passed {
            prop_assert!(!enabled, "{step} enabled with an unpassed predecessor");
        }

        // Requirement 4.4: a non-passed latest Attempt blocks every later
        // ordinary step until a new Attempt of that step passes.
        for earlier in required.iter().take_while(|candidate| **candidate < step) {
            if let Some(attempt) = latest_attempt(record, *earlier) {
                prop_assert!(
                    attempt.outcome.is_passed() || !enabled,
                    "{step} enabled while {earlier} latest outcome is {}",
                    attempt.outcome
                );
            }
        }
    }

    // Requirement 7.1: no post-confirmation step is available before the
    // explicit Build_Mismatch confirmation.
    if mismatch && !build_mismatch_confirmed(record) {
        for later in [
            PipelineStep::RealRun,
            PipelineStep::RunRecordCreate,
            PipelineStep::GameLaunch,
            PipelineStep::Attach,
        ] {
            prop_assert!(
                !step_enabled(record, later),
                "{later} enabled before the Build_Mismatch confirmation"
            );
        }
    }

    match next_actionable(record) {
        Some(step) => {
            prop_assert!(step_enabled(record, step));
            prop_assert!(
                !latest_attempt(record, step).is_some_and(|attempt| attempt.outcome.is_passed())
            );
            if step != PipelineStep::BuildMismatchConfirm {
                // The required confirmation takes precedence over the failed
                // dry run it remediates, so only ordinary next-step results
                // must have no earlier actionable step.
                for earlier in PipelineStep::ALL
                    .into_iter()
                    .take_while(|candidate| *candidate < step)
                {
                    let actionable = step_enabled(record, earlier)
                        && !latest_attempt(record, earlier)
                            .is_some_and(|attempt| attempt.outcome.is_passed());
                    prop_assert!(
                        !actionable,
                        "{earlier} is actionable before next_actionable {step}"
                    );
                }
            }
        }
        None => {
            for step in PipelineStep::ALL {
                if step_enabled(record, step) {
                    prop_assert!(
                        latest_attempt(record, step)
                            .is_some_and(|attempt| attempt.outcome.is_passed())
                    );
                }
            }
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 4.3, 4.4, 4.5, 4.7, 4.9, 7.1, 7.2**
    #[test]
    fn pipeline_enablement_and_append_only_history(
        (pipeline_id, probe, outputs_dir, ops) in scenario(),
        new_probe in probe_name(),
        second_probe in probe_name(),
    ) {
        let mut record = PipelineRecord::new(pipeline_id, probe, outputs_dir, AT);
        let mut expected = record.clone();
        check_enablement(&record)?;

        for op in ops {
            match op {
                Op::Append(attempt) => {
                    let before = record.clone();
                    append_attempt(&mut record, attempt.clone());

                    // Appending changes only the Attempt history and preserves
                    // every earlier Attempt exactly.
                    let mut after = before;
                    after.attempts.push(attempt.clone());
                    prop_assert_eq!(&record, &after);
                    expected.attempts.push(attempt);
                    prop_assert_eq!(&record, &expected);
                }
                Op::Confirm(confirmation) => {
                    let before = record.clone();
                    record.confirm_build_mismatch(confirmation.clone());

                    let mut after = before;
                    after.build_mismatch_confirmations.push(confirmation);
                    after.allow_build_mismatch = true;
                    prop_assert_eq!(&record, &after);
                    expected = after;
                }
                Op::Preflight(acknowledgment) => {
                    let before = record.clone();
                    record.acknowledge_preflight(acknowledgment.clone());

                    let mut after = before;
                    after.preflight = Some(acknowledgment);
                    prop_assert_eq!(&record, &after);
                    expected = after;
                }
                Op::Touch(at) => {
                    // Elapsed time is caller data; it must not alter the
                    // enabled state.
                    record.updated_at = at.clone();
                    expected.updated_at = at;
                }
            }

            check_enablement(&record)?;

            // Requirement 4.9: timestamps and identifier/path text carry no
            // enablement transition. There is no focus or log input.
            let mut shifted = record.clone();
            shifted.created_at = "1999-01-01T00:00:00Z".to_owned();
            shifted.updated_at = "2035-05-05T05:05:05Z".to_owned();
            shifted.outputs_dir = "elsewhere/with space".to_owned();
            shifted.pipeline_id = "other-pipeline".to_owned();
            for step in PipelineStep::ALL {
                prop_assert_eq!(
                    step_enabled(&shifted, step),
                    step_enabled(&record, step),
                    "time/path/id changed enablement for {}",
                    step
                );
            }
            prop_assert_eq!(required_steps(&shifted), required_steps(&record));
            prop_assert_eq!(next_actionable(&shifted), next_actionable(&record));
        }

        // The whole operation sequence is append-only.
        prop_assert_eq!(&record, &expected);
        for (index, attempt) in expected.attempts.iter().enumerate() {
            prop_assert_eq!(&record.attempts[index], attempt);
        }

        // Requirement 4.7: changing Probe leaves the old record unchanged and
        // starts a fresh record with no Attempts or confirmations.
        let original = record.clone();
        let next = change_probe(&record, new_probe.clone());
        prop_assert_eq!(&record, &original);
        prop_assert_eq!(&next.probe, &new_probe);
        prop_assert_ne!(&next.pipeline_id, &original.pipeline_id);
        prop_assert_eq!(next.schema, PIPELINE_RECORD_SCHEMA);
        prop_assert_eq!(&next.outputs_dir, &original.outputs_dir);
        prop_assert_eq!(&next.created_at, &original.updated_at);
        prop_assert_eq!(&next.updated_at, &original.updated_at);
        prop_assert!(!next.allow_build_mismatch);
        prop_assert!(next.preflight.is_none());
        prop_assert!(next.build_mismatch_confirmations.is_empty());
        prop_assert!(next.attempts.is_empty());
        prop_assert!(next.copied_to.is_none());
        prop_assert!(step_enabled(&next, PipelineStep::ProbeSelection));
        prop_assert!(!step_enabled(&next, PipelineStep::Preflight));
        prop_assert_eq!(
            next_actionable(&next),
            Some(PipelineStep::ProbeSelection)
        );

        // A second probe change is independent of the first successor.
        let next_before = next.clone();
        let second = next.change_probe(second_probe.clone());
        prop_assert_eq!(&next, &next_before);
        prop_assert_eq!(&second.probe, &second_probe);
        prop_assert_ne!(&second.pipeline_id, &next.pipeline_id);
        prop_assert!(second.attempts.is_empty());
        prop_assert!(second.build_mismatch_confirmations.is_empty());
        prop_assert!(!second.allow_build_mismatch);
    }

    /// **Validates: Requirements 4.3, 4.4, 4.5, 4.7, 4.9, 7.1, 7.2**
    #[test]
    fn build_mismatch_gate_is_explicit_and_recorded(
        predecessors in dry_run_predecessors(),
        dry_failure in failure_code(),
        confirmation in confirmation(),
        confirm_step_outcome in outcome(),
        dry_rerun_outcome in outcome(),
    ) {
        let mut record =
            PipelineRecord::new("pipeline-gate", "inventory_layout", "pipeline/out", AT);
        for attempt in &predecessors {
            append_attempt(&mut record, attempt.clone());
        }
        let predecessors_passed = [
            PipelineStep::ProbeSelection,
            PipelineStep::Preflight,
            PipelineStep::Check,
            PipelineStep::TestProbes,
        ]
        .into_iter()
        .all(|step| {
            latest_attempt(&record, step).is_some_and(|attempt| attempt.outcome.is_passed())
        });
        prop_assert!(!build_mismatch_confirmed(&record));

        append_attempt(
            &mut record,
            Attempt::failed(PipelineStep::DryRun, dry_failure),
        );
        let mismatch = dry_failure == RunnerFailureCode::BuildMismatch;
        prop_assert_eq!(build_mismatch_required(&record), mismatch);
        prop_assert_eq!(
            step_enabled(&record, PipelineStep::BuildMismatchConfirm),
            mismatch && predecessors_passed
        );
        for later in [
            PipelineStep::RealRun,
            PipelineStep::RunRecordCreate,
            PipelineStep::GameLaunch,
            PipelineStep::Attach,
        ] {
            prop_assert!(!step_enabled(&record, later));
        }
        if mismatch && predecessors_passed {
            prop_assert_eq!(
                next_actionable(&record),
                Some(PipelineStep::BuildMismatchConfirm)
            );
        }
        check_enablement(&record)?;

        // Requirement 7.2: the confirmation is appended with its displayed
        // text, Game_Build, nmspy version, and time.
        let previous_confirmations = record.build_mismatch_confirmations.clone();
        record.confirm_build_mismatch(confirmation.clone());
        prop_assert_eq!(
            record.build_mismatch_confirmations.len(),
            previous_confirmations.len() + 1
        );
        prop_assert_eq!(
            record.build_mismatch_confirmations.last(),
            Some(&confirmation)
        );
        prop_assert!(
            record
                .build_mismatch_confirmations
                .starts_with(&previous_confirmations)
        );
        prop_assert!(record.allow_build_mismatch);
        prop_assert!(build_mismatch_confirmed(&record));
        prop_assert!(!step_enabled(&record, PipelineStep::BuildMismatchConfirm));
        prop_assert!(!step_enabled(&record, PipelineStep::RealRun));
        check_enablement(&record)?;

        // The confirmation alone does not pass the conditional step, and the
        // failed dry run still blocks the real run.
        append_attempt(
            &mut record,
            Attempt::new(
                PipelineStep::BuildMismatchConfirm,
                confirm_step_outcome,
                AT,
            ),
        );
        prop_assert!(!step_enabled(&record, PipelineStep::RealRun));
        check_enablement(&record)?;

        // Once the latest dry run no longer reports the mismatch, the
        // conditional step is no longer required and a passed dry run
        // unblocks the real run.
        append_attempt(
            &mut record,
            Attempt::new(PipelineStep::DryRun, dry_rerun_outcome, AT),
        );
        prop_assert!(!build_mismatch_required(&record));
        prop_assert!(!required_steps(&record).contains(&PipelineStep::BuildMismatchConfirm));
        prop_assert_eq!(
            step_enabled(&record, PipelineStep::RealRun),
            predecessors_passed && dry_rerun_outcome.is_passed()
        );
        check_enablement(&record)?;
    }
}
