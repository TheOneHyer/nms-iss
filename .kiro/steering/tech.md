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
| `./dev check` | Single fast-check entry point: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, then the `winhttp.dll` artifact scan and `iss-tools re-lint`. Stops at the first failure. |
| `./dev build` | Build the workspace with the development profile. |
| `./dev build -Dist` | Build the workspace with the `dist` profile. |
| `./dev test` | Run the Rust workspace tests. |
| `./dev fmt` | Apply `cargo fmt --all`. |
| `./dev deny` | Run `cargo deny check` for advisories, licenses, bans, and sources. |
| `./dev probe-run -Probes <names> [-AllowBuildMismatch] [-DryRun] [-ResultJson]` | Check probe-session preconditions, prepare the session directory, and print the `USER STEP` command. `-ResultJson` also writes one-line `ISS-PROBE-RUN-JSON` records for the Workbench. The agent runs it only with `-DryRun`. |
| `./dev test-probes` | Run the Python Probe_Test_Suite in the probe virtual environment. |
| `./dev sigscan` | Resolve the signature and NMS.rs ownership catalogs against the installed `NMS.exe` and write `.iss/sigscan.json`. |
| `./dev re-lint` | Lint the RE notes against the conventions and question catalog; `./dev check` runs it after the other checks. |
| `./dev probe-check <session-log>` | Validate a probe Session_Log and print its summary. |
| `./dev workbench [args]` | Build the developer-only Probe Workbench (`iss-companion`) into the staged target `.iss\workbench\build`, outside `target/`, and run the staged executable. It needs neither Python nor `probes/.venv/` to start. `-Session`, `-OutputRoot`, `-Checklists`, and `-RepoRoot` forward as `--session`, `--output-root`, `--checklists`, and `--repo-root`. |
| `./dev companion [args]` | Alias of `./dev workbench`. |
| `./dev ci` | Run `check`, release and `dist` builds, the artifact scan again, `deny`, the PowerShell script tests, and the Python probe tests. |

`./dev check` is the one definition of the fast checks. The `fast-checks-after-task` hook and the `ci` task both invoke it; do not maintain a separate list of equivalent checks in hooks, CI, or documentation. The GitHub Actions workflow runs `tools/dev.ps1 ci` so local and CI verification share the same entry points.

## Probe Workbench

- Start the Workbench with `./dev workbench`, not from `target\`. The staged build keeps the running executable out of `target/`, so `./dev check` can run from inside the Workbench without the Windows file lock. A Workbench started from `target\` disables the check step.
- The Workbench_State_Directory is `<repo>\.iss\workbench\`. It holds the Workbench settings, Pipeline_Records not yet attached to a run, and the staged build. `.iss/` is git-ignored.
- The Workbench starts child processes only through `crates/iss-companion/src/platform/process_runner.rs`, and only for the allowlisted commands in `docs/design/ADR-0011-probe-workbench-allowlisted-launches.md`. Dev_Tasks run through the verified 64-bit PowerShell 7.
- The Workbench writes Run_Record schema 2. It reads schema 1 and migrates a schema 1 record only after an explicit confirmation. A schema other than 1 or 2 opens read-only.
- Checklist_Definition schema 2 adds the `pipeline` and `checker` field sources. Schema 1 rejects them. The authoring rules are in `docs/testing/checklists/README.md`.
- Tool versions for the Workbench's tools stay in `tools/tools.toml`.
