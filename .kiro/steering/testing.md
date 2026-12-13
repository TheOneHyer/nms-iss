---
inclusion: always
---

# Testing conventions

## Rust tests

- Use `proptest` for universal properties of pure logic. Keep the logic under test in `iss-logic`, free of Windows and game dependencies, and put property tests in `crates/iss-logic/tests/*_props.rs`.
- Run at least 100 cases per property. Use `proptest` strategies to generate inputs; do not build a custom property-test framework.
- Add ordinary `#[test]` unit tests for concrete examples, parsing failures, and boundary cases. Use fixture or integration tests for I/O wrappers such as the doctor and artifact scanner.
- A test must validate real behavior. Do not use mocks or fabricated results to make a failing implementation appear correct.

Tag each property test with its feature, property number, and title from the design:

```rust
// Feature: <spec-name>, Property <N>: <property title>
```

Annotate each property with the acceptance criteria it validates, using the design's wording:

```rust
/// **Validates: Requirements <x.y>, <x.y>**
```

Implement only properties named and numbered in the design. If a new property is needed, update the design first rather than silently adding one.

Run Rust tests with `./dev test`; `./dev check` runs them as part of the fast checks.

## Companion tests

- Keep Companion universal properties in `iss-logic`, with `proptest` suites in `crates/iss-logic/tests/companion_*_props.rs` and at least 256 cases per property. Use the existing `// Feature: probe-session-companion, Property <N>: <title>` tag and `/// **Validates: Requirements <x.y>, <x.y>**` annotation, and implement only properties named and numbered in the design.
- Workbench universal properties follow the same rules. Their `proptest` suites are `crates/iss-logic/tests/workbench_*_props.rs`, with at least 256 cases per property, the tag `// Feature: probe-workbench, Property <N>: <title>`, and the `**Validates**` annotation.
- Put Companion I/O and GUI integration tests in `crates/iss-companion/tests/`. Use `tempfile` directory trees with synthetic `session.json`, `session.jsonl`, checklist, screenshot, and Run_Record fixtures; inject output roots, clocks, file failures, and platform capabilities.
- Companion tests are temp-only: they must not read or write the real game installation, real Probe output, `%APPDATA%\HelloGames\NMS`, or `%USERPROFILE%\NMS-Save-Backups`, and must not require NMS, pyMHF, Python, or `probes/.venv`.
- Workbench tests also must not launch NMS, pyMHF, Steam, or a real `probe-run`, and must not start a Game_Launch. Process-runner tests use a test-only stand-in child that runs no game, pyMHF, or probe code. Screenshot-watch tests use synthetic Steam, Screenshots, and Captures trees with an injected known-folder resolver.
- Keep the forbidden-capability source scan over the Companion source. It rejects global hotkeys, Windows hooks, synthetic input, process-memory access, screen-capture APIs/crates, and any pyMHF/nmspy dependency. It allows process-launch constructs only in `crates/iss-companion/src/platform/process_runner.rs`, allows launch targets only from the allowlisted commands (`dev.ps1`, `pymhf.exe`, `explorer.exe`), and restricts `windows-sys` features to an explicit list. `NMS.exe`, Steam URLs, DLL loaders, and `rundll32` are never launch targets. See `docs/design/ADR-0011-probe-workbench-allowlisted-launches.md`.
- Keep GUI tests headless: drive egui frames without opening a window or capturing a screen. Cover accessible names, keyboard reachability and visible focus, non-color status, app-local hotkey focus scope, and required actions at 100%, 150%, and 200% zoom.
- Delivered-definition tests load all six `docs/testing/checklists/*.toml` files and a synthetic future-Probe definition from a temp directory.
- The manual second-monitor keyboard/accessibility review runs without NMS and supplements the automated checks; it does not replace the Test_Save procedure or `probe-check`.

The Companion is a workspace member, so `./dev test` runs its suites and `./dev check` covers them in the fast checks.

## PowerShell tests

- Use Pester 5 for scripts, with test files under `tools/tests/` named `*.Tests.ps1`. Prefer table-driven cases for variations of the same behavior.
- Run all script tests with `./dev test-scripts`. It selects an installed Pester 5.5 or newer and fails when any test fails. `./dev ci` includes this suite.
- Use `TestDrive:` for every filesystem fixture. Tests must not read from or write to the real game installation, `%APPDATA%\HelloGames\NMS`, or `%USERPROFILE%\NMS-Save-Backups`.
- Tests must not depend on the real game, real saves, or installed developer tools. Inject tool results and mock external lookups such as PyPI; keep test paths under temporary directories.
- Preserve the safety guards in existing suites, including the checks that reject paths under the real saves folder.
- `tools/tests/dev-bridge.Tests.ps1` covers the `workbench` and `companion` dispatch, including forwarded arguments. `tools/tests/probe-run.Tests.ps1` covers `-ResultJson` and `interactive_console = false`. Both use `TestDrive:` only.

## Python probe tests

- The Probe_Test_Suite is the standard-library `unittest` suite for the Probe_Library under `probes/tests/`. Run it with `./dev test-probes`, which uses `probes/.venv/Scripts/python.exe -m unittest discover -s probes/tests -t probes -v`, passes its exit code through, and exits 4 with a message when the virtual environment is missing.
- These tests need no game, saves, or `nmspy` import: they inject clocks, memory queries, and readers, and scan the probe sources for forbidden write and game-call APIs. Keep them that way.
- `./dev ci` runs `./dev probe-env` when `probes/.venv` is missing, then runs `test-probes`.

In-game and other manual checks are separate from the automated suites and always use a backed-up test save. Probe sessions are user-run checks on a backed-up Test_Save; the agent runs `probe-run` only with `-DryRun`. A user's explicit click in the Workbench counts as the user action (ADR-0011). The manual Workbench review in `docs/testing/companion-accessibility-review.md` runs without NMS or pyMHF.
