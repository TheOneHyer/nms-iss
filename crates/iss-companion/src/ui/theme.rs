//! Workbench theme, fonts, text spacing, status badges, and glyph fallback.
//!
//! This is the egui-facing half of the accessibility design. The pure
//! decisions (palette contrast, duration, status labels, badge shape ids,
//! and glyph escaping) live in [`iss_logic::workbench_theme`]. This module
//! applies them:
//!
//! - [`apply`] installs the selected Light, Dark, or System [`Palette`], the
//!   text-size multiplier, the normal/wide spacing choice, and the discovered
//!   UI and monospace fonts. Under Windows high contrast it builds the
//!   palette from the platform's system colors.
//! - [`status_badge`] paints a vector [`BadgeShape`] beside a plain-language
//!   label, so status is never carried by color or by a font glyph.
//! - [`escape_for_family`] and [`monospace_label`] render characters no loaded
//!   font can draw as `[U+XXXX]` through
//!   [`iss_logic::workbench_theme::escape_undrawable`].
//!
//! Nothing here reads game or save data, captures a screen, or starts a
//! process. The platform adapters supply the theme snapshot and font bytes.

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, Response, Sense, Shape, Stroke,
    TextStyle, Ui, Vec2, WidgetInfo, WidgetText,
};
use iss_logic::companion_run::CompletionStatus;
use iss_logic::companion_view::FOCUS_STROKE_WIDTH;
use iss_logic::workbench_state::{Spacing, WorkbenchSettings};
use iss_logic::workbench_theme::{self, BadgeShape, Palette, Rgb, Theme, status_label};

use crate::platform::{FontSet, SystemColors, ThemeSnapshot};

/// Base regular-weight body size at 100 percent text size (Requirement 18.5).
pub const BASE_BODY_FONT_SIZE: f32 = 15.0;
/// Base regular-weight button size at 100 percent text size.
pub const BASE_BUTTON_FONT_SIZE: f32 = 15.0;
/// Base heading size at 100 percent text size.
pub const BASE_HEADING_FONT_SIZE: f32 = 20.0;
/// Base monospace size at 100 percent text size.
pub const BASE_MONOSPACE_FONT_SIZE: f32 = 15.0;
/// Base small-text size at 100 percent text size.
pub const BASE_SMALL_FONT_SIZE: f32 = 12.0;
/// Status badge square, at least the WCAG 24-by-24 target where interactive.
pub const BADGE_SIZE: f32 = 24.0;

const PALETTE_DATA_ID: &str = "iss-workbench-palette";
const METRICS_DATA_ID: &str = "iss-workbench-metrics";

/// Resolved text-size and spacing metrics for the current frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeMetrics {
    /// User text size in percent.
    pub text_size_percent: u16,
    /// Body font size in logical points, including the user multiplier.
    pub body_font_size: f32,
    /// Explicit line height for wide spacing, or `None` for the font default.
    pub line_height: Option<f32>,
    /// Extra letter spacing in logical points.
    pub letter_spacing: f32,
    /// Vertical space between paragraphs or widgets.
    pub paragraph_spacing: f32,
}

impl ThemeMetrics {
    /// Computes the metrics for one settings value.
    #[must_use]
    pub fn from_settings(settings: &WorkbenchSettings) -> Self {
        let scale = f32::from(settings.text_size_percent) / 100.0;
        let body = BASE_BODY_FONT_SIZE * scale;
        let wide = settings.spacing == Spacing::Wide;
        Self {
            text_size_percent: settings.text_size_percent,
            body_font_size: body,
            line_height: wide.then_some(body * 1.5),
            letter_spacing: if wide { body * 0.12 } else { 0.0 },
            paragraph_spacing: if wide {
                body * 2.0
            } else {
                egui::Spacing::default().item_spacing.y
            },
        }
    }

    /// True when the wide-spacing option is active.
    #[must_use]
    pub const fn is_wide(self) -> bool {
        self.line_height.is_some()
    }
}

impl Default for ThemeMetrics {
    fn default() -> Self {
        Self::from_settings(&WorkbenchSettings::default())
    }
}

/// The theme value installed in the egui context, used for change detection.
#[derive(Debug, Clone, PartialEq)]
pub struct AppliedTheme {
    /// Resolved palette, including a system-color palette under high contrast.
    pub palette: Palette,
    /// Theme choice from settings.
    pub theme: Theme,
    /// Text-size multiplier from settings.
    pub text_size_percent: u16,
    /// Spacing choice from settings.
    pub spacing: Spacing,
    /// Platform snapshot used to resolve the palette.
    pub snapshot: ThemeSnapshot,
    /// Revision of the injected font set.
    pub font_revision: u64,
    /// True when the resolved background is dark.
    pub dark_mode: bool,
}

/// Resolves the palette for one settings value and platform snapshot.
///
/// Windows high contrast takes precedence over Light/Dark/System and uses the
/// standard system color roles.
#[must_use]
pub fn resolve_palette(settings: &WorkbenchSettings, snapshot: &ThemeSnapshot) -> Palette {
    if snapshot.high_contrast {
        return palette_from_system(snapshot.colors);
    }
    *settings.theme.resolve(snapshot.theme.is_dark())
}

/// Builds the high-contrast palette from Windows system colors.
#[must_use]
pub fn palette_from_system(colors: SystemColors) -> Palette {
    Palette {
        name: "high-contrast",
        background: colors.window,
        surface: colors.button_face,
        text: colors.window_text,
        muted_text: colors.gray_text,
        large_text: colors.window_text,
        border: colors.window_frame,
        badge: colors.hot_light,
        focus: colors.highlight,
    }
}

/// True when a palette background is dark.
#[must_use]
pub fn palette_is_dark(palette: &Palette) -> bool {
    workbench_theme::relative_luminance(palette.background) < 0.5
}

/// Converts an sRGB [`Rgb`] to an egui color.
#[must_use]
pub fn color32(color: Rgb) -> Color32 {
    Color32::from_rgb(color.r, color.g, color.b)
}

/// Linear interpolation toward `other`, used only for non-text widget fills.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
#[must_use]
pub fn blend(base: Rgb, other: Rgb, amount: f32) -> Color32 {
    let amount = amount.clamp(0.0, 1.0);
    let channel = |a: u8, b: u8| {
        let value = f32::from(a) + (f32::from(b) - f32::from(a)) * amount;
        value.round().clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        channel(base.r, other.r),
        channel(base.g, other.g),
        channel(base.b, other.b),
    )
}

/// Builds egui font definitions for the discovered font set.
///
/// Selected Windows files become the first face of their family; egui's
/// bundled fonts remain as fallbacks. A role with no selected file leaves the
/// bundled fallback untouched.
#[must_use]
pub fn font_definitions(fonts: &FontSet) -> FontDefinitions {
    let mut definitions = FontDefinitions::default();
    if let Some(bytes) = fonts.ui.bytes() {
        definitions.font_data.insert(
            "iss-workbench-ui".to_owned(),
            std::sync::Arc::new(FontData::from_owned(bytes.to_vec())),
        );
        definitions
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "iss-workbench-ui".to_owned());
    }
    if let Some(bytes) = fonts.monospace.bytes() {
        definitions.font_data.insert(
            "iss-workbench-monospace".to_owned(),
            std::sync::Arc::new(FontData::from_owned(bytes.to_vec())),
        );
        definitions
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "iss-workbench-monospace".to_owned());
    }
    definitions
}

/// Builds the text-style table for `metrics` and `scale`.
fn text_styles(metrics: ThemeMetrics) -> Vec<(TextStyle, FontId)> {
    let scale = metrics.body_font_size / BASE_BODY_FONT_SIZE;
    vec![
        (
            TextStyle::Heading,
            FontId::new(BASE_HEADING_FONT_SIZE * scale, FontFamily::Proportional),
        ),
        (
            TextStyle::Body,
            FontId::new(BASE_BODY_FONT_SIZE * scale, FontFamily::Proportional),
        ),
        (
            TextStyle::Button,
            FontId::new(BASE_BUTTON_FONT_SIZE * scale, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(BASE_MONOSPACE_FONT_SIZE * scale, FontFamily::Monospace),
        ),
        (
            TextStyle::Small,
            FontId::new(BASE_SMALL_FONT_SIZE * scale, FontFamily::Proportional),
        ),
    ]
}

/// Applies `settings`, `snapshot`, and `fonts` to `ctx` when they differ from
/// the previously applied value.
///
/// The first call installs fonts. Later calls install fonts again only when
/// `font_revision` changes, which avoids rebuilding the glyph atlas every
/// frame. The function is safe to call every frame.
pub fn apply(
    ctx: &egui::Context,
    settings: &WorkbenchSettings,
    snapshot: ThemeSnapshot,
    fonts: &FontSet,
    font_revision: u64,
    applied: &mut Option<AppliedTheme>,
) {
    let palette = resolve_palette(settings, &snapshot);
    let dark_mode = palette_is_dark(&palette);
    let next = AppliedTheme {
        palette,
        theme: settings.theme,
        text_size_percent: settings.text_size_percent,
        spacing: settings.spacing,
        snapshot,
        font_revision,
        dark_mode,
    };
    if applied.as_ref() == Some(&next) {
        return;
    }

    let metrics = ThemeMetrics::from_settings(settings);
    let mut style = (*ctx.global_style()).clone();
    style.visuals = visuals_for(&next, &snapshot);
    style.spacing = egui::Spacing::default();
    if metrics.is_wide() {
        style.spacing.item_spacing.y = metrics.paragraph_spacing;
        style.spacing.icon_spacing = metrics.letter_spacing.max(4.0);
    }
    style.spacing.interact_size.x = style.spacing.interact_size.x.max(24.0);
    style.spacing.interact_size.y = style.spacing.interact_size.y.max(24.0);
    style.interaction.resize_grab_radius_side = style.interaction.resize_grab_radius_side.max(24.0);
    style.interaction.resize_grab_radius_corner =
        style.interaction.resize_grab_radius_corner.max(24.0);
    for (text_style, font_id) in text_styles(metrics) {
        style.text_styles.insert(text_style, font_id);
    }
    ctx.set_theme(if dark_mode {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    // Keep both egui theme slots identical so an OS light/dark notification
    // cannot replace the user's selected palette with egui's defaults.
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style.clone());
    ctx.set_global_style(style);

    if applied.as_ref().map(|previous| previous.font_revision) != Some(font_revision) {
        ctx.set_fonts(font_definitions(fonts));
    }

    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::unique(PALETTE_DATA_ID), palette);
        data.insert_temp(egui::Id::unique(METRICS_DATA_ID), metrics);
    });
    *applied = Some(next);
}

/// Builds egui visuals for the resolved palette.
fn visuals_for(applied: &AppliedTheme, snapshot: &ThemeSnapshot) -> egui::Visuals {
    let palette = applied.palette;
    let mut visuals = if applied.dark_mode {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.dark_mode = applied.dark_mode;
    visuals.override_text_color = Some(color32(palette.text));
    visuals.weak_text_color = Some(color32(palette.muted_text));

    visuals.panel_fill = color32(palette.background);
    visuals.window_fill = color32(palette.background);
    visuals.window_stroke = Stroke::new(1.0, color32(palette.border));
    visuals.faint_bg_color = color32(palette.surface);
    visuals.extreme_bg_color = color32(palette.surface);
    visuals.text_edit_bg_color = Some(color32(palette.surface));
    visuals.hyperlink_color = color32(palette.badge);
    visuals.warn_fg_color = color32(palette.large_text);
    visuals.error_fg_color = if snapshot.high_contrast {
        color32(palette.text)
    } else {
        error_color_for(&palette, applied.dark_mode)
    };

    let (selection_bg, selection_text) = if snapshot.high_contrast {
        (
            color32(snapshot.colors.highlight),
            color32(snapshot.colors.highlight_text),
        )
    } else {
        (
            blend(palette.surface, palette.badge, 0.25),
            color32(palette.text),
        )
    };
    visuals.selection.bg_fill = selection_bg;
    visuals.selection.stroke = Stroke::new(2.0, selection_text);

    let text = color32(palette.text);
    let border = color32(palette.border);
    let surface = color32(palette.surface);
    let hover = blend(palette.surface, palette.text, 0.06);
    let active = blend(palette.surface, palette.text, 0.12);
    let focus = color32(palette.focus);

    visuals.widgets.noninteractive.bg_fill = surface;
    visuals.widgets.noninteractive.weak_bg_fill = surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, text);

    visuals.widgets.inactive.bg_fill = surface;
    visuals.widgets.inactive.weak_bg_fill = surface;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, text);

    visuals.widgets.hovered.bg_fill = hover;
    visuals.widgets.hovered.weak_bg_fill = hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.5, focus);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5, text);

    visuals.widgets.active.bg_fill = active;
    visuals.widgets.active.weak_bg_fill = active;
    visuals.widgets.active.bg_stroke = Stroke::new(FOCUS_STROKE_WIDTH, focus);
    visuals.widgets.active.fg_stroke = Stroke::new(2.0, focus);
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = surface;
    visuals.widgets.open.weak_bg_fill = surface;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, border);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, text);
    visuals
}

fn error_color_for(_palette: &Palette, dark_mode: bool) -> Color32 {
    if dark_mode {
        color32(Rgb::new(255, 138, 128))
    } else {
        // Dark red keeps validation text readable on the light surface.
        color32(Rgb::new(176, 0, 32))
    }
}

/// Returns the palette installed by [`apply`], if any.
#[must_use]
pub fn active_palette(ctx: &egui::Context) -> Option<Palette> {
    ctx.data(|data| data.get_temp(egui::Id::unique(PALETTE_DATA_ID)))
}

/// Returns the text metrics installed by [`apply`], if any.
#[must_use]
pub fn active_metrics(ctx: &egui::Context) -> ThemeMetrics {
    ctx.data(|data| data.get_temp(egui::Id::unique(METRICS_DATA_ID)))
        .unwrap_or_default()
}

/// The current palette's badge color.
#[must_use]
pub fn badge_color(ctx: &egui::Context) -> Color32 {
    active_palette(ctx).map_or(Color32::LIGHT_BLUE, |palette| color32(palette.badge))
}

/// A palette-aware informational text color.
#[must_use]
pub fn info_color(ctx: &egui::Context) -> Color32 {
    active_palette(ctx).map_or(Color32::LIGHT_BLUE, |palette| color32(palette.badge))
}

/// A palette-aware warning text color.
#[must_use]
pub fn warning_color(ctx: &egui::Context) -> Color32 {
    active_palette(ctx).map_or(Color32::YELLOW, |palette| color32(palette.large_text))
}

/// A palette-aware validation/error text color.
#[must_use]
pub fn error_color(ctx: &egui::Context) -> Color32 {
    active_palette(ctx).map_or(Color32::LIGHT_RED, |palette| {
        if palette.name == "high-contrast" {
            color32(palette.text)
        } else {
            error_color_for(&palette, palette_is_dark(&palette))
        }
    })
}

/// Escapes characters the selected font family cannot draw.
///
/// ASCII control characters used for layout are preserved. Every other
/// uncovered character becomes `[U+XXXX]` via
/// [`iss_logic::workbench_theme::escape_undrawable`].
#[must_use]
pub fn escape_for_family(ctx: &egui::Context, text: &str, family: FontFamily) -> String {
    let font_id = FontId::new(BASE_MONOSPACE_FONT_SIZE, family);
    ctx.fonts_mut(|fonts| {
        let fonts = std::cell::RefCell::new(fonts);
        workbench_theme::escape_undrawable(text, |character| {
            matches!(character, '\n' | '\r' | '\t')
                || fonts.borrow_mut().has_glyph(&font_id, character)
        })
    })
}

/// Wraps text in the current font and wide-spacing metrics.
#[must_use]
pub fn text(ui: &egui::Ui, text: impl Into<String>) -> WidgetText {
    let text = text.into();
    let metrics = active_metrics(ui.ctx());
    if !metrics.is_wide() {
        return WidgetText::from(text);
    }
    let font_id = TextStyle::Body.resolve(ui.style());
    let format = egui::TextFormat {
        font_id,
        extra_letter_spacing: metrics.letter_spacing,
        line_height: metrics.line_height,
        color: ui.visuals().text_color(),
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(&text, 0.0, format);
    WidgetText::LayoutJob(job.into())
}

/// A body label that honors the wide-spacing option.
pub fn label(ui: &mut Ui, value: impl Into<String>) -> Response {
    let widget = text(ui, value);
    ui.label(widget)
}

/// A monospace label for log/data text that honors spacing and escapes
/// characters the loaded monospace fonts cannot draw.
pub fn monospace_label(ui: &mut Ui, text: impl Into<String>) -> Response {
    let escaped = escape_for_family(ui.ctx(), &text.into(), FontFamily::Monospace);
    let metrics = active_metrics(ui.ctx());
    let font_id = TextStyle::Monospace.resolve(ui.style());
    if !metrics.is_wide() {
        return ui.monospace(escaped);
    }
    let format = egui::TextFormat {
        font_id,
        extra_letter_spacing: metrics.letter_spacing,
        line_height: metrics.line_height,
        color: ui.visuals().text_color(),
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(&escaped, 0.0, format);
    ui.add(egui::Label::new(WidgetText::LayoutJob(job.into())))
}

/// Paints one vector status badge and its text label.
///
/// The shape id comes from [`BadgeShape`], so every status has a distinct
/// silhouette; the adjacent label supplies words. The returned response has a
/// stable accessible name and never requires a font glyph for the shape.
pub fn status_badge(ui: &mut Ui, status: CompletionStatus) -> Response {
    let shape = BadgeShape::for_status(status);
    let status_text = status_label(status);
    let color = badge_color(ui.ctx());
    let response = ui
        .horizontal(|ui| {
            let (rect, _response) = ui.allocate_exact_size(Vec2::splat(BADGE_SIZE), Sense::hover());
            paint_badge(ui.painter(), rect, shape, color);
            label(ui, status_text)
        })
        .inner;
    response.widget_info(|| {
        WidgetInfo::labeled(egui::Role::Status, true, format!("Status: {status_text}"))
    });
    response
}

/// Paints a badge shape into `rect`.
pub fn paint_badge(painter: &egui::Painter, rect: egui::Rect, shape: BadgeShape, color: Color32) {
    use std::f32::consts::PI;

    let center = rect.center();
    let radius = rect.width().min(rect.height()) * 0.36;
    let stroke = Stroke::new(1.8, color);
    let point = |angle: f32| center + Vec2::new(radius * angle.cos(), radius * angle.sin());
    match shape {
        BadgeShape::Circle => {
            painter.circle_stroke(center, radius, stroke);
        }
        BadgeShape::FilledCircle => {
            painter.circle_filled(center, radius, color);
        }
        BadgeShape::HalfCircle => {
            painter.circle_stroke(center, radius, stroke);
            let points = (0_u8..=12)
                .map(|index| point(PI / 2.0 + PI * f32::from(index) / 12.0))
                .collect();
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
        BadgeShape::Diamond => {
            let points = vec![
                center + Vec2::new(0.0, -radius),
                center + Vec2::new(radius, 0.0),
                center + Vec2::new(0.0, radius),
                center + Vec2::new(-radius, 0.0),
            ];
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
        BadgeShape::CheckCircle => {
            painter.circle_stroke(center, radius, stroke);
            let left = center + Vec2::new(-radius * 0.55, 0.0);
            let middle = center + Vec2::new(-radius * 0.1, radius * 0.45);
            let right = center + Vec2::new(radius * 0.6, -radius * 0.45);
            painter.line_segment([left, middle], stroke);
            painter.line_segment([middle, right], stroke);
        }
        BadgeShape::Triangle => {
            let points = vec![
                center + Vec2::new(0.0, -radius),
                center + Vec2::new(radius, radius * 0.75),
                center + Vec2::new(-radius, radius * 0.75),
            ];
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
        BadgeShape::InvertedTriangle => {
            let points = vec![
                center + Vec2::new(-radius, -radius * 0.75),
                center + Vec2::new(radius, -radius * 0.75),
                center + Vec2::new(0.0, radius),
            ];
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
        BadgeShape::Dash => {
            painter.line_segment(
                [
                    center + Vec2::new(-radius, 0.0),
                    center + Vec2::new(radius, 0.0),
                ],
                Stroke::new(3.0, color),
            );
        }
        BadgeShape::Square => {
            let side = radius * 1.6;
            let square = egui::Rect::from_center_size(center, Vec2::splat(side));
            painter.rect_filled(square, 0.0, color);
        }
    }
}

/// Returns the badge shape id for a status, for tests and diagnostics.
#[must_use]
pub const fn badge_shape_id(status: CompletionStatus) -> &'static str {
    BadgeShape::for_status(status).shape_id()
}

/// The settings label for a theme choice.
#[must_use]
pub const fn theme_label(theme: Theme) -> &'static str {
    match theme {
        Theme::Light => "Light",
        Theme::Dark => "Dark",
        Theme::System => "System",
    }
}

/// The settings label for a spacing choice.
#[must_use]
pub const fn spacing_label(spacing: Spacing) -> &'static str {
    match spacing {
        Spacing::Normal => "Normal",
        Spacing::Wide => "Wide",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{FontChoice, FontRole, SystemTheme, TestThemeSource, ThemeSource};

    fn settings(theme: Theme, text_size_percent: u16, spacing: Spacing) -> WorkbenchSettings {
        WorkbenchSettings {
            theme,
            text_size_percent,
            spacing,
            ..WorkbenchSettings::default()
        }
    }

    #[test]
    fn high_contrast_uses_windows_system_color_roles() {
        let colors = SystemColors::new(
            Rgb::new(1, 2, 3),
            Rgb::new(4, 5, 6),
            Rgb::new(7, 8, 9),
            Rgb::new(10, 11, 12),
            Rgb::new(13, 14, 15),
            Rgb::new(16, 17, 18),
            Rgb::new(19, 20, 21),
            Rgb::new(22, 23, 24),
            Rgb::new(25, 26, 27),
        );
        let palette = palette_from_system(colors);
        assert_eq!(palette.background, colors.window);
        assert_eq!(palette.surface, colors.button_face);
        assert_eq!(palette.text, colors.window_text);
        assert_eq!(palette.muted_text, colors.gray_text);
        assert_eq!(palette.border, colors.window_frame);
        assert_eq!(palette.badge, colors.hot_light);
        assert_eq!(palette.focus, colors.highlight);

        let snapshot = TestThemeSource::new(SystemTheme::Dark)
            .with_high_contrast(true)
            .with_colors(colors)
            .snapshot();
        assert_eq!(
            resolve_palette(&settings(Theme::Light, 100, Spacing::Normal), &snapshot),
            palette
        );
    }

    #[test]
    fn text_size_scales_the_body_font_and_wide_spacing_metrics() {
        let normal = ThemeMetrics::from_settings(&settings(Theme::Dark, 100, Spacing::Normal));
        assert_eq!(normal.body_font_size, 15.0);
        assert_eq!(normal.line_height, None);
        assert_eq!(normal.letter_spacing, 0.0);

        let wide = ThemeMetrics::from_settings(&settings(Theme::Dark, 200, Spacing::Wide));
        assert_eq!(wide.body_font_size, 30.0);
        assert_eq!(wide.line_height, Some(45.0));
        assert!((wide.letter_spacing - 3.6).abs() < 0.001);
        assert_eq!(wide.paragraph_spacing, 60.0);
        assert!(wide.is_wide());
    }

    #[test]
    fn discovered_fonts_become_the_first_family_face() {
        let fonts = FontSet {
            ui: FontChoice::windows_file(FontRole::Ui, "ui.ttf", None, b"ui".to_vec()),
            monospace: FontChoice::windows_file(
                FontRole::Monospace,
                "mono.ttf",
                None,
                b"mono".to_vec(),
            ),
        };
        let definitions = font_definitions(&fonts);
        assert_eq!(
            definitions.families[&FontFamily::Proportional].first(),
            Some(&"iss-workbench-ui".to_owned())
        );
        assert_eq!(
            definitions.families[&FontFamily::Monospace].first(),
            Some(&"iss-workbench-monospace".to_owned())
        );
        assert_eq!(
            definitions.font_data["iss-workbench-ui"].bytes(),
            b"ui".as_slice()
        );
        assert_eq!(
            definitions.font_data["iss-workbench-monospace"].bytes(),
            b"mono".as_slice()
        );
    }

    #[test]
    fn applying_theme_installs_visuals_text_styles_and_palette() {
        let ctx = egui::Context::default();
        let mut applied = None;
        apply(
            &ctx,
            &settings(Theme::Light, 150, Spacing::Wide),
            TestThemeSource::new(SystemTheme::Dark).snapshot(),
            &FontSet::bundled(),
            0,
            &mut applied,
        );
        let style = ctx.global_style();
        assert_eq!(
            style.visuals.panel_fill,
            color32(workbench_theme::LIGHT_PALETTE.background)
        );
        assert!(!style.visuals.dark_mode);
        assert_eq!(
            style.text_styles[&TextStyle::Body].size,
            BASE_BODY_FONT_SIZE * 1.5
        );
        assert_eq!(style.spacing.item_spacing.y, 45.0);
        assert_eq!(
            active_palette(&ctx).map(|palette| palette.name),
            Some("light")
        );
        assert!(applied.is_some());

        // A second identical call is a no-op; a different text size reapplies.
        apply(
            &ctx,
            &settings(Theme::Light, 150, Spacing::Wide),
            TestThemeSource::new(SystemTheme::Dark).snapshot(),
            &FontSet::bundled(),
            0,
            &mut applied,
        );
        apply(
            &ctx,
            &settings(Theme::Light, 160, Spacing::Wide),
            TestThemeSource::new(SystemTheme::Dark).snapshot(),
            &FontSet::bundled(),
            0,
            &mut applied,
        );
        assert_eq!(
            ctx.global_style().text_styles[&TextStyle::Body].size,
            BASE_BODY_FONT_SIZE * 1.6
        );
    }

    #[test]
    fn focus_style_uses_the_applied_palette() {
        let ctx = egui::Context::default();
        let mut applied = None;
        apply(
            &ctx,
            &settings(Theme::Dark, 100, Spacing::Normal),
            TestThemeSource::new(SystemTheme::Dark).snapshot(),
            &FontSet::bundled(),
            0,
            &mut applied,
        );
        crate::ui::accessibility::apply_focus_style(&ctx);
        assert_eq!(
            ctx.global_style().visuals.widgets.active.bg_stroke.color,
            color32(workbench_theme::DARK_PALETTE.focus)
        );
    }

    #[test]
    fn high_contrast_application_uses_system_selection_text_and_focus() {
        let colors = SystemColors::new(
            Rgb::new(0, 0, 0),
            Rgb::new(255, 255, 255),
            Rgb::new(255, 255, 255),
            Rgb::new(0, 0, 0),
            Rgb::new(255, 255, 255),
            Rgb::new(0, 120, 215),
            Rgb::new(255, 255, 255),
            Rgb::new(160, 160, 160),
            Rgb::new(0, 255, 255),
        );
        let snapshot = TestThemeSource::new(SystemTheme::Light)
            .with_high_contrast(true)
            .with_colors(colors)
            .snapshot();
        let ctx = egui::Context::default();
        let mut applied = None;
        apply(
            &ctx,
            &settings(Theme::Dark, 100, Spacing::Normal),
            snapshot,
            &FontSet::bundled(),
            0,
            &mut applied,
        );
        let style = ctx.global_style();
        assert_eq!(style.visuals.panel_fill, color32(colors.window));
        assert_eq!(
            style.visuals.override_text_color,
            Some(color32(colors.window_text))
        );
        assert_eq!(
            style.visuals.window_stroke.color,
            color32(colors.window_frame)
        );
        assert_eq!(style.visuals.selection.bg_fill, color32(colors.highlight));
        assert_eq!(
            style.visuals.selection.stroke.color,
            color32(colors.highlight_text)
        );
        assert_eq!(
            style.visuals.widgets.active.bg_stroke.color,
            color32(colors.highlight)
        );
        assert_eq!(style.visuals.error_fg_color, color32(colors.window_text));
    }

    #[test]
    fn switching_theme_choice_replaces_the_active_egui_style_slot() {
        let ctx = egui::Context::default();
        let mut applied = None;
        apply(
            &ctx,
            &settings(Theme::Dark, 100, Spacing::Normal),
            TestThemeSource::new(SystemTheme::Dark).snapshot(),
            &FontSet::bundled(),
            0,
            &mut applied,
        );
        assert!(ctx.global_style().visuals.dark_mode);
        assert_eq!(
            active_palette(&ctx).map(|palette| palette.name),
            Some("dark")
        );

        apply(
            &ctx,
            &settings(Theme::Light, 100, Spacing::Normal),
            TestThemeSource::new(SystemTheme::Dark).snapshot(),
            &FontSet::bundled(),
            0,
            &mut applied,
        );
        assert!(!ctx.global_style().visuals.dark_mode);
        assert_eq!(
            active_palette(&ctx).map(|palette| palette.name),
            Some("light")
        );
        assert_eq!(
            ctx.global_style().visuals.panel_fill,
            color32(workbench_theme::LIGHT_PALETTE.background)
        );
    }

    #[test]
    fn semantic_text_colors_meet_body_text_contrast_on_both_surfaces() {
        for palette in [
            workbench_theme::LIGHT_PALETTE,
            workbench_theme::DARK_PALETTE,
        ] {
            let error = error_color_for(&palette, palette_is_dark(&palette));
            let error_rgb = Rgb::new(error.r(), error.g(), error.b());
            for background in [palette.background, palette.surface] {
                for (name, color) in [
                    ("warning", palette.large_text),
                    ("info", palette.badge),
                    ("error", error_rgb),
                ] {
                    assert!(
                        workbench_theme::contrast_ratio(color, background)
                            >= workbench_theme::MIN_BODY_TEXT_CONTRAST,
                        "{name} text in {} palette on {background:?}",
                        palette.name
                    );
                }
            }
        }
    }

    #[test]
    fn escape_uses_real_font_coverage_and_preserves_layout_controls() {
        let ctx = egui::Context::default();
        let escaped = escape_for_family(&ctx, "A\n\u{10FFFF}", FontFamily::Monospace);
        assert!(escaped.starts_with("A\n[U+"));
        assert!(!escaped.contains('\u{10FFFF}'));
    }

    #[test]
    fn status_labels_and_shapes_are_non_empty_and_distinct() {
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
        let mut ids = std::collections::BTreeSet::new();
        for status in statuses {
            assert!(status_label(status).is_ascii());
            assert_ne!(status_label(status), "");
            assert!(ids.insert(badge_shape_id(status)));
        }
    }
}
