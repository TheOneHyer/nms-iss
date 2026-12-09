// Feature: probe-workbench, Property 11: Duration formatting
//! Property 11: Duration formatting.
//!
//! **Validates: Requirements 9.5, 17.6**
//!
//! Generated durations cover sub-second truncation, whole-second and
//! minute boundaries, the one-hour change from `m:ss` to `h:mm`, ordinary
//! multi-hour values, and large values through `u64::MAX`. Each result is
//! checked against an independently derived rendering, its bucket-specific
//! shape is parsed and validated, and pairs of instants are checked for
//! non-decreasing displayed time. Output must never be a raw millisecond
//! count, and formatting must not panic for any `u64` input.

use iss_logic::workbench_theme::format_duration;
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;

const CASES: u32 = 256;
const SECOND_MS: u64 = 1_000;
const MINUTE_MS: u64 = 60 * SECOND_MS;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const DAY_MS: u64 = 24 * HOUR_MS;
const YEAR_MS: u64 = 365 * DAY_MS;

const BOUNDARIES: &[u64] = &[
    0,
    1,
    999,
    SECOND_MS,
    SECOND_MS + 1,
    59 * SECOND_MS,
    MINUTE_MS - 1,
    MINUTE_MS,
    MINUTE_MS + 1,
    61 * SECOND_MS,
    213_647,
    HOUR_MS - 2,
    HOUR_MS - 1,
    HOUR_MS,
    HOUR_MS + 1,
    HOUR_MS + 59 * SECOND_MS,
    HOUR_MS + MINUTE_MS,
    DAY_MS - 1,
    DAY_MS,
    u64::MAX - 1,
    u64::MAX,
];

fn duration_ms() -> impl Strategy<Value = u64> {
    prop_oneof![
        7 => prop::sample::select(BOUNDARIES.to_vec()),
        2 => 0..SECOND_MS,
        2 => SECOND_MS..MINUTE_MS,
        3 => MINUTE_MS..HOUR_MS,
        2 => HOUR_MS..=DAY_MS,
        1 => DAY_MS..=YEAR_MS,
        1 => any::<u64>(),
    ]
}

/// The required rendering derived directly from elapsed whole units. The
/// implementation's branching is deliberately not called here.
fn expected_rendering(ms: u64) -> String {
    let elapsed_seconds = ms / SECOND_MS;
    if elapsed_seconds < 60 {
        return format!("{elapsed_seconds}s");
    }

    if elapsed_seconds < 60 * 60 {
        let minutes = elapsed_seconds / 60;
        let seconds = elapsed_seconds % 60;
        return format!("{minutes}:{seconds:02}");
    }

    let elapsed_minutes = ms / MINUTE_MS;
    let hours = elapsed_minutes / 60;
    let minutes = elapsed_minutes % 60;
    format!("{hours}:{minutes:02}")
}

fn parse_decimal(text: &str, description: &str) -> Result<u64, TestCaseError> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(TestCaseError::fail(format!(
            "{description} {text:?} is not a nonempty decimal integer"
        )));
    }
    text.parse::<u64>().map_err(|error| {
        TestCaseError::fail(format!("{description} {text:?} does not fit u64: {error}"))
    })
}

fn parse_clock(text: &str) -> Result<(u64, u64, &str, &str), TestCaseError> {
    let (major, minor) = text
        .split_once(':')
        .ok_or_else(|| TestCaseError::fail(format!("{text:?} has no clock separator")))?;
    let major_value = parse_decimal(major, "clock major unit")?;
    let minor_value = parse_decimal(minor, "clock minor unit")?;
    Ok((major_value, minor_value, major, minor))
}

/// Validates the exact unit shape and returns how many whole seconds the
/// displayed value represents. At and above one hour the display is whole
/// minutes, so the represented seconds advance in 60-second increments.
fn displayed_whole_seconds(ms: u64, rendered: &str) -> Result<u64, TestCaseError> {
    let elapsed_seconds = ms / SECOND_MS;

    if elapsed_seconds < 60 {
        let digits = rendered.strip_suffix('s').ok_or_else(|| {
            TestCaseError::fail(format!(
                "{rendered:?} for {ms} ms does not use the below-one-minute Ns form"
            ))
        })?;
        let seconds = parse_decimal(digits, "whole seconds")?;
        prop_assert_eq!(digits, seconds.to_string());
        prop_assert_eq!(seconds, elapsed_seconds);
        return Ok(seconds);
    }

    let (major, minor, major_text, minor_text) = parse_clock(rendered)?;
    prop_assert_eq!(
        minor_text.len(),
        2,
        "minor unit must use exactly two digits"
    );
    prop_assert!(minor < 60, "minor unit {minor} is outside 0..=59");

    if elapsed_seconds < 60 * 60 {
        prop_assert_eq!(major, elapsed_seconds / 60);
        prop_assert_eq!(minor, elapsed_seconds % 60);
        prop_assert!((1..=59).contains(&major));
        prop_assert_eq!(major_text, major.to_string());
        Ok(major * 60 + minor)
    } else {
        let elapsed_minutes = ms / MINUTE_MS;
        prop_assert_eq!(major, elapsed_minutes / 60);
        prop_assert_eq!(minor, elapsed_minutes % 60);
        prop_assert!(major >= 1);
        prop_assert_eq!(major_text, major.to_string());
        Ok(major * 60 * 60 + minor * 60)
    }
}

fn render_without_panic(ms: u64) -> Result<String, TestCaseError> {
    std::panic::catch_unwind(|| format_duration(ms))
        .map_err(|_| TestCaseError::fail(format!("format_duration({ms}) panicked")))
}

fn assert_not_raw_milliseconds(ms: u64, rendered: &str) -> Result<(), TestCaseError> {
    prop_assert!(
        !rendered.contains("ms"),
        "{rendered:?} contains a millisecond unit"
    );
    prop_assert!(
        rendered != ms.to_string(),
        "{rendered:?} is the bare input millisecond count"
    );
    prop_assert!(
        !rendered.bytes().all(|byte| byte.is_ascii_digit()),
        "{rendered:?} is a bare number with no display unit"
    );
    prop_assert!(
        rendered
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b':' || byte == b's'),
        "{rendered:?} contains unexpected characters"
    );
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 9.5, 17.6**
    #[test]
    fn duration_uses_the_required_units_and_is_monotone(
        first_ms in duration_ms(),
        second_ms in duration_ms(),
    ) {
        let first = render_without_panic(first_ms)?;
        let second = render_without_panic(second_ms)?;

        prop_assert_eq!(&first, &expected_rendering(first_ms));
        prop_assert_eq!(&second, &expected_rendering(second_ms));
        assert_not_raw_milliseconds(first_ms, &first)?;
        assert_not_raw_milliseconds(second_ms, &second)?;

        let first_display_seconds = displayed_whole_seconds(first_ms, &first)?;
        let second_display_seconds = displayed_whole_seconds(second_ms, &second)?;

        let (earlier, earlier_display, later, later_display) = if first_ms <= second_ms {
            (first_ms, first_display_seconds, second_ms, second_display_seconds)
        } else {
            (second_ms, second_display_seconds, first_ms, first_display_seconds)
        };
        prop_assert!(
            earlier_display <= later_display,
            "display went backwards: {earlier} ms rendered as {earlier_display}s, \
             then {later} ms rendered as {later_display}s"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bucket_boundary_has_its_exact_required_rendering() {
        for &ms in BOUNDARIES {
            let rendered = render_without_panic(ms).expect("boundary must not panic");
            assert_eq!(rendered, expected_rendering(ms));
            displayed_whole_seconds(ms, &rendered).expect("boundary rendering must be valid");
        }
    }
}
