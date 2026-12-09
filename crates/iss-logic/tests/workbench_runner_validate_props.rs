// Feature: probe-workbench, Property 3: Runner result validation and attach rejection
//! Property 3: Runner result validation and attach rejection.
//!
//! **Validates: Requirements 6.6, 7.5, 7.6, 7.7**
//!
//! A real `Runner_Result` may be attached only when it is internally
//! successful, names a valid session id whose direct child directory it
//! reports beneath the configured output root, and carries a `Game_Launch`
//! specification. Failed, malformed, and exit-code-inconsistent results never
//! attach. Every rejection carries the expected and observed session id and
//! directory, including when paths contain spaces and apostrophes.

use iss_logic::workbench_runner::{
    GameLaunchSpec, RUNNER_JSON_PREFIX, RUNNER_RESULT_SCHEMA, RunnerFailureCode, RunnerRejection,
    RunnerRejectionReason, RunnerResult, parse_runner_line, validate_result,
};
use proptest::prelude::*;

const CASES: u32 = 256;

#[derive(Debug, Clone)]
struct Fixture {
    output_root: String,
    session_id: String,
    result: RunnerResult,
}

fn separator_for(path: &str) -> &'static str {
    if path.contains('/') && !path.contains('\\') {
        "/"
    } else {
        "\\"
    }
}

fn direct_child(parent: &str, child: &str) -> String {
    format!("{parent}{}{child}", separator_for(parent))
}

fn descendant(root: &str, components: &[&str]) -> String {
    components.iter().fold(root.to_owned(), |path, component| {
        direct_child(&path, component)
    })
}

fn path_suffix() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop::sample::select(vec!['a', 'b', 'c', 'X', 'Y', 'Z', '0', '1', '2', '7', '9']),
        1..10,
    )
    .prop_map(|chars| chars.into_iter().collect())
}

/// Every output root has at least one component containing a space or an
/// apostrophe, and may also contain non-ASCII text.
fn output_root() -> impl Strategy<Value = String> {
    let first = prop::sample::select(vec![
        "No Man's Sky",
        "O'Clock Probes",
        "Probe Output",
        "屏幕 截图",
        "probe's output",
    ]);
    let rest = prop::sample::select(vec![
        "probes",
        "output",
        "user's runs",
        "session files",
        "данные",
    ]);
    let separator = prop::sample::select(vec!["\\", "/"]);
    (first, prop::collection::vec(rest, 0..3), separator).prop_map(|(first, rest, separator)| {
        let mut components = Vec::with_capacity(1 + rest.len());
        components.push(first);
        components.extend(rest);
        format!("C:{separator}{}", components.join(separator))
    })
}

/// A valid one-component session id that always includes a space and an
/// apostrophe. The nonempty alphanumeric suffix prevents trailing spaces.
fn session_id() -> impl Strategy<Value = String> {
    let stem = prop::sample::select(vec![
        "20261208T120000Z-3fa2",
        "inventory run",
        "O'Clock",
        "测试",
    ]);
    (stem, path_suffix()).prop_map(|(stem, suffix)| format!("session '{stem}' {suffix}"))
}

fn probe() -> impl Strategy<Value = String> {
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

fn failure_code() -> impl Strategy<Value = RunnerFailureCode> {
    prop::sample::select(RunnerFailureCode::ALL.to_vec())
}

fn valid_fixture() -> impl Strategy<Value = Fixture> {
    (output_root(), session_id(), probe(), any::<bool>()).prop_map(
        |(output_root, session_id, probe, launch_available)| {
            let session_dir = direct_child(&output_root, &session_id);
            let mods_dir = descendant(&session_dir, &["mods"]);
            let pymhf_exe = descendant(&output_root, &["probes", ".venv", "Scripts", "pymhf.exe"]);
            let path_prefix = descendant(&output_root, &["probes", ".venv", "Scripts"]);
            let user_step = format!("& '{pymhf_exe}' run '{mods_dir}'");
            let backup_dir = descendant(
                &output_root,
                &["backup 'evidence'", &format!("NMS-{session_id}")],
            );
            let game_launch = GameLaunchSpec {
                available: launch_available,
                pymhf_exe,
                args: vec!["run".to_owned(), mods_dir.clone()],
                path_prefix,
                user_step,
                reason: if launch_available {
                    None
                } else {
                    Some("pymhf.exe was not found".to_owned())
                },
            };
            let result = RunnerResult {
                schema: RUNNER_RESULT_SCHEMA,
                stage: "ready".to_owned(),
                success: true,
                exit_code: 0,
                dry_run: false,
                failure_code: None,
                failure_reason: None,
                game_build: Some("187408".to_owned()),
                nmspy: Some("187080.0".to_owned()),
                build_mismatch: false,
                allow_build_mismatch: false,
                probes: vec![probe],
                session_id: Some(session_id.clone()),
                session_dir: Some(session_dir),
                backup_dir: Some(backup_dir),
                mods_dir: Some(mods_dir),
                game_launch: Some(game_launch),
            };
            Fixture {
                output_root,
                session_id,
                result,
            }
        },
    )
}

fn nonzero_exit_code() -> impl Strategy<Value = i32> {
    any::<i32>().prop_filter("exit code must be nonzero", |code| *code != 0)
}

fn final_path_component(path: &str) -> Option<String> {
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

/// Every rejection must carry both the expected identity derived from the
/// result's session id and output root, and the observed values exactly as the
/// runner reported them.
fn assert_rejection_identity(
    result: &RunnerResult,
    output_root: &str,
    rejection: &RunnerRejection,
) {
    assert_eq!(
        rejection.expected_session_id, result.session_id,
        "expected session id"
    );
    assert_eq!(
        rejection.expected_session_dir,
        result
            .session_id
            .as_deref()
            .map(|session_id| direct_child(output_root, session_id)),
        "expected session directory"
    );
    assert_eq!(
        rejection.observed_session_dir, result.session_dir,
        "observed session directory"
    );
    assert_eq!(
        rejection.observed_session_id,
        result.session_dir.as_deref().and_then(final_path_component),
        "observed session id"
    );
}

fn malformed_runner_json(json: &str, variant: u8) -> String {
    match variant % 5 {
        0 => {
            let mut truncated = json.to_owned();
            truncated.pop();
            truncated
        }
        1 => format!("{json} trailing garbage"),
        2 => {
            let mut value: serde_json::Value =
                serde_json::from_str(json).expect("generated result is JSON");
            value
                .as_object_mut()
                .expect("result is an object")
                .remove("probes");
            serde_json::to_string(&value).expect("mutated value serializes")
        }
        3 => json.replacen("\"exit_code\":0", "\"exit_code\":\"zero\"", 1),
        _ => "{}".to_owned(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 6.6, 7.5, 7.6, 7.7**
    #[test]
    fn successful_result_attaches_with_exact_paths(fixture in valid_fixture()) {
        let plan = validate_result(&fixture.result, &fixture.output_root)
            .expect("successful direct-child result must attach");

        prop_assert_eq!(&plan.session_id, &fixture.session_id);
        prop_assert_eq!(
            &plan.session_dir,
            &fixture
                .result
                .session_dir
                .clone()
                .expect("generated session directory")
        );
        prop_assert_eq!(
            &plan.session_dir,
            &direct_child(&fixture.output_root, &fixture.session_id)
        );
        prop_assert_eq!(&plan.backup_dir, &fixture.result.backup_dir);
        prop_assert_eq!(&plan.mods_dir, &fixture.result.mods_dir);
        prop_assert_eq!(
            &plan.game_launch,
            fixture.result.game_launch.as_ref().expect("generated launch")
        );

        // An unavailable launch is still present in a valid Runner_Result; the
        // Game_Launch prechecks handle it later.
        prop_assert_eq!(
            plan.game_launch.available,
            fixture
                .result
                .game_launch
                .as_ref()
                .expect("generated launch")
                .available
        );
    }

    /// **Validates: Requirements 6.6, 7.5, 7.6, 7.7**
    #[test]
    fn malformed_runner_results_cannot_be_parsed_or_attached(
        fixture in valid_fixture(),
        variant in 0_u8..5,
    ) {
        let json = serde_json::to_string(&fixture.result)
            .expect("generated Runner_Result serializes");
        let malformed = malformed_runner_json(&json, variant);
        let line = format!("{RUNNER_JSON_PREFIX}{malformed}");

        prop_assert!(serde_json::from_str::<RunnerResult>(&malformed).is_err());
        prop_assert_eq!(parse_runner_line(&line), None);
    }

    /// **Validates: Requirements 6.6, 7.5, 7.6, 7.7**
    #[test]
    fn failed_result_never_attaches(
        fixture in valid_fixture(),
        exit_code in any::<i32>(),
        failure_code in failure_code(),
    ) {
        let mut result = fixture.result;
        result.success = false;
        result.exit_code = exit_code;
        result.failure_code = Some(failure_code);
        result.failure_reason = Some("gate failed".to_owned());

        let rejection = validate_result(&result, &fixture.output_root)
            .expect_err("a failed Runner_Result must not attach");

        prop_assert_eq!(rejection.reason, RunnerRejectionReason::UnsuccessfulResult);
        assert_rejection_identity(&result, &fixture.output_root, &rejection);
    }

    /// **Validates: Requirements 6.6, 7.5, 7.6, 7.7**
    #[test]
    fn successful_flag_with_a_nonzero_exit_code_never_attaches(
        fixture in valid_fixture(),
        exit_code in nonzero_exit_code(),
    ) {
        let mut result = fixture.result;
        result.success = true;
        result.exit_code = exit_code;

        let rejection = validate_result(&result, &fixture.output_root)
            .expect_err("success=true with a nonzero exit code is inconsistent");

        prop_assert_eq!(rejection.reason, RunnerRejectionReason::UnsuccessfulResult);
        assert_rejection_identity(&result, &fixture.output_root, &rejection);
    }

    /// **Validates: Requirements 6.6, 7.5, 7.6, 7.7**
    #[test]
    fn missing_session_identity_never_attaches(
        fixture in valid_fixture(),
        remove_session_id in any::<bool>(),
    ) {
        let mut result = fixture.result;
        let expected_reason = if remove_session_id {
            result.session_id = None;
            RunnerRejectionReason::MissingSessionId
        } else {
            result.session_dir = None;
            RunnerRejectionReason::MissingSessionDirectory
        };

        let rejection = validate_result(&result, &fixture.output_root)
            .expect_err("missing session identity must not attach");

        prop_assert_eq!(rejection.reason, expected_reason);
        assert_rejection_identity(&result, &fixture.output_root, &rejection);
    }

    /// **Validates: Requirements 6.6, 7.5, 7.6, 7.7**
    #[test]
    fn missing_launch_spec_never_attaches(fixture in valid_fixture()) {
        let mut result = fixture.result;
        result.game_launch = None;

        let rejection = validate_result(&result, &fixture.output_root)
            .expect_err("a result without a Game_Launch spec must not attach");

        prop_assert_eq!(rejection.reason, RunnerRejectionReason::MissingGameLaunch);
        assert_rejection_identity(&result, &fixture.output_root, &rejection);
    }

    /// **Validates: Requirements 6.6, 7.5, 7.6, 7.7**
    #[test]
    fn non_direct_child_and_mismatched_directories_never_attach(
        fixture in valid_fixture(),
        variant in 0_u8..4,
    ) {
        let mut result = fixture.result;
        let root = &fixture.output_root;
        let id = &fixture.session_id;
        let direct = direct_child(root, id);

        result.session_dir = Some(match variant {
            // A direct child whose name differs from the result session id.
            0 => direct_child(root, &format!("{id}-other")),
            // A grandchild of the output root.
            1 => direct_child(&direct, "nested child"),
            // The correct directory name under a different output root.
            2 => {
                let other_root = direct_child(root, "relocated output");
                direct_child(&other_root, id)
            }
            // The output root itself is not its own child.
            _ => root.clone(),
        });

        let rejection = validate_result(&result, root)
            .expect_err("the Session_Directory must be the named direct child");

        prop_assert_eq!(
            rejection.reason,
            RunnerRejectionReason::SessionDirectoryMismatch
        );
        assert_rejection_identity(&result, root, &rejection);
    }

    /// **Validates: Requirements 6.6, 7.5, 7.6, 7.7**
    #[test]
    fn malformed_session_ids_never_attach(fixture in valid_fixture(), invalid in invalid_session_id()) {
        let mut result = fixture.result;
        result.session_id = Some(invalid);

        let rejection = validate_result(&result, &fixture.output_root)
            .expect_err("an unsafe session id must not attach");

        prop_assert_eq!(rejection.reason, RunnerRejectionReason::InvalidSessionId);
        assert_rejection_identity(&result, &fixture.output_root, &rejection);
    }
}

fn invalid_session_id() -> impl Strategy<Value = String> {
    prop::sample::select(vec![
        String::new(),
        ".".to_owned(),
        "..".to_owned(),
        "bad/session".to_owned(),
        "bad\\session".to_owned(),
        "bad:session".to_owned(),
        "CON".to_owned(),
        "trailing.".to_owned(),
        "trailing ".to_owned(),
        "line\nfeed".to_owned(),
    ])
}
