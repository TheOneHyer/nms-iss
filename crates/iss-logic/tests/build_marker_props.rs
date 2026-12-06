//! Property tests for the game-build marker extractor.

// Feature: project-foundation, Property 2: Game-build marker extractor finds exactly the embedded build

use iss_logic::build_marker::{LOOK_BACK, MARKER, build_from_bytes};
use proptest::prelude::*;

fn contains_marker(buf: &[u8]) -> bool {
    buf.windows(MARKER.len()).any(|w| w == MARKER)
}

/// Random bytes that do not contain the marker.
fn padding() -> impl Strategy<Value = Vec<u8>> {
    proptest::collection::vec(any::<u8>(), 0..256)
        .prop_filter("padding must not contain the marker", |p| {
            !contains_marker(p)
        })
}

/// Padding placed before the digit run: no marker, and it does not end in a digit,
/// so it cannot extend the digit run.
fn prefix() -> impl Strategy<Value = Vec<u8>> {
    padding().prop_filter("prefix must not end in a digit", |p| {
        p.last().is_none_or(|b| !b.is_ascii_digit())
    })
}

/// A digit run and a non-digit separator that together fit in the look-back window.
fn digits_and_separator() -> impl Strategy<Value = (String, Vec<u8>)> {
    proptest::string::string_regex("[0-9]{1,12}")
        .expect("valid regex")
        .prop_flat_map(|digits| {
            let max_sep = LOOK_BACK - digits.len();
            let sep = proptest::collection::vec(
                any::<u8>().prop_filter("non-digit", |b| !b.is_ascii_digit()),
                0..=max_sep,
            )
            .prop_filter("separator must not contain the marker", |s| {
                !contains_marker(s)
            });
            (Just(digits), sep)
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 20.4, 20.5**
    ///
    /// prefix + digits + separator + marker + suffix yields exactly the digit run.
    #[test]
    fn finds_exactly_the_embedded_build(
        pre in prefix(),
        (digits, sep) in digits_and_separator(),
        suffix in proptest::collection::vec(any::<u8>(), 0..256),
    ) {
        let mut buf = pre;
        buf.extend_from_slice(digits.as_bytes());
        buf.extend_from_slice(&sep);
        buf.extend_from_slice(MARKER);
        buf.extend_from_slice(&suffix);
        prop_assert_eq!(build_from_bytes(&buf), Some(digits));
    }

    /// **Validates: Requirements 20.4, 20.5**
    ///
    /// A buffer without the marker yields no build, even with digits and a truncated marker.
    #[test]
    fn no_marker_means_no_build(
        pad in padding(),
        digits in "[0-9]{0,12}",
        cut in 0..MARKER.len(),
    ) {
        let mut buf = pad;
        buf.extend_from_slice(digits.as_bytes());
        buf.extend_from_slice(&MARKER[..cut]);
        prop_assume!(!contains_marker(&buf));
        prop_assert_eq!(build_from_bytes(&buf), None);
    }
}
