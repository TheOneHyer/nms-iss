// Feature: probe-workbench, Property 10: Contrast ratio
//! Property 10: Contrast ratio.
//!
//! **Validates: Requirements 18.3, 18.4**
//!
//! Generated sRGB colors exercise every 8-bit channel value, including the
//! sRGB linearization threshold. Luminance and contrast are compared with an
//! independent WCAG 2.2 calculation. The ratio is symmetric, reaches its
//! identity value of 1 for equal colors, stays in the WCAG `1..=21` range, and
//! grows as the luminance difference between two colors grows. The delivered
//! Light and Dark palettes are also checked directly against the 4.5:1 body
//! text and 3:1 large-text, boundary, badge, and focus thresholds.

use iss_logic::workbench_theme::{
    DARK_PALETTE, LIGHT_PALETTE, MIN_BODY_TEXT_CONTRAST, MIN_LARGE_TEXT_CONTRAST,
    MIN_NON_TEXT_CONTRAST, Palette, Rgb, check_palette, contrast_ratio, relative_luminance,
};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;

const CASES: u32 = 256;
const EPSILON: f64 = 1e-12;

/// An independently written WCAG 2.2 relative-luminance calculation. This
/// deliberately uses the sRGB piecewise transfer function directly rather
/// than calling the implementation's channel conversion.
fn reference_luminance(color: Rgb) -> f64 {
    fn linear_channel(channel: u8) -> f64 {
        let encoded = f64::from(channel) / 255.0;
        if encoded <= 0.04045 {
            encoded / 12.92
        } else {
            ((encoded + 0.055) / 1.055).powf(2.4)
        }
    }

    0.2126 * linear_channel(color.r)
        + 0.7152 * linear_channel(color.g)
        + 0.0722 * linear_channel(color.b)
}

/// The WCAG ratio from the independent luminance calculation, with the
/// lighter color always in the numerator.
fn reference_ratio(a: Rgb, b: Rgb) -> f64 {
    let a = reference_luminance(a);
    let b = reference_luminance(b);
    let lighter = a.max(b);
    let darker = a.min(b);
    (lighter + 0.05) / (darker + 0.05)
}

fn assert_close(actual: f64, expected: f64) -> Result<(), TestCaseError> {
    let tolerance = EPSILON * expected.abs().max(1.0);
    prop_assert!(
        (actual - expected).abs() <= tolerance,
        "actual {actual:.15} differs from expected {expected:.15} by more than {tolerance:.3e}"
    );
    Ok(())
}

fn srgb_color() -> impl Strategy<Value = Rgb> {
    (any::<u8>(), any::<u8>(), any::<u8>()).prop_map(|(r, g, b)| Rgb::new(r, g, b))
}

/// Checks every delivered role directly against the WCAG threshold, then
/// ensures `check_palette` reports no failing pair for either theme.
fn assert_delivered_palettes_pass() -> Result<(), TestCaseError> {
    for palette in [&LIGHT_PALETTE, &DARK_PALETTE] {
        assert_palette_thresholds(palette)?;
        let failures = check_palette(palette);
        prop_assert!(
            failures.is_empty(),
            "{} palette has contrast failures: {failures:?}",
            palette.name
        );
    }
    Ok(())
}

fn assert_palette_thresholds(palette: &Palette) -> Result<(), TestCaseError> {
    let backgrounds = [
        ("background", palette.background),
        ("surface", palette.surface),
    ];
    let body_roles = [
        ("body text", palette.text, MIN_BODY_TEXT_CONTRAST),
        ("muted text", palette.muted_text, MIN_BODY_TEXT_CONTRAST),
    ];
    let non_text_roles = [
        ("large text", palette.large_text, MIN_LARGE_TEXT_CONTRAST),
        ("control boundary", palette.border, MIN_NON_TEXT_CONTRAST),
        ("status badge", palette.badge, MIN_NON_TEXT_CONTRAST),
        ("focus indicator", palette.focus, MIN_NON_TEXT_CONTRAST),
    ];

    for (role, foreground, required) in body_roles.into_iter().chain(non_text_roles) {
        for (background_name, background) in backgrounds {
            let ratio = reference_ratio(foreground, background);
            prop_assert!(
                ratio >= required,
                "{} {role} on {background_name} has contrast {ratio:.6}, below {required}:1",
                palette.name
            );
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 18.3, 18.4**
    #[test]
    fn wcag_luminance_ratio_and_palettes_hold_for_generated_srgb_colors(
        first in srgb_color(),
        second in srgb_color(),
        third in srgb_color(),
    ) {
        for color in [first, second, third] {
            let luminance = relative_luminance(color);
            assert_close(luminance, reference_luminance(color))?;
            prop_assert!((0.0..=1.0).contains(&luminance));

            // Identity: a color has the minimum contrast with itself.
            assert_close(contrast_ratio(color, color), 1.0)?;
        }

        for (a, b) in [(first, second), (first, third), (second, third)] {
            let expected = reference_ratio(a, b);
            let ratio = contrast_ratio(a, b);

            // Independent formula, symmetry, and the WCAG range.
            assert_close(ratio, expected)?;
            assert_close(ratio, contrast_ratio(b, a))?;
            prop_assert!((1.0..=21.0).contains(&ratio));

            // Ordering: the lighter luminance is the numerator.
            let a_luminance = reference_luminance(a);
            let b_luminance = reference_luminance(b);
            let lighter = a_luminance.max(b_luminance);
            let darker = a_luminance.min(b_luminance);
            assert_close(ratio, (lighter + 0.05) / (darker + 0.05))?;
        }

        // Ordering is monotone when the darker color becomes darker or the
        // lighter color becomes lighter. Sorting by the independent luminance
        // makes that relationship explicit without reusing the implementation.
        let mut colors = [first, second, third];
        colors.sort_by(|left, right| {
            reference_luminance(*left).total_cmp(&reference_luminance(*right))
        });
        let [darkest, middle, lightest] = colors;
        prop_assert!(reference_luminance(darkest) <= reference_luminance(middle));
        prop_assert!(reference_luminance(middle) <= reference_luminance(lightest));
        prop_assert!(
            contrast_ratio(darkest, lightest) >= contrast_ratio(darkest, middle)
        );
        prop_assert!(
            contrast_ratio(darkest, lightest) >= contrast_ratio(middle, lightest)
        );

        // WCAG anchors: every color lies between black and white contrast.
        let black = Rgb::new(0, 0, 0);
        let white = Rgb::new(255, 255, 255);
        prop_assert!(contrast_ratio(first, black) <= 21.0);
        prop_assert!(contrast_ratio(first, white) <= 21.0);
        assert_close(reference_ratio(black, white), 21.0)?;

        assert_delivered_palettes_pass()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivered_palettes_meet_each_wcag_aa_threshold() {
        assert_delivered_palettes_pass().expect("delivered palettes pass AA");
    }
}
