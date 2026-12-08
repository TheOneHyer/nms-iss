// Feature: probe-session-companion, Property 15: Screenshot evidence is collision-safe and preserves originals
//! Property 15: Screenshot evidence is collision-safe and preserves originals
//!
//! **Validates: Requirements 11.1, 11.2, 11.3, 11.4, 11.5, 11.7, 11.8, 11.9, 15.5, 17.7**
//!
//! Generated import sequences vary injected UTC clocks, run ids, source
//! stems/extensions (including path-like source names), counters, formats,
//! step/`Observation_Reference` associations, failure outcomes, retries, and
//! association corrections. A pure occupancy set models the exclusive
//! destination create: an existing name advances the counter and is never
//! overwritten.
//!
//! The property asserts that names and references are deterministic for the
//! injected clock/counter and stay Session_Directory-relative; safe stems
//! contain only path-safe ASCII; collisions advance to a fresh counter rather
//! than overwriting; retries after failure receive fresh names; failures
//! create no successful `Evidence_Item` and preserve prior evidence;
//! associations and source/import metadata survive evidence creation and
//! correction; and no plan operation changes the original source value, its
//! bytes, or its timestamps.
//!
//! No filesystem, I/O, mocks, Windows, game, or GUI dependencies are used.

use std::collections::{BTreeMap, BTreeSet};

use iss_logic::companion_path::validate_session_id;
use iss_logic::companion_run::{
    MarkerReference, ObservationRecordRef, ObservationReference, ScreenshotEvidence,
    ScreenshotFormat,
};
use iss_logic::companion_screenshot::{
    CLIPBOARD_SOURCE, COMPANION_DIRECTORY, MAX_SCREENSHOT_NAME_ATTEMPTS, SCREENSHOT_DIRECTORY,
    ScreenshotAssociation, ScreenshotName, ScreenshotPlan, ScreenshotPlanError, ScreenshotSource,
    format_screenshot_stamp, safe_stem,
};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;
use serde_json::Value;

const CASES: u32 = 256;
const PROBES: [&str; 6] = [
    "inventory_layout",
    "reach_watch",
    "take_trace",
    "picker_scroll",
    "item_names",
    "entry_points",
];
const SELECTORS: [&str; 6] = [
    "inventory_snapshot",
    "reach_list",
    "take_call",
    "picker_offset",
    "item_text",
    "entry_window",
];
const CONTEXT_POINTERS: [&str; 3] = ["/data/snapshot", "/data/window", "/data/call"];
const FAILURE_REASONS: [&str; 8] = [
    "unsupported image format",
    "image could not be decoded",
    "image exceeds 25 MiB",
    "image dimensions exceed 8192x8192",
    "destination write failed",
    "source file could not be read",
    "collision name attempts exhausted",
    "clipboard image unavailable",
];

// ---------------------------------------------------------------------------
// Generated source, association, and import model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct FileSourceSpec {
    directory: String,
    stem: String,
    extension: String,
    modified_at: Option<String>,
    bytes: Vec<u8>,
    created_unix_ms: u64,
    modified_unix_ms: u64,
    accessed_unix_ms: u64,
}

impl FileSourceSpec {
    fn file_name(&self) -> String {
        let base = if self.extension.is_empty() {
            self.stem.clone()
        } else {
            format!("{}.{}", self.stem, self.extension)
        };
        format!("{}{base}", self.directory)
    }
}

#[derive(Debug, Clone)]
enum SourceSpec {
    Clipboard { bytes: Vec<u8> },
    File(FileSourceSpec),
}

impl SourceSpec {
    fn file_name(&self) -> Option<String> {
        match self {
            Self::Clipboard { .. } => None,
            Self::File(file) => Some(file.file_name()),
        }
    }

    fn to_source(&self) -> Result<ScreenshotSource, ScreenshotPlanError> {
        match self {
            Self::Clipboard { .. } => Ok(ScreenshotSource::clipboard()),
            Self::File(file) => ScreenshotSource::file(file.file_name(), file.modified_at.clone()),
        }
    }

    fn original_state(&self) -> OriginalSourceState {
        match self {
            Self::Clipboard { bytes } => OriginalSourceState {
                label: CLIPBOARD_SOURCE.to_owned(),
                file_name: None,
                modified_at: None,
                bytes: bytes.clone(),
                created_unix_ms: 0,
                modified_unix_ms: 0,
                accessed_unix_ms: 0,
            },
            Self::File(file) => OriginalSourceState {
                label: file.file_name(),
                file_name: Some(file.file_name()),
                modified_at: file.modified_at.clone(),
                bytes: file.bytes.clone(),
                created_unix_ms: file.created_unix_ms,
                modified_unix_ms: file.modified_unix_ms,
                accessed_unix_ms: file.accessed_unix_ms,
            },
        }
    }
}

/// The source data a plan may read but must never change. Content and
/// timestamps are modelled as values so the no-mutation invariant is checked
/// without touching a real file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OriginalSourceState {
    label: String,
    file_name: Option<String>,
    modified_at: Option<String>,
    bytes: Vec<u8>,
    created_unix_ms: u64,
    modified_unix_ms: u64,
    accessed_unix_ms: u64,
}

#[derive(Debug, Clone)]
struct MarkerSpec {
    seq: u64,
    line: usize,
    number: u64,
}

impl MarkerSpec {
    fn to_reference(&self) -> MarkerReference {
        MarkerReference::new(self.seq, self.line, self.number)
    }
}

#[derive(Debug, Clone)]
struct RecordSpec {
    seq: u64,
    line: usize,
    t: String,
    id: Option<Value>,
    context: BTreeMap<String, Value>,
}

impl RecordSpec {
    fn to_reference(&self) -> ObservationRecordRef {
        let mut record = ObservationRecordRef::new(self.seq, self.line, self.t.clone());
        record.id.clone_from(&self.id);
        record.context.clone_from(&self.context);
        record
    }
}

#[derive(Debug, Clone)]
struct ReferenceSpec {
    session_id: String,
    selector: String,
    probe: String,
    kind: String,
    records: Vec<RecordSpec>,
    marker: Option<MarkerSpec>,
    layout_unverified: bool,
}

impl ReferenceSpec {
    fn to_reference(&self) -> ObservationReference {
        let mut reference = ObservationReference::new(
            self.session_id.clone(),
            self.selector.clone(),
            self.probe.clone(),
            self.kind.clone(),
        )
        .with_layout_unverified(self.layout_unverified);
        for record in &self.records {
            reference = reference.with_record(record.to_reference());
        }
        if let Some(marker) = &self.marker {
            reference = reference.with_marker(marker.to_reference());
        }
        reference
    }
}

#[derive(Debug, Clone)]
struct AssociationSpec {
    step_id: String,
    reference: ReferenceSpec,
    prompt_id: Option<String>,
    caption: Option<String>,
}

impl AssociationSpec {
    fn build(&self) -> Result<ScreenshotAssociation, ScreenshotPlanError> {
        let mut association =
            ScreenshotAssociation::new(self.step_id.clone(), self.reference.to_reference())?;
        if let Some(prompt_id) = &self.prompt_id {
            association = association.with_prompt(prompt_id.clone());
        }
        if let Some(caption) = &self.caption {
            association = association.with_caption(caption.clone());
        }
        Ok(association)
    }
}

#[derive(Debug, Clone)]
struct CorrectionSpec {
    at: String,
    reference: ReferenceSpec,
    reason: Option<String>,
}

#[derive(Debug, Clone)]
struct NamingSpec {
    clock_unix_ms: u64,
    run_id: String,
    source: SourceSpec,
    counter: u64,
    format: ScreenshotFormat,
}

#[derive(Debug, Clone)]
struct ImportSpec {
    naming: NamingSpec,
    reuse_previous_naming: bool,
    association: AssociationSpec,
    imported_at: String,
    byte_length: u64,
    failure: Option<String>,
    retries: u8,
    correction: Option<CorrectionSpec>,
}

fn short_text() -> impl Strategy<Value = String> {
    "[a-z0-9 _-]{0,24}"
}

fn timestamp_text() -> impl Strategy<Value = String> {
    (0_u32..60, 0_u32..60, 0_u32..1_000).prop_map(|(minute, second, millis)| {
        format!("2026-12-06T15:{minute:02}:{second:02}.{millis:03}Z")
    })
}

fn scalar_value() -> impl Strategy<Value = Value> {
    prop_oneof![
        any::<u64>().prop_map(Value::from),
        "[a-z0-9]{1,8}".prop_map(Value::String),
        any::<bool>().prop_map(Value::Bool),
    ]
}

fn marker_spec() -> impl Strategy<Value = MarkerSpec> {
    (any::<u64>(), any::<usize>(), any::<u64>()).prop_map(|(seq, line, number)| MarkerSpec {
        seq,
        line,
        number,
    })
}

fn record_spec() -> impl Strategy<Value = RecordSpec> {
    (
        any::<u64>(),
        any::<usize>(),
        timestamp_text(),
        prop::option::of(scalar_value()),
        prop::collection::btree_map(
            prop::sample::select(&CONTEXT_POINTERS),
            scalar_value(),
            0..=3,
        ),
    )
        .prop_map(|(seq, line, t, id, context)| RecordSpec {
            seq,
            line,
            t,
            id,
            context: context
                .into_iter()
                .map(|(pointer, value)| (pointer.to_owned(), value))
                .collect(),
        })
}

fn reference_spec() -> impl Strategy<Value = ReferenceSpec> {
    (
        "[a-z0-9-]{1,20}",
        prop::sample::select(&SELECTORS),
        prop::sample::select(&PROBES),
        prop::sample::select(&["observation", "marker", "call", "window"]),
        prop::collection::vec(record_spec(), 1..=3),
        prop::option::of(marker_spec()),
        any::<bool>(),
    )
        .prop_map(
            |(session_id, selector, probe, kind, records, marker, layout_unverified)| {
                ReferenceSpec {
                    session_id,
                    selector: selector.to_owned(),
                    probe: probe.to_owned(),
                    kind: kind.to_owned(),
                    records,
                    marker,
                    layout_unverified,
                }
            },
        )
}

fn association_spec() -> impl Strategy<Value = AssociationSpec> {
    (
        "[a-z][a-z0-9-]{0,24}",
        reference_spec(),
        prop::option::of(short_text()),
        prop::option::of("[A-Za-z0-9 _.,:/-]{0,32}"),
    )
        .prop_map(|(step_id, reference, prompt_id, caption)| AssociationSpec {
            step_id,
            reference,
            prompt_id,
            caption,
        })
}

fn correction_spec() -> impl Strategy<Value = CorrectionSpec> {
    (
        timestamp_text(),
        reference_spec(),
        prop::option::of(short_text()),
    )
        .prop_map(|(at, reference, reason)| CorrectionSpec {
            at,
            reference,
            reason,
        })
}

fn directory_prefix() -> impl Strategy<Value = String> {
    prop_oneof![
        6 => Just(String::new()),
        1 => Just("C:\\shots\\".to_owned()),
        1 => Just("../".to_owned()),
        1 => Just("..\\".to_owned()),
        1 => Just("a/b/".to_owned()),
        1 => Just("a\\b\\".to_owned()),
        1 => Just("/".to_owned()),
        1 => Just("\\\\server\\share\\".to_owned()),
        1 => Just("../../".to_owned()),
        1 => Just("..\\..\\".to_owned()),
    ]
}

fn source_stem() -> impl Strategy<Value = String> {
    prop_oneof![
        8 => "[A-Za-z0-9 _().-]{0,24}",
        1 => Just("日本語".to_owned()),
        1 => Just("---".to_owned()),
        1 => Just("..".to_owned()),
        1 => Just(".hidden".to_owned()),
        1 => Just("a.b.c".to_owned()),
        1 => Just("CON".to_owned()),
        1 => Just("  ".to_owned()),
    ]
}

fn source_extension() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => Just("png".to_owned()),
        2 => Just("jpg".to_owned()),
        1 => Just("jpeg".to_owned()),
        1 => Just("PNG".to_owned()),
        1 => Just("JpEg".to_owned()),
        1 => Just("gif".to_owned()),
        1 => Just("webp".to_owned()),
        1 => Just("png ".to_owned()),
        1 => Just(String::new()),
    ]
}

fn file_source_spec() -> impl Strategy<Value = FileSourceSpec> {
    (
        directory_prefix(),
        source_stem(),
        source_extension(),
        prop::option::of(timestamp_text()),
        prop::collection::vec(any::<u8>(), 0..64),
        any::<u64>(),
        any::<u64>(),
        any::<u64>(),
    )
        .prop_map(
            |(
                directory,
                stem,
                extension,
                modified_at,
                bytes,
                created_unix_ms,
                modified_unix_ms,
                accessed_unix_ms,
            )| {
                FileSourceSpec {
                    directory,
                    stem,
                    extension,
                    modified_at,
                    bytes,
                    created_unix_ms,
                    modified_unix_ms,
                    accessed_unix_ms,
                }
            },
        )
}

fn source_spec() -> impl Strategy<Value = SourceSpec> {
    prop_oneof![
        1 => prop::collection::vec(any::<u8>(), 0..64)
            .prop_map(|bytes| SourceSpec::Clipboard { bytes }),
        8 => file_source_spec().prop_map(SourceSpec::File),
    ]
}

fn valid_source_spec() -> impl Strategy<Value = SourceSpec> {
    prop_oneof![
        1 => prop::collection::vec(any::<u8>(), 0..64)
            .prop_map(|bytes| SourceSpec::Clipboard { bytes }),
        4 => (
            directory_prefix(),
            "[A-Za-z0-9][A-Za-z0-9 _-]{0,16}",
            prop::sample::select(&["png", "jpg", "jpeg"]),
            prop::option::of(timestamp_text()),
            prop::collection::vec(any::<u8>(), 0..64),
            any::<u64>(),
            any::<u64>(),
            any::<u64>(),
        )
            .prop_map(
                |(
                    directory,
                    stem,
                    extension,
                    modified_at,
                    bytes,
                    created_unix_ms,
                    modified_unix_ms,
                    accessed_unix_ms,
                )| {
                    SourceSpec::File(FileSourceSpec {
                        directory,
                        stem,
                        extension: extension.to_owned(),
                        modified_at,
                        bytes,
                        created_unix_ms,
                        modified_unix_ms,
                        accessed_unix_ms,
                    })
                },
            ),
    ]
}

fn valid_run_id() -> impl Strategy<Value = String> {
    "[a-z0-9][a-z0-9._-]{0,23}".prop_filter("valid Companion run id", |value| {
        validate_session_id(value).is_ok()
    })
}

fn run_id() -> impl Strategy<Value = String> {
    prop_oneof![
        8 => valid_run_id(),
        1 => Just(String::new()),
        1 => Just("../escape".to_owned()),
        1 => Just("run/one".to_owned()),
        1 => Just("run\\one".to_owned()),
        1 => Just("C:run".to_owned()),
        1 => Just("..".to_owned()),
        1 => Just(".".to_owned()),
        1 => Just("trailing.".to_owned()),
        1 => Just("trailing ".to_owned()),
        1 => Just("CON".to_owned()),
        1 => Just("a\u{0}b".to_owned()),
    ]
}

fn clock_unix_ms() -> impl Strategy<Value = u64> {
    prop_oneof![
        1 => Just(0_u64),
        1 => Just(1_704_067_200_123_u64),
        4 => 0_u64..=4_000_000_000_000,
        1 => any::<u64>(),
    ]
}

fn counter() -> impl Strategy<Value = u64> {
    prop_oneof![
        6 => 0_u64..=8,
        1 => 0_u64..=1_000_000,
    ]
}

fn screenshot_format() -> impl Strategy<Value = ScreenshotFormat> {
    prop::sample::select(&[ScreenshotFormat::Png, ScreenshotFormat::Jpeg])
}

fn failure_reason() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => prop::sample::select(&FAILURE_REASONS).prop_map(str::to_owned),
        1 => short_text(),
    ]
}

fn naming_spec() -> impl Strategy<Value = NamingSpec> {
    (
        clock_unix_ms(),
        run_id(),
        source_spec(),
        counter(),
        screenshot_format(),
    )
        .prop_map(
            |(clock_unix_ms, run_id, source, counter, format)| NamingSpec {
                clock_unix_ms,
                run_id,
                source,
                counter,
                format,
            },
        )
}

fn valid_naming_spec() -> impl Strategy<Value = NamingSpec> {
    (
        clock_unix_ms(),
        valid_run_id(),
        valid_source_spec(),
        counter(),
        screenshot_format(),
    )
        .prop_map(
            |(clock_unix_ms, run_id, source, counter, format)| NamingSpec {
                clock_unix_ms,
                run_id,
                source,
                counter,
                format,
            },
        )
}

fn import_spec() -> impl Strategy<Value = ImportSpec> {
    (
        naming_spec(),
        prop::bool::weighted(0.65),
        association_spec(),
        timestamp_text(),
        0_u64..=5_000_000,
        prop::option::of(failure_reason()),
        0_u8..=3,
        prop::option::of(correction_spec()),
    )
        .prop_map(
            |(
                naming,
                reuse_previous_naming,
                association,
                imported_at,
                byte_length,
                failure,
                retries,
                correction,
            )| {
                ImportSpec {
                    naming,
                    reuse_previous_naming,
                    association,
                    imported_at,
                    byte_length,
                    failure,
                    retries,
                    correction,
                }
            },
        )
}

fn valid_import_spec() -> impl Strategy<Value = ImportSpec> {
    (
        valid_naming_spec(),
        prop::bool::weighted(0.65),
        association_spec(),
        timestamp_text(),
        0_u64..=5_000_000,
        prop::option::of(failure_reason()),
        0_u8..=3,
        prop::option::of(correction_spec()),
    )
        .prop_map(
            |(
                naming,
                reuse_previous_naming,
                association,
                imported_at,
                byte_length,
                failure,
                retries,
                correction,
            )| {
                ImportSpec {
                    naming,
                    reuse_previous_naming,
                    association,
                    imported_at,
                    byte_length,
                    failure,
                    retries,
                    correction,
                }
            },
        )
}

/// The first import always has a usable name. The second reuses the first
/// naming tuple, which exercises the exclusive-create collision path for
/// every generated case. At least one success, one failure, and one
/// association correction are present in every case.
fn scenario() -> impl Strategy<Value = Vec<ImportSpec>> {
    (
        valid_import_spec(),
        prop::collection::vec(import_spec(), 1..=7),
        correction_spec(),
    )
        .prop_map(|(first, rest, correction)| {
            let mut specs = Vec::with_capacity(rest.len() + 1);
            specs.push(first);
            specs.extend(rest);
            specs[1].reuse_previous_naming = true;

            if !specs.iter().any(|spec| spec.failure.is_some()) {
                let last = specs.len() - 1;
                specs[last].failure = Some("destination write failed".to_owned());
            }
            if specs.iter().all(|spec| spec.failure.is_some()) {
                specs[0].failure = None;
            }
            if !specs.iter().any(|spec| spec.correction.is_some())
                && let Some(index) = specs.iter().position(|spec| spec.failure.is_none())
            {
                specs[index].correction = Some(correction);
            }
            specs
        })
}

// ---------------------------------------------------------------------------
// Property
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// **Validates: Requirements 11.1, 11.2, 11.3, 11.4, 11.5, 11.7, 11.8, 11.9, 15.5, 17.7**
    #[test]
    fn screenshot_evidence_is_collision_safe_and_preserves_originals(
        specs in scenario(),
    ) {
        check_imports(&specs)?;
    }
}

#[allow(clippy::too_many_lines)]
fn check_imports(specs: &[ImportSpec]) -> Result<(), TestCaseError> {
    let mut occupied: BTreeSet<String> = BTreeSet::new();
    let mut successful_paths: BTreeSet<String> = BTreeSet::new();
    let mut evidence_items: Vec<ScreenshotEvidence> = Vec::new();
    let mut previous_naming: Option<NamingSpec> = None;

    for (index, spec) in specs.iter().enumerate() {
        let naming = if spec.reuse_previous_naming {
            previous_naming
                .clone()
                .unwrap_or_else(|| spec.naming.clone())
        } else {
            spec.naming.clone()
        };
        previous_naming = Some(naming.clone());

        let original_state = naming.source.original_state();
        let source = match naming.source.to_source() {
            Ok(source) => source,
            Err(ScreenshotPlanError::EmptySourceFileName) => {
                prop_assert!(
                    naming
                        .source
                        .file_name()
                        .is_some_and(|name| name.trim().is_empty())
                );
                prop_assert_eq!(&naming.source.original_state(), &original_state);
                continue;
            }
            Err(error) => {
                return Err(TestCaseError::fail(format!(
                    "unexpected source construction error: {error}"
                )));
            }
        };
        let association = spec
            .association
            .build()
            .map_err(|error| TestCaseError::fail(format!("valid association failed: {error}")))?;

        // Invalid run ids must be rejected before any name/reference exists.
        if validate_session_id(&naming.run_id).is_err() {
            let error = ScreenshotPlan::new(
                naming.run_id.clone(),
                naming.counter,
                naming.clock_unix_ms,
                spec.imported_at.clone(),
                source,
                association,
                naming.format,
            )
            .expect_err("an invalid run id must be rejected");
            let rejected = matches!(error, ScreenshotPlanError::EmptyRunId)
                || matches!(error, ScreenshotPlanError::InvalidRunId { .. });
            prop_assert!(rejected);
            prop_assert_eq!(&naming.source.original_state(), &original_state);
            continue;
        }

        let plan = ScreenshotPlan::new(
            naming.run_id.clone(),
            naming.counter,
            naming.clock_unix_ms,
            spec.imported_at.clone(),
            source.clone(),
            association.clone(),
            naming.format,
        )
        .map_err(|error| TestCaseError::fail(format!("valid plan failed: {error}")))?;

        prop_assert_eq!(plan.run_id(), naming.run_id.as_str());
        prop_assert_eq!(plan.counter(), naming.counter);
        prop_assert_eq!(plan.clock_unix_ms(), naming.clock_unix_ms);
        prop_assert_eq!(plan.imported_at(), spec.imported_at.as_str());
        prop_assert_eq!(plan.format(), naming.format);
        prop_assert_eq!(plan.source(), &source);
        prop_assert_eq!(plan.association(), &association);

        // Same injected clock/counter/source values produce the same name and
        // Session_Directory-relative reference.
        let name = plan.name();
        assert_name_and_path(&plan, &name)?;
        let rebuilt = ScreenshotPlan::new(
            naming.run_id.clone(),
            naming.counter,
            naming.clock_unix_ms,
            spec.imported_at.clone(),
            source.clone(),
            association.clone(),
            naming.format,
        )
        .map_err(|error| TestCaseError::fail(format!("rebuilt plan failed: {error}")))?;
        prop_assert_eq!(rebuilt.name(), name.clone());
        prop_assert_eq!(rebuilt.relative_path(), plan.relative_path());
        prop_assert_eq!(name.counter(), naming.counter);
        prop_assert_eq!(name.run_id(), naming.run_id.as_str());
        prop_assert_eq!(
            name.stamp().to_owned(),
            format_screenshot_stamp(naming.clock_unix_ms)
        );
        prop_assert_eq!(name.extension(), naming.format.extension());
        prop_assert!(name.file_name().ends_with(naming.format.extension()));

        assert_safe_stem(name.safe_stem())?;
        prop_assert_eq!(name.safe_stem().to_owned(), source.safe_stem());

        // Model the exclusive create: a taken name advances only the counter
        // and never overwrites the existing destination.
        let was_occupied = occupied.contains(&name.file_name());
        let (plan, advances) = resolve_collision(plan, &occupied)?;
        if was_occupied {
            prop_assert!(advances > 0);
            prop_assert!(plan.counter() > naming.counter);
            prop_assert_ne!(plan.name(), name);
        }
        prop_assert!(!occupied.contains(&plan.name().file_name()));
        occupied.insert(plan.name().file_name());
        let resolved_name = plan.name();
        assert_name_and_path(&plan, &resolved_name)?;
        prop_assert_eq!(plan.source(), &source);
        prop_assert_eq!(plan.association(), &association);

        // Failures are retried with a fresh name; successful imports may also
        // retry. The retry keeps source, association, clock, and format.
        let retry_count = if spec.failure.is_some() {
            spec.retries.max(1)
        } else {
            spec.retries
        };
        check_retries(&plan, retry_count, &mut occupied)?;

        if let Some(reason) = &spec.failure {
            let evidence_before = evidence_items.clone();
            let failure = plan.failure(format!("failure-{index}"), reason);
            prop_assert_eq!(&failure.id, &format!("failure-{index}"));
            prop_assert_eq!(&failure.reason, reason);
            prop_assert_eq!(failure.at.as_str(), plan.imported_at());
            prop_assert_eq!(failure.prompt_id.as_deref(), plan.association().prompt_id());
            prop_assert_eq!(
                failure.reference.as_ref(),
                Some(plan.association().reference())
            );
            prop_assert!(!failure.resolved);
            prop_assert_eq!(&evidence_items, &evidence_before);
            prop_assert!(!successful_paths.contains(&plan.relative_path()));
        } else {
            let evidence_id = format!("shot-{index}");
            let mut evidence = plan.evidence(evidence_id.clone(), spec.byte_length);
            assert_evidence_matches(&plan, &evidence, &source, &evidence_id, spec.byte_length)?;

            let metadata = plan.import_metadata(spec.byte_length);
            prop_assert_eq!(metadata.source, source.clone());
            prop_assert_eq!(metadata.imported_at.as_str(), plan.imported_at());
            prop_assert_eq!(metadata.byte_length, spec.byte_length);
            prop_assert_eq!(metadata.format, plan.format());

            if let Some(correction) = &spec.correction {
                apply_correction(&mut evidence, correction)?;
            }
            prop_assert!(successful_paths.insert(evidence.relative_path.clone()));
            evidence_items.push(evidence);
        }

        assert_original_source_unchanged(&naming.source, &source, &original_state)?;
        prop_assert_eq!(plan.source(), &source);
    }
    Ok(())
}

/// Advances through collision counters until the name is free. The loop keeps
/// the association, source, clock, format, and import time of the original
/// plan; only the counter changes.
fn resolve_collision(
    mut plan: ScreenshotPlan,
    occupied: &BTreeSet<String>,
) -> Result<(ScreenshotPlan, u64), TestCaseError> {
    let mut advances = 0_u64;
    while occupied.contains(&plan.name().file_name()) {
        let previous = plan.clone();
        plan = plan
            .next_retry()
            .map_err(|error| TestCaseError::fail(format!("collision retry failed: {error}")))?;
        prop_assert!(plan.counter() > previous.counter());
        prop_assert_ne!(plan.name(), previous.name());
        prop_assert_eq!(plan.association(), previous.association());
        prop_assert_eq!(plan.source(), previous.source());
        prop_assert_eq!(plan.imported_at(), previous.imported_at());
        prop_assert_eq!(plan.clock_unix_ms(), previous.clock_unix_ms());
        prop_assert_eq!(plan.format(), previous.format());
        advances = advances.saturating_add(1);
        prop_assert!(advances <= MAX_SCREENSHOT_NAME_ATTEMPTS);
        let name = plan.name();
        assert_name_and_path(&plan, &name)?;
    }
    Ok((plan, advances))
}

fn check_retries(
    base: &ScreenshotPlan,
    count: u8,
    occupied: &mut BTreeSet<String>,
) -> Result<(), TestCaseError> {
    let mut previous = base.clone();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    seen.insert(base.name().file_name());

    for _ in 0..count {
        let retry = previous
            .next_retry()
            .map_err(|error| TestCaseError::fail(format!("retry failed: {error}")))?;
        prop_assert!(retry.counter() > previous.counter());
        prop_assert_ne!(retry.name(), previous.name());
        prop_assert!(!seen.contains(&retry.name().file_name()));
        prop_assert_eq!(retry.association(), base.association());
        prop_assert_eq!(retry.source(), base.source());
        prop_assert_eq!(retry.imported_at(), base.imported_at());
        prop_assert_eq!(retry.clock_unix_ms(), base.clock_unix_ms());
        prop_assert_eq!(retry.format(), base.format());
        prop_assert_eq!(retry.relative_path(), retry.name().relative_path());
        prop_assert_eq!(
            retry.retry_name(retry.counter()).err(),
            Some(ScreenshotPlanError::CounterNotAdvanced {
                previous: retry.counter(),
                requested: retry.counter(),
            })
        );
        prop_assert_eq!(
            previous.retry_name(previous.counter().saturating_add(1)),
            previous.next_retry().map(|next| next.name())
        );
        let retry_name = retry.name();
        assert_name_and_path(&retry, &retry_name)?;

        let (resolved, _) = resolve_collision(retry, occupied)?;
        prop_assert!(!occupied.contains(&resolved.name().file_name()));
        occupied.insert(resolved.name().file_name());
        seen.insert(resolved.name().file_name());
        previous = resolved;
    }
    Ok(())
}

fn assert_name_and_path(plan: &ScreenshotPlan, name: &ScreenshotName) -> Result<(), TestCaseError> {
    let file_name = name.file_name();
    prop_assert_eq!(name.run_id(), plan.run_id());
    prop_assert_eq!(name.counter(), plan.counter());
    prop_assert_eq!(name.extension(), plan.format().extension());
    prop_assert_eq!(
        file_name.clone(),
        format!(
            "{}-{}-{}-{}.{}",
            name.stamp(),
            name.run_id(),
            name.counter(),
            name.safe_stem(),
            name.extension()
        )
    );
    prop_assert!(!file_name.contains('/'));
    prop_assert!(!file_name.contains('\\'));
    prop_assert!(!file_name.contains(':'));
    prop_assert!(!file_name.chars().any(char::is_control));
    prop_assert!(is_stamp(name.stamp()));

    let relative = plan.relative_path();
    prop_assert_eq!(relative.clone(), name.relative_path());
    prop_assert_eq!(
        relative.clone(),
        format!(
            "{COMPANION_DIRECTORY}/{}/{SCREENSHOT_DIRECTORY}/{file_name}",
            name.run_id()
        )
    );
    prop_assert!(!relative.starts_with('/'));
    prop_assert!(!relative.starts_with('\\'));
    prop_assert!(!relative.contains('\\'));
    prop_assert!(!relative.contains(':'));

    let components: Vec<&str> = relative.split('/').collect();
    prop_assert_eq!(components.len(), 4);
    prop_assert_eq!(components[0], COMPANION_DIRECTORY);
    prop_assert_eq!(components[1], plan.run_id());
    prop_assert_eq!(components[2], SCREENSHOT_DIRECTORY);
    prop_assert_eq!(components[3], file_name);
    prop_assert!(
        components
            .iter()
            .all(|component| !component.is_empty() && *component != "." && *component != "..")
    );
    Ok(())
}

fn assert_safe_stem(stem: &str) -> Result<(), TestCaseError> {
    prop_assert!(!stem.is_empty());
    prop_assert!(stem.chars().all(|character| character.is_ascii_lowercase()
        || character.is_ascii_digit()
        || character == '-'));
    prop_assert!(!stem.starts_with('-'));
    prop_assert!(!stem.ends_with('-'));
    prop_assert!(!stem.contains('/'));
    prop_assert!(!stem.contains('\\'));
    prop_assert!(!stem.contains('.'));
    prop_assert!(!stem.contains(':'));
    prop_assert!(!stem.chars().any(char::is_control));
    prop_assert_ne!(stem, "..");
    Ok(())
}

fn assert_evidence_matches(
    plan: &ScreenshotPlan,
    evidence: &ScreenshotEvidence,
    source: &ScreenshotSource,
    evidence_id: &str,
    byte_length: u64,
) -> Result<(), TestCaseError> {
    prop_assert_eq!(evidence.id.as_str(), evidence_id);
    prop_assert_eq!(&evidence.relative_path, &plan.relative_path());
    prop_assert_eq!(
        evidence.reference.as_ref(),
        Some(plan.association().reference())
    );
    prop_assert_eq!(
        evidence.prompt_id.as_deref(),
        plan.association().prompt_id()
    );
    prop_assert_eq!(evidence.caption.as_deref(), plan.association().caption());
    prop_assert_eq!(evidence.source.as_str(), source.label());
    prop_assert_eq!(evidence.source_modified_at.as_deref(), source.modified_at());
    prop_assert_eq!(evidence.imported_at.as_str(), plan.imported_at());
    prop_assert_eq!(evidence.byte_length, byte_length);
    prop_assert_eq!(evidence.format, plan.format());
    prop_assert!(evidence.revisions.is_empty());
    Ok(())
}

fn apply_correction(
    evidence: &mut ScreenshotEvidence,
    correction: &CorrectionSpec,
) -> Result<(), TestCaseError> {
    let before = evidence.clone();
    let previous_reference = evidence.reference.clone();
    let new_reference = correction.reference.to_reference();

    evidence.revise_association(
        correction.at.clone(),
        Some(new_reference.clone()),
        correction.reason.clone(),
    );

    // The saved image and its original import metadata survive the
    // correction; only the current association and its history change.
    prop_assert_eq!(&evidence.id, &before.id);
    prop_assert_eq!(&evidence.relative_path, &before.relative_path);
    prop_assert_eq!(&evidence.source, &before.source);
    prop_assert_eq!(&evidence.source_modified_at, &before.source_modified_at);
    prop_assert_eq!(&evidence.imported_at, &before.imported_at);
    prop_assert_eq!(evidence.byte_length, before.byte_length);
    prop_assert_eq!(evidence.format, before.format);
    prop_assert_eq!(&evidence.prompt_id, &before.prompt_id);
    prop_assert_eq!(&evidence.caption, &before.caption);
    prop_assert_eq!(evidence.reference.as_ref(), Some(&new_reference));
    prop_assert_eq!(evidence.revisions.len(), before.revisions.len() + 1);

    let revision = evidence
        .revisions
        .last()
        .expect("the correction was just recorded");
    prop_assert_eq!(revision.at.as_str(), correction.at.as_str());
    prop_assert_eq!(&revision.reason, &correction.reason);
    prop_assert_eq!(
        &revision.previous,
        &serde_json::to_value(previous_reference)
            .map_err(|error| TestCaseError::fail(format!("previous reference: {error}")))?
    );
    prop_assert_eq!(
        &revision.new,
        &serde_json::to_value(Some(new_reference))
            .map_err(|error| TestCaseError::fail(format!("new reference: {error}")))?
    );
    Ok(())
}

fn assert_original_source_unchanged(
    spec: &SourceSpec,
    source: &ScreenshotSource,
    before: &OriginalSourceState,
) -> Result<(), TestCaseError> {
    prop_assert_eq!(&spec.original_state(), before);
    prop_assert_eq!(source.label(), before.label.as_str());
    prop_assert_eq!(source.file_name(), before.file_name.as_deref());
    prop_assert_eq!(source.modified_at(), before.modified_at.as_deref());
    Ok(())
}

fn is_stamp(stamp: &str) -> bool {
    let Some(t_index) = stamp.find('T') else {
        return false;
    };
    let (date, time) = stamp.split_at(t_index);
    let time = time.as_bytes();
    date.len() >= 4
        && date.bytes().all(|byte| byte.is_ascii_digit())
        && time.len() == 12
        && time[0] == b'T'
        && time[1..7].iter().all(u8::is_ascii_digit)
        && time[7] == b'.'
        && time[8..11].iter().all(u8::is_ascii_digit)
        && time[11] == b'Z'
}

// Keep the pure safe-stem helper exercised independently of plan generation.
#[test]
fn generated_safe_stems_are_only_path_safe_components() {
    assert_eq!(safe_stem("../weird\\name.jpg"), "name");
    assert_eq!(
        safe_stem("C:\\shots\\Inventory Grid.jpeg"),
        "inventory-grid"
    );
    assert_eq!(safe_stem("日本語.png"), "image");
}
