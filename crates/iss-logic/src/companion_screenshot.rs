//! Pure screenshot evidence planning for the external Companion.
//!
//! The Companion accepts images only from an explicit user paste or an
//! explicitly requested file picker. This module decides the durable shape of
//! that evidence without performing I/O: the collision-resistant destination
//! name, the `Session_Directory`-relative reference, the step and
//! `Observation_Reference` association, the source/import metadata, and the
//! retry naming. Clipboard access, file selection, image decoding, and the
//! actual copy/encode belong to `iss-companion`.
//!
//! Destination names have the form
//! `yyyyMMddTHHmmss.fffZ-<run-id>-<counter>-<safe-stem>.<ext>`. The UTC stamp
//! and counter come from injected values, so identical inputs produce
//! identical names and a retry can advance only the counter. The safe stem is
//! a short lowercase ASCII slug derived from the source file name, or
//! `clipboard` for an explicit clipboard paste.

use std::fmt;

use crate::companion_path::validate_session_id;
use crate::companion_run::{
    ObservationReference, ScreenshotEvidence, ScreenshotFailure, ScreenshotFormat,
};

/// Directory beneath a Companion run directory that holds screenshot evidence.
pub const SCREENSHOT_DIRECTORY: &str = "screenshots";
/// Directory beneath the `Session_Directory` that holds Companion runs.
pub const COMPANION_DIRECTORY: &str = "companion";
/// Source label used for an explicitly pasted clipboard image.
pub const CLIPBOARD_SOURCE: &str = "clipboard";
/// Fallback slug when a source file name has no ASCII alphanumeric character.
pub const DEFAULT_SAFE_STEM: &str = "image";
/// Maximum length of the ASCII slug in a screenshot name.
pub const MAX_SAFE_STEM_CHARS: usize = 32;
/// Maximum exclusive-create attempts an import may make before failing.
pub const MAX_SCREENSHOT_NAME_ATTEMPTS: u64 = 128;

/// Where an explicitly supplied screenshot came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenshotSource {
    /// Image data explicitly pasted from the clipboard.
    Clipboard,
    /// A file explicitly selected through the user-invoked picker.
    File {
        /// Source file name, as reported by the picker.
        file_name: String,
        /// Source modification time when the app could read it.
        modified_at: Option<String>,
    },
}

impl ScreenshotSource {
    /// An explicit clipboard paste.
    #[must_use]
    pub const fn clipboard() -> Self {
        Self::Clipboard
    }

    /// A user-selected file.
    ///
    /// `file_name` must be non-empty. `modified_at` is optional metadata; it is
    /// never written back to the original file.
    pub fn file(
        file_name: impl Into<String>,
        modified_at: Option<String>,
    ) -> Result<Self, ScreenshotPlanError> {
        let file_name = file_name.into();
        if file_name.trim().is_empty() {
            return Err(ScreenshotPlanError::EmptySourceFileName);
        }
        Ok(Self::File {
            file_name,
            modified_at: modified_at.filter(|value| !value.trim().is_empty()),
        })
    }

    /// True only for an explicit clipboard paste.
    #[must_use]
    pub const fn is_clipboard(&self) -> bool {
        matches!(self, Self::Clipboard)
    }

    /// The durable source label: the file name, or `clipboard`.
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::Clipboard => CLIPBOARD_SOURCE,
            Self::File { file_name, .. } => file_name,
        }
    }

    /// Source file name, or `None` for a clipboard paste.
    #[must_use]
    pub fn file_name(&self) -> Option<&str> {
        match self {
            Self::Clipboard => None,
            Self::File { file_name, .. } => Some(file_name),
        }
    }

    /// Source modification time when available.
    #[must_use]
    pub fn modified_at(&self) -> Option<&str> {
        match self {
            Self::Clipboard => None,
            Self::File { modified_at, .. } => modified_at.as_deref(),
        }
    }

    /// The ASCII slug used in the destination name.
    #[must_use]
    pub fn safe_stem(&self) -> String {
        match self {
            Self::Clipboard => CLIPBOARD_SOURCE.to_owned(),
            Self::File { file_name, .. } => safe_stem(file_name),
        }
    }
}

/// Why a screenshot plan could not be created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenshotPlanError {
    /// The generated run id was empty.
    EmptyRunId,
    /// The run id was not one safe path component.
    InvalidRunId {
        /// Reason reported by session-component validation.
        reason: String,
    },
    /// No checklist step was supplied.
    EmptyStepId,
    /// No existing Marker or `Probe_Snapshot` observation was supplied.
    MissingObservationReference,
    /// The import timestamp was empty.
    EmptyImportTime,
    /// A file source had no usable file name.
    EmptySourceFileName,
    /// The counter cannot advance beyond `u64::MAX`.
    CounterExhausted,
    /// A retry must advance the collision counter.
    CounterNotAdvanced {
        /// Counter used by the current plan.
        previous: u64,
        /// Counter requested for the retry.
        requested: u64,
    },
}

impl ScreenshotPlanError {
    /// Stable, machine-readable error label.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::EmptyRunId => "empty-run-id",
            Self::InvalidRunId { .. } => "invalid-run-id",
            Self::EmptyStepId => "missing-step",
            Self::MissingObservationReference => "missing-observation-reference",
            Self::EmptyImportTime => "missing-import-time",
            Self::EmptySourceFileName => "empty-source-file-name",
            Self::CounterExhausted => "counter-exhausted",
            Self::CounterNotAdvanced { .. } => "counter-not-advanced",
        }
    }
}

impl fmt::Display for ScreenshotPlanError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyRunId => formatter.write_str("the Companion run id is empty"),
            Self::InvalidRunId { reason } => {
                write!(
                    formatter,
                    "the Companion run id is not a safe path component: {reason}"
                )
            }
            Self::EmptyStepId => {
                formatter.write_str("a screenshot requires a Checklist_Step before saving")
            }
            Self::MissingObservationReference => formatter.write_str(
                "a screenshot requires an existing Marker or Probe_Snapshot Observation_Reference",
            ),
            Self::EmptyImportTime => formatter.write_str("the screenshot import time is empty"),
            Self::EmptySourceFileName => {
                formatter.write_str("the selected screenshot source has no file name")
            }
            Self::CounterExhausted => {
                formatter.write_str("no further collision-resistant screenshot name is available")
            }
            Self::CounterNotAdvanced {
                previous,
                requested,
            } => write!(
                formatter,
                "retry counter {requested} must be greater than the current counter {previous}"
            ),
        }
    }
}

impl std::error::Error for ScreenshotPlanError {}

/// The checklist step and observation a screenshot explains.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenshotAssociation {
    step_id: String,
    reference: ObservationReference,
    prompt_id: Option<String>,
    caption: Option<String>,
}

impl ScreenshotAssociation {
    /// Associates an image with a checklist step and an existing observation.
    pub fn new(
        step_id: impl Into<String>,
        reference: ObservationReference,
    ) -> Result<Self, ScreenshotPlanError> {
        let step_id = step_id.into();
        if step_id.trim().is_empty() {
            return Err(ScreenshotPlanError::EmptyStepId);
        }
        if reference.records.is_empty() {
            return Err(ScreenshotPlanError::MissingObservationReference);
        }
        Ok(Self {
            step_id,
            reference,
            prompt_id: None,
            caption: None,
        })
    }

    /// Records the checklist screenshot prompt that requested the image.
    #[must_use]
    pub fn with_prompt(mut self, prompt_id: impl Into<String>) -> Self {
        self.prompt_id = non_empty(prompt_id.into());
        self
    }

    /// Records the optional user caption.
    #[must_use]
    pub fn with_caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = non_empty(caption.into());
        self
    }

    /// Stable checklist step id.
    #[must_use]
    pub fn step_id(&self) -> &str {
        &self.step_id
    }

    /// Existing Marker or `Probe_Snapshot` reference.
    #[must_use]
    pub const fn reference(&self) -> &ObservationReference {
        &self.reference
    }

    /// Checklist screenshot prompt id, when the image came from a prompt.
    #[must_use]
    pub fn prompt_id(&self) -> Option<&str> {
        self.prompt_id.as_deref()
    }

    /// Optional user caption.
    #[must_use]
    pub fn caption(&self) -> Option<&str> {
        self.caption.as_deref()
    }
}

/// Source/import metadata retained with a saved screenshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenshotImportMetadata {
    /// Explicit clipboard or file source.
    pub source: ScreenshotSource,
    /// RFC 3339 import time supplied by the caller.
    pub imported_at: String,
    /// Saved evidence byte length.
    pub byte_length: u64,
    /// Validated saved image format.
    pub format: ScreenshotFormat,
}

/// A collision-resistant screenshot destination name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScreenshotName {
    stamp: String,
    run_id: String,
    counter: u64,
    safe_stem: String,
    extension: String,
}

impl ScreenshotName {
    fn from_parts(
        clock_unix_ms: u64,
        run_id: &str,
        counter: u64,
        safe_stem: &str,
        format: ScreenshotFormat,
    ) -> Self {
        Self {
            stamp: format_screenshot_stamp(clock_unix_ms),
            run_id: run_id.to_owned(),
            counter,
            safe_stem: safe_stem.to_owned(),
            extension: format.extension().to_owned(),
        }
    }

    /// UTC `yyyyMMddTHHmmss.fffZ` stamp.
    #[must_use]
    pub fn stamp(&self) -> &str {
        &self.stamp
    }

    /// Companion run id embedded in the name.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Monotonic collision counter embedded in the name.
    #[must_use]
    pub const fn counter(&self) -> u64 {
        self.counter
    }

    /// Sanitized ASCII source slug embedded in the name.
    #[must_use]
    pub fn safe_stem(&self) -> &str {
        &self.safe_stem
    }

    /// Canonical file extension (`png` or `jpg`).
    #[must_use]
    pub fn extension(&self) -> &str {
        &self.extension
    }

    /// `yyyyMMddTHHmmss.fffZ-<run-id>-<counter>-<safe-stem>.<ext>`.
    #[must_use]
    pub fn file_name(&self) -> String {
        format!(
            "{}-{}-{}-{}.{}",
            self.stamp, self.run_id, self.counter, self.safe_stem, self.extension
        )
    }

    /// `Session_Directory`-relative reference:
    /// `companion/<run-id>/screenshots/<name>`.
    #[must_use]
    pub fn relative_path(&self) -> String {
        format!(
            "{COMPANION_DIRECTORY}/{}/{SCREENSHOT_DIRECTORY}/{}",
            self.run_id,
            self.file_name()
        )
    }
}

/// Pure screenshot plan: name, location, association, and metadata.
///
/// A plan is created only after the user supplied an image source and the
/// caller selected an existing Marker or `Probe_Snapshot` observation. It does
/// not read the source, decode an image, or write a file. Callers turn a plan
/// into a [`ScreenshotEvidence`] after a successful copy/encode, or into a
/// [`ScreenshotFailure`] when the import fails. A retry keeps the same
/// association and advances only the collision counter.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenshotPlan {
    run_id: String,
    counter: u64,
    clock_unix_ms: u64,
    imported_at: String,
    source: ScreenshotSource,
    association: ScreenshotAssociation,
    format: ScreenshotFormat,
}

impl ScreenshotPlan {
    /// Creates a plan from injected clock/counter values and an existing
    /// observation.
    pub fn new(
        run_id: impl Into<String>,
        counter: u64,
        clock_unix_ms: u64,
        imported_at: impl Into<String>,
        source: ScreenshotSource,
        association: ScreenshotAssociation,
        format: ScreenshotFormat,
    ) -> Result<Self, ScreenshotPlanError> {
        let run_id = run_id.into();
        if run_id.is_empty() {
            return Err(ScreenshotPlanError::EmptyRunId);
        }
        if let Err(error) = validate_session_id(&run_id) {
            return Err(ScreenshotPlanError::InvalidRunId {
                reason: error.reason().to_owned(),
            });
        }
        let imported_at = imported_at.into();
        if imported_at.trim().is_empty() {
            return Err(ScreenshotPlanError::EmptyImportTime);
        }
        Ok(Self {
            run_id,
            counter,
            clock_unix_ms,
            imported_at,
            source,
            association,
            format,
        })
    }

    /// Companion run id.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Current collision counter.
    #[must_use]
    pub const fn counter(&self) -> u64 {
        self.counter
    }

    /// Injected UTC clock value used for the name.
    #[must_use]
    pub const fn clock_unix_ms(&self) -> u64 {
        self.clock_unix_ms
    }

    /// RFC 3339 import time.
    #[must_use]
    pub fn imported_at(&self) -> &str {
        &self.imported_at
    }

    /// Explicit image source.
    #[must_use]
    pub const fn source(&self) -> &ScreenshotSource {
        &self.source
    }

    /// `Step/Observation_Reference` association.
    #[must_use]
    pub const fn association(&self) -> &ScreenshotAssociation {
        &self.association
    }

    /// Validated image format.
    #[must_use]
    pub const fn format(&self) -> ScreenshotFormat {
        self.format
    }

    /// Destination name for the current counter.
    #[must_use]
    pub fn name(&self) -> ScreenshotName {
        self.name_with_counter(self.counter)
    }

    /// `Session_Directory`-relative evidence reference for the current
    /// counter.
    #[must_use]
    pub fn relative_path(&self) -> String {
        self.name().relative_path()
    }

    /// Destination name for a retry counter without changing this plan.
    pub fn retry_name(&self, next_counter: u64) -> Result<ScreenshotName, ScreenshotPlanError> {
        self.require_next_counter(next_counter)?;
        Ok(self.name_with_counter(next_counter))
    }

    /// Returns a new plan with an advanced collision counter and the same
    /// source, association, and import metadata.
    pub fn retry(&self, next_counter: u64) -> Result<Self, ScreenshotPlanError> {
        self.require_next_counter(next_counter)?;
        let mut retry = self.clone();
        retry.counter = next_counter;
        Ok(retry)
    }

    /// Returns a retry plan using the next counter.
    pub fn next_retry(&self) -> Result<Self, ScreenshotPlanError> {
        let next_counter = self
            .counter
            .checked_add(1)
            .ok_or(ScreenshotPlanError::CounterExhausted)?;
        self.retry(next_counter)
    }

    /// Source/import metadata for the saved evidence.
    #[must_use]
    pub fn import_metadata(&self, byte_length: u64) -> ScreenshotImportMetadata {
        ScreenshotImportMetadata {
            source: self.source.clone(),
            imported_at: self.imported_at.clone(),
            byte_length,
            format: self.format,
        }
    }

    /// Builds durable evidence after a successful copy/encode.
    ///
    /// The caller supplies the stable evidence id and the saved byte length.
    /// No field points at or modifies the original source file.
    #[must_use]
    pub fn evidence(&self, id: impl Into<String>, byte_length: u64) -> ScreenshotEvidence {
        let mut evidence = ScreenshotEvidence::new(
            id.into(),
            self.relative_path(),
            self.imported_at.clone(),
            byte_length,
            self.format,
        );
        evidence.prompt_id.clone_from(&self.association.prompt_id);
        evidence.reference = Some(self.association.reference.clone());
        evidence.caption.clone_from(&self.association.caption);
        self.source.label().clone_into(&mut evidence.source);
        evidence.source_modified_at = self.source.modified_at().map(str::to_owned);
        evidence
    }

    /// Builds a failure outcome at the plan's import time.
    ///
    /// A failure never contains a successful relative path; it retains the
    /// prompt and intended observation so the gap stays actionable.
    #[must_use]
    pub fn failure(&self, id: impl Into<String>, reason: impl Into<String>) -> ScreenshotFailure {
        self.failure_at(id, self.imported_at.clone(), reason)
    }

    /// Builds a failure outcome at an explicit failure time.
    #[must_use]
    pub fn failure_at(
        &self,
        id: impl Into<String>,
        at: impl Into<String>,
        reason: impl Into<String>,
    ) -> ScreenshotFailure {
        let mut failure = ScreenshotFailure::new(id, at, reason);
        failure.prompt_id.clone_from(&self.association.prompt_id);
        failure.reference = Some(self.association.reference.clone());
        failure
    }

    fn name_with_counter(&self, counter: u64) -> ScreenshotName {
        ScreenshotName::from_parts(
            self.clock_unix_ms,
            &self.run_id,
            counter,
            &self.source.safe_stem(),
            self.format,
        )
    }

    fn require_next_counter(&self, next_counter: u64) -> Result<(), ScreenshotPlanError> {
        if next_counter <= self.counter {
            return Err(ScreenshotPlanError::CounterNotAdvanced {
                previous: self.counter,
                requested: next_counter,
            });
        }
        Ok(())
    }
}

/// Formats the UTC name stamp `yyyyMMddTHHmmss.fffZ` from Unix milliseconds.
#[must_use]
pub fn format_screenshot_stamp(unix_ms: u64) -> String {
    let seconds = i64::try_from(unix_ms / 1_000).unwrap_or(i64::MAX);
    let milliseconds = u32::try_from(unix_ms % 1_000).unwrap_or(0);
    let days = seconds.div_euclid(86_400);
    let second_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = second_of_day / 3_600;
    let minute = (second_of_day % 3_600) / 60;
    let second = second_of_day % 60;
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}.{milliseconds:03}Z")
}

/// Builds the short lowercase ASCII slug used in a screenshot name.
///
/// Path separators are treated as boundaries, one extension is removed, runs
/// of non-ASCII-alphanumeric characters become `-`, and the result is capped
/// at [`MAX_SAFE_STEM_CHARS`]. An empty result falls back to
/// [`DEFAULT_SAFE_STEM`].
#[must_use]
pub fn safe_stem(source_file_name: &str) -> String {
    let base = source_file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(source_file_name);
    let stem = match base.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => stem,
        _ => base,
    };

    let mut slug = String::new();
    let mut separator_pending = false;
    for character in stem.chars() {
        if character.is_ascii_alphanumeric() {
            if separator_pending && !slug.is_empty() {
                slug.push('-');
            }
            separator_pending = false;
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() {
            separator_pending = true;
        }
        if slug.len() >= MAX_SAFE_STEM_CHARS {
            break;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        DEFAULT_SAFE_STEM.to_owned()
    } else {
        slug
    }
}

fn non_empty(value: String) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value)
    }
}

/// Civil date conversion from days since the Unix epoch.
///
/// The algorithm is the proleptic-Gregorian `civil_from_days` calculation.
/// Inputs are clamped to the supported `i64` second range by the caller.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    if month <= 2 {
        year += 1;
    }
    (
        year,
        u32::try_from(month).unwrap_or(1),
        u32::try_from(day).unwrap_or(1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::companion_run::{MarkerReference, ObservationRecordRef};
    use serde_json::{Value, json};
    use std::collections::BTreeMap;

    const RUN_ID: &str = "20261206T151000.123Z-1234-0";
    const IMPORTED_AT: &str = "2026-12-06T15:10:00.123Z";

    fn reference() -> ObservationReference {
        ObservationReference {
            session_id: "20261206T150000Z-3fa2".to_owned(),
            selector: "inventory_snapshot".to_owned(),
            probe: "inventory_layout".to_owned(),
            kind: "observation".to_owned(),
            records: vec![ObservationRecordRef {
                seq: 42,
                line: 43,
                t: "2026-12-06T15:02:03.456Z".to_owned(),
                id: Some(json!(3)),
                context: BTreeMap::new(),
            }],
            marker: Some(MarkerReference::new(40, 41, 4)),
            layout_unverified: false,
        }
    }

    fn association() -> ScreenshotAssociation {
        ScreenshotAssociation::new("stable-world-baseline", reference())
            .expect("valid association")
            .with_prompt("stable-world-grid")
            .with_caption("Stable-world exosuit grid")
    }

    fn plan(source: ScreenshotSource) -> ScreenshotPlan {
        ScreenshotPlan::new(
            RUN_ID,
            0,
            1_704_067_200_123,
            IMPORTED_AT,
            source,
            association(),
            ScreenshotFormat::Png,
        )
        .expect("valid plan")
    }

    #[test]
    fn formats_utc_stamps_for_known_epochs() {
        assert_eq!(format_screenshot_stamp(0), "19700101T000000.000Z");
        assert_eq!(
            format_screenshot_stamp(1_704_067_200_123),
            "20240101T000000.123Z"
        );
        assert_eq!(
            format_screenshot_stamp(1_709_210_096_789),
            "20240229T123456.789Z"
        );
        assert_eq!(
            format_screenshot_stamp(1_677_628_800_000),
            "20230301T000000.000Z"
        );
    }

    #[test]
    fn safe_stems_are_short_ascii_slugs() {
        assert_eq!(safe_stem("My Screenshot (1).PNG"), "my-screenshot-1");
        assert_eq!(safe_stem(r"C:\shots\Inventory Grid.jpeg"), "inventory-grid");
        assert_eq!(safe_stem("../weird\\name.jpg"), "name");
        assert_eq!(safe_stem(".hidden"), "hidden");
        assert_eq!(safe_stem("日本語.png"), DEFAULT_SAFE_STEM);
        assert_eq!(safe_stem("---.png"), DEFAULT_SAFE_STEM);
        assert_eq!(safe_stem(""), DEFAULT_SAFE_STEM);

        let long = safe_stem(&format!("{}.png", "a".repeat(200)));
        assert_eq!(long.len(), MAX_SAFE_STEM_CHARS);
        assert!(
            long.chars()
                .all(|character| character.is_ascii_alphanumeric())
        );
    }

    #[test]
    fn clipboard_source_uses_clipboard_label_and_stem() {
        let source = ScreenshotSource::clipboard();
        assert!(source.is_clipboard());
        assert_eq!(source.label(), CLIPBOARD_SOURCE);
        assert_eq!(source.safe_stem(), CLIPBOARD_SOURCE);
        assert_eq!(source.file_name(), None);
        assert_eq!(source.modified_at(), None);
    }

    #[test]
    fn file_source_requires_a_name_and_preserves_metadata() {
        assert_eq!(
            ScreenshotSource::file("  ", None),
            Err(ScreenshotPlanError::EmptySourceFileName)
        );
        let source =
            ScreenshotSource::file("inventory.png", Some("2026-12-06T15:00:00Z".to_owned()))
                .expect("valid source");
        assert_eq!(source.label(), "inventory.png");
        assert_eq!(source.file_name(), Some("inventory.png"));
        assert_eq!(source.modified_at(), Some("2026-12-06T15:00:00Z"));
        assert_eq!(source.safe_stem(), "inventory");
    }

    #[test]
    fn association_requires_step_and_existing_observation() {
        assert_eq!(
            ScreenshotAssociation::new("", reference()),
            Err(ScreenshotPlanError::EmptyStepId)
        );
        let mut missing = reference();
        missing.records.clear();
        assert_eq!(
            ScreenshotAssociation::new("step", missing),
            Err(ScreenshotPlanError::MissingObservationReference)
        );

        let association = association();
        assert_eq!(association.step_id(), "stable-world-baseline");
        assert_eq!(association.reference(), &reference());
        assert_eq!(association.prompt_id(), Some("stable-world-grid"));
        assert_eq!(association.caption(), Some("Stable-world exosuit grid"));
    }

    #[test]
    fn plan_name_and_relative_reference_match_design_shape() {
        let plan = plan(ScreenshotSource::file("Exosuit Grid.PNG", None).expect("source"));
        let name = plan.name();
        assert_eq!(name.stamp(), "20240101T000000.123Z");
        assert_eq!(name.run_id(), RUN_ID);
        assert_eq!(name.counter(), 0);
        assert_eq!(name.safe_stem(), "exosuit-grid");
        assert_eq!(name.extension(), "png");
        assert_eq!(
            name.file_name(),
            "20240101T000000.123Z-20261206T151000.123Z-1234-0-0-exosuit-grid.png"
        );
        assert_eq!(
            plan.relative_path(),
            "companion/20261206T151000.123Z-1234-0/screenshots/20240101T000000.123Z-20261206T151000.123Z-1234-0-0-exosuit-grid.png"
        );
    }

    #[test]
    fn jpeg_uses_jpg_extension() {
        let plan = ScreenshotPlan::new(
            RUN_ID,
            0,
            1_704_067_200_123,
            IMPORTED_AT,
            ScreenshotSource::file("photo.jpeg", None).expect("source"),
            association(),
            ScreenshotFormat::Jpeg,
        )
        .expect("valid plan");
        assert!(plan.name().file_name().ends_with("-photo.jpg"));
    }

    #[test]
    fn retries_advance_only_the_counter() {
        let original = plan(ScreenshotSource::clipboard());
        let retry = original.retry(1).expect("advanced retry");
        assert_eq!(retry.counter(), 1);
        assert_eq!(retry.association(), original.association());
        assert_eq!(retry.source(), original.source());
        assert_eq!(retry.imported_at(), original.imported_at());
        assert_ne!(retry.name(), original.name());
        assert!(retry.name().file_name().contains("-1-clipboard.png"));

        let next = original.next_retry().expect("next retry");
        assert_eq!(next.name(), retry.name());
        assert_eq!(
            original.retry_name(7).expect("retry name"),
            original.retry(7).expect("retry").name()
        );
        assert_eq!(
            original.retry(0),
            Err(ScreenshotPlanError::CounterNotAdvanced {
                previous: 0,
                requested: 0
            })
        );
        assert_eq!(
            original.retry_name(0),
            Err(ScreenshotPlanError::CounterNotAdvanced {
                previous: 0,
                requested: 0
            })
        );
    }

    #[test]
    fn exhausted_counter_cannot_retry() {
        let exhausted = ScreenshotPlan::new(
            RUN_ID,
            u64::MAX,
            0,
            IMPORTED_AT,
            ScreenshotSource::clipboard(),
            association(),
            ScreenshotFormat::Png,
        )
        .expect("valid plan");
        assert_eq!(
            exhausted.next_retry(),
            Err(ScreenshotPlanError::CounterExhausted)
        );
    }

    #[test]
    fn plan_rejects_invalid_run_ids() {
        for (run_id, code) in [
            ("", "empty-run-id"),
            ("../escape", "invalid-run-id"),
            ("run/one", "invalid-run-id"),
            ("run:one", "invalid-run-id"),
        ] {
            let error = ScreenshotPlan::new(
                run_id,
                0,
                0,
                IMPORTED_AT,
                ScreenshotSource::clipboard(),
                association(),
                ScreenshotFormat::Png,
            )
            .expect_err("invalid run id must fail");
            assert_eq!(error.code(), code);
        }
    }

    #[test]
    fn plan_requires_import_time() {
        let error = ScreenshotPlan::new(
            RUN_ID,
            0,
            0,
            "  ",
            ScreenshotSource::clipboard(),
            association(),
            ScreenshotFormat::Png,
        )
        .expect_err("empty import time must fail");
        assert_eq!(error, ScreenshotPlanError::EmptyImportTime);
    }

    #[test]
    fn evidence_contains_relative_path_association_and_import_metadata() {
        let source =
            ScreenshotSource::file("inventory.png", Some("2026-12-06T14:59:59.000Z".to_owned()))
                .expect("source");
        let plan = plan(source);
        let metadata = plan.import_metadata(4_096);
        assert_eq!(metadata.source, plan.source().clone());
        assert_eq!(metadata.imported_at, IMPORTED_AT);
        assert_eq!(metadata.byte_length, 4_096);
        assert_eq!(metadata.format, ScreenshotFormat::Png);

        let evidence = plan.evidence("shot-1", 4_096);
        assert_eq!(evidence.id, "shot-1");
        assert_eq!(evidence.relative_path, plan.relative_path());
        assert_eq!(evidence.prompt_id.as_deref(), Some("stable-world-grid"));
        assert_eq!(evidence.reference, Some(reference()));
        assert_eq!(
            evidence.caption.as_deref(),
            Some("Stable-world exosuit grid")
        );
        assert_eq!(evidence.source, "inventory.png");
        assert_eq!(
            evidence.source_modified_at.as_deref(),
            Some("2026-12-06T14:59:59.000Z")
        );
        assert_eq!(evidence.imported_at, IMPORTED_AT);
        assert_eq!(evidence.byte_length, 4_096);
        assert_eq!(evidence.format, ScreenshotFormat::Png);
        assert_eq!(evidence.revisions, Vec::new());
    }

    #[test]
    fn clipboard_evidence_records_clipboard_source() {
        let evidence = plan(ScreenshotSource::clipboard()).evidence("shot-2", 16);
        assert_eq!(evidence.source, CLIPBOARD_SOURCE);
        assert_eq!(evidence.source_modified_at, None);
    }

    #[test]
    fn failure_outcome_has_no_success_path_and_keeps_intent() {
        let plan = plan(ScreenshotSource::clipboard());
        let failure = plan.failure("shot-failure-1", "destination write failed");
        assert_eq!(failure.id, "shot-failure-1");
        assert_eq!(failure.at, IMPORTED_AT);
        assert_eq!(failure.reason, "destination write failed");
        assert_eq!(failure.prompt_id.as_deref(), Some("stable-world-grid"));
        assert_eq!(failure.reference, Some(reference()));
        assert!(!failure.resolved);

        let later = plan.failure_at("shot-failure-2", "2026-12-06T15:11:00Z", "decode failed");
        assert_eq!(later.at, "2026-12-06T15:11:00Z");
    }

    #[test]
    fn empty_optional_prompt_and_caption_are_omitted() {
        let association = ScreenshotAssociation::new("step", reference())
            .expect("valid")
            .with_prompt("  ")
            .with_caption("");
        assert_eq!(association.prompt_id(), None);
        assert_eq!(association.caption(), None);
    }

    #[test]
    fn reference_context_is_preserved_by_plan() {
        let mut reference = reference();
        reference
            .records
            .first_mut()
            .expect("one record")
            .context
            .insert("/data/snapshot".to_owned(), json!(3));
        let association =
            ScreenshotAssociation::new("step", reference.clone()).expect("valid association");
        let plan = ScreenshotPlan::new(
            RUN_ID,
            3,
            0,
            IMPORTED_AT,
            ScreenshotSource::clipboard(),
            association,
            ScreenshotFormat::Png,
        )
        .expect("valid plan");
        assert_eq!(plan.association().reference(), &reference);
        assert_eq!(plan.evidence("shot", 1).reference, Some(reference));
        assert_eq!(
            plan.association()
                .reference()
                .records
                .first()
                .and_then(|record| record.context.get("/data/snapshot")),
            Some(&Value::from(3))
        );
    }
}
