//! Cross-check the committed NMS.rs ownership catalog against the read-only
//! reference clone. The clone is optional: CI has no reference checkouts, so
//! the test prints a skip message and passes when it is absent.
//!
//! The test reads only `reference/NMS.rs`, `reference/manifest.toml`, and the
//! catalog under `docs/re-notes/data/`. It never touches the game or saves.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use iss_logic::catalogs::{OwnershipCatalog, OwnershipKind, parse_ownership_catalog};

type OwnerName = (String, String);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn sigs_dir(root: &Path) -> PathBuf {
    root.join("reference/NMS.rs/rust/crates/nms-sdk/src/sigs")
}

fn quoted_after<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let start = line.find(marker)? + marker.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn table_owner(text: &str) -> Option<String> {
    for line in text.lines() {
        if let Some(owner) = quoted_after(line, "pub const OWNER: &str = \"") {
            return Some(owner.to_owned());
        }
        if let Some(owner) = quoted_after(line.trim_start(), "owner: \"") {
            return Some(owner.to_owned());
        }
    }
    None
}

fn code_patch_name(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix("pub const ")?;
    let end = rest.find(": CodePatch = CodePatch {")?;
    Some(rest[..end].trim())
}

fn pinned_nmsrs_commit(root: &Path) -> String {
    let manifest_text = fs::read_to_string(root.join("reference/manifest.toml"))
        .expect("reference manifest is readable");
    let manifest: toml::Value = toml::from_str(&manifest_text).expect("reference manifest parses");
    manifest["repo"]["nmsrs"]["pinned_commit"]
        .as_str()
        .expect("NMS.rs pin is a string")
        .to_owned()
}

fn load_catalog(root: &Path, pinned_commit: &str) -> OwnershipCatalog {
    let catalog_path = root.join("docs/re-notes/data/nmsrs-ownership.toml");
    let catalog_text = fs::read_to_string(&catalog_path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", catalog_path.display()));
    let catalog = parse_ownership_catalog(&catalog_text)
        .unwrap_or_else(|errors| panic!("invalid {}: {errors:?}", catalog_path.display()));
    assert_eq!(catalog.schema, 1);
    assert_eq!(catalog.nmsrs_commit, pinned_commit);
    catalog
}

fn source_declarations(sigs_dir: &Path) -> (Vec<OwnerName>, Vec<OwnerName>) {
    let mut hooks = Vec::new();
    let mut code_patches = Vec::new();

    for entry in fs::read_dir(sigs_dir).expect("sigs directory is readable") {
        let path = entry.expect("sigs entry is readable").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let text = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        let declares_hooks = text.contains("kind: SigUse::Hook");
        let declares_patches = text.contains(": CodePatch = CodePatch {");
        if !declares_hooks && !declares_patches {
            continue;
        }
        let owner = table_owner(&text).unwrap_or_else(|| panic!("{} has no owner", path.display()));

        for line in text.lines() {
            if line.contains("kind: SigUse::Hook") {
                let name = quoted_after(line, "name: \"")
                    .unwrap_or_else(|| panic!("{} has a Hook row without a name", path.display()));
                hooks.push((owner.clone(), name.to_owned()));
            }
            if let Some(name) = code_patch_name(line) {
                code_patches.push((owner.clone(), name.to_owned()));
            }
        }
    }

    (hooks, code_patches)
}

fn assert_hooks_match(catalog: &OwnershipCatalog, hooks: &[OwnerName]) {
    let catalog_hooks = catalog
        .entries
        .iter()
        .filter(|entry| entry.kind == OwnershipKind::Hook)
        .count();
    assert_eq!(
        catalog_hooks,
        hooks.len(),
        "catalog hook count differs from the pinned SigUse::Hook declarations"
    );

    for (owner, name) in hooks {
        let entry = catalog
            .get(owner, name)
            .unwrap_or_else(|| panic!("missing catalog hook {owner}/{name}"));
        assert_eq!(entry.kind, OwnershipKind::Hook);
        assert_eq!(entry.len, 16, "{owner}/{name} must own 16 bytes");
        assert!(
            !entry.pattern.trim().is_empty(),
            "{owner}/{name} is a hook and needs a signature"
        );
    }
}

fn assert_code_patches_match(catalog: &OwnershipCatalog, code_patches: &[OwnerName]) {
    let code_patch_keys: HashSet<(&str, &str)> = code_patches
        .iter()
        .map(|(owner, name)| (owner.as_str(), name.as_str()))
        .collect();
    let catalog_code_patches = catalog
        .entries
        .iter()
        .filter(|entry| {
            entry.kind == OwnershipKind::Patch
                && code_patch_keys.contains(&(entry.owner.as_str(), entry.name.as_str()))
        })
        .count();
    assert_eq!(
        catalog_code_patches,
        code_patches.len(),
        "catalog CodePatch count differs from the pinned CodePatch declarations"
    );

    for (owner, name) in code_patches {
        let entry = catalog
            .get(owner, name)
            .unwrap_or_else(|| panic!("missing catalog CodePatch {owner}/{name}"));
        assert_eq!(entry.kind, OwnershipKind::Patch);
        assert!(
            !entry.pattern.trim().is_empty(),
            "CodePatch {owner}/{name} must retain its signature"
        );
    }
}

fn assert_runtime_patches_are_documented(catalog: &OwnershipCatalog) {
    // Runtime patch heads and caves are additional `kind = "patch"` entries.
    // Every entry without a signature must explain the source that applies it.
    assert!(
        catalog
            .entries
            .iter()
            .any(|entry| entry.kind == OwnershipKind::Patch && entry.pattern.is_empty()),
        "the catalog should record runtime patch sites that have no signature"
    );
    for entry in &catalog.entries {
        if entry.kind == OwnershipKind::Patch && entry.pattern.trim().is_empty() {
            assert!(
                !entry.note.trim().is_empty(),
                "{} has an empty pattern but no source note",
                entry.id()
            );
        }
    }
}

#[test]
fn pinned_nmsrs_sig_counts_match_the_ownership_catalog() {
    let root = repo_root();
    let source_dir = sigs_dir(&root);
    if !source_dir.is_dir() {
        eprintln!(
            "SKIP: reference/NMS.rs is absent; clone it with ./dev sync-reference to verify the ownership catalog"
        );
        return;
    }

    let pinned_commit = pinned_nmsrs_commit(&root);
    let catalog = load_catalog(&root, &pinned_commit);
    let (hooks, code_patches) = source_declarations(&source_dir);

    assert_hooks_match(&catalog, &hooks);
    assert_code_patches_match(&catalog, &code_patches);
    assert_runtime_patches_are_documented(&catalog);
}
