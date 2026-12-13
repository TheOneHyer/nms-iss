# crates/

Rust member crates of the root Cargo workspace (edition 2024, MSVC toolchain).

| Crate | Belongs here |
|-------|--------------|
| `iss-logic/` | Pure, portable logic with no Windows or game code. Property-tested with `proptest`. Workbench logic is in the `workbench_*` modules: the pipeline, runner-result parsing, command arguments, registration, screenshot rules, theme and contrast, checker results, and state authorization. Its property tests are `tests/workbench_*_props.rs`. |
| `iss-game/` | Windows-specific game-facing code, gated with `#[cfg(windows)]`. |
| `iss-dll/` | The mod DLL (`cdylib`). Its output is `iss_dll.dll`, never `winhttp.dll`. |
| `iss-tools/` | Developer binary `iss-tools` (environment doctor, artifact scan). |
| `iss-companion/` | Developer-only Probe Workbench (window title "ISS Probe Workbench"; the evolved Probe Session Companion) for Probe_Sessions. A separate desktop process with no game-process dependency. Its only child-process launches are in `src/platform/process_runner.rs`, for the commands in ADR-0011. Its integration tests are in `tests/`. |

Build output goes to the workspace `target/` folder, which is not committed. The
Workbench's staged build goes to `.iss/workbench/build`, started with `./dev workbench`.
