// Feature: probe-workbench, Property 17: Argument-list preservation
//! Property 17: Argument-list preservation.
//!
//! **Validates: Requirements 2.2**
//!
//! Every allowlisted command builder must pass each generated repository,
//! Probe, session-log, `Game_Launch`, and folder value as exactly one argument
//! vector element. Generated values include spaces, apostrophes, double
//! quotes, shell metacharacters, Unicode, and empty strings. The full vector is
//! compared, so splitting, quoting, shell joining, or dropping an empty value
//! fails the property. Every constructed form is also checked against the
//! fixed PowerShell, pyMHF, or Explorer entry point and the allowlisted task
//! names; there is no arbitrary executable or command-string form.

use iss_logic::workbench_runner::{
    AllowlistedCommand, DevTask, EXPLORER_EXE, GameLaunchSpec, POWERSHELL_7_X64, build_arguments,
    build_command,
};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;

const CASES: u32 = 256;

/// Characters that must survive argument construction without shell parsing.
fn argument_char() -> impl Strategy<Value = char> {
    prop::sample::select(vec![
        'a', 'b', 'Z', '0', '9', ' ', '\'', '"', '\\', '/', ':', ';', '&', '|', '$', '`', '%', '^',
        '*', '?', '<', '>', '(', ')', '[', ']', '{', '}', '!', '#', '~', '+', '=', ',', '.', '-',
        '_', '\t', 'é', 'ü', 'ß', '漢', '字', 'ж', 'م', '🎮',
    ])
}

/// Arbitrary argument text, including the empty string.
fn argument_text() -> impl Strategy<Value = String> {
    prop_oneof![
        prop::collection::vec(argument_char(), 0..48).prop_map(|chars| chars.into_iter().collect()),
        prop::sample::select(vec![
            String::new(),
            "No Man's Sky".to_owned(),
            "O'Brien \"Quoted\"".to_owned(),
            "  leading and trailing  ".to_owned(),
            "屏幕 截图 🎮".to_owned(),
            "a&b|c;d$e`f".to_owned(),
        ]),
    ]
}

/// A path-shaped argument. The explicit empty case covers an omitted value
/// without allowing the builder to turn it into a joined command line.
fn path_argument() -> impl Strategy<Value = String> {
    prop_oneof![
        Just(String::new()),
        (
            argument_text(),
            prop::collection::vec(argument_text(), 0..4),
            prop::sample::select(vec!["\\", "/"]),
        )
            .prop_map(|(first, rest, separator)| {
                let mut parts = Vec::with_capacity(1 + rest.len());
                parts.push(first);
                parts.extend(rest);
                format!("C:{separator}{}", parts.join(separator))
            }),
        argument_text(),
    ]
}

/// A repository root with a known Windows separator, including the empty root
/// accepted by the pure builder.
fn repo_root() -> impl Strategy<Value = String> {
    prop_oneof![
        Just(String::new()),
        (
            argument_text(),
            prop::collection::vec(argument_text(), 1..4),
        )
            .prop_map(|(first, rest)| {
                let mut parts = Vec::with_capacity(1 + rest.len());
                parts.push(first);
                parts.extend(rest);
                format!("C:\\{}", parts.join("\\"))
            }),
    ]
}

/// The runner-produced pyMHF executable shape, with a generated repository
/// path that still exercises spaces, quotes, apostrophes, and Unicode.
fn pymhf_executable() -> impl Strategy<Value = String> {
    (
        argument_text(),
        prop::collection::vec(argument_text(), 1..3),
    )
        .prop_map(|(first, rest)| {
            let mut parts = vec!["C:\\".to_owned(), first];
            parts.extend(rest);
            parts.push("probes\\.venv\\Scripts\\pymhf.exe".to_owned());
            parts.join("")
        })
}

/// Independent expectation for the repository's `tools/dev.ps1` argument.
fn expected_dev_script(repo_root: &str) -> String {
    if repo_root.is_empty() {
        "tools\\dev.ps1".to_owned()
    } else if repo_root.ends_with(['/', '\\']) {
        format!("{repo_root}tools\\dev.ps1")
    } else {
        format!("{repo_root}\\tools\\dev.ps1")
    }
}

/// Checks the fixed PowerShell prefix and the exact task arguments, then
/// checks every public command-builder form against the same vector.
fn check_dev_command(
    command: &AllowlistedCommand,
    repo_root: &str,
    expected_task: &str,
    expected_task_arguments: &[String],
) -> Result<(), TestCaseError> {
    prop_assert!(matches!(
        expected_task,
        "check" | "test-probes" | "probe-run" | "probe-check" | "echo-args"
    ));
    prop_assert_eq!(command.executable(), POWERSHELL_7_X64);
    prop_assert_eq!(command.task_name(), Some(expected_task));

    let mut expected = vec![
        "-NoLogo".to_owned(),
        "-NoProfile".to_owned(),
        "-NonInteractive".to_owned(),
        "-ExecutionPolicy".to_owned(),
        "Bypass".to_owned(),
        "-File".to_owned(),
        expected_dev_script(repo_root),
        expected_task.to_owned(),
    ];
    expected.extend_from_slice(expected_task_arguments);

    let arguments = command.arguments(repo_root);
    prop_assert_eq!(&arguments, &expected);
    prop_assert_eq!(command.args(repo_root), arguments.clone());
    prop_assert_eq!(command.task_arguments(), expected_task_arguments);

    let mut expected_argv = vec![POWERSHELL_7_X64.to_owned()];
    expected_argv.extend(expected);
    prop_assert_eq!(command.argv(repo_root), expected_argv.clone());
    prop_assert_eq!(build_arguments(command, repo_root), arguments);
    prop_assert_eq!(build_command(command, repo_root), expected_argv);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 2.2**
    #[test]
    fn dev_task_builders_preserve_every_argument_and_only_allowlisted_tasks(
        repo_root in repo_root(),
        probe in argument_text(),
        session_log in path_argument(),
        echo_arguments in prop::collection::vec(argument_text(), 0..10),
        allow_build_mismatch in any::<bool>(),
        dry_run in any::<bool>(),
    ) {
        // Each user-supplied value is expected at its own position. Empty
        // values are expected to remain present rather than disappear.
        let mut expected_probe = vec![
            "-Probes".to_owned(),
            probe.clone(),
            "-ResultJson".to_owned(),
        ];
        if allow_build_mismatch {
            expected_probe.push("-AllowBuildMismatch".to_owned());
        }
        if dry_run {
            expected_probe.push("-DryRun".to_owned());
        }

        let probe_task = DevTask::ProbeRun {
            probe: probe.clone(),
            allow_build_mismatch,
            dry_run,
        };
        prop_assert_eq!(probe_task.arguments(), expected_probe.clone());
        prop_assert_eq!(probe_task.name(), "probe-run");
        check_dev_command(
            &probe_task.allowlisted(),
            &repo_root,
            "probe-run",
            &expected_probe,
        )?;

        let expected_check = vec![session_log.clone(), "--format".to_owned(), "json".to_owned()];
        let check_task = DevTask::ProbeCheck {
            session_log: session_log.clone(),
        };
        prop_assert_eq!(check_task.arguments(), expected_check.clone());
        check_dev_command(
            &check_task.allowlisted(),
            &repo_root,
            "probe-check",
            &expected_check,
        )?;

        let echo_task = DevTask::EchoArgs {
            arguments: echo_arguments.clone(),
        };
        prop_assert_eq!(echo_task.arguments(), echo_arguments.clone());
        check_dev_command(
            &echo_task.allowlisted(),
            &repo_root,
            "echo-args",
            &echo_arguments,
        )?;

        check_dev_command(&AllowlistedCommand::Check, &repo_root, "check", &[])?;
        check_dev_command(
            &AllowlistedCommand::TestProbes,
            &repo_root,
            "test-probes",
            &[],
        )?;
    }

    /// **Validates: Requirements 2.2**
    #[test]
    fn game_launch_and_folder_builders_preserve_arguments_without_a_shell(
        pymhf_exe in pymhf_executable(),
        launch_arguments in prop::collection::vec(path_argument(), 0..8),
        path_prefix in path_argument(),
        user_step in argument_text(),
        reason in prop::option::of(argument_text()),
        available in any::<bool>(),
        folder in path_argument(),
    ) {
        let launch = GameLaunchSpec {
            available,
            pymhf_exe: pymhf_exe.clone(),
            args: launch_arguments.clone(),
            path_prefix,
            user_step,
            reason,
        };
        let command = AllowlistedCommand::GameLaunch(launch);
        let mut expected_argv = vec![pymhf_exe.clone()];
        expected_argv.extend(launch_arguments.clone());

        // Game_Launch uses the runner-produced pyMHF entry point and exact
        // argument vector. It is not a general-purpose executable variant.
        prop_assert!(command.executable().ends_with("pymhf.exe"));
        prop_assert_eq!(command.task_name(), None);
        prop_assert_eq!(command.task_arguments(), launch_arguments.clone());
        prop_assert_eq!(command.arguments("ignored repository"), launch_arguments.clone());
        prop_assert_eq!(command.argv("ignored repository"), expected_argv.clone());
        prop_assert_eq!(
            build_arguments(&command, "ignored repository"),
            launch_arguments
        );
        prop_assert_eq!(build_command(&command, "ignored repository"), expected_argv);

        let command = AllowlistedCommand::OpenFolder {
            folder: folder.clone(),
        };
        let expected_argv = vec![EXPLORER_EXE.to_owned(), folder.clone()];
        prop_assert_eq!(command.executable(), EXPLORER_EXE);
        prop_assert_eq!(command.task_name(), None);
        prop_assert_eq!(command.task_arguments(), vec![folder.clone()]);
        prop_assert_eq!(command.arguments("ignored repository"), vec![folder.clone()]);
        prop_assert_eq!(command.argv("ignored repository"), expected_argv.clone());
        prop_assert_eq!(
            build_arguments(&command, "ignored repository"),
            vec![folder]
        );
        prop_assert_eq!(
            build_command(&command, "ignored repository"),
            expected_argv
        );
    }
}
