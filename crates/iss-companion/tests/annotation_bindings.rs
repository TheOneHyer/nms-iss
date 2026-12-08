//! Integration coverage for checklist-derived app-local annotation bindings.
//!
//! The delivered TOML definitions are the source of truth. These tests verify
//! that F8, the primary snapshot key, and the declared F7 override are derived
//! from selector data, not from Probe-specific application branches.

use std::path::{Path, PathBuf};

use iss_companion::AppLocalKeys;
use iss_logic::companion_checklist::{AnnotationKey, parse_definition};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("repository root")
}

fn delivered_definition(name: &str) -> iss_logic::companion_checklist::ChecklistDefinition {
    let path = repo_root()
        .join("docs")
        .join("testing")
        .join("checklists")
        .join(format!("{name}.toml"));
    let bytes = std::fs::read(&path).expect("read delivered checklist");
    parse_definition(&path.display().to_string(), &bytes).expect("valid delivered checklist")
}

#[test]
fn item_names_declares_f7_and_replaces_the_f6_default() {
    let definition = delivered_definition("item_names");
    let keys = AppLocalKeys::from_definition(&definition);
    let snapshot = keys
        .bindings()
        .action("f7_snapshot")
        .expect("item_names F7 action");
    assert_eq!(snapshot.key, Some(AnnotationKey::F7));
    assert!(snapshot.primary);
    assert!(keys.bindings().action_for_key(AnnotationKey::F6).is_none());
}

#[test]
fn delivered_definitions_bind_f8_marker_and_primary_snapshot() {
    for (name, primary, expected_key) in [
        ("inventory_layout", "snapshot_complete", AnnotationKey::F6),
        ("reach_watch", "list_sample", AnnotationKey::F6),
        ("take_trace", "take_trace_calls", AnnotationKey::F6),
        ("picker_scroll", "inventory_page_scroll", AnnotationKey::F6),
        ("item_names", "f7_snapshot", AnnotationKey::F7),
        ("entry_points", "entry_window", AnnotationKey::F6),
    ] {
        let definition = delivered_definition(name);
        let keys = AppLocalKeys::from_definition(&definition);
        let marker = keys
            .bindings()
            .action("marker")
            .unwrap_or_else(|| panic!("{name} has no marker action"));
        assert_eq!(marker.key, Some(AnnotationKey::F8), "{name} marker");

        let snapshot = keys
            .bindings()
            .action(primary)
            .unwrap_or_else(|| panic!("{name} has no primary `{primary}` action"));
        assert!(snapshot.primary, "{name} `{primary}` must be primary");
        assert_eq!(snapshot.key, Some(expected_key), "{name} snapshot");
    }
}
