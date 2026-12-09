//! Pure view models for the Companion shell.
//!
//! These types translate checklist, run-record, session, and selector state
//! into display-ready values. They perform no I/O and do not mutate the run;
//! the egui renderers in sibling modules only draw what these models expose.

use iss_logic::companion_checklist::{ChecklistDefinition, ChecklistStep, Phase};
use iss_logic::companion_run::{
    CompletionStatus, RunRecord, StepReadiness, StepRun, step_readiness,
};
use iss_logic::companion_selector::{
    ExpectedObservation, MarkerObservation, ObservationAvailability, ResolvedGroup, latest_marker,
    latest_snapshot,
};
use iss_logic::companion_session::{SessionEntry, SessionHeader};
use serde_json::Value;

/// Exact warning shown before the final persistence sequence.
pub const PERSISTENCE_CLEANUP_WARNING: &str =
    "Finish all cleanup before starting the final save -> reload -> dump -> compare sequence.";

/// The four final persistence phase labels, in required order.
pub const PERSISTENCE_SEQUENCE: [&str; 4] = [
    "persistence-save",
    "persistence-reload",
    "persistence-dump",
    "persistence-compare",
];

/// Display model for one checklist phase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhaseView {
    pub phase: Phase,
    pub label: &'static str,
    pub is_persistence: bool,
    /// 1-based position in the save/reload/dump/compare sequence.
    pub persistence_position: Option<usize>,
}

impl PhaseView {
    #[must_use]
    pub fn new(phase: Phase) -> Self {
        let (label, persistence_position) = match phase {
            Phase::Preflight => ("preflight", None),
            Phase::Procedure => ("procedure", None),
            Phase::PersistenceSave => ("final save", Some(1)),
            Phase::PersistenceReload => ("final reload", Some(2)),
            Phase::PersistenceDump => ("final dump", Some(3)),
            Phase::PersistenceCompare => ("final compare", Some(4)),
        };
        Self {
            phase,
            label,
            is_persistence: phase.is_persistence(),
            persistence_position,
        }
    }

    /// The ordered sequence label used by persistence banners.
    #[must_use]
    pub fn sequence_label(&self) -> String {
        PERSISTENCE_SEQUENCE.join(" -> ")
    }
}

/// One read-only identity/integrity header value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderValue {
    pub label: String,
    pub value: String,
    pub note: Option<String>,
}

impl HeaderValue {
    fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            note: None,
        }
    }

    fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }
}

/// Read-only session/identity view model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionIdentityView {
    pub state_text: String,
    pub values: Vec<HeaderValue>,
    pub identity_mismatches: Vec<String>,
    pub metadata_errors: Vec<String>,
    pub header_error: Option<String>,
    pub header_mismatches: Vec<String>,
}

impl SessionIdentityView {
    #[must_use]
    pub fn from_entry(entry: &SessionEntry, session_dir: &str) -> Self {
        let header = entry.header.as_ref();
        let session_id = entry
            .session_id()
            .or_else(|| header.map(|header| header.session_id.as_str()))
            .unwrap_or("<unavailable>");
        let loaded_probes = if entry.loaded_probes.is_empty() {
            header.map_or_else(
                || "<none>".to_owned(),
                |header| {
                    if header.probes.is_empty() {
                        "<none>".to_owned()
                    } else {
                        header.probes.join(", ")
                    }
                },
            )
        } else {
            entry.loaded_probes.join(", ")
        };
        let mut values = vec![
            HeaderValue::new("Session id", session_id),
            HeaderValue::new("Session_Directory", session_dir),
            HeaderValue::new("Loaded Probes", loaded_probes),
            HeaderValue::new("Start time", entry.start_time().unwrap_or("<unavailable>")),
        ];
        values.extend(source_values(entry, header));
        values.push(
            HeaderValue::new(
                "Backup directory",
                entry.backup_dir().unwrap_or("<not recorded>"),
            )
            .with_note("display only; the Companion never opens this directory"),
        );

        let identity_mismatches = entry
            .identity
            .mismatches()
            .into_iter()
            .map(|mismatch| {
                format!(
                    "{} `{}` != {} `{}`",
                    mismatch.left.as_str(),
                    mismatch.left_value,
                    mismatch.right.as_str(),
                    mismatch.right_value
                )
            })
            .collect();
        let metadata_errors = entry
            .metadata_errors
            .iter()
            .map(ToString::to_string)
            .collect();
        let header_mismatches = entry
            .header_mismatches
            .iter()
            .map(|mismatch| {
                format!(
                    "{} differs: session.json `{}` != session.jsonl header `{}`",
                    mismatch.field, mismatch.metadata_value, mismatch.header_value
                )
            })
            .collect();

        Self {
            state_text: entry.state.as_str().to_owned(),
            values,
            identity_mismatches,
            metadata_errors,
            header_error: entry.header_error.clone(),
            header_mismatches,
        }
    }

    /// True when any identity/metadata/header problem should be prominent.
    #[must_use]
    pub fn has_identity_problem(&self) -> bool {
        !self.identity_mismatches.is_empty()
            || !self.metadata_errors.is_empty()
            || self.header_error.is_some()
            || !self.header_mismatches.is_empty()
    }
}

/// Latest game-produced Marker display. `observed = false` means exactly
/// `none observed`; no number is synthesized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestMarkerView {
    pub observed: bool,
    pub status_text: String,
    pub number: Option<u64>,
    pub kind: String,
    pub probe: String,
    pub timestamp: String,
    pub seq: Option<u64>,
    pub line: Option<usize>,
}

impl LatestMarkerView {
    #[must_use]
    pub fn from_marker(marker: Option<&MarkerObservation>) -> Self {
        match marker {
            Some(marker) => Self {
                observed: true,
                status_text: format!("Marker #{}", marker.number),
                number: Some(marker.number),
                kind: marker.kind.clone(),
                probe: marker.probe.clone(),
                timestamp: marker.t.clone(),
                seq: Some(marker.seq),
                line: Some(marker.line),
            },
            None => Self {
                observed: false,
                status_text: "none observed".to_owned(),
                number: None,
                kind: "marker".to_owned(),
                probe: String::new(),
                timestamp: String::new(),
                seq: None,
                line: None,
            },
        }
    }
}

/// One record within a latest `Probe_Snapshot` group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotRecordView {
    pub seq: u64,
    pub line: usize,
    pub timestamp: String,
    pub id: Option<String>,
    pub context: Vec<(String, String)>,
}

/// Latest `Probe_Snapshot` display, independent of the latest Marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestSnapshotView {
    pub observed: bool,
    pub status_text: String,
    pub selector_id: String,
    pub selector_label: String,
    pub kind: String,
    pub probe: String,
    pub group_value: Option<String>,
    pub marker: Option<String>,
    pub layout_unverified: bool,
    pub records: Vec<SnapshotRecordView>,
}

impl LatestSnapshotView {
    #[must_use]
    pub fn from_group(
        selector_id: &str,
        selector_label: &str,
        group: Option<&ResolvedGroup>,
    ) -> Self {
        match group {
            Some(group) => {
                let records = group
                    .records
                    .iter()
                    .map(|record| SnapshotRecordView {
                        seq: record.seq,
                        line: record.line,
                        timestamp: record.t.clone(),
                        id: record.id.as_ref().map(value_text),
                        context: record
                            .context
                            .iter()
                            .map(|(key, value)| (key.clone(), value_text(value)))
                            .collect(),
                    })
                    .collect::<Vec<_>>();
                Self {
                    observed: true,
                    status_text: format!(
                        "{} record(s){}",
                        group.records.len(),
                        if group.layout_unverified {
                            "; layout_unverified"
                        } else {
                            ""
                        }
                    ),
                    selector_id: selector_id.to_owned(),
                    selector_label: selector_label.to_owned(),
                    kind: group.kind.clone(),
                    probe: group.probe.clone(),
                    group_value: group.group_value.as_ref().map(value_text),
                    marker: group.marker.as_ref().map(|marker| {
                        format!(
                            "Marker #{} (seq {}, line {})",
                            marker.number, marker.seq, marker.line
                        )
                    }),
                    layout_unverified: group.layout_unverified,
                    records,
                }
            }
            None => Self {
                observed: false,
                status_text: "none observed".to_owned(),
                selector_id: selector_id.to_owned(),
                selector_label: selector_label.to_owned(),
                kind: String::new(),
                probe: String::new(),
                group_value: None,
                marker: None,
                layout_unverified: false,
                records: Vec::new(),
            },
        }
    }
}

/// A step's declared `Probe_Snapshot` expectation and its latest observation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservationExpectationView {
    pub selector_id: String,
    pub selector_label: String,
    pub min_count: u32,
    pub expected_id: Option<String>,
    pub count_status: String,
    pub expected_id_status: String,
    pub latest: LatestSnapshotView,
}

/// Screenshot prompt display. The actual import editor is task 10.4.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenshotPromptView {
    pub id: String,
    pub prompt: String,
    pub association_label: String,
    pub required: bool,
}

/// `Cross_Check` prompt display. The actual editor is task 10.3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossCheckPromptView {
    pub id: String,
    pub ui_prompt: String,
    pub probe_prompt: String,
    pub selector_label: String,
    pub value_pointer: String,
    pub required_reference: bool,
    pub outcomes: Vec<String>,
}

/// Current-step guidance. Expected observations and user-entered values stay
/// separate: this model never carries a user UI value.
#[derive(Debug, Clone, PartialEq)]
pub struct CurrentStepView {
    pub step_id: String,
    pub number: usize,
    pub total: usize,
    pub title: String,
    pub instruction: String,
    pub next_action: String,
    pub phase: PhaseView,
    pub expected: Vec<String>,
    pub required_markers: u32,
    pub observed_markers: u32,
    pub latest_marker: LatestMarkerView,
    pub observations: Vec<ObservationExpectationView>,
    /// A checklist-level latest snapshot shown when the step declares no
    /// observation requirement of its own.
    pub supplemental_snapshot: Option<LatestSnapshotView>,
    pub source_anchor: String,
    pub checklist_source: String,
    pub screenshots: Vec<ScreenshotPromptView>,
    pub cross_checks: Vec<CrossCheckPromptView>,
    pub status: CompletionStatus,
    pub readiness: StepReadiness,
    pub cleanup_warning: Option<&'static str>,
}

impl CurrentStepView {
    /// Builds the view for `step_id`, or `None` when the definition has no
    /// such step. New log records only affect the latest observation fields;
    /// they never alter `status`.
    #[must_use]
    pub fn new(
        definition: &ChecklistDefinition,
        record: &RunRecord,
        records: &[iss_logic::session_log::Record],
        step_id: &str,
        marker_probe: Option<&str>,
    ) -> Option<Self> {
        let (index, step) = definition
            .steps
            .iter()
            .enumerate()
            .find(|(_, step)| step.id == step_id)?;
        let empty = StepRun::new(step.id.clone());
        let run_step = record.step(&step.id).unwrap_or(&empty);
        let readiness = step_readiness(step, run_step);
        let marker = latest_marker(records, marker_probe);

        let observations = step
            .observations
            .iter()
            .map(|spec| observation_expectation(definition, records, spec))
            .collect::<Vec<_>>();
        let supplemental_snapshot = if observations.is_empty() {
            definition
                .selectors
                .iter()
                .find(|(_, selector)| selector.kind != "marker")
                .map(|(selector_id, selector)| {
                    let group = latest_snapshot(records, selector);
                    let mut view = LatestSnapshotView::from_group(
                        selector_id,
                        &selector.label,
                        group.as_ref(),
                    );
                    view.selector_label = format!(
                        "{} (checklist-level; not required by this step)",
                        view.selector_label
                    );
                    view
                })
        } else {
            None
        };

        let phase = PhaseView::new(step.phase);
        let cleanup_warning = phase.is_persistence.then_some(PERSISTENCE_CLEANUP_WARNING);
        Some(Self {
            step_id: step.id.clone(),
            number: index + 1,
            total: definition.steps.len(),
            title: step.title.clone(),
            instruction: step.instruction.clone(),
            next_action: step.next_action.clone(),
            phase,
            expected: step.expected.clone(),
            required_markers: step.required_markers,
            observed_markers: readiness.observed_markers,
            latest_marker: LatestMarkerView::from_marker(marker.as_ref()),
            observations,
            supplemental_snapshot,
            source_anchor: step.source.clone(),
            checklist_source: definition.source.clone(),
            screenshots: step
                .screenshots
                .iter()
                .map(|prompt| ScreenshotPromptView {
                    id: prompt.id.clone(),
                    prompt: prompt.prompt.clone(),
                    association_label: selector_label(definition, &prompt.association),
                    required: prompt.required,
                })
                .collect(),
            cross_checks: step
                .cross_checks
                .iter()
                .map(|prompt| CrossCheckPromptView {
                    id: prompt.id.clone(),
                    ui_prompt: prompt.ui_prompt.clone(),
                    probe_prompt: prompt.probe_prompt.clone(),
                    selector_label: selector_label(definition, &prompt.selector),
                    value_pointer: prompt.value_pointer.clone(),
                    required_reference: prompt.required_reference,
                    outcomes: prompt.outcomes.clone(),
                })
                .collect(),
            status: run_step.status,
            readiness,
            cleanup_warning,
        })
    }
}

fn observation_expectation(
    definition: &ChecklistDefinition,
    records: &[iss_logic::session_log::Record],
    spec: &iss_logic::companion_checklist::ObservationSpec,
) -> ObservationExpectationView {
    let selector = definition.selectors.get(&spec.selector);
    let label = selector.map_or_else(
        || format!("{} (missing selector)", spec.selector),
        |selector| selector.label.clone(),
    );
    let group = selector.and_then(|selector| latest_snapshot(records, selector));
    let expected = ExpectedObservation::from_spec(spec);
    let (count_status, expected_id_status) = match &group {
        Some(group) => (
            format!("{} record(s) observed", group.records.len()),
            expected.check_group(group).as_str().to_owned(),
        ),
        None => ("none observed".to_owned(), "none observed".to_owned()),
    };
    ObservationExpectationView {
        selector_id: spec.selector.clone(),
        selector_label: label.clone(),
        min_count: spec.min_count,
        expected_id: expected.expected_id.as_ref().map(value_text),
        count_status,
        expected_id_status,
        latest: LatestSnapshotView::from_group(&spec.selector, &label, group.as_ref()),
    }
}

fn selector_label(definition: &ChecklistDefinition, selector_id: &str) -> String {
    definition.selectors.get(selector_id).map_or_else(
        || format!("{selector_id} (missing selector)"),
        |selector| selector.label.clone(),
    )
}

/// One row in the navigable step list.
#[derive(Debug, Clone, PartialEq)]
pub struct StepRow {
    pub step_id: String,
    pub number: usize,
    pub title: String,
    pub phase: PhaseView,
    pub status: CompletionStatus,
    pub status_symbol: &'static str,
    pub gap_count: usize,
    pub required_gap_count: usize,
    pub ready: bool,
    pub is_current: bool,
}

impl StepRow {
    #[must_use]
    pub fn status_text(&self) -> &'static str {
        self.status.as_str()
    }
}

/// Builds the complete step list. This never mutates a `StepRun`.
#[must_use]
pub fn step_rows(
    definition: &ChecklistDefinition,
    record: &RunRecord,
    current_step_id: &str,
) -> Vec<StepRow> {
    definition
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let empty = StepRun::new(step.id.clone());
            let run_step = record.step(&step.id).unwrap_or(&empty);
            let readiness = step_readiness(step, run_step);
            StepRow {
                step_id: step.id.clone(),
                number: index + 1,
                title: step.title.clone(),
                phase: PhaseView::new(step.phase),
                status: run_step.status,
                status_symbol: status_symbol(run_step.status),
                gap_count: readiness.gaps.len(),
                required_gap_count: readiness.required_gaps().len(),
                ready: readiness.ready,
                is_current: step.id == current_step_id,
            }
        })
        .collect()
}

/// Non-color status symbol. Text status is always rendered alongside it.
///
/// This legacy model value is printable ASCII. The current renderer draws
/// the distinct vector `Status_Badge` from `ui::theme` instead of a font glyph.
#[must_use]
pub const fn status_symbol(status: CompletionStatus) -> &'static str {
    match status {
        CompletionStatus::NotStarted => "o",
        CompletionStatus::InProgress | CompletionStatus::Reopened => "~",
        CompletionStatus::Completed | CompletionStatus::Complete => "x",
        CompletionStatus::CompletedWithGaps | CompletionStatus::CompleteWithGaps => "!",
        CompletionStatus::NotCovered => "-",
        CompletionStatus::Blocked => "#",
    }
}

/// Display text for a JSON value without inventing structure.
#[must_use]
pub fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Marker availability helper for renderers that only need the status line.
#[must_use]
pub fn marker_status(marker: &ObservationAvailability<MarkerObservation>) -> String {
    marker.status_text().to_owned()
}

/// Returns a stable description of the current step for status messages.
#[must_use]
pub fn step_position(step: &ChecklistStep, number: usize, total: usize) -> String {
    format!("step {number}/{total}: {}", step.title)
}
fn source_values(entry: &SessionEntry, header: Option<&SessionHeader>) -> Vec<HeaderValue> {
    if let Some(metadata) = &entry.metadata {
        return vec![
            HeaderValue::new("Game_Build", &metadata.game_build),
            HeaderValue::new("nmspy", &metadata.nmspy),
            HeaderValue::new("pyMHF", &metadata.pymhf),
            HeaderValue::new(
                "Build_Mismatch",
                if metadata.build_mismatch { "yes" } else { "no" },
            ),
        ];
    }
    if let Some(header) = header {
        return [
            ("Game_Build", header.game_build.clone()),
            ("nmspy", header.nmspy.clone()),
            ("pyMHF", header.pymhf.clone()),
            (
                "Build_Mismatch",
                if header.build_mismatch {
                    "yes".to_owned()
                } else {
                    "no".to_owned()
                },
            ),
        ]
        .into_iter()
        .map(|(label, value)| {
            HeaderValue::new(label, value)
                .with_note("from Session_Header; session.json is unavailable")
        })
        .collect();
    }
    ["Game_Build", "nmspy", "pyMHF", "Build_Mismatch"]
        .into_iter()
        .map(|label| HeaderValue::new(label, "<unavailable>"))
        .collect()
}
