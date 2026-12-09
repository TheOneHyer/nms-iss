// Feature: probe-workbench, Property 14: Run_Record schema 2 round trip and schema 1 migration
//! Property 14: `Run_Record` schema 2 round trip and schema 1 migration
//!
//! **Validates: Requirements 21.1, 21.2, 21.3, 21.4, 21.5**
//!
//! Generated schema-2 records cover every additive field: the Pipeline
//! summary and record reference, the `Game_Launch` record, `Session_End`, the
//! `Checker_Results`, registration provenance and rule,
//! `Pending_Observations`, the `Navigation_History`, and screenshot source
//! metadata. Serializing to `JSON` and parsing must reproduce the same record.
//!
//! Generated schema-1 records carry only schema-1 fields plus a user-marked
//! `probe_check` status and its revisions. Opening one must require an
//! explicit migration decision. A confirmed migration preserves the exact
//! original bytes, copy file name, and SHA-256, and keeps the user mark as
//! legacy data without creating a `CheckerResult`. Declining leaves the
//! schema-1 record without a read-write open path.

use iss_logic::companion_checklist::{DefinitionId, sha256_hex};
use iss_logic::companion_run::{
    Annotation, AnnotationValue, CheckerReport, CheckerResult, CheckerTrigger, CompletionStatus,
    FieldValue, GameLaunchRecord, IntegrityCounters, LegacyProbeCheck, NavigationEntry,
    ObservationRecordRef, ObservationReference, PendingObservation, PipelineConfirmation,
    PipelineRecordReference, PipelineStepSummary, PipelineSummary, ProbeCheckStatus, Provenance,
    PymhfLogFile, RUN_RECORD_SCHEMA, RUN_RECORD_SCHEMA_1_FILE, RegistrationProvenance, Revision,
    RunRecord, RunRecordMigration, RunRecordOpen, ScreenshotEvidence, ScreenshotFormat,
    ScreenshotSourceKind, ScreenshotSourceMeta, SessionEnd, SessionEndCause, SessionEvidence,
    SessionHeaderEvidence, SessionIntegrityState, SessionIntegrityStatus, SessionMetadataEvidence,
    StepRun, UiPlacement, migrate_from_schema_1, open_run_record,
};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;
use serde_json::{Map, Value, json};

const CASES: u32 = 256;

fn label() -> impl Strategy<Value = String> {
    "[A-Za-z0-9 _.,:;()/'-]{0,48}"
}

fn identifier() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_-]{0,24}"
}

fn timestamp() -> impl Strategy<Value = String> {
    (0_u32..86_400, 0_u32..1_000).prop_map(|(seconds, millis)| {
        format!(
            "2026-12-06T{:02}:{:02}:{:02}.{:03}Z",
            seconds / 3_600,
            (seconds / 60) % 60,
            seconds % 60,
            millis
        )
    })
}

fn sha256_text() -> impl Strategy<Value = String> {
    "[0-9a-f]{64}"
}

fn path_text() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("C:\\Repos\\ISS\\probes\\output\\session\\mods".to_owned()),
        Just(
            "C:\\Repos\\NMS Mods\\ISS - Inventory Search and Sort\\probes\\output\\session"
                .to_owned()
        ),
        Just("C:\\Users\\O'Brien\\NMS-Save-Backups\\NMS-1".to_owned()),
        label(),
    ]
}

fn scalar_value() -> impl Strategy<Value = Value> {
    prop_oneof![
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(|value| json!(value)),
        any::<u64>().prop_map(|value| json!(value)),
        label().prop_map(Value::String),
    ]
}

fn probe_name() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("inventory_layout".to_owned()),
        Just("reach_watch".to_owned()),
        Just("take_trace".to_owned()),
        Just("picker_scroll".to_owned()),
        Just("item_names".to_owned()),
        Just("entry_points".to_owned()),
    ]
}

fn field_id() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("ui.visible-count".to_owned()),
        Just("probe.count".to_owned()),
        Just("session.game-build".to_owned()),
        Just("review.note".to_owned()),
    ]
}

fn context_pointer() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("/data/snapshot".to_owned()),
        Just("/data/store_count".to_owned()),
        Just("/data/index".to_owned()),
    ]
}

fn future_metadata_key() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("future_metadata".to_owned()),
        Just("producer_note".to_owned()),
        Just("x-future".to_owned()),
    ]
}

fn registration_provenance() -> impl Strategy<Value = RegistrationProvenance> {
    prop_oneof![
        Just(RegistrationProvenance::User),
        Just(RegistrationProvenance::AutoRegistered),
    ]
}

fn provenance() -> impl Strategy<Value = Provenance> {
    prop_oneof![
        Just(Provenance::User),
        Just(Provenance::Metadata),
        Just(Provenance::Log),
        Just(Provenance::Pipeline),
        Just(Provenance::Checker),
    ]
}

fn probe_check_status() -> impl Strategy<Value = ProbeCheckStatus> {
    prop_oneof![
        Just(ProbeCheckStatus::NotRun),
        Just(ProbeCheckStatus::Passed),
        Just(ProbeCheckStatus::Failed),
        Just(ProbeCheckStatus::NotApplicable),
    ]
}

fn run_completion() -> impl Strategy<Value = CompletionStatus> {
    prop_oneof![
        Just(CompletionStatus::InProgress),
        Just(CompletionStatus::Reopened),
        Just(CompletionStatus::Completed),
        Just(CompletionStatus::CompletedWithGaps),
    ]
}

fn step_completion() -> impl Strategy<Value = CompletionStatus> {
    prop_oneof![
        Just(CompletionStatus::NotStarted),
        Just(CompletionStatus::InProgress),
        Just(CompletionStatus::Complete),
        Just(CompletionStatus::CompleteWithGaps),
        Just(CompletionStatus::NotCovered),
        Just(CompletionStatus::Blocked),
        Just(CompletionStatus::Reopened),
    ]
}

fn integrity_status() -> impl Strategy<Value = SessionIntegrityStatus> {
    prop_oneof![
        Just(SessionIntegrityStatus::Waiting),
        Just(SessionIntegrityStatus::Live),
        Just(SessionIntegrityStatus::Paused),
        Just(SessionIntegrityStatus::Stale),
        Just(SessionIntegrityStatus::Malformed),
        Just(SessionIntegrityStatus::Truncated),
        Just(SessionIntegrityStatus::Closed),
        Just(SessionIntegrityStatus::HeaderInvalid),
    ]
}

fn checker_trigger() -> impl Strategy<Value = CheckerTrigger> {
    prop_oneof![
        Just(CheckerTrigger::SessionEnd),
        Just(CheckerTrigger::OnDemand),
        Just(CheckerTrigger::Attach),
    ]
}

fn session_end_cause() -> impl Strategy<Value = SessionEndCause> {
    prop_oneof![
        Just(SessionEndCause::CloseRecord),
        Just(SessionEndCause::ProcessExitIdle),
    ]
}

fn screenshot_format() -> impl Strategy<Value = ScreenshotFormat> {
    prop_oneof![Just(ScreenshotFormat::Png), Just(ScreenshotFormat::Jpeg),]
}

fn screenshot_source_kind() -> impl Strategy<Value = ScreenshotSourceKind> {
    prop_oneof![
        Just(ScreenshotSourceKind::Steam),
        Just(ScreenshotSourceKind::WindowsScreenshots),
        Just(ScreenshotSourceKind::Captures),
        Just(ScreenshotSourceKind::UserFolder),
    ]
}

fn marker_reference() -> impl Strategy<Value = iss_logic::companion_run::MarkerReference> {
    (any::<u64>(), any::<usize>(), any::<u64>()).prop_map(|(seq, line, number)| {
        iss_logic::companion_run::MarkerReference::new(seq, line, number)
    })
}

fn observation_record_ref() -> impl Strategy<Value = ObservationRecordRef> {
    (
        any::<u64>(),
        any::<usize>(),
        timestamp(),
        prop::option::of(scalar_value()),
        prop::collection::btree_map(context_pointer(), scalar_value(), 0..3),
    )
        .prop_map(|(seq, line, t, id, context)| ObservationRecordRef {
            seq,
            line,
            t,
            id,
            context,
        })
}

fn observation_reference() -> impl Strategy<Value = ObservationReference> {
    (
        identifier(),
        identifier(),
        probe_name(),
        prop_oneof![
            Just("marker".to_owned()),
            Just("observation".to_owned()),
            Just("snapshot".to_owned()),
        ],
        prop::collection::vec(observation_record_ref(), 0..3),
        prop::option::of(marker_reference()),
        any::<bool>(),
    )
        .prop_map(
            |(session_id, selector, probe, kind, records, marker, layout_unverified)| {
                ObservationReference {
                    session_id,
                    selector,
                    probe,
                    kind,
                    records,
                    marker,
                    layout_unverified,
                }
            },
        )
}

fn revision() -> impl Strategy<Value = Revision> {
    (
        timestamp(),
        scalar_value(),
        scalar_value(),
        prop::option::of(label()),
        prop::option::of(registration_provenance()),
    )
        .prop_map(|(at, previous, new, reason, provenance)| Revision {
            at,
            previous,
            new,
            reason,
            provenance,
        })
}

fn annotation_value() -> impl Strategy<Value = AnnotationValue> {
    (label(), observation_reference())
        .prop_map(|(label, reference)| AnnotationValue { label, reference })
}

fn annotation(schema2: bool) -> impl Strategy<Value = Annotation> {
    (
        identifier(),
        label(),
        observation_reference(),
        prop::collection::vec(annotation_value(), 0..2),
        prop::collection::vec(revision(), 0..2),
        registration_provenance(),
        prop::option::of(identifier()),
    )
        .prop_map(
            move |(id, label, reference, superseded, revisions, provenance, rule)| {
                let (provenance, rule) = if schema2 {
                    (provenance, rule)
                } else {
                    (RegistrationProvenance::User, None)
                };
                Annotation {
                    id,
                    label,
                    reference,
                    superseded,
                    revisions,
                    provenance,
                    rule,
                }
            },
        )
}

fn field_value(schema2: bool) -> impl Strategy<Value = FieldValue> {
    (
        scalar_value(),
        provenance(),
        observation_reference(),
        prop::collection::vec(revision(), 0..2),
    )
        .prop_map(move |(value, generated, reference, revisions)| {
            let provenance = if schema2 {
                generated
            } else {
                match generated {
                    Provenance::Pipeline | Provenance::Checker => Provenance::User,
                    schema1 => schema1,
                }
            };
            match provenance {
                Provenance::Log => FieldValue {
                    value,
                    provenance,
                    layout_unverified: reference.layout_unverified,
                    reference: Some(reference),
                    revisions,
                },
                _ => FieldValue {
                    value,
                    provenance,
                    reference: None,
                    layout_unverified: false,
                    revisions,
                },
            }
        })
}

fn screenshot_source_meta() -> impl Strategy<Value = ScreenshotSourceMeta> {
    (
        screenshot_source_kind(),
        path_text(),
        label(),
        timestamp(),
        prop::option::of(identifier()),
        prop::option::of(identifier()),
        prop::option::of(observation_reference()),
        any::<bool>(),
    )
        .prop_map(
            |(
                kind,
                folder,
                original_file_name,
                captured_at,
                suggested_step,
                suggested_prompt_id,
                suggested_reference,
                user_changed_suggestion,
            )| {
                ScreenshotSourceMeta {
                    kind,
                    folder,
                    original_file_name,
                    captured_at,
                    suggested_step,
                    suggested_prompt_id,
                    suggested_reference,
                    user_changed_suggestion,
                }
            },
        )
}

fn screenshot(schema2: bool) -> impl Strategy<Value = ScreenshotEvidence> {
    (
        identifier(),
        label(),
        prop::option::of(identifier()),
        prop::option::of(observation_reference()),
        prop::option::of(label()),
        label(),
        prop::option::of(timestamp()),
        timestamp(),
        any::<u64>(),
        screenshot_format(),
        prop::collection::vec(revision(), 0..2),
        prop::option::of(screenshot_source_meta()),
    )
        .prop_map(
            move |(
                id,
                relative_path,
                prompt_id,
                reference,
                caption,
                source,
                source_modified_at,
                imported_at,
                byte_length,
                format,
                revisions,
                source_meta,
            )| {
                ScreenshotEvidence {
                    id,
                    relative_path,
                    prompt_id,
                    reference,
                    caption,
                    source,
                    source_modified_at,
                    imported_at,
                    byte_length,
                    format,
                    revisions,
                    screenshot_source: if schema2 { source_meta } else { None },
                }
            },
        )
}

fn step_run(schema2: bool) -> impl Strategy<Value = StepRun> {
    (
        identifier(),
        step_completion(),
        label(),
        prop::collection::btree_map(field_id(), field_value(schema2), 0..3),
        prop::collection::vec(annotation(schema2), 0..2),
        prop::collection::vec(screenshot(schema2), 0..2),
        prop::collection::vec(revision(), 0..2),
        prop::collection::vec(revision(), 0..2),
        prop::option::of(label()),
    )
        .prop_map(
            |(
                step_id,
                status,
                notes,
                fields,
                annotations,
                screenshots,
                revisions,
                status_revisions,
                not_covered_reason,
            )| StepRun {
                step_id,
                status,
                notes,
                fields,
                annotations,
                screenshots,
                screenshot_failures: Vec::new(),
                cross_checks: Vec::new(),
                anomalies: Vec::new(),
                gaps: Vec::new(),
                not_covered_reason,
                revisions,
                status_revisions,
            },
        )
}

fn session_metadata_evidence() -> impl Strategy<Value = SessionMetadataEvidence> {
    (
        identifier(),
        label(),
        label(),
        label(),
        any::<bool>(),
        prop::option::of(timestamp()),
        prop::collection::vec(probe_name(), 0..3),
        prop::option::of(path_text()),
        prop::collection::vec((future_metadata_key(), scalar_value()), 0..2),
    )
        .prop_map(
            |(
                session_id,
                game_build,
                nmspy,
                pymhf,
                build_mismatch,
                started_at,
                probes,
                backup_dir,
                unknown,
            )| {
                SessionMetadataEvidence {
                    schema: 1,
                    session_id,
                    game_build,
                    nmspy,
                    pymhf,
                    build_mismatch,
                    started_at,
                    probes,
                    backup_dir,
                    unknown: unknown.into_iter().collect::<Map<String, Value>>(),
                }
            },
        )
}

fn session_header_evidence() -> impl Strategy<Value = SessionHeaderEvidence> {
    (
        identifier(),
        label(),
        label(),
        label(),
        any::<bool>(),
        prop::collection::vec(probe_name(), 0..3),
        timestamp(),
    )
        .prop_map(
            |(session_id, game_build, nmspy, pymhf, build_mismatch, probes, started_at)| {
                SessionHeaderEvidence {
                    schema: 1,
                    session_id,
                    game_build,
                    nmspy,
                    pymhf,
                    build_mismatch,
                    probes,
                    started_at,
                }
            },
        )
}

fn integrity_state() -> impl Strategy<Value = SessionIntegrityState> {
    (
        integrity_status(),
        prop::option::of(timestamp()),
        prop::option::of(any::<u64>()),
        prop::option::of((timestamp(), any::<u64>())),
        (
            any::<u64>(),
            any::<u64>(),
            any::<u64>(),
            any::<u64>(),
            any::<u64>(),
            any::<u64>(),
            any::<u64>(),
        ),
        prop::collection::vec((any::<usize>(), any::<usize>(), label()), 0..2),
    )
        .prop_map(
            |(status, last_update, last_seq, close, counters, line_ranges)| {
                let (
                    errors,
                    anomalies,
                    layout_unverified,
                    skipped_hooks,
                    dropped,
                    malformed,
                    out_of_order,
                ) = counters;
                let close = close.map(|(ended_at, observation_count)| {
                    iss_logic::companion_run::IntegrityClose {
                        ended_at,
                        observation_count,
                    }
                });
                let line_ranges = line_ranges
                    .into_iter()
                    .map(|(start_line, end_line, reason)| {
                        iss_logic::companion_tail::AffectedLineRange::new(
                            start_line, end_line, reason,
                        )
                    })
                    .collect();
                SessionIntegrityState {
                    status,
                    last_update,
                    last_seq,
                    close,
                    counters: IntegrityCounters {
                        errors,
                        anomalies,
                        layout_unverified,
                        skipped_hooks,
                        dropped,
                        malformed,
                        out_of_order,
                    },
                    line_ranges,
                }
            },
        )
}

fn session_evidence() -> impl Strategy<Value = SessionEvidence> {
    (
        session_metadata_evidence(),
        session_header_evidence(),
        integrity_state(),
    )
        .prop_map(|(metadata, header, integrity)| SessionEvidence {
            metadata,
            header,
            integrity,
        })
}

fn pipeline_confirmation() -> impl Strategy<Value = PipelineConfirmation> {
    (
        identifier(),
        timestamp(),
        label(),
        prop::option::of(label()),
        prop::option::of(label()),
        any::<bool>(),
    )
        .prop_map(
            |(kind, at, text, game_build, nmspy, allow_build_mismatch)| PipelineConfirmation {
                kind,
                at,
                text,
                game_build,
                nmspy,
                allow_build_mismatch,
            },
        )
}

fn pipeline_step_summary() -> impl Strategy<Value = PipelineStepSummary> {
    (identifier(), identifier()).prop_map(|(step, outcome)| PipelineStepSummary { step, outcome })
}

fn pipeline_record_reference() -> impl Strategy<Value = PipelineRecordReference> {
    (label(), sha256_text()).prop_map(|(path, sha256)| PipelineRecordReference { path, sha256 })
}

fn pipeline_summary() -> impl Strategy<Value = PipelineSummary> {
    (
        probe_name(),
        prop::collection::vec(pipeline_step_summary(), 0..5),
        prop::collection::vec(pipeline_confirmation(), 0..3),
        prop::option::of(pipeline_record_reference()),
    )
        .prop_map(|(probe, steps, confirmations, record)| PipelineSummary {
            probe,
            steps,
            confirmations,
            record,
        })
}

fn pymhf_log_file() -> impl Strategy<Value = PymhfLogFile> {
    (label(), any::<u64>(), timestamp()).prop_map(|(name, size, modified)| PymhfLogFile {
        name,
        size,
        modified,
    })
}

fn game_launch_record() -> impl Strategy<Value = GameLaunchRecord> {
    (
        prop::collection::vec(label(), 0..4),
        path_text(),
        path_text(),
        any::<u32>(),
        timestamp(),
        prop::option::of(timestamp()),
        prop::option::of(any::<i32>()),
        prop::collection::vec(pymhf_log_file(), 0..2),
    )
        .prop_map(
            |(
                args,
                path_prefix,
                working_dir,
                process_id,
                started_at,
                ended_at,
                exit_code,
                pymhf_logs,
            )| {
                GameLaunchRecord {
                    args,
                    path_prefix,
                    working_dir,
                    process_id,
                    started_at,
                    ended_at,
                    exit_code,
                    pymhf_logs,
                }
            },
        )
}

fn checker_report() -> impl Strategy<Value = CheckerReport> {
    let core = (
        any::<bool>(),
        any::<u64>(),
        prop::collection::btree_map(probe_name(), any::<u64>(), 0..3),
        prop::collection::btree_map(
            prop_oneof![
                Just("marker".to_owned()),
                Just("observation".to_owned()),
                Just("error".to_owned()),
                Just("anomaly".to_owned()),
            ],
            any::<u64>(),
            0..3,
        ),
        any::<u64>(),
        any::<u64>(),
        any::<u64>(),
        any::<u64>(),
        any::<u64>(),
        prop::collection::vec(scalar_value(), 0..2),
        any::<bool>(),
        prop::option::of(any::<u64>()),
    );
    let unknown = prop::collection::vec((future_metadata_key(), scalar_value()), 0..2);
    (core, unknown).prop_map(
        |(
            (
                valid,
                records,
                by_probe,
                by_kind,
                errors,
                anomalies,
                layout_unverified,
                skipped_hooks,
                dropped_records,
                validation_errors,
                truncated,
                last_seq,
            ),
            unknown,
        )| CheckerReport {
            valid,
            records,
            by_probe,
            by_kind,
            errors,
            anomalies,
            layout_unverified,
            skipped_hooks,
            dropped_records,
            validation_errors,
            truncated,
            last_seq,
            unknown: unknown.into_iter().collect::<Map<String, Value>>(),
        },
    )
}

fn checker_result() -> impl Strategy<Value = CheckerResult> {
    (
        checker_trigger(),
        prop::collection::vec(label(), 0..4),
        timestamp(),
        timestamp(),
        any::<i32>(),
        any::<u64>(),
        sha256_text(),
        prop::option::of(checker_report()),
        label(),
        label(),
    )
        .prop_map(
            |(
                trigger,
                args,
                started_at,
                ended_at,
                exit_code,
                log_length,
                log_sha256,
                report,
                raw_stdout_ref,
                raw_stderr_ref,
            )| {
                CheckerResult {
                    trigger,
                    args,
                    started_at,
                    ended_at,
                    exit_code,
                    log_length,
                    log_sha256,
                    report,
                    raw_stdout_ref,
                    raw_stderr_ref,
                }
            },
        )
}

fn pending_observation() -> impl Strategy<Value = PendingObservation> {
    (
        observation_reference(),
        label(),
        prop::option::of(identifier()),
        any::<bool>(),
    )
        .prop_map(
            |(reference, reason, suggested_step, backlog)| PendingObservation {
                reference,
                reason,
                suggested_step,
                backlog,
            },
        )
}

fn navigation_entry() -> impl Strategy<Value = NavigationEntry> {
    (timestamp(), identifier()).prop_map(|(at, step_id)| NavigationEntry { at, step_id })
}

fn migration_pair() -> impl Strategy<Value = (LegacyProbeCheck, RunRecordMigration)> {
    (
        probe_check_status(),
        prop::collection::vec(revision(), 0..3),
        timestamp(),
        sha256_text(),
        label(),
    )
        .prop_map(|(status, revisions, migrated_at, copy_sha256, note)| {
            (
                LegacyProbeCheck { status, revisions },
                RunRecordMigration {
                    from_schema: 1,
                    to_schema: RUN_RECORD_SCHEMA,
                    migrated_at,
                    copy_file: RUN_RECORD_SCHEMA_1_FILE.to_owned(),
                    copy_sha256,
                    note,
                },
            )
        })
}

#[derive(Debug)]
struct Extras {
    pipeline: Option<PipelineSummary>,
    game_launch: Option<GameLaunchRecord>,
    session_end: Option<SessionEnd>,
    checker_results: Vec<CheckerResult>,
    pending_observations: Vec<PendingObservation>,
    navigation_history: Vec<NavigationEntry>,
    legacy_probe_check: Option<LegacyProbeCheck>,
    migration: Option<RunRecordMigration>,
}

fn extras() -> impl Strategy<Value = Extras> {
    (
        prop::option::of(pipeline_summary()),
        prop::option::of(game_launch_record()),
        prop::option::of((timestamp(), session_end_cause())),
        prop::collection::vec(checker_result(), 0..3),
        prop::collection::vec(pending_observation(), 0..3),
        prop::collection::vec(navigation_entry(), 0..3),
        prop::option::of(migration_pair()),
    )
        .prop_map(
            |(
                pipeline,
                game_launch,
                session_end,
                checker_results,
                pending_observations,
                navigation_history,
                migration_pair,
            )| {
                let (legacy_probe_check, migration) = migration_pair.unzip();
                Extras {
                    pipeline,
                    game_launch,
                    session_end: session_end.map(|(at, cause)| SessionEnd { at, cause }),
                    checker_results,
                    pending_observations,
                    navigation_history,
                    legacy_probe_check,
                    migration,
                }
            },
        )
}

fn definition_id(schema2: bool) -> impl Strategy<Value = DefinitionId> {
    (
        identifier(),
        any::<u32>(),
        if schema2 {
            prop_oneof![Just(1_u32), Just(2_u32)].boxed()
        } else {
            Just(1_u32).boxed()
        },
        sha256_text(),
    )
        .prop_map(|(name, version, schema, sha256)| DefinitionId {
            name,
            version,
            schema,
            sha256,
        })
}

fn record_strategy(schema2: bool) -> impl Strategy<Value = RunRecord> {
    (
        (
            identifier(),
            identifier(),
            definition_id(schema2),
            probe_name(),
            identifier(),
        ),
        (timestamp(), timestamp()),
        (
            identifier(),
            run_completion(),
            session_evidence(),
            prop::collection::vec(step_run(schema2), 0..4),
            prop::option::of(identifier()),
            prop::option::of((label(), any::<[i32; 4]>(), any::<[i32; 4]>())),
            prop::collection::vec(revision(), 0..2),
        ),
        (
            probe_check_status(),
            prop::collection::vec(revision(), 0..2),
        ),
        extras(),
    )
        .prop_map(
            move |(
                (run_id, session_id, checklist, probe, companion_version),
                (created_at, updated_at),
                (
                    current_step,
                    completion,
                    session_evidence,
                    steps,
                    supersedes_run_id,
                    ui_placement,
                    completion_revisions,
                ),
                (probe_check, probe_check_revisions),
                extras,
            )| {
                let mut record = RunRecord::new(
                    run_id,
                    session_id,
                    checklist,
                    probe,
                    companion_version,
                    created_at,
                );
                record.schema = if schema2 { RUN_RECORD_SCHEMA } else { 1 };
                record.updated_at = updated_at;
                record.current_step = current_step;
                record.completion = completion;
                record.session_evidence = session_evidence;
                record.steps = steps;
                record.supersedes_run_id = supersedes_run_id;
                record.ui_placement = ui_placement
                    .map(|(monitor, work_area, rect)| UiPlacement::new(monitor, work_area, rect));
                record.completion_revisions = completion_revisions;
                if schema2 {
                    record.probe_check = ProbeCheckStatus::NotRun;
                    record.probe_check_revisions = Vec::new();
                    record.pipeline = extras.pipeline;
                    record.game_launch = extras.game_launch;
                    record.session_end = extras.session_end;
                    record.checker_results = extras.checker_results;
                    record.pending_observations = extras.pending_observations;
                    record.navigation_history = extras.navigation_history;
                    record.legacy_probe_check = extras.legacy_probe_check;
                    record.migration = extras.migration;
                } else {
                    record.probe_check = probe_check;
                    record.probe_check_revisions = probe_check_revisions;
                    record.pipeline = None;
                    record.game_launch = None;
                    record.session_end = None;
                    record.checker_results = Vec::new();
                    record.pending_observations = Vec::new();
                    record.navigation_history = Vec::new();
                    record.legacy_probe_check = None;
                    record.migration = None;
                }
                record
            },
        )
}

fn schema2_record() -> impl Strategy<Value = RunRecord> {
    record_strategy(true)
}

fn schema1_record() -> impl Strategy<Value = RunRecord> {
    record_strategy(false)
}

fn check_schema2_round_trip(record: &RunRecord) -> Result<(), TestCaseError> {
    let json = record.to_json().expect("schema-2 record serializes");
    let parsed = RunRecord::parse(&json).expect("schema-2 record parses");
    prop_assert_eq!(&parsed, record);
    prop_assert_eq!(parsed.schema, RUN_RECORD_SCHEMA);
    prop_assert_eq!(
        open_run_record(&json).expect("schema-2 record opens"),
        RunRecordOpen::ReadWrite(parsed)
    );
    Ok(())
}

fn check_schema1_migration(record: &RunRecord) -> Result<(), TestCaseError> {
    let json = record.to_json().expect("schema-1 record serializes");
    let original_bytes = json.as_bytes().to_vec();

    let opened = open_run_record(&json).expect("schema-1 record opens");
    prop_assert!(opened.requires_migration());
    prop_assert!(!matches!(opened, RunRecordOpen::ReadWrite(_)));
    match opened {
        RunRecordOpen::MigrationRequired(read) => prop_assert_eq!(&read, record),
        other => {
            return Err(TestCaseError::fail(format!(
                "schema 1 must require migration, got {other:?}"
            )));
        }
    }

    let migration =
        migrate_from_schema_1(record.clone(), &original_bytes).expect("schema-1 record migrates");
    prop_assert_eq!(migration.copy_file_name, RUN_RECORD_SCHEMA_1_FILE);
    prop_assert_eq!(migration.copy_bytes, original_bytes.clone());
    prop_assert_eq!(migration.copy_sha256.clone(), sha256_hex(&original_bytes));

    let migrated = migration.record;
    prop_assert_eq!(migrated.schema, RUN_RECORD_SCHEMA);
    prop_assert_eq!(migrated.probe_check, ProbeCheckStatus::NotRun);
    prop_assert!(migrated.probe_check_revisions.is_empty());
    prop_assert!(migrated.checker_results.is_empty());
    prop_assert_eq!(
        migrated.legacy_probe_check.clone(),
        Some(LegacyProbeCheck {
            status: record.probe_check,
            revisions: record.probe_check_revisions.clone(),
        })
    );

    let note = migrated.migration.as_ref().expect("migration note");
    prop_assert_eq!(note.from_schema, 1);
    prop_assert_eq!(note.to_schema, RUN_RECORD_SCHEMA);
    prop_assert_eq!(&note.copy_file, RUN_RECORD_SCHEMA_1_FILE);
    prop_assert_eq!(&note.copy_sha256, &migration.copy_sha256);

    let migrated_json = migrated.to_json().expect("migrated record serializes");
    prop_assert_eq!(
        RunRecord::parse(&migrated_json).expect("migrated record parses"),
        migrated.clone()
    );
    prop_assert_eq!(
        open_run_record(&migrated_json).expect("migrated record opens"),
        RunRecordOpen::ReadWrite(migrated)
    );
    Ok(())
}

fn check_declined_migration_is_read_only(record: &RunRecord) -> Result<(), TestCaseError> {
    let json = record.to_json().expect("schema-1 record serializes");

    // The open policy never grants read-write access to schema 1. A declined
    // migration therefore leaves only this read view, with the original
    // schema and bytes intact.
    let read_only = match open_run_record(&json).expect("schema-1 record opens") {
        RunRecordOpen::MigrationRequired(read) => read,
        other => {
            return Err(TestCaseError::fail(format!(
                "declining migration must not yield a writable record, got {other:?}"
            )));
        }
    };
    prop_assert_eq!(read_only.schema, 1);
    prop_assert_eq!(&read_only, record);
    prop_assert!(
        !read_only
            .to_json()
            .expect("read view serializes")
            .is_empty()
    );

    // Reopening without confirming migration repeats the same read-only
    // requirement; only the explicit migration call produces schema 2.
    let reopened = open_run_record(&read_only.to_json().expect("read view serializes"))
        .expect("schema-1 record reopens");
    prop_assert!(matches!(reopened, RunRecordOpen::MigrationRequired(_)));
    prop_assert!(!matches!(reopened, RunRecordOpen::ReadWrite(_)));

    let migration =
        migrate_from_schema_1(read_only, json.as_bytes()).expect("explicit confirmation migrates");
    prop_assert_eq!(
        migration.record.schema,
        RUN_RECORD_SCHEMA,
        "only the explicit migration may produce schema 2"
    );
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 21.1, 21.2, 21.3, 21.4, 21.5**
    #[test]
    fn schema_2_run_record_round_trips(record in schema2_record()) {
        check_schema2_round_trip(&record)?;
    }

    /// **Validates: Requirements 21.1, 21.2, 21.3, 21.4, 21.5**
    #[test]
    fn schema_1_migration_preserves_bytes_and_legacy_status(record in schema1_record()) {
        check_schema1_migration(&record)?;
    }

    /// **Validates: Requirements 21.1, 21.2, 21.3, 21.4, 21.5**
    #[test]
    fn declined_schema_1_migration_has_no_read_write_path(record in schema1_record()) {
        check_declined_migration_is_read_only(&record)?;
    }
}
