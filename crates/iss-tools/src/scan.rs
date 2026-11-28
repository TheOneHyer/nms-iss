//! `iss-tools scan-artifacts <dir>`: fail if any file under `<dir>` is named `winhttp.dll`.
//!
//! Exit codes:
//! - 0: no forbidden artifact found, or `<dir>` does not exist (a fresh clone has no
//!   `target/` yet, so there is nothing that could be forbidden; a note goes to stderr).
//! - 1: at least one forbidden artifact found; each is printed to stderr as
//!   `forbidden artifact: <full path>`.
//! - 2: the scan could not be completed (`<dir>` is not a directory, or a directory
//!   or entry could not be read). The scan fails closed rather than pass a partial walk.
//!
//! The walk uses `std::fs` only and never follows symbolic links or junctions: on
//! Windows, std reports junctions and other name-surrogate reparse points as
//! symlinks, so they are checked by name but not descended into.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use iss_logic::artifact_scan::find_forbidden;

const EXIT_FOUND: u8 = 1;
const EXIT_INCOMPLETE: u8 = 2;

/// Runs the scan and prints its findings; returns the process exit code.
pub fn run(dir: &Path) -> ExitCode {
    let root = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    match fs::symlink_metadata(&root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            eprintln!(
                "scan-artifacts: {} does not exist; nothing to scan",
                root.display()
            );
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("scan-artifacts: cannot read {}: {e}", root.display());
            return ExitCode::from(EXIT_INCOMPLETE);
        }
        Ok(meta) if !meta.is_dir() => {
            eprintln!("scan-artifacts: {} is not a directory", root.display());
            return ExitCode::from(EXIT_INCOMPLETE);
        }
        Ok(_) => {}
    }

    let mut files = Vec::new();
    let mut errors = Vec::new();
    walk(&root, &mut files, &mut errors);
    for (path, e) in &errors {
        eprintln!("scan-artifacts: cannot read {}: {e}", path.display());
    }

    let hits = forbidden_paths(&files);
    for path in &hits {
        eprintln!("forbidden artifact: {}", path.display());
    }

    if !hits.is_empty() {
        ExitCode::from(EXIT_FOUND)
    } else if !errors.is_empty() {
        ExitCode::from(EXIT_INCOMPLETE)
    } else {
        ExitCode::SUCCESS
    }
}

/// Collects every non-directory entry under `dir`, recursing into real directories only.
fn walk(dir: &Path, files: &mut Vec<(PathBuf, OsString)>, errors: &mut Vec<(PathBuf, io::Error)>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            errors.push((dir.to_path_buf(), e));
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                errors.push((dir.to_path_buf(), e));
                continue;
            }
        };
        let path = entry.path();
        // `DirEntry::file_type` does not follow symlinks or junctions.
        match entry.file_type() {
            Ok(ft) if ft.is_dir() => walk(&path, files, errors),
            Ok(_) => files.push((path, entry.file_name())),
            Err(e) => errors.push((path, e)),
        }
    }
}

/// Returns the paths whose file name `find_forbidden` reports.
fn forbidden_paths(files: &[(PathBuf, OsString)]) -> Vec<PathBuf> {
    // A name that is not valid Unicode cannot equal the ASCII `winhttp.dll`.
    let utf8_files: Vec<(&PathBuf, &str)> = files
        .iter()
        .filter_map(|(path, name)| name.to_str().map(|n| (path, n)))
        .collect();
    let names: Vec<&str> = utf8_files.iter().map(|(_, n)| *n).collect();
    let forbidden = find_forbidden(&names);
    utf8_files
        .into_iter()
        .filter(|(_, n)| forbidden.iter().any(|f| f == n))
        .map(|(path, _)| path.clone())
        .collect()
}
