//! Requirement 10.1: the configured library name must never be `winhttp`.
//!
//! Reads `[lib] name` from this crate's own `Cargo.toml` with std only, so the
//! guard tracks the manifest rather than a hard-coded copy.

use std::path::Path;

/// Returns the `name` value inside the `[lib]` table, if any.
fn lib_name(manifest: &str) -> Option<String> {
    let mut in_lib = false;
    for raw in manifest.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_lib = line == "[lib]";
            continue;
        }
        if !in_lib {
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "name"
        {
            return Some(value.trim().trim_matches('"').to_string());
        }
    }
    None
}

fn read_manifest() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

#[test]
fn configured_lib_name_is_iss_dll_and_not_winhttp() {
    let name = lib_name(&read_manifest()).expect("[lib] name must be set explicitly");
    assert!(
        !name.eq_ignore_ascii_case("winhttp"),
        "[lib] name must not be winhttp (found {name:?})"
    );
    assert_eq!(name, "iss_dll");
}

#[test]
fn lib_name_parser_examples() {
    assert_eq!(
        lib_name("[package]\nname = \"x\"\n[lib]\nname = \"WinHttp\" # c\n").as_deref(),
        Some("WinHttp")
    );
    assert_eq!(lib_name("[package]\nname = \"x\"\n"), None);
}
