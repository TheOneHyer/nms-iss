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

## PowerShell tests

- Use Pester 5 for scripts, with test files under `tools/tests/` named `*.Tests.ps1`. Prefer table-driven cases for variations of the same behavior.
- Run all script tests with `./dev test-scripts`. It selects an installed Pester 5.5 or newer and fails when any test fails. `./dev ci` includes this suite.
- Use `TestDrive:` for every filesystem fixture. Tests must not read from or write to the real game installation, `%APPDATA%\HelloGames\NMS`, or `%USERPROFILE%\NMS-Save-Backups`.
- Tests must not depend on the real game, real saves, or installed developer tools. Inject tool results and mock external lookups such as PyPI; keep test paths under temporary directories.
- Preserve the safety guards in existing suites, including the checks that reject paths under the real saves folder.

## Python probe tests

- The Probe_Test_Suite is the standard-library `unittest` suite for the Probe_Library under `probes/tests/`. Run it with `./dev test-probes`, which uses `probes/.venv/Scripts/python.exe -m unittest discover -s probes/tests -t probes -v`, passes its exit code through, and exits 4 with a message when the virtual environment is missing.
- These tests need no game, saves, or `nmspy` import: they inject clocks, memory queries, and readers, and scan the probe sources for forbidden write and game-call APIs. Keep them that way.
- `./dev ci` runs `./dev probe-env` when `probes/.venv` is missing, then runs `test-probes`.

In-game and other manual checks are separate from the automated suites and always use a backed-up test save. Probe sessions are user-run checks on a backed-up Test_Save; the agent runs `probe-run` only with `-DryRun`.
