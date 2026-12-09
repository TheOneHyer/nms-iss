// Feature: probe-workbench, Property 16: Workbench state authorization and settings round trip
//! Property 16: Workbench state authorization and settings round trip.
//!
//! **Validates: Requirements 20.2, 20.3, 20.4**
//!
//! Valid settings cover every theme, text-size step, spacing, log-viewer
//! choice, and screenshot-source entry. Serialization and parsing must
//! reproduce the same value. Mutated JSON and non-JSON input must use the
//! complete defaults, report an error, and leave the input untouched.
//!
//! Candidate state paths exercise ordinary in-state files, paths outside the
//! state directory, traversal, sibling-prefix escapes, protected roots and
//! protected name patterns, reparse-point ancestors, unrelated reparse
//! points, and malformed relative paths. Exactly the confined, non-protected,
//! non-reparse destinations may be authorized. Every refusal carries a failed
//! check, a reason, and a remediation.

use iss_logic::workbench_state::{
    LogPlacement, LogViewerSettings, SETTINGS_SCHEMA, ScreenshotSourceKind, Spacing,
    StatePathCheck, StatePathPolicy, WorkbenchSettings,
};
use iss_logic::workbench_theme::Theme;
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;
use serde_json::{Value, json};

const CASES: u32 = 256;
const REPO: &str = r"C:\Repos\O'Brien ISS";
const STATE: &str = r"C:\Repos\O'Brien ISS\.iss\workbench";
const ISS: &str = r"C:\Repos\O'Brien ISS\.iss";
const SETTINGS: &str = r"C:\Repos\O'Brien ISS\.iss\workbench\settings.json";
const PROTECTED_ROOT: &str = r"C:\Repos\O'Brien ISS\.iss\workbench\protected-root";
const UNRELATED_REPARSE: &str = r"C:\Repos\O'Brien ISS\other-link";

fn any_theme() -> impl Strategy<Value = Theme> {
    prop::sample::select(Theme::ALL.to_vec())
}

fn any_spacing() -> impl Strategy<Value = Spacing> {
    prop::sample::select(Spacing::ALL.to_vec())
}

fn any_placement() -> impl Strategy<Value = LogPlacement> {
    prop::sample::select(LogPlacement::ALL.to_vec())
}

fn any_source_kind() -> impl Strategy<Value = ScreenshotSourceKind> {
    prop::sample::select(vec![
        ScreenshotSourceKind::Steam,
        ScreenshotSourceKind::WindowsScreenshots,
        ScreenshotSourceKind::Captures,
        ScreenshotSourceKind::UserFolder,
    ])
}

fn screenshot_source() -> impl Strategy<Value = iss_logic::workbench_state::ScreenshotSourceSetting>
{
    (
        "[A-Za-z0-9]",
        "[A-Za-z0-9 _.'/\\:-]{0,47}",
        any::<bool>(),
        any_source_kind(),
    )
        .prop_map(|(first, rest, enabled, kind)| {
            iss_logic::workbench_state::ScreenshotSourceSetting {
                path: format!("C:\\Captures\\{first}{rest}"),
                enabled,
                kind,
            }
        })
}

fn settings() -> impl Strategy<Value = WorkbenchSettings> {
    (
        any_theme(),
        (10_u16..=20).prop_map(|step| step * 10),
        any_spacing(),
        any_placement(),
        10_u16..=100,
        prop::collection::vec(screenshot_source(), 0..5),
    )
        .prop_map(
            |(theme, text_size_percent, spacing, placement, size_percent, screenshot_sources)| {
                WorkbenchSettings {
                    schema: SETTINGS_SCHEMA,
                    theme,
                    text_size_percent,
                    spacing,
                    log_viewer: LogViewerSettings {
                        placement,
                        size_percent,
                    },
                    screenshot_sources,
                }
            },
        )
}

#[derive(Debug, Clone)]
enum Mutation {
    UnsupportedSchema(u32),
    TextSize(u16),
    LogSize(u16),
    UnknownField,
    EmptySourcePath,
    UnknownTheme,
    WrongType,
}

fn mutation() -> impl Strategy<Value = Mutation> {
    prop_oneof![
        (2_u32..1_000).prop_map(Mutation::UnsupportedSchema),
        any::<u16>()
            .prop_filter("text-size step must be invalid", |percent| {
                !WorkbenchSettings::is_valid_text_size_percent(*percent)
            })
            .prop_map(Mutation::TextSize),
        any::<u16>()
            .prop_filter("log size must be invalid", |percent| {
                !(10..=100).contains(percent)
            })
            .prop_map(Mutation::LogSize),
        Just(Mutation::UnknownField),
        Just(Mutation::EmptySourcePath),
        Just(Mutation::UnknownTheme),
        Just(Mutation::WrongType),
    ]
}

fn apply_mutation(mut value: Value, mutation: &Mutation) -> Value {
    let object = value
        .as_object_mut()
        .expect("serialized WorkbenchSettings is a JSON object");
    match mutation {
        Mutation::UnsupportedSchema(schema) => {
            object.insert("schema".to_owned(), json!(schema));
        }
        Mutation::TextSize(percent) => {
            object.insert("text_size_percent".to_owned(), json!(percent));
        }
        Mutation::LogSize(percent) => {
            object.insert(
                "log_viewer".to_owned(),
                json!({ "placement": "right", "size_percent": percent }),
            );
        }
        Mutation::UnknownField => {
            object.insert("__unknown_setting".to_owned(), json!(true));
        }
        Mutation::EmptySourcePath => {
            object.insert(
                "screenshot_sources".to_owned(),
                json!([{ "path": "", "enabled": true, "kind": "user-folder" }]),
            );
        }
        Mutation::UnknownTheme => {
            object.insert("theme".to_owned(), json!("neon"));
        }
        Mutation::WrongType => {
            object.insert("text_size_percent".to_owned(), json!("150"));
        }
    }
    value
}

/// Guaranteed malformed documents: invalid JSON, a non-object JSON value, or
/// a syntactically valid object that violates one settings invariant.
fn malformed_settings() -> impl Strategy<Value = String> {
    prop_oneof![
        2 => Just(String::new()),
        2 => Just("[]".to_owned()),
        2 => Just("null".to_owned()),
        2 => Just("{ \"theme\": ".to_owned()),
        3 => "[A-Za-z0-9 _.,;:!?()/-]{1,48}",
        8 => (settings(), mutation()).prop_map(|(settings, mutation)| {
            let value = serde_json::to_value(&settings).expect("settings serialize");
            apply_mutation(value, &mutation).to_string()
        }),
    ]
}

/// A safe single path component: non-empty, not a device name, and with no
/// separator, colon, dot segment, control character, or trailing dot/space.
fn safe_component() -> impl Strategy<Value = String> {
    ("[a-z]", "[A-Za-z0-9 _'-]{0,12}")
        .prop_map(|(first, rest)| format!("{first}{rest}x"))
        .prop_filter("not a reserved Windows device name", |component| {
            !matches!(
                component.to_ascii_lowercase().as_str(),
                "con"
                    | "prn"
                    | "aux"
                    | "nul"
                    | "com1"
                    | "com2"
                    | "com3"
                    | "com4"
                    | "com5"
                    | "com6"
                    | "com7"
                    | "com8"
                    | "com9"
                    | "lpt1"
                    | "lpt2"
                    | "lpt3"
                    | "lpt4"
                    | "lpt5"
                    | "lpt6"
                    | "lpt7"
                    | "lpt8"
                    | "lpt9"
            )
        })
}

fn relative_components(min: usize, max: usize) -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec(safe_component(), min..=max)
}

fn join_under(base: &str, components: &[String]) -> String {
    if components.is_empty() {
        base.to_owned()
    } else {
        format!("{base}\\{}", components.join("\\"))
    }
}

fn relative_text(components: &[String]) -> String {
    components.join("/")
}

fn as_strs(values: &[String]) -> Vec<&str> {
    values.iter().map(String::as_str).collect()
}

#[derive(Debug, Clone)]
enum InvalidRelative {
    ReservedDevice,
    TrailingDot,
    TrailingSpace,
    AlternateStream,
    ControlCharacter,
}

fn invalid_relative() -> impl Strategy<Value = InvalidRelative> {
    prop::sample::select(vec![
        InvalidRelative::ReservedDevice,
        InvalidRelative::TrailingDot,
        InvalidRelative::TrailingSpace,
        InvalidRelative::AlternateStream,
        InvalidRelative::ControlCharacter,
    ])
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Expectation {
    Authorized(String),
    Refused(StatePathCheck),
}

#[derive(Debug, Clone)]
struct AuthorizationCase {
    label: String,
    candidate: String,
    reparse_points: Vec<String>,
    expectation: Expectation,
}

fn protected_name() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec!["HelloGames", "No Man's Sky", "NMS-Save-Backups"])
}

fn in_state_case(components: &[String]) -> AuthorizationCase {
    let candidate = join_under(STATE, components);
    let relative = relative_text(components);
    AuthorizationCase {
        label: "in-state file".to_owned(),
        candidate,
        reparse_points: Vec::new(),
        expectation: Expectation::Authorized(relative),
    }
}

fn invalid_relative_case(invalid: &InvalidRelative) -> AuthorizationCase {
    let (label, candidate) = match invalid {
        InvalidRelative::ReservedDevice => {
            ("reserved device relative path", format!(r"{STATE}\NUL"))
        }
        InvalidRelative::TrailingDot => (
            "trailing-dot relative path",
            format!(r"{STATE}\settings.json."),
        ),
        InvalidRelative::TrailingSpace => (
            "trailing-space relative path",
            format!("{STATE}\\settings.json "),
        ),
        InvalidRelative::AlternateStream => (
            "alternate-stream relative path",
            format!(r"{STATE}\settings.json:stream"),
        ),
        InvalidRelative::ControlCharacter => (
            "control-character relative path",
            format!("{STATE}\\settings\u{7}.json"),
        ),
    };
    AuthorizationCase {
        label: label.to_owned(),
        candidate,
        reparse_points: Vec::new(),
        expectation: Expectation::Refused(StatePathCheck::RelativePath),
    }
}

fn authorization_case() -> impl Strategy<Value = AuthorizationCase> {
    prop_oneof![
        8 => relative_components(1, 4).prop_map(|components| in_state_case(&components)),
        2 => relative_components(1, 4).prop_map(|components| {
            let mut case = in_state_case(&components);
            "in-state file with unrelated reparse points".clone_into(&mut case.label);
            case.reparse_points = vec![
                REPO.to_owned(),
                UNRELATED_REPARSE.to_owned(),
                r"D:\Other\linked".to_owned(),
            ];
            case
        }),
        2 => relative_components(1, 4).prop_map(|components| AuthorizationCase {
            label: "outside the state directory".to_owned(),
            candidate: join_under(&format!(r"{REPO}\other"), &components),
            reparse_points: Vec::new(),
            expectation: Expectation::Refused(StatePathCheck::Containment),
        }),
        2 => relative_components(1, 4).prop_map(|components| AuthorizationCase {
            label: "parent traversal escapes the state directory".to_owned(),
            candidate: join_under(&format!(r"{STATE}\..\escaped"), &components),
            reparse_points: Vec::new(),
            expectation: Expectation::Refused(StatePathCheck::Containment),
        }),
        1 => Just(AuthorizationCase {
            label: "the state directory is not a file".to_owned(),
            candidate: STATE.to_owned(),
            reparse_points: Vec::new(),
            expectation: Expectation::Refused(StatePathCheck::Containment),
        }),
        2 => relative_components(1, 4).prop_map(|components| AuthorizationCase {
            label: "sibling prefix escape".to_owned(),
            candidate: join_under(&format!(r"{STATE}-shadow"), &components),
            reparse_points: Vec::new(),
            expectation: Expectation::Refused(StatePathCheck::Containment),
        }),
        2 => relative_components(1, 4).prop_map(|components| AuthorizationCase {
            label: "protected root inside the state directory".to_owned(),
            candidate: join_under(PROTECTED_ROOT, &components),
            reparse_points: Vec::new(),
            expectation: Expectation::Refused(StatePathCheck::ProtectedRoot),
        }),
        3 => (protected_name(), relative_components(1, 4)).prop_map(|(name, components)| {
            AuthorizationCase {
                label: format!("protected name pattern {name:?}"),
                candidate: join_under(&format!(r"{STATE}\{name}"), &components),
                reparse_points: Vec::new(),
                expectation: Expectation::Refused(StatePathCheck::ProtectedRoot),
            }
        }),
        1 => relative_components(1, 4).prop_map(|components| AuthorizationCase {
            label: "state directory is a reparse point".to_owned(),
            candidate: join_under(STATE, &components),
            reparse_points: vec![STATE.to_owned()],
            expectation: Expectation::Refused(StatePathCheck::ReparsePoint),
        }),
        1 => relative_components(1, 4).prop_map(|components| AuthorizationCase {
            label: "ancestor .iss directory is a reparse point".to_owned(),
            candidate: join_under(STATE, &components),
            reparse_points: vec![ISS.to_owned()],
            expectation: Expectation::Refused(StatePathCheck::ReparsePoint),
        }),
        2 => relative_components(2, 4).prop_map(|components| {
            let parent = join_under(STATE, &components[..components.len() - 1]);
            AuthorizationCase {
                label: "destination parent is a reparse point".to_owned(),
                candidate: join_under(STATE, &components),
                reparse_points: vec![parent],
                expectation: Expectation::Refused(StatePathCheck::ReparsePoint),
            }
        }),
        2 => invalid_relative().prop_map(|invalid| invalid_relative_case(&invalid)),
    ]
}

fn check_refusal(
    error: &iss_logic::workbench_state::StatePathError,
    expected: StatePathCheck,
    label: &str,
) -> Result<(), TestCaseError> {
    prop_assert_eq!(error.check(), expected, "{}", label);
    prop_assert!(!error.reason().is_empty(), "{} gave no reason", label);
    prop_assert!(
        !error.remediation().is_empty(),
        "{} gave no remediation",
        label
    );
    let text = error.to_string();
    prop_assert!(
        text.contains(error.reason()),
        "{} omitted its reason",
        label
    );
    prop_assert!(
        text.contains(error.remediation()),
        "{} omitted its remediation",
        label
    );
    prop_assert!(
        text.contains(error.check().as_str()),
        "{} omitted its failed check",
        label
    );
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 20.2, 20.3, 20.4**
    #[test]
    fn valid_settings_round_trip_through_json(settings in settings()) {
        let json = settings.to_json().expect("valid settings serialize");
        let parsed = iss_logic::workbench_state::parse_settings(&json)
            .expect("serialized settings parse");
        prop_assert_eq!(&parsed, &settings);

        let loaded = iss_logic::workbench_state::load_settings(&json);
        prop_assert!(!loaded.used_defaults());
        prop_assert!(loaded.error().is_none());
        prop_assert_eq!(loaded.settings(), &settings);
    }

    /// **Validates: Requirements 20.2, 20.3, 20.4**
    #[test]
    fn malformed_settings_fall_back_to_defaults_and_preserve_input(
        input in malformed_settings(),
    ) {
        let original = input.clone();
        prop_assert!(
            iss_logic::workbench_state::parse_settings(&input).is_err(),
            "generator produced valid settings: {input}"
        );

        let loaded = iss_logic::workbench_state::load_settings(&input);
        prop_assert!(loaded.used_defaults());
        prop_assert!(loaded.error().is_some_and(|error| !error.is_empty()));
        prop_assert_eq!(loaded.settings(), &WorkbenchSettings::default());
        // The loader is a pure read: the malformed stored text is still the
        // caller's to preserve for inspection.
        prop_assert_eq!(input, original);
    }

    /// **Validates: Requirements 20.2, 20.3, 20.4**
    #[test]
    fn only_confined_non_protected_non_reparse_state_writes_are_authorized(
        case in authorization_case(),
    ) {
        let policy = StatePathPolicy::new(REPO, STATE, &[PROTECTED_ROOT])
            .expect("test state directory is valid");
        let result = policy.authorize(&case.candidate, &as_strs(&case.reparse_points));

        match (&case.expectation, &result) {
            (Expectation::Authorized(expected_relative), Ok(authorized)) => {
                prop_assert_eq!(authorized.path(), case.candidate.as_str(), "{}", case.label);
                prop_assert_eq!(authorized.relative(), expected_relative.as_str(), "{}", case.label);
                let relative_is_safe = authorized.components().all(|part| {
                    !part.is_empty()
                        && part != "."
                        && part != ".."
                        && !part.contains(':')
                        && !part.ends_with(['.', ' '])
                });
                prop_assert!(relative_is_safe);
                prop_assert_ne!(case.candidate.as_str(), STATE, "state directory itself was accepted");
            }
            (Expectation::Refused(expected), Err(error)) => {
                check_refusal(error, *expected, &case.label)?;
            }
            (Expectation::Authorized(_), Err(error)) => {
                prop_assert!(
                    false,
                    "{} was refused: check={}, reason={}",
                    case.label,
                    error.check(),
                    error.reason()
                );
            }
            (Expectation::Refused(_), Ok(authorized)) => {
                prop_assert!(
                    false,
                    "{} was unexpectedly authorized as {}",
                    case.label,
                    authorized.relative()
                );
            }
        }

        // The functional entry point must agree with the reusable policy.
        let functional = iss_logic::workbench_state::authorize_state_write(
            REPO,
            STATE,
            &case.candidate,
            &[PROTECTED_ROOT],
            &as_strs(&case.reparse_points),
        );
        prop_assert_eq!(functional.is_ok(), result.is_ok(), "{}", case.label);
        if let (Ok(functional), Ok(result)) = (&functional, &result) {
            prop_assert_eq!(functional.path(), result.path());
            prop_assert_eq!(functional.relative(), result.relative());
        }
    }

    /// **Validates: Requirements 20.2, 20.3, 20.4**
    #[test]
    fn invalid_state_directories_and_reparse_directories_are_refused(
        components in relative_components(1, 3),
        reparse_kind in 0_u8..3,
    ) {
        let protected_by_root = StatePathPolicy::new(REPO, STATE, &[REPO])
            .expect_err("repository root as a protected root must reject the state directory");
        check_refusal(&protected_by_root, StatePathCheck::ProtectedRoot, "protected state root")?;

        let protected_name_state = format!(r"{REPO}\HelloGames\workbench");
        let protected_name = StatePathPolicy::new(REPO, &protected_name_state, &[])
            .expect_err("protected name pattern must reject the state directory");
        check_refusal(&protected_name, StatePathCheck::ProtectedRoot, "protected state name")?;

        let outside_state = r"D:\Elsewhere\workbench";
        let outside = StatePathPolicy::new(REPO, outside_state, &[])
            .expect_err("a state directory outside the repository must be refused");
        check_refusal(&outside, StatePathCheck::StateDirectory, "outside state directory")?;

        let policy = StatePathPolicy::new(REPO, STATE, &[]).expect("valid state directory");
        let destination = join_under(STATE, &components);
        let points = match reparse_kind {
            0 => vec![STATE.to_owned()],
            1 => vec![ISS.to_owned()],
            _ => vec![REPO.to_owned(), UNRELATED_REPARSE.to_owned()],
        };
        let directory_result = policy.authorize_directory(&as_strs(&points));
        let write_result = policy.authorize(&destination, &as_strs(&points));
        if reparse_kind <= 1 {
            let error = directory_result.expect_err("reparse state ancestor must be refused");
            check_refusal(&error, StatePathCheck::ReparsePoint, "state directory reparse")?;
            let error = write_result.expect_err("reparse state ancestor must refuse the write");
            check_refusal(&error, StatePathCheck::ReparsePoint, "write reparse ancestor")?;
        } else {
            prop_assert!(directory_result.is_ok());
            prop_assert!(write_result.is_ok());
            prop_assert_eq!(
                iss_logic::workbench_state::workbench_state_directory(REPO),
                "C:/Repos/O'Brien ISS/.iss/workbench"
            );
            prop_assert!(policy.authorize(SETTINGS, &[]).is_ok());
        }
    }
}
