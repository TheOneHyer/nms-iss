//! Integration tests for `iss-tools re-lint`.
//!
//! Every fixture note tree is written under a `tempfile` directory. `--notes`
//! and `--local` always point into that directory, so the tests never read or
//! write the repository's real `docs/re-notes`, `.iss`, the game installation,
//! or the saves folders.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const CATALOG: &str = r"| ID | Topic | Question | Needed by | Method |
|----|-------|----------|-----------|--------|
| DQ-01 | layout | Where are the inventory arrays? | search-and-grid:Confirmed | static-scan, probe |
| DQ-02 | reach | Which containers are reachable? | search-and-grid:Inferred | reference, probe |
| DQ-03 | ownership | Which functions does NMS.rs own? | loader-and-skeleton:Inferred | reference |
";

const INFERRED_FACT: &str = r"### Reference fact

- Tag: Inferred
- Game_Build: 187408
- Source: reference/NMS.rs/rust/src/lib.rs @ 0123abc
- Date: 2026-12-06
- Value: 0x10
- Question: DQ-01
- Method: reference

History:
- 2026-12-06 — Inferred: seeded from the pinned source.
";

const MISSING_SOURCE: &str = r"### Missing source

- Tag: Inferred
- Game_Build: 187408
- Date: 2026-12-06
- Value: 0x10

History:
- 2026-12-06 — Inferred: seeded.
";

const EMPTY_HISTORY: &str = r"### Empty history

- Tag: Inferred
- Game_Build: 187408
- Source: reference/NMS.rs @ 0123abc
- Date: 2026-12-06
- Value: 0x10

History:
";

const BAD_TAG: &str = r"### Bad tag

- Tag: Certain
- Game_Build: 187408
- Source: reference/NMS.rs @ 0123abc
- Date: 2026-12-06
- Value: 0x10

History:
- 2026-12-06 — Inferred: seeded.
";

const BAD_DATE: &str = r"### Bad date

- Tag: Inferred
- Game_Build: 187408
- Source: reference/NMS.rs @ 0123abc
- Date: 2026-02-30
- Value: 0x10

History:
- 2026-12-06 — Inferred: seeded.
";

const BAD_BUILD: &str = r"### Bad build

- Tag: Inferred
- Game_Build: 187408a
- Source: reference/NMS.rs @ 0123abc
- Date: 2026-12-06
- Value: 0x10

History:
- 2026-12-06 — Inferred: seeded.
";

const CONFIRMED_NO_REPRO: &str = r"### Confirmed without reproduction

- Tag: Confirmed
- Game_Build: 187408
- Source: Ghidra headless analysis, 2026-12-06
- Date: 2026-12-06
- Value: 0x10
- Evidence: the instruction at 0x140001000 reads the field

History:
- 2026-12-06 — Confirmed: observed.
";

const UNKNOWN_VALUE: &str = r"### Unknown with guessed value

- Tag: Unknown
- Game_Build: 187408
- Source: reference/NMS.py @ 0123abc
- Date: 2026-12-06
- Value: 0x10
- Evidence: a reference suggests 0x10

History:
- 2026-12-06 — Unknown: value is a guess.
";

const UNKNOWN_QUESTION: &str = r"### Unknown question

- Tag: Inferred
- Game_Build: 187408
- Source: reference/NMS.rs @ 0123abc
- Date: 2026-12-06
- Value: 0x10
- Question: DQ-99

History:
- 2026-12-06 — Inferred: seeded.
";

const BAD_METHOD: &str = r"### Bad method

- Tag: Inferred
- Game_Build: 187408
- Source: reference/NMS.rs @ 0123abc
- Date: 2026-12-06
- Value: 0x10
- Method: magic

History:
- 2026-12-06 — Inferred: seeded.
";

const PROBE_CITATION: &str = r"### Probe without citation

- Tag: Inferred
- Game_Build: 187408
- Source: read-only probe session
- Date: 2026-12-06
- Value: 0x10
- Evidence: observed the value
- Method: probe

History:
- 2026-12-06 — Inferred: observed.
";

const LAYOUT_CROSS_CHECK: &str = r"### Confirmed layout without cross-check

- Tag: Confirmed
- Game_Build: 187408
- Source: Ghidra headless analysis, 2026-12-06
- Date: 2026-12-06
- Value: inventory store stride 0x20
- Evidence: reproduce with the ghidra layout script
- Question: DQ-01
- Method: ghidra

History:
- 2026-12-06 — Confirmed: observed.
";

const STALE_CONFIRMED: &str = r"### Confirmed on older build

- Tag: Confirmed
- Game_Build: 186923
- Source: Ghidra headless analysis, 2026-11-28
- Date: 2026-11-28
- Value: 0x10
- Evidence: reproduce with the ghidra layout script

History:
- 2026-11-28 — Confirmed: observed.
";

/// Entries for two builds: one Confirmed layout answer, one Inferred reach
/// answer for 187408, and an Inferred ownership answer for another build.
const COVERAGE_NOTES: &str = r"### Current layout fact

- Tag: Confirmed
- Game_Build: 187408
- Source: Ghidra headless analysis, 2026-12-06
- Date: 2026-12-06
- Value: mInventories stride 0x20
- Evidence: reproduce with the ghidra layout script
- Question: DQ-01
- Method: ghidra
- Cross_Check: inventory UI shows 48 slots; mCapacity reads 48

History:
- 2026-12-06 — Confirmed: observed.

### Current reach fact

- Tag: Inferred
- Game_Build: 187408
- Source: reference/NMS.rs @ 0123abc
- Date: 2026-12-06
- Value: reach list function
- Question: DQ-02
- Method: reference

History:
- 2026-12-06 — Inferred: seeded.

### Older build fact

- Tag: Inferred
- Game_Build: 186923
- Source: reference/NMS.rs @ 0123abc
- Date: 2026-11-28
- Value: older ownership answer
- Question: DQ-03
- Method: reference

History:
- 2026-11-28 — Inferred: seeded.
";

/// A temporary notes directory with a valid catalog and a missing local config.
struct Notes {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    local: PathBuf,
}

impl Notes {
    fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("notes");
        fs::create_dir_all(&dir).expect("create notes dir");
        fs::write(dir.join("diagnosis-questions.md"), CATALOG).expect("write catalog");
        let local = tmp.path().join("local.toml");
        Self {
            _tmp: tmp,
            dir,
            local,
        }
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.dir.join(name), text).expect("write notes file");
    }

    fn write_local(&self, text: &str) {
        fs::write(&self.local, text).expect("write local config");
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_iss-tools"))
            .arg("re-lint")
            .arg("--notes")
            .arg(&self.dir)
            .arg("--local")
            .arg(&self.local)
            .args(args)
            .output()
            .expect("run iss-tools re-lint")
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_exit(output: &Output, code: i32, label: &str) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "{label} stdout:\n{}\nstderr:\n{}",
        stdout(output),
        stderr(output)
    );
}

fn coverage_row<'a>(text: &'a str, id: &str) -> &'a str {
    text.lines()
        .find(|line| line.trim_start().starts_with(id))
        .unwrap_or_else(|| panic!("missing coverage row {id}:\n{text}"))
}

#[test]
fn clean_tree_exits_zero_and_ignores_excluded_files() {
    let notes = Notes::new();
    notes.write("inventory-layout.md", INFERRED_FACT);
    // These names are not fact files; a malformed entry here must be ignored.
    notes.write("conventions.md", "### Not a fact\n");
    notes.write("diagnosis-summary.md", "### Not a fact either\n");

    let out = notes.run(&[]);
    let text = stdout(&out);

    assert_exit(&out, 0, "clean tree");
    assert!(
        text.contains("re-lint: 0 error(s), 0 warning(s) in 1 entry"),
        "stdout: {text}"
    );
    assert!(!text.contains("error:"), "stdout: {text}");
}

#[test]
fn each_error_rule_exits_one_and_names_the_rule_file_and_entry() {
    // name, fixture, expected rule id, expected detail, entry title
    let cases = [
        (
            "missing-source",
            MISSING_SOURCE,
            "missing-field",
            "missing required field `Source`",
            "Missing source",
        ),
        (
            "empty-history",
            EMPTY_HISTORY,
            "missing-field",
            "missing required field `History`",
            "Empty history",
        ),
        (
            "bad-tag",
            BAD_TAG,
            "bad-tag",
            "invalid Tag `Certain`",
            "Bad tag",
        ),
        (
            "bad-date",
            BAD_DATE,
            "bad-date",
            "invalid Date `2026-02-30`",
            "Bad date",
        ),
        (
            "bad-build",
            BAD_BUILD,
            "bad-build",
            "invalid Game_Build `187408a`",
            "Bad build",
        ),
        (
            "confirmed-no-repro",
            CONFIRMED_NO_REPRO,
            "confirmed-no-repro",
            "lacks reproduction steps in Evidence",
            "Confirmed without reproduction",
        ),
        (
            "unknown-value",
            UNKNOWN_VALUE,
            "unknown-value",
            "Value is `0x10`, not `Unknown`; Notes field is absent",
            "Unknown with guessed value",
        ),
        (
            "unknown-question",
            UNKNOWN_QUESTION,
            "unknown-question",
            "Question `DQ-99` is not in the Question_Catalog",
            "Unknown question",
        ),
        (
            "bad-method",
            BAD_METHOD,
            "bad-method",
            "invalid Method `magic`",
            "Bad method",
        ),
        (
            "probe-citation",
            PROBE_CITATION,
            "probe-citation",
            "missing: Session_Log path, Game_Build, nmspy version",
            "Probe without citation",
        ),
        (
            "layout-cross-check",
            LAYOUT_CROSS_CHECK,
            "layout-cross-check",
            "must be tagged Inferred until a `Cross_Check` is added",
            "Confirmed layout without cross-check",
        ),
    ];

    for (name, fixture, rule, detail, title) in cases {
        let notes = Notes::new();
        notes.write("broken.md", fixture);

        let out = notes.run(&[]);
        let text = stdout(&out);

        assert_exit(&out, 1, name);
        assert!(text.contains(rule), "{name} stdout: {text}");
        assert!(text.contains(detail), "{name} stdout: {text}");
        assert!(text.contains("broken.md"), "{name} stdout: {text}");
        assert!(text.contains(title), "{name} stdout: {text}");
        assert!(
            text.contains("re-lint: 1 error(s), 0 warning(s) in 1 entry"),
            "{name} stdout: {text}"
        );
    }
}

#[test]
fn warning_only_tree_exits_zero() {
    let notes = Notes::new();
    notes.write("stale.md", STALE_CONFIRMED);

    let out = notes.run(&["--build", "187408"]);
    let text = stdout(&out);

    assert_exit(&out, 0, "warning-only tree");
    assert!(text.contains("warning:"), "stdout: {text}");
    assert!(text.contains("stale-confirmed"), "stdout: {text}");
    assert!(
        text.contains("Confirmed Game_Build `186923` differs from installed build `187408`"),
        "stdout: {text}"
    );
    assert!(
        text.contains("re-lint: 0 error(s), 1 warning(s) in 1 entry"),
        "stdout: {text}"
    );
}

#[test]
fn coverage_uses_explicit_build_and_reports_blockers() {
    let notes = Notes::new();
    notes.write("coverage.md", COVERAGE_NOTES);
    // `--build` must override the build recorded in Local_Config.
    notes.write_local("schema = 1\ngame_build = \"186923\"\n");

    let out = notes.run(&["--coverage", "--build", "187408"]);
    let text = stdout(&out);

    assert_exit(&out, 0, "coverage with --build");
    assert!(
        text.contains("coverage for Game_Build 187408:"),
        "stdout: {text}"
    );
    let dq01 = coverage_row(&text, "DQ-01");
    assert!(
        dq01.contains("layout") && dq01.contains("Confirmed"),
        "row: {dq01}"
    );
    let dq02 = coverage_row(&text, "DQ-02");
    assert!(
        dq02.contains("reach") && dq02.contains("Inferred"),
        "row: {dq02}"
    );
    let dq03 = coverage_row(&text, "DQ-03");
    assert!(
        dq03.contains("ownership") && dq03.contains("Unanswered"),
        "row: {dq03}"
    );
    assert!(
        dq03.contains("BLOCKER: loader-and-skeleton needs Inferred"),
        "row: {dq03}"
    );
    assert!(
        text.contains("coverage: 3 question(s), 1 blocker(s)"),
        "stdout: {text}"
    );
}

#[test]
fn coverage_without_build_flag_uses_local_config() {
    let notes = Notes::new();
    notes.write("coverage.md", COVERAGE_NOTES);
    notes.write_local("schema = 1\ngame_build = \"187408\"\n");

    let out = notes.run(&["--coverage"]);
    let text = stdout(&out);

    assert_exit(&out, 0, "coverage from local config");
    assert!(
        text.contains("coverage for Game_Build 187408:"),
        "stdout: {text}"
    );
    assert!(
        coverage_row(&text, "DQ-01").contains("Confirmed"),
        "stdout: {text}"
    );
    assert!(
        text.contains("coverage: 3 question(s), 1 blocker(s)"),
        "stdout: {text}"
    );
}

#[test]
fn coverage_without_a_known_build_exits_one() {
    let notes = Notes::new();
    notes.write("coverage.md", COVERAGE_NOTES);

    let out = notes.run(&["--coverage"]);
    let err = stderr(&out);

    assert_exit(&out, 1, "coverage without build");
    assert!(
        err.contains("--coverage requires a known Game_Build"),
        "stderr: {err}"
    );
}

/// Ensures every fixture path is under the OS temp directory.
#[test]
fn fixture_paths_stay_under_the_temp_directory() {
    let notes = Notes::new();
    let temp = std::env::temp_dir();
    assert!(
        notes.dir.starts_with(&temp),
        "{} is not under {}",
        notes.dir.display(),
        temp.display()
    );
    assert!(notes.local.starts_with(&temp));
}
