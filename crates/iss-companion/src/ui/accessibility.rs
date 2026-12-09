//! egui integration for the pure `iss_logic::companion_view` accessibility model.
//!
//! This module supplies AccessKit names/descriptions, an explicit high-contrast
//! focus stroke, and small widget wrappers. It never requests focus on its own.

use eframe::egui::{self, Color32, CornerRadius, Response, Role, Stroke, StrokeKind, WidgetInfo};
use iss_logic::companion_view::{
    AccessibleControl, ControlRole, FOCUS_CONTRAST_RATIO, FOCUS_STROKE_WIDTH,
};

/// Applies the persistent high-contrast focus style to the active egui style.
///
/// egui already paints focused widgets with the `active` widget visuals; the
/// default one-pixel white/black stroke is too easy to miss on a second
/// monitor, so this replaces it with a two-point contrasting outline.
pub fn apply_focus_style(ctx: &egui::Context) {
    let mut style = (*ctx.global_style()).clone();
    let focus_color = focus_color(ctx);
    style.visuals.widgets.active.bg_stroke = Stroke::new(FOCUS_STROKE_WIDTH, focus_color);
    style.visuals.widgets.active.fg_stroke = Stroke::new(2.0, focus_color);
    style.visuals.selection.stroke = Stroke::new(2.0, focus_color);
    style.visuals.widgets.active.expansion = 0.0;
    ctx.set_global_style(style);
}

/// The colour used by the focus outline; exposed for tests and custom paint.
#[must_use]
pub fn focus_color(ctx: &egui::Context) -> Color32 {
    crate::ui::theme::active_palette(ctx).map_or_else(
        || {
            if ctx.global_style().visuals.dark_mode {
                Color32::from_rgb(255, 215, 0)
            } else {
                Color32::from_rgb(0, 75, 160)
            }
        },
        |palette| crate::ui::theme::color32(palette.focus),
    )
}

/// The configured focus indicator is persistent, non-zero, and has at least
/// normal-text contrast.
#[must_use]
pub const fn focus_indicator() -> (f32, f32) {
    (FOCUS_STROKE_WIDTH, FOCUS_CONTRAST_RATIO)
}

/// Paints an explicit outline around a focused response.
///
/// This complements egui's active widget visuals and keeps focus visible for
/// custom/compound controls as well.
pub fn focus_outline(ui: &egui::Ui, response: &Response) {
    if response.gained_focus() {
        response.scroll_to_me(Some(egui::Align::Center));
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.expand(2.0),
            CornerRadius::same(4),
            Stroke::new(FOCUS_STROKE_WIDTH, focus_color(ui.ctx())),
            StrokeKind::Outside,
        );
    }
}

/// Scrolls the control that just received keyboard focus inside `ui` into
/// view when it belongs to this scrollable content. Call this at the end of a
/// `ScrollArea` content closure, after the focused widget has been laid out.
pub fn scroll_focused_into_view_in(ui: &egui::Ui) {
    let focused = ui.ctx().memory(egui::Memory::focused);
    let Some(response) = focused.and_then(|id| ui.ctx().read_response(id)) else {
        return;
    };
    if response.gained_focus() && ui.min_rect().contains(response.rect.center()) {
        response.scroll_to_me(Some(egui::Align::Center));
    }
}

/// Scrolls the currently focused control into view after the frame's widgets
/// have been laid out. This is the keyboard-focus path; it never requests
/// focus itself.

/// Scrolls the currently focused control into view after the frame's widgets
/// have been laid out. This is the keyboard-focus path; it never requests
/// focus itself.
pub fn scroll_focused_into_view(ctx: &egui::Context) {
    let focused = ctx.memory(egui::Memory::focused);
    if let Some(response) = focused.and_then(|id| ctx.read_response(id))
        && response.gained_focus()
    {
        response.scroll_to_me(Some(egui::Align::Center));
    }
}

/// Sets a non-empty AccessKit name and optional description on a response.
#[must_use]
pub fn identify(
    response: Response,
    role: Role,
    name: impl Into<String>,
    instructions: Option<impl Into<String>>,
) -> Response {
    let name = name.into();
    debug_assert!(!name.trim().is_empty(), "accessible name must not be empty");
    response.widget_info(|| WidgetInfo::labeled(role, true, name.clone()));
    match instructions {
        Some(instructions) => response.on_hover_text(instructions.into()),
        None => response,
    }
}

/// `identify` with the egui UI's current enabled state.
#[must_use]
pub fn identify_enabled(
    response: Response,
    ui: &egui::Ui,
    role: Role,
    name: impl Into<String>,
) -> Response {
    let name = name.into();
    debug_assert!(!name.trim().is_empty(), "accessible name must not be empty");
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::labeled(role, enabled, name.clone()));
    response
}

/// A focusable button with an explicit accessible name.
pub fn button(ui: &mut egui::Ui, label: impl Into<egui::WidgetText>) -> Response {
    let label = label.into();
    let name = label.text().to_owned();
    let response = ui.button(label);
    let response = identify_enabled(response, ui, Role::Button, name);
    focus_outline(ui, &response);
    response
}

/// An enabled/disabled button with an explicit accessible name.
pub fn button_enabled(
    ui: &mut egui::Ui,
    enabled: bool,
    label: impl Into<egui::WidgetText>,
) -> Response {
    let label = label.into();
    let name = label.text().to_owned();
    let response = ui.add_enabled(enabled, egui::Button::new(label));
    let response = identify_enabled(response, ui, Role::Button, name);
    focus_outline(ui, &response);
    response
}

/// Names a single-line or multi-line text editor.
#[must_use]
pub fn text_input_with_ui(
    ui: &egui::Ui,
    response: Response,
    role: Role,
    name: impl Into<String>,
) -> Response {
    identify_enabled(response, ui, role, name)
}

/// Applies wrapping to all text added to this UI and its child layouts.
pub fn use_wrapping_layout(ui: &mut egui::Ui) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
}

/// Converts the pure model role into the corresponding AccessKit role.
#[must_use]
pub const fn accesskit_role(role: ControlRole) -> Role {
    match role {
        ControlRole::Button => Role::Button,
        ControlRole::TextInput => Role::TextInput,
        ControlRole::MultilineTextInput => Role::MultilineTextInput,
        ControlRole::ComboBox => Role::ComboBox,
        ControlRole::CheckBox => Role::CheckBox,
        ControlRole::RadioButton => Role::RadioButton,
        ControlRole::Disclosure => Role::DisclosureTriangle,
        ControlRole::Image => Role::Image,
        ControlRole::Status => Role::Status,
        ControlRole::Dialog => Role::Dialog,
        ControlRole::Group => Role::Group,
        ControlRole::Other => Role::Unknown,
    }
}

/// Applies one pure-model control's role/name to an egui response.
#[must_use]
pub fn identify_model(response: Response, control: &AccessibleControl) -> Response {
    let role = accesskit_role(control.role);
    let name = control.accessible_name.clone();
    response.widget_info(|| WidgetInfo::labeled(role, true, name.clone()));
    match &control.instructions {
        Some(instructions) => response.on_hover_text(instructions.clone()),
        None => response,
    }
}
