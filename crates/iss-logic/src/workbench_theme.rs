//! Theme palettes, WCAG contrast, plain-language status, duration, and glyphs.
//!
//! This module is the pure presentation-decision layer for the Workbench's
//! accessibility requirements. It defines:
//!
//! - the Light, Dark, and System [`Theme`] values and the two delivered
//!   [`Palette`]s, [`LIGHT_PALETTE`] and [`DARK_PALETTE`];
//! - [`relative_luminance`] and [`contrast_ratio`] for sRGB colors, and
//!   [`check_palette`] for the WCAG 2.2 AA body-text, large-text, boundary,
//!   badge, and focus checks;
//! - [`format_duration`] for human-readable elapsed time (whole seconds below
//!   one minute, `m:ss` below one hour, and `h:mm` from one hour), never a raw
//!   millisecond count;
//! - [`escape_undrawable`] so a character no loaded font can draw becomes
//!   `[U+XXXX]` instead of an empty box;
//! - [`BadgeShape`] and [`status_label`] so every status has a distinct vector
//!   shape and a plain-language label in addition to color.
//!
//! Everything here is pure and deterministic: no Windows, font, GUI, clock,
//! or filesystem input. The platform theme resolver and egui renderer use
//! these values in `iss-companion`.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::companion_run::CompletionStatus;

/// Minimum WCAG 2.2 AA contrast for normal body text (1.4.3).
pub const MIN_BODY_TEXT_CONTRAST: f64 = 4.5;
/// Minimum WCAG 2.2 AA contrast for large text (1.4.3).
pub const MIN_LARGE_TEXT_CONTRAST: f64 = 3.0;
/// Minimum WCAG 2.2 AA contrast for control boundaries, badges, and focus
/// indicators (1.4.11).
pub const MIN_NON_TEXT_CONTRAST: f64 = 3.0;

/// One 8-bit-per-channel sRGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    /// Creates an sRGB color from its red, green, and blue channels.
    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// The channels in red, green, blue order.
    #[must_use]
    pub const fn channels(self) -> [u8; 3] {
        [self.r, self.g, self.b]
    }
}

impl From<[u8; 3]> for Rgb {
    fn from(channels: [u8; 3]) -> Self {
        Self::new(channels[0], channels[1], channels[2])
    }
}

impl From<Rgb> for [u8; 3] {
    fn from(color: Rgb) -> Self {
        color.channels()
    }
}

/// The user's theme choice.
///
/// `System` follows the Windows app light/dark mode in the platform adapter;
/// it has no single palette until the caller supplies that state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    /// Always use [`LIGHT_PALETTE`].
    Light,
    /// Always use [`DARK_PALETTE`].
    #[default]
    Dark,
    /// Follow the Windows app mode supplied by the platform adapter.
    System,
}

impl Theme {
    /// Every theme choice in settings order.
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::System];

    /// Stable label used by settings and accessible names.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::System => "system",
        }
    }

    /// Parses a stable theme label.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|theme| theme.as_str() == text)
    }

    /// The explicit palette for this theme, or `None` for [`Self::System`].
    #[must_use]
    pub const fn palette(self) -> Option<&'static Palette> {
        match self {
            Self::Light => Some(&LIGHT_PALETTE),
            Self::Dark => Some(&DARK_PALETTE),
            Self::System => None,
        }
    }

    /// Resolves the palette, using `system_dark` only for [`Self::System`].
    #[must_use]
    pub const fn resolve(self, system_dark: bool) -> &'static Palette {
        match self {
            Self::Dark => &DARK_PALETTE,
            Self::System if system_dark => &DARK_PALETTE,
            Self::Light | Self::System => &LIGHT_PALETTE,
        }
    }

    /// Alias for [`Self::resolve`].
    #[must_use]
    pub const fn palette_for(self, system_dark: bool) -> &'static Palette {
        self.resolve(system_dark)
    }
}

/// The named colors of one theme.
///
/// `background` is the window background and `surface` is a panel, card, or
/// control background. Body and large text are checked against both; control
/// boundaries, status badges, and the focus indicator are checked against both
/// adjacent background roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Human-readable palette name.
    pub name: &'static str,
    /// Window background.
    pub background: Rgb,
    /// Panel and control background.
    pub surface: Rgb,
    /// Normal-weight body text.
    pub text: Rgb,
    /// Secondary body text.
    pub muted_text: Rgb,
    /// Heading or other large text.
    pub large_text: Rgb,
    /// Control boundaries and separators.
    pub border: Rgb,
    /// Status badge vector color.
    pub badge: Rgb,
    /// Keyboard focus indicator.
    pub focus: Rgb,
}

impl Palette {
    /// The delivered Dark palette.
    #[must_use]
    pub const fn dark() -> &'static Self {
        &DARK_PALETTE
    }

    /// The delivered Light palette.
    #[must_use]
    pub const fn light() -> &'static Self {
        &LIGHT_PALETTE
    }
}

/// The delivered Light palette (WCAG 2.2 AA for the documented pairs).
pub static LIGHT_PALETTE: Palette = Palette {
    name: "light",
    background: Rgb::new(245, 247, 250),
    surface: Rgb::new(255, 255, 255),
    text: Rgb::new(21, 25, 30),
    muted_text: Rgb::new(68, 80, 95),
    large_text: Rgb::new(138, 75, 0),
    border: Rgb::new(91, 102, 117),
    badge: Rgb::new(11, 92, 173),
    focus: Rgb::new(154, 78, 0),
};

/// The delivered Dark palette (WCAG 2.2 AA for the documented pairs).
pub static DARK_PALETTE: Palette = Palette {
    name: "dark",
    background: Rgb::new(17, 20, 24),
    surface: Rgb::new(27, 31, 38),
    text: Rgb::new(245, 247, 250),
    muted_text: Rgb::new(198, 206, 218),
    large_text: Rgb::new(255, 209, 102),
    border: Rgb::new(142, 153, 171),
    badge: Rgb::new(130, 207, 255),
    focus: Rgb::new(255, 176, 32),
};

/// Alias for [`DARK_PALETTE`].
pub use DARK_PALETTE as DARK;
/// Alias for [`LIGHT_PALETTE`].
pub use LIGHT_PALETTE as LIGHT;

/// One palette pair that did not meet its required contrast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContrastFailure {
    /// Foreground role name.
    pub foreground: &'static str,
    /// Adjacent background role name.
    pub background: &'static str,
    /// Measured contrast ratio.
    pub ratio: f64,
    /// Required minimum ratio.
    pub required: f64,
}

/// Checks the WCAG contrast pairs of `palette`.
///
/// Normal body text and muted text must reach 4.5:1 against both the window
/// background and the surface. Large text, control boundaries, badge colors,
/// and the focus indicator must reach 3:1 against both adjacent backgrounds.
/// An empty vector means every documented pair passes.
#[must_use]
pub fn check_palette(palette: &Palette) -> Vec<ContrastFailure> {
    let backgrounds = [
        ("background", palette.background),
        ("surface", palette.surface),
    ];
    let body_roles = [
        ("body text", palette.text),
        ("muted text", palette.muted_text),
    ];
    let non_text_roles = [
        ("large text", palette.large_text, MIN_LARGE_TEXT_CONTRAST),
        ("control boundary", palette.border, MIN_NON_TEXT_CONTRAST),
        ("status badge", palette.badge, MIN_NON_TEXT_CONTRAST),
        ("focus indicator", palette.focus, MIN_NON_TEXT_CONTRAST),
    ];

    let mut failures = Vec::new();
    for (foreground_name, foreground) in body_roles {
        for (background_name, background) in backgrounds {
            check_pair(
                &mut failures,
                foreground_name,
                foreground,
                background_name,
                background,
                MIN_BODY_TEXT_CONTRAST,
            );
        }
    }
    for (foreground_name, foreground, required) in non_text_roles {
        for (background_name, background) in backgrounds {
            check_pair(
                &mut failures,
                foreground_name,
                foreground,
                background_name,
                background,
                required,
            );
        }
    }
    failures
}

fn check_pair(
    failures: &mut Vec<ContrastFailure>,
    foreground_name: &'static str,
    foreground: Rgb,
    background_name: &'static str,
    background: Rgb,
    required: f64,
) {
    let ratio = contrast_ratio(foreground, background);
    if ratio < required {
        failures.push(ContrastFailure {
            foreground: foreground_name,
            background: background_name,
            ratio,
            required,
        });
    }
}

/// WCAG 2.2 relative luminance of an sRGB color.
///
/// Channels are linearized at the 0.04045 threshold, then weighted
/// `0.2126 R + 0.7152 G + 0.0722 B`.
#[must_use]
pub fn relative_luminance(color: Rgb) -> f64 {
    let r = linearize(color.r);
    let g = linearize(color.g);
    let b = linearize(color.b);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn linearize(channel: u8) -> f64 {
    let value = f64::from(channel) / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG 2.2 contrast ratio `(L1 + 0.05) / (L2 + 0.05)`.
///
/// The result is symmetric in its arguments and lies in `1.0..=21.0`; black
/// against white returns 21.
#[must_use]
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let left = relative_luminance(a);
    let right = relative_luminance(b);
    let (lighter, darker) = if left >= right {
        (left, right)
    } else {
        (right, left)
    };
    (lighter + 0.05) / (darker + 0.05)
}

/// Formats a nonnegative millisecond duration for status display.
///
/// Below 60 seconds: whole seconds (`0s` through `59s`). Below one hour:
/// `m:ss` (`1:00` through `59:59`). From one hour: `h:mm` (`1:00`, `2:05`,
/// and so on). Milliseconds are truncated to whole seconds and never shown.
#[must_use]
pub fn format_duration(ms: u64) -> String {
    let total_seconds = ms / 1_000;
    if total_seconds < 60 {
        return format!("{total_seconds}s");
    }

    let total_minutes = total_seconds / 60;
    if total_minutes < 60 {
        let seconds = total_seconds % 60;
        return format!("{total_minutes}:{seconds:02}");
    }

    let hours = total_minutes / 60;
    let minutes = total_minutes % 60;
    format!("{hours}:{minutes:02}")
}

/// Replaces every character `drawable` rejects with `[U+XXXX]`.
///
/// Covered characters are copied unchanged, so printable ASCII with full font
/// coverage is the identity. The code point is uppercase hexadecimal with at
/// least four digits; non-BMP characters use their full value.
#[must_use]
pub fn escape_undrawable(text: &str, drawable: impl Fn(char) -> bool) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if drawable(character) {
            escaped.push(character);
        } else {
            write!(escaped, "[U+{:04X}]", u32::from(character))
                .expect("writing to a String cannot fail");
        }
    }
    escaped
}

/// Distinct vector shapes for `Status_Badge` rendering.
///
/// The shape is an id, not a font glyph. Every [`CompletionStatus`] maps to a
/// distinct id, and the paired [`status_label`] always supplies words, so the
/// status never depends on color alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BadgeShape {
    /// Empty circle: not started.
    Circle,
    /// Half-filled circle: in progress.
    HalfCircle,
    /// Diamond: reopened.
    Diamond,
    /// Check inside a circle: completed run.
    CheckCircle,
    /// Triangle: completed with gaps.
    Triangle,
    /// Filled circle: complete step.
    FilledCircle,
    /// Inverted triangle: complete step with gaps.
    InvertedTriangle,
    /// Horizontal dash: not covered.
    Dash,
    /// Square: blocked.
    Square,
}

impl BadgeShape {
    /// Every badge shape, in declaration order.
    pub const ALL: [Self; 9] = [
        Self::Circle,
        Self::HalfCircle,
        Self::Diamond,
        Self::CheckCircle,
        Self::Triangle,
        Self::FilledCircle,
        Self::InvertedTriangle,
        Self::Dash,
        Self::Square,
    ];

    /// Stable vector shape id for the renderer.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Circle => "circle",
            Self::HalfCircle => "half-circle",
            Self::Diamond => "diamond",
            Self::CheckCircle => "check-circle",
            Self::Triangle => "triangle",
            Self::FilledCircle => "filled-circle",
            Self::InvertedTriangle => "inverted-triangle",
            Self::Dash => "dash",
            Self::Square => "square",
        }
    }

    /// Alias for [`Self::as_str`], named for the renderer's shape id.
    #[must_use]
    pub const fn shape_id(self) -> &'static str {
        self.as_str()
    }

    /// The distinct badge shape for `status`.
    #[must_use]
    pub const fn for_status(status: CompletionStatus) -> Self {
        match status {
            CompletionStatus::NotStarted => Self::Circle,
            CompletionStatus::InProgress => Self::HalfCircle,
            CompletionStatus::Reopened => Self::Diamond,
            CompletionStatus::Completed => Self::CheckCircle,
            CompletionStatus::CompletedWithGaps => Self::Triangle,
            CompletionStatus::Complete => Self::FilledCircle,
            CompletionStatus::CompleteWithGaps => Self::InvertedTriangle,
            CompletionStatus::NotCovered => Self::Dash,
            CompletionStatus::Blocked => Self::Square,
        }
    }
}

impl From<CompletionStatus> for BadgeShape {
    fn from(status: CompletionStatus) -> Self {
        Self::for_status(status)
    }
}

/// The plain-language label for a step or run status.
///
/// The step and run variants of a completed status share the same visible
/// label: `Completed` and `Complete` are "Done"; their with-gaps variants are
/// "Done with gaps".
#[must_use]
pub const fn status_label(status: CompletionStatus) -> &'static str {
    match status {
        CompletionStatus::NotStarted => "Not started",
        CompletionStatus::InProgress => "In progress",
        CompletionStatus::Reopened => "Reopened",
        CompletionStatus::Completed | CompletionStatus::Complete => "Done",
        CompletionStatus::CompletedWithGaps | CompletionStatus::CompleteWithGaps => {
            "Done with gaps"
        }
        CompletionStatus::NotCovered => "Not covered",
        CompletionStatus::Blocked => "Blocked",
    }
}

/// Describes the remaining required evidence in plain language.
///
/// Zero returns `All required evidence present`; one uses the singular
/// `1 required item missing`; larger counts use `<n> required items missing`.
#[must_use]
pub fn missing_evidence_label(missing: usize) -> String {
    match missing {
        0 => "All required evidence present".to_owned(),
        1 => "1 required item missing".to_owned(),
        count => format!("{count} required items missing"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivered_light_and_dark_palettes_pass_every_aa_pair() {
        for palette in [&LIGHT_PALETTE, &DARK_PALETTE] {
            let failures = check_palette(palette);
            assert!(
                failures.is_empty(),
                "{} palette failed contrast checks: {failures:?}",
                palette.name
            );
        }
    }

    #[test]
    fn palette_check_reports_the_failing_pair_and_required_ratio() {
        let failing = Palette {
            name: "failing",
            background: Rgb::new(255, 255, 255),
            surface: Rgb::new(255, 255, 255),
            text: Rgb::new(200, 200, 200),
            muted_text: Rgb::new(0, 0, 0),
            large_text: Rgb::new(0, 0, 0),
            border: Rgb::new(0, 0, 0),
            badge: Rgb::new(0, 0, 0),
            focus: Rgb::new(0, 0, 0),
        };

        let failures = check_palette(&failing);
        assert_eq!(failures.len(), 2);
        assert!(failures.iter().all(|failure| {
            failure.foreground == "body text"
                && failure.required == MIN_BODY_TEXT_CONTRAST
                && failure.ratio < MIN_BODY_TEXT_CONTRAST
        }));
        assert!(
            failures
                .iter()
                .any(|failure| failure.background == "surface")
        );
    }

    #[test]
    fn luminance_and_contrast_match_wcag_anchors() {
        let black = Rgb::new(0, 0, 0);
        let white = Rgb::new(255, 255, 255);
        assert_eq!(relative_luminance(black), 0.0);
        assert!((relative_luminance(white) - 1.0).abs() < 1e-12);
        assert!((contrast_ratio(black, white) - 21.0).abs() < 1e-12);
        assert!((contrast_ratio(white, black) - 21.0).abs() < 1e-12);
        assert!((contrast_ratio(black, black) - 1.0).abs() < 1e-12);
        assert!((contrast_ratio(white, white) - 1.0).abs() < 1e-12);
        assert!((0.0..=1.0).contains(&relative_luminance(white)));
        assert!((1.0..=21.0).contains(&contrast_ratio(black, white)));
    }

    #[test]
    fn theme_resolution_uses_system_mode_only_for_system() {
        assert_eq!(Theme::Light.resolve(true), &LIGHT_PALETTE);
        assert_eq!(Theme::Dark.resolve(false), &DARK_PALETTE);
        assert_eq!(Theme::System.resolve(true), &DARK_PALETTE);
        assert_eq!(Theme::System.resolve(false), &LIGHT_PALETTE);
        assert_eq!(Theme::Light.palette(), Some(&LIGHT_PALETTE));
        assert_eq!(Theme::Dark.palette(), Some(&DARK_PALETTE));
        assert_eq!(Theme::System.palette(), None);
        assert_eq!(Theme::parse("light"), Some(Theme::Light));
        assert_eq!(Theme::parse("dark"), Some(Theme::Dark));
        assert_eq!(Theme::parse("system"), Some(Theme::System));
        assert_eq!(Theme::parse("auto"), None);
    }

    #[test]
    fn duration_uses_seconds_minutes_and_hours_without_milliseconds() {
        assert_eq!(format_duration(0), "0s");
        assert_eq!(format_duration(999), "0s");
        assert_eq!(format_duration(1_000), "1s");
        assert_eq!(format_duration(59_999), "59s");
        assert_eq!(format_duration(60_000), "1:00");
        assert_eq!(format_duration(61_000), "1:01");
        assert_eq!(format_duration(3_599_999), "59:59");
        assert_eq!(format_duration(3_600_000), "1:00");
        assert_eq!(format_duration(3_720_000), "1:02");
        assert_eq!(format_duration(36_000_000), "10:00");
        assert!(!format_duration(213_647).contains("ms"));
        assert_eq!(format_duration(213_647), "3:33");
    }

    #[test]
    fn glyph_escaping_preserves_drawable_text_and_escapes_other_code_points() {
        let ascii = "ISS Probe Workbench 123 !~";
        assert_eq!(escape_undrawable(ascii, |_| true), ascii);
        assert_eq!(
            escape_undrawable("A\u{25a1}B\u{1f600}", |character| character.is_ascii()),
            "A[U+25A1]B[U+1F600]"
        );
        assert_eq!(
            escape_undrawable("line\nbreak", |character| character != '\n'),
            "line[U+000A]break"
        );
        assert_eq!(escape_undrawable("", |_| false), "");
    }

    #[test]
    fn status_labels_are_plain_language_and_non_empty() {
        let expected = [
            (CompletionStatus::NotStarted, "Not started"),
            (CompletionStatus::InProgress, "In progress"),
            (CompletionStatus::Reopened, "Reopened"),
            (CompletionStatus::Completed, "Done"),
            (CompletionStatus::CompletedWithGaps, "Done with gaps"),
            (CompletionStatus::Complete, "Done"),
            (CompletionStatus::CompleteWithGaps, "Done with gaps"),
            (CompletionStatus::NotCovered, "Not covered"),
            (CompletionStatus::Blocked, "Blocked"),
        ];
        for (status, label) in expected {
            assert_eq!(status_label(status), label);
            assert!(label.is_ascii());
            assert_ne!(label, "");
            assert_ne!(BadgeShape::for_status(status).shape_id(), "");
        }
    }

    #[test]
    fn badge_shapes_are_distinct_for_distinct_statuses() {
        let statuses = [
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
        for (index, left) in statuses.iter().enumerate() {
            for right in &statuses[index + 1..] {
                assert_ne!(
                    BadgeShape::for_status(*left),
                    BadgeShape::for_status(*right),
                    "{left:?} and {right:?} share a badge shape"
                );
            }
        }
        assert_eq!(BadgeShape::ALL.len(), statuses.len());
    }

    #[test]
    fn missing_evidence_uses_plain_language_and_pluralization() {
        assert_eq!(missing_evidence_label(0), "All required evidence present");
        assert_eq!(missing_evidence_label(1), "1 required item missing");
        assert_eq!(missing_evidence_label(2), "2 required items missing");
        assert_eq!(missing_evidence_label(7), "7 required items missing");
    }
}
