---
inclusion: always
---

# Technical stack and command bridge

## Tool versions

The machine-readable source of truth for minimum and recorded tool versions is #[[file:tools/tools.toml]]. The generated human-readable inventory is #[[file:docs/tools.md]]. Consult those files rather than copying versions into steering or other documents.

Rust uses the native Windows MSVC toolchain. Do not use a Linux Rust toolchain for this repository.

## Windows tool bridge

From WSL, `./dev <task> [args...]` is the single mechanism for running native Windows project tools:

```text
./dev (bash shim) -> PowerShell 7 tools/dev.ps1 -> cargo/rustc, git.exe, gh.exe, py, ...
```

The shim resolves `tools/dev.ps1` to a Windows path with `wslpath -w` and execs 64-bit PowerShell 7 with the remaining arguments as an argument array. `tools/dev.ps1` likewise invokes executables with argument arrays, never by interpolating values into a command string. This preserves paths containing spaces or apostrophes, such as the repository path and `No Man's Sky`, as single arguments.

From Windows, run `tools/dev.ps1` under PowerShell 7; this is the same dispatcher, not a second bridge. Do not invoke Linux `cargo`, `rustc`, or Linux `git` for repository tasks.

Git for Windows (`git.exe`) is the only Git for this repository, from both Windows and WSL. Use it for all Git operations. Never change global or system Git configuration.

## Commands

Run these from the repository root in WSL:

| Command | Purpose |
|---------|---------|
| `./dev check` | Single fast-check entry point: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, then the `winhttp.dll` artifact scan. Stops at the first failure. |
| `./dev build` | Build the workspace with the development profile. |
| `./dev build -Dist` | Build the workspace with the `dist` profile. |
| `./dev test` | Run the Rust workspace tests. |
| `./dev fmt` | Apply `cargo fmt --all`. |
| `./dev deny` | Run `cargo deny check` for advisories, licenses, bans, and sources. |
| `./dev ci` | Run `check`, release and `dist` builds, the artifact scan again, `deny`, and the PowerShell script tests. |

`./dev check` is the one definition of the fast checks. The `fast-checks-after-task` hook and the `ci` task both invoke it; do not maintain a separate list of equivalent checks in hooks, CI, or documentation. The GitHub Actions workflow runs `tools/dev.ps1 ci` so local and CI verification share the same entry points.