// Feature: probe-session-companion, Property 3: Write authorization equals the confinement predicate
//! Property 3: Write authorization equals the confinement predicate
//!
//! **Validates: Requirements 1.6, 1.7, 1.8, 1.9, 1.11, 17.2, 17.3**

use iss_logic::companion_path::{
    COMPANION_NAME_PATTERNS, PathCheck, PathError, PathPolicy, validate_session_id,
};
use iss_logic::path_guard::{Decision, classify};
use proptest::prelude::*;

const SESSION_METADATA_FILE: &str = "session.json";
const SESSION_LOG_FILE: &str = "session.jsonl";

#[derive(Debug, Clone)]
struct WriteCase {
    label: &'static str,
    output_root: String,
    session_dir: String,
    forbidden_roots: Vec<String>,
    candidate: String,
}

#[derive(Debug, Clone)]
struct PolicyCase {
    output_root: String,
    session_dir: String,
}

#[derive(Debug, Clone)]
struct Base {
    output_raw: String,
    session_canon: String,
    session_raw: String,
    roots_canon: Vec<String>,
    roots_raw: Vec<String>,
}

#[derive(Debug, Clone)]
enum CandidateKind {
    InsideRunRecord,
    InsideAtomicTemp,
    InsideScreenshot,
    InsideArbitrary(String),
    ProtectedMetadata,
    ProtectedLog,
    ParentEscape,
    SiblingPrefix,
    AbsoluteEscape,
    SessionDirItself,
    InvalidRelative(String),
    DotInside,
    ForbiddenInside,
    ForbiddenRootOutside,
    ChecklistDefinition,
    OriginalScreenshot,
    EmptyDestination,
}

impl CandidateKind {
    fn label(&self) -> &'static str {
        match self {
            Self::InsideRunRecord => "run record",
            Self::InsideAtomicTemp => "atomic temp",
            Self::InsideScreenshot => "screenshot",
            Self::InsideArbitrary(_) => "arbitrary evidence path",
            Self::ProtectedMetadata => "Session_Metadata",
            Self::ProtectedLog => "Session_Log",
            Self::ParentEscape => "parent traversal escape",
            Self::SiblingPrefix => "sibling-prefix escape",
            Self::AbsoluteEscape => "absolute escape",
            Self::SessionDirItself => "Session_Directory itself",
            Self::InvalidRelative(_) => "invalid relative path",
            Self::DotInside => "dot-segment path resolving inside",
            Self::ForbiddenInside => "forbidden root inside the Session_Directory",
            Self::ForbiddenRootOutside => "forbidden root outside the Session_Directory",
            Self::ChecklistDefinition => "Checklist_Definition",
            Self::OriginalScreenshot => "original screenshot",
            Self::EmptyDestination => "empty destination",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum SessionShape {
    Direct,
    Nested,
    OutputItself,
    OtherParent,
    Sibling,
    DotDecorated,
    EmptySession,
}

#[derive(Debug, Clone, Copy)]
enum Quotes {
    None,
    Double,
    Single,
}

/// Independent normalization of the canonical paths used by this test.
fn reference_normalize(value: &str) -> String {
    let mut text = value;
    while reference_has_matching_quotes(text) {
        text = &text[1..text.len() - 1];
    }

    let slashed = text.replace('\\', "/");
    let body = if let Some(after) = slashed
        .strip_prefix("//?/")
        .or_else(|| slashed.strip_prefix("//./"))
    {
        if after
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("UNC/"))
        {
            format!("//{}", &after[4..])
        } else {
            after.to_owned()
        }
    } else {
        slashed
    };

    let unc = body.starts_with("//");
    let rooted = !unc && body.starts_with('/');
    let mut segments: Vec<&str> = Vec::new();
    for segment in body.trim_start_matches('/').split('/') {
        match segment {
            "" | "." => {}
            ".." => match segments.last() {
                None | Some(&"..") => segments.push(".."),
                Some(last) if reference_is_drive(last) => {}
                Some(_) => {
                    segments.pop();
                }
            },
            _ => segments.push(segment),
        }
    }

    let mut normalized = String::new();
    if unc {
        normalized.push_str("//");
    } else if rooted {
        normalized.push('/');
    }
    normalized.push_str(&segments.join("/"));
    normalized
}

fn reference_has_matching_quotes(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
}

fn reference_is_drive(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn reference_parent(path: &str) -> Option<&str> {
    let index = path.rfind('/')?;
    if index == 0 {
        Some(&path[..1])
    } else {
        Some(&path[..index])
    }
}

fn reference_file_name(path: &str) -> Option<&str> {
    let index = path.rfind('/')?;
    Some(&path[index + 1..])
}

fn reference_reserved_device_name(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or(component);
    let upper = stem.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let bytes = upper.as_bytes();
    bytes.len() == 4
        && (upper.starts_with("COM") || upper.starts_with("LPT"))
        && matches!(bytes[3], b'1'..=b'9')
}

fn reference_valid_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id != "."
        && session_id != ".."
        && !session_id.contains('/')
        && !session_id.contains('\\')
        && !session_id.contains(':')
        && !session_id.chars().any(char::is_control)
        && !session_id.ends_with('.')
        && !session_id.ends_with(' ')
        && !reference_reserved_device_name(session_id)
}

fn reference_relative_ok(relative: &str) -> bool {
    if relative.is_empty() || relative.starts_with('/') {
        return false;
    }
    relative.split('/').all(|component| {
        !component.is_empty()
            && component != "."
            && component != ".."
            && !component.contains(':')
            && !component.chars().any(char::is_control)
            && !component.ends_with('.')
            && !component.ends_with(' ')
            && !reference_reserved_device_name(component)
    })
}

fn reference_policy_valid(output_root: &str, session_dir: &str) -> bool {
    let output = reference_normalize(output_root);
    if output.is_empty() {
        return false;
    }
    let session = reference_normalize(session_dir);
    if session.is_empty() {
        return false;
    }
    let Some(parent) = reference_parent(&session) else {
        return false;
    };
    let Some(name) = reference_file_name(&session) else {
        return false;
    };
    !name.is_empty() && parent.eq_ignore_ascii_case(&output) && reference_valid_session_id(name)
}

fn reference_relative<'a>(session_dir: &str, destination: &'a str) -> Option<&'a str> {
    if session_dir.is_empty() {
        return None;
    }
    let session_folded = session_dir.to_ascii_lowercase();
    let destination_folded = destination.to_ascii_lowercase();
    let rest = destination_folded.strip_prefix(&session_folded)?;
    if !rest.starts_with('/') {
        return None;
    }
    Some(&destination[session_dir.len() + 1..])
}

/// The expected failed check, or `None` when the confinement predicate allows
/// the write. This is the design's predicate, not the implementation's code.
fn reference_write_check(case: &WriteCase) -> Option<PathCheck> {
    if !reference_policy_valid(&case.output_root, &case.session_dir) {
        return Some(PathCheck::SessionDirectory);
    }
    if case.candidate.is_empty() {
        return Some(PathCheck::Containment);
    }
    let session_dir = reference_normalize(&case.session_dir);
    let destination = reference_normalize(&case.candidate);
    let Some(relative) = reference_relative(&session_dir, &destination) else {
        return Some(PathCheck::Containment);
    };
    if !reference_relative_ok(relative) {
        return Some(PathCheck::RelativePath);
    }
    let relative_folded = relative.to_ascii_lowercase();
    if relative_folded == SESSION_METADATA_FILE || relative_folded == SESSION_LOG_FILE {
        return Some(PathCheck::ProtectedSessionFile);
    }

    let roots: Vec<String> = case
        .forbidden_roots
        .iter()
        .map(|root| reference_normalize(root))
        .collect();
    let roots: Vec<&str> = roots.iter().map(String::as_str).collect();
    if classify(&destination, &roots, &COMPANION_NAME_PATTERNS) == Decision::Ask {
        return Some(PathCheck::ForbiddenRoot);
    }
    None
}

fn path_segment() -> impl Strategy<Value = String> {
    "[a-z0-9][a-z0-9 _-]{0,10}"
}

fn drive() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec!["C:", "D:", "E:"])
}

fn output_root_base() -> impl Strategy<Value = String> {
    let base = || {
        (drive(), prop::collection::vec(path_segment(), 1..3))
            .prop_map(|(drive, segments)| format!("{drive}\\{}", segments.join("\\")))
    };
    prop_oneof![
        6 => base(),
        1 => base().prop_map(|path| format!("{path}\\HelloGames")),
        1 => base().prop_map(|path| format!("{path}\\No Man's Sky")),
        1 => base().prop_map(|path| format!("{path}\\NMS-Save-Backups")),
    ]
}

fn valid_session_id() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => Just("20261206T150000Z-3fa2".to_owned()),
        3 => "[a-z][a-z0-9 _.-]{0,12}",
        2 => "[0-9]{1,8}",
        1 => Just(".hidden".to_owned()),
        1 => Just("with space".to_owned()),
        1 => Just("COM10".to_owned()),
        1 => Just("file.txt".to_owned()),
    ]
    .prop_filter("one safe session-id component", |id| {
        reference_valid_session_id(id)
    })
}

fn session_id_any() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => "[a-z0-9][a-z0-9 _.-]{0,12}",
        1 => Just(String::new()),
        1 => Just(".".to_owned()),
        1 => Just("..".to_owned()),
        1 => Just("a/b".to_owned()),
        1 => Just("a\\b".to_owned()),
        1 => Just("C:session".to_owned()),
        1 => Just("\\\\server\\share".to_owned()),
        1 => Just("trailing.".to_owned()),
        1 => Just("trailing ".to_owned()),
        1 => Just("CON".to_owned()),
        1 => Just("con.txt".to_owned()),
        1 => Just("COM1".to_owned()),
        1 => Just("lpt9.log".to_owned()),
        1 => Just("bad\u{0}id".to_owned()),
        1 => Just("bad\u{1f}id".to_owned()),
        1 => "[ -~]{0,16}",
        1 => any::<String>(),
    ]
}

fn valid_relative() -> impl Strategy<Value = String> {
    prop::collection::vec(
        "[a-z0-9][a-z0-9 _-]{0,8}".prop_filter("valid relative component", |component| {
            reference_relative_ok(component)
        }),
        1..4,
    )
    .prop_map(|components| components.join("\\"))
}

fn invalid_relative() -> impl Strategy<Value = String> {
    prop::sample::select(vec![
        "companion\\run\\CON\\file".to_owned(),
        "companion\\run\\file.".to_owned(),
        "companion\\run\\file ".to_owned(),
        "companion\\run\\x:y\\file".to_owned(),
        "companion\\run\\bad\u{7f}\\file".to_owned(),
        "companion\\run\\NUL.txt\\file".to_owned(),
        "companion\\run\\COM1\\file".to_owned(),
        "companion\\run\\lpt9.log\\file".to_owned(),
        "companion\\run\\\u{1}file".to_owned(),
        "companion\\..\\escape".to_owned(),
    ])
}

fn insert_after_drive(path: &str, insertion: &str) -> String {
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/') {
        format!("{}{}{}", &path[..3], insertion, &path[3..])
    } else {
        path.to_owned()
    }
}

/// Randomizes case, separator direction, quotes, trailing separators, a
/// Windows verbatim prefix, and dot-segment decoration while preserving the
/// resolved path.
fn apply_variants(raw: String) -> impl Strategy<Value = String> {
    let char_count = raw.chars().count();
    (
        prop::collection::vec(any::<bool>(), char_count),
        prop::collection::vec(any::<bool>(), char_count),
        any::<bool>(),
        prop::sample::select(vec![Quotes::None, Quotes::Double, Quotes::Single]),
        any::<bool>(),
        prop::sample::select(vec![0u8, 1, 2]),
    )
        .prop_map(
            move |(case_mask, slash_mask, trailing, quotes, verbatim, dot_shape)| {
                if raw.is_empty() {
                    return String::new();
                }
                let cased: String = raw
                    .chars()
                    .zip(case_mask.into_iter().chain(std::iter::repeat(false)))
                    .map(|(character, upper)| {
                        if upper {
                            character.to_ascii_uppercase()
                        } else {
                            character
                        }
                    })
                    .collect();
                let slashed: String = cased
                    .chars()
                    .zip(slash_mask.into_iter().chain(std::iter::repeat(false)))
                    .map(|(character, forward)| {
                        if character == '\\' && forward {
                            '/'
                        } else {
                            character
                        }
                    })
                    .collect();
                let mut body = match dot_shape {
                    1 => insert_after_drive(&slashed, ".\\"),
                    2 => insert_after_drive(&slashed, "scratch\\..\\"),
                    _ => slashed,
                };
                if trailing {
                    body.push('\\');
                }
                if verbatim
                    && !body.starts_with("\\\\?\\")
                    && !body.starts_with("//?/")
                    && body.as_bytes().get(1) == Some(&b':')
                {
                    body = format!("\\\\?\\{body}");
                }
                match quotes {
                    Quotes::None => body,
                    Quotes::Double => format!("\"{body}\""),
                    Quotes::Single => format!("'{body}'"),
                }
            },
        )
}

fn maybe_variant(raw: String) -> impl Strategy<Value = String> {
    let variant = apply_variants(raw.clone());
    prop_oneof![
        1 => Just(raw),
        3 => variant,
    ]
}

fn forbidden_root_case() -> impl Strategy<Value = (String, String)> {
    let canonical = prop_oneof![
        1 => Just(r"C:\Users\me\AppData\Roaming\HelloGames\NMS".to_owned()),
        1 => Just(r"C:\Users\me\NMS-Save-Backups".to_owned()),
        1 => Just(r"D:\Steam\steamapps\common\No Man's Sky".to_owned()),
        2 => (drive(), prop::collection::vec(path_segment(), 1..3))
            .prop_map(|(drive, segments)| {
                format!("{drive}\\backups\\{}", segments.join("\\"))
            }),
    ];
    canonical.prop_flat_map(|canonical| {
        let raw = maybe_variant(canonical.clone());
        (Just(canonical), raw)
    })
}

fn base() -> impl Strategy<Value = Base> {
    (
        output_root_base(),
        valid_session_id(),
        prop::collection::vec(forbidden_root_case(), 0..3),
        prop::sample::select(vec![false, false, false, true]),
    )
        .prop_flat_map(|(output_base, session_id, roots, under_forbidden)| {
            let output_canon = if under_forbidden && !roots.is_empty() {
                format!("{}\\probes\\output", roots[0].0)
            } else {
                output_base
            };
            let session_canon = format!("{output_canon}\\{session_id}");
            let roots_canon: Vec<String> = roots
                .iter()
                .map(|(canonical, _)| canonical.clone())
                .collect();
            let roots_raw: Vec<String> = roots.iter().map(|(_, raw)| raw.clone()).collect();
            (
                maybe_variant(output_canon),
                maybe_variant(session_canon.clone()),
                Just((session_canon, roots_canon, roots_raw)),
            )
        })
        .prop_map(
            |(output_raw, session_raw, (session_canon, roots_canon, roots_raw))| Base {
                output_raw,
                session_canon,
                session_raw,
                roots_canon,
                roots_raw,
            },
        )
}

fn candidate_kind() -> impl Strategy<Value = CandidateKind> {
    use CandidateKind::*;
    prop_oneof![
        2 => Just(InsideRunRecord),
        1 => Just(InsideAtomicTemp),
        2 => Just(InsideScreenshot),
        1 => valid_relative().prop_map(InsideArbitrary),
        1 => Just(ProtectedMetadata),
        1 => Just(ProtectedLog),
        1 => Just(ParentEscape),
        1 => Just(SiblingPrefix),
        1 => Just(AbsoluteEscape),
        1 => Just(SessionDirItself),
        1 => invalid_relative().prop_map(InvalidRelative),
        1 => Just(DotInside),
        1 => Just(ForbiddenInside),
        1 => Just(ForbiddenRootOutside),
        1 => Just(ChecklistDefinition),
        1 => Just(OriginalScreenshot),
        1 => Just(EmptyDestination),
    ]
}

fn candidate_for(base: &Base, kind: &CandidateKind) -> (String, Option<String>) {
    let session = &base.session_canon;
    match kind {
        CandidateKind::InsideRunRecord => (
            format!("{session}\\companion\\run-1\\run-record.json"),
            None,
        ),
        CandidateKind::InsideAtomicTemp => (
            format!("{session}\\companion\\run-1\\run-record.json.tmp"),
            None,
        ),
        CandidateKind::InsideScreenshot => (
            format!("{session}\\companion\\run-1\\screenshots\\shot.png"),
            None,
        ),
        CandidateKind::InsideArbitrary(relative)
        | CandidateKind::InvalidRelative(relative) => (format!("{session}\\{relative}"), None),
        CandidateKind::ProtectedMetadata => (format!("{session}\\session.json"), None),
        CandidateKind::ProtectedLog => (format!("{session}\\session.jsonl"), None),
        CandidateKind::ParentEscape => {
            (format!("{session}\\..\\escaped\\file.txt"), None)
        }
        CandidateKind::SiblingPrefix => (format!("{session}-evil\\file.txt"), None),
        CandidateKind::AbsoluteEscape => ("Z:\\outside\\file.txt".to_owned(), None),
        CandidateKind::SessionDirItself => (session.clone(), None),
        CandidateKind::DotInside => (
            format!("{session}\\companion\\scratch\\..\\run-1\\run-record.json"),
            None,
        ),
        CandidateKind::ForbiddenInside => {
            let blocked = format!("{session}\\blocked");
            (
                format!("{blocked}\\evidence\\shot.png"),
                Some(blocked),
            )
        }
        CandidateKind::ForbiddenRootOutside => {
            let root = base
                .roots_canon
                .first()
                .cloned()
                .unwrap_or_else(|| format!("{session}\\..\\metadata-backup"));
            (format!("{root}\\evidence\\file.txt"), None)
        }
        CandidateKind::ChecklistDefinition => (
            r"C:\Repos\NMS Mods\ISS - Inventory Search and Sort\docs\testing\checklists\inventory_layout.toml"
                .to_owned(),
            None,
        ),
        CandidateKind::OriginalScreenshot => (
            r"C:\Users\me\Pictures\Screenshots\original.png".to_owned(),
            None,
        ),
        CandidateKind::EmptyDestination => (String::new(), None),
    }
}

fn write_case() -> impl Strategy<Value = WriteCase> {
    (base(), candidate_kind())
        .prop_flat_map(|(base, kind)| {
            let (candidate_canon, extra_root) = candidate_for(&base, &kind);
            let mut forbidden_roots = base.roots_raw.clone();
            if let Some(root) = extra_root {
                forbidden_roots.push(root);
            }
            let case = WriteCase {
                label: kind.label(),
                output_root: base.output_raw.clone(),
                session_dir: base.session_raw.clone(),
                forbidden_roots,
                candidate: String::new(),
            };
            (maybe_variant(candidate_canon), Just(case))
        })
        .prop_map(|(candidate, mut case)| {
            case.candidate = candidate;
            case
        })
}

fn policy_case() -> impl Strategy<Value = PolicyCase> {
    (
        output_root_base(),
        session_id_any(),
        prop::sample::select(vec![
            SessionShape::Direct,
            SessionShape::Direct,
            SessionShape::Direct,
            SessionShape::Nested,
            SessionShape::OutputItself,
            SessionShape::OtherParent,
            SessionShape::Sibling,
            SessionShape::DotDecorated,
            SessionShape::EmptySession,
        ]),
        path_segment(),
        prop::sample::select(vec![false, false, false, true]),
    )
        .prop_flat_map(|(output, session_id, shape, extra, empty_output)| {
            let output = if empty_output { String::new() } else { output };
            let session = match shape {
                SessionShape::Direct => format!("{output}\\{session_id}"),
                SessionShape::Nested => format!("{output}\\{session_id}\\{extra}"),
                SessionShape::OutputItself => output.clone(),
                SessionShape::OtherParent => format!("D:\\elsewhere\\{session_id}"),
                SessionShape::Sibling => format!("{output}\\{session_id}-{extra}"),
                SessionShape::DotDecorated => format!("{output}\\scratch\\..\\{session_id}"),
                SessionShape::EmptySession => String::new(),
            };
            (maybe_variant(output), maybe_variant(session))
        })
        .prop_map(|(output_root, session_dir)| PolicyCase {
            output_root,
            session_dir,
        })
}

fn expected_relative(case: &WriteCase) -> String {
    let session = reference_normalize(&case.session_dir);
    let destination = reference_normalize(&case.candidate);
    reference_relative(&session, &destination)
        .unwrap_or_default()
        .to_owned()
}

fn assert_error(error: &PathError, expected: PathCheck, case: &WriteCase) {
    assert_eq!(error.check(), expected, "{}", case.label);
    assert_eq!(error.path(), case.candidate.as_str(), "{}", case.label);
    assert!(!error.reason().is_empty(), "{}", case.label);
    assert!(!error.remediation().is_empty(), "{}", case.label);
    let text = error.to_string();
    assert!(text.contains(error.path()), "{}: {}", case.label, text);
    assert!(
        text.contains(error.check().as_str()),
        "{}: {}",
        case.label,
        text
    );
}

fn assert_run_record_decision(policy: &PathPolicy, case: &WriteCase, expected: Option<PathCheck>) {
    let result = policy.authorize_run_record(&case.candidate);
    match (expected, result) {
        (None, Ok(authorized)) => {
            assert_eq!(authorized.path(), case.candidate.as_str(), "{}", case.label);
            let expected_relative = expected_relative(case);
            assert!(
                authorized
                    .relative()
                    .as_str()
                    .eq_ignore_ascii_case(&expected_relative),
                "{}: relative {:?} should be {:?}",
                case.label,
                authorized.relative().as_str(),
                expected_relative
            );
        }
        (Some(expected_check), Err(error)) => assert_error(&error, expected_check, case),
        (None, Err(error)) => panic!(
            "{}: expected authorization of {:?} but got {}",
            case.label, case.candidate, error
        ),
        (Some(expected_check), Ok(authorized)) => panic!(
            "{}: expected {:?} refusal of {:?} but got {:?}",
            case.label,
            expected_check,
            case.candidate,
            authorized.path()
        ),
    }
}

fn assert_screenshot_decision(policy: &PathPolicy, case: &WriteCase, expected: Option<PathCheck>) {
    let result = policy.authorize_screenshot(&case.candidate);
    match (expected, result) {
        (None, Ok(authorized)) => {
            assert_eq!(authorized.path(), case.candidate.as_str(), "{}", case.label);
            let expected_relative = expected_relative(case);
            assert!(
                authorized
                    .relative()
                    .as_str()
                    .eq_ignore_ascii_case(&expected_relative),
                "{}: relative {:?} should be {:?}",
                case.label,
                authorized.relative().as_str(),
                expected_relative
            );
        }
        (Some(expected_check), Err(error)) => assert_error(&error, expected_check, case),
        (None, Err(error)) => panic!(
            "{}: expected authorization of {:?} but got {}",
            case.label, case.candidate, error
        ),
        (Some(expected_check), Ok(authorized)) => panic!(
            "{}: expected {:?} refusal of {:?} but got {:?}",
            case.label,
            expected_check,
            case.candidate,
            authorized.path()
        ),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 1.6, 1.7, 1.8, 1.9, 1.11, 17.2, 17.3**
    ///
    /// A session id is valid exactly when it is one safe path component.
    #[test]
    fn session_id_validation_matches_the_confinement_predicate(id in session_id_any()) {
        let expected = reference_valid_session_id(&id);
        let result = validate_session_id(&id);
        prop_assert_eq!(result.is_ok(), expected, "session id {:?}", id);
        if let Err(error) = result {
            prop_assert_eq!(error.check(), PathCheck::SessionId);
            prop_assert_eq!(error.path(), id.as_str());
            prop_assert!(!error.reason().is_empty());
            prop_assert!(!error.remediation().is_empty());
        }
    }

    /// **Validates: Requirements 1.6, 1.7, 1.8, 1.9, 1.11, 17.2, 17.3**
    ///
    /// A policy exists exactly when the output root is resolved and the
    /// Session_Directory is the direct child named by a safe session id.
    #[test]
    fn policy_construction_matches_direct_child_identity(case in policy_case()) {
        let expected = reference_policy_valid(&case.output_root, &case.session_dir);
        let result = PathPolicy::new(&case.output_root, &case.session_dir, &[]);
        prop_assert_eq!(
            result.is_ok(),
            expected,
            "output root {:?}, session dir {:?}",
            case.output_root,
            case.session_dir
        );
        match result {
            Ok(policy) => {
                prop_assert!(expected);
                let output = reference_normalize(&case.output_root);
                let session = reference_normalize(&case.session_dir);
                prop_assert_eq!(policy.output_root(), output.as_str());
                prop_assert_eq!(policy.session_dir(), session.as_str());
                prop_assert_eq!(
                    policy.session_id(),
                    reference_file_name(&session).unwrap_or_default()
                );
            }
            Err(error) => {
                prop_assert!(!expected);
                prop_assert!(matches!(
                    error.check(),
                    PathCheck::OutputRoot | PathCheck::SessionDirectory | PathCheck::SessionId
                ));
                if error.check() == PathCheck::OutputRoot {
                    prop_assert_eq!(error.path(), case.output_root.as_str());
                } else {
                    prop_assert_eq!(error.path(), case.session_dir.as_str());
                }
                prop_assert!(!error.reason().is_empty());
                prop_assert!(!error.remediation().is_empty());
            }
        }
    }

    /// **Validates: Requirements 1.6, 1.7, 1.8, 1.9, 1.11, 17.2, 17.3**
    ///
    /// Run-record and screenshot authorization both equal the confinement
    /// predicate for containment, protected session inputs, forbidden roots,
    /// name patterns, and path variants.
    #[test]
    fn write_authorization_matches_the_confinement_predicate(case in write_case()) {
        let roots: Vec<&str> = case
            .forbidden_roots
            .iter()
            .map(String::as_str)
            .collect();
        let policy = PathPolicy::new(&case.output_root, &case.session_dir, &roots)
            .expect("generated write cases have a valid direct-child Session_Directory");
        let expected = reference_write_check(&case);
        assert_run_record_decision(&policy, &case, expected);
        assert_screenshot_decision(&policy, &case, expected);
    }

    /// **Validates: Requirements 1.6, 1.7, 1.8, 1.9, 1.11, 17.2, 17.3**
    ///
    /// The run-record and screenshot wrappers are distinct types, but neither
    /// evidence kind can bypass the other's confinement decision.
    #[test]
    fn run_record_and_screenshot_share_one_confinement(case in write_case()) {
        let roots: Vec<&str> = case
            .forbidden_roots
            .iter()
            .map(String::as_str)
            .collect();
        let policy = PathPolicy::new(&case.output_root, &case.session_dir, &roots)
            .expect("generated write cases have a valid direct-child Session_Directory");
        let run_record = policy.authorize_run_record(&case.candidate);
        let screenshot = policy.authorize_screenshot(&case.candidate);
        prop_assert_eq!(run_record.is_ok(), screenshot.is_ok(), "{}", case.label);
        match (&run_record, &screenshot) {
            (Ok(run_record), Ok(screenshot)) => {
                prop_assert_eq!(run_record.path(), screenshot.path());
                prop_assert_eq!(run_record.relative(), screenshot.relative());
            }
            (Err(run_record), Err(screenshot)) => {
                prop_assert_eq!(run_record.check(), screenshot.check());
                prop_assert_eq!(run_record.reason(), screenshot.reason());
                prop_assert_eq!(run_record.remediation(), screenshot.remediation());
            }
            _ => unreachable!("the two authorization decisions just matched"),
        }
    }
}
