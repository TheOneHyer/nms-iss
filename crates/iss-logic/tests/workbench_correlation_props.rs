// Feature: probe-workbench, Property 7: Screenshot correlation
//! Property 7: Screenshot correlation.
//!
//! **Validates: Requirements 15.2, 15.3, 15.4, 15.5**
//!
//! Generated `Navigation_History` entries are spread around the capture time,
//! including invalid timestamps, future entries, and ties. The suggested step
//! must be the latest entry at or before the capture time, with the later
//! history index winning a tie. Generated screenshot prompts and observations
//! place record timestamps on and around the inclusive 120-second and
//! 2-second window boundaries. Observation selection must include exactly the
//! prompt-associated observations in that window, return them newest first,
//! and preserve every plausible prompt/observation combination rather than
//! collapsing an ambiguous tray choice to one automatic selection.

use std::collections::BTreeMap;

use iss_logic::companion_checklist::{ChecklistStep, Phase, ScreenshotPrompt};
use iss_logic::companion_run::NavigationEntry;
use iss_logic::companion_selector::{ObservationRecord, ObservationReference};
use iss_logic::workbench_screenshot::{Suggestion, suggest_observations, suggest_step};
use proptest::prelude::*;

const CASES: u32 = 256;
const DATE: &str = "2026-12-08";
const BASE_MS: u64 = 10 * 60 * 60 * 1000;
const BEFORE_CAPTURE_MS: i64 = 120_000;
const AFTER_CAPTURE_MS: i64 = 2_000;
const RELATIVE_TIMES: [i64; 15] = [
    -600_000, -300_000, -120_001, -120_000, -119_999, -2_001, -2_000, -1_999, 0, 1_999, 2_000,
    2_001, 120_000, 300_000, 600_000,
];

#[derive(Debug, Clone)]
enum RelativeTime {
    Valid(i64),
    Invalid(&'static str),
}

impl RelativeTime {
    fn milliseconds(&self) -> Option<i64> {
        match self {
            Self::Valid(milliseconds) => Some(*milliseconds),
            Self::Invalid(_) => None,
        }
    }

    fn render(&self, capture_unix_ms: u64) -> String {
        match self {
            Self::Valid(milliseconds) => {
                format_utc(capture_unix_ms.saturating_add_signed(*milliseconds))
            }
            Self::Invalid(text) => (*text).to_owned(),
        }
    }
}

#[derive(Debug, Clone)]
struct GeneratedNav {
    at: RelativeTime,
    step_id: String,
}

#[derive(Debug, Clone)]
struct GeneratedObservation {
    selector: String,
    times: Vec<RelativeTime>,
}

impl GeneratedObservation {
    fn latest_relative_ms(&self) -> Option<i64> {
        self.times
            .iter()
            .filter_map(RelativeTime::milliseconds)
            .max()
    }

    fn reference(&self, index: usize, capture_unix_ms: u64) -> ObservationReference {
        let sequence = u64::try_from(index).unwrap_or(u64::MAX);
        ObservationReference {
            session_id: "session-property-7".to_owned(),
            selector: self.selector.clone(),
            probe: "inventory_layout".to_owned(),
            kind: "observation".to_owned(),
            records: self
                .times
                .iter()
                .enumerate()
                .map(|(record_index, time)| ObservationRecord {
                    seq: sequence,
                    line: record_index + 1,
                    t: time.render(capture_unix_ms),
                    id: None,
                    context: BTreeMap::new(),
                })
                .collect(),
            marker: None,
            layout_unverified: false,
        }
    }
}

fn format_utc(unix_ms: u64) -> String {
    let hour = unix_ms / 3_600_000;
    let minute = (unix_ms / 60_000) % 60;
    let second = (unix_ms / 1_000) % 60;
    let millis = unix_ms % 1_000;
    format!("{DATE}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

fn relative_time() -> impl Strategy<Value = RelativeTime> {
    let valid = prop_oneof![
        8 => prop::sample::select(RELATIVE_TIMES.to_vec()).prop_map(RelativeTime::Valid),
        4 => (-600_000_i64..=600_000).prop_map(RelativeTime::Valid),
    ];
    let invalid = prop::sample::select(vec![
        "not-a-time",
        "",
        "2026-13-01T00:00:00Z",
        "2026-12-08T10:00:00",
        "2026-12-08T10:00:00+99:00",
        "2026-02-30T10:00:00Z",
    ])
    .prop_map(RelativeTime::Invalid);
    prop_oneof![8 => valid, 1 => invalid]
}

fn navigation_entry() -> impl Strategy<Value = GeneratedNav> {
    (
        relative_time(),
        prop::sample::select(vec!["first", "second", "third", "fourth"]),
    )
        .prop_map(|(at, step_id)| GeneratedNav {
            at,
            step_id: step_id.to_owned(),
        })
}

fn observation() -> impl Strategy<Value = GeneratedObservation> {
    (
        prop::sample::select(vec!["snapshot", "marker", "other", "unrelated"]),
        prop::collection::vec(relative_time(), 1..4),
    )
        .prop_map(|(selector, times)| GeneratedObservation {
            selector: selector.to_owned(),
            times,
        })
}

fn prompt_association() -> impl Strategy<Value = String> {
    prop::sample::select(vec!["snapshot", "marker", "other"]).prop_map(str::to_owned)
}

fn capture_offset_ms() -> impl Strategy<Value = i64> {
    prop_oneof![
        4 => prop::sample::select(vec![-600_000, -120_000, -2_000, 0, 2_000, 600_000]),
        2 => -600_000_i64..=600_000,
    ]
}

fn model_step(entries: &[GeneratedNav]) -> Option<String> {
    let mut current: Option<(i64, usize, &str)> = None;
    for (index, entry) in entries.iter().enumerate() {
        let Some(at) = entry.at.milliseconds() else {
            continue;
        };
        if at > 0 {
            continue;
        }
        let replace = match current {
            None => true,
            Some((current_at, current_index, _)) => {
                at > current_at || (at == current_at && index > current_index)
            }
        };
        if replace {
            current = Some((at, index, &entry.step_id));
        }
    }
    current.map(|(_, _, step_id)| step_id.to_owned())
}

fn model_observations(
    step_id: &str,
    prompts: &[ScreenshotPrompt],
    observations: &[GeneratedObservation],
    capture_unix_ms: u64,
) -> Vec<Suggestion> {
    let mut matched: Vec<(i64, Suggestion)> = Vec::new();
    for prompt in prompts {
        for (index, observation) in observations.iter().enumerate() {
            if observation.selector != prompt.association {
                continue;
            }
            let Some(observed_at) = observation.latest_relative_ms() else {
                continue;
            };
            if !(-BEFORE_CAPTURE_MS..=AFTER_CAPTURE_MS).contains(&observed_at) {
                continue;
            }
            matched.push((
                observed_at,
                Suggestion {
                    step_id: step_id.to_owned(),
                    prompt_id: prompt.id.clone(),
                    reference: observation.reference(index, capture_unix_ms),
                },
            ));
        }
    }
    matched.sort_by_key(|(observed_at, _)| std::cmp::Reverse(*observed_at));
    matched
        .into_iter()
        .map(|(_, suggestion)| suggestion)
        .collect()
}

fn checklist_step(prompts: Vec<ScreenshotPrompt>) -> ChecklistStep {
    ChecklistStep {
        id: "capture-step".to_owned(),
        order: 100,
        phase: Phase::Procedure,
        title: "Capture".to_owned(),
        instruction: "Capture the observation.".to_owned(),
        next_action: "Attach the screenshot.".to_owned(),
        source: "docs/testing/probe-sessions.md#1-inventory_layout".to_owned(),
        expected: Vec::new(),
        required_markers: 0,
        observations: Vec::new(),
        fields: Vec::new(),
        screenshots: prompts,
        cross_checks: Vec::new(),
        allow_not_covered: false,
    }
}

fn latest_relative_by_sequence(observations: &[GeneratedObservation]) -> BTreeMap<u64, i64> {
    observations
        .iter()
        .enumerate()
        .filter_map(|(index, observation)| {
            let sequence = u64::try_from(index).unwrap_or(u64::MAX);
            observation
                .latest_relative_ms()
                .map(|latest| (sequence, latest))
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 15.2, 15.3, 15.4, 15.5**
    #[test]
    fn correlation_uses_capture_time_and_preserves_ambiguity(
        entries in prop::collection::vec(navigation_entry(), 0..9),
        capture_offset in capture_offset_ms(),
        associations in prop::collection::vec(prompt_association(), 0..4),
        observations in prop::collection::vec(observation(), 0..8),
    ) {
        let capture_ms = BASE_MS.saturating_add_signed(capture_offset);
        let capture_time = format_utc(capture_ms);
        let history: Vec<NavigationEntry> = entries
            .iter()
            .map(|entry| NavigationEntry::new(entry.at.render(capture_ms), entry.step_id.clone()))
            .collect();

        // Requirement 15.2: the step current at the capture time. The model
        // uses the generated relative times directly, so it does not depend on
        // the implementation's RFC 3339 parser to know the expected ordering.
        let actual_step = suggest_step(&history, capture_time.as_str());
        let expected_step = model_step(&entries);
        prop_assert_eq!(&actual_step, &expected_step);

        let prompts: Vec<ScreenshotPrompt> = associations
            .iter()
            .enumerate()
            .map(|(index, association)| ScreenshotPrompt {
                id: format!("prompt-{index}"),
                prompt: format!("Capture prompt {index}."),
                association: association.clone(),
                required: false,
            })
            .collect();
        let step = checklist_step(prompts.clone());
        let references: Vec<ObservationReference> = observations
            .iter()
            .enumerate()
            .map(|(index, observation)| observation.reference(index, capture_ms))
            .collect();

        let actual = suggest_observations(&step, &references, capture_time.as_str());
        let expected = model_observations(&step.id, &prompts, &observations, capture_ms);

        // Requirement 15.3: every prompt-associated observation whose latest
        // record timestamp is in the inclusive [capture-120s, capture+2s]
        // window, newest first. The exact comparison also checks that no
        // observation or prompt combination is invented or dropped.
        prop_assert_eq!(&actual, &expected);

        let latest_by_sequence = latest_relative_by_sequence(&observations);
        for suggestion in &actual {
            prop_assert_eq!(&suggestion.step_id, &step.id);
            let prompt_matches = prompts.iter().any(|prompt| {
                prompt.id == suggestion.prompt_id
                    && prompt.association == suggestion.reference.selector
            });
            prop_assert!(prompt_matches);
            let sequence = suggestion
                .reference
                .records
                .first()
                .map(|record| record.seq)
                .expect("generated observations have records");
            let latest = latest_by_sequence
                .get(&sequence)
                .expect("matched observation has a valid record time");
            prop_assert!((-BEFORE_CAPTURE_MS..=AFTER_CAPTURE_MS).contains(latest));
        }
        for pair in actual.windows(2) {
            let left = pair[0]
                .reference
                .records
                .first()
                .and_then(|record| latest_by_sequence.get(&record.seq))
                .expect("matched observation has a valid record time");
            let right = pair[1]
                .reference
                .records
                .first()
                .and_then(|record| latest_by_sequence.get(&record.seq))
                .expect("matched observation has a valid record time");
            prop_assert!(left >= right, "results are newest first");
        }

        // Requirements 15.4 and 15.5: one plausible combination is the only
        // case the tray may preselect. More than one stays ambiguous, so the
        // caller must keep Attach disabled until the user chooses.
        let plausible = expected.len();
        prop_assert!(plausible <= prompts.len().saturating_mul(observations.len()));
        prop_assert_eq!(actual.len(), plausible);
        if plausible == 0 {
            prop_assert!(actual.is_empty());
        } else {
            match plausible {
                1 => prop_assert_eq!(actual.len(), 1),
                _ => prop_assert!(actual.len() > 1, "ambiguity must not be auto-selected"),
            }
        }
    }
}
