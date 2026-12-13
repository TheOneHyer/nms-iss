//! Delivered and future `Checklist_Definition` integration tests.
//!
//! The six delivered TOML files are loaded from the repository with the real
//! schema-2 parser, which also accepts schema 1, then checked against the
//! coverage promised by the probe-session-companion requirements. The
//! schema-2 `pipeline` and `checker` sources are checked too: their pointers
//! must resolve on a serialized `Attempt` or `CheckerResult`, and they must
//! never appear as `user` fields. A synthetic future-Probe definition is loaded
//! from a temporary directory and driven through the same generic session,
//! selector, navigation, evidence, and `Run_Record` APIs. A schema-2 future
//! definition checks that the derived sources load, and a schema-1 copy of a
//! derived source is rejected with the field named. No Probe-specific
//! application behavior is added by these tests.
//!
//! The screenshot import UI is not implemented yet. The future-definition
//! test creates a fixture image and exercises the existing durable
//! `ScreenshotEvidence` association/reference model only; it does not claim
//! clipboard or file-picker import behavior.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use iss_companion::safety::{SafetyRoots, SessionPaths};
use iss_companion::{AttachmentMode, RunStore, SessionCatalog};
use iss_logic::companion_checklist::{
    CROSS_CHECK_OUTCOMES, ChecklistDefinition, ChecklistStep, DefinitionError, DefinitionErrorKind,
    DefinitionId, EvidencePolicy, FieldSource, FieldType, Phase, StepField, parse_definition,
};
use iss_logic::companion_run::{
    Annotation, CheckerReport, CheckerResult, CheckerTrigger, FieldInput, ObservationRecordRef,
    RunRecord, ScreenshotEvidence, ScreenshotFormat, SessionEvidence, SessionIntegrityState,
    validate_field,
};
use iss_logic::companion_selector::{
    self as selector, ObservationReference as SelectorObservationReference, validate_pointer,
};
use iss_logic::companion_session::{
    ChecklistDefinitionSummary, SessionEntryState, SessionHeader, SessionMetadata,
};
use iss_logic::session_log::{self, MarkerData, Record, RecordBody};
use iss_logic::workbench_pipeline::{Attempt, AttemptOutcome, PipelineStep};
use serde_json::{Value, json};

const DELIVERED_PROBES: [&str; 6] = [
    "inventory_layout",
    "reach_watch",
    "take_trace",
    "picker_scroll",
    "item_names",
    "entry_points",
];

const FUTURE_SESSION_ID: &str = "future-probe-session";
const FUTURE_RUN_ID: &str = "future-run-1";
const STARTED_AT: &str = "2026-12-06T15:00:00Z";
const NOW: &str = "2026-12-06T15:05:00Z";

struct LoadedDefinition {
    file_name: String,
    bytes: Vec<u8>,
    definition: ChecklistDefinition,
    id: DefinitionId,
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("repository root")
}

fn load_definition_file(path: &Path) -> LoadedDefinition {
    try_load_definition_file(path)
        .unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

/// Loads one definition through the same parser as the directory loader, but
/// returns the parser error so a rejection test can name the rejected field.
#[allow(clippy::result_large_err)]
fn try_load_definition_file(path: &Path) -> Result<LoadedDefinition, DefinitionError> {
    let bytes = fs::read(path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let file_name = path.display().to_string();
    let definition = parse_definition(&file_name, &bytes)?;
    let id = definition.id(&bytes);
    Ok(LoadedDefinition {
        file_name,
        bytes,
        definition,
        id,
    })
}

/// Test-local generic directory loader. Production directory loading is a
/// separate task; these tests deliberately use only the real parser and
/// returned definitions.
fn load_definition_dir(directory: &Path) -> Vec<LoadedDefinition> {
    let mut paths = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("read {}: {error}", directory.display()))
        .map(|entry| entry.expect("definition directory entry").path())
        .filter(|path| path.extension() == Some(OsStr::new("toml")))
        .collect::<Vec<_>>();
    paths.sort();
    paths
        .iter()
        .map(|path| load_definition_file(path))
        .collect()
}

fn delivered_definitions() -> Vec<LoadedDefinition> {
    let directory = repo_root().join("docs").join("testing").join("checklists");
    let definitions = load_definition_dir(&directory);
    assert_eq!(
        definitions.len(),
        DELIVERED_PROBES.len(),
        "expected one TOML per delivered Probe"
    );
    definitions
}

fn named_definition<'a>(definitions: &'a [LoadedDefinition], name: &str) -> &'a LoadedDefinition {
    definitions
        .iter()
        .find(|loaded| loaded.definition.name == name)
        .unwrap_or_else(|| panic!("missing delivered definition `{name}`"))
}

fn step<'a>(definition: &'a ChecklistDefinition, step_id: &str) -> &'a ChecklistStep {
    definition
        .steps
        .iter()
        .find(|step| step.id == step_id)
        .unwrap_or_else(|| panic!("{} has no step `{step_id}`", definition.name))
}

fn field<'a>(definition: &'a ChecklistDefinition, step_id: &str, field_id: &str) -> &'a StepField {
    step(definition, step_id)
        .fields
        .iter()
        .find(|field| field.id == field_id)
        .unwrap_or_else(|| {
            panic!(
                "{} step `{step_id}` has no field `{field_id}`",
                definition.name
            )
        })
}

fn assert_has_selectors(definition: &ChecklistDefinition, expected: &[&str]) {
    for selector in expected {
        assert!(
            definition.selectors.contains_key(*selector),
            "{} is missing selector `{selector}`",
            definition.name
        );
    }
}

fn assert_has_steps(definition: &ChecklistDefinition, expected: &[&str]) {
    for step_id in expected {
        assert!(
            definition.steps.iter().any(|step| step.id == *step_id),
            "{} is missing step `{step_id}`",
            definition.name
        );
    }
}

fn assert_user_field(definition: &ChecklistDefinition, step_id: &str, field_id: &str) {
    let field = field(definition, step_id, field_id);
    assert_eq!(
        field.source,
        FieldSource::User,
        "{}.{step_id}.{field_id} must be user-observed",
        definition.name
    );
    assert!(field.metadata_pointer.is_none());
    assert!(field.selector.is_none());
    assert!(field.value_pointer.is_none());
}

fn assert_log_field(
    definition: &ChecklistDefinition,
    step_id: &str,
    field_id: &str,
    expected_selector: &str,
) {
    let field = field(definition, step_id, field_id);
    assert_eq!(
        field.source,
        FieldSource::Log,
        "{}.{step_id}.{field_id} must be log-derived",
        definition.name
    );
    assert_eq!(field.selector.as_deref(), Some(expected_selector));
    assert!(field.metadata_pointer.is_none());
}

fn selector_has_integer(
    definition: &ChecklistDefinition,
    selector_id: &str,
    pointer: &str,
    expected: i64,
) {
    let selector = &definition.selectors[selector_id];
    assert!(
        selector.matches.iter().any(|rule| {
            rule.pointer == pointer
                && rule.equals.as_ref().and_then(toml::Value::as_integer) == Some(expected)
        }),
        "{} selector `{selector_id}` must match {pointer} = {expected}",
        definition.name
    );
}

fn selector_has_string(
    definition: &ChecklistDefinition,
    selector_id: &str,
    pointer: &str,
    expected: &str,
) {
    let selector = &definition.selectors[selector_id];
    assert!(
        selector.matches.iter().any(|rule| {
            rule.pointer == pointer
                && rule.equals.as_ref().and_then(toml::Value::as_str) == Some(expected)
        }),
        "{} selector `{selector_id}` must match {pointer} = {expected:?}",
        definition.name
    );
}

fn assert_source_anchor(repo_root: &Path, definition_name: &str, source: &str) {
    assert_ne!(source.trim(), "", "{definition_name} has an empty source");
    assert!(
        !source.starts_with('/') && !source.starts_with('\\') && !source.contains(":\\"),
        "{definition_name} source must be repository-relative: {source}"
    );
    let (path, anchor) = source
        .split_once('#')
        .map_or((source, None), |(path, anchor)| (path, Some(anchor)));
    assert!(
        path.starts_with("docs/testing/"),
        "{definition_name} source must point into docs/testing: {source}"
    );
    assert!(
        !path.split('/').any(|segment| segment == ".."),
        "{definition_name} source must not traverse: {source}"
    );
    assert!(
        repo_root.join(path).is_file(),
        "{definition_name} source file does not exist: {source}"
    );
    if let Some(anchor) = anchor {
        assert_ne!(
            anchor.trim(),
            "",
            "{definition_name} has an empty source anchor: {source}"
        );
    }
}

#[allow(clippy::too_many_lines)]
fn assert_selector_references(definition: &ChecklistDefinition) {
    for (selector_id, selector) in &definition.selectors {
        assert!(
            selector.probe.as_ref().is_none_or(|probe| {
                definition.probes.iter().any(|candidate| candidate == probe)
            }),
            "{} selector `{selector_id}` names an uncovered Probe",
            definition.name
        );
    }

    for step in &definition.steps {
        for observation in &step.observations {
            assert!(
                definition.selectors.contains_key(&observation.selector),
                "{} step `{}` references unknown observation selector `{}`",
                definition.name,
                step.id,
                observation.selector
            );
        }
        for field in &step.fields {
            match &field.source {
                FieldSource::User => {
                    assert!(field.metadata_pointer.is_none());
                    assert!(field.selector.is_none());
                    assert!(field.value_pointer.is_none());
                }
                FieldSource::Metadata => {
                    let pointer = field.metadata_pointer.as_deref().unwrap_or_else(|| {
                        panic!(
                            "{} step `{}` metadata field `{}` lacks its pointer",
                            definition.name, step.id, field.id
                        )
                    });
                    validate_pointer(pointer).unwrap_or_else(|error| {
                        panic!(
                            "{} step `{}` metadata field `{}`: {error}",
                            definition.name, step.id, field.id
                        )
                    });
                    assert!(field.selector.is_none());
                    assert!(field.value_pointer.is_none());
                }
                FieldSource::Log => {
                    let selector = field.selector.as_deref().unwrap_or_else(|| {
                        panic!(
                            "{} step `{}` log field `{}` lacks its selector",
                            definition.name, step.id, field.id
                        )
                    });
                    assert!(
                        definition.selectors.contains_key(selector),
                        "{} step `{}` log field `{}` references unknown selector `{selector}`",
                        definition.name,
                        step.id,
                        field.id
                    );
                    let pointer = field.value_pointer.as_deref().unwrap_or_else(|| {
                        panic!(
                            "{} step `{}` log field `{}` lacks its value pointer",
                            definition.name, step.id, field.id
                        )
                    });
                    validate_pointer(pointer).unwrap_or_else(|error| {
                        panic!(
                            "{} step `{}` log field `{}`: {error}",
                            definition.name, step.id, field.id
                        )
                    });
                    assert!(field.metadata_pointer.is_none());
                }
                FieldSource::Pipeline {
                    pipeline_step,
                    value_pointer,
                } => {
                    assert!(
                        !pipeline_step.trim().is_empty(),
                        "{} step `{}` pipeline field `{}` lacks its pipeline step",
                        definition.name,
                        step.id,
                        field.id
                    );
                    validate_pointer(value_pointer).unwrap_or_else(|error| {
                        panic!(
                            "{} step `{}` pipeline field `{}`: {error}",
                            definition.name, step.id, field.id
                        )
                    });
                    assert!(field.metadata_pointer.is_none());
                    assert!(field.selector.is_none());
                    assert!(field.value_pointer.is_none());
                }
                FieldSource::Checker { value_pointer } => {
                    validate_pointer(value_pointer).unwrap_or_else(|error| {
                        panic!(
                            "{} step `{}` checker field `{}`: {error}",
                            definition.name, step.id, field.id
                        )
                    });
                    assert!(field.metadata_pointer.is_none());
                    assert!(field.selector.is_none());
                    assert!(field.value_pointer.is_none());
                }
            }
        }
        for screenshot in &step.screenshots {
            assert!(
                definition.selectors.contains_key(&screenshot.association),
                "{} step `{}` screenshot `{}` references unknown selector `{}`",
                definition.name,
                step.id,
                screenshot.id,
                screenshot.association
            );
            assert_ne!(screenshot.prompt.trim(), "");
        }
        for cross_check in &step.cross_checks {
            assert!(
                definition.selectors.contains_key(&cross_check.selector),
                "{} step `{}` Cross_Check `{}` references unknown selector `{}`",
                definition.name,
                step.id,
                cross_check.id,
                cross_check.selector
            );
            validate_pointer(&cross_check.value_pointer).unwrap_or_else(|error| {
                panic!(
                    "{} step `{}` Cross_Check `{}`: {error}",
                    definition.name, step.id, cross_check.id
                )
            });
            assert_ne!(cross_check.ui_prompt.trim(), "");
            assert_ne!(cross_check.probe_prompt.trim(), "");
            let expected_outcomes = CROSS_CHECK_OUTCOMES
                .iter()
                .map(|outcome| (*outcome).to_owned())
                .collect::<Vec<_>>();
            assert_eq!(cross_check.outcomes, expected_outcomes);
        }
    }
}

fn assert_evidence_policy_matches(definition: &ChecklistDefinition) {
    for step in &definition.steps {
        let EvidencePolicy {
            required_markers,
            observations,
            required_fields,
            required_screenshots,
            required_cross_checks,
            allow_not_covered,
        } = step.evidence_policy();
        assert_eq!(required_markers, step.required_markers);
        assert_eq!(observations, step.observations);
        assert_eq!(
            required_fields,
            step.fields
                .iter()
                .filter(|field| field.required)
                .map(|field| field.id.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            required_screenshots,
            step.screenshots
                .iter()
                .filter(|screenshot| screenshot.required)
                .map(|screenshot| screenshot.id.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            required_cross_checks,
            step.cross_checks
                .iter()
                .filter(|cross_check| cross_check.required_reference)
                .map(|cross_check| cross_check.id.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(allow_not_covered, step.allow_not_covered);
    }
}

fn persistence_phases(definition: &ChecklistDefinition) -> Vec<Phase> {
    definition
        .steps
        .iter()
        .map(|step| step.phase)
        .filter(|phase| phase.is_persistence())
        .collect()
}

#[test]
fn delivered_definitions_parse_and_cover_exactly_the_six_probes() {
    let definitions = delivered_definitions();
    let root = repo_root();

    for (probe, section) in [
        ("inventory_layout", "1-inventory_layout"),
        ("reach_watch", "2-reach_watch"),
        ("take_trace", "3-take_trace"),
        ("picker_scroll", "4-picker_scroll"),
        ("item_names", "5-item_names"),
        ("entry_points", "6-entry_points"),
    ] {
        let matching = definitions
            .iter()
            .filter(|loaded| {
                ChecklistDefinitionSummary::new(
                    &loaded.definition.name,
                    loaded.definition.probes.clone(),
                )
                .covers_any(&[probe.to_owned()])
            })
            .collect::<Vec<_>>();
        assert_eq!(
            matching.len(),
            1,
            "exactly one compatible definition is required for {probe}"
        );

        let loaded = matching[0];
        assert!(
            loaded.file_name.ends_with(&format!("{probe}.toml")),
            "unexpected definition file name: {}",
            loaded.file_name
        );
        assert_eq!(loaded.definition.schema, 2);
        assert_eq!(loaded.definition.version, 2);
        assert_eq!(loaded.definition.name, probe);
        assert_eq!(loaded.definition.probes, vec![probe.to_owned()]);
        assert_eq!(
            loaded.definition.source,
            format!("docs/testing/probe-sessions.md#{section}")
        );
        assert_source_anchor(&root, probe, &loaded.definition.source);
        assert_eq!(loaded.id.name, probe);
        assert_eq!(loaded.id.version, loaded.definition.version);
        assert_eq!(loaded.id.schema, loaded.definition.schema);
        assert_eq!(loaded.id.sha256.len(), 64);
        assert!(
            loaded
                .id
                .sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        );
        assert_eq!(
            loaded.id,
            DefinitionId::from_definition(&loaded.definition, &loaded.bytes)
        );
        assert_ne!(
            loaded.definition.title.trim(),
            "",
            "{probe} must have a title"
        );
        assert!(
            !loaded.definition.steps.is_empty() && !loaded.definition.selectors.is_empty(),
            "{probe} must provide a renderable checklist"
        );
    }

    let names = definitions
        .iter()
        .map(|loaded| loaded.definition.name.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        names,
        DELIVERED_PROBES
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
    );
}

#[test]
fn delivered_definitions_have_source_anchors_and_resolvable_selector_references() {
    let root = repo_root();
    for loaded in delivered_definitions() {
        assert_source_anchor(&root, &loaded.definition.name, &loaded.definition.source);
        for step in &loaded.definition.steps {
            assert_source_anchor(
                &root,
                &format!("{} step `{}`", loaded.definition.name, step.id),
                &step.source,
            );
        }
        assert_selector_references(&loaded.definition);
    }
}

#[test]
fn delivered_user_ui_fields_never_have_metadata_or_log_sources() {
    for loaded in delivered_definitions() {
        let definition = &loaded.definition;
        let user_fields = definition
            .steps
            .iter()
            .flat_map(|step| &step.fields)
            .filter(|field| field.source == FieldSource::User)
            .collect::<Vec<_>>();
        assert!(
            !user_fields.is_empty(),
            "{} must declare user-observed values",
            definition.name
        );
        for field in user_fields {
            assert!(field.metadata_pointer.is_none(), "{}", field.id);
            assert!(field.selector.is_none(), "{}", field.id);
            assert!(field.value_pointer.is_none(), "{}", field.id);
            assert_ne!(field.label.trim(), "", "{}", field.id);
        }
        assert!(
            definition
                .steps
                .iter()
                .flat_map(|step| &step.fields)
                .any(|field| field.source == FieldSource::Metadata),
            "{} must keep Session_Metadata provenance available",
            definition.name
        );
    }
}

#[test]
fn delivered_definitions_include_screenshots_cross_checks_and_evidence_policies() {
    let definitions = delivered_definitions();
    let mut saw_required_screenshot = false;
    let mut saw_optional_screenshot = false;

    for loaded in &definitions {
        let definition = &loaded.definition;
        assert!(
            definition
                .steps
                .iter()
                .any(|step| !step.screenshots.is_empty()),
            "{} must provide screenshot prompts",
            definition.name
        );
        assert!(
            definition
                .steps
                .iter()
                .any(|step| !step.cross_checks.is_empty()),
            "{} must provide Cross_Checks",
            definition.name
        );
        assert!(
            definition
                .steps
                .iter()
                .flat_map(|step| &step.cross_checks)
                .any(|cross_check| cross_check.required_reference),
            "{} must require at least one Cross_Check reference",
            definition.name
        );
        assert!(
            definition
                .steps
                .iter()
                .flat_map(|step| &step.cross_checks)
                .any(|cross_check| !cross_check.required_reference),
            "{} must include an optional Cross_Check reference",
            definition.name
        );
        assert!(
            definition
                .steps
                .iter()
                .any(|step| step.required_markers > 0),
            "{} must require markers",
            definition.name
        );
        assert!(
            definition
                .steps
                .iter()
                .flat_map(|step| &step.observations)
                .any(|observation| observation.min_count > 0),
            "{} must require Probe observations",
            definition.name
        );
        assert!(
            definition
                .steps
                .iter()
                .flat_map(|step| &step.observations)
                .any(|observation| observation.min_count == 0),
            "{} must retain optional observations",
            definition.name
        );
        assert!(
            definition
                .steps
                .iter()
                .flat_map(|step| &step.fields)
                .any(|field| field.required),
            "{} must require declared fields",
            definition.name
        );
        assert!(
            definition
                .steps
                .iter()
                .flat_map(|step| &step.fields)
                .any(|field| !field.required),
            "{} must distinguish optional fields",
            definition.name
        );
        assert!(
            definition.steps.iter().any(|step| step.allow_not_covered),
            "{} must provide a recorded not-covered path",
            definition.name
        );
        assert_evidence_policy_matches(definition);
    }

    for screenshot in definitions
        .iter()
        .flat_map(|loaded| &loaded.definition.steps)
        .flat_map(|step| &step.screenshots)
    {
        saw_required_screenshot |= screenshot.required;
        saw_optional_screenshot |= !screenshot.required;
    }
    assert!(saw_required_screenshot, "a required screenshot is needed");
    assert!(saw_optional_screenshot, "an optional screenshot is needed");
}

#[test]
fn delivered_definitions_end_with_save_reload_dump_compare_order() {
    for loaded in delivered_definitions() {
        let phases = persistence_phases(&loaded.definition);
        assert_eq!(
            phases.first(),
            Some(&Phase::PersistenceSave),
            "{} must start with save",
            loaded.definition.name
        );
        assert_eq!(
            phases.get(1),
            Some(&Phase::PersistenceReload),
            "{} must reload after save",
            loaded.definition.name
        );
        assert_eq!(
            phases.last(),
            Some(&Phase::PersistenceCompare),
            "{} must finish with compare",
            loaded.definition.name
        );
        assert!(
            phases.contains(&Phase::PersistenceDump),
            "{} must include a post-reload dump",
            loaded.definition.name
        );
        assert_eq!(
            phases
                .iter()
                .filter(|phase| **phase == Phase::PersistenceSave)
                .count(),
            1
        );
        assert_eq!(
            phases
                .iter()
                .filter(|phase| **phase == Phase::PersistenceReload)
                .count(),
            1
        );
        assert_eq!(
            phases
                .iter()
                .filter(|phase| **phase == Phase::PersistenceCompare)
                .count(),
            1
        );
        assert!(
            phases[2..phases.len() - 1]
                .iter()
                .all(|phase| *phase == Phase::PersistenceDump),
            "{} may only repeat dump between reload and compare: {phases:?}",
            loaded.definition.name
        );
        let save_order = loaded
            .definition
            .steps
            .iter()
            .find(|step| step.phase == Phase::PersistenceSave)
            .expect("save step")
            .order;
        assert!(
            loaded
                .definition
                .steps
                .iter()
                .filter(|step| step.phase.is_persistence())
                .all(|step| step.order >= save_order),
            "{} persistence steps must be the final ordered procedure",
            loaded.definition.name
        );
    }
}

#[test]
fn inventory_layout_covers_all_views_and_visible_ui_values() {
    let definitions = delivered_definitions();
    let definition = &named_definition(&definitions, "inventory_layout").definition;
    assert_has_selectors(
        definition,
        &[
            "marker",
            "player_state",
            "snapshot_complete",
            "exosuit_general_store",
            "exosuit_technology_store",
            "exosuit_cargo_store",
            "multi_tool_store",
            "ship_inventory_store",
            "vehicle_inventory_store",
            "freighter_store",
            "storage_container_store",
        ],
    );
    assert_has_steps(
        definition,
        &[
            "main-menu-snapshot",
            "stable-world-baseline",
            "exosuit-general",
            "exosuit-technology",
            "exosuit-cargo",
            "multi-tool",
            "ship-inventory",
            "vehicle-exocraft",
            "freighter",
            "storage-container",
            "persistence-dump",
        ],
    );
    for (step_id, field_id) in [
        ("exosuit-general", "exosuit-general.columns"),
        ("exosuit-general", "exosuit-general.substance-name"),
        ("exosuit-general", "exosuit-general.stack-limit"),
        ("exosuit-technology", "exosuit-technology.charge"),
        ("vehicle-exocraft", "vehicle.columns"),
        ("freighter", "freighter.capacity"),
        ("storage-container", "storage-container.name"),
    ] {
        assert_user_field(definition, step_id, field_id);
    }
    assert_log_field(
        definition,
        "exosuit-general",
        "exosuit-general.probe-capacity",
        "exosuit_general_store",
    );
}

#[test]
fn reach_watch_covers_transitions_cadence_and_loaded_container_observations() {
    let definitions = delivered_definitions();
    let definition = &named_definition(&definitions, "reach_watch").definition;
    assert_has_selectors(
        definition,
        &[
            "marker",
            "location_sample",
            "marker_location",
            "list_sample",
            "list_choices",
            "list_object_chests",
            "list_reachable_helper",
        ],
    );
    assert_has_steps(
        definition,
        &[
            "base-interior-baseline",
            "base-other-floor",
            "base-exit-boundary",
            "outside-wall-blocked",
            "outside-clear-sight",
            "freighter-entry",
            "freighter-exit",
            "ship-entry",
            "ship-exit",
            "cadence-quiet",
            "cadence-active",
            "loaded-versus-listed",
            "persistence-compare",
        ],
    );
    for (step_id, field_id) in [
        ("base-interior-baseline", "ui.accessible-containers"),
        ("base-interior-baseline", "ui.container-count"),
        ("base-other-floor", "floor.position"),
        ("base-exit-boundary", "exit.boundary-indication"),
        ("cadence-quiet", "quiet.duration"),
        ("cadence-active", "active.location-change-count"),
        ("loaded-versus-listed", "loaded.container-name"),
    ] {
        assert_user_field(definition, step_id, field_id);
    }
    assert_log_field(
        definition,
        "base-interior-baseline",
        "probe.listed-count",
        "list_sample",
    );
}

#[test]
fn take_trace_covers_partial_stack_fill_full_and_unchanged_outcome() {
    let definitions = delivered_definitions();
    let definition = &named_definition(&definitions, "take_trace").definition;
    assert_has_selectors(
        definition,
        &[
            "marker",
            "take_trace_calls",
            "inventory_add",
            "inventory_remove",
            "inventory_take",
            "quick_transfer",
        ],
    );
    assert_has_steps(
        definition,
        &[
            "procedure-partial",
            "procedure-stack-fill",
            "procedure-full-inventory",
            "persistence-dump",
            "persistence-compare",
        ],
    );
    for (step_id, field_id) in [
        ("procedure-partial", "partial.source-amount-before"),
        ("procedure-partial", "partial.destination-amount-after"),
        ("procedure-stack-fill", "stack-fill.destination-max"),
        ("procedure-full-inventory", "full-inventory.outcome"),
    ] {
        assert_user_field(definition, step_id, field_id);
    }
    let outcome = field(
        definition,
        "procedure-full-inventory",
        "full-inventory.outcome",
    );
    assert!(
        outcome
            .allowed
            .iter()
            .any(|value| value == "unchanged-no-hooked-call"),
        "the full-inventory case must retain the unchanged-state outcome"
    );
    assert_log_field(
        definition,
        "procedure-partial",
        "partial.probe-sequence",
        "take_trace_calls",
    );
    assert_log_field(
        definition,
        "procedure-stack-fill",
        "stack-fill.probe-sequence",
        "take_trace_calls",
    );
}

#[test]
fn picker_scroll_covers_mouse_controller_and_separate_inventory_popup_offsets() {
    let definitions = delivered_definitions();
    let definition = &named_definition(&definitions, "picker_scroll").definition;
    assert_has_selectors(
        definition,
        &[
            "marker",
            "inventory_page_scroll",
            "picker_popup_scroll",
            "picker_popup_predicate",
            "picker_popup_read_failure",
        ],
    );
    assert_has_steps(
        definition,
        &[
            "inventory-wheel",
            "inventory-controller",
            "picker-wheel",
            "picker-controller",
            "picker-reopen",
            "persistence-dump-inventory",
            "persistence-dump-picker",
            "persistence-compare",
        ],
    );
    for (step_id, field_id) in [
        ("inventory-wheel", "inventory.wheel-down.first-visible"),
        ("inventory-wheel", "inventory.wheel-down.direction"),
        ("inventory-controller", "inventory.controller.input"),
        ("picker-wheel", "picker.wheel-down.first-visible"),
        ("picker-wheel", "picker.wheel-down.direction"),
        ("picker-controller", "picker.controller.input"),
        ("picker-reopen", "picker.reopen.returned-category"),
    ] {
        assert_user_field(definition, step_id, field_id);
    }
    assert_log_field(
        definition,
        "inventory-wheel",
        "inventory.wheel-down.scroll-offset",
        "inventory_page_scroll",
    );
    assert_log_field(
        definition,
        "picker-wheel",
        "picker.wheel-down.popup-value",
        "picker_popup_scroll",
    );
}

#[test]
fn item_names_covers_custom_default_custom_snapshots_and_fallback_text() {
    let definitions = delivered_definitions();
    let definition = &named_definition(&definitions, "item_names").definition;
    assert_has_selectors(
        definition,
        &[
            "marker",
            "f7_snapshot",
            "exosuit_general_store",
            "exosuit_technology_store",
            "exosuit_cargo_store",
            "storage_container_store",
            "product_definition",
            "substance_definition",
            "technology_definition",
            "text_pair",
            "storage_name_text_pair",
        ],
    );
    selector_has_string(
        definition,
        "storage_container_store",
        "/data/array",
        "mInventories",
    );
    selector_has_integer(
        definition,
        "storage_container_store",
        "/data/store_index",
        12,
    );
    assert_has_steps(
        definition,
        &[
            "procedure-alpha-text-lookups",
            "procedure-snapshot-1-general",
            "procedure-snapshot-2-alpha",
            "procedure-snapshot-3-technology",
            "procedure-snapshot-4-fallback",
            "procedure-snapshot-5-beta",
            "procedure-cleanup",
            "persistence-dump",
        ],
    );
    for (step_id, field_id) in [
        ("procedure-alpha-text-lookups", "alpha.ui-name"),
        ("procedure-snapshot-2-alpha", "snap2.ui-container-title"),
        ("procedure-snapshot-4-fallback", "snap4.fallback-ui-title"),
        ("procedure-snapshot-5-beta", "snap5.ui-container-title"),
        ("persistence-dump", "post-reload.container-ui-title"),
    ] {
        assert_user_field(definition, step_id, field_id);
    }
    assert_log_field(
        definition,
        "procedure-snapshot-4-fallback",
        "snap4.fallback-id",
        "storage_container_store",
    );
    assert_log_field(
        definition,
        "procedure-snapshot-4-fallback",
        "snap4.fallback-string",
        "storage_container_store",
    );
}

#[test]
fn entry_points_covers_windows_candidates_sort_and_idle_intervals() {
    let definitions = delivered_definitions();
    let definition = &named_definition(&definitions, "entry_points").definition;
    assert_has_selectors(
        definition,
        &[
            "marker",
            "entry_window",
            "entry_candidate",
            "per_frame_window",
            "inventory_page_window",
            "app_update",
            "fsm_update",
            "clock_update",
            "inventory_slots",
            "inventory_sort",
            "frontend_set_page",
            "frontend_activate",
            "entry_points_skipped_hook",
            "entry_points_anomaly",
        ],
    );
    assert_has_steps(
        definition,
        &[
            "procedure-main-menu",
            "procedure-world-idle",
            "procedure-movement",
            "procedure-inventory-open",
            "procedure-frontend-page",
            "procedure-game-sort",
            "procedure-repeated-open-close",
            "procedure-extended-idle",
            "persistence-dump",
            "persistence-compare",
        ],
    );
    for (step_id, field_id) in [
        ("procedure-main-menu", "main-menu.app.user-count"),
        ("procedure-main-menu", "main-menu.app.user-thread"),
        ("procedure-main-menu", "main-menu.app.user-timing"),
        ("procedure-game-sort", "sort.pre-order"),
        ("procedure-game-sort", "sort.post-order"),
        ("procedure-game-sort", "sort.order-changed"),
        ("procedure-extended-idle", "extended.inventory-idle-seconds"),
        ("procedure-extended-idle", "extended.world-idle-seconds"),
    ] {
        assert_user_field(definition, step_id, field_id);
    }
    for field_id in [
        "main-menu.app.count",
        "main-menu.app.thread-id",
        "main-menu.app.window-start",
        "main-menu.app.window-end",
    ] {
        assert_log_field(definition, "procedure-main-menu", field_id, "app_update");
    }
}

/// The terminal Attempt outcomes a `pipeline` field may hold. `running` is
/// never a checklist value.
const TERMINAL_OUTCOMES: [AttemptOutcome; 5] = [
    AttemptOutcome::Passed,
    AttemptOutcome::Failed,
    AttemptOutcome::TimedOut,
    AttemptOutcome::Cancelled,
    AttemptOutcome::LaunchError,
];

/// Every `pipeline` declaration in the delivered definitions, as task 23.1
/// placed them: (Probe, step id, field id, pipeline step).
const DELIVERED_PIPELINE_FIELDS: &[(&str, &str, &str, &str)] = &[
    (
        "inventory_layout",
        "preflight-automated-checks",
        "checks.dev-check",
        "check",
    ),
    (
        "inventory_layout",
        "preflight-automated-checks",
        "checks.test-probes",
        "test-probes",
    ),
    (
        "inventory_layout",
        "preflight-automated-checks",
        "checks.dry-run",
        "dry-run",
    ),
    (
        "inventory_layout",
        "preflight-session-start",
        "session.real-run",
        "real-run",
    ),
    (
        "entry_points",
        "preflight-automated-checks",
        "checks.dev-check",
        "check",
    ),
    (
        "entry_points",
        "preflight-automated-checks",
        "checks.test-probes",
        "test-probes",
    ),
    (
        "entry_points",
        "preflight-automated-checks",
        "checks.dry-run",
        "dry-run",
    ),
    (
        "entry_points",
        "preflight-session",
        "session.real-run",
        "real-run",
    ),
    (
        "item_names",
        "preflight-automated-checks",
        "checks.dev-check",
        "check",
    ),
    (
        "item_names",
        "preflight-automated-checks",
        "checks.test-probes",
        "test-probes",
    ),
    (
        "item_names",
        "preflight-automated-checks",
        "checks.dry-run",
        "dry-run",
    ),
    (
        "item_names",
        "preflight-session",
        "session.real-run",
        "real-run",
    ),
    (
        "picker_scroll",
        "preflight-test-save",
        "checks.dev-check",
        "check",
    ),
    (
        "picker_scroll",
        "preflight-test-save",
        "checks.test-probes",
        "test-probes",
    ),
    (
        "picker_scroll",
        "preflight-test-save",
        "checks.dry-run",
        "dry-run",
    ),
    (
        "reach_watch",
        "preflight-session-gates",
        "preflight.dev-check",
        "check",
    ),
    (
        "reach_watch",
        "preflight-session-gates",
        "preflight.test-probes",
        "test-probes",
    ),
    (
        "reach_watch",
        "preflight-session-gates",
        "preflight.dry-run",
        "dry-run",
    ),
    (
        "take_trace",
        "preflight-test-save",
        "checks.dev-check",
        "check",
    ),
    (
        "take_trace",
        "preflight-test-save",
        "checks.test-probes",
        "test-probes",
    ),
    (
        "take_trace",
        "preflight-test-save",
        "checks.dry-run",
        "dry-run",
    ),
];

/// The `checker` fields that every delivered definition declares, as task
/// 23.1 placed them: (Probe, step id, field id, value pointer).
const DELIVERED_CHECKER_FIELDS: &[(&str, &str, &str, &str)] = &[
    (
        "entry_points",
        "probe-check",
        "probe-check.exit-code",
        "/exit_code",
    ),
    (
        "entry_points",
        "probe-check",
        "probe-check.valid",
        "/report/valid",
    ),
    (
        "inventory_layout",
        "probe-check",
        "probe-check.exit-code",
        "/exit_code",
    ),
    (
        "inventory_layout",
        "probe-check",
        "probe-check.valid",
        "/report/valid",
    ),
    (
        "item_names",
        "persistence-compare",
        "probe-check.exit-code",
        "/exit_code",
    ),
    (
        "item_names",
        "persistence-compare",
        "probe-check.valid",
        "/report/valid",
    ),
    (
        "picker_scroll",
        "probe-check",
        "probe-check.exit-code",
        "/exit_code",
    ),
    (
        "picker_scroll",
        "probe-check",
        "probe-check.valid",
        "/report/valid",
    ),
    (
        "reach_watch",
        "probe-check",
        "probe-check.exit-code",
        "/exit_code",
    ),
    (
        "reach_watch",
        "probe-check",
        "probe-check.valid",
        "/report/valid",
    ),
    (
        "take_trace",
        "persistence-compare",
        "probe-check.exit-code",
        "/exit_code",
    ),
    (
        "take_trace",
        "persistence-compare",
        "probe-check.valid",
        "/report/valid",
    ),
];

/// Fields that must stay `user`: (Probe, category, step id, field id). The
/// categories are the `Test_Save` identity, one game UI value, and the review
/// verdict of the comparison.
const RETAINED_USER_FIELDS: &[(&str, &str, &str, &str)] = &[
    (
        "entry_points",
        "Test_Save",
        "preflight-test-save",
        "test-save.account",
    ),
    (
        "entry_points",
        "Test_Save",
        "preflight-test-save",
        "test-save.slot-marker",
    ),
    (
        "inventory_layout",
        "Test_Save",
        "preflight-test-save",
        "test-save.account",
    ),
    (
        "inventory_layout",
        "Test_Save",
        "preflight-test-save",
        "test-save.slot-marker",
    ),
    (
        "item_names",
        "Test_Save",
        "preflight-test-save",
        "test-save.account",
    ),
    (
        "item_names",
        "Test_Save",
        "preflight-test-save",
        "test-save.slot-marker",
    ),
    (
        "picker_scroll",
        "Test_Save",
        "preflight-test-save",
        "test-save.account",
    ),
    (
        "picker_scroll",
        "Test_Save",
        "preflight-test-save",
        "test-save.slot-marker",
    ),
    (
        "reach_watch",
        "Test_Save",
        "preflight-test-save",
        "test-save.account",
    ),
    (
        "reach_watch",
        "Test_Save",
        "preflight-test-save",
        "test-save.slot-marker",
    ),
    (
        "take_trace",
        "Test_Save",
        "preflight-test-save",
        "test-save.account",
    ),
    (
        "take_trace",
        "Test_Save",
        "preflight-test-save",
        "test-save.slot-marker",
    ),
    (
        "entry_points",
        "game UI",
        "procedure-main-menu",
        "main-menu.app.user-count",
    ),
    (
        "inventory_layout",
        "game UI",
        "exosuit-general",
        "exosuit-general.columns",
    ),
    (
        "item_names",
        "game UI",
        "procedure-alpha-text-lookups",
        "alpha.ui-name",
    ),
    (
        "picker_scroll",
        "game UI",
        "inventory-wheel",
        "inventory.wheel-down.first-visible",
    ),
    (
        "reach_watch",
        "game UI",
        "base-interior-baseline",
        "ui.container-count",
    ),
    (
        "take_trace",
        "game UI",
        "procedure-partial",
        "partial.source-amount-before",
    ),
    (
        "entry_points",
        "review",
        "persistence-compare",
        "persistence.overall-result",
    ),
    (
        "inventory_layout",
        "review",
        "persistence-compare",
        "compare.result",
    ),
    (
        "item_names",
        "review",
        "persistence-compare",
        "persistence.overall-result",
    ),
    (
        "picker_scroll",
        "review",
        "persistence-compare",
        "compare.result",
    ),
    (
        "reach_watch",
        "review",
        "persistence-compare",
        "persistence.overall-result",
    ),
    (
        "take_trace",
        "review",
        "persistence-compare",
        "persistence.partial-comparison",
    ),
];

fn pipeline_fields(definition: &ChecklistDefinition) -> Vec<(&ChecklistStep, &StepField)> {
    definition
        .steps
        .iter()
        .flat_map(|step| step.fields.iter().map(move |field| (step, field)))
        .filter(|(_, field)| matches!(field.source, FieldSource::Pipeline { .. }))
        .collect()
}

fn checker_fields(definition: &ChecklistDefinition) -> Vec<(&ChecklistStep, &StepField)> {
    definition
        .steps
        .iter()
        .flat_map(|step| step.fields.iter().map(move |field| (step, field)))
        .filter(|(_, field)| matches!(field.source, FieldSource::Checker { .. }))
        .collect()
}

fn write_fixture(directory: &Path, file_name: &str, text: &str) -> PathBuf {
    let path = directory.join(file_name);
    fs::write(&path, text).unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
    path
}

/// A passed `probe-check` run as the `Run_Record` stores it. Every delivered
/// `checker` pointer must resolve on this value.
fn checker_result_fixture() -> CheckerResult {
    CheckerResult {
        trigger: CheckerTrigger::SessionEnd,
        args: Vec::new(),
        started_at: STARTED_AT.to_owned(),
        ended_at: NOW.to_owned(),
        exit_code: 0,
        log_length: 128,
        log_sha256: "0".repeat(64),
        report: Some(CheckerReport {
            valid: true,
            ..CheckerReport::default()
        }),
        raw_stdout_ref: "pipeline/probe-check-stdout.txt".to_owned(),
        raw_stderr_ref: "pipeline/probe-check-stderr.txt".to_owned(),
    }
}

/// Checks a `pipeline` field's allowed values against the terminal Attempt
/// outcomes, and resolves its `value_pointer` on a serialized `Attempt` for
/// each outcome.
fn assert_pipeline_field_resolves(definition_name: &str, field: &StepField) {
    let FieldSource::Pipeline {
        pipeline_step,
        value_pointer,
    } = &field.source
    else {
        panic!("{definition_name}.{} is not a pipeline field", field.id);
    };
    let parsed_step = PipelineStep::parse(pipeline_step).unwrap_or_else(|| {
        panic!(
            "{definition_name}.{} names unknown pipeline step `{pipeline_step}`",
            field.id
        )
    });
    assert_eq!(
        field.field_type,
        FieldType::Enum,
        "{definition_name}.{} must be an enum",
        field.id
    );
    validate_pointer(value_pointer)
        .unwrap_or_else(|error| panic!("{definition_name}.{}: {error}", field.id));

    let mut declared = field.allowed.clone();
    declared.sort();
    let mut terminal = TERMINAL_OUTCOMES
        .iter()
        .map(|outcome| outcome.as_str().to_owned())
        .collect::<Vec<_>>();
    terminal.sort();
    assert_eq!(
        declared, terminal,
        "{definition_name}.{} must allow exactly the terminal outcomes",
        field.id
    );

    let mut resolved = Vec::new();
    for outcome in TERMINAL_OUTCOMES {
        let attempt = Attempt::new(parsed_step, outcome, STARTED_AT);
        let attempt_json = serde_json::to_value(&attempt).expect("attempt serializes");
        let value = attempt_json
            .pointer(value_pointer)
            .and_then(Value::as_str)
            .unwrap_or_else(|| {
                panic!(
                    "{definition_name}.{}: `{value_pointer}` does not resolve to a string on an Attempt",
                    field.id
                )
            });
        assert!(
            field.allowed.iter().any(|allowed| allowed == value),
            "{definition_name}.{}: outcome `{value}` is not an allowed value",
            field.id
        );
        resolved.push(value.to_owned());
    }
    resolved.sort();
    assert_eq!(
        resolved, terminal,
        "{definition_name}.{} must reach every terminal outcome",
        field.id
    );
}

/// Checks that a `checker` field's pointer resolves on a serialized
/// `CheckerResult` and yields a value of the field's declared type.
fn assert_checker_field_resolves(definition_name: &str, field: &StepField, result: &Value) {
    let FieldSource::Checker { value_pointer } = &field.source else {
        panic!("{definition_name}.{} is not a checker field", field.id);
    };
    assert!(
        value_pointer.starts_with('/'),
        "{definition_name}.{} pointer must start with `/`: {value_pointer}",
        field.id
    );
    validate_pointer(value_pointer)
        .unwrap_or_else(|error| panic!("{definition_name}.{}: {error}", field.id));
    let resolved = result.pointer(value_pointer).unwrap_or_else(|| {
        panic!(
            "{definition_name}.{}: `{value_pointer}` does not resolve on a Checker_Result",
            field.id
        )
    });
    let type_matches = match field.field_type {
        FieldType::Integer => resolved.is_i64() || resolved.is_u64(),
        FieldType::Boolean => resolved.is_boolean(),
        FieldType::String | FieldType::Text => resolved.is_string(),
        other => panic!(
            "{definition_name}.{}: checker field type {other:?} is not expected",
            field.id
        ),
    };
    assert!(
        type_matches,
        "{definition_name}.{} declares {:?} but `{value_pointer}` has another type",
        field.id, field.field_type
    );
}

/// Asserts that a rejection came from the schema-1 source rule and names the
/// rejected field.
fn assert_schema_2_rejection(error: &DefinitionError, name: &str, field_id: &str) {
    assert_eq!(error.name(), name);
    assert!(
        error.field().ends_with(".source"),
        "the rejection must point at a source: {}",
        error.field()
    );
    let DefinitionErrorKind::InvalidValue { reason } = error.kind() else {
        panic!("expected a schema rejection, found {:?}", error.kind());
    };
    assert!(
        reason.contains(field_id),
        "the rejection must name `{field_id}`: {reason}"
    );
    assert!(reason.contains("requires schema 2"), "{reason}");
}

fn assert_required_evidence(definition: &ChecklistDefinition, step_id: &str, field_id: &str) {
    let required = step(definition, step_id).evidence_policy().required_fields;
    assert!(
        required.iter().any(|id| id == field_id),
        "{} step `{step_id}` must require `{field_id}` as evidence",
        definition.name
    );
}

#[test]
fn delivered_pipeline_fields_are_declared_where_task_23_1_placed_them() {
    // Requirements: 22.6, 24.1
    let definitions = delivered_definitions();
    for probe in DELIVERED_PROBES {
        let definition = &named_definition(&definitions, probe).definition;
        let mut actual = Vec::new();
        for (step, field) in pipeline_fields(definition) {
            let FieldSource::Pipeline {
                pipeline_step,
                value_pointer,
            } = &field.source
            else {
                unreachable!("pipeline_fields selects only pipeline sources");
            };
            assert_eq!(value_pointer.as_str(), "/outcome", "{probe}.{}", field.id);
            assert!(field.required, "{probe}.{} must be required", field.id);
            actual.push((step.id.clone(), field.id.clone(), pipeline_step.clone()));
        }
        actual.sort();

        let mut expected = DELIVERED_PIPELINE_FIELDS
            .iter()
            .filter(|row| row.0 == probe)
            .map(|row| (row.1.to_owned(), row.2.to_owned(), row.3.to_owned()))
            .collect::<Vec<_>>();
        expected.sort();
        assert_eq!(actual, expected, "{probe} pipeline declarations");
    }
}

#[test]
fn delivered_checker_fields_are_declared_where_task_23_1_placed_them() {
    // Requirements: 22.6, 24.1
    let definitions = delivered_definitions();
    for &(probe, step_id, field_id, pointer) in DELIVERED_CHECKER_FIELDS {
        let definition = &named_definition(&definitions, probe).definition;
        let found = field(definition, step_id, field_id);
        assert_eq!(
            found.source,
            FieldSource::Checker {
                value_pointer: pointer.to_owned(),
            },
            "{probe}.{step_id}.{field_id} must read {pointer} from the Checker_Result"
        );
        assert!(found.required, "{probe}.{field_id} must be required");
    }
}

#[test]
fn delivered_pipeline_fields_resolve_to_allowed_terminal_outcomes() {
    // Requirements: 22.5, 24.1
    for loaded in delivered_definitions() {
        for (_, field) in pipeline_fields(&loaded.definition) {
            assert_pipeline_field_resolves(&loaded.definition.name, field);
        }
    }
}

#[test]
fn delivered_checker_fields_resolve_on_a_checker_result() {
    // Requirements: 22.5, 24.1
    let result = serde_json::to_value(checker_result_fixture()).expect("checker result serializes");
    for loaded in delivered_definitions() {
        for (_, field) in checker_fields(&loaded.definition) {
            assert_checker_field_resolves(&loaded.definition.name, field, &result);
        }
    }
}

#[test]
fn pipeline_and_checker_sources_are_derived_and_absent_from_user_fields() {
    // Requirements: 22.5, 24.1
    for loaded in delivered_definitions() {
        let definition = &loaded.definition;
        let user_ids = definition
            .steps
            .iter()
            .flat_map(|step| &step.fields)
            .filter(|field| field.source.is_user_editable())
            .map(|field| field.id.as_str())
            .collect::<BTreeSet<_>>();

        let derived = pipeline_fields(definition)
            .into_iter()
            .chain(checker_fields(definition))
            .collect::<Vec<_>>();
        assert!(
            !derived.is_empty(),
            "{} must declare schema-2 derived fields",
            definition.name
        );
        for (_, field) in derived {
            assert!(field.source.is_derived(), "{}", field.id);
            assert!(field.source.requires_schema_2(), "{}", field.id);
            assert!(
                !field.source.is_user_editable(),
                "{}.{} must not be user-editable",
                definition.name,
                field.id
            );
            assert!(
                !user_ids.contains(field.id.as_str()),
                "{}: derived `{}` is also declared as a user field",
                definition.name,
                field.id
            );
        }
    }
}

#[test]
fn delivered_test_save_game_ui_cross_check_and_review_fields_remain_user() {
    // Requirements: 22.6, 24.1
    let definitions = delivered_definitions();
    for &(probe, category, step_id, field_id) in RETAINED_USER_FIELDS {
        let definition = &named_definition(&definitions, probe).definition;
        let found = field(definition, step_id, field_id);
        assert_eq!(
            found.source,
            FieldSource::User,
            "{probe} {category} field `{step_id}.{field_id}` must stay user-observed"
        );
    }

    let expected_outcomes = CROSS_CHECK_OUTCOMES
        .iter()
        .map(|outcome| (*outcome).to_owned())
        .collect::<Vec<_>>();
    for loaded in &definitions {
        let mut cross_checks = 0;
        for step in &loaded.definition.steps {
            for cross_check in &step.cross_checks {
                cross_checks += 1;
                assert_eq!(
                    cross_check.outcomes, expected_outcomes,
                    "{} Cross_Check `{}` must keep the four user outcomes",
                    loaded.definition.name, cross_check.id
                );
            }
        }
        assert!(
            cross_checks > 0,
            "{} must keep its Cross_Check prompts",
            loaded.definition.name
        );
    }
}

const FUTURE_DEFINITION_TOML: &str = r#"schema = 1
name = "future_probe"
version = 1
title = "Future probe"
probes = ["future_probe"]
source = "docs/testing/probe-sessions.md#future-probe"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.future_snapshot]
label = "Future probe snapshot in the marker interval"
kind = "observation"
probe = "future_probe"
group = "marker-interval"
id_pointer = "/data/snapshot"
context_pointers = ["/data/snapshot", "/data/count"]

[[selectors.future_snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[[steps]]
id = "preflight"
order = 10
phase = "preflight"
title = "Prepare the future probe"
instruction = "Use the normal Test_Save pre-flight and record the slot mapping and verified backup."
next_action = "Start the user-run future probe session only when the gates pass."
source = "docs/testing/test-save.md#2-back-up-before-every-test-session"

[[steps.fields]]
id = "operator"
label = "Operator"
type = "string"
required = true
source = "user"
help = "The person running the future probe."

[[steps]]
id = "capture"
order = 100
phase = "procedure"
title = "Capture a future observation"
instruction = "Press F8, perform the future probe action, then enter the visible count from the game UI."
next_action = "Annotate the marker and snapshot, attach the screenshot reference, and save the Run_Record."
expected = ["One F8 marker", "One snapshot-complete record"]
required_markers = 1
source = "docs/testing/probe-sessions.md#future-probe"
allow_not_covered = true

[[steps.observations]]
selector = "future_snapshot"
min_count = 1

[[steps.fields]]
id = "ui.visible-count"
label = "Visible future count"
type = "integer"
required = true
source = "user"
unit = "items"
min = 0
max = 99
help = "Read this from the game UI, never from the probe observation."

[[steps.fields]]
id = "probe.count"
label = "Probe count"
type = "integer"
required = false
source = "log"
selector = "future_snapshot"
value_pointer = "/data/count"
help = "The probe-side count for the same observation."

[[steps.screenshots]]
id = "future-ui"
prompt = "Capture the future probe UI and the observation context."
association = "future_snapshot"
required = false

[[steps.cross_checks]]
id = "future-count"
ui_prompt = "Read the visible count from the game UI."
probe_prompt = "Inspect /data/count on the future snapshot."
selector = "future_snapshot"
value_pointer = "/data/count"
required_reference = true
outcomes = ["match", "mismatch", "unresolved", "not-observed"]

[[steps]]
id = "persistence-save"
order = 900
phase = "persistence-save"
title = "Save the Test_Save"
instruction = "Finish cleanup, then save only the recorded Test_Save slot."
next_action = "Record the save time and files, then reload the same slot."
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps]]
id = "persistence-reload"
order = 910
phase = "persistence-reload"
title = "Reload the Test_Save"
instruction = "Load the same recorded slot and confirm its marker and state."
next_action = "Capture the post-reload future observation."
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps]]
id = "persistence-dump"
order = 920
phase = "persistence-dump"
title = "Dump the post-reload future observation"
instruction = "With the same slot reloaded, press F8 and capture one future observation."
next_action = "Compare the post-reload observation with the pre-save expectation."
required_markers = 1
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps.observations]]
selector = "future_snapshot"
min_count = 1

[[steps]]
id = "persistence-compare"
order = 930
phase = "persistence-compare"
title = "Compare the future observation"
instruction = "Compare the post-reload observation with the pre-save expected state and record every difference."
next_action = "Record pass, fail, or unresolved; do not perform cleanup afterwards."
source = "docs/testing/checklist-template.md#final-persistence-check"
"#;

fn future_records(session_id: &str) -> Vec<Record> {
    vec![
        Record {
            seq: 0,
            t: STARTED_AT.to_owned(),
            probe: "session".to_owned(),
            body: RecordBody::Header {
                schema: 1,
                session_id: session_id.to_owned(),
                game_build: "12345".to_owned(),
                nmspy: "12345.0".to_owned(),
                pymhf: "0.2.5".to_owned(),
                build_mismatch: false,
                probes: vec!["future_probe".to_owned()],
                started_at: STARTED_AT.to_owned(),
            },
        },
        Record {
            seq: 1,
            t: "2026-12-06T15:01:00Z".to_owned(),
            probe: "future_probe".to_owned(),
            body: RecordBody::Marker {
                data: MarkerData { number: 7 },
            },
        },
        Record {
            seq: 2,
            t: "2026-12-06T15:01:01Z".to_owned(),
            probe: "future_probe".to_owned(),
            body: RecordBody::Observation {
                data: match json!({
                    "record": "snapshot-complete",
                    "snapshot": 3,
                    "count": 12
                }) {
                    Value::Object(map) => map,
                    other => panic!("expected fixture object, got {other}"),
                },
                layout_unverified: Some(false),
                thread: Some(4242),
                on_game_thread: Some(true),
                marker: Some(7),
            },
        },
        Record {
            seq: 3,
            t: "2026-12-06T15:02:00Z".to_owned(),
            probe: "session".to_owned(),
            body: RecordBody::Close {
                ended_at: "2026-12-06T15:02:00Z".to_owned(),
                observation_count: 1,
            },
        },
    ]
}

fn write_future_session(output_root: &Path) -> PathBuf {
    let session_dir = output_root.join(FUTURE_SESSION_ID);
    fs::create_dir_all(&session_dir).expect("future session directory");
    let metadata = json!({
        "schema": 1,
        "session_id": FUTURE_SESSION_ID,
        "started_at": STARTED_AT,
        "game_build": "12345",
        "nmspy": "12345.0",
        "pymhf": "0.2.5",
        "build_mismatch": false,
        "probes": ["future_probe"]
    });
    fs::write(session_dir.join("session.json"), metadata.to_string()).expect("future metadata");

    let log = future_records(FUTURE_SESSION_ID)
        .iter()
        .map(|record| serde_json::to_string(record).expect("future record serializes"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(session_dir.join("session.jsonl"), log).expect("future log");
    session_dir
}

fn to_run_reference(
    reference: &SelectorObservationReference,
) -> iss_logic::companion_run::ObservationReference {
    iss_logic::companion_run::ObservationReference {
        session_id: reference.session_id.clone(),
        selector: reference.selector.clone(),
        probe: reference.probe.clone(),
        kind: reference.kind.clone(),
        records: reference
            .records
            .iter()
            .map(|record| ObservationRecordRef {
                seq: record.seq,
                line: record.line,
                t: record.t.clone(),
                id: record.id.clone(),
                context: record.context.clone(),
            })
            .collect(),
        marker: reference
            .marker
            .as_ref()
            .map(|marker| iss_logic::companion_run::MarkerReference {
                seq: marker.seq,
                line: marker.line,
                number: marker.number,
            }),
        layout_unverified: reference.layout_unverified,
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn future_definition_drives_session_navigation_annotation_screenshot_and_resume() {
    let temp = tempfile::tempdir().expect("tempdir");
    let checklist_dir = temp.path().join("future-checklists");
    fs::create_dir(&checklist_dir).expect("future checklist directory");
    let future_path = checklist_dir.join("future_probe.toml");
    fs::write(&future_path, FUTURE_DEFINITION_TOML).expect("future definition");

    let loaded = load_definition_dir(&checklist_dir);
    assert_eq!(loaded.len(), 1);
    let future = &loaded[0];
    assert_eq!(future.definition.name, "future_probe");
    assert_eq!(future.definition.probes, vec!["future_probe".to_owned()]);
    assert_eq!(
        future.id,
        DefinitionId::from_definition(&future.definition, &future.bytes)
    );
    let summary = ChecklistDefinitionSummary::new(
        future.definition.name.clone(),
        future.definition.probes.clone(),
    );

    let output_root = temp.path().join("probes-output");
    let session_dir = write_future_session(&output_root);
    let catalog = SessionCatalog::new(&output_root, vec![summary]);
    let entry = catalog
        .entries()
        .iter()
        .find(|entry| entry.directory_name == FUTURE_SESSION_ID)
        .expect("future session entry");
    assert_eq!(entry.state, SessionEntryState::Ready);
    let attachment = catalog.attach(entry, None).expect("future attachment");
    assert_eq!(attachment.mode, AttachmentMode::NewRun);
    assert_eq!(attachment.probe, "future_probe");
    assert_eq!(attachment.checklist.name, "future_probe");

    let log_text = fs::read_to_string(session_dir.join("session.jsonl")).expect("future log");
    let log_report = session_log::validate_log(&log_text);
    assert!(log_report.is_valid(), "{:?}", log_report.errors);
    let records = log_report.records;

    let snapshot_selector = &future.definition.selectors["future_snapshot"];
    let selector_reference = selector::latest_reference(
        &records,
        FUTURE_SESSION_ID,
        "future_snapshot",
        snapshot_selector,
    )
    .expect("future observation resolves generically");
    assert_eq!(selector_reference.selector, "future_snapshot");
    assert_eq!(selector_reference.probe, "future_probe");
    assert_eq!(selector_reference.records.len(), 1);
    assert_eq!(selector_reference.records[0].seq, 2);
    assert_eq!(selector_reference.records[0].id, Some(json!(3)));
    assert_eq!(
        selector_reference.records[0].context["/data/count"],
        json!(12)
    );
    assert_eq!(
        selector_reference
            .marker
            .as_ref()
            .map(|marker| marker.number),
        Some(7)
    );
    let run_reference = to_run_reference(&selector_reference);

    let metadata: &SessionMetadata = entry.metadata.as_ref().expect("metadata");
    let header: &SessionHeader = entry.header.as_ref().expect("header");
    let session_evidence = SessionEvidence::new(metadata, header, SessionIntegrityState::waiting());
    let mut record = RunRecord::new(
        FUTURE_RUN_ID,
        FUTURE_SESSION_ID,
        future.id.clone(),
        "future_probe",
        "0.1.0",
        NOW,
    )
    .with_session_evidence(session_evidence);
    for definition_step in &future.definition.steps {
        record.ensure_step(&definition_step.id);
    }
    assert_eq!(record.steps.len(), future.definition.steps.len());

    // The existing navigation API is explicit step selection. Revisit the
    // preflight step, then return to the capture step without losing evidence.
    record.set_current_step("preflight");
    assert_eq!(record.current_step, "preflight");
    record.set_current_step("capture");
    assert_eq!(record.current_step, "capture");

    let capture_definition = step(&future.definition, "capture");
    let ui_field = field(&future.definition, "capture", "ui.visible-count");
    let validation = validate_field(ui_field, FieldInput::user("12").with_unit("items"));
    assert!(validation.is_valid(), "{validation:?}");
    assert!(
        record
            .step_mut("capture")
            .expect("capture step")
            .apply_field_validation(&validation, NOW, None)
    );

    let log_field = field(&future.definition, "capture", "probe.count");
    let log_validation = validate_field(
        log_field,
        FieldInput::log("12", json!(12), run_reference.clone()),
    );
    assert!(log_validation.is_valid(), "{log_validation:?}");
    assert!(
        record
            .step_mut("capture")
            .expect("capture step")
            .apply_field_validation(&log_validation, NOW, None)
    );

    let annotation = Annotation::new(
        "a-1".to_owned(),
        "future snapshot 3".to_owned(),
        run_reference.clone(),
    );
    record
        .step_mut("capture")
        .expect("capture step")
        .add_annotation_at(NOW, annotation);

    // This writes a fixture file and durable screenshot evidence. It does not
    // exercise the not-yet-implemented clipboard or file-picker import UI.
    let screenshot_relative = format!("companion/{FUTURE_RUN_ID}/screenshots/future.png");
    assert!(iss_logic::companion_run::is_session_relative_reference(
        &screenshot_relative
    ));
    let screenshot_path = session_dir.join(&screenshot_relative);
    fs::create_dir_all(screenshot_path.parent().expect("screenshot parent"))
        .expect("screenshot directory");
    let screenshot_bytes = b"synthetic future screenshot fixture";
    fs::write(&screenshot_path, screenshot_bytes).expect("fixture screenshot");

    let screenshot_prompt = &capture_definition.screenshots[0];
    assert_eq!(screenshot_prompt.id, "future-ui");
    assert_eq!(screenshot_prompt.association, "future_snapshot");
    let mut screenshot = ScreenshotEvidence::new(
        "s-1".to_owned(),
        screenshot_relative.clone(),
        NOW.to_owned(),
        u64::try_from(screenshot_bytes.len()).expect("fixture length"),
        ScreenshotFormat::Png,
    );
    screenshot.prompt_id = Some(screenshot_prompt.id.clone());
    screenshot.reference = Some(run_reference.clone());
    screenshot.caption = Some("future probe UI".to_owned());
    "synthetic fixture".clone_into(&mut screenshot.source);
    record
        .step_mut("capture")
        .expect("capture step")
        .add_screenshot(screenshot);

    record.set_current_step("preflight");
    assert_eq!(record.current_step, "preflight");
    assert_eq!(
        record
            .step("capture")
            .expect("capture step")
            .annotations
            .len(),
        1,
        "revisit must not delete retained evidence"
    );
    record.set_current_step("capture");

    let json_text = record.to_json().expect("record serializes");
    let reparsed = RunRecord::parse(&json_text).expect("record parses");
    assert_eq!(reparsed, record);

    let roots = SafetyRoots::from_roots(&[], None);
    let paths = SessionPaths::new(&output_root, FUTURE_SESSION_ID, &roots)
        .expect("authorized future session");
    let store = RunStore::new(paths, FUTURE_RUN_ID).expect("future run store");
    let saved = store.save(&record);
    assert!(saved.is_saved(), "{:?}", saved.unsaved_reason());
    assert!(store.run_paths().record_path().is_file());

    let resumed = store.resume().expect("future run resumes");
    assert!(resumed.dedupe.is_clean(), "{:?}", resumed.dedupe);
    assert_eq!(resumed.record, record);

    let resumed_capture = resumed.record.step("capture").expect("resumed capture");
    assert_eq!(resumed_capture.annotations.len(), 1);
    assert_eq!(resumed_capture.annotations[0].id, "a-1");
    assert_eq!(
        resumed_capture.annotations[0].reference.selector,
        "future_snapshot"
    );
    assert_eq!(
        resumed_capture.annotations[0].reference.records[0].id,
        Some(json!(3))
    );
    assert_eq!(
        resumed_capture.annotations[0]
            .reference
            .marker
            .as_ref()
            .map(|marker| marker.number),
        Some(7)
    );
    assert_eq!(resumed_capture.screenshots.len(), 1);
    assert_eq!(
        resumed_capture.screenshots[0].prompt_id.as_deref(),
        Some("future-ui")
    );
    assert_eq!(
        resumed_capture.screenshots[0].relative_path,
        screenshot_relative
    );
    assert_eq!(
        resumed_capture.screenshots[0]
            .reference
            .as_ref()
            .map(|reference| reference.selector.as_str()),
        Some("future_snapshot")
    );
    assert_eq!(resumed_capture.fields["ui.visible-count"].value, json!(12));
    assert_eq!(resumed_capture.fields["probe.count"].value, json!(12));

    let mut revisited = resumed.record;
    revisited.set_current_step("preflight");
    let resaved = store.save(&revisited);
    assert!(resaved.is_saved(), "{:?}", resaved.unsaved_reason());
    let resumed_again = store.resume().expect("second resume");
    assert!(
        resumed_again.dedupe.is_clean(),
        "{:?}",
        resumed_again.dedupe
    );
    assert_eq!(resumed_again.record.current_step, "preflight");
    assert_eq!(
        resumed_again.record.steps.len(),
        future.definition.steps.len()
    );
    assert_eq!(
        resumed_again
            .record
            .step("capture")
            .expect("capture after revisit")
            .annotations
            .len(),
        1
    );
    assert_eq!(
        resumed_again
            .record
            .step("capture")
            .expect("capture after revisit")
            .screenshots
            .len(),
        1
    );
}

const FUTURE_SCHEMA_2_TOML: &str = r#"schema = 2
name = "future_probe"
version = 1
title = "Future probe"
probes = ["future_probe"]
source = "docs/testing/probe-sessions.md#future-probe"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.future_snapshot]
label = "Future probe snapshot in the marker interval"
kind = "observation"
probe = "future_probe"
group = "marker-interval"
id_pointer = "/data/snapshot"
context_pointers = ["/data/snapshot", "/data/count"]

[[selectors.future_snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[[steps]]
id = "preflight"
order = 10
phase = "preflight"
title = "Confirm the pipeline gates"
instruction = "Use the normal Test_Save pre-flight. The Workbench records the check, test-probes, dry-run, and real-run attempts; do not type their outcomes here."
next_action = "Start the user-run future probe session only when every recorded attempt passed."
source = "docs/testing/test-save.md#2-back-up-before-every-test-session"

[[steps.fields]]
id = "checks.dev-check"
label = "./dev check result"
type = "enum"
required = true
source = "pipeline"
pipeline_step = "check"
value_pointer = "/outcome"
allowed = ["passed", "failed", "timed-out", "cancelled", "launch-error"]
help = "Filled from the recorded ./dev check attempt; not user-entered."

[[steps.fields]]
id = "checks.test-probes"
label = "./dev test-probes result"
type = "enum"
required = true
source = "pipeline"
pipeline_step = "test-probes"
value_pointer = "/outcome"
allowed = ["passed", "failed", "timed-out", "cancelled", "launch-error"]
help = "Filled from the recorded ./dev test-probes attempt; not user-entered."

[[steps.fields]]
id = "checks.dry-run"
label = "future probe dry-run result"
type = "enum"
required = true
source = "pipeline"
pipeline_step = "dry-run"
value_pointer = "/outcome"
allowed = ["passed", "failed", "timed-out", "cancelled", "launch-error"]
help = "Filled from the recorded dry-run attempt; not user-entered."

[[steps.fields]]
id = "session.real-run"
label = "Real probe-run result"
type = "enum"
required = true
source = "pipeline"
pipeline_step = "real-run"
value_pointer = "/outcome"
allowed = ["passed", "failed", "timed-out", "cancelled", "launch-error"]
help = "Filled from the recorded real-run attempt; not user-entered."

[[steps.fields]]
id = "operator"
label = "Operator"
type = "string"
required = true
source = "user"
help = "The person running the future probe."

[[steps]]
id = "capture"
order = 100
phase = "procedure"
title = "Capture a future observation"
instruction = "Press F8, perform the future probe action, then enter the visible count from the game UI."
next_action = "Annotate the marker and snapshot, attach the screenshot reference, and save the Run_Record."
expected = ["One F8 marker", "One snapshot-complete record"]
required_markers = 1
source = "docs/testing/probe-sessions.md#future-probe"
allow_not_covered = true

[[steps.observations]]
selector = "future_snapshot"
min_count = 1

[[steps.fields]]
id = "ui.visible-count"
label = "Visible future count"
type = "integer"
required = true
source = "user"
unit = "items"
min = 0
max = 99
help = "Read this from the game UI, never from the probe observation."

[[steps.fields]]
id = "probe.count"
label = "Probe count"
type = "integer"
required = false
source = "log"
selector = "future_snapshot"
value_pointer = "/data/count"
help = "The probe-side count for the same observation."

[[steps.screenshots]]
id = "future-ui"
prompt = "Capture the future probe UI and the observation context."
association = "future_snapshot"
required = false

[[steps.cross_checks]]
id = "future-count"
ui_prompt = "Read the visible count from the game UI."
probe_prompt = "Inspect /data/count on the future snapshot."
selector = "future_snapshot"
value_pointer = "/data/count"
required_reference = true
outcomes = ["match", "mismatch", "unresolved", "not-observed"]

[[steps]]
id = "persistence-save"
order = 900
phase = "persistence-save"
title = "Save the Test_Save"
instruction = "Finish cleanup, then save only the recorded Test_Save slot."
next_action = "Record the save time and files, then reload the same slot."
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps]]
id = "persistence-reload"
order = 910
phase = "persistence-reload"
title = "Reload the Test_Save"
instruction = "Load the same recorded slot and confirm its marker and state."
next_action = "Capture the post-reload future observation."
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps]]
id = "persistence-dump"
order = 920
phase = "persistence-dump"
title = "Dump the post-reload future observation"
instruction = "With the same slot reloaded, press F8 and capture one future observation."
next_action = "Compare the post-reload observation with the pre-save expectation."
required_markers = 1
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps.observations]]
selector = "future_snapshot"
min_count = 1

[[steps]]
id = "persistence-compare"
order = 930
phase = "persistence-compare"
title = "Compare the future observation and the recorded checker"
instruction = "Compare the post-reload observation with the pre-save expected state, then review the recorded probe-check result."
next_action = "Record pass, fail, or unresolved; do not perform cleanup afterwards."
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps.fields]]
id = "probe-check.exit-code"
label = "probe-check exit code"
type = "integer"
required = true
source = "checker"
value_pointer = "/exit_code"
min = 0
help = "Filled from the recorded Checker_Result; not user-entered."

[[steps.fields]]
id = "probe-check.valid"
label = "probe-check valid"
type = "boolean"
required = true
source = "checker"
value_pointer = "/report/valid"
help = "Filled from the recorded Checker_Result; not user-entered."
"#;

/// A minimal schema-1 definition whose single field is `{FIELD_SOURCE}`.
const SCHEMA_1_CHECKER_TEMPLATE: &str = r#"schema = 1
name = "checker_only"
version = 1
title = "Checker only"
probes = ["checker_only"]
source = "docs/testing/probe-sessions.md#checker-only"

[[steps]]
id = "persistence-compare"
order = 930
phase = "persistence-compare"
title = "Review the recorded checker result"
instruction = "Review the probe-check result that the Workbench recorded."
next_action = "Record the review."
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps.fields]]
id = "probe-check.valid"
label = "probe-check valid"
type = "boolean"
required = true
{FIELD_SOURCE}
help = "Review the recorded probe-check result."
"#;

#[test]
fn schema_2_future_definition_loads_and_recognizes_pipeline_and_checker_sources() {
    // Requirements: 22.1, 22.5, 24.1
    let temp = tempfile::tempdir().expect("tempdir");
    let checklist_dir = temp.path().join("schema-2-checklists");
    fs::create_dir(&checklist_dir).expect("schema-2 checklist directory");
    write_fixture(&checklist_dir, "future_probe.toml", FUTURE_SCHEMA_2_TOML);

    let loaded = load_definition_dir(&checklist_dir);
    assert_eq!(loaded.len(), 1);
    let future = &loaded[0];
    let definition = &future.definition;
    assert_eq!(definition.schema, 2);
    assert_eq!(definition.version, 1);
    assert_eq!(definition.name, "future_probe");
    assert_eq!(definition.probes, vec!["future_probe".to_owned()]);
    assert_eq!(future.id.schema, 2);
    assert_eq!(
        future.id,
        DefinitionId::from_definition(definition, &future.bytes)
    );

    let pipeline_rows = [
        ("checks.dev-check", "check"),
        ("checks.test-probes", "test-probes"),
        ("checks.dry-run", "dry-run"),
        ("session.real-run", "real-run"),
    ];
    for (field_id, pipeline_step) in pipeline_rows {
        let found = field(definition, "preflight", field_id);
        assert_eq!(
            found.source,
            FieldSource::Pipeline {
                pipeline_step: pipeline_step.to_owned(),
                value_pointer: "/outcome".to_owned(),
            }
        );
        assert_pipeline_field_resolves(&definition.name, found);
        assert_required_evidence(definition, "preflight", field_id);
    }
    assert_eq!(pipeline_fields(definition).len(), pipeline_rows.len());

    let result = serde_json::to_value(checker_result_fixture()).expect("checker result serializes");
    for (field_id, pointer) in [
        ("probe-check.exit-code", "/exit_code"),
        ("probe-check.valid", "/report/valid"),
    ] {
        let found = field(definition, "persistence-compare", field_id);
        assert_eq!(
            found.source,
            FieldSource::Checker {
                value_pointer: pointer.to_owned(),
            }
        );
        assert_checker_field_resolves(&definition.name, found, &result);
        assert_required_evidence(definition, "persistence-compare", field_id);
    }
    assert_eq!(checker_fields(definition).len(), 2);

    assert_user_field(definition, "preflight", "operator");
}

#[test]
fn schema_1_copies_reject_pipeline_and_checker_sources_and_name_the_field() {
    // Requirements: 22.2, 22.3, 24.1
    let temp = tempfile::tempdir().expect("tempdir");

    let future_schema_1 = FUTURE_SCHEMA_2_TOML.replacen("schema = 2", "schema = 1", 1);
    let future_path = write_fixture(temp.path(), "future_probe.toml", &future_schema_1);
    let Err(error) = try_load_definition_file(&future_path) else {
        panic!("a schema-1 copy with a pipeline source must be rejected");
    };
    assert_schema_2_rejection(&error, "future_probe", "checks.dev-check");

    // A delivered definition copied to schema 1 is rejected at its first
    // pipeline field. The copy is written to the temp directory only.
    let delivered_path = repo_root()
        .join("docs")
        .join("testing")
        .join("checklists")
        .join("take_trace.toml");
    let delivered = fs::read_to_string(&delivered_path)
        .unwrap_or_else(|error| panic!("read {}: {error}", delivered_path.display()));
    assert!(delivered.contains("schema = 2"));
    let copy = write_fixture(
        temp.path(),
        "take_trace_schema_1.toml",
        &delivered.replacen("schema = 2", "schema = 1", 1),
    );
    let Err(error) = try_load_definition_file(&copy) else {
        panic!("a schema-1 copy of take_trace must be rejected");
    };
    assert_schema_2_rejection(&error, "take_trace", "checks.dev-check");

    // A checker source is rejected under schema 1 ...
    let checker_text = SCHEMA_1_CHECKER_TEMPLATE.replace(
        "{FIELD_SOURCE}",
        "source = \"checker\"\nvalue_pointer = \"/report/valid\"",
    );
    let checker_path = write_fixture(temp.path(), "checker_only.toml", &checker_text);
    let Err(error) = try_load_definition_file(&checker_path) else {
        panic!("a schema-1 checker source must be rejected");
    };
    assert_schema_2_rejection(&error, "checker_only", "probe-check.valid");

    // ... while the same field declared as user loads under schema 1, so the
    // rejection is about the derived source and not the file.
    let user_text = SCHEMA_1_CHECKER_TEMPLATE.replace("{FIELD_SOURCE}", "source = \"user\"");
    let user_path = write_fixture(temp.path(), "checker_only_user.toml", &user_text);
    let loaded = try_load_definition_file(&user_path).expect("the schema-1 user control loads");
    assert_eq!(loaded.definition.schema, 1);
    assert_eq!(loaded.definition.name, "checker_only");
}
