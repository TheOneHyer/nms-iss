//! Screenshot candidate discovery and time correlation for the Workbench.
//!
//! The Workbench watches `Screenshot_Source_Folders` read-only. This module is
//! the pure decision layer for the two questions the watcher asks:
//!
//! 1. Is a newly listed file a [`Screenshot_Candidate`] yet? It must have a
//!    supported image extension, have been absent when watching started, have
//!    been captured no earlier than 60 seconds before the session started, and
//!    have the same size and modification time in two consecutive listings.
//! 2. Which checklist step and observations should the `Screenshot_Tray`
//!    suggest? [`suggest_step`] follows the `Navigation_History` to the step that
//!    was current at the capture time, and [`suggest_observations`] returns
//!    every prompt-associated observation in the inclusive window from 120
//!    seconds before to 2 seconds after the capture time, newest first.
//!
//! The module performs no I/O, knows nothing about Windows, and never creates
//! an observation or a Marker. Callers supply the directory listings,
//! metadata, `Navigation_History`, and resolved observations.

use std::cmp::Ordering;
use std::collections::{BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::companion_checklist::ChecklistStep;
pub use crate::companion_checklist::ScreenshotPrompt;
use crate::companion_run::NavigationEntry;
use crate::companion_selector::ObservationReference;

/// Capture times earlier than this many milliseconds before session start
/// cannot become candidates.
pub const CAPTURE_BEFORE_SESSION_MS: u64 = 60_000;

/// Observation timestamps may be this many milliseconds before the capture.
pub const OBSERVATION_BEFORE_CAPTURE_MS: u64 = 120_000;

/// Observation timestamps may be this many milliseconds after the capture.
pub const OBSERVATION_AFTER_CAPTURE_MS: u64 = 2_000;

/// File extensions a `Screenshot_Candidate` may have.
pub const SCREENSHOT_EXTENSIONS: [&str; 3] = ["png", "jpg", "jpeg"];

/// File metadata supplied by one directory listing.
///
/// Capture and modification times are Unix milliseconds. A watcher normally
/// derives capture time from file creation time and falls back to modification
/// time when the platform cannot provide creation time; that choice belongs to
/// the caller.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateMeta {
    /// Name of the image file in the watched folder, without a directory.
    pub file_name: String,
    /// Capture time used for eligibility and correlation.
    pub capture_time_unix_ms: u64,
    /// File size in bytes.
    pub size: u64,
    /// Last modification time used for the stability comparison.
    pub modified_unix_ms: u64,
}

impl CandidateMeta {
    /// Creates metadata for one listed image file.
    #[must_use]
    pub fn new(
        file_name: impl Into<String>,
        capture_time_unix_ms: u64,
        size: u64,
        modified_unix_ms: u64,
    ) -> Self {
        Self {
            file_name: file_name.into(),
            capture_time_unix_ms,
            size,
            modified_unix_ms,
        }
    }

    /// The file name used for source metadata.
    #[must_use]
    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    /// Alias for the capture time.
    #[must_use]
    pub const fn capture_time(&self) -> u64 {
        self.capture_time_unix_ms
    }

    /// Alias for the modification time.
    #[must_use]
    pub const fn modified(&self) -> u64 {
        self.modified_unix_ms
    }

    /// True when the file name has a supported screenshot extension.
    #[must_use]
    pub fn has_supported_extension(&self) -> bool {
        has_supported_extension(&self.file_name)
    }
}

/// Why a listed file did not become a `Screenshot_Candidate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CandidateRejection {
    /// The file name does not end in `.png`, `.jpg`, or `.jpeg`.
    UnsupportedExtension,
    /// The file was already present when this folder started being watched.
    PresentAtWatchStart,
    /// Capture happened earlier than 60 seconds before session start.
    CapturedBeforeSessionWindow,
    /// No previous listing is available, so stability is not proven yet.
    AwaitingStability,
    /// Size or modification time differs from the previous listing.
    MetadataChanged,
}

impl CandidateRejection {
    /// Stable machine-readable reason label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnsupportedExtension => "unsupported-extension",
            Self::PresentAtWatchStart => "present-at-watch-start",
            Self::CapturedBeforeSessionWindow => "captured-before-session-window",
            Self::AwaitingStability => "awaiting-stability",
            Self::MetadataChanged => "metadata-changed",
        }
    }
}

impl std::fmt::Display for CandidateRejection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The eligibility state of one listed file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CandidateState {
    /// Every eligibility clause holds. The file may be offered in the tray.
    Eligible,
    /// Exactly one eligibility clause failed.
    Ineligible(CandidateRejection),
}

impl CandidateState {
    /// True only for [`Self::Eligible`].
    #[must_use]
    pub const fn is_candidate(self) -> bool {
        matches!(self, Self::Eligible)
    }

    /// Alias for [`Self::is_candidate`].
    #[must_use]
    pub const fn is_eligible(self) -> bool {
        self.is_candidate()
    }

    /// The failing clause, or `None` for an eligible file.
    #[must_use]
    pub const fn rejection(self) -> Option<CandidateRejection> {
        match self {
            Self::Eligible => None,
            Self::Ineligible(reason) => Some(reason),
        }
    }

    /// Stable state label for logs and tests.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Eligible => "eligible",
            Self::Ineligible(reason) => reason.as_str(),
        }
    }
}

impl std::fmt::Display for CandidateState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl From<CandidateRejection> for CandidateState {
    fn from(reason: CandidateRejection) -> Self {
        Self::Ineligible(reason)
    }
}

/// A file name in a watch-start snapshot.
///
/// Implemented for the string forms a directory lister may use and for
/// [`CandidateMeta`], so a watcher can retain either names only or complete
/// metadata for the baseline listing.
pub trait WatchStartEntry {
    /// File name this entry identifies.
    fn file_name(&self) -> &str;
}

impl WatchStartEntry for CandidateMeta {
    fn file_name(&self) -> &str {
        &self.file_name
    }
}

impl WatchStartEntry for String {
    fn file_name(&self) -> &str {
        self
    }
}

impl WatchStartEntry for str {
    fn file_name(&self) -> &str {
        self
    }
}

impl WatchStartEntry for &str {
    fn file_name(&self) -> &str {
        self
    }
}

/// A baseline listing consulted for the absence-at-watch-start rule.
pub trait WatchStart {
    /// True when `file_name` was present in the baseline listing.
    fn contains_file(&self, file_name: &str) -> bool;
}

impl<T: WatchStartEntry> WatchStart for [T] {
    fn contains_file(&self, file_name: &str) -> bool {
        self.iter()
            .any(|entry| file_name_eq(entry.file_name(), file_name))
    }
}

impl<T: WatchStartEntry, const N: usize> WatchStart for [T; N] {
    fn contains_file(&self, file_name: &str) -> bool {
        self.as_slice().contains_file(file_name)
    }
}

impl<T: WatchStartEntry> WatchStart for Vec<T> {
    fn contains_file(&self, file_name: &str) -> bool {
        self.as_slice().contains_file(file_name)
    }
}

impl<T: WatchStartEntry> WatchStart for BTreeSet<T> {
    fn contains_file(&self, file_name: &str) -> bool {
        self.iter()
            .any(|entry| file_name_eq(entry.file_name(), file_name))
    }
}

/// A step/prompt/observation combination offered by the `Screenshot_Tray`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suggestion {
    /// Suggested checklist step id.
    pub step_id: String,
    /// Suggested screenshot prompt id on that step.
    pub prompt_id: String,
    /// Matching game-produced observation.
    pub reference: ObservationReference,
}

impl Suggestion {
    /// The suggested observation reference.
    #[must_use]
    pub const fn observation(&self) -> &ObservationReference {
        &self.reference
    }
}

/// A time value that can be correlated with `Navigation_History` and log times.
///
/// Numeric implementations are Unix milliseconds. String implementations are
/// RFC 3339 timestamps, including an optional fractional second and `Z` or a
/// numeric offset. Invalid strings yield no correlation rather than a guessed
/// ordering.
pub trait CorrelationTime {
    /// Converts the value to nanoseconds since the Unix epoch.
    fn epoch_nanos(self) -> Option<i128>;
}

impl CorrelationTime for u64 {
    fn epoch_nanos(self) -> Option<i128> {
        Some(i128::from(self) * 1_000_000)
    }
}

impl CorrelationTime for i64 {
    fn epoch_nanos(self) -> Option<i128> {
        Some(i128::from(self) * 1_000_000)
    }
}

impl CorrelationTime for String {
    fn epoch_nanos(self) -> Option<i128> {
        parse_rfc3339_nanos(&self)
    }
}

impl CorrelationTime for &String {
    fn epoch_nanos(self) -> Option<i128> {
        parse_rfc3339_nanos(self)
    }
}

impl CorrelationTime for &str {
    fn epoch_nanos(self) -> Option<i128> {
        parse_rfc3339_nanos(self)
    }
}

macro_rules! correlation_time_for_ref {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl CorrelationTime for &$ty {
                fn epoch_nanos(self) -> Option<i128> {
                    (*self).epoch_nanos()
                }
            }
        )+
    };
}

correlation_time_for_ref!(u64, i64);

/// Applies the four candidate-eligibility clauses to `meta`.
///
/// `watch_start` is the file listing captured when watching of this folder
/// began. `previous` is the same file in the immediately preceding listing,
/// or `None` on its first sighting. The clauses are checked in requirement
/// order, so the returned rejection names the first failing one.
#[must_use]
pub fn is_candidate<W>(
    meta: &CandidateMeta,
    watch_start: &W,
    session_start_unix_ms: u64,
    previous: Option<&CandidateMeta>,
) -> CandidateState
where
    W: WatchStart + ?Sized,
{
    if !meta.has_supported_extension() {
        return CandidateRejection::UnsupportedExtension.into();
    }
    if watch_start.contains_file(&meta.file_name) {
        return CandidateRejection::PresentAtWatchStart.into();
    }
    if meta.capture_time_unix_ms < session_start_unix_ms.saturating_sub(CAPTURE_BEFORE_SESSION_MS) {
        return CandidateRejection::CapturedBeforeSessionWindow.into();
    }
    let Some(previous) = previous else {
        return CandidateRejection::AwaitingStability.into();
    };
    if !file_name_eq(&previous.file_name, &meta.file_name)
        || previous.size != meta.size
        || previous.modified_unix_ms != meta.modified_unix_ms
    {
        return CandidateRejection::MetadataChanged.into();
    }
    CandidateState::Eligible
}

/// Returns the step that was current at `capture_time`.
///
/// The latest `Navigation_History` entry at or before the capture time wins,
/// including an entry at exactly the capture time. Invalid or future entries
/// do not change the result. Returns `None` when the capture precedes every
/// usable entry.
#[must_use]
pub fn suggest_step(
    navigation_history: &[NavigationEntry],
    capture_time: impl CorrelationTime,
) -> Option<String> {
    let capture_nanos = capture_time.epoch_nanos()?;
    let mut current: Option<(i128, usize, &str)> = None;

    for (index, entry) in navigation_history.iter().enumerate() {
        let Some(at_nanos) = (&entry.at).epoch_nanos() else {
            continue;
        };
        if at_nanos > capture_nanos {
            continue;
        }
        let replace = match current {
            None => true,
            Some((current_nanos, current_index, _)) => {
                at_nanos > current_nanos || (at_nanos == current_nanos && index > current_index)
            }
        };
        if replace {
            current = Some((at_nanos, index, &entry.step_id));
        }
    }

    current.map(|(_, _, step_id)| step_id.to_owned())
}

/// Returns all prompt-associated observations in the capture-time window.
///
/// Every screenshot prompt of `step` is considered. An observation matches a
/// prompt when its selector equals the prompt's association and its latest
/// record timestamp lies in the inclusive window `[capture_time - 120 s,
/// capture_time + 2 s]`. Results are newest first; ties retain prompt and
/// observation order. The function returns every plausible combination, so
/// the caller can keep Attach disabled when more than one exists.
#[must_use]
pub fn suggest_observations(
    step: &ChecklistStep,
    observations: &[ObservationReference],
    capture_time: impl CorrelationTime,
) -> Vec<Suggestion> {
    let Some(capture_nanos) = capture_time.epoch_nanos() else {
        return Vec::new();
    };
    let earliest = capture_nanos - i128::from(OBSERVATION_BEFORE_CAPTURE_MS) * 1_000_000;
    let latest = capture_nanos + i128::from(OBSERVATION_AFTER_CAPTURE_MS) * 1_000_000;

    let mut matched: Vec<(i128, Suggestion)> = Vec::new();
    for prompt in &step.screenshots {
        for reference in observations {
            if reference.selector != prompt.association {
                continue;
            }
            let Some(observed_at) = latest_record_nanos(reference) else {
                continue;
            };
            if observed_at < earliest || observed_at > latest {
                continue;
            }
            matched.push((
                observed_at,
                Suggestion {
                    step_id: step.id.clone(),
                    prompt_id: prompt.id.clone(),
                    reference: reference.clone(),
                },
            ));
        }
    }

    matched.sort_by(|(left, _), (right, _)| right.cmp(left));
    matched
        .into_iter()
        .map(|(_, suggestion)| suggestion)
        .collect()
}

/// True when `left` and `right` are the same file name in a Windows folder.
#[must_use]
pub fn file_name_eq(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

/// True when the final extension is one of the supported image extensions.
#[must_use]
pub fn has_supported_extension(file_name: &str) -> bool {
    let Some(extension) = std::path::Path::new(file_name).extension() else {
        return false;
    };
    let extension = extension.to_string_lossy();
    SCREENSHOT_EXTENSIONS
        .iter()
        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
}

fn latest_record_nanos(reference: &ObservationReference) -> Option<i128> {
    reference
        .records
        .iter()
        .filter_map(|record| (&record.t).epoch_nanos())
        .max()
}

/// Parses the RFC 3339 shape emitted by Probe logs and the Workbench.
fn parse_rfc3339_nanos(value: &str) -> Option<i128> {
    let bytes = value.as_bytes();
    if bytes.len() < 20
        || bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || !matches!(bytes.get(10).copied(), Some(b'T' | b't' | b' '))
        || bytes.get(13) != Some(&b':')
        || bytes.get(16) != Some(&b':')
    {
        return None;
    }

    let year = parse_decimal(value.get(0..4)?)?;
    let month = parse_decimal(value.get(5..7)?)?;
    let day = parse_decimal(value.get(8..10)?)?;
    let hour = parse_decimal(value.get(11..13)?)?;
    let minute = parse_decimal(value.get(14..16)?)?;
    let second = parse_decimal(value.get(17..19)?)?;
    if !valid_date(year, month, day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let mut index = 19;
    let mut nanos = 0_u32;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == start {
            return None;
        }
        let fraction = value.get(start..index)?;
        let used = fraction.len().min(9);
        for digit in fraction.bytes().take(used) {
            nanos = nanos
                .checked_mul(10)?
                .checked_add(u32::from(digit - b'0'))?;
        }
        for _ in used..9 {
            nanos = nanos.checked_mul(10)?;
        }
    }

    let offset_seconds = match bytes.get(index).copied()? {
        b'Z' | b'z' => {
            index += 1;
            0_i64
        }
        sign @ (b'+' | b'-') => {
            if bytes.get(index + 3) != Some(&b':') {
                return None;
            }
            let offset_hour = parse_decimal(value.get(index + 1..index + 3)?)?;
            let offset_minute = parse_decimal(value.get(index + 4..index + 6)?)?;
            if offset_hour > 23 || offset_minute > 59 {
                return None;
            }
            index += 6;
            let magnitude = i64::from(offset_hour) * 3600 + i64::from(offset_minute) * 60;
            if sign == b'+' { magnitude } else { -magnitude }
        }
        _ => return None,
    };
    if index != bytes.len() {
        return None;
    }

    let days = days_from_civil(i64::from(year), month, day)?;
    let local_seconds = days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second))?;
    let epoch_seconds = local_seconds.checked_sub(offset_seconds)?;
    Some(i128::from(epoch_seconds) * 1_000_000_000 + i128::from(nanos))
}

fn parse_decimal(value: &str) -> Option<u32> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn valid_date(year: u32, month: u32, day: u32) -> bool {
    if !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    day <= days
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    let adjusted_year = year.checked_sub(i64::from(month <= 2))?;
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year.checked_sub(era.checked_mul(400)?)?;
    let month_prime = i64::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153_i64.checked_mul(month_prime)?.checked_add(2)? / 5)
        .checked_add(i64::from(day))?
        .checked_sub(1)?;
    let day_of_era = year_of_era
        .checked_mul(365)?
        .checked_add(year_of_era / 4)?
        .checked_sub(year_of_era / 100)?
        .checked_add(day_of_year)?;
    era.checked_mul(146_097)?
        .checked_add(day_of_era)?
        .checked_sub(719_468)
}

/// Orders two RFC 3339 timestamps, primarily for callers that need to display
/// or verify correlation order. Invalid timestamps sort before valid ones.
#[must_use]
pub fn compare_timestamps(left: &str, right: &str) -> Option<Ordering> {
    Some(parse_rfc3339_nanos(left)?.cmp(&parse_rfc3339_nanos(right)?))
}

/// Small queue helper used by tests and watcher implementations that need to
/// retain only the previous listing.
#[must_use]
pub fn previous_listing(
    previous: Option<&CandidateMeta>,
    current: &CandidateMeta,
) -> VecDeque<CandidateMeta> {
    let mut listing = VecDeque::with_capacity(1);
    if let Some(previous) = previous {
        listing.push_back(previous.clone());
    }
    if previous.is_some() {
        listing.push_back(current.clone());
    }
    listing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::companion_checklist::Phase;
    use crate::companion_selector::{MarkerReference, ObservationRecord};
    use std::collections::BTreeMap;

    fn meta(file_name: &str) -> CandidateMeta {
        CandidateMeta::new(file_name, 1_000_000, 42, 900_000)
    }

    fn reference(selector: &str, t: &str) -> ObservationReference {
        ObservationReference {
            session_id: "session-1".to_owned(),
            selector: selector.to_owned(),
            probe: "inventory_layout".to_owned(),
            kind: "observation".to_owned(),
            records: vec![ObservationRecord {
                seq: 7,
                line: 8,
                t: t.to_owned(),
                id: None,
                context: BTreeMap::new(),
            }],
            marker: None,
            layout_unverified: false,
        }
    }

    fn step() -> ChecklistStep {
        ChecklistStep {
            id: "capture".to_owned(),
            order: 100,
            phase: Phase::Procedure,
            title: "Capture".to_owned(),
            instruction: "Capture the grid.".to_owned(),
            next_action: "Attach the screenshot.".to_owned(),
            source: "docs/testing/probe-sessions.md#1-inventory_layout".to_owned(),
            expected: Vec::new(),
            required_markers: 0,
            observations: Vec::new(),
            fields: Vec::new(),
            screenshots: vec![ScreenshotPrompt {
                id: "grid".to_owned(),
                prompt: "Capture the grid.".to_owned(),
                association: "snapshot".to_owned(),
                required: false,
            }],
            cross_checks: Vec::new(),
            allow_not_covered: false,
        }
    }

    fn navigation() -> Vec<NavigationEntry> {
        vec![
            NavigationEntry::new("2026-12-06T15:00:00Z", "first"),
            NavigationEntry::new("2026-12-06T15:01:00Z", "second"),
            NavigationEntry::new("2026-12-06T15:02:00Z", "third"),
        ]
    }

    #[test]
    fn eligibility_accepts_supported_extensions_case_insensitively() {
        let baseline = ["old.png"];
        for name in ["shot.png", "shot.jpg", "shot.jpeg", "SHOT.PNG"] {
            let current = meta(name);
            assert_eq!(
                is_candidate(&current, &baseline, 1_000_000, Some(&current)),
                CandidateState::Eligible,
                "{name}"
            );
        }
        for name in ["shot.bmp", "shot.png.exe", "shot", "shot.jpeg "] {
            assert_eq!(
                is_candidate(&meta(name), &baseline, 1_000_000, Some(&meta(name))),
                CandidateState::Ineligible(CandidateRejection::UnsupportedExtension),
                "{name}"
            );
        }
    }

    #[test]
    fn eligibility_requires_absence_at_watch_start() {
        let current = meta("new.png");
        let baseline = ["old.png", "new.png"];
        assert_eq!(
            is_candidate(&current, &baseline, 1_000_000, Some(&current)),
            CandidateState::Ineligible(CandidateRejection::PresentAtWatchStart)
        );
        // Windows file names are case-insensitive.
        let baseline = ["NEW.PNG"];
        assert_eq!(
            is_candidate(&current, &baseline, 1_000_000, Some(&current)),
            CandidateState::Ineligible(CandidateRejection::PresentAtWatchStart)
        );
    }

    #[test]
    fn eligibility_enforces_the_capture_time_lower_bound_inclusively() {
        let baseline = ["old.png"];
        let session_start = 1_000_000;
        let exactly_sixty_seconds_before = meta("new.png");
        assert_eq!(
            is_candidate(
                &exactly_sixty_seconds_before,
                &baseline,
                session_start,
                Some(&exactly_sixty_seconds_before)
            ),
            CandidateState::Eligible
        );

        let mut one_ms_too_early = meta("new.png");
        one_ms_too_early.capture_time_unix_ms = session_start - 60_001;
        assert_eq!(
            is_candidate(
                &one_ms_too_early,
                &baseline,
                session_start,
                Some(&one_ms_too_early)
            ),
            CandidateState::Ineligible(CandidateRejection::CapturedBeforeSessionWindow)
        );
    }

    #[test]
    fn eligibility_requires_a_stable_previous_listing() {
        let baseline = ["old.png"];
        let current = meta("new.png");
        assert_eq!(
            is_candidate(&current, &baseline, 1_000_000, None),
            CandidateState::Ineligible(CandidateRejection::AwaitingStability)
        );

        let mut changed_size = current.clone();
        changed_size.size += 1;
        assert_eq!(
            is_candidate(&current, &baseline, 1_000_000, Some(&changed_size)),
            CandidateState::Ineligible(CandidateRejection::MetadataChanged)
        );

        let mut changed_mtime = current.clone();
        changed_mtime.modified_unix_ms += 1;
        assert_eq!(
            is_candidate(&current, &baseline, 1_000_000, Some(&changed_mtime)),
            CandidateState::Ineligible(CandidateRejection::MetadataChanged)
        );

        let mut different_file = current.clone();
        different_file.file_name = "other.png".to_owned();
        assert_eq!(
            is_candidate(&current, &baseline, 1_000_000, Some(&different_file)),
            CandidateState::Ineligible(CandidateRejection::MetadataChanged)
        );
    }

    #[test]
    fn suggested_step_uses_the_step_current_at_capture_time() {
        let history = navigation();
        assert_eq!(
            suggest_step(&history, "2026-12-06T15:00:30Z").as_deref(),
            Some("first")
        );
        assert_eq!(
            suggest_step(&history, "2026-12-06T15:01:00Z").as_deref(),
            Some("second")
        );
        assert_eq!(
            suggest_step(&history, "2026-12-06T15:05:00Z").as_deref(),
            Some("third")
        );
        assert_eq!(suggest_step(&history, "2026-12-06T14:59:59Z"), None);
    }

    #[test]
    fn suggested_step_supports_offsets_and_unix_milliseconds() {
        let history = navigation();
        assert_eq!(
            suggest_step(&history, "2026-12-06T16:00:30+01:00").as_deref(),
            Some("first")
        );
        let capture_ms = 1_796_569_230_000_u64; // 2026-12-06T15:00:30Z
        assert_eq!(suggest_step(&history, capture_ms).as_deref(), Some("first"));
        assert_eq!(suggest_step(&history, "not a timestamp"), None);
    }

    #[test]
    fn suggested_observations_include_the_inclusive_window_newest_first() {
        let step = step();
        let capture = "2026-12-06T15:02:00Z";
        let observations = vec![
            reference("snapshot", "2026-12-06T15:00:00Z"),
            reference("snapshot", "2026-12-06T15:02:02Z"),
            reference("snapshot", "2026-12-06T15:00:59.999Z"),
            reference("other", "2026-12-06T15:02:01Z"),
            reference("snapshot", "2026-12-06T15:02:02.001Z"),
            reference("snapshot", "2026-12-06T14:59:59.999Z"),
        ];
        let suggestions = suggest_observations(&step, &observations, capture);
        let timestamps: Vec<&str> = suggestions
            .iter()
            .map(|suggestion| suggestion.reference.records[0].t.as_str())
            .collect();
        assert_eq!(
            timestamps,
            vec![
                "2026-12-06T15:02:02Z",
                "2026-12-06T15:00:59.999Z",
                "2026-12-06T15:00:00Z"
            ]
        );
        assert!(suggestions.iter().all(|suggestion| {
            suggestion.step_id == "capture" && suggestion.prompt_id == "grid"
        }));
    }

    #[test]
    fn suggested_observations_keep_multiple_prompts_and_observations_ambiguous() {
        let mut base_step = step();
        base_step.screenshots.push(ScreenshotPrompt {
            id: "second-view".to_owned(),
            prompt: "Capture another view.".to_owned(),
            association: "snapshot".to_owned(),
            required: false,
        });
        let capture = "2026-12-06T15:02:00Z";
        let observations = vec![reference("snapshot", "2026-12-06T15:01:30Z")];
        let suggestions = suggest_observations(&base_step, &observations, capture);
        assert_eq!(suggestions.len(), 2);
        assert_eq!(suggestions[0].prompt_id, "grid");
        assert_eq!(suggestions[1].prompt_id, "second-view");

        // A different prompt association is a separate candidate.
        let mut marker_step = step();
        marker_step.screenshots[0].association = "marker".to_owned();
        let mut marker = reference("marker", "2026-12-06T15:01:00Z");
        marker.kind = "marker".to_owned();
        marker.marker = Some(MarkerReference::new(6, 7, 1));
        let both = suggest_observations(
            &marker_step,
            &[marker, reference("snapshot", "2026-12-06T15:01:30Z")],
            capture,
        );
        assert_eq!(both.len(), 1);
        assert_eq!(both[0].reference.kind, "marker");
    }

    #[test]
    fn candidate_meta_uses_creation_or_modification_time_from_the_caller() {
        let from_creation = CandidateMeta::new("capture.jpg", 10_000, 100, 9_000);
        assert_eq!(from_creation.capture_time(), 10_000);
        assert_eq!(from_creation.modified(), 9_000);
        assert!(from_creation.has_supported_extension());
        assert_eq!(
            is_candidate(
                &from_creation,
                &["other.png".to_owned()],
                10_000,
                Some(&from_creation)
            ),
            CandidateState::Eligible
        );
    }
}
