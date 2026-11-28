//! Integration tests for `iss-tools scan-artifacts <dir>`.
//!
//! Fixture trees live only in `tempfile` temp directories (under the OS temp
//! folder), never under `target/` or the repository.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn scan(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_iss-tools"))
        .arg("scan-artifacts")
        .arg(dir)
        .output()
        .expect("run iss-tools")
}

fn write_empty(path: &Path) {
    fs::create_dir_all(path.parent().expect("parent")).expect("create dirs");
    fs::write(path, b"").expect("write fixture file");
}

#[test]
fn forbidden_artifact_fails_and_names_full_path() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_empty(&tmp.path().join("ok.dll"));
    write_empty(&tmp.path().join("sub").join("iss_dll.dll"));
    let bad = tmp.path().join("sub").join("WinHttp.DLL");
    write_empty(&bad);

    let out = scan(tmp.path());
    let stderr = String::from_utf8_lossy(&out.stderr);

    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    let expected = format!("forbidden artifact: {}", bad.display());
    assert!(
        stderr.contains(&expected),
        "expected {expected:?} in stderr: {stderr}"
    );
    assert!(
        !stderr.contains("iss_dll.dll"),
        "false positive in stderr: {stderr}"
    );
}

#[test]
fn clean_tree_passes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    write_empty(&tmp.path().join("debug").join("iss_dll.dll"));
    write_empty(
        &tmp.path()
            .join("debug")
            .join("deps")
            .join("winhttp.dll.bak"),
    );

    let out = scan(tmp.path());
    let stderr = String::from_utf8_lossy(&out.stderr);

    assert_eq!(out.status.code(), Some(0), "stderr: {stderr}");
    assert!(!stderr.contains("forbidden artifact"), "stderr: {stderr}");
}

#[test]
fn missing_dir_passes_with_note() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let out = scan(&tmp.path().join("target"));
    let stderr = String::from_utf8_lossy(&out.stderr);

    assert_eq!(out.status.code(), Some(0), "stderr: {stderr}");
    assert!(stderr.contains("does not exist"), "stderr: {stderr}");
}
