//! Live `Session_Log` and integrity views.
//!
//! The view is a thin projection of the real [`TailPoller`] state: it never
//! parses or re-reads the log itself. Pause only freezes the displayed record
//! position/count; the poller keeps reading and preserving evidence. New
//! records never request focus or reset a scroll/editor position. The
//! `new observations available` indicator appears only when the user is
//! scrolled away or the displayed position is paused.
//!
//! The separate `probe-check` command is display/copy only. The Companion does
//! not execute it and does not claim a result.

use std::collections::BTreeSet;
use std::path::{Component, Path};
use std::sync::Arc;

use eframe::egui::{self, Key, Modifiers, Sense, TextWrapMode, Vec2, WidgetInfo};
use iss_logic::companion_checklist::ChecklistDefinition;
use iss_logic::companion_selector::{latest_marker, latest_snapshot, record_matches};
use iss_logic::companion_tail::{
    AffectedLineRange, AnomalyKind, ByteRange, CloseInfo, IntegrityCounters, RecordEntry,
    TailAnomaly, TailError, TailErrorKind, TailState, TailStatus, TailStatusReport, TruncationInfo,
    TruncationReason,
};
use iss_logic::companion_view::StatusText;
use iss_logic::session_log::{Record, RecordBody};
use iss_logic::workbench_pipeline::{AttemptOutcome, PipelineStep};
use iss_logic::workbench_state::{
    LogPlacement, LogViewerSettings, MAX_LOG_VIEWER_SIZE_PERCENT, MIN_LOG_VIEWER_SIZE_PERCENT,
};

use crate::app::CompanionApp;
use crate::pipeline::PipelineController;
use crate::ui::accessibility;
use crate::ui::model::{LatestMarkerView, LatestSnapshotView};
use crate::ui::theme;

/// Exact note shown beside the separate `probe-check` command.
pub const PROBE_CHECK_NOTICE: &str =
    "Run this command yourself; the Companion does not run probe-check and claims no result.";

/// Exact phrase used by the non-disruptive new-record indicator.
pub const NEW_OBSERVATIONS_AVAILABLE: &str = "new observations available";

/// Minimum share of the `Log_Viewer` height allocated to the record list.
pub const RECORD_LIST_MIN_HEIGHT_SHARE: f32 = 0.70;
/// Share reserved for the controls and collapsible details above the list.
pub const LOG_AUXILIARY_HEIGHT_SHARE: f32 = 0.30;
/// Keyboard step for the accessible dock splitter, in percent of the dock.
pub const LOG_SPLITTER_KEYBOARD_STEP_PERCENT: u16 = 5;

const LOG_SIZE_PREVIEW_ID: &str = "iss-log-viewer-size-preview";
const LOG_SPLITTER_DRAG_ID: &str = "iss-log-viewer-splitter-drag";
const ATTEMPT_OUTPUT_CACHE_ID: &str = "iss-log-viewer-attempt-output";

/// Layout and virtualization measurements from the latest rendered frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LogViewLayout {
    /// Total `Log_Viewer` content height in logical points.
    pub viewer_height: f32,
    /// Height allocated to the record list in logical points.
    pub record_list_height: f32,
    /// Total rows after pause/filtering, before viewport virtualization.
    pub total_rows: usize,
    /// Rows actually laid out by the virtualized viewport.
    pub rendered_rows: usize,
    /// First row index laid out in this frame.
    pub first_rendered_row: usize,
    /// Exclusive end row index laid out in this frame.
    pub end_rendered_row: usize,
}

impl LogViewLayout {
    /// Share of the `Log_Viewer` height assigned to the record list.
    #[must_use]
    pub fn record_height_share(&self) -> f32 {
        if self.viewer_height <= 0.0 {
            return 0.0;
        }
        self.record_list_height / self.viewer_height
    }

    /// Row range laid out in this frame.
    #[must_use]
    pub fn rendered_range(&self) -> Option<std::ops::Range<usize>> {
        (self.rendered_rows > 0).then_some(self.first_rendered_row..self.end_rendered_row)
    }
}

/// Display/pause state for the live log. It never owns or mutates tail state.
#[derive(Debug, Clone, PartialEq)]
pub struct LogViewState {
    paused: bool,
    following: bool,
    /// Record count captured when pause began.
    anchor_count: usize,
    /// New records observed while paused or scrolled away.
    pending_new: u64,
    /// Last real egui vertical offset, in logical points. The UI writes this
    /// after each frame so headless checks can prove reading-position
    /// stability instead of inferring it from row bounds.
    scroll_y: f32,
    /// Latest layout/virtualization measurements.
    layout: LogViewLayout,
}

impl Default for LogViewState {
    fn default() -> Self {
        Self::new()
    }
}

impl LogViewState {
    /// Starts attached, unpaused, and following the latest records.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            paused: false,
            following: true,
            anchor_count: 0,
            pending_new: 0,
            scroll_y: 0.0,
            layout: LogViewLayout {
                viewer_height: 0.0,
                record_list_height: 0.0,
                total_rows: 0,
                rendered_rows: 0,
                first_rendered_row: 0,
                end_rendered_row: 0,
            },
        }
    }

    #[must_use]
    pub const fn is_paused(&self) -> bool {
        self.paused
    }

    #[must_use]
    pub const fn is_following(&self) -> bool {
        self.following
    }

    #[must_use]
    pub const fn pending_new(&self) -> u64 {
        self.pending_new
    }

    /// Actual vertical offset of the log's egui `ScrollArea`.
    #[must_use]
    pub const fn scroll_y(&self) -> f32 {
        self.scroll_y
    }

    /// Records the real egui scroll offset after a rendered frame.
    pub fn set_scroll_y(&mut self, scroll_y: f32) {
        self.scroll_y = if scroll_y.is_finite() {
            scroll_y.max(0.0)
        } else {
            0.0
        };
    }

    /// Latest layout and virtualization measurements.
    #[must_use]
    pub const fn layout(&self) -> LogViewLayout {
        self.layout
    }

    /// Records the fixed layout and actual virtualized row range.
    pub fn set_layout(&mut self, layout: LogViewLayout) {
        self.layout = layout;
    }

    /// Actual record-list share of the `Log_Viewer` height.
    #[must_use]
    pub fn record_height_share(&self) -> f32 {
        self.layout.record_height_share()
    }

    /// Number of rows egui laid out in the latest virtualized frame.
    #[must_use]
    pub const fn rendered_row_count(&self) -> usize {
        self.layout.rendered_rows
    }

    /// Total rows in the filtered/paused view before virtualization.
    #[must_use]
    pub const fn total_row_count(&self) -> usize {
        self.layout.total_rows
    }

    /// Pauses or resumes the displayed position/count. The caller keeps the
    /// underlying read running and supplies the current parsed-record count.
    pub fn set_paused(&mut self, paused: bool, current_count: usize) {
        if paused {
            if !self.paused {
                self.anchor_count = current_count;
            }
        } else {
            self.anchor_count = current_count;
            self.pending_new = 0;
        }
        self.paused = paused;
    }

    /// Records real tail growth. Following live records is the normal path;
    /// paused or scrolled-away views retain a pending count instead of moving.
    pub fn observe_new_records(&mut self, new_records: usize) {
        if new_records == 0 {
            return;
        }
        if self.paused || !self.following {
            self.pending_new = self
                .pending_new
                .saturating_add(u64::try_from(new_records).unwrap_or(u64::MAX));
        }
    }

    /// Number of records to render. Pause holds the captured count; scrolling
    /// away keeps rendering all records so the user's scroll offset stays valid.
    #[must_use]
    pub fn visible_count(&self, total: usize) -> usize {
        if self.paused {
            self.anchor_count.min(total)
        } else {
            total
        }
    }

    /// Updates the follow state from the scroll position. While paused, being
    /// at the bottom does not clear the pending count: new records are still
    /// deliberately held out of the displayed position.
    pub fn set_following(&mut self, at_bottom: bool) {
        self.following = at_bottom;
        if at_bottom && !self.paused {
            self.pending_new = 0;
        }
    }

    /// True when the non-disruptive `new observations available` indicator
    /// should be visible.
    #[must_use]
    pub const fn new_observations_available(&self) -> bool {
        self.pending_new > 0 && (self.paused || !self.following)
    }

    /// Explicit user action for the indicator: resume and follow the latest
    /// parsed records. It never discards evidence; it only moves the display.
    pub fn show_latest(&mut self, current_count: usize) {
        self.paused = false;
        self.following = true;
        self.anchor_count = current_count;
        self.pending_new = 0;
    }
}

/// Filters applied to the visible `Session_Log` or Attempt-output rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogFilter {
    /// Exact record kind (`observation`, `marker`, `stdout`, ...).
    pub kind: Option<String>,
    /// Exact Probe name.
    pub probe: Option<String>,
    /// Marker interval number opened by that Marker.
    pub marker_interval: Option<u64>,
    /// Only records matched by the `Current_Step`'s declared observations.
    pub current_step_only: bool,
    /// Case-insensitive text over the summary and complete raw JSON.
    pub search: String,
}

impl LogFilter {
    /// True when any filter narrows the record set.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.kind.is_some()
            || self.probe.is_some()
            || self.marker_interval.is_some()
            || self.current_step_only
            || !self.search.trim().is_empty()
    }

    /// True when `entry` satisfies every active filter.
    #[must_use]
    pub fn matches(&self, entry: &LogEntryView) -> bool {
        if self.kind.as_deref().is_some_and(|kind| kind != entry.kind) {
            return false;
        }
        if self
            .probe
            .as_deref()
            .is_some_and(|probe| probe != entry.probe)
        {
            return false;
        }
        if self
            .marker_interval
            .is_some_and(|number| entry.marker_interval != Some(number))
        {
            return false;
        }
        if self.current_step_only && !entry.current_step_observation {
            return false;
        }
        let search = self.search.trim();
        if search.is_empty() {
            return true;
        }
        let needle = search.to_lowercase();
        entry.summary.to_lowercase().contains(&needle)
            || entry.raw_json.to_lowercase().contains(&needle)
    }
}

/// Which record stream the `Log_Viewer` is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogSource {
    /// The attached `Session_Log`.
    #[default]
    Session,
    /// Stored output of one Pipeline Attempt.
    Attempt,
}

/// UI-local `Log_Viewer` source, filters, and selected row. These are not
/// evidence and are deliberately kept out of the `Run_Record`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogBrowserState {
    pub filter: LogFilter,
    pub source: LogSource,
    pub attempt_step: PipelineStep,
    /// Index into the underlying `Session_Log`/Attempt-output entry vector.
    pub selected_entry: Option<usize>,
}

impl Default for LogBrowserState {
    fn default() -> Self {
        Self {
            filter: LogFilter::default(),
            source: LogSource::Session,
            attempt_step: PipelineStep::Check,
            selected_entry: None,
        }
    }
}

/// One located integrity detail line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrityDetail {
    pub line: Option<usize>,
    pub byte_range: Option<ByteRange>,
    pub text: String,
}

impl IntegrityDetail {
    /// Human-readable line/byte location, using whichever is available.
    #[must_use]
    pub fn location(&self) -> String {
        match (self.line, self.byte_range) {
            (Some(line), Some(range)) => {
                format!("line {line}, bytes {}..{}", range.start, range.end)
            }
            (Some(line), None) => format!("line {line}"),
            (None, Some(range)) => format!("bytes {}..{}", range.start, range.end),
            (None, None) => "location unavailable".to_owned(),
        }
    }
}

/// One of the seven integrity categories required by the live view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrityCategoryView {
    pub id: &'static str,
    pub title: &'static str,
    pub count: u64,
    pub details: Vec<IntegrityDetail>,
    pub note: Option<&'static str>,
}

/// The close state, kept separate from any `probe-check` result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseStateView {
    pub closed: bool,
    pub text: String,
    pub ended_at: Option<String>,
    pub observation_count: Option<u64>,
    pub observed_observations: Option<u64>,
    pub line: Option<usize>,
    pub seq: Option<u64>,
    pub note: &'static str,
}

impl CloseStateView {
    fn from_tail(tail: &TailState) -> Self {
        if let Some(close) = tail.close() {
            Self::from_close(close)
        } else if let Some(truncation) = tail.truncation() {
            Self {
                closed: false,
                text: format!(
                    "open or incomplete: continuous tailing stopped ({})",
                    truncation.reason.as_str()
                ),
                ended_at: None,
                observation_count: None,
                observed_observations: None,
                line: None,
                seq: None,
                note: CLOSE_NOTE,
            }
        } else {
            Self {
                closed: false,
                text: "open or incomplete (no valid closing record)".to_owned(),
                ended_at: None,
                observation_count: None,
                observed_observations: None,
                line: None,
                seq: None,
                note: CLOSE_NOTE,
            }
        }
    }

    fn from_close(close: &CloseInfo) -> Self {
        Self {
            closed: true,
            text: format!(
                "closed: ended {}; {} observation(s) declared; {} observation record(s) parsed (line {}, seq {})",
                close.ended_at,
                close.observation_count,
                close.observed_observations,
                close.line,
                close.seq
            ),
            ended_at: Some(close.ended_at.clone()),
            observation_count: Some(close.observation_count),
            observed_observations: Some(close.observed_observations),
            line: Some(close.line),
            seq: Some(close.seq),
            note: CLOSE_NOTE,
        }
    }
}

const CLOSE_NOTE: &str =
    "This close state is the Companion's observation, not a probe-check result.";

/// Truncation/replacement details with affected ranges where available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TruncationView {
    pub reason: TruncationReason,
    pub message: String,
    pub previous_offset: u64,
    pub new_length: Option<u64>,
    pub byte_range: Option<ByteRange>,
    pub line_ranges: Vec<AffectedLineRange>,
    pub generation: u64,
}

impl TruncationView {
    fn from_info(info: &TruncationInfo) -> Self {
        Self {
            reason: info.reason,
            message: info.message.clone(),
            previous_offset: info.previous_offset,
            new_length: info.new_length,
            byte_range: info.byte_range,
            line_ranges: info.line_ranges.clone(),
            generation: info.generation,
        }
    }
}

/// One record line in the live log view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntryView {
    pub line: usize,
    pub byte_start: u64,
    pub byte_end: u64,
    pub seq: u64,
    pub t: String,
    pub probe: String,
    pub kind: &'static str,
    pub after_close: bool,
    pub generation: u64,
    pub summary: String,
    /// Complete compact JSON for the record.
    pub raw_json: String,
    /// Marker interval open at this record, when a Marker has been observed.
    pub marker_interval: Option<u64>,
    /// True when a selector declared by the `Current_Step` matches this record.
    pub current_step_observation: bool,
}

impl LogEntryView {
    fn from_entry(
        entry: &RecordEntry,
        marker_interval: Option<u64>,
        current_step_observation: bool,
    ) -> Self {
        Self {
            line: entry.line,
            byte_start: entry.byte_start,
            byte_end: entry.byte_end,
            seq: entry.record.seq,
            t: entry.record.t.clone(),
            probe: entry.record.probe.clone(),
            kind: entry.kind_name(),
            after_close: entry.after_close,
            generation: entry.generation,
            summary: record_summary(&entry.record),
            raw_json: serde_json::to_string(&entry.record).unwrap_or_else(|_| "{}".to_owned()),
            marker_interval,
            current_step_observation,
        }
    }

    /// One monospace row with sequence, UTC time, kind, Probe, and summary.
    #[must_use]
    pub fn display_line(&self) -> String {
        let marker = if self.after_close {
            " [after close]"
        } else {
            ""
        };
        let summary = if self.summary.is_empty() {
            String::new()
        } else {
            format!(" | {}", self.summary)
        };
        format!(
            "line {} bytes {}..{} | seq {} | UTC {} | {} | Probe `{}` | generation {}{}{}",
            self.line,
            self.byte_start,
            self.byte_end,
            self.seq,
            self.t,
            self.kind,
            self.probe,
            self.generation,
            marker,
            summary
        )
    }
}

/// Complete live log/integrity projection.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveLogView {
    pub status: TailStatus,
    pub status_text: String,
    pub last_update: String,
    pub paused: bool,
    pub following: bool,
    pub total_records: usize,
    pub displayed_records: usize,
    pub pending_new: u64,
    pub new_observations_available: bool,
    pub latest_marker: LatestMarkerView,
    pub snapshots: Vec<LatestSnapshotView>,
    pub categories: Vec<IntegrityCategoryView>,
    pub close: CloseStateView,
    pub truncation: Option<TruncationView>,
    pub entries: Vec<LogEntryView>,
    pub probe_check_command: Option<String>,
    pub probe_check_note: &'static str,
}

impl LiveLogView {
    /// Builds the view from real tail state, the injected status report, and
    /// the app's display/pause state. `definition` supplies configured
    /// non-marker snapshot selectors; no Probe-specific branch is used.
    #[must_use]
    pub fn new(
        tail: &TailState,
        status: &TailStatusReport,
        display: &LogViewState,
        definition: Option<&ChecklistDefinition>,
        probe: Option<&str>,
        probe_check_command: Option<String>,
    ) -> Self {
        Self::new_with_context(
            tail,
            status,
            display,
            definition,
            probe,
            probe_check_command,
            None,
        )
    }

    /// Builds the view with the `Current_Step` context used by the
    /// `Current_Step observations` filter.
    #[must_use]
    pub fn new_with_context(
        tail: &TailState,
        status: &TailStatusReport,
        display: &LogViewState,
        definition: Option<&ChecklistDefinition>,
        probe: Option<&str>,
        probe_check_command: Option<String>,
        current_step: Option<&str>,
    ) -> Self {
        let entries = tail.record_entries();
        let total_records = entries.len();
        let displayed_records = display.visible_count(total_records);
        let snapshots = definition.map_or_else(Vec::new, |definition| {
            snapshot_views(definition, tail.records())
        });
        let current_step_selectors = current_step
            .and_then(|step_id| {
                let definition = definition?;
                let step = definition.steps.iter().find(|step| step.id == step_id)?;
                let mut selectors = Vec::new();
                if step.required_markers > 0 {
                    selectors.extend(
                        definition
                            .selectors
                            .values()
                            .filter(|selector| selector.kind == "marker"),
                    );
                }
                for observation in &step.observations {
                    if let Some(selector) = definition.selectors.get(&observation.selector) {
                        selectors.push(selector);
                    }
                }
                Some(selectors)
            })
            .unwrap_or_default();
        let mut open_marker = None;
        let visible_entries = entries
            .iter()
            .take(displayed_records)
            .map(|entry| {
                if let RecordBody::Marker { data } = &entry.record.body {
                    open_marker = Some(data.number);
                }
                let current_step_observation = current_step_selectors
                    .iter()
                    .any(|selector| record_matches(&entry.record, selector));
                LogEntryView::from_entry(entry, open_marker, current_step_observation)
            })
            .collect();
        Self {
            status: status.status,
            status_text: status.text.clone(),
            last_update: status
                .last_update
                .clone()
                .unwrap_or_else(|| "none".to_owned()),
            paused: display.is_paused(),
            following: display.is_following(),
            total_records,
            displayed_records,
            pending_new: display.pending_new(),
            new_observations_available: display.new_observations_available(),
            latest_marker: LatestMarkerView::from_marker(
                latest_marker(tail.records(), probe).as_ref(),
            ),
            snapshots,
            categories: integrity_categories(tail),
            close: CloseStateView::from_tail(tail),
            truncation: tail.truncation().map(TruncationView::from_info),
            entries: visible_entries,
            probe_check_command,
            probe_check_note: PROBE_CHECK_NOTICE,
        }
    }

    /// Indexes of entries visible under `filter`, in log order.
    #[must_use]
    pub fn filtered_indices(&self, filter: &LogFilter) -> Vec<usize> {
        filter_indices(&self.entries, filter)
    }

    /// Distinct record kinds present in the displayed records.
    #[must_use]
    pub fn kind_options(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|entry| entry.kind.to_owned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Distinct Probe names present in the displayed records.
    #[must_use]
    pub fn probe_options(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|entry| entry.probe.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Distinct open Marker interval numbers in the displayed records.
    #[must_use]
    pub fn marker_intervals(&self) -> Vec<u64> {
        self.entries
            .iter()
            .filter_map(|entry| entry.marker_interval)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// One-line integrity summary shown above the expandable detail list.
    #[must_use]
    pub fn integrity_summary(&self) -> String {
        let counts = self
            .categories
            .iter()
            .map(|category| (category.id, category.count))
            .collect::<Vec<_>>();
        let count = |id: &str| {
            counts
                .iter()
                .find_map(|(candidate, count)| (*candidate == id).then_some(*count))
                .unwrap_or(0)
        };
        format!(
            "Integrity: {} errors, {} anomalies, {} layout-unverified, {} skipped hooks, {} dropped, {} malformed, {} out-of-order (Companion assessment; not probe-check)",
            count("errors"),
            count("anomalies"),
            count("layout-unverified"),
            count("skipped-hooks"),
            count("dropped"),
            count("malformed"),
            count("out-of-order")
        )
    }

    /// Category lookup used by renderers and tests.
    #[must_use]
    pub fn category(&self, id: &str) -> Option<&IntegrityCategoryView> {
        self.categories.iter().find(|category| category.id == id)
    }
}

fn filter_indices(entries: &[LogEntryView], filter: &LogFilter) -> Vec<usize> {
    entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| filter.matches(entry).then_some(index))
        .collect()
}

fn snapshot_views(definition: &ChecklistDefinition, records: &[Record]) -> Vec<LatestSnapshotView> {
    definition
        .selectors
        .iter()
        .filter(|(_, selector)| selector.kind != "marker")
        .map(|(selector_id, selector)| {
            let group = latest_snapshot(records, selector);
            LatestSnapshotView::from_group(selector_id, &selector.label, group.as_ref())
        })
        .collect()
}

fn integrity_categories(tail: &TailState) -> Vec<IntegrityCategoryView> {
    let counters = tail.counters();
    vec![
        error_category(tail, counters),
        anomaly_category(tail, counters),
        layout_unverified_category(tail, counters),
        skipped_hook_category(tail, counters),
        dropped_category(tail, counters),
        malformed_category(tail, counters),
        out_of_order_category(tail, counters),
    ]
}

fn entry_location(entry: &RecordEntry) -> (Option<usize>, Option<ByteRange>) {
    (
        Some(entry.line),
        Some(ByteRange::new(entry.byte_start, entry.byte_end)),
    )
}

fn error_category(tail: &TailState, counters: &IntegrityCounters) -> IntegrityCategoryView {
    let mut details = tail
        .error_records()
        .into_iter()
        .map(|entry| {
            let (line, byte_range) = entry_location(entry);
            IntegrityDetail {
                line,
                byte_range,
                text: format!(
                    "seq {} Probe `{}`: {}",
                    entry.record.seq,
                    entry.record.probe,
                    record_summary(&entry.record)
                ),
            }
        })
        .collect::<Vec<_>>();
    // Header/identity/close integrity errors are not counted as probe error
    // records, but must remain visible instead of disappearing from the view.
    for error in tail.errors() {
        if error.is_malformed() || error.kind == TailErrorKind::OutOfOrderSequence {
            continue;
        }
        details.push(detail_from_error(error));
    }
    IntegrityCategoryView {
        id: "errors",
        title: "errors",
        count: counters.errors,
        details,
        note: Some(
            "Probe-produced `error` records; other non-malformed integrity errors are listed too.",
        ),
    }
}

fn anomaly_category(tail: &TailState, counters: &IntegrityCounters) -> IntegrityCategoryView {
    let mut details = tail
        .anomaly_records()
        .into_iter()
        .map(|entry| {
            let (line, byte_range) = entry_location(entry);
            IntegrityDetail {
                line,
                byte_range,
                text: format!(
                    "seq {} Probe `{}`: {}",
                    entry.record.seq,
                    entry.record.probe,
                    record_summary(&entry.record)
                ),
            }
        })
        .collect::<Vec<_>>();
    details.extend(tail.anomalies().iter().map(detail_from_anomaly));
    IntegrityCategoryView {
        id: "anomalies",
        title: "anomalies",
        count: counters.anomalies,
        details,
        note: Some("Probe-produced `anomaly` records plus generated tail anomalies."),
    }
}

fn layout_unverified_category(
    tail: &TailState,
    counters: &IntegrityCounters,
) -> IntegrityCategoryView {
    let details = tail
        .layout_unverified_records()
        .into_iter()
        .map(|entry| {
            let (line, byte_range) = entry_location(entry);
            IntegrityDetail {
                line,
                byte_range,
                text: format!(
                    "seq {} Probe `{}`: {}",
                    entry.record.seq,
                    entry.record.probe,
                    record_summary(&entry.record)
                ),
            }
        })
        .collect();
    IntegrityCategoryView {
        id: "layout-unverified",
        title: "layout-unverified records",
        count: counters.layout_unverified,
        details,
        note: Some("Evidence limitation: a layout-unverified record is not a verified layout."),
    }
}

fn skipped_hook_category(tail: &TailState, counters: &IntegrityCounters) -> IntegrityCategoryView {
    let details = tail
        .skipped_hooks()
        .into_iter()
        .map(|entry| {
            let (line, byte_range) = entry_location(entry);
            IntegrityDetail {
                line,
                byte_range,
                text: format!(
                    "seq {} Probe `{}`: {}",
                    entry.record.seq,
                    entry.record.probe,
                    record_summary(&entry.record)
                ),
            }
        })
        .collect();
    IntegrityCategoryView {
        id: "skipped-hooks",
        title: "skipped hooks",
        count: counters.skipped_hooks,
        details,
        note: Some("Skipped hooks are not observations."),
    }
}

fn dropped_category(tail: &TailState, counters: &IntegrityCounters) -> IntegrityCategoryView {
    let details = tail
        .dropped_records()
        .into_iter()
        .map(|entry| {
            let (line, byte_range) = entry_location(entry);
            IntegrityDetail {
                line,
                byte_range,
                text: format!(
                    "seq {} Probe `{}`: {}",
                    entry.record.seq,
                    entry.record.probe,
                    record_summary(&entry.record)
                ),
            }
        })
        .collect();
    IntegrityCategoryView {
        id: "dropped",
        title: "dropped records",
        count: counters.dropped,
        details,
        note: Some("Records dropped by the Probe rate limiter."),
    }
}

fn malformed_category(tail: &TailState, counters: &IntegrityCounters) -> IntegrityCategoryView {
    let details = tail.malformed_errors().map(detail_from_error).collect();
    IntegrityCategoryView {
        id: "malformed",
        title: "malformed records",
        count: counters.malformed,
        details,
        note: Some(
            "Complete lines with invalid JSON or missing required fields; later complete lines survive.",
        ),
    }
}

fn out_of_order_category(tail: &TailState, counters: &IntegrityCounters) -> IntegrityCategoryView {
    let details = tail
        .sequence_violations()
        .iter()
        .map(|violation| IntegrityDetail {
            line: Some(violation.line),
            byte_range: violation.byte_range,
            text: format!(
                "sequence {} followed {}; the first out-of-order line and both values are shown",
                violation.found(),
                violation.previous()
            ),
        })
        .collect();
    IntegrityCategoryView {
        id: "out-of-order",
        title: "out-of-order records",
        count: counters.out_of_order,
        details,
        note: Some("Sequence numbers must be strictly increasing."),
    }
}

fn detail_from_error(error: &TailError) -> IntegrityDetail {
    let mut text = format!("{}: {}", tail_error_kind(error.kind), error.message);
    if let Some(context) = &error.context {
        text.push_str(" Context: ");
        text.push_str(context);
    }
    IntegrityDetail {
        line: Some(error.line),
        byte_range: error.byte_range,
        text,
    }
}

fn detail_from_anomaly(anomaly: &TailAnomaly) -> IntegrityDetail {
    IntegrityDetail {
        line: anomaly.line,
        byte_range: anomaly.byte_range,
        text: format!("{}: {}", anomaly_kind(anomaly.kind), anomaly.message),
    }
}

const fn tail_error_kind(kind: TailErrorKind) -> &'static str {
    match kind {
        TailErrorKind::MalformedJson => "malformed JSON",
        TailErrorKind::InvalidRecord => "invalid record",
        TailErrorKind::InvalidHeader => "invalid header",
        TailErrorKind::OutOfOrderSequence => "out-of-order sequence",
        TailErrorKind::RecordAfterClose => "record after close",
        TailErrorKind::UnexpectedHeader => "unexpected header",
        TailErrorKind::SessionIdentityMismatch => "session identity mismatch",
    }
}

const fn anomaly_kind(kind: AnomalyKind) -> &'static str {
    match kind {
        AnomalyKind::RecordAfterClose => "record after close",
        AnomalyKind::UnexpectedHeader => "unexpected header",
        AnomalyKind::SessionIdentityMismatch => "session identity mismatch",
        AnomalyKind::Truncated => "truncated",
        AnomalyKind::Replaced => "replaced",
        AnomalyKind::Unreadable => "unreadable",
    }
}

/// Compact one-line record description for the log list and category details.
#[must_use]
pub fn record_summary(record: &Record) -> String {
    match &record.body {
        RecordBody::Header { session_id, .. } => format!("header session {session_id}"),
        RecordBody::Observation {
            data,
            layout_unverified,
            marker,
            ..
        } => {
            let mut parts = vec![serde_json::Value::Object(data.clone()).to_string()];
            if *layout_unverified == Some(true) {
                parts.push("layout_unverified".to_owned());
            }
            if let Some(marker) = marker {
                parts.push(format!("marker {marker}"));
            }
            parts.join("; ")
        }
        RecordBody::Marker { data } => format!("Marker #{}", data.number),
        RecordBody::Anomaly { data } => data.reason.clone(),
        RecordBody::Error { data } => data.message.clone(),
        RecordBody::Exception { data } => format!(
            "{}: {}",
            data.hook,
            data.traceback.lines().next().unwrap_or("")
        ),
        RecordBody::SkippedHook { data } => format!("{}: {}", data.hook, data.reason),
        RecordBody::Overlap { data } => {
            format!("{}: owners {}", data.hook, data.owners.join(", "))
        }
        RecordBody::Dropped { data } => format!(
            "{}: {} record(s) dropped in window {}",
            data.hook, data.count, data.window
        ),
        RecordBody::Close {
            ended_at,
            observation_count,
        } => format!("ended {ended_at}; {observation_count} observation(s)"),
    }
}

/// Builds the exact documented `probe-check` command for `session_jsonl`.
///
/// When the log is beneath the repository root the path is rendered relative
/// with `/` separators, matching the commands in `probe-sessions.md`. The
/// command is never executed by the Companion.
#[must_use]
pub fn probe_check_command(repo_root: &Path, session_jsonl: &Path) -> String {
    format!(
        "./dev probe-check \"{}\"",
        command_path(repo_root, session_jsonl)
    )
}

fn command_path(repo_root: &Path, session_jsonl: &Path) -> String {
    if let Ok(relative) = session_jsonl.strip_prefix(repo_root) {
        let mut parts = Vec::new();
        for component in relative.components() {
            match component {
                Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    parts.clear();
                    break;
                }
            }
        }
        if !parts.is_empty() {
            return parts.join("/");
        }
    }
    session_jsonl.display().to_string()
}

/// Stored stdout/stderr for one Pipeline Attempt, projected into the same
/// searchable row model as `Session_Log` records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptOutputView {
    pub step: PipelineStep,
    pub attempt_index: usize,
    pub outcome: AttemptOutcome,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub exit_code: Option<i32>,
    pub truncated: bool,
    pub entries: Vec<LogEntryView>,
    pub note: Option<String>,
}

impl AttemptOutputView {
    /// Reads the latest Attempt of `step` through the Pipeline state store.
    /// Attempt output remains in `.iss/workbench/` even after the Pipeline
    /// record is copied into a `Run_Directory`.
    #[must_use]
    pub fn from_pipeline(pipeline: &PipelineController, step: PipelineStep) -> Option<Self> {
        let record = pipeline.record()?;
        let (attempt_index, attempt) = record
            .attempts
            .iter()
            .enumerate()
            .rev()
            .find(|(_, attempt)| attempt.step == step)?;
        let output_directory = pipeline
            .state()
            .pipeline_outputs_directory_for_record(record)
            .ok();
        let mut entries = Vec::new();
        let mut notes = Vec::new();
        if output_directory.is_none() {
            notes.push("the Pipeline output directory is unavailable".to_owned());
        }
        for (stream, reference) in [
            ("stdout", attempt.stdout_ref.as_deref()),
            ("stderr", attempt.stderr_ref.as_deref()),
        ] {
            let Some(reference) = reference else {
                continue;
            };
            let Some(directory) = output_directory.as_deref() else {
                continue;
            };
            match read_attempt_stream(pipeline, directory, reference) {
                Ok(text) => append_attempt_entries(
                    &mut entries,
                    step,
                    attempt_index,
                    &attempt.started_at,
                    stream,
                    &text,
                ),
                Err(error) => notes.push(format!("{stream}: {error}")),
            }
        }
        Some(Self {
            step,
            attempt_index,
            outcome: attempt.outcome,
            started_at: attempt.started_at.clone(),
            ended_at: attempt.ended_at.clone(),
            exit_code: attempt.exit_code,
            truncated: attempt.truncated,
            entries,
            note: (!notes.is_empty()).then(|| notes.join("; ")),
        })
    }

    /// Indexes of Attempt-output entries matching `filter`.
    #[must_use]
    pub fn filtered_indices(&self, filter: &LogFilter) -> Vec<usize> {
        filter_indices(&self.entries, filter)
    }

    /// Distinct stream kinds present in this Attempt output.
    #[must_use]
    pub fn kind_options(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|entry| entry.kind.to_owned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Distinct Probe/step labels present in this Attempt output.
    #[must_use]
    pub fn probe_options(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|entry| entry.probe.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

fn append_attempt_entries(
    entries: &mut Vec<LogEntryView>,
    step: PipelineStep,
    attempt_index: usize,
    started_at: &str,
    stream: &'static str,
    text: &str,
) {
    for (index, line) in text.lines().enumerate() {
        let line_number = index + 1;
        let raw_json = serde_json::json!({
            "step": step.as_str(),
            "attempt": attempt_index,
            "stream": stream,
            "line": line_number,
            "text": line,
        })
        .to_string();
        entries.push(LogEntryView {
            line: line_number,
            byte_start: 0,
            byte_end: u64::try_from(line.len()).unwrap_or(u64::MAX),
            seq: u64::try_from(line_number).unwrap_or(u64::MAX),
            t: started_at.to_owned(),
            probe: step.as_str().to_owned(),
            kind: stream,
            after_close: false,
            generation: 0,
            summary: line.to_owned(),
            raw_json,
            marker_interval: None,
            current_step_observation: false,
        });
    }
}

fn read_attempt_stream(
    pipeline: &PipelineController,
    directory: &Path,
    reference: &str,
) -> Result<String, String> {
    let relative = reference.strip_prefix("pipeline/").unwrap_or(reference);
    let mut components = Path::new(relative).components();
    let file_name = match (components.next(), components.next()) {
        (Some(Component::Normal(name)), None) => name
            .to_str()
            .ok_or_else(|| "the output file name is not UTF-8".to_owned())?,
        _ => return Err("the output reference is not one safe file name".to_owned()),
    };
    let bytes = pipeline
        .state()
        .read_pipeline_output_at(directory, file_name)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("stored output `{file_name}` is missing"))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn cached_attempt_output(
    app: &CompanionApp,
    ctx: &egui::Context,
    step: PipelineStep,
) -> Option<Arc<AttemptOutputView>> {
    let pipeline = app.pipeline()?;
    let record = pipeline.record()?;
    let (attempt_index, attempt) = record
        .attempts
        .iter()
        .enumerate()
        .rev()
        .find(|(_, attempt)| attempt.step == step)?;
    let key = format!(
        "{attempt_index}:{}:{}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}",
        attempt.started_at,
        attempt.outcome,
        attempt.ended_at,
        attempt.exit_code,
        attempt.truncated,
        attempt.stdout_ref,
        attempt.stderr_ref,
        attempt.cwd,
        attempt.args
    );
    let id = egui::Id::unique((ATTEMPT_OUTPUT_CACHE_ID, step, key));
    if let Some(cached) = ctx.data(|data| data.get_temp::<Option<Arc<AttemptOutputView>>>(id)) {
        return cached;
    }
    let output = AttemptOutputView::from_pipeline(pipeline, step).map(Arc::new);
    ctx.data_mut(|data| data.insert_temp(id, output.clone()));
    output
}

/// Effective `Log_Viewer` size, including an in-progress pointer drag.
#[must_use]
pub fn effective_size_percent(ctx: &egui::Context, saved_percent: u16) -> u16 {
    ctx.data(|data| data.get_temp::<u16>(egui::Id::unique(LOG_SIZE_PREVIEW_ID)))
        .unwrap_or(saved_percent)
        .clamp(MIN_LOG_VIEWER_SIZE_PERCENT, MAX_LOG_VIEWER_SIZE_PERCENT)
}

/// Renders the dockable `Log_Viewer`. The upper controls area is capped at 30
/// percent of the available height; the remaining record list is always at
/// least 70 percent, including all collapsible details.
pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let total_height = ui.available_height().max(0.0);
    let width = ui.available_width().max(1.0);
    // The parent layout inserts `item_spacing.y` between the controls block and
    // the record list. Reserve it from the 30 percent auxiliary share so the
    // record list never drops below the required 70 percent.
    let spacing = ui.spacing().item_spacing.y.max(0.0);
    let auxiliary_height = (total_height * LOG_AUXILIARY_HEIGHT_SHARE - spacing).max(0.0);
    let mut browser = app.log_browser().clone();

    ui.allocate_ui_with_layout(
        Vec2::new(width, auxiliary_height),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            egui::ScrollArea::vertical()
                .id_salt("log-viewer-controls")
                .max_height(auxiliary_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    show_controls(app, ui, &mut browser);
                    accessibility::scroll_focused_into_view_in(ui);
                });
        },
    );

    let record_height = ui.available_height().max(0.0);
    match browser.source {
        LogSource::Session => {
            show_session_records(app, ui, &mut browser, record_height, total_height);
        }
        LogSource::Attempt => {
            show_attempt_records(app, ui, &mut browser, record_height, total_height);
        }
    }
    app.set_log_browser_state(browser);
}

fn show_controls(app: &mut CompanionApp, ui: &mut egui::Ui, browser: &mut LogBrowserState) {
    ui.heading("Log Viewer");
    ui.horizontal_wrapped(|ui| {
        ui.label("Log source:");
        for (source, label) in [
            (LogSource::Session, "Session log"),
            (LogSource::Attempt, "Attempt output"),
        ] {
            let response = ui.radio(browser.source == source, label);
            let response = accessibility::identify_enabled(
                response,
                ui,
                egui::Role::RadioButton,
                format!("Log source {label}"),
            );
            if response.clicked() {
                browser.source = source;
                browser.selected_entry = None;
            }
        }
        if browser.source == LogSource::Attempt {
            let response = egui::ComboBox::from_id_salt("log-attempt-step")
                .selected_text(browser.attempt_step.as_str())
                .show_ui(ui, |ui| {
                    for step in PipelineStep::ALL {
                        if ui
                            .selectable_label(browser.attempt_step == step, step.as_str())
                            .clicked()
                        {
                            browser.attempt_step = step;
                            browser.selected_entry = None;
                        }
                    }
                });
            let _ = accessibility::identify_enabled(
                response.response,
                ui,
                egui::Role::ComboBox,
                "Attempt output Pipeline step",
            );
        }
    });
    show_dock_controls(app, ui);
    ui.separator();

    match browser.source {
        LogSource::Session => {
            let view = app.live_log_view();
            if let Some(view) = &view {
                show_session_controls(app, ui, browser, view);
            } else {
                ui.label("Open a checklist run to attach read-only tailing.");
            }
            show_selected_record(ui, browser, view.as_ref().map_or(&[], |view| &view.entries));
            if let Some(view) = &view {
                show_integrity_summary(ui, view);
                egui::CollapsingHeader::new("Latest game-produced Marker / Latest Probe_Snapshot")
                    .id_salt("latest-observations")
                    .default_open(false)
                    .show(ui, |ui| show_observations(ui, view));
                show_close(ui, view);
                if let Some(command) = &view.probe_check_command {
                    show_probe_check(ui, command);
                }
            } else if let Some(command) = &app.probe_check_command() {
                show_probe_check(ui, command);
            }
        }
        LogSource::Attempt => {
            let output = cached_attempt_output(app, ui.ctx(), browser.attempt_step);
            show_attempt_controls(app, ui, browser, output.as_deref());
            show_selected_record(
                ui,
                browser,
                output.as_ref().map_or(&[], |output| &output.entries),
            );
        }
    }
}

fn show_dock_controls(app: &mut CompanionApp, ui: &mut egui::Ui) {
    let settings = app.workbench_settings().log_viewer.clone();
    ui.horizontal_wrapped(|ui| {
        ui.label("Log viewer placement:");
        for placement in LogPlacement::ALL {
            let label = match placement {
                LogPlacement::Right => "Right",
                LogPlacement::Bottom => "Bottom",
            };
            let response = ui.radio(settings.placement == placement, label);
            let response = accessibility::identify_enabled(
                response,
                ui,
                egui::Role::RadioButton,
                format!("Log viewer placement {label}"),
            );
            if response.clicked()
                && let Err(error) = app.set_log_viewer_placement(placement)
            {
                app.set_status_message(error);
            }
        }
        ui.label(format!(
            "Size: {}% of the {} dock",
            settings.size_percent,
            settings.placement.as_str()
        ));
    });
    show_splitter(app, ui, &settings);
}

fn show_session_controls(
    app: &mut CompanionApp,
    ui: &mut egui::Ui,
    browser: &mut LogBrowserState,
    view: &LiveLogView,
) {
    ui.horizontal_wrapped(|ui| {
        let status = StatusText::from_tail_status(view.status);
        ui.label(format!("status: {}", status.text));
        ui.label(format!("last update: {}", view.last_update));
    });
    ui.horizontal_wrapped(|ui| {
        let label = if view.paused {
            "Resume live log"
        } else {
            "Pause live log"
        };
        if accessibility::button(ui, label).clicked() {
            app.toggle_log_pause();
        }
        ui.label(if view.paused {
            "paused: displayed record position/count is held; the underlying read continues"
        } else if view.following {
            "following new records"
        } else {
            "reading older records; new records will not move the scroll position"
        });
    });
    show_filters(
        ui,
        browser,
        view.kind_options(),
        view.probe_options(),
        Some(view),
    );
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!(
            "Records: showing {} of {} parsed record(s)",
            view.displayed_records, view.total_records
        ));
        if view.new_observations_available {
            ui.colored_label(
                theme::info_color(ui.ctx()),
                format!("{NEW_OBSERVATIONS_AVAILABLE} ({})", view.pending_new),
            );
            if accessibility::button(ui, "Show latest observations").clicked() {
                app.show_latest_log_records();
            }
        }
        if accessibility::button(ui, "Copy filtered records as JSON Lines").clicked() {
            copy_filtered(
                ui.ctx(),
                &view.entries,
                &view.filtered_indices(&browser.filter),
            );
        }
    });
}

fn show_attempt_controls(
    app: &mut CompanionApp,
    ui: &mut egui::Ui,
    browser: &mut LogBrowserState,
    output: Option<&AttemptOutputView>,
) {
    let total = output.map_or(0, |output| output.entries.len());
    let paused = app.attempt_log_view().is_paused();
    ui.horizontal_wrapped(|ui| {
        let label = if paused {
            "Resume attempt output"
        } else {
            "Pause attempt output"
        };
        if accessibility::button(ui, label).clicked() {
            app.attempt_log_view_mut().set_paused(!paused, total);
        }
        ui.label(if paused {
            "paused: displayed output position/count is held"
        } else if app.attempt_log_view().is_following() {
            "following new Attempt output"
        } else {
            "reading earlier output; new output will not move the scroll position"
        });
        if let Some(output) = output {
            ui.label(format!(
                "step: {}; attempt {}; outcome: {}; started: {}; ended: {}; exit: {}",
                output.step.as_str(),
                output.attempt_index,
                output.outcome.as_str(),
                output.started_at,
                output.ended_at.as_deref().unwrap_or("running"),
                output
                    .exit_code
                    .map_or_else(|| "none".to_owned(), |code| code.to_string())
            ));
            if output.truncated {
                ui.label("output truncated at the evidence limit");
            }
            if let Some(note) = &output.note {
                ui.colored_label(theme::warning_color(ui.ctx()), note);
            }
        } else {
            ui.label("No Attempt has been recorded for this Pipeline step.");
        }
    });
    if let Some(output) = output {
        show_filters(
            ui,
            browser,
            output.kind_options(),
            output.probe_options(),
            None,
        );
        let visible = app.attempt_log_view().visible_count(output.entries.len());
        let visible_entries = &output.entries[..visible];
        let indices = filter_indices(visible_entries, &browser.filter);
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!(
                "Attempt output: showing {} of {} line(s)",
                visible_entries.len(),
                output.entries.len()
            ));
            if accessibility::button(ui, "Copy filtered records as JSON Lines").clicked() {
                copy_filtered(ui.ctx(), visible_entries, &indices);
            }
        });
    } else {
        show_filters(ui, browser, Vec::new(), Vec::new(), None);
    }
}

#[allow(clippy::too_many_lines)]
fn show_filters(
    ui: &mut egui::Ui,
    browser: &mut LogBrowserState,
    kinds: Vec<String>,
    probes: Vec<String>,
    session: Option<&LiveLogView>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Record kind:");
        let selected = browser.filter.kind.as_deref().unwrap_or("All");
        let response = egui::ComboBox::from_id_salt("log-kind-filter")
            .selected_text(selected)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(browser.filter.kind.is_none(), "All")
                    .clicked()
                {
                    browser.filter.kind = None;
                }
                for kind in kinds {
                    if ui
                        .selectable_label(browser.filter.kind.as_deref() == Some(&kind), &kind)
                        .clicked()
                    {
                        browser.filter.kind = Some(kind);
                    }
                }
            });
        let _ = accessibility::identify_enabled(
            response.response,
            ui,
            egui::Role::ComboBox,
            "Record kind filter",
        );

        ui.label("Probe:");
        let selected = browser.filter.probe.as_deref().unwrap_or("All");
        let response = egui::ComboBox::from_id_salt("log-probe-filter")
            .selected_text(selected)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(browser.filter.probe.is_none(), "All")
                    .clicked()
                {
                    browser.filter.probe = None;
                }
                for probe in probes {
                    if ui
                        .selectable_label(browser.filter.probe.as_deref() == Some(&probe), &probe)
                        .clicked()
                    {
                        browser.filter.probe = Some(probe);
                    }
                }
            });
        let _ = accessibility::identify_enabled(
            response.response,
            ui,
            egui::Role::ComboBox,
            "Probe filter",
        );

        if let Some(view) = session {
            ui.label("Marker interval:");
            let selected = browser
                .filter
                .marker_interval
                .map_or_else(|| "All".to_owned(), |number| number.to_string());
            let response = egui::ComboBox::from_id_salt("log-marker-filter")
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(browser.filter.marker_interval.is_none(), "All")
                        .clicked()
                    {
                        browser.filter.marker_interval = None;
                    }
                    for number in view.marker_intervals() {
                        if ui
                            .selectable_label(
                                browser.filter.marker_interval == Some(number),
                                number.to_string(),
                            )
                            .clicked()
                        {
                            browser.filter.marker_interval = Some(number);
                        }
                    }
                });
            let _ = accessibility::identify_enabled(
                response.response,
                ui,
                egui::Role::ComboBox,
                "Marker interval filter",
            );
            let response = ui.checkbox(
                &mut browser.filter.current_step_only,
                "Current step observations",
            );
            let _ = accessibility::identify_enabled(
                response,
                ui,
                egui::Role::CheckBox,
                "Current step observations",
            );
        }
    });
    let mut search = browser.filter.search.clone();
    let response = ui.add(
        egui::TextEdit::singleline(&mut search)
            .hint_text("Search summary and raw JSON")
            .desired_width(f32::INFINITY),
    );
    let response =
        accessibility::text_input_with_ui(ui, response, egui::Role::TextInput, "Search records");
    if response.changed() {
        browser.filter.search = search;
    }
}

fn show_selected_record(ui: &mut egui::Ui, browser: &LogBrowserState, entries: &[LogEntryView]) {
    ui.separator();
    let selected = browser.selected_entry.and_then(|index| entries.get(index));
    let title = selected.map_or_else(
        || "Selected record JSON (select a row)".to_owned(),
        |entry| {
            format!(
                "Selected record JSON: seq {} line {}",
                entry.seq, entry.line
            )
        },
    );
    egui::CollapsingHeader::new(title)
        .id_salt("selected-record-json")
        .default_open(selected.is_some())
        .show(ui, |ui| {
            if let Some(entry) = selected {
                let pretty = serde_json::from_str::<serde_json::Value>(&entry.raw_json)
                    .ok()
                    .and_then(|value| serde_json::to_string_pretty(&value).ok())
                    .unwrap_or_else(|| entry.raw_json.clone());
                egui::ScrollArea::both()
                    .id_salt("selected-record-json-scroll")
                    .max_height(120.0)
                    .show(ui, |ui| theme::monospace_label(ui, pretty));
                if accessibility::button(ui, "Copy selected record JSON").clicked() {
                    ui.ctx().copy_text(entry.raw_json.clone());
                }
            } else {
                ui.label("Select a record row to inspect and copy its complete JSON.");
            }
        });
}

fn show_integrity_summary(ui: &mut egui::Ui, view: &LiveLogView) {
    ui.separator();
    egui::CollapsingHeader::new(view.integrity_summary())
        .id_salt("log-integrity-summary")
        .default_open(false)
        .show(ui, |ui| {
            for category in &view.categories {
                ui.strong(format!("{}: {}", category.title, category.count));
                if let Some(note) = category.note {
                    ui.label(note);
                }
                if category.details.is_empty() {
                    ui.label("No details available.");
                }
                for detail in &category.details {
                    theme::monospace_label(ui, format!("{}: {}", detail.location(), detail.text));
                }
            }
            if let Some(truncation) = &view.truncation {
                ui.colored_label(
                    theme::error_color(ui.ctx()),
                    format!(
                        "continuous tailing stopped: {} (generation {})",
                        truncation.reason.as_str(),
                        truncation.generation
                    ),
                );
                theme::monospace_label(ui, &truncation.message);
                ui.label(format!(
                    "previous read offset: {}; new length: {}; affected ranges remain listed above",
                    truncation.previous_offset,
                    truncation
                        .new_length
                        .map_or_else(|| "<unknown>".to_owned(), |length| length.to_string())
                ));
                if let Some(range) = truncation.byte_range {
                    ui.label(format!("affected bytes: {}..{}", range.start, range.end));
                }
                for range in &truncation.line_ranges {
                    ui.label(format!(
                        "affected lines {}..{}: {}",
                        range.start_line, range.end_line, range.reason
                    ));
                }
            }
        });
}

fn copy_filtered(ctx: &egui::Context, entries: &[LogEntryView], indices: &[usize]) {
    let mut json_lines = String::new();
    for entry in indices.iter().filter_map(|index| entries.get(*index)) {
        json_lines.push_str(&entry.raw_json);
        json_lines.push('\n');
    }
    ctx.copy_text(json_lines);
}

fn show_session_records(
    app: &mut CompanionApp,
    ui: &mut egui::Ui,
    browser: &mut LogBrowserState,
    record_height: f32,
    viewer_height: f32,
) {
    let Some(view) = app.live_log_view() else {
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), record_height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.label("No Session_Log is attached.");
            },
        );
        return;
    };
    let indices = view.filtered_indices(&browser.filter);
    let Some(run) = app.active_run_mut() else {
        return;
    };
    let mut state = run.log_view.clone();
    render_record_list(
        ui,
        &view.entries,
        &indices,
        &mut state,
        browser,
        record_height,
        viewer_height,
        "live-log-records",
    );
    run.log_view = state;
}

fn show_attempt_records(
    app: &mut CompanionApp,
    ui: &mut egui::Ui,
    browser: &mut LogBrowserState,
    record_height: f32,
    viewer_height: f32,
) {
    let output = cached_attempt_output(app, ui.ctx(), browser.attempt_step);
    let empty = Vec::new();
    let entries = output
        .as_ref()
        .map_or(empty.as_slice(), |output| output.entries.as_slice());
    let mut state = app.attempt_log_view().clone();
    // Pause has the same meaning for Attempt output as for the Session_Log:
    // hold the displayed row count while the stored output remains intact.
    let visible_entries = state.visible_count(entries.len());
    let entries = &entries[..visible_entries];
    let indices = filter_indices(entries, &browser.filter);
    render_record_list(
        ui,
        entries,
        &indices,
        &mut state,
        browser,
        record_height,
        viewer_height,
        "attempt-output-records",
    );
    app.set_attempt_log_state(state);
}

#[allow(clippy::too_many_arguments)]
fn render_record_list(
    ui: &mut egui::Ui,
    entries: &[LogEntryView],
    indices: &[usize],
    state: &mut LogViewState,
    browser: &mut LogBrowserState,
    record_height: f32,
    viewer_height: f32,
    id_salt: &'static str,
) {
    let row_height = ui.text_style_height(&egui::TextStyle::Monospace).max(24.0) + 4.0;
    let mut rendered_range = 0..0;
    let output = egui::ScrollArea::vertical()
        .id_salt(id_salt)
        .max_height(record_height)
        .auto_shrink([false, false])
        .stick_to_bottom(state.is_following() && !state.is_paused())
        .show_rows(ui, row_height, indices.len(), |ui, row_range| {
            rendered_range = row_range.clone();
            ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
            if indices.is_empty() {
                ui.label("No records match the current filters.");
            }
            for row in row_range {
                let Some(entry_index) = indices.get(row).copied() else {
                    continue;
                };
                let Some(entry) = entries.get(entry_index) else {
                    continue;
                };
                let selected = browser.selected_entry == Some(entry_index);
                let line = theme::escape_for_family(
                    ui.ctx(),
                    &entry.display_line(),
                    egui::FontFamily::Monospace,
                );
                let response = ui.add_sized(
                    Vec2::new(ui.available_width(), row_height),
                    egui::Button::selectable(selected, egui::RichText::new(&line).monospace())
                        .truncate()
                        .min_size(Vec2::new(ui.available_width(), row_height)),
                );
                let response =
                    accessibility::identify_enabled(response, ui, egui::Role::Button, line);
                accessibility::focus_outline(ui, &response);
                if response.clicked() {
                    browser.selected_entry = Some(entry_index);
                }
            }
            accessibility::scroll_focused_into_view_in(ui);
        });
    let max_offset = (output.content_size.y - output.inner_rect.height()).max(0.0);
    let at_bottom = output.state.clamped_offset().y >= max_offset - 1.0;
    state.set_scroll_y(output.state.clamped_offset().y);
    state.set_following(at_bottom);
    state.set_layout(LogViewLayout {
        viewer_height,
        record_list_height: record_height,
        total_rows: indices.len(),
        rendered_rows: rendered_range.len(),
        first_rendered_row: rendered_range.start,
        end_rendered_row: rendered_range.end,
    });
}

#[derive(Debug, Clone, Copy)]
struct SplitterDrag {
    pointer: f32,
    percent: u16,
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn show_splitter(app: &mut CompanionApp, ui: &mut egui::Ui, settings: &LogViewerSettings) {
    let label = format!(
        "Log viewer splitter, {} dock, {} percent. Drag or use arrow keys to resize.",
        settings.placement.as_str(),
        settings.size_percent
    );
    let size = Vec2::new(ui.available_width().max(24.0), 24.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let response = accessibility::identify(response, egui::Role::Slider, label, None::<String>);
    accessibility::focus_outline(ui, &response);
    let visuals = ui.style().interact(&response);
    ui.painter().rect_filled(rect, 3.0, visuals.bg_fill);
    let text_color = ui.visuals().text_color();
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        format!(
            "Log viewer size {}% (drag or arrow keys)",
            settings.size_percent
        ),
        egui::TextStyle::Small.resolve(ui.style()),
        text_color,
    );

    let pointer = response
        .interact_pointer_pos()
        .map(|position| match settings.placement {
            LogPlacement::Right => position.x,
            LogPlacement::Bottom => position.y,
        });
    if response.drag_started()
        && let Some(pointer) = pointer
    {
        ui.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique(LOG_SPLITTER_DRAG_ID),
                SplitterDrag {
                    pointer,
                    percent: settings.size_percent,
                },
            );
        });
    }
    if response.dragged()
        && let Some(pointer) = pointer
        && let Some(drag) =
            ui.data(|data| data.get_temp::<SplitterDrag>(egui::Id::unique(LOG_SPLITTER_DRAG_ID)))
    {
        let extent = match settings.placement {
            LogPlacement::Right => ui.ctx().content_rect().width(),
            LogPlacement::Bottom => ui.ctx().content_rect().height(),
        }
        .max(1.0);
        let delta = -(pointer - drag.pointer) / extent * 100.0;
        let next = (f32::from(drag.percent) + delta).round().clamp(
            f32::from(MIN_LOG_VIEWER_SIZE_PERCENT),
            f32::from(MAX_LOG_VIEWER_SIZE_PERCENT),
        ) as u16;
        ui.data_mut(|data| data.insert_temp(egui::Id::unique(LOG_SIZE_PREVIEW_ID), next));
        ui.ctx().request_repaint();
    }
    if response.drag_stopped() {
        let percent = ui.data(|data| {
            data.get_temp::<u16>(egui::Id::unique(LOG_SIZE_PREVIEW_ID))
                .unwrap_or(settings.size_percent)
        });
        ui.data_mut(|data| {
            data.remove::<u16>(egui::Id::unique(LOG_SIZE_PREVIEW_ID));
            data.remove::<SplitterDrag>(egui::Id::unique(LOG_SPLITTER_DRAG_ID));
        });
        if let Err(error) = app.set_log_viewer_size_percent(percent) {
            app.set_status_message(error);
        }
    }
    if response.has_focus() {
        let (decrease, increase) = match settings.placement {
            LogPlacement::Right => (Key::ArrowRight, Key::ArrowLeft),
            LogPlacement::Bottom => (Key::ArrowDown, Key::ArrowUp),
        };
        let step = LOG_SPLITTER_KEYBOARD_STEP_PERCENT;
        let next = ui.input_mut(|input| {
            if input.consume_key(Modifiers::NONE, increase) {
                Some(settings.size_percent.saturating_add(step))
            } else if input.consume_key(Modifiers::NONE, decrease) {
                Some(settings.size_percent.saturating_sub(step))
            } else {
                None
            }
        });
        if let Some(next) = next
            && let Err(error) = app.set_log_viewer_size_percent(
                next.clamp(MIN_LOG_VIEWER_SIZE_PERCENT, MAX_LOG_VIEWER_SIZE_PERCENT),
            )
        {
            app.set_status_message(error);
        }
    }
}

fn show_observations(ui: &mut egui::Ui, view: &LiveLogView) {
    ui.separator();
    ui.strong("Latest game-produced Marker (independent of Probe_Snapshot)");
    show_marker(ui, &view.latest_marker);
    ui.add_space(4.0);
    ui.strong("Latest Probe_Snapshot (independent of Marker)");
    if view.snapshots.is_empty() {
        ui.label("No Probe_Snapshot selector is declared by this checklist.");
    }
    for snapshot in &view.snapshots {
        show_snapshot(ui, snapshot);
    }
}

fn show_marker(ui: &mut egui::Ui, marker: &LatestMarkerView) {
    if !marker.observed {
        ui.label("none observed");
        return;
    }
    theme::monospace_label(
        ui,
        format!(
            "{} | kind: {} | Probe: {} | seq: {} | line: {} | time: {}",
            marker.status_text,
            marker.kind,
            marker.probe,
            marker
                .seq
                .map_or_else(|| "<none>".to_owned(), |seq| seq.to_string()),
            marker
                .line
                .map_or_else(|| "<none>".to_owned(), |line| line.to_string()),
            marker.timestamp
        ),
    );
}

fn show_snapshot(ui: &mut egui::Ui, snapshot: &LatestSnapshotView) {
    if !snapshot.observed {
        ui.label(format!(
            "{} [{}]: none observed",
            snapshot.selector_label, snapshot.selector_id
        ));
        return;
    }
    theme::monospace_label(
        ui,
        format!(
            "{} [{}]: {} | kind: {} | Probe: {}",
            snapshot.selector_label,
            snapshot.selector_id,
            snapshot.status_text,
            snapshot.kind,
            snapshot.probe
        ),
    );
    if let Some(group) = &snapshot.group_value {
        theme::monospace_label(ui, format!("Group/window: {group}"));
    }
    if let Some(marker) = &snapshot.marker {
        theme::monospace_label(ui, format!("Interval {marker}"));
    }
    if snapshot.layout_unverified {
        ui.colored_label(
            theme::warning_color(ui.ctx()),
            "layout_unverified: evidence limitation, not a verified layout",
        );
    }
    for record in &snapshot.records {
        let id = record.id.as_deref().unwrap_or("<no id>");
        let context = if record.context.is_empty() {
            "<no context>".to_owned()
        } else {
            record
                .context
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        theme::monospace_label(
            ui,
            format!(
                "seq {} line {} time {} id {} context {}",
                record.seq, record.line, record.timestamp, id, context
            ),
        );
    }
}

fn show_close(ui: &mut egui::Ui, view: &LiveLogView) {
    ui.separator();
    ui.strong("Close state");
    theme::monospace_label(ui, &view.close.text);
    ui.label(view.close.note);
}

fn show_probe_check(ui: &mut egui::Ui, command: &str) {
    ui.separator();
    ui.strong("Separate Probe_Output_Checker action");
    ui.label("Run this exact existing command yourself (`./dev probe-check` invokes `iss-tools probe-check`):");
    ui.monospace(command);
    let response = accessibility::button(ui, "Copy probe-check command");
    response.widget_info(|| {
        WidgetInfo::labeled(
            egui::Role::Button,
            true,
            "Copy probe-check command".to_owned(),
        )
    });
    if response.clicked() {
        ui.ctx().copy_text(command.to_owned());
    }
    ui.label(PROBE_CHECK_NOTICE);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(seq: u64, body: RecordBody) -> Record {
        Record {
            seq,
            t: "2026-12-06T15:00:00Z".to_owned(),
            probe: "fixture".to_owned(),
            body,
        }
    }

    #[test]
    fn pause_holds_displayed_count_but_tracks_new_records() {
        let mut state = LogViewState::new();
        state.observe_new_records(2);
        assert_eq!(state.visible_count(2), 2);
        assert!(!state.new_observations_available());

        state.set_paused(true, 2);
        state.observe_new_records(3);
        assert!(state.is_paused());
        assert_eq!(state.visible_count(5), 2);
        assert_eq!(state.pending_new(), 3);
        assert!(state.new_observations_available());

        state.set_paused(false, 5);
        assert_eq!(state.visible_count(5), 5);
        assert_eq!(state.pending_new(), 0);
        assert!(!state.new_observations_available());
    }

    #[test]
    fn scrolled_away_retains_records_and_shows_indicator_only_for_new_arrivals() {
        let mut state = LogViewState::new();
        state.set_following(false);
        assert_eq!(state.visible_count(10), 10);
        assert!(!state.new_observations_available());

        state.observe_new_records(2);
        assert_eq!(state.visible_count(12), 12);
        assert!(state.new_observations_available());
        assert_eq!(state.pending_new(), 2);

        state.set_following(true);
        assert!(!state.new_observations_available());
        assert_eq!(state.pending_new(), 0);
    }

    #[test]
    fn paused_at_bottom_still_holds_new_records_until_explicit_show_latest() {
        let mut state = LogViewState::new();
        state.set_paused(true, 4);
        state.observe_new_records(2);
        state.set_following(true);
        assert_eq!(state.pending_new(), 2);
        assert!(state.new_observations_available());

        state.show_latest(6);
        assert!(!state.is_paused());
        assert!(state.is_following());
        assert_eq!(state.visible_count(6), 6);
        assert_eq!(state.pending_new(), 0);
        assert!(!state.new_observations_available());
    }

    #[test]
    fn probe_check_command_matches_documented_repo_relative_form() {
        let repo = Path::new(r"C:\repo\ISS");
        let log = repo
            .join("probes")
            .join("output")
            .join("20261206T150000Z-3fa2")
            .join("session.jsonl");
        assert_eq!(
            probe_check_command(repo, &log),
            "./dev probe-check \"probes/output/20261206T150000Z-3fa2/session.jsonl\""
        );
    }

    #[test]
    fn probe_check_command_uses_absolute_path_outside_repo() {
        let repo = Path::new(r"C:\repo\ISS");
        let log = Path::new(r"D:\sessions\session.jsonl");
        let command = probe_check_command(repo, log);
        assert!(command.starts_with("./dev probe-check \""));
        assert!(command.contains("session.jsonl"));
        assert!(!command.contains("probe-check --format"));
    }

    #[test]
    fn record_summaries_cover_integrity_record_kinds() {
        let anomaly = record(
            1,
            RecordBody::Anomaly {
                data: iss_logic::session_log::AnomalyData {
                    reason: "implausible length".to_owned(),
                },
            },
        );
        assert_eq!(record_summary(&anomaly), "implausible length");
        let dropped = record(
            2,
            RecordBody::Dropped {
                data: iss_logic::session_log::DroppedData {
                    hook: "hook".to_owned(),
                    count: 3,
                    window: 2,
                },
            },
        );
        assert!(record_summary(&dropped).contains("3 record(s) dropped"));
    }
}
