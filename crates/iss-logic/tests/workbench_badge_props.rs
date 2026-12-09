// Feature: probe-workbench, Property 13: Status badge distinctness
//! Property 13: Status badge distinctness.
//!
//! **Validates: Requirements 17.7, 19.2, 19.3**
//!
//! Generated pairs of distinct completion statuses, including pairs confined
//! to the step-status kind and the run-status kind, must map to distinct
//! vector `BadgeShape` ids. Every status must also carry a non-empty
//! plain-ASCII text label and a shape-plus-label signature, so its visible
//! representation never depends on color alone. Generated missing-evidence
//! counts must produce the explicit `All required evidence present` or
//! `<n> required item(s) missing` phrasing with the real count, never a
//! placeholder.

use iss_logic::companion_run::CompletionStatus;
use iss_logic::workbench_theme::{BadgeShape, missing_evidence_label, status_label};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;

const CASES: u32 = 256;

const STATUSES: [CompletionStatus; 9] = [
    CompletionStatus::NotStarted,
    CompletionStatus::InProgress,
    CompletionStatus::Reopened,
    CompletionStatus::Completed,
    CompletionStatus::CompletedWithGaps,
    CompletionStatus::Complete,
    CompletionStatus::CompleteWithGaps,
    CompletionStatus::NotCovered,
    CompletionStatus::Blocked,
];

const STEP_STATUSES: [CompletionStatus; 6] = [
    CompletionStatus::NotStarted,
    CompletionStatus::InProgress,
    CompletionStatus::Complete,
    CompletionStatus::CompleteWithGaps,
    CompletionStatus::NotCovered,
    CompletionStatus::Blocked,
];

const RUN_STATUSES: [CompletionStatus; 4] = [
    CompletionStatus::InProgress,
    CompletionStatus::Reopened,
    CompletionStatus::Completed,
    CompletionStatus::CompletedWithGaps,
];

const STATUS_LABELS: [&str; 7] = [
    "Not started",
    "In progress",
    "Done",
    "Done with gaps",
    "Not covered",
    "Blocked",
    "Reopened",
];

/// A pair of different statuses from one status kind. Sampling indices keeps
/// the strategy total without rejection.
fn distinct_pair(
    statuses: &'static [CompletionStatus],
) -> impl Strategy<Value = (CompletionStatus, CompletionStatus)> {
    let pairs: Vec<(CompletionStatus, CompletionStatus)> = statuses
        .iter()
        .copied()
        .flat_map(|left| {
            statuses
                .iter()
                .copied()
                .filter(move |right| *right != left)
                .map(move |right| (left, right))
        })
        .collect();
    prop::sample::select(pairs)
}

/// The visual representation that remains when color is ignored: a vector
/// shape id and a text label.
fn non_color_signature(status: CompletionStatus) -> (&'static str, &'static str) {
    (
        BadgeShape::for_status(status).shape_id(),
        status_label(status),
    )
}

fn assert_badge_and_label(status: CompletionStatus) -> Result<(), TestCaseError> {
    let shape = BadgeShape::for_status(status);
    let label = status_label(status);

    prop_assert!(BadgeShape::ALL.contains(&shape));
    prop_assert_eq!(shape.shape_id(), shape.as_str());
    prop_assert!(!shape.shape_id().is_empty());
    prop_assert!(
        shape
            .shape_id()
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
        "{} has a shape id that is not a plain ASCII identifier",
        status.as_str()
    );

    prop_assert!(!label.is_empty());
    prop_assert_eq!(label, label.trim());
    prop_assert!(
        label
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' '),
        "{} has a label with a non-printable or non-ASCII character: {label:?}",
        status.as_str()
    );
    prop_assert!(
        STATUS_LABELS.contains(&label),
        "{} has a label outside the plain-language status labels: {label:?}",
        status.as_str()
    );
    Ok(())
}

fn assert_explicit_missing_evidence(missing: usize) -> Result<(), TestCaseError> {
    let label = missing_evidence_label(missing);
    let expected = match missing {
        0 => "All required evidence present".to_owned(),
        1 => "1 required item missing".to_owned(),
        count => format!("{count} required items missing"),
    };
    prop_assert_eq!(&label, &expected);
    prop_assert!(!label.is_empty());
    prop_assert!(
        label
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' '),
        "{label:?} is not printable ASCII"
    );
    prop_assert!(
        !label.contains("item(s)"),
        "{label:?} uses a placeholder instead of explicit phrasing"
    );

    if missing == 0 {
        prop_assert!(!label.bytes().any(|byte| byte.is_ascii_digit()));
    } else {
        let count_text = missing.to_string();
        prop_assert!(label.contains("required"));
        prop_assert!(label.contains("missing"));
        prop_assert!(label.contains("item"));
        prop_assert!(
            label.contains(count_text.as_str()),
            "{label:?} does not state the count {missing}"
        );
        if missing == 1 {
            prop_assert!(!label.contains("items"));
        } else {
            prop_assert!(label.contains("items"));
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 17.7, 19.2, 19.3**
    #[test]
    fn distinct_statuses_keep_distinct_badges_and_explicit_text(
        any_pair in distinct_pair(&STATUSES),
        step_pair in distinct_pair(&STEP_STATUSES),
        run_pair in distinct_pair(&RUN_STATUSES),
        status in prop::sample::select(STATUSES.to_vec()),
        missing in prop_oneof![
            3 => prop::sample::select(vec![0_usize, 1, 2, 3, 7, 42, usize::MAX]),
            4 => 0_usize..64,
            1 => any::<usize>(),
        ],
    ) {
        for (left, right) in [any_pair, step_pair, run_pair] {
            assert_badge_and_label(left)?;
            assert_badge_and_label(right)?;

            prop_assert_ne!(
                BadgeShape::for_status(left),
                BadgeShape::for_status(right),
                "{} and {} share a badge shape",
                left.as_str(),
                right.as_str()
            );
            prop_assert_ne!(
                BadgeShape::for_status(left).shape_id(),
                BadgeShape::for_status(right).shape_id(),
                "{} and {} share a shape id",
                left.as_str(),
                right.as_str()
            );

            // Color is not an input to the badge mapping. Distinct statuses
            // must remain distinguishable by shape and words alone.
            prop_assert_ne!(
                non_color_signature(left),
                non_color_signature(right),
                "{} and {} are distinguishable only by color",
                left.as_str(),
                right.as_str()
            );
        }

        assert_badge_and_label(status)?;
        assert_explicit_missing_evidence(missing)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_status_has_a_distinct_non_color_representation() {
        for (index, left) in STATUSES.iter().copied().enumerate() {
            assert_badge_and_label(left).expect("status badge and label are present");
            for right in STATUSES.iter().copied().skip(index + 1) {
                assert_ne!(
                    BadgeShape::for_status(left).shape_id(),
                    BadgeShape::for_status(right).shape_id(),
                    "{} and {} share a shape id",
                    left.as_str(),
                    right.as_str()
                );
                assert_ne!(
                    non_color_signature(left),
                    non_color_signature(right),
                    "{} and {} are distinguishable only by color",
                    left.as_str(),
                    right.as_str()
                );
            }
        }
        assert_eq!(BadgeShape::ALL.len(), STATUSES.len());
    }

    #[test]
    fn missing_evidence_examples_keep_explicit_count_and_pluralization() {
        let examples = [
            (0, "All required evidence present"),
            (1, "1 required item missing"),
            (2, "2 required items missing"),
            (7, "7 required items missing"),
        ];
        for (missing, expected) in examples {
            assert_eq!(missing_evidence_label(missing), expected);
            assert_explicit_missing_evidence(missing).expect("explicit phrasing");
        }
    }
}
