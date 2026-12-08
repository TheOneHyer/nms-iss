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

use std::path::{Component, Path};

use eframe::egui::{self, WidgetInfo};
use iss_logic::companion_checklist::ChecklistDefinition;
use iss_logic::companion_selector::{latest_marker, latest_snapshot};
use iss_logic::companion_tail::{
    AffectedLineRange, AnomalyKind, ByteRange, CloseInfo, IntegrityCounters, RecordEntry,
    TailAnomaly, TailError, TailErrorKind, TailState, TailStatus, TailStatusReport, TruncationInfo,
    TruncationReason,
};
use iss_logic::companion_view::StatusText;
use iss_logic::session_log::{Record, RecordBody};

use crate::app::CompanionApp;
use crate::ui::accessibility;
use crate::ui::model::{LatestMarkerView, LatestSnapshotView};

/// Exact note shown beside the separate `probe-check` command.
pub const PROBE_CHECK_NOTICE: &str =
    "Run this command yourself; the Companion does not run probe-check and claims no result.";

/// Exact phrase used by the non-disruptive new-record indicator.
pub const NEW_OBSERVATIONS_AVAILABLE: &str = "new observations available";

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
}

impl LogEntryView {
    fn from_entry(entry: &RecordEntry) -> Self {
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
        }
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
        let entries = tail.record_entries();
        let total_records = entries.len();
        let displayed_records = display.visible_count(total_records);
        let snapshots = definition.map_or_else(Vec::new, |definition| {
            snapshot_views(definition, tail.records())
        });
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
            entries: entries
                .iter()
                .take(displayed_records)
                .map(LogEntryView::from_entry)
                .collect(),
            probe_check_command,
            probe_check_note: PROBE_CHECK_NOTICE,
        }
    }

    /// Category lookup used by renderers and tests.
    #[must_use]
    pub fn category(&self, id: &str) -> Option<&IntegrityCategoryView> {
        self.categories.iter().find(|category| category.id == id)
    }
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

/// Renders the live log/integrity panel. All data comes from the real tail
/// poller; this function performs no I/O and never starts `probe-check`.
pub fn show(app: &mut CompanionApp, ui: &mut egui::Ui) {
    ui.heading("Live Session_Log");
    let command = app.probe_check_command();

    let Some(view) = app.live_log_view() else {
        ui.label("Open a checklist run to attach read-only tailing.");
        if let Some(command) = &command {
            show_probe_check(ui, command);
        }
        return;
    };

    ui.horizontal_wrapped(|ui| {
        let status = StatusText::from_tail_status(view.status);
        ui.strong(format!(
            "status: {} ({})",
            status.display_text(),
            view.status_text
        ));
        ui.label(format!("last update: {}", view.last_update));
    });
    ui.horizontal_wrapped(|ui| {
        let label = if view.paused {
            "Resume live log"
        } else {
            "Pause live log"
        };
        let response = accessibility::button(ui, label);
        response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, label.to_owned()));
        if response.clicked() {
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

    show_observations(ui, &view);
    show_integrity(ui, &view);
    show_close(ui, &view);
    if let Some(command) = &view.probe_check_command {
        show_probe_check(ui, command);
    }
    show_records(app, ui, &view);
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
    ui.label(format!(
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
    ));
}

fn show_snapshot(ui: &mut egui::Ui, snapshot: &LatestSnapshotView) {
    if !snapshot.observed {
        ui.label(format!(
            "{} [{}]: none observed",
            snapshot.selector_label, snapshot.selector_id
        ));
        return;
    }
    ui.label(format!(
        "{} [{}]: {} | kind: {} | Probe: {}",
        snapshot.selector_label,
        snapshot.selector_id,
        snapshot.status_text,
        snapshot.kind,
        snapshot.probe
    ));
    if let Some(group) = &snapshot.group_value {
        ui.label(format!("Group/window: {group}"));
    }
    if let Some(marker) = &snapshot.marker {
        ui.label(format!("Interval {marker}"));
    }
    if snapshot.layout_unverified {
        ui.colored_label(
            egui::Color32::YELLOW,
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
        ui.label(format!(
            "seq {} line {} time {} id {} context {}",
            record.seq, record.line, record.timestamp, id, context
        ));
    }
}

fn show_integrity(ui: &mut egui::Ui, view: &LiveLogView) {
    ui.separator();
    ui.strong("Integrity counts and details (Companion assessment; not probe-check)");
    for category in &view.categories {
        egui::CollapsingHeader::new(format!("{}: {}", category.title, category.count))
            .default_open(false)
            .show(ui, |ui| {
                if let Some(note) = category.note {
                    ui.label(note);
                }
                if category.details.is_empty() {
                    ui.label("No details available.");
                }
                for detail in &category.details {
                    ui.label(format!("{}: {}", detail.location(), detail.text));
                }
            });
    }
    if let Some(truncation) = &view.truncation {
        ui.colored_label(
            egui::Color32::LIGHT_RED,
            format!(
                "continuous tailing stopped: {} (generation {})",
                truncation.reason.as_str(),
                truncation.generation
            ),
        );
        ui.label(&truncation.message);
        ui.label(format!(
            "previous read offset: {}; new length: {}",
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
}

fn show_close(ui: &mut egui::Ui, view: &LiveLogView) {
    ui.separator();
    ui.strong("Close state");
    ui.label(&view.close.text);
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

fn show_records(app: &mut CompanionApp, ui: &mut egui::Ui, view: &LiveLogView) {
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!(
            "Records: showing {} of {} parsed record(s)",
            view.displayed_records, view.total_records
        ));
        if view.new_observations_available {
            ui.colored_label(
                egui::Color32::LIGHT_BLUE,
                format!("{NEW_OBSERVATIONS_AVAILABLE} ({})", view.pending_new),
            );
            if accessibility::button(ui, "Show latest observations").clicked() {
                app.show_latest_log_records();
            }
        }
    });

    let output = egui::ScrollArea::vertical()
        .id_salt("live-log-records")
        .auto_shrink([false, false])
        .stick_to_bottom(view.following && !view.paused)
        .show(ui, |ui| {
            if view.entries.is_empty() {
                ui.label("No complete records observed yet.");
            }
            for entry in &view.entries {
                let marker = if entry.after_close {
                    " [after close]"
                } else {
                    ""
                };
                ui.label(format!(
                    "line {} bytes {}..{} | seq {} | {} | Probe `{}` | time {} | generation {}{}{}",
                    entry.line,
                    entry.byte_start,
                    entry.byte_end,
                    entry.seq,
                    entry.kind,
                    entry.probe,
                    entry.t,
                    entry.generation,
                    marker,
                    if entry.summary.is_empty() {
                        String::new()
                    } else {
                        format!(" | {}", entry.summary)
                    }
                ));
            }
        });

    let max_offset = (output.content_size.y - output.inner_rect.height()).max(0.0);
    let at_bottom = output.state.clamped_offset().y >= max_offset - 1.0;
    app.set_log_scroll_y(output.state.clamped_offset().y);
    app.set_log_following(at_bottom);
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
