// Feature: probe-workbench, Property 6: Screenshot candidate eligibility
//! Property 6: Screenshot candidate eligibility.
//!
//! **Validates: Requirements 14.8**
//!
//! Generated file names cover supported and unsupported extensions, supported
//! extensions in mixed case, and a missing extension. The watch-start listing
//! either omits the file or contains it under the same or different casing.
//! Session and capture times cover the inclusive 60-second boundary, values
//! outside it, zero, and the `u64` extremes. The previous listing is absent,
//! stable, or changes size, modification time, or both.
//!
//! Eligibility must equal the conjunction of the four clauses from the
//! requirement. When it does not hold, the returned state must name the first
//! failing clause in requirement order, so a failure can never be reported as
//! an eligible candidate and a failed stability comparison can never be
//! reported as a pass.

use iss_logic::workbench_screenshot::{
    CandidateMeta, CandidateRejection, CandidateState, is_candidate,
};
use proptest::prelude::*;

const CASES: u32 = 256;
const SESSION_WINDOW_MS: u64 = 60_000;

#[derive(Debug, Clone, Copy)]
enum WatchStartCase {
    Absent,
    PresentExact,
    PresentDifferentCase,
}

#[derive(Debug, Clone, Copy)]
enum CaptureCase {
    WindowStart,
    BeforeWindow,
    InsideWindow,
    Arbitrary(u64),
}

#[derive(Debug, Clone, Copy)]
enum PreviousCase {
    Missing,
    Stable,
    SizeChanged,
    ModifiedChanged,
    SizeAndModifiedChanged,
}

#[derive(Debug, Clone)]
struct ExtensionCase {
    suffix: String,
    supported: bool,
}

fn stem() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop::sample::select(vec![
            'a', 'b', 'c', 'x', 'y', 'z', 'A', 'B', 'Z', '0', '1', '9', '-', '_',
        ]),
        1..16,
    )
    .prop_map(|chars| chars.into_iter().collect())
}

fn extension_case() -> impl Strategy<Value = ExtensionCase> {
    let supported = prop::sample::select(vec![
        "png", "PNG", "Png", "jpg", "JPG", "Jpg", "jpeg", "JPEG", "JpEg",
    ])
    .prop_map(|extension| ExtensionCase {
        suffix: format!(".{extension}"),
        supported: true,
    });
    let unsupported = prop::sample::select(vec![
        "bmp", "gif", "webp", "txt", "png.exe", "jpeg ", "jpg.tmp",
    ])
    .prop_map(|extension| ExtensionCase {
        suffix: format!(".{extension}"),
        supported: false,
    });
    prop_oneof![
        4 => supported,
        3 => unsupported,
        1 => Just(ExtensionCase {
            suffix: String::new(),
            supported: false,
        }),
    ]
}

fn watch_start_case() -> impl Strategy<Value = WatchStartCase> {
    prop::sample::select(vec![
        WatchStartCase::Absent,
        WatchStartCase::PresentExact,
        WatchStartCase::PresentDifferentCase,
    ])
}

fn session_start() -> impl Strategy<Value = u64> {
    prop_oneof![
        8 => 0_u64..=2_000_000,
        1 => Just(0),
        1 => Just(SESSION_WINDOW_MS),
        1 => Just(SESSION_WINDOW_MS + 1),
        1 => Just(u64::MAX),
    ]
}

fn capture_case() -> impl Strategy<Value = CaptureCase> {
    prop_oneof![
        2 => Just(CaptureCase::WindowStart),
        2 => Just(CaptureCase::BeforeWindow),
        2 => Just(CaptureCase::InsideWindow),
        4 => any::<u64>().prop_map(CaptureCase::Arbitrary),
    ]
}

fn previous_case() -> impl Strategy<Value = PreviousCase> {
    prop::sample::select(vec![
        PreviousCase::Missing,
        PreviousCase::Stable,
        PreviousCase::SizeChanged,
        PreviousCase::ModifiedChanged,
        PreviousCase::SizeAndModifiedChanged,
    ])
}

fn capture_time(session_start_unix_ms: u64, case: CaptureCase) -> u64 {
    match case {
        CaptureCase::WindowStart => session_start_unix_ms.saturating_sub(SESSION_WINDOW_MS),
        CaptureCase::BeforeWindow => session_start_unix_ms
            .saturating_sub(SESSION_WINDOW_MS)
            .saturating_sub(1),
        CaptureCase::InsideWindow => session_start_unix_ms
            .saturating_sub(SESSION_WINDOW_MS)
            .saturating_add(1),
        CaptureCase::Arbitrary(value) => value,
    }
}

fn watch_start(file_name: &str, case: WatchStartCase) -> Vec<String> {
    match case {
        WatchStartCase::Absent => vec!["existing-capture.png".to_owned()],
        WatchStartCase::PresentExact => vec![file_name.to_owned()],
        WatchStartCase::PresentDifferentCase => vec![file_name.to_ascii_uppercase()],
    }
}

fn previous_listing(current: &CandidateMeta, case: PreviousCase) -> Option<CandidateMeta> {
    let mut previous = current.clone();
    match case {
        PreviousCase::Missing => None,
        PreviousCase::Stable => Some(previous),
        PreviousCase::SizeChanged => {
            previous.size = previous.size.wrapping_add(1);
            Some(previous)
        }
        PreviousCase::ModifiedChanged => {
            previous.modified_unix_ms = previous.modified_unix_ms.wrapping_add(1);
            Some(previous)
        }
        PreviousCase::SizeAndModifiedChanged => {
            previous.size = previous.size.wrapping_add(1);
            previous.modified_unix_ms = previous.modified_unix_ms.wrapping_add(1);
            Some(previous)
        }
    }
}

/// Independent model of the four clauses in Requirement 14.8.
///
/// `extension_supported` comes from the generated extension class rather than
/// the implementation's parser, and `watch_present` comes from the generated
/// watch-start case. The function deliberately mirrors the requirement's
/// order so the expected rejection is also checked.
fn reference_state(
    extension_supported: bool,
    watch_present: bool,
    session_start_unix_ms: u64,
    capture_time_unix_ms: u64,
    current: &CandidateMeta,
    previous: Option<&CandidateMeta>,
) -> CandidateState {
    if !extension_supported {
        return CandidateRejection::UnsupportedExtension.into();
    }
    if watch_present {
        return CandidateRejection::PresentAtWatchStart.into();
    }
    if capture_time_unix_ms < session_start_unix_ms.saturating_sub(SESSION_WINDOW_MS) {
        return CandidateRejection::CapturedBeforeSessionWindow.into();
    }
    let Some(previous) = previous else {
        return CandidateRejection::AwaitingStability.into();
    };
    if previous.file_name != current.file_name
        || previous.size != current.size
        || previous.modified_unix_ms != current.modified_unix_ms
    {
        return CandidateRejection::MetadataChanged.into();
    }
    CandidateState::Eligible
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 14.8**
    #[test]
    fn eligibility_matches_every_clause_and_names_each_failure(
        stem in stem(),
        extension in extension_case(),
        watch_case in watch_start_case(),
        session_start_unix_ms in session_start(),
        capture_case in capture_case(),
        size in any::<u64>(),
        modified_unix_ms in any::<u64>(),
        previous_case in previous_case(),
    ) {
        let file_name = format!("{stem}{}", extension.suffix);
        let capture_time_unix_ms = capture_time(session_start_unix_ms, capture_case);
        let current = CandidateMeta::new(
            file_name.clone(),
            capture_time_unix_ms,
            size,
            modified_unix_ms,
        );
        let watch_start = watch_start(&file_name, watch_case);
        let previous = previous_listing(&current, previous_case);
        let watch_present = !matches!(watch_case, WatchStartCase::Absent);

        let actual = is_candidate(
            &current,
            &watch_start,
            session_start_unix_ms,
            previous.as_ref(),
        );
        let expected = reference_state(
            extension.supported,
            watch_present,
            session_start_unix_ms,
            capture_time_unix_ms,
            &current,
            previous.as_ref(),
        );

        let capture_in_window = capture_time_unix_ms
            >= session_start_unix_ms.saturating_sub(SESSION_WINDOW_MS);
        let stable_listing = match previous.as_ref() {
            None => false,
            Some(previous) => {
                previous.file_name == current.file_name
                    && previous.size == current.size
                    && previous.modified_unix_ms == current.modified_unix_ms
            }
        };
        let all_clauses_hold = extension.supported
            && !watch_present
            && capture_in_window
            && stable_listing;

        // The exact state checks the rejection reason, while the boolean
        // checks make false eligibility impossible to hide behind an error
        // variant that merely looks plausible.
        prop_assert_eq!(actual, expected);
        prop_assert_eq!(actual.is_candidate(), all_clauses_hold);
        prop_assert_eq!(actual.is_eligible(), all_clauses_hold);
        prop_assert_eq!(actual.as_str(), expected.as_str());
        match expected {
            CandidateState::Eligible => {
                prop_assert_eq!(actual.rejection(), None);
            }
            CandidateState::Ineligible(reason) => {
                prop_assert!(!all_clauses_hold);
                prop_assert_eq!(actual.rejection(), Some(reason));
                prop_assert_eq!(reason.as_str(), actual.as_str());
            }
        }
    }
}
