//! Pure accessibility, focus, non-color status, scaling, and placement models.
//!
//! The Companion's egui layer consumes this module to keep keyboard
//! reachability, accessible names, status text, supported scale factors, and
//! second-monitor restoration deterministic and testable without a window,
//! GUI crate, or Windows dependency.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::companion_run::{CompletionStatus, SaveStatus, UiPlacement};
use crate::companion_tail::TailStatus;

/// Smallest native scale factor covered by the accessibility design.
pub const MIN_SUPPORTED_SCALE: f32 = 1.0;
/// Largest native scale factor covered by the accessibility design (200%).
pub const MAX_SUPPORTED_SCALE: f32 = 2.0;
/// Alias for [`MAX_SUPPORTED_SCALE`].
pub const MAX_SCALE_FACTOR: f32 = MAX_SUPPORTED_SCALE;
/// Alias for [`MIN_SUPPORTED_SCALE`].
pub const MIN_SCALE_FACTOR: f32 = MIN_SUPPORTED_SCALE;
/// Explicit high-contrast focus outline width in logical points.
pub const FOCUS_STROKE_WIDTH: f32 = 3.0;
/// Required contrast ratio for the persistent focus indicator.
pub const FOCUS_CONTRAST_RATIO: f32 = 4.5;
/// Default restored window width in physical pixels.
pub const DEFAULT_WINDOW_WIDTH: i32 = 1280;
/// Default restored window height in physical pixels.
pub const DEFAULT_WINDOW_HEIGHT: i32 = 800;

/// A stable, non-empty identifier for an interactive control.
pub type ControlId = String;

/// The accessibility role of a modelled control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ControlRole {
    Button,
    TextInput,
    MultilineTextInput,
    ComboBox,
    CheckBox,
    RadioButton,
    Disclosure,
    Image,
    Status,
    Dialog,
    Group,
    Other,
}

impl ControlRole {
    /// Human-readable role used by the accessibility model.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Button => "button",
            Self::TextInput => "text input",
            Self::MultilineTextInput => "multiline text input",
            Self::ComboBox => "combo box",
            Self::CheckBox => "check box",
            Self::RadioButton => "radio button",
            Self::Disclosure => "disclosure",
            Self::Image => "image",
            Self::Status => "status",
            Self::Dialog => "dialog",
            Self::Group => "group",
            Self::Other => "control",
        }
    }

    /// True for roles that participate in keyboard focus traversal.
    #[must_use]
    pub const fn is_interactive(self) -> bool {
        matches!(
            self,
            Self::Button
                | Self::TextInput
                | Self::MultilineTextInput
                | Self::ComboBox
                | Self::CheckBox
                | Self::RadioButton
                | Self::Disclosure
        )
    }
}

/// One control's accessible name, role, and optional usage instructions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessibleControl {
    pub id: ControlId,
    pub role: ControlRole,
    pub accessible_name: String,
    pub instructions: Option<String>,
    pub required: bool,
    pub focusable: bool,
}

impl AccessibleControl {
    #[must_use]
    pub fn new(
        id: impl Into<ControlId>,
        role: ControlRole,
        accessible_name: impl Into<String>,
    ) -> Self {
        let interactive = role.is_interactive();
        Self {
            id: id.into(),
            role,
            accessible_name: accessible_name.into(),
            instructions: None,
            required: false,
            focusable: interactive,
        }
    }

    #[must_use]
    pub fn with_instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }

    #[must_use]
    pub const fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    #[must_use]
    pub const fn focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    /// A non-color, non-empty accessible name is required.
    #[must_use]
    pub fn has_accessible_name(&self) -> bool {
        !self.accessible_name.trim().is_empty()
    }

    /// True when the control can be reached by keyboard traversal.
    #[must_use]
    pub const fn is_focusable(&self) -> bool {
        self.focusable
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.accessible_name
    }

    /// Validation failures that would make the control unusable by a screen
    /// reader or keyboard-only reviewer.
    #[must_use]
    pub fn validation_errors(&self) -> Vec<String> {
        let mut errors = Vec::new();
        if self.id.trim().is_empty() {
            errors.push("control id is empty".to_owned());
        }
        if !self.has_accessible_name() {
            errors.push(format!(
                "control `{}` has an empty accessible name",
                self.id
            ));
        }
        if self.focusable && !self.role.is_interactive() {
            errors.push(format!(
                "control `{}` is focusable with non-interactive role {}",
                self.id,
                self.role.as_str()
            ));
        }
        errors
    }
}

/// A modal focus scope. While active, Tab and Shift+Tab stay inside `controls`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogFocus {
    pub dialog_id: String,
    pub controls: Vec<ControlId>,
    /// The control that receives focus after the dialog is dismissed.
    pub return_focus: Option<ControlId>,
}

impl DialogFocus {
    #[must_use]
    pub fn new(
        dialog_id: impl Into<String>,
        controls: impl IntoIterator<Item = impl AsRef<str>>,
        return_focus: Option<ControlId>,
    ) -> Self {
        Self {
            dialog_id: dialog_id.into(),
            controls: unique_ids(controls),
            return_focus,
        }
    }
}

/// Logical keyboard order for one view.
///
/// The base order is used when no dialog is open. A dialog replaces the
/// traversal scope until it is dismissed, so background controls are not
/// reachable while the dialog is modal. Both directions wrap, which makes
/// reachability independent of the currently focused control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusOrder {
    pub controls: Vec<ControlId>,
    pub dialog: Option<DialogFocus>,
}

impl FocusOrder {
    /// Builds an order, removing empty ids and duplicate occurrences while
    /// preserving the first logical position of each control.
    #[must_use]
    pub fn new(controls: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        Self {
            controls: unique_ids(controls),
            dialog: None,
        }
    }

    /// Builds a strict order and reports duplicate/empty ids instead of
    /// silently changing the caller's intended order.
    pub fn try_new(
        controls: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Result<Self, FocusOrderError> {
        let mut seen = BTreeSet::new();
        let mut ordered = Vec::new();
        for raw in controls {
            let id = raw.as_ref().trim();
            if id.is_empty() {
                return Err(FocusOrderError::new("focus order contains an empty id"));
            }
            if !seen.insert(id.to_owned()) {
                return Err(FocusOrderError::new(format!(
                    "focus order contains duplicate control `{id}`"
                )));
            }
            ordered.push(id.to_owned());
        }
        Ok(Self {
            controls: ordered,
            dialog: None,
        })
    }

    /// Builds the logical order from accessible controls. Non-focusable
    /// controls remain in the accessible tree but not in Tab traversal.
    #[must_use]
    pub fn from_controls(controls: &[AccessibleControl]) -> Self {
        Self::new(
            controls
                .iter()
                .filter(|control| control.focusable)
                .map(|control| control.id.clone()),
        )
    }

    #[must_use]
    pub fn with_dialog(
        mut self,
        dialog_id: impl Into<String>,
        controls: impl IntoIterator<Item = impl AsRef<str>>,
        return_focus: Option<ControlId>,
    ) -> Self {
        self.dialog = Some(DialogFocus::new(dialog_id, controls, return_focus));
        self
    }

    #[must_use]
    pub fn without_dialog(mut self) -> Self {
        self.dialog = None;
        self
    }

    #[must_use]
    pub fn is_dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// The controls reachable right now. Background controls are excluded
    /// while a dialog is open.
    #[must_use]
    pub fn active_controls(&self) -> &[ControlId] {
        self.dialog
            .as_ref()
            .map_or(self.controls.as_slice(), |dialog| {
                dialog.controls.as_slice()
            })
    }

    #[must_use]
    pub fn ids(&self) -> &[ControlId] {
        &self.controls
    }

    /// All base ids, including controls hidden by an open dialog.
    #[must_use]
    pub fn all(&self) -> &[ControlId] {
        &self.controls
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.active_controls().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.active_controls().is_empty()
    }

    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.active_controls().iter().any(|control| control == id)
    }

    #[must_use]
    pub fn position(&self, id: &str) -> Option<usize> {
        self.active_controls()
            .iter()
            .position(|control| control == id)
    }

    /// Tab target after `current`. `None` starts at the first control.
    #[must_use]
    pub fn next(&self, current: Option<&str>) -> Option<ControlId> {
        self.advance(current, FocusTraversal::Forward)
    }

    /// Shift+Tab target before `current`. `None` starts at the last control.
    #[must_use]
    pub fn previous(&self, current: Option<&str>) -> Option<ControlId> {
        self.advance(current, FocusTraversal::Backward)
    }

    #[must_use]
    pub fn tab(&self, current: Option<&str>) -> Option<ControlId> {
        self.next(current)
    }

    #[must_use]
    pub fn shift_tab(&self, current: Option<&str>) -> Option<ControlId> {
        self.previous(current)
    }

    /// Moves one logical step in the requested direction, wrapping at either
    /// end. The active dialog scope is honored.
    #[must_use]
    pub fn advance(&self, current: Option<&str>, direction: FocusTraversal) -> Option<ControlId> {
        let controls = self.active_controls();
        if controls.is_empty() {
            return None;
        }
        let position = current.and_then(|id| controls.iter().position(|control| control == id));
        let next_index = match (position, direction) {
            (Some(index), FocusTraversal::Forward) => (index + 1) % controls.len(),
            (Some(index), FocusTraversal::Backward) => {
                (index + controls.len() - 1) % controls.len()
            }
            (None, FocusTraversal::Forward) => 0,
            (None, FocusTraversal::Backward) => controls.len() - 1,
        };
        controls.get(next_index).cloned()
    }

    /// Traverses `steps` logical positions, useful for repeated Tab presses.
    /// Zero leaves focus where it is (or selects the first control when no
    /// current control is supplied).
    #[must_use]
    pub fn traverse(&self, current: Option<&str>, steps: isize) -> Option<ControlId> {
        let controls = self.active_controls();
        if controls.is_empty() {
            return None;
        }
        let start = current
            .and_then(|id| controls.iter().position(|control| control == id))
            .unwrap_or(0);
        if steps == 0 {
            return controls.get(start).cloned();
        }
        let len = isize::try_from(controls.len()).unwrap_or(isize::MAX);
        let offset = steps.rem_euclid(len);
        let index = (isize::try_from(start).unwrap_or(0) + offset).rem_euclid(len);
        controls.get(usize::try_from(index).unwrap_or(0)).cloned()
    }

    /// True when every supplied focusable control appears exactly once.
    #[must_use]
    pub fn covers_exactly_once(&self, required: &[ControlId]) -> bool {
        let expected = required.iter().collect::<BTreeSet<_>>();
        let actual = self.controls.iter().collect::<BTreeSet<_>>();
        required.len() == expected.len()
            && expected == actual
            && self.controls.len() == actual.len()
            && required.iter().all(|id| self.controls.contains(id))
    }

    /// True when the active dialog scope is fully contained in this order and
    /// the background order still has each base control exactly once.
    #[must_use]
    pub fn dialog_is_contained(&self) -> bool {
        let Some(dialog) = &self.dialog else {
            return true;
        };
        let unique = dialog.controls.iter().collect::<BTreeSet<_>>();
        !dialog.controls.is_empty()
            && unique.len() == dialog.controls.len()
            && dialog.controls.iter().all(|id| self.controls.contains(id))
            && dialog
                .return_focus
                .as_ref()
                .is_none_or(|id| self.controls.contains(id))
    }
}

/// Direction used by [`FocusOrder::advance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FocusTraversal {
    Forward,
    Backward,
}

/// Current focus and modal state used by the pure focus model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FocusState {
    pub focused: Option<ControlId>,
    pub dialog_return_focus: Option<ControlId>,
    pub dialog_open: bool,
}

impl FocusState {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            focused: None,
            dialog_return_focus: None,
            dialog_open: false,
        }
    }

    /// Handles Tab, Shift+Tab, Escape, and content updates.
    pub fn apply(&mut self, order: &FocusOrder, command: FocusCommand) -> FocusEffect {
        match command {
            FocusCommand::Tab => self.move_focus(order, FocusTraversal::Forward),
            FocusCommand::ShiftTab => self.move_focus(order, FocusTraversal::Backward),
            FocusCommand::Escape if self.dialog_open => {
                self.dialog_open = false;
                self.focused.clone_from(&self.dialog_return_focus);
                self.dialog_return_focus = None;
                FocusEffect::DialogClosed
            }
            FocusCommand::Escape | FocusCommand::ContentUpdated => FocusEffect::None,
        }
    }

    /// Log/content updates deliberately preserve focus and dialog state.
    pub fn apply_content_update(&mut self, _order: &FocusOrder) -> FocusEffect {
        FocusEffect::None
    }

    fn move_focus(&mut self, order: &FocusOrder, direction: FocusTraversal) -> FocusEffect {
        let next = order.advance(self.focused.as_deref(), direction);
        if self.focused == next {
            return FocusEffect::None;
        }
        self.focused.clone_from(&next);
        next.map_or(FocusEffect::None, FocusEffect::Focused)
    }

    /// Opens a modal scope and moves focus to its first control.
    pub fn open_dialog(&mut self, dialog: &DialogFocus) {
        self.dialog_return_focus.clone_from(&self.focused);
        self.dialog_open = true;
        self.focused = dialog.controls.first().cloned();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FocusCommand {
    Tab,
    ShiftTab,
    Escape,
    ContentUpdated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FocusEffect {
    None,
    Focused(ControlId),
    DialogClosed,
}

/// A non-color status: text and/or an accessible symbol in addition to any
/// color used by the renderer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusText {
    pub text: String,
    pub symbol: String,
}

impl StatusText {
    #[must_use]
    pub fn new(text: impl Into<String>, symbol: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            symbol: symbol.into(),
        }
    }

    #[must_use]
    pub fn from_completion(status: CompletionStatus) -> Self {
        let symbol = match status {
            CompletionStatus::NotStarted => "○",
            CompletionStatus::InProgress | CompletionStatus::Reopened => "◐",
            CompletionStatus::Completed | CompletionStatus::Complete => "●",
            CompletionStatus::CompletedWithGaps | CompletionStatus::CompleteWithGaps => "▲",
            CompletionStatus::NotCovered => "—",
            CompletionStatus::Blocked => "■",
        };
        Self::new(status.as_str(), symbol)
    }

    #[must_use]
    pub fn from_tail_status(status: TailStatus) -> Self {
        let symbol = match status {
            TailStatus::Waiting => "◌",
            TailStatus::Live => "●",
            TailStatus::Paused => "Ⅱ",
            TailStatus::Stale => "◷",
            TailStatus::Malformed | TailStatus::Truncated => "!",
            TailStatus::Closed => "✓",
        };
        Self::new(status.as_str(), symbol)
    }

    #[must_use]
    pub fn from_save_status(status: SaveStatus) -> Self {
        match status {
            SaveStatus::Saved => Self::new("saved", "✓"),
            SaveStatus::Unsaved => Self::new("unsaved", "!"),
        }
    }

    #[must_use]
    pub fn required(required: bool) -> Self {
        if required {
            Self::new("required", "!")
        } else {
            Self::new("optional", "·")
        }
    }

    #[must_use]
    pub fn validation_errors(errors: &[String]) -> Self {
        if errors.is_empty() {
            Self::new("no validation errors", "✓")
        } else {
            Self::new(format!("validation error: {}", errors.join("; ")), "!")
        }
    }

    #[must_use]
    pub fn cross_check_outcome(outcome: Option<&str>) -> Self {
        match outcome {
            Some(outcome) if !outcome.trim().is_empty() => Self::new(outcome, "◆"),
            _ => Self::new("no outcome selected", "◇"),
        }
    }

    #[must_use]
    pub fn info(text: impl Into<String>) -> Self {
        Self::new(text, "ℹ")
    }

    #[must_use]
    pub fn error(text: impl Into<String>) -> Self {
        Self::new(text, "!")
    }

    /// A text label or an accessible symbol must remain when color is
    /// unavailable.
    #[must_use]
    pub fn is_color_independent(&self) -> bool {
        !self.text.trim().is_empty() || !self.symbol.trim().is_empty()
    }

    #[must_use]
    pub fn text_or_symbol(&self) -> &str {
        if self.text.trim().is_empty() {
            &self.symbol
        } else {
            &self.text
        }
    }

    /// The text portion of the non-color status.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The symbol portion of the non-color status.
    #[must_use]
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// Renderer-ready text. When both parts are present the symbol comes
    /// first, for example `! unsaved`.
    #[must_use]
    pub fn display_text(&self) -> String {
        match (self.symbol.trim(), self.text.trim()) {
            ("", "") => String::new(),
            ("", _) => self.text.clone(),
            (_, "") => self.symbol.clone(),
            _ => format!("{} {}", self.symbol, self.text),
        }
    }
}

impl fmt::Display for StatusText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.display_text())
    }
}

/// One required current-view element that must be visible without hover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiredElement {
    pub id: String,
    pub text: String,
    pub visible_without_hover: bool,
}

impl RequiredElement {
    #[must_use]
    pub fn new(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            visible_without_hover: true,
        }
    }
}

/// The current-step guidance required by Requirement 16.10.
#[must_use]
pub fn required_elements() -> Vec<RequiredElement> {
    [
        ("current-step", "Current step instruction"),
        ("next-action", "Next action"),
        ("latest-marker", "Latest Marker"),
        ("latest-snapshot", "Latest Probe_Snapshot"),
        ("save-status", "Run_Record save status"),
        ("session-integrity", "Session integrity status"),
    ]
    .into_iter()
    .map(|(id, text)| RequiredElement::new(id, text))
    .collect()
}

/// Input for a data-driven accessible view model.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AccessibleViewState {
    pub has_session: bool,
    pub session_count: usize,
    pub needs_probe_choice: bool,
    pub has_run: bool,
    pub step_count: usize,
    pub annotation_actions: Vec<AccessibleAction>,
    pub fields: Vec<AccessibleField>,
    pub cross_checks: Vec<String>,
    pub screenshot_prompts: Vec<String>,
    pub has_saved_screenshots: bool,
    pub has_anomalies: bool,
    pub has_revisions: bool,
    pub has_review: bool,
    pub has_recovery: bool,
    pub has_pending_observations: bool,
    pub dialog: Option<AccessibleDialog>,
    pub extra_controls: Vec<AccessibleControl>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessibleAction {
    pub id: String,
    pub name: String,
    pub instructions: String,
}

impl AccessibleAction {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        instructions: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            instructions: instructions.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessibleField {
    pub id: String,
    pub label: String,
    pub required: bool,
    pub multiline: bool,
    pub has_unit: bool,
}

impl AccessibleField {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            required: false,
            multiline: false,
            has_unit: false,
        }
    }

    #[must_use]
    pub const fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    #[must_use]
    pub const fn multiline(mut self, multiline: bool) -> Self {
        self.multiline = multiline;
        self
    }

    #[must_use]
    pub const fn has_unit(mut self, has_unit: bool) -> Self {
        self.has_unit = has_unit;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessibleDialog {
    pub id: String,
    pub title: String,
    pub controls: Vec<AccessibleControl>,
    pub return_focus: Option<ControlId>,
}

impl AccessibleDialog {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        controls: Vec<AccessibleControl>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            controls,
            return_focus: None,
        }
    }

    #[must_use]
    pub fn with_return_focus(mut self, return_focus: Option<ControlId>) -> Self {
        self.return_focus = return_focus;
        self
    }
}

/// The fully built accessible view: controls, focus order, statuses, and the
/// required no-hover elements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessibleView {
    pub controls: Vec<AccessibleControl>,
    pub focus_order: FocusOrder,
    pub statuses: Vec<StatusText>,
    pub required_elements: Vec<RequiredElement>,
}

impl AccessibleView {
    #[must_use]
    pub fn new(state: &AccessibleViewState) -> Self {
        let controls = accessible_controls(state);
        let mut focus_order = FocusOrder::from_controls(&controls);
        if let Some(dialog) = &state.dialog {
            let dialog_controls = dialog
                .controls
                .iter()
                .filter(|control| control.focusable)
                .map(|control| control.id.clone())
                .collect::<Vec<_>>();
            focus_order = focus_order.with_dialog(
                dialog.id.clone(),
                dialog_controls,
                dialog.return_focus.clone(),
            );
        }
        Self {
            controls,
            focus_order,
            statuses: accessible_statuses(state),
            required_elements: required_elements(),
        }
    }

    #[must_use]
    pub fn control(&self, id: &str) -> Option<&AccessibleControl> {
        self.controls.iter().find(|control| control.id == id)
    }

    #[must_use]
    pub fn all_controls_have_names(&self) -> bool {
        self.controls
            .iter()
            .all(AccessibleControl::has_accessible_name)
    }

    /// Every focusable control occurs exactly once in the base order.
    #[must_use]
    pub fn focus_reaches_every_control(&self) -> bool {
        let focusable = self
            .controls
            .iter()
            .filter(|control| control.focusable)
            .map(|control| control.id.clone())
            .collect::<Vec<_>>();
        self.focus_order.covers_exactly_once(&focusable)
    }

    #[must_use]
    pub fn statuses_are_color_independent(&self) -> bool {
        self.statuses.iter().all(StatusText::is_color_independent)
    }
}

/// Builds the accessible control list for the supplied view state.
#[allow(clippy::too_many_lines)]
#[must_use]
pub fn accessible_controls(state: &AccessibleViewState) -> Vec<AccessibleControl> {
    let mut controls = Vec::new();
    push_control(
        &mut controls,
        AccessibleControl::new("session-selector", ControlRole::ComboBox, "Session")
            .with_instructions("Choose an existing Probe_Session directory."),
    );
    push_control(
        &mut controls,
        AccessibleControl::new("refresh-sessions", ControlRole::Button, "Refresh sessions"),
    );
    push_control(
        &mut controls,
        AccessibleControl::new("open-folder", ControlRole::Button, "Open folder"),
    );
    if state.has_session {
        push_control(
            &mut controls,
            AccessibleControl::new(
                "review-runs",
                ControlRole::Button,
                "Review existing Run_Records",
            ),
        );
        push_control(
            &mut controls,
            AccessibleControl::new(
                "checklist-selector",
                ControlRole::ComboBox,
                "Compatible checklist",
            )
            .with_instructions("Select a compatible checklist before opening a run."),
        );
        if state.needs_probe_choice {
            push_control(
                &mut controls,
                AccessibleControl::new("probe-selector", ControlRole::ComboBox, "Probe context"),
            );
        }
        push_control(
            &mut controls,
            AccessibleControl::new(
                "open-run",
                ControlRole::Button,
                "Open or resume checklist run",
            ),
        );
    }
    if state.has_review {
        push_control(
            &mut controls,
            AccessibleControl::new(
                "open-review-read-only",
                ControlRole::Button,
                "Open preserved run read-only",
            ),
        );
        push_control(
            &mut controls,
            AccessibleControl::new(
                "start-migration",
                ControlRole::Button,
                "Start explicit migration run",
            ),
        );
        push_control(
            &mut controls,
            AccessibleControl::new("cancel-review", ControlRole::Button, "Cancel review"),
        );
    }
    if state.has_recovery {
        push_control(
            &mut controls,
            AccessibleControl::new(
                "confirm-recovery",
                ControlRole::Button,
                "Confirm recovery and preserve damaged files",
            ),
        );
        push_control(
            &mut controls,
            AccessibleControl::new("cancel-recovery", ControlRole::Button, "Cancel recovery"),
        );
    }
    if state.has_run {
        push_control(
            &mut controls,
            AccessibleControl::new("previous-step", ControlRole::Button, "Previous step"),
        );
        push_control(
            &mut controls,
            AccessibleControl::new("next-step", ControlRole::Button, "Next step"),
        );
        for index in 0..state.step_count {
            push_control(
                &mut controls,
                AccessibleControl::new(
                    format!("revisit-step-{index}"),
                    ControlRole::Button,
                    format!("Revisit step {}", index + 1),
                ),
            );
        }
        push_control(
            &mut controls,
            AccessibleControl::new("pause-log", ControlRole::Button, "Pause live log"),
        );
        if state.has_pending_observations {
            push_control(
                &mut controls,
                AccessibleControl::new(
                    "show-latest-observations",
                    ControlRole::Button,
                    "Show latest observations",
                ),
            );
        }
        push_control(
            &mut controls,
            AccessibleControl::new(
                "copy-probe-check",
                ControlRole::Button,
                "Copy probe-check command",
            ),
        );
        push_control(
            &mut controls,
            AccessibleControl::new("notes", ControlRole::MultilineTextInput, "Per-step notes")
                .with_instructions("Notes are saved explicitly and preserved across log updates."),
        );
        push_control(
            &mut controls,
            AccessibleControl::new("save-notes", ControlRole::Button, "Save notes"),
        );
        for field in &state.fields {
            let role = if field.multiline {
                ControlRole::MultilineTextInput
            } else {
                ControlRole::TextInput
            };
            push_control(
                &mut controls,
                AccessibleControl::new(format!("field-{}", field.id), role, field.label.clone())
                    .required(field.required),
            );
            if field.has_unit {
                push_control(
                    &mut controls,
                    AccessibleControl::new(
                        format!("field-{}-unit", field.id),
                        ControlRole::TextInput,
                        format!("{} unit", field.label),
                    ),
                );
            }
            push_control(
                &mut controls,
                AccessibleControl::new(
                    format!("save-field-{}", field.id),
                    ControlRole::Button,
                    format!("Save field {}", field.label),
                ),
            );
        }
        for action in &state.annotation_actions {
            push_control(
                &mut controls,
                AccessibleControl::new(
                    format!("annotation-{}", action.id),
                    ControlRole::Button,
                    action.name.clone(),
                )
                .with_instructions(action.instructions.clone()),
            );
        }
        for cross_check in &state.cross_checks {
            push_control(
                &mut controls,
                AccessibleControl::new(
                    format!("cross-check-{cross_check}-ui"),
                    ControlRole::TextInput,
                    format!("Cross_Check {cross_check} game UI value"),
                )
                .with_instructions("Enter the user-observed game UI value; never inferred."),
            );
            push_control(
                &mut controls,
                AccessibleControl::new(
                    format!("cross-check-{cross_check}-note"),
                    ControlRole::MultilineTextInput,
                    format!("Cross_Check {cross_check} discrepancy note"),
                ),
            );
            for outcome in ["match", "mismatch", "unresolved", "not-observed"] {
                push_control(
                    &mut controls,
                    AccessibleControl::new(
                        format!("cross-check-{cross_check}-{outcome}"),
                        ControlRole::RadioButton,
                        format!("Cross_Check {cross_check} outcome {outcome}"),
                    ),
                );
            }
            push_control(
                &mut controls,
                AccessibleControl::new(
                    format!("cross-check-{cross_check}-save"),
                    ControlRole::Button,
                    format!("Save Cross_Check {cross_check}"),
                ),
            );
        }
        if state.has_anomalies {
            push_control(
                &mut controls,
                AccessibleControl::new(
                    "anomaly-description",
                    ControlRole::MultilineTextInput,
                    "Anomaly description",
                ),
            );
            push_control(
                &mut controls,
                AccessibleControl::new("save-anomaly", ControlRole::Button, "Save anomaly"),
            );
        }
        if state.has_revisions {
            push_control(
                &mut controls,
                AccessibleControl::new(
                    "revision-history",
                    ControlRole::Disclosure,
                    "Revision history",
                ),
            );
        }
        if !state.screenshot_prompts.is_empty() {
            push_control(
                &mut controls,
                AccessibleControl::new(
                    "screenshot-prompt",
                    ControlRole::ComboBox,
                    "Screenshot prompt",
                ),
            );
        }
        push_control(
            &mut controls,
            AccessibleControl::new(
                "screenshot-reference",
                ControlRole::ComboBox,
                "Screenshot observation reference",
            ),
        );
        push_control(
            &mut controls,
            AccessibleControl::new(
                "screenshot-caption",
                ControlRole::MultilineTextInput,
                "Screenshot caption",
            ),
        );
        push_control(
            &mut controls,
            AccessibleControl::new(
                "paste-screenshot",
                ControlRole::Button,
                "Paste screenshot from clipboard",
            ),
        );
        push_control(
            &mut controls,
            AccessibleControl::new(
                "choose-screenshot",
                ControlRole::Button,
                "Choose screenshot image file",
            ),
        );
        if state.has_saved_screenshots {
            push_control(
                &mut controls,
                AccessibleControl::new(
                    "save-screenshot-caption",
                    ControlRole::Button,
                    "Save screenshot caption",
                ),
            );
        }
        push_control(
            &mut controls,
            AccessibleControl::new(
                "step-completion-reason",
                ControlRole::MultilineTextInput,
                "Step complete-with-gaps reason",
            ),
        );
        push_control(
            &mut controls,
            AccessibleControl::new("complete-step", ControlRole::Button, "Mark step complete"),
        );
        push_control(
            &mut controls,
            AccessibleControl::new(
                "complete-step-with-gaps",
                ControlRole::Button,
                "Complete step with gaps",
            ),
        );
        push_control(
            &mut controls,
            AccessibleControl::new(
                "run-completion-reason",
                ControlRole::MultilineTextInput,
                "Run completed-with-gaps reason",
            ),
        );
        push_control(
            &mut controls,
            AccessibleControl::new("complete-run", ControlRole::Button, "Complete run"),
        );
        push_control(
            &mut controls,
            AccessibleControl::new(
                "complete-run-with-gaps",
                ControlRole::Button,
                "Complete run with gaps",
            ),
        );
    }
    if let Some(dialog) = &state.dialog {
        for control in &dialog.controls {
            push_control(&mut controls, control.clone());
        }
    }
    for control in &state.extra_controls {
        push_control(&mut controls, control.clone());
    }
    controls
}

/// Non-color statuses associated with a view state.
#[must_use]
pub fn accessible_statuses(state: &AccessibleViewState) -> Vec<StatusText> {
    let mut statuses = Vec::new();
    if state.has_run {
        statuses.push(StatusText::from_completion(CompletionStatus::InProgress));
    } else {
        statuses.push(StatusText::info("no checklist run open"));
    }
    if state.has_session {
        statuses.push(StatusText::info("session selected"));
    } else {
        statuses.push(StatusText::info("no session selected"));
    }
    statuses
}

fn push_control(controls: &mut Vec<AccessibleControl>, control: AccessibleControl) {
    if control.id.trim().is_empty() || controls.iter().any(|existing| existing.id == control.id) {
        return;
    }
    controls.push(control);
}

fn unique_ids(controls: impl IntoIterator<Item = impl AsRef<str>>) -> Vec<ControlId> {
    let mut seen = BTreeSet::new();
    let mut ids = Vec::new();
    for control in controls {
        let id = control.as_ref().trim();
        if id.is_empty() {
            continue;
        }
        if seen.insert(id.to_owned()) {
            ids.push(id.to_owned());
        }
    }
    ids
}

/// Focus-order validation failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusOrderError {
    pub message: String,
}

impl FocusOrderError {
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for FocusOrderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for FocusOrderError {}

/// True for 100% through 200% native scaling.
#[must_use]
pub fn scale_is_supported(scale_factor: f32) -> bool {
    scale_factor.is_finite() && (MIN_SUPPORTED_SCALE..=MAX_SUPPORTED_SCALE).contains(&scale_factor)
}

/// Converts physical pixels to logical points at the native scale factor.
#[must_use]
pub fn logical_size(physical_size: [f32; 2], scale_factor: f32) -> [f32; 2] {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    [physical_size[0] / scale, physical_size[1] / scale]
}

/// Converts logical points to physical pixels at the native scale factor.
#[must_use]
pub fn physical_size(logical_size: [f32; 2], scale_factor: f32) -> [f32; 2] {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    [logical_size[0] * scale, logical_size[1] * scale]
}

/// A layout remains reachable when it uses wrapping/scrolling content and a
/// positive viewport; no essential action is clipped by a fixed-height panel.
#[must_use]
pub fn required_actions_reachable(
    scale_factor: f32,
    viewport_logical_size: [f32; 2],
    content_scrollable: bool,
) -> bool {
    scale_is_supported(scale_factor)
        && viewport_logical_size[0] > 0.0
        && viewport_logical_size[1] > 0.0
        && content_scrollable
}

/// A monitor work area in virtual-screen coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorWorkArea {
    pub device_name: String,
    pub work_area: [i32; 4],
    pub primary: bool,
}

impl MonitorWorkArea {
    #[must_use]
    pub fn new(device_name: impl Into<String>, work_area: [i32; 4], primary: bool) -> Self {
        Self {
            device_name: device_name.into(),
            work_area,
            primary,
        }
    }

    #[must_use]
    pub fn is_usable(&self) -> bool {
        work_area_is_usable(self.work_area)
    }

    #[must_use]
    pub fn contains_rect(&self, rect: [i32; 4]) -> bool {
        work_area_contains(self.work_area, rect)
    }
}

/// Read-only monitor information needed by the placement model.
pub trait MonitorInfo {
    fn device_name(&self) -> &str;
    fn work_area(&self) -> [i32; 4];
    fn is_primary(&self) -> bool;
}

impl MonitorInfo for MonitorWorkArea {
    fn device_name(&self) -> &str {
        &self.device_name
    }

    fn work_area(&self) -> [i32; 4] {
        self.work_area
    }

    fn is_primary(&self) -> bool {
        self.primary
    }
}

/// Why the window was restored or recentered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlacementReason {
    Restored,
    NoSavedPlacement,
    InvalidSavedRectangle,
    UnknownMonitor,
    OutsideWorkArea,
    NoUsableMonitor,
}

impl PlacementReason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Restored => "restored",
            Self::NoSavedPlacement => "no-saved-placement",
            Self::InvalidSavedRectangle => "invalid-saved-rectangle",
            Self::UnknownMonitor => "unknown-monitor",
            Self::OutsideWorkArea => "outside-work-area",
            Self::NoUsableMonitor => "no-usable-monitor",
        }
    }
}

/// A validated window rectangle in virtual-screen coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementDecision {
    pub rect: [i32; 4],
    pub monitor: String,
    pub work_area: [i32; 4],
    pub restored: bool,
    pub reason: PlacementReason,
}

impl PlacementDecision {
    #[must_use]
    pub const fn used_saved_placement(&self) -> bool {
        self.restored
    }

    #[must_use]
    pub const fn is_restored(&self) -> bool {
        self.restored
    }

    #[must_use]
    pub const fn is_centered(&self) -> bool {
        !self.restored
    }

    #[must_use]
    pub const fn rect(&self) -> [i32; 4] {
        self.rect
    }

    /// Alias for [`Self::rect`].
    #[must_use]
    pub const fn visible_rect(&self) -> [i32; 4] {
        self.rect
    }

    #[must_use]
    pub fn monitor_name(&self) -> &str {
        &self.monitor
    }

    #[must_use]
    pub const fn reason(&self) -> PlacementReason {
        self.reason
    }
}

/// Alias for callers that name the result after the design's
/// `visible_placement` function.
pub type VisiblePlacement = PlacementDecision;

impl PartialEq<[i32; 4]> for PlacementDecision {
    fn eq(&self, other: &[i32; 4]) -> bool {
        self.rect == *other
    }
}

impl PartialEq<PlacementDecision> for [i32; 4] {
    fn eq(&self, other: &PlacementDecision) -> bool {
        *self == other.rect
    }
}

impl PartialEq<UiPlacement> for PlacementDecision {
    fn eq(&self, other: &UiPlacement) -> bool {
        self.restored
            && self.monitor == other.monitor
            && self.work_area == other.work_area
            && self.rect == other.rect
    }
}

impl PartialEq<PlacementDecision> for UiPlacement {
    fn eq(&self, other: &PlacementDecision) -> bool {
        other == self
    }
}

/// Restores a saved window rectangle only when it is valid, belongs to an
/// available monitor, and is fully inside that monitor's current work area.
/// Otherwise the window is centered on the primary work area.
#[must_use]
pub fn visible_placement<M: MonitorInfo>(
    saved: Option<&UiPlacement>,
    monitors: &[M],
) -> PlacementDecision {
    visible_placement_with_size(
        saved,
        monitors,
        [DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT],
    )
}

/// [`visible_placement`] with an explicit default window size used when no
/// saved size is available.
#[must_use]
pub fn visible_placement_with_size<M: MonitorInfo>(
    saved: Option<&UiPlacement>,
    monitors: &[M],
    default_size: [i32; 2],
) -> PlacementDecision {
    let Some(saved) = saved else {
        return center_on_primary(monitors, default_size, PlacementReason::NoSavedPlacement);
    };
    if !rect_is_usable(saved.rect) || !work_area_contains(saved.work_area, saved.rect) {
        return center_on_primary(
            monitors,
            valid_size(saved.rect).unwrap_or(default_size),
            PlacementReason::InvalidSavedRectangle,
        );
    }
    let Some(monitor) = monitors
        .iter()
        .find(|monitor| monitor.device_name() == saved.monitor)
    else {
        return center_on_primary(
            monitors,
            valid_size(saved.rect).unwrap_or(default_size),
            PlacementReason::UnknownMonitor,
        );
    };
    let work_area = monitor.work_area();
    if !work_area_is_usable(work_area) || !work_area_contains(work_area, saved.rect) {
        return center_on_primary(
            monitors,
            valid_size(saved.rect).unwrap_or(default_size),
            PlacementReason::OutsideWorkArea,
        );
    }
    PlacementDecision {
        rect: saved.rect,
        monitor: monitor.device_name().to_owned(),
        work_area,
        restored: true,
        reason: PlacementReason::Restored,
    }
}

/// Convenience form returning only the visible rectangle.
#[must_use]
pub fn visible_rect<M: MonitorInfo>(saved: Option<&UiPlacement>, monitors: &[M]) -> [i32; 4] {
    visible_placement(saved, monitors).rect
}

/// Centers a window of `size` on the primary work area, or on the first
/// usable work area when no primary is reported.
#[must_use]
pub fn center_on_primary<M: MonitorInfo>(
    monitors: &[M],
    size: [i32; 2],
    reason: PlacementReason,
) -> PlacementDecision {
    let primary = monitors
        .iter()
        .find(|monitor| monitor.is_primary() && work_area_is_usable(monitor.work_area()))
        .or_else(|| {
            monitors
                .iter()
                .find(|monitor| work_area_is_usable(monitor.work_area()))
        });
    let Some(monitor) = primary else {
        let [width, height] = normalize_size(size);
        return PlacementDecision {
            rect: [0, 0, width, height],
            monitor: String::new(),
            work_area: [0, 0, 0, 0],
            restored: false,
            reason: PlacementReason::NoUsableMonitor,
        };
    };
    let work_area = monitor.work_area();
    let [width, height] = normalize_size(size);
    let width = width.min(work_area[2].max(1));
    let height = height.min(work_area[3].max(1));
    let x = i64::from(work_area[0]) + (i64::from(work_area[2]) - i64::from(width)) / 2;
    let y = i64::from(work_area[1]) + (i64::from(work_area[3]) - i64::from(height)) / 2;
    PlacementDecision {
        rect: [
            i32::try_from(x).unwrap_or(i32::MIN),
            i32::try_from(y).unwrap_or(i32::MIN),
            width,
            height,
        ],
        monitor: monitor.device_name().to_owned(),
        work_area,
        restored: false,
        reason,
    }
}

fn work_area_is_usable(work_area: [i32; 4]) -> bool {
    work_area[2] > 0 && work_area[3] > 0
}

fn rect_is_usable(rect: [i32; 4]) -> bool {
    rect[2] > 0 && rect[3] > 0
}

fn valid_size(rect: [i32; 4]) -> Option<[i32; 2]> {
    rect_is_usable(rect).then_some([rect[2], rect[3]])
}

fn normalize_size(size: [i32; 2]) -> [i32; 2] {
    [
        if size[0] > 0 {
            size[0]
        } else {
            DEFAULT_WINDOW_WIDTH
        },
        if size[1] > 0 {
            size[1]
        } else {
            DEFAULT_WINDOW_HEIGHT
        },
    ]
}

fn work_area_contains(work_area: [i32; 4], rect: [i32; 4]) -> bool {
    if !work_area_is_usable(work_area) || !rect_is_usable(rect) {
        return false;
    }
    let [x, y, width, height] = work_area;
    let [rect_x, rect_y, rect_width, rect_height] = rect;
    i64::from(rect_x) >= i64::from(x)
        && i64::from(rect_y) >= i64::from(y)
        && i64::from(rect_x) + i64::from(rect_width) <= i64::from(x) + i64::from(width)
        && i64::from(rect_y) + i64::from(rect_height) <= i64::from(y) + i64::from(height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::companion_run::UiPlacement;
    use crate::companion_tail::TailStatus;

    fn monitors() -> Vec<MonitorWorkArea> {
        vec![
            MonitorWorkArea::new("primary", [0, 0, 1920, 1040], true),
            MonitorWorkArea::new("secondary", [1920, 0, 2560, 1400], false),
        ]
    }

    #[test]
    fn focus_order_wraps_and_contains_dialogs() {
        let order = FocusOrder::new(["a", "b", "c"]);
        assert_eq!(order.next(Some("a")), Some("b".to_owned()));
        assert_eq!(order.next(Some("c")), Some("a".to_owned()));
        assert_eq!(order.previous(Some("a")), Some("c".to_owned()));
        assert_eq!(order.tab(None), Some("a".to_owned()));
        assert_eq!(order.shift_tab(None), Some("c".to_owned()));
        assert!(order.covers_exactly_once(&["a".to_owned(), "b".to_owned(), "c".to_owned()]));

        let modal = order
            .clone()
            .with_dialog("dialog", ["b", "c"], Some("a".to_owned()));
        assert_eq!(modal.next(Some("c")), Some("b".to_owned()));
        assert!(modal.dialog_is_contained());
        assert!(!modal.contains("a"));
        assert!(modal.without_dialog().contains("a"));
    }

    #[test]
    fn focus_state_preserves_focus_on_content_updates_and_restores_after_escape() {
        let order = FocusOrder::new(["a", "b"]);
        let mut state = FocusState::new();
        assert_eq!(
            state.apply(&order, FocusCommand::Tab),
            FocusEffect::Focused("a".to_owned())
        );
        assert_eq!(
            state.apply(&order, FocusCommand::ContentUpdated),
            FocusEffect::None
        );
        assert_eq!(state.focused.as_deref(), Some("a"));

        let dialog = DialogFocus::new("dialog", ["b"], Some("a".to_owned()));
        state.open_dialog(&dialog);
        assert_eq!(state.focused.as_deref(), Some("b"));
        assert_eq!(
            state.apply(&order, FocusCommand::Escape),
            FocusEffect::DialogClosed
        );
        assert_eq!(state.focused.as_deref(), Some("a"));
    }

    #[test]
    fn statuses_always_carry_text_or_a_symbol() {
        for status in [
            StatusText::from_completion(CompletionStatus::NotStarted),
            StatusText::from_completion(CompletionStatus::CompleteWithGaps),
            StatusText::from_tail_status(TailStatus::Malformed),
            StatusText::from_save_status(SaveStatus::Unsaved),
            StatusText::required(true),
            StatusText::validation_errors(&["bad".to_owned()]),
            StatusText::cross_check_outcome(None),
        ] {
            assert!(status.is_color_independent());
            assert_ne!(status.display_text().trim(), "");
        }
    }

    #[test]
    fn accessible_view_has_unique_names_and_complete_focus_order() {
        let state = AccessibleViewState {
            has_session: true,
            has_run: true,
            step_count: 3,
            annotation_actions: vec![AccessibleAction::new(
                "marker",
                "Annotate Marker",
                "F8 while the Companion has focus",
            )],
            fields: vec![AccessibleField::new("amount", "Amount").required(true)],
            cross_checks: vec!["capacity".to_owned()],
            screenshot_prompts: vec!["grid".to_owned()],
            has_saved_screenshots: true,
            has_anomalies: true,
            has_revisions: true,
            has_pending_observations: true,
            dialog: Some(AccessibleDialog::new(
                "annotation-dialog",
                "Confirm annotation",
                vec![
                    AccessibleControl::new(
                        "annotation-label",
                        ControlRole::TextInput,
                        "Annotation label",
                    ),
                    AccessibleControl::new(
                        "annotation-confirm",
                        ControlRole::Button,
                        "Confirm annotation",
                    ),
                ],
            )),
            ..AccessibleViewState::default()
        };
        let view = AccessibleView::new(&state);
        assert!(view.all_controls_have_names());
        assert!(view.focus_reaches_every_control());
        assert!(view.statuses_are_color_independent());
        assert!(view.focus_order.dialog_is_contained());
        assert!(!view.focus_order.contains("session-selector"));
        assert!(view.focus_order.contains("annotation-confirm"));
        assert_eq!(required_elements().len(), 6);
    }

    #[test]
    fn scale_and_reachability_cover_200_percent() {
        assert!(scale_is_supported(1.0));
        assert!(scale_is_supported(1.5));
        assert!(scale_is_supported(2.0));
        assert!(!scale_is_supported(2.01));
        assert!(!scale_is_supported(f32::NAN));
        assert_eq!(logical_size([1920.0, 1080.0], 2.0), [960.0, 540.0]);
        assert_eq!(physical_size([960.0, 540.0], 2.0), [1920.0, 1080.0]);
        assert!(required_actions_reachable(2.0, [960.0, 540.0], true));
        assert!(!required_actions_reachable(2.0, [0.0, 540.0], true));
    }

    #[test]
    fn restores_only_a_usable_saved_rectangle_on_an_available_monitor() {
        let monitors = monitors();
        let saved = UiPlacement::new(
            "secondary".to_owned(),
            [1920, 0, 2560, 1400],
            [2000, 100, 1200, 900],
        );
        let restored = visible_placement(Some(&saved), &monitors);
        assert!(restored.restored);
        assert_eq!(restored.rect, [2000, 100, 1200, 900]);
        assert_eq!(restored.monitor, "secondary");
        assert_eq!(visible_rect(Some(&saved), &monitors), saved.rect);

        let offscreen = UiPlacement::new(
            "secondary".to_owned(),
            [1920, 0, 4000, 1400],
            [4400, 100, 1200, 900],
        );
        let centered = visible_placement(Some(&offscreen), &monitors);
        assert!(!centered.restored);
        assert_eq!(centered.reason, PlacementReason::OutsideWorkArea);
        assert_eq!(centered.monitor, "primary");
        assert!(monitors[0].contains_rect(centered.rect));
        assert_eq!(centered.rect, [360, 70, 1200, 900]);

        let missing = UiPlacement::new("gone".to_owned(), [0, 0, 100, 100], [0, 0, 100, 100]);
        let centered = visible_placement(Some(&missing), &monitors);
        assert_eq!(centered.reason, PlacementReason::UnknownMonitor);
        assert_eq!(centered.monitor, "primary");

        let no_saved = visible_placement(None, &monitors);
        assert_eq!(no_saved.reason, PlacementReason::NoSavedPlacement);
        assert_eq!(no_saved.rect, [320, 120, 1280, 800]);
    }
}
