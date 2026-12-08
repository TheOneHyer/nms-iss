// Feature: probe-session-companion, Property 16: Accessible view models retain keyboard reachability and non-color state
//! Property 16: Accessible view models retain keyboard reachability and non-color state
//!
//! **Validates: Requirements 5.6, 16.1, 16.2, 16.3, 16.4, 16.5, 16.6, 16.7, 16.8, 16.9, 16.10, 17.10**
//!
//! Generated view states vary session/run availability, checklist step and
//! field counts, annotation actions, screenshot prompts, dialog scopes, and
//! extra controls. Focus orders are also generated independently so Tab and
//! Shift+Tab reachability is checked over arbitrary logical orders, including
//! wraparound and modal containment. Display scale is generated from the three
//! supported native factors (100%, 150%, and 200%).
//!
//! Every status variant is exercised through `StatusText`: completion, tail,
//! save, required, validation, `Cross_Check`, informational, error, and raw
//! text/symbol combinations. Content updates change the tail status and
//! pending-observation state and are checked to leave focus and dialog state
//! untouched. Scroll and in-progress editor snapshots are carried through the
//! same update path so they remain exactly as the user left them.
//!
//! Window placement is generated from restorable, partially outside, unknown
//! monitor, invalid rectangle, no-saved-placement, and no-usable-monitor cases.
//! A saved rectangle is restored only when it is fully inside an available
//! monitor work area; every other outcome must be centered on the primary
//! work area (or the first usable one).

use std::collections::BTreeSet;

use iss_logic::companion_run::{CompletionStatus, SaveStatus, UiPlacement};
use iss_logic::companion_tail::TailStatus;
use iss_logic::companion_view::{
    AccessibleAction, AccessibleControl, AccessibleDialog, AccessibleField, AccessibleView,
    AccessibleViewState, ControlId, ControlRole, DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH,
    FOCUS_CONTRAST_RATIO, FOCUS_STROKE_WIDTH, FocusCommand, FocusEffect, FocusOrder, FocusState,
    MAX_SUPPORTED_SCALE, MIN_SUPPORTED_SCALE, MonitorWorkArea, PlacementDecision, PlacementReason,
    StatusText, accessible_statuses, required_actions_reachable, required_elements,
    scale_is_supported, visible_placement, visible_rect,
};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;

const SCALE_FACTORS: [f32; 3] = [1.0, 1.5, 2.0];
const REQUIRED_ELEMENT_IDS: [&str; 6] = [
    "current-step",
    "next-action",
    "latest-marker",
    "latest-snapshot",
    "save-status",
    "session-integrity",
];
const RETURN_FOCUS_IDS: [&str; 3] = ["session-selector", "refresh-sessions", "open-folder"];

#[derive(Debug, Clone)]
struct ActionSpec {
    name: String,
    instructions: String,
}

#[derive(Debug, Clone)]
struct FieldSpec {
    label: String,
    required: bool,
    multiline: bool,
    has_unit: bool,
}

#[derive(Debug, Clone)]
struct ControlSpec {
    role: ControlRole,
    name: String,
    required: bool,
}

impl ControlSpec {
    fn build(&self, id: String) -> AccessibleControl {
        AccessibleControl::new(id, self.role, self.name.clone()).required(self.required)
    }
}

#[derive(Debug, Clone, Copy)]
enum ReturnFocus {
    None,
    SessionSelector,
    RefreshSessions,
    OpenFolder,
}

impl ReturnFocus {
    fn id(self) -> Option<ControlId> {
        match self {
            Self::None => None,
            Self::SessionSelector => Some("session-selector".to_owned()),
            Self::RefreshSessions => Some("refresh-sessions".to_owned()),
            Self::OpenFolder => Some("open-folder".to_owned()),
        }
    }
}

#[derive(Debug, Clone)]
struct DialogSpec {
    title: String,
    controls: Vec<ControlSpec>,
    return_to: ReturnFocus,
}

impl DialogSpec {
    fn build(&self) -> AccessibleDialog {
        let controls = self
            .controls
            .iter()
            .enumerate()
            .map(|(index, control)| control.build(format!("dialog-{index}")))
            .collect();
        AccessibleDialog::new("view-dialog", self.title.clone(), controls)
            .with_return_focus(self.return_to.id())
    }
}

#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
struct ViewFlags {
    has_session: bool,
    session_count: usize,
    needs_probe_choice: bool,
    has_run: bool,
    step_count: usize,
    has_saved_screenshots: bool,
    has_anomalies: bool,
    has_revisions: bool,
    has_review: bool,
    has_recovery: bool,
    has_pending_observations: bool,
}

#[derive(Debug, Clone)]
struct ViewContents {
    actions: Vec<ActionSpec>,
    fields: Vec<FieldSpec>,
    cross_checks: Vec<String>,
    screenshot_prompts: Vec<String>,
}

#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
struct ViewSpec {
    flags: ViewFlags,
    actions: Vec<ActionSpec>,
    fields: Vec<FieldSpec>,
    cross_checks: Vec<String>,
    screenshot_prompts: Vec<String>,
    dialog: Option<DialogSpec>,
    extra_controls: Vec<ControlSpec>,
}

impl ViewSpec {
    fn state(&self) -> AccessibleViewState {
        AccessibleViewState {
            has_session: self.flags.has_session,
            session_count: self.flags.session_count,
            needs_probe_choice: self.flags.needs_probe_choice,
            has_run: self.flags.has_run,
            step_count: self.flags.step_count,
            annotation_actions: self
                .actions
                .iter()
                .enumerate()
                .map(|(index, action)| {
                    AccessibleAction::new(
                        format!("action-{index}"),
                        action.name.clone(),
                        action.instructions.clone(),
                    )
                })
                .collect(),
            fields: self
                .fields
                .iter()
                .enumerate()
                .map(|(index, field)| {
                    AccessibleField::new(format!("field-{index}"), field.label.clone())
                        .required(field.required)
                        .multiline(field.multiline)
                        .has_unit(field.has_unit)
                })
                .collect(),
            cross_checks: unique_strings(&self.cross_checks),
            screenshot_prompts: self.screenshot_prompts.clone(),
            has_saved_screenshots: self.flags.has_saved_screenshots,
            has_anomalies: self.flags.has_anomalies,
            has_revisions: self.flags.has_revisions,
            has_review: self.flags.has_review,
            has_recovery: self.flags.has_recovery,
            has_pending_observations: self.flags.has_pending_observations,
            dialog: self.dialog.as_ref().map(DialogSpec::build),
            extra_controls: self
                .extra_controls
                .iter()
                .enumerate()
                .map(|(index, control)| control.build(format!("extra-{index}")))
                .collect(),
        }
    }
}

#[derive(Debug, Clone)]
enum StatusSpec {
    Completion(CompletionStatus),
    Tail(TailStatus),
    Save(SaveStatus),
    Required(bool),
    Validation(Vec<String>),
    CrossCheck(Option<String>),
    Info(String),
    Error(String),
    Raw { text: String, symbol: String },
}

impl StatusSpec {
    fn build(&self) -> StatusText {
        match self {
            Self::Completion(status) => StatusText::from_completion(*status),
            Self::Tail(status) => StatusText::from_tail_status(*status),
            Self::Save(status) => StatusText::from_save_status(*status),
            Self::Required(required) => StatusText::required(*required),
            Self::Validation(errors) => StatusText::validation_errors(errors),
            Self::CrossCheck(outcome) => StatusText::cross_check_outcome(outcome.as_deref()),
            Self::Info(text) => StatusText::info(text),
            Self::Error(text) => StatusText::error(text),
            Self::Raw { text, symbol } => StatusText::new(text, symbol),
        }
    }

    fn expected_text(&self) -> Option<String> {
        match self {
            Self::Completion(status) => Some(status.as_str().to_owned()),
            Self::Tail(status) => Some(status.as_str().to_owned()),
            Self::Save(status) => Some(status.as_str().to_owned()),
            Self::Required(required) => {
                Some(if *required { "required" } else { "optional" }.to_owned())
            }
            Self::CrossCheck(Some(outcome)) => Some(outcome.clone()),
            Self::CrossCheck(None) => Some("no outcome selected".to_owned()),
            Self::Info(text) | Self::Error(text) => Some(text.clone()),
            Self::Validation(_) | Self::Raw { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct ReadingState {
    scroll_y: f32,
    edit_text: String,
    edit_cursor: usize,
    selection: Option<(usize, usize)>,
}

#[derive(Debug, Clone)]
struct InteractionState {
    focus: FocusState,
    reading: ReadingState,
}

impl InteractionState {
    /// Content updates notify the pure focus model only. The caller-owned
    /// scroll and editor snapshots must survive the update unchanged.
    fn apply_content_update(
        &mut self,
        order: &FocusOrder,
        tail_status: TailStatus,
    ) -> (FocusEffect, StatusText) {
        (
            self.focus.apply_content_update(order),
            StatusText::from_tail_status(tail_status),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlacementMode {
    NoSaved,
    Restorable,
    OutsideWorkArea,
    UnknownMonitor,
    InvalidSavedRect,
    NoUsableMonitor,
}

#[derive(Debug, Clone)]
struct PlacementCase {
    mode: PlacementMode,
    monitors: Vec<MonitorWorkArea>,
    saved: Option<UiPlacement>,
}

#[derive(Debug, Clone)]
struct Scenario {
    view: ViewSpec,
    focus_ids: Vec<String>,
    scale: f32,
    viewport: [f32; 2],
    statuses: Vec<StatusSpec>,
    tail_statuses: Vec<TailStatus>,
    reading: ReadingState,
    placement: PlacementCase,
    new_records: usize,
}

fn identifier() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9-]{0,12}"
}

fn label() -> impl Strategy<Value = String> {
    "[A-Za-z][A-Za-z0-9 _-]{0,24}"
}

fn interactive_role() -> impl Strategy<Value = ControlRole> {
    prop::sample::select(vec![
        ControlRole::Button,
        ControlRole::TextInput,
        ControlRole::MultilineTextInput,
        ControlRole::ComboBox,
        ControlRole::CheckBox,
        ControlRole::RadioButton,
        ControlRole::Disclosure,
    ])
}

fn any_role() -> impl Strategy<Value = ControlRole> {
    prop::sample::select(vec![
        ControlRole::Button,
        ControlRole::TextInput,
        ControlRole::MultilineTextInput,
        ControlRole::ComboBox,
        ControlRole::CheckBox,
        ControlRole::RadioButton,
        ControlRole::Disclosure,
        ControlRole::Image,
        ControlRole::Status,
        ControlRole::Dialog,
        ControlRole::Group,
        ControlRole::Other,
    ])
}

fn action_spec() -> impl Strategy<Value = ActionSpec> {
    (label(), label()).prop_map(|(name, instructions)| ActionSpec { name, instructions })
}

fn field_spec() -> impl Strategy<Value = FieldSpec> {
    (label(), any::<bool>(), any::<bool>(), any::<bool>()).prop_map(
        |(label, required, multiline, has_unit)| FieldSpec {
            label,
            required,
            multiline,
            has_unit,
        },
    )
}

fn interactive_control_spec() -> impl Strategy<Value = ControlSpec> {
    (interactive_role(), label(), any::<bool>()).prop_map(|(role, name, required)| ControlSpec {
        role,
        name,
        required,
    })
}

fn any_control_spec() -> impl Strategy<Value = ControlSpec> {
    (any_role(), label(), any::<bool>()).prop_map(|(role, name, required)| ControlSpec {
        role,
        name,
        required,
    })
}

fn return_focus() -> impl Strategy<Value = ReturnFocus> {
    prop::sample::select(vec![
        ReturnFocus::None,
        ReturnFocus::SessionSelector,
        ReturnFocus::RefreshSessions,
        ReturnFocus::OpenFolder,
    ])
}

fn dialog_spec() -> impl Strategy<Value = DialogSpec> {
    (
        label(),
        prop::collection::vec(interactive_control_spec(), 1..5),
        return_focus(),
    )
        .prop_map(|(title, controls, return_to)| DialogSpec {
            title,
            controls,
            return_to,
        })
}

fn view_flags() -> impl Strategy<Value = ViewFlags> {
    (
        (
            any::<bool>(),
            0usize..8,
            any::<bool>(),
            prop::bool::weighted(0.75),
            0usize..6,
        ),
        (
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
        ),
    )
        .prop_map(
            |(
                (has_session, session_count, needs_probe_choice, has_run, step_count),
                (
                    has_saved_screenshots,
                    has_anomalies,
                    has_revisions,
                    has_review,
                    has_recovery,
                    has_pending_observations,
                ),
            )| ViewFlags {
                has_session,
                session_count,
                needs_probe_choice,
                has_run,
                step_count,
                has_saved_screenshots,
                has_anomalies,
                has_revisions,
                has_review,
                has_recovery,
                has_pending_observations,
            },
        )
}

fn view_contents() -> impl Strategy<Value = ViewContents> {
    (
        prop::collection::vec(action_spec(), 0..4),
        prop::collection::vec(field_spec(), 0..4),
        prop::collection::vec(identifier(), 0..3),
        prop::collection::vec(identifier(), 0..3),
    )
        .prop_map(
            |(actions, fields, cross_checks, screenshot_prompts)| ViewContents {
                actions,
                fields,
                cross_checks,
                screenshot_prompts,
            },
        )
}

fn view_spec() -> impl Strategy<Value = ViewSpec> {
    (
        view_flags(),
        view_contents(),
        prop_oneof![
            1 => Just(None),
            2 => dialog_spec().prop_map(Some),
        ],
        prop::collection::vec(any_control_spec(), 0..3),
    )
        .prop_map(|(flags, contents, dialog, extra_controls)| ViewSpec {
            flags,
            actions: contents.actions,
            fields: contents.fields,
            cross_checks: contents.cross_checks,
            screenshot_prompts: contents.screenshot_prompts,
            dialog,
            extra_controls,
        })
}

fn completion_status() -> impl Strategy<Value = CompletionStatus> {
    prop::sample::select(vec![
        CompletionStatus::NotStarted,
        CompletionStatus::InProgress,
        CompletionStatus::Reopened,
        CompletionStatus::Completed,
        CompletionStatus::CompletedWithGaps,
        CompletionStatus::Complete,
        CompletionStatus::CompleteWithGaps,
        CompletionStatus::NotCovered,
        CompletionStatus::Blocked,
    ])
}

fn tail_status() -> impl Strategy<Value = TailStatus> {
    prop::sample::select(vec![
        TailStatus::Waiting,
        TailStatus::Live,
        TailStatus::Paused,
        TailStatus::Stale,
        TailStatus::Malformed,
        TailStatus::Truncated,
        TailStatus::Closed,
    ])
}

fn save_status() -> impl Strategy<Value = SaveStatus> {
    prop::sample::select(vec![SaveStatus::Saved, SaveStatus::Unsaved])
}

fn status_spec() -> impl Strategy<Value = StatusSpec> {
    prop_oneof![
        completion_status().prop_map(StatusSpec::Completion),
        tail_status().prop_map(StatusSpec::Tail),
        save_status().prop_map(StatusSpec::Save),
        any::<bool>().prop_map(StatusSpec::Required),
        prop::collection::vec(label(), 0..3).prop_map(StatusSpec::Validation),
        prop::option::of(label()).prop_map(StatusSpec::CrossCheck),
        label().prop_map(StatusSpec::Info),
        label().prop_map(StatusSpec::Error),
        (label(), label()).prop_map(|(text, symbol)| StatusSpec::Raw { text, symbol }),
        (Just(String::new()), label()).prop_map(|(text, symbol)| StatusSpec::Raw { text, symbol }),
        (label(), Just(String::new())).prop_map(|(text, symbol)| StatusSpec::Raw { text, symbol }),
    ]
}

fn reading_state() -> impl Strategy<Value = ReadingState> {
    (
        0.0f32..100_000.0,
        "[A-Za-z0-9 .,_-]{0,48}",
        0usize..64,
        prop::option::of((0usize..64, 0usize..64)),
    )
        .prop_map(
            |(scroll_y, edit_text, edit_cursor, selection)| ReadingState {
                scroll_y,
                edit_text,
                edit_cursor,
                selection,
            },
        )
}

fn placement_case() -> impl Strategy<Value = PlacementCase> {
    (
        prop::sample::select(vec![
            PlacementMode::NoSaved,
            PlacementMode::Restorable,
            PlacementMode::OutsideWorkArea,
            PlacementMode::UnknownMonitor,
            PlacementMode::InvalidSavedRect,
            PlacementMode::NoUsableMonitor,
        ]),
        prop::collection::vec(
            (-1500i32..1500, -800i32..800, 320i32..3000, 240i32..2000),
            1..4,
        ),
        0usize..4,
    )
        .prop_map(|(mode, areas, index)| build_placement_case(mode, &areas, index))
}

fn build_placement_case(
    mode: PlacementMode,
    areas: &[(i32, i32, i32, i32)],
    index: usize,
) -> PlacementCase {
    let mut monitors = areas
        .iter()
        .enumerate()
        .map(|(index, &(x, y, width, height))| {
            MonitorWorkArea::new(
                format!("monitor-{index}"),
                [x, y, width, height],
                index == 0,
            )
        })
        .collect::<Vec<_>>();
    let chosen = index % monitors.len();
    let saved = match mode {
        PlacementMode::NoSaved => None,
        PlacementMode::Restorable => {
            let monitor = &monitors[chosen];
            let work_area = monitor.work_area;
            Some(UiPlacement::new(
                monitor.device_name.clone(),
                work_area,
                inside_rect(work_area),
            ))
        }
        PlacementMode::OutsideWorkArea => {
            let monitor = &monitors[chosen];
            let work_area = monitor.work_area;
            let recorded = [
                work_area[0],
                work_area[1],
                work_area[2] + 400,
                work_area[3] + 400,
            ];
            let rect = [
                work_area[0] + work_area[2] - 10,
                work_area[1] + 10,
                200,
                100,
            ];
            Some(UiPlacement::new(
                monitor.device_name.clone(),
                recorded,
                rect,
            ))
        }
        PlacementMode::UnknownMonitor => {
            let monitor = &monitors[chosen];
            let work_area = monitor.work_area;
            Some(UiPlacement::new(
                "missing-monitor".to_owned(),
                work_area,
                inside_rect(work_area),
            ))
        }
        PlacementMode::InvalidSavedRect => {
            let monitor = &monitors[chosen];
            let work_area = monitor.work_area;
            Some(UiPlacement::new(
                monitor.device_name.clone(),
                work_area,
                [work_area[0], work_area[1], 0, 100],
            ))
        }
        PlacementMode::NoUsableMonitor => {
            let monitor = &monitors[chosen];
            let work_area = monitor.work_area;
            let saved = UiPlacement::new(
                monitor.device_name.clone(),
                work_area,
                inside_rect(work_area),
            );
            for monitor in &mut monitors {
                monitor.work_area[2] = 0;
                monitor.work_area[3] = 0;
            }
            Some(saved)
        }
    };
    PlacementCase {
        mode,
        monitors,
        saved,
    }
}

fn inside_rect(work_area: [i32; 4]) -> [i32; 4] {
    let width = (work_area[2] / 2).max(1);
    let height = (work_area[3] / 2).max(1);
    [
        work_area[0] + work_area[2] / 4,
        work_area[1] + work_area[3] / 4,
        width,
        height,
    ]
}

fn scenario() -> impl Strategy<Value = Scenario> {
    (
        view_spec(),
        prop::collection::vec(identifier(), 0..12),
        prop::sample::select(SCALE_FACTORS.to_vec()),
        prop::sample::select(vec![
            [1280.0, 720.0],
            [1920.0, 1080.0],
            [2560.0, 1440.0],
            [3840.0, 2160.0],
            [800.0, 600.0],
        ]),
        prop::collection::vec(status_spec(), 1..6),
        prop::collection::vec(tail_status(), 1..5),
        reading_state(),
        placement_case(),
        0usize..5,
    )
        .prop_map(
            |(
                view,
                focus_ids,
                scale,
                viewport,
                statuses,
                tail_statuses,
                reading,
                placement,
                new_records,
            )| Scenario {
                view,
                focus_ids,
                scale,
                viewport,
                statuses,
                tail_statuses,
                reading,
                placement,
                new_records,
            },
        )
}

fn unique_strings(values: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    values
        .iter()
        .filter(|value| seen.insert((*value).clone()))
        .cloned()
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// **Validates: Requirements 5.6, 16.1, 16.2, 16.3, 16.4, 16.5, 16.6, 16.7, 16.8, 16.9, 16.10, 17.10**
    #[test]
    fn accessible_view_models_retain_keyboard_reachability_and_non_color_state(
        scenario in scenario()
    ) {
        check_scenario(&scenario)?;
    }
}

fn check_scenario(scenario: &Scenario) -> Result<(), TestCaseError> {
    prop_assert!(SCALE_FACTORS.contains(&scenario.scale));
    let state = scenario.view.state();
    let view = AccessibleView::new(&state);

    check_controls(&view, &state)?;
    check_view_focus_order(&view)?;
    check_dialog_focus(&view)?;
    check_generated_focus_order(&scenario.focus_ids)?;
    check_statuses(&scenario.statuses, &state)?;
    check_scale_and_required_elements(scenario.scale, scenario.viewport, &view)?;
    check_content_updates(scenario, &view)?;
    check_placement(&scenario.placement)?;
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn check_controls(view: &AccessibleView, state: &AccessibleViewState) -> Result<(), TestCaseError> {
    prop_assert!(view.all_controls_have_names());
    prop_assert!(view.focus_reaches_every_control());
    prop_assert!(view.statuses_are_color_independent());
    prop_assert!(view.focus_order.dialog_is_contained());

    for control in &view.controls {
        prop_assert!(
            control.has_accessible_name(),
            "control `{}` has an empty accessible name",
            control.id
        );
        prop_assert!(
            control.validation_errors().is_empty(),
            "control `{}` has validation errors: {:?}",
            control.id,
            control.validation_errors()
        );
    }

    for id in ["session-selector", "refresh-sessions", "open-folder"] {
        prop_assert!(view.control(id).is_some(), "missing base control {id}");
    }
    prop_assert_eq!(
        view.control("session-selector")
            .map(AccessibleControl::name),
        Some("Session")
    );

    if state.has_session {
        for id in ["review-runs", "checklist-selector", "open-run"] {
            prop_assert!(view.control(id).is_some(), "missing session control {id}");
        }
        prop_assert_eq!(
            view.control("probe-selector").is_some(),
            state.needs_probe_choice
        );
    } else {
        prop_assert!(view.control("checklist-selector").is_none());
    }

    if state.has_review {
        for id in ["open-review-read-only", "start-migration", "cancel-review"] {
            prop_assert!(view.control(id).is_some(), "missing review control {id}");
        }
    }
    if state.has_recovery {
        for id in ["confirm-recovery", "cancel-recovery"] {
            prop_assert!(view.control(id).is_some(), "missing recovery control {id}");
        }
    }

    if state.has_run {
        for id in [
            "previous-step",
            "next-step",
            "pause-log",
            "copy-probe-check",
            "notes",
            "save-notes",
            "screenshot-reference",
            "screenshot-caption",
            "paste-screenshot",
            "choose-screenshot",
            "step-completion-reason",
            "complete-step",
            "complete-step-with-gaps",
            "run-completion-reason",
            "complete-run",
            "complete-run-with-gaps",
        ] {
            prop_assert!(view.control(id).is_some(), "missing run control {id}");
        }
        prop_assert_eq!(
            view.control("show-latest-observations").is_some(),
            state.has_pending_observations
        );

        let revisit_count = view
            .controls
            .iter()
            .filter(|control| control.id.starts_with("revisit-step-"))
            .count();
        prop_assert_eq!(revisit_count, state.step_count);
        for index in 0..state.step_count {
            let control = view
                .control(&format!("revisit-step-{index}"))
                .expect("generated revisit control");
            let expected_name = format!("Revisit step {}", index + 1);
            prop_assert_eq!(control.name(), expected_name.as_str());
        }

        for (index, action) in state.annotation_actions.iter().enumerate() {
            let control = view
                .control(&format!("annotation-{}", action.id))
                .expect("generated annotation action");
            prop_assert_eq!(control.name(), action.name.as_str());
            prop_assert!(control.is_focusable());
            prop_assert!(
                control
                    .instructions
                    .as_deref()
                    .is_some_and(|instructions| !instructions.trim().is_empty()),
                "annotation action {index} lacks accessible instructions"
            );
        }

        for field in &state.fields {
            let control_id = format!("field-{}", field.id);
            let control = view.control(&control_id).expect("generated field");
            prop_assert_eq!(control.name(), field.label.as_str());
            prop_assert_eq!(control.required, field.required);
            prop_assert_eq!(
                control.role,
                if field.multiline {
                    ControlRole::MultilineTextInput
                } else {
                    ControlRole::TextInput
                }
            );
            if field.has_unit {
                let unit = view
                    .control(&format!("{control_id}-unit"))
                    .expect("generated unit input");
                prop_assert!(!unit.name().trim().is_empty());
            }
            let save = view
                .control(&format!("save-field-{}", field.id))
                .expect("generated field save");
            prop_assert_eq!(save.role, ControlRole::Button);
            prop_assert!(!save.name().trim().is_empty());
        }

        for cross_check in &state.cross_checks {
            let ui = view
                .control(&format!("cross-check-{cross_check}-ui"))
                .expect("generated Cross_Check UI value");
            prop_assert!(
                ui.instructions
                    .as_deref()
                    .is_some_and(|instructions| !instructions.trim().is_empty())
            );
            let note = view
                .control(&format!("cross-check-{cross_check}-note"))
                .expect("generated Cross_Check note");
            prop_assert_eq!(note.role, ControlRole::MultilineTextInput);
            for outcome in ["match", "mismatch", "unresolved", "not-observed"] {
                let control = view
                    .control(&format!("cross-check-{cross_check}-{outcome}"))
                    .expect("generated Cross_Check outcome");
                prop_assert_eq!(control.role, ControlRole::RadioButton);
                prop_assert!(!control.name().trim().is_empty());
            }
            let save_id = format!("cross-check-{cross_check}-save");
            prop_assert!(view.control(&save_id).is_some());
        }

        prop_assert_eq!(
            view.control("anomaly-description").is_some(),
            state.has_anomalies
        );
        prop_assert_eq!(view.control("save-anomaly").is_some(), state.has_anomalies);
        prop_assert_eq!(
            view.control("revision-history").is_some(),
            state.has_revisions
        );
        prop_assert_eq!(
            view.control("screenshot-prompt").is_some(),
            !state.screenshot_prompts.is_empty()
        );
        prop_assert_eq!(
            view.control("save-screenshot-caption").is_some(),
            state.has_saved_screenshots
        );
    } else {
        for id in ["previous-step", "next-step", "notes", "complete-step"] {
            prop_assert!(view.control(id).is_none(), "unexpected run control {id}");
        }
    }

    if let Some(dialog) = &state.dialog {
        prop_assert!(
            dialog
                .return_focus
                .as_deref()
                .is_none_or(|id| RETURN_FOCUS_IDS.contains(&id))
        );
        for control in &dialog.controls {
            prop_assert!(
                view.control(&control.id).is_some(),
                "missing dialog control {}",
                control.id
            );
        }
    }
    for control in &state.extra_controls {
        prop_assert!(
            view.control(&control.id).is_some(),
            "missing extra control {}",
            control.id
        );
    }
    Ok(())
}

fn check_view_focus_order(view: &AccessibleView) -> Result<(), TestCaseError> {
    let order = &view.focus_order;
    let focusable = view
        .controls
        .iter()
        .filter(|control| control.focusable)
        .map(|control| control.id.clone())
        .collect::<Vec<_>>();
    prop_assert_eq!(order.all(), focusable.as_slice());
    prop_assert!(order.covers_exactly_once(&focusable));

    if let Some(dialog) = &order.dialog {
        prop_assert_eq!(order.active_controls(), dialog.controls.as_slice());
        prop_assert!(!order.contains("session-selector"));
        for id in &dialog.controls {
            prop_assert!(order.contains(id));
        }
        check_traversal(&order.clone().without_dialog())?;
    } else {
        prop_assert_eq!(order.active_controls(), focusable.as_slice());
    }
    check_traversal(order)?;

    if order.dialog.is_none() && !order.is_empty() {
        let active = order
            .active_controls()
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        let mut forward = FocusState::new();
        let mut visited = BTreeSet::new();
        for _ in 0..order.len() {
            let _ = forward.apply(order, FocusCommand::Tab);
            if let Some(id) = &forward.focused {
                prop_assert!(active.contains(id));
                visited.insert(id.clone());
            }
        }
        prop_assert_eq!(&visited, &active);

        let mut backward = FocusState::new();
        let mut visited = BTreeSet::new();
        for _ in 0..order.len() {
            let _ = backward.apply(order, FocusCommand::ShiftTab);
            if let Some(id) = &backward.focused {
                prop_assert!(active.contains(id));
                visited.insert(id.clone());
            }
        }
        prop_assert_eq!(&visited, &active);
    }
    Ok(())
}

fn check_traversal(order: &FocusOrder) -> Result<(), TestCaseError> {
    let active = order.active_controls();
    if active.is_empty() {
        prop_assert!(order.next(None).is_none());
        prop_assert!(order.previous(None).is_none());
        prop_assert!(order.traverse(None, 4).is_none());
        prop_assert_eq!(order.position("anything"), None);
        return Ok(());
    }

    let expected = active.iter().cloned().collect::<BTreeSet<_>>();
    prop_assert_eq!(expected.len(), active.len());

    let mut forward = BTreeSet::new();
    let mut current = None;
    for _ in 0..active.len() {
        let next = order.next(current.as_deref()).expect("non-empty order");
        prop_assert!(active.contains(&next));
        forward.insert(next.clone());
        current = Some(next);
    }
    prop_assert_eq!(&forward, &expected);
    prop_assert_eq!(order.next(current.as_deref()), order.next(None));

    let mut backward = BTreeSet::new();
    let mut current = None;
    for _ in 0..active.len() {
        let previous = order.previous(current.as_deref()).expect("non-empty order");
        prop_assert!(active.contains(&previous));
        backward.insert(previous.clone());
        current = Some(previous);
    }
    prop_assert_eq!(&backward, &expected);
    prop_assert_eq!(order.previous(current.as_deref()), order.previous(None));

    let steps = isize::try_from(active.len()).unwrap_or(isize::MAX);
    for (index, id) in active.iter().enumerate() {
        prop_assert_eq!(order.position(id), Some(index));
        let next = order.next(Some(id)).expect("member has successor");
        let previous_of_next = order
            .previous(Some(&next))
            .expect("successor has predecessor");
        prop_assert_eq!(previous_of_next.as_str(), id.as_str());
        let previous = order.previous(Some(id)).expect("member has predecessor");
        let next_of_previous = order
            .next(Some(&previous))
            .expect("predecessor has successor");
        prop_assert_eq!(next_of_previous.as_str(), id.as_str());
        prop_assert_eq!(order.traverse(Some(id), steps), Some(id.clone()));
        prop_assert_eq!(order.traverse(Some(id), -steps), Some(id.clone()));
    }
    Ok(())
}

fn check_dialog_focus(view: &AccessibleView) -> Result<(), TestCaseError> {
    let Some(dialog) = view.focus_order.dialog.clone() else {
        return Ok(());
    };
    prop_assert!(!dialog.controls.is_empty());
    prop_assert!(view.focus_order.dialog_is_contained());

    let return_to = dialog
        .return_focus
        .clone()
        .or_else(|| view.focus_order.ids().first().cloned());
    let mut focus = FocusState::new();
    focus.focused.clone_from(&return_to);
    focus.open_dialog(&dialog);

    prop_assert!(focus.dialog_open);
    prop_assert_eq!(&focus.dialog_return_focus, &return_to);
    let first_dialog_control = dialog.controls.first().cloned();
    prop_assert_eq!(&focus.focused, &first_dialog_control);

    let mut visited = BTreeSet::new();
    for _ in 0..dialog.controls.len() {
        let _ = focus.apply(&view.focus_order, FocusCommand::Tab);
        if let Some(id) = &focus.focused {
            prop_assert!(dialog.controls.contains(id));
            visited.insert(id.clone());
        }
    }
    prop_assert_eq!(
        visited,
        dialog.controls.iter().cloned().collect::<BTreeSet<_>>()
    );

    let before_update = focus.clone();
    prop_assert_eq!(
        focus.apply(&view.focus_order, FocusCommand::ContentUpdated),
        FocusEffect::None
    );
    prop_assert_eq!(&focus, &before_update);
    prop_assert_eq!(
        focus.apply_content_update(&view.focus_order),
        FocusEffect::None
    );
    prop_assert_eq!(&focus, &before_update);

    prop_assert_eq!(
        focus.apply(&view.focus_order, FocusCommand::Escape),
        FocusEffect::DialogClosed
    );
    prop_assert!(!focus.dialog_open);
    prop_assert_eq!(&focus.focused, &return_to);
    Ok(())
}

fn check_generated_focus_order(ids: &[String]) -> Result<(), TestCaseError> {
    let order = FocusOrder::new(ids.iter().cloned());
    let mut seen = BTreeSet::new();
    let mut has_duplicate = false;
    let mut expected = Vec::new();
    for id in ids {
        let id = id.trim();
        if id.is_empty() {
            continue;
        }
        if !seen.insert(id.to_owned()) {
            has_duplicate = true;
            continue;
        }
        expected.push(id.to_owned());
    }
    prop_assert_eq!(order.ids(), expected.as_slice());
    prop_assert!(order.covers_exactly_once(&expected));
    prop_assert_eq!(order.len(), expected.len());
    prop_assert_eq!(order.is_empty(), expected.is_empty());

    let mut duplicated = expected.clone();
    if let Some(first) = expected.first() {
        duplicated.push(first.clone());
        prop_assert!(!order.covers_exactly_once(&duplicated));
    }

    let strict = FocusOrder::try_new(ids.iter().cloned());
    if has_duplicate {
        prop_assert!(strict.is_err());
    } else {
        prop_assert_eq!(strict.ok(), Some(order.clone()));
    }
    Ok(())
}

fn check_statuses(specs: &[StatusSpec], state: &AccessibleViewState) -> Result<(), TestCaseError> {
    for completion in [
        CompletionStatus::NotStarted,
        CompletionStatus::InProgress,
        CompletionStatus::Reopened,
        CompletionStatus::Completed,
        CompletionStatus::CompletedWithGaps,
        CompletionStatus::Complete,
        CompletionStatus::CompleteWithGaps,
        CompletionStatus::NotCovered,
        CompletionStatus::Blocked,
    ] {
        let status = StatusText::from_completion(completion);
        check_status(&status)?;
        prop_assert_eq!(status.as_str(), completion.as_str());
        prop_assert!(!status.symbol().trim().is_empty());
    }
    for tail in [
        TailStatus::Waiting,
        TailStatus::Live,
        TailStatus::Paused,
        TailStatus::Stale,
        TailStatus::Malformed,
        TailStatus::Truncated,
        TailStatus::Closed,
    ] {
        let status = StatusText::from_tail_status(tail);
        check_status(&status)?;
        prop_assert_eq!(status.as_str(), tail.as_str());
        prop_assert!(!status.symbol().trim().is_empty());
    }
    for save in [SaveStatus::Saved, SaveStatus::Unsaved] {
        let status = StatusText::from_save_status(save);
        check_status(&status)?;
        prop_assert_eq!(status.as_str(), save.as_str());
        prop_assert!(!status.symbol().trim().is_empty());
    }
    for required in [false, true] {
        let status = StatusText::required(required);
        check_status(&status)?;
        prop_assert_eq!(
            status.as_str(),
            if required { "required" } else { "optional" }
        );
        prop_assert!(!status.symbol().trim().is_empty());
    }
    let no_validation = StatusText::validation_errors(&[]);
    check_status(&no_validation)?;
    prop_assert_eq!(no_validation.as_str(), "no validation errors");
    let validation = StatusText::validation_errors(&["bad value".to_owned()]);
    check_status(&validation)?;
    prop_assert!(validation.as_str().contains("bad value"));
    let no_outcome = StatusText::cross_check_outcome(None);
    check_status(&no_outcome)?;
    prop_assert_eq!(no_outcome.as_str(), "no outcome selected");

    for spec in specs {
        let status = spec.build();
        check_status(&status)?;
        if let Some(expected) = spec.expected_text() {
            prop_assert_eq!(status.as_str(), expected.as_str());
        }
        match spec {
            StatusSpec::Validation(errors) if !errors.is_empty() => {
                prop_assert!(status.as_str().starts_with("validation error:"));
                for error in errors {
                    prop_assert!(status.as_str().contains(error));
                }
            }
            StatusSpec::Raw { text, symbol } => {
                prop_assert_eq!(
                    status.text_or_symbol(),
                    if text.trim().is_empty() {
                        symbol.as_str()
                    } else {
                        text.as_str()
                    }
                );
            }
            _ => {}
        }
    }

    let view_statuses = accessible_statuses(state);
    prop_assert!(!view_statuses.is_empty());
    for status in &view_statuses {
        check_status(status)?;
    }
    Ok(())
}

fn check_status(status: &StatusText) -> Result<(), TestCaseError> {
    prop_assert!(
        status.is_color_independent(),
        "status `{}` has neither text nor symbol",
        status.display_text()
    );
    prop_assert!(!status.display_text().trim().is_empty());
    Ok(())
}

fn check_scale_and_required_elements(
    scale: f32,
    viewport: [f32; 2],
    view: &AccessibleView,
) -> Result<(), TestCaseError> {
    prop_assert!(SCALE_FACTORS.contains(&scale));
    prop_assert!(scale >= MIN_SUPPORTED_SCALE);
    prop_assert!(scale <= MAX_SUPPORTED_SCALE);
    prop_assert!(scale_is_supported(scale));
    prop_assert!(!scale_is_supported(MAX_SUPPORTED_SCALE + 0.01));
    prop_assert!(!scale_is_supported(MIN_SUPPORTED_SCALE - 0.01));
    prop_assert!(!scale_is_supported(f32::NAN));
    prop_assert!(FOCUS_STROKE_WIDTH > 0.0);
    prop_assert!(FOCUS_CONTRAST_RATIO >= 4.5);

    let logical = [viewport[0] / scale, viewport[1] / scale];
    prop_assert!(logical[0] > 0.0 && logical[1] > 0.0);
    prop_assert!(required_actions_reachable(scale, logical, true));
    prop_assert!(!required_actions_reachable(scale, logical, false));
    prop_assert!(!required_actions_reachable(scale, [0.0, logical[1]], true));
    prop_assert!(!required_actions_reachable(scale, [logical[0], 0.0], true));

    let round_trip = [logical[0] * scale, logical[1] * scale];
    prop_assert!((round_trip[0] - viewport[0]).abs() <= 0.01);
    prop_assert!((round_trip[1] - viewport[1]).abs() <= 0.01);

    let elements = required_elements();
    prop_assert_eq!(elements.len(), REQUIRED_ELEMENT_IDS.len());
    let ids = elements
        .iter()
        .map(|element| element.id.as_str())
        .collect::<BTreeSet<_>>();
    prop_assert_eq!(
        ids,
        REQUIRED_ELEMENT_IDS.into_iter().collect::<BTreeSet<_>>()
    );
    for element in &elements {
        prop_assert!(!element.id.trim().is_empty());
        prop_assert!(!element.text.trim().is_empty());
        prop_assert!(element.visible_without_hover);
    }
    prop_assert_eq!(&view.required_elements, &elements);
    Ok(())
}

fn check_content_updates(
    scenario: &Scenario,
    original: &AccessibleView,
) -> Result<(), TestCaseError> {
    let mut state = scenario.view.state();
    let mut interaction = InteractionState {
        focus: FocusState::new(),
        reading: scenario.reading.clone(),
    };
    interaction.focus.focused = original.focus_order.active_controls().first().cloned();
    if let Some(dialog) = &original.focus_order.dialog {
        interaction.focus.open_dialog(dialog);
    }
    let original_focus = interaction.focus.clone();
    let original_reading = interaction.reading.clone();
    let original_ids = original.focus_order.all().to_vec();

    state.has_pending_observations = true;
    state.session_count = state.session_count.saturating_add(scenario.new_records);
    let updated = AccessibleView::new(&state);

    for tail in &scenario.tail_statuses {
        let (effect, status) = interaction.apply_content_update(&updated.focus_order, *tail);
        prop_assert_eq!(effect, FocusEffect::None);
        check_status(&status)?;
        prop_assert_eq!(status.as_str(), tail.as_str());
        prop_assert_eq!(&interaction.focus, &original_focus);
        assert_reading_preserved(&interaction.reading, &original_reading)?;

        let effect = interaction
            .focus
            .apply(&updated.focus_order, FocusCommand::ContentUpdated);
        prop_assert_eq!(effect, FocusEffect::None);
        prop_assert_eq!(&interaction.focus, &original_focus);
        assert_reading_preserved(&interaction.reading, &original_reading)?;
    }

    for id in &original_ids {
        prop_assert!(
            updated.focus_order.all().contains(id),
            "content update removed existing control {id}"
        );
    }
    if state.has_run {
        let indicator = updated
            .control("show-latest-observations")
            .expect("pending observations indicator");
        prop_assert_eq!(indicator.name(), "Show latest observations");
        prop_assert!(indicator.has_accessible_name());
        prop_assert!(indicator.is_focusable());
    }
    Ok(())
}

fn assert_reading_preserved(
    actual: &ReadingState,
    expected: &ReadingState,
) -> Result<(), TestCaseError> {
    prop_assert_eq!(actual.scroll_y.to_bits(), expected.scroll_y.to_bits());
    prop_assert_eq!(&actual.edit_text, &expected.edit_text);
    prop_assert_eq!(actual.edit_cursor, expected.edit_cursor);
    prop_assert_eq!(actual.selection, expected.selection);
    Ok(())
}

fn check_placement(case: &PlacementCase) -> Result<(), TestCaseError> {
    let decision = visible_placement(case.saved.as_ref(), &case.monitors);
    prop_assert_eq!(
        decision.rect(),
        visible_rect(case.saved.as_ref(), &case.monitors)
    );
    prop_assert_eq!(decision.is_centered(), !decision.restored);
    prop_assert_eq!(decision.is_restored(), decision.restored);
    prop_assert_eq!(decision.used_saved_placement(), decision.restored);

    let expected_restorable = match &case.saved {
        None => false,
        Some(saved) => {
            let recorded = rect_within(saved.work_area, saved.rect);
            let available = case
                .monitors
                .iter()
                .find(|monitor| monitor.device_name == saved.monitor)
                .is_some_and(|monitor| {
                    monitor.is_usable() && rect_within(monitor.work_area, saved.rect)
                });
            recorded && available
        }
    };
    prop_assert_eq!(decision.restored, expected_restorable);

    match case.mode {
        PlacementMode::Restorable => {
            let saved = case.saved.as_ref().expect("restorable case has placement");
            prop_assert!(decision.restored);
            prop_assert_eq!(decision.reason, PlacementReason::Restored);
            prop_assert_eq!(decision.reason(), PlacementReason::Restored);
            prop_assert_eq!(decision.rect, saved.rect);
            prop_assert_eq!(decision.rect(), saved.rect);
            prop_assert_eq!(decision.monitor_name(), saved.monitor.as_str());
            let monitor = case
                .monitors
                .iter()
                .find(|monitor| monitor.device_name == saved.monitor)
                .expect("saved monitor exists");
            prop_assert!(monitor.contains_rect(saved.rect));
        }
        PlacementMode::NoSaved => {
            prop_assert!(!decision.restored);
            let expected = if primary_monitor(&case.monitors).is_some() {
                PlacementReason::NoSavedPlacement
            } else {
                PlacementReason::NoUsableMonitor
            };
            prop_assert_eq!(decision.reason, expected);
        }
        PlacementMode::OutsideWorkArea => {
            prop_assert!(!decision.restored);
            prop_assert_eq!(decision.reason, PlacementReason::OutsideWorkArea);
        }
        PlacementMode::UnknownMonitor => {
            prop_assert!(!decision.restored);
            prop_assert_eq!(decision.reason, PlacementReason::UnknownMonitor);
        }
        PlacementMode::InvalidSavedRect => {
            prop_assert!(!decision.restored);
            prop_assert_eq!(decision.reason, PlacementReason::InvalidSavedRectangle);
        }
        PlacementMode::NoUsableMonitor => {
            prop_assert!(!decision.restored);
            prop_assert_eq!(decision.reason, PlacementReason::NoUsableMonitor);
            prop_assert_eq!(decision.monitor.as_str(), "");
            prop_assert_eq!(decision.work_area, [0, 0, 0, 0]);
            let expected_size = case
                .saved
                .as_ref()
                .filter(|saved| saved.rect[2] > 0 && saved.rect[3] > 0)
                .map_or([DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT], |saved| {
                    [saved.rect[2], saved.rect[3]]
                });
            prop_assert_eq!(decision.rect, [0, 0, expected_size[0], expected_size[1]]);
        }
    }

    if !decision.restored {
        assert_centered_on_primary(&decision, &case.monitors)?;
    }
    Ok(())
}

fn assert_centered_on_primary(
    decision: &PlacementDecision,
    monitors: &[MonitorWorkArea],
) -> Result<(), TestCaseError> {
    let Some(primary) = primary_monitor(monitors) else {
        prop_assert_eq!(decision.monitor.as_str(), "");
        prop_assert_eq!(decision.work_area, [0, 0, 0, 0]);
        prop_assert_eq!(decision.reason, PlacementReason::NoUsableMonitor);
        return Ok(());
    };
    prop_assert_eq!(decision.monitor.as_str(), primary.device_name.as_str());
    prop_assert_eq!(decision.work_area, primary.work_area);
    prop_assert!(primary.contains_rect(decision.rect));
    let [x, y, width, height] = decision.rect;
    prop_assert!(width > 0 && width <= primary.work_area[2]);
    prop_assert!(height > 0 && height <= primary.work_area[3]);
    prop_assert_eq!(
        i64::from(x),
        i64::from(primary.work_area[0]) + (i64::from(primary.work_area[2]) - i64::from(width)) / 2
    );
    prop_assert_eq!(
        i64::from(y),
        i64::from(primary.work_area[1]) + (i64::from(primary.work_area[3]) - i64::from(height)) / 2
    );
    Ok(())
}

fn primary_monitor(monitors: &[MonitorWorkArea]) -> Option<&MonitorWorkArea> {
    monitors
        .iter()
        .find(|monitor| monitor.primary && monitor.is_usable())
        .or_else(|| monitors.iter().find(|monitor| monitor.is_usable()))
}

fn rect_within(work_area: [i32; 4], rect: [i32; 4]) -> bool {
    work_area[2] > 0
        && work_area[3] > 0
        && rect[2] > 0
        && rect[3] > 0
        && i64::from(rect[0]) >= i64::from(work_area[0])
        && i64::from(rect[1]) >= i64::from(work_area[1])
        && i64::from(rect[0]) + i64::from(rect[2])
            <= i64::from(work_area[0]) + i64::from(work_area[2])
        && i64::from(rect[1]) + i64::from(rect[3])
            <= i64::from(work_area[1]) + i64::from(work_area[3])
}
