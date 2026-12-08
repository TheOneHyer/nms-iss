# crates/

Rust member crates of the root Cargo workspace (edition 2024, MSVC toolchain).

| Crate | Belongs here |
|-------|--------------|
| `iss-logic/` | Pure, portable logic with no Windows or game code. Property-tested with `proptest`. |
| `iss-game/` | Windows-specific game-facing code, gated with `#[cfg(windows)]`. |
| `iss-dll/` | The mod DLL (`cdylib`). Its output is `iss_dll.dll`, never `winhttp.dll`. |
| `iss-tools/` | Developer binary `iss-tools` (environment doctor, artifact scan). |
| `iss-companion/` | Developer-only external Companion for Probe_Sessions; separate desktop process with no game-process dependency. |

Build output goes to the workspace `target/` folder, which is not committed.
