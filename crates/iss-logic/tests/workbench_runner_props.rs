// Feature: probe-workbench, Property 2: Runner line round trip and prefix isolation
//! Property 2: Runner line round trip and prefix isolation.
//!
//! **Validates: Requirements 6.1, 6.2, 6.4, 6.10**
//!
//! Generated `RunnerResult` and `RunnerEvent` values carry path and argument
//! strings containing spaces, apostrophes, and non-ASCII text. Serializing one
//! behind the exact `ISS-PROBE-RUN-JSON ` prefix and parsing the line must
//! reproduce the value exactly, including every path. Human-readable runner
//! lines, the final `DONE rc=<n>` line, near-miss prefixes, malformed JSON,
//! and prefixed JSON of the wrong shape must all return `None`, while a mixed
//! stdout stream yields exactly its prefixed lines.

use iss_logic::workbench_runner::{
    GameLaunchSpec, RUNNER_EVENT_SCHEMA, RUNNER_JSON_PREFIX, RUNNER_RESULT_SCHEMA, RunnerEvent,
    RunnerFailureCode, RunnerLine, RunnerResult, parse_runner_line,
};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;

const CASES: u32 = 256;

/// Characters that occur in Windows paths, shell text, and non-ASCII names.
fn path_char() -> impl Strategy<Value = char> {
    prop::sample::select(vec![
        'a', 'b', 'Z', '0', '9', ' ', '\'', '\\', '/', ':', '-', '.', '_', '(', ')', '[', ']', '&',
        '$', '#', '!', 'é', 'ü', '漢', '字', 'ж', 'م', '🎮',
    ])
}

fn text() -> impl Strategy<Value = String> {
    prop::collection::vec(path_char(), 0..32).prop_map(|chars| chars.into_iter().collect())
}

/// Every generated path includes at least one space, apostrophe, or non-ASCII
/// component so the preservation checks always exercise those cases.
fn tricky_component() -> impl Strategy<Value = String> {
    prop::sample::select(vec![
        "No Man's Sky".to_owned(),
        "O'Clock".to_owned(),
        "屏幕 截图".to_owned(),
        "проба".to_owned(),
        "🎮 shots".to_owned(),
        "it's a 'test'".to_owned(),
    ])
}

fn path() -> impl Strategy<Value = String> {
    (
        tricky_component(),
        prop::collection::vec(text(), 0..3),
        prop::sample::select(vec!["\\", "/"]),
    )
        .prop_map(|(first, rest, separator)| {
            let mut parts = Vec::with_capacity(1 + rest.len());
            parts.push(first);
            parts.extend(rest);
            format!("C:{separator}{}", parts.join(separator))
        })
}

fn argument() -> impl Strategy<Value = String> {
    prop_oneof![tricky_component(), text(), path()]
}

fn probe_name() -> impl Strategy<Value = String> {
    prop::sample::select(vec![
        "inventory_layout".to_owned(),
        "reach_watch".to_owned(),
        "take_trace".to_owned(),
        "picker_scroll".to_owned(),
        "item_names".to_owned(),
        "entry_points".to_owned(),
    ])
}

fn failure_code() -> impl Strategy<Value = RunnerFailureCode> {
    prop::sample::select(RunnerFailureCode::ALL.to_vec())
}

fn game_launch() -> impl Strategy<Value = GameLaunchSpec> {
    (
        any::<bool>(),
        path(),
        prop::collection::vec(argument(), 0..4),
        path(),
        text(),
        prop::option::of(text()),
    )
        .prop_map(
            |(available, pymhf_exe, args, path_prefix, user_step, reason)| GameLaunchSpec {
                available,
                pymhf_exe,
                args,
                path_prefix,
                user_step,
                reason,
            },
        )
}

fn runner_result() -> impl Strategy<Value = RunnerResult> {
    let identity = (
        text(),
        any::<bool>(),
        any::<i32>(),
        any::<bool>(),
        prop::option::of(failure_code()),
        prop::option::of(text()),
    );
    let build = (
        prop::option::of(text()),
        prop::option::of(text()),
        any::<bool>(),
        any::<bool>(),
    );
    let session = (
        prop::collection::vec(probe_name(), 0..3),
        prop::option::of(text()),
        prop::option::of(path()),
        prop::option::of(path()),
        prop::option::of(path()),
        prop::option::of(game_launch()),
    );

    (identity, build, session).prop_map(
        |(
            (stage, success, exit_code, dry_run, failure_code, failure_reason),
            (game_build, nmspy, build_mismatch, allow_build_mismatch),
            (probes, session_id, session_dir, backup_dir, mods_dir, game_launch),
        )| {
            RunnerResult {
                schema: RUNNER_RESULT_SCHEMA,
                stage,
                success,
                exit_code,
                dry_run,
                failure_code,
                failure_reason,
                game_build,
                nmspy,
                build_mismatch,
                allow_build_mismatch,
                probes,
                session_id,
                session_dir,
                backup_dir,
                mods_dir,
                game_launch,
            }
        },
    )
}

fn runner_event() -> impl Strategy<Value = RunnerEvent> {
    (text(), any::<bool>(), prop::option::of(failure_code())).prop_map(
        |(stage, success, failure_code)| RunnerEvent {
            schema: RUNNER_EVENT_SCHEMA,
            stage,
            success,
            failure_code,
        },
    )
}

fn human_line() -> impl Strategy<Value = String> {
    prop_oneof![
        text().prop_map(|text| format!("[doctor] {text}")),
        text().prop_map(|text| format!("USER STEP: {text}")),
        text().prop_map(|text| format!("=== {text} ===")),
        (0_u8..20).prop_map(|code| format!("DONE rc={code}")),
        Just(String::new()),
    ]
}

#[derive(Debug, Clone)]
enum StreamEntry {
    Human(String),
    Result(Box<RunnerResult>),
    Event(RunnerEvent),
}

fn stream_entry() -> impl Strategy<Value = StreamEntry> {
    prop_oneof![
        human_line().prop_map(StreamEntry::Human),
        runner_result().prop_map(|result| StreamEntry::Result(Box::new(result))),
        runner_event().prop_map(StreamEntry::Event),
    ]
}

/// Builds a near-miss prefix that never starts with the exact prefix.
fn wrong_prefix_line(json: &str, variant: u8) -> String {
    match variant % 7 {
        0 => format!(" {RUNNER_JSON_PREFIX}{json}"),
        1 => format!("{}{json}", RUNNER_JSON_PREFIX.to_ascii_lowercase()),
        2 => format!("{}{json}", RUNNER_JSON_PREFIX.trim_end()),
        3 => format!("X{RUNNER_JSON_PREFIX}{json}"),
        4 => format!("{}{json}", RUNNER_JSON_PREFIX.replace(' ', "_")),
        5 => format!("{}:{json}", RUNNER_JSON_PREFIX.trim_end()),
        _ => format!("\t{RUNNER_JSON_PREFIX}{json}"),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 6.1, 6.2, 6.4, 6.10**
    #[test]
    fn runner_result_round_trip_preserves_every_path(
        result in runner_result(),
        event in runner_event(),
    ) {
        let result_line = format!(
            "{RUNNER_JSON_PREFIX}{}",
            serde_json::to_string(&result).expect("Runner_Result serializes")
        );
        let Some(RunnerLine::Result(decoded)) = parse_runner_line(&result_line) else {
            return Err(TestCaseError::fail("prefixed Runner_Result did not parse as a result"));
        };
        prop_assert_eq!(&decoded, &result);
        prop_assert_eq!(&decoded.session_id, &result.session_id);
        prop_assert_eq!(&decoded.session_dir, &result.session_dir);
        prop_assert_eq!(&decoded.backup_dir, &result.backup_dir);
        prop_assert_eq!(&decoded.mods_dir, &result.mods_dir);
        if let (Some(actual), Some(expected)) = (&decoded.game_launch, &result.game_launch) {
            prop_assert_eq!(&actual.pymhf_exe, &expected.pymhf_exe);
            prop_assert_eq!(&actual.args, &expected.args);
            prop_assert_eq!(&actual.path_prefix, &expected.path_prefix);
            prop_assert_eq!(&actual.user_step, &expected.user_step);
        }

        let event_line = format!(
            "{RUNNER_JSON_PREFIX}{}",
            serde_json::to_string(&event).expect("Runner_Event serializes")
        );
        prop_assert_eq!(
            parse_runner_line(&event_line),
            Some(RunnerLine::Event(event))
        );
    }

    /// **Validates: Requirements 6.1, 6.2, 6.4, 6.10**
    #[test]
    fn only_the_exact_prefix_is_decoded(result in runner_result(), variant in 0_u8..7) {
        let json = serde_json::to_string(&result).expect("Runner_Result serializes");
        let line = wrong_prefix_line(&json, variant);
        prop_assert!(!line.starts_with(RUNNER_JSON_PREFIX));
        prop_assert_eq!(parse_runner_line(&line), None);
    }

    /// **Validates: Requirements 6.1, 6.2, 6.4, 6.10**
    #[test]
    fn malformed_prefixed_json_is_rejected(
        result in runner_result(),
        event in runner_event(),
        garbage in text(),
    ) {
        prop_assume!(!garbage.trim().is_empty());
        let result_json =
            serde_json::to_string(&result).expect("Runner_Result serializes");
        let event_json = serde_json::to_string(&event).expect("Runner_Event serializes");

        for json in [result_json, event_json] {
            let mut truncated = json.clone();
            truncated.pop();
            prop_assert_eq!(
                parse_runner_line(&format!("{RUNNER_JSON_PREFIX}{truncated}")),
                None
            );
            prop_assert_eq!(
                parse_runner_line(&format!("{RUNNER_JSON_PREFIX}{json}{garbage}")),
                None
            );
        }

        // Valid JSON with the wrong shape is not a runner line either.
        prop_assert_eq!(
            parse_runner_line(&format!("{RUNNER_JSON_PREFIX}{{}}")),
            None
        );
        prop_assert_eq!(
            parse_runner_line(&format!(
                "{RUNNER_JSON_PREFIX}{{\"schema\":1,\"stage\":\"doctor\",\"success\":true,\"failure_code\":null,\"extra\":1}}"
            )),
            None
        );
        prop_assert_eq!(parse_runner_line(RUNNER_JSON_PREFIX), None);
    }

    /// **Validates: Requirements 6.1, 6.2, 6.4, 6.10**
    #[test]
    fn non_prefixed_human_and_done_lines_return_none(
        line in prop_oneof![human_line(), any::<String>()],
    ) {
        prop_assume!(!line.starts_with(RUNNER_JSON_PREFIX));
        prop_assert_eq!(parse_runner_line(&line), None);
    }

    /// **Validates: Requirements 6.1, 6.2, 6.4, 6.10**
    #[test]
    fn mixed_stdout_decodes_only_prefixed_lines(
        entries in prop::collection::vec(stream_entry(), 0..12),
        rc in 0_u8..20,
    ) {
        let mut prefixed = 0_usize;
        for entry in &entries {
            match entry {
                StreamEntry::Human(line) => {
                    prop_assert!(!line.starts_with(RUNNER_JSON_PREFIX));
                    prop_assert_eq!(parse_runner_line(line), None);
                }
                StreamEntry::Result(result) => {
                    let line = format!(
                        "{RUNNER_JSON_PREFIX}{}",
                        serde_json::to_string(result).expect("Runner_Result serializes")
                    );
                    prop_assert_eq!(
                        parse_runner_line(&line),
                        Some(RunnerLine::Result((**result).clone()))
                    );
                    prefixed += 1;
                }
                StreamEntry::Event(event) => {
                    let line = format!(
                        "{RUNNER_JSON_PREFIX}{}",
                        serde_json::to_string(event).expect("Runner_Event serializes")
                    );
                    prop_assert_eq!(
                        parse_runner_line(&line),
                        Some(RunnerLine::Event(event.clone()))
                    );
                    prefixed += 1;
                }
            }
        }

        let done = format!("DONE rc={rc}");
        prop_assert!(done.starts_with("DONE rc="));
        prop_assert_eq!(parse_runner_line(&done), None);
        prop_assert_eq!(
            prefixed,
            entries
                .iter()
                .filter(|entry| !matches!(entry, StreamEntry::Human(_)))
                .count()
        );
    }
}
