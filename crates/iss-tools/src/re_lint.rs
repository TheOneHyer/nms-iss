//! `iss-tools re-lint`: validate RE notes and report question coverage.
//!
//! Reads the Markdown files selected by [`iss_logic::re_notes::is_notes_file`]
//! from the notes directory, parses the `Question_Catalog` from
//! `diagnosis-questions.md` in that directory, and calls the pure lint and
//! coverage functions in `iss-logic`. The installed `Game_Build` comes from the
//! doctor's `Local_Config` when present; `--build` overrides it. A missing local
//! config is normal on CI and only disables staleness warnings.
//!
//! Exit codes: 0 = no lint error (warnings allowed), 1 = a lint error, an
//! unreadable/invalid input, or `--coverage` without a known build.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use iss_logic::coverage::{self, QuestionCoverage};
use iss_logic::question_catalog::{QuestionCatalog, parse_catalog};
use iss_logic::re_notes::{FactEntry, is_notes_file, lint, parse_notes};
use serde::Deserialize;

use crate::cli::ReLintArgs;

const EXIT_FAILURE: u8 = 1;

/// The only part of `.iss/local.toml` that `re-lint` needs.
///
/// A dedicated minimal model keeps a missing or older local config from
/// failing the command; the full doctor model lives in `doctor::report`.
#[derive(Debug, Deserialize)]
struct LocalBuild {
    game_build: Option<String>,
}

/// Runs the linter and prints findings and optional coverage.
pub fn run(args: &ReLintArgs) -> ExitCode {
    let local_build = match read_local_build(&args.local) {
        Ok(build) => build,
        Err(message) => {
            eprintln!("re-lint: {message}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    let build = args.build.or(local_build);

    if args.coverage && build.is_none() {
        eprintln!(
            "re-lint: --coverage requires a known Game_Build; pass --build <n> or provide {}",
            args.local.display()
        );
        return ExitCode::from(EXIT_FAILURE);
    }

    let catalog = match load_catalog(&args.notes) {
        Ok(catalog) => catalog,
        Err(message) => {
            eprintln!("re-lint: {message}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    let entries = match load_entries(&args.notes) {
        Ok(entries) => entries,
        Err(message) => {
            eprintln!("re-lint: {message}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };

    let report = lint(&entries, &catalog, build);
    for finding in &report.errors {
        println!("error: {}", finding.message);
    }
    for finding in &report.warnings {
        println!("warning: {}", finding.message);
    }
    println!(
        "re-lint: {} error(s), {} warning(s) in {} entr{}",
        report.errors.len(),
        report.warnings.len(),
        entries.len(),
        if entries.len() == 1 { "y" } else { "ies" }
    );

    if let Some(build) = build.filter(|_| args.coverage) {
        print_coverage(&entries, &catalog, build);
    }

    if report.exit_code() == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(EXIT_FAILURE)
    }
}

/// Reads the `game_build` value from `Local_Config`, if the file and key exist.
///
/// `Unknown` and an empty value mean "no build known" rather than an error:
/// the doctor writes `Unknown` when it cannot read the game build.
fn read_local_build(path: &Path) -> Result<Option<u32>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let local: LocalBuild =
        toml::from_str(&text).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
    match local.game_build.as_deref() {
        None | Some("" | "Unknown") => Ok(None),
        Some(value) => parse_build(value)
            .map(Some)
            .ok_or_else(|| format!("{}: invalid game_build `{value}`", path.display())),
    }
}

/// Parses a decimal build number, rejecting signs and surrounding whitespace.
fn parse_build(value: &str) -> Option<u32> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

/// Reads and parses `diagnosis-questions.md` from the notes directory.
fn load_catalog(notes_dir: &Path) -> Result<QuestionCatalog, String> {
    let path = notes_dir.join("diagnosis-questions.md");
    let text =
        fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    parse_catalog(&text).map_err(|errors| {
        let mut message = format!("invalid Question_Catalog {}:", path.display());
        for error in &errors {
            message.push_str("\n  ");
            message.push_str(&error.to_string());
        }
        message
    })
}

/// Reads every selected notes file, in file-name order.
fn load_entries(notes_dir: &Path) -> Result<Vec<FactEntry>, String> {
    let paths = notes_files(notes_dir)?;
    let mut entries = Vec::new();
    for path in paths {
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        entries.extend(parse_notes(&path.to_string_lossy(), &text));
    }
    Ok(entries)
}

/// Lists the notes files directly in `notes_dir` using the shared selector.
fn notes_files(notes_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let read_dir = fs::read_dir(notes_dir)
        .map_err(|e| format!("cannot read notes directory {}: {e}", notes_dir.display()))?;
    let mut paths = Vec::new();
    for entry in read_dir {
        let entry = entry.map_err(|e| {
            format!(
                "cannot read an entry in notes directory {}: {e}",
                notes_dir.display()
            )
        })?;
        let path = entry.path();
        if path.is_file() && is_notes_file(&path.to_string_lossy()) {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

/// Prints one row per catalog question, marking dependent specs that are
/// blocked because the strongest tag is below their minimum.
fn print_coverage(entries: &[FactEntry], catalog: &QuestionCatalog, build: u32) {
    let rows = coverage::coverage(entries, catalog, build);
    let mut blocker_count = 0;

    println!("coverage for Game_Build {build}:");
    for row in &rows {
        let (topic, blockers) = coverage_row(catalog, row);
        blocker_count += blockers.len();
        if blockers.is_empty() {
            println!("  {:<6} {:<13} {}", row.id, topic, row.strongest.as_str());
        } else {
            println!(
                "  {:<6} {:<13} {}  BLOCKER: {}",
                row.id,
                topic,
                row.strongest.as_str(),
                blockers.join("; ")
            );
        }
    }
    println!(
        "coverage: {} question(s), {} blocker(s)",
        rows.len(),
        blocker_count
    );
}

/// Returns the topic and the `spec needs minimum` descriptions that are
/// blockers for one coverage row.
fn coverage_row<'a>(
    catalog: &'a QuestionCatalog,
    row: &QuestionCoverage,
) -> (&'a str, Vec<String>) {
    let Some(question) = catalog.get(&row.id) else {
        return ("?", Vec::new());
    };
    let blockers = question
        .needed_by
        .iter()
        .filter(|needed| coverage::is_blocker(row.strongest, needed.minimum))
        .map(|needed| format!("{} needs {}", needed.spec, needed.minimum.as_str()))
        .collect();
    (question.topic.as_str(), blockers)
}
