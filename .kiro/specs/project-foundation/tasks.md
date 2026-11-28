# Implementation Plan: project-foundation

## Overview

This plan builds the ISS development environment in the order the design depends on. Phase 1 bootstraps the repository and the single WSL→Windows bridge (`./dev` → `tools/dev.ps1`). Phase 2 installs only the missing tools and records their versions. Phase 3 creates the Cargo workspace and the winhttp.dll guard. Phase 4 builds the read-only doctor test-first. Phases 5 and 6 add the save scripts and the guardrail hook. Phase 7 writes steering and project documents. Phase 8 sets up the probe environment and reference clones. Phase 9 installs Ghidra and x64dbg. Phase 10 creates the GitHub repository and CI, pushing only after `./dev ci` passes locally.

Implementation languages: Rust (edition 2024, MSVC toolchain) for crates, PowerShell 7 for scripts with Pester 5 tests, and bash only for the `./dev` shim.

Rules for every task:

- Run Windows tools through the bridge (`./dev <task>`) or call `git.exe`, `gh.exe`, and `pwsh.exe` directly. Never use Linux `git` or a Linux Rust toolchain for this repository.
- Quote every path. The repo path contains spaces and the game folder contains an apostrophe.
- Never change global or system git config. Never write to the game folder or to `%APPDATA%\HelloGames\NMS`.
- No task may produce, copy, or rename any file to `winhttp.dll`.
- Steps marked **USER STEP** need the user. Pause, print the exact command or click sequence, and wait for the user to confirm before continuing.

## Tasks

- [x]   1. Bootstrap the repository and the Windows tool bridge
    - [x] 1.1 Create the directory layout, ignore files, and per-directory READMEs
        - Create `crates/iss-logic`, `crates/iss-game`, `crates/iss-dll`, `crates/iss-tools`, `probes`, `tools`, `tools/tests`, `tools/guard`, `docs/design`, `docs/testing`, `docs/re-notes`, `reference`, `.kiro/steering`, `.github/workflows`, `.vscode`
        - Write a short `README.md` in `crates/`, `probes/`, `tools/`, `docs/`, and `reference/` stating what belongs there (`reference/README.md` says clones are read-only and not committed)
        - Write `.gitignore` excluding: `/target/`, game binaries (`*.exe`, `*.dll`, `*.asi`), unpacked game data (`/unpacked/`, `*.MBIN`, `*.pak`), saves (`*.hg`, `/saves/`), Ghidra projects (`*.gpr`, `*.rep/`), dumps (`*.dmp`, `/dumps/`), probe output (`/probes/output/`, `/probes/.venv/`), `/.iss/`, and `/reference/*` with `!/reference/manifest.toml` and `!/reference/README.md`
        - Write `.ignore` with `!/reference/*` and the comment from the design, so ripgrep-based search sees the clones
        - Write `.gitattributes` (`* text=auto eol=lf`, `dev text eol=lf`, binary patterns for images/archives) and `.editorconfig` (utf-8, lf, final newline, 4-space indent; 2-space for `*.yml`, `*.json`, `*.toml`)
        - _Requirements: 7.1, 7.2, 7.3, 8.1, 8.2, 8.3, 8.4, 22.3, 22.4_

    - [x] 1.2 Create the `./dev` bash shim and the `tools/dev.ps1` task dispatcher
        - Write `./dev` exactly as in the design (`exec` pwsh 7 at `/mnt/c/Program Files/PowerShell/7/pwsh.exe` with `-NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$(wslpath -w ...)" "$@"`)
        - Write `tools/dev.ps1` with `$ErrorActionPreference = 'Stop'`, `Set-StrictMode -Version Latest`, cargo discovery via `PATH` then `$env:USERPROFILE\.cargo\bin`, and the tasks `check`, `fmt`, `build` (`-Dist` adds `--profile dist`), `test`, `deny`, `doctor`, `backup-saves`, `restore-saves`, `sync-reference`, `probe-env`, `test-scripts`, `ci`, plus a diagnostic `echo-args` task that prints each received argument as a JSON array
        - Call executables with argument arrays only (`& $exe @args`), never with a built command string
        - A task whose target script does not exist yet exits non-zero with `task '<name>' not available yet: <path> missing`
        - `check` runs, in order, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, then the winhttp artifact scan (wired in task 5.2); it stops at the first failure and names the failed step
        - `ci` runs `check`, `cargo build --workspace --release`, `cargo build --workspace --profile dist`, the artifact scan again, `deny`, and `test-scripts`
        - Verify: `./dev echo-args "a b" "No Man's Sky" 'x;y&z' '$env:USERNAME' ""` prints the five arguments unchanged
        - _Requirements: 3.1, 3.2, 3.3, 10.2, 18.5_

    - [x] 1.3 Initialize Git with Git for Windows and make the scaffold commit
        - Run `git.exe init -b main` in the repo root (repo-local only)
        - Run `git.exe config --get user.name` and `git.exe config --get user.email`; if either is empty, ask the user for the values and stop; do not set them
        - Run `git.exe update-index --add --chmod=+x dev` after staging, then commit the scaffold with `git.exe commit -m "chore: scaffold repository"`
        - Verify `git.exe status --porcelain` is clean and `git.exe ls-files` lists no `reference/` file other than `manifest.toml`/`README.md`
        - _Requirements: 3.4, 8.5, 24.5_

- [x]   2. Install and verify the developer toolchain
    - [x] 2.1 Create `tools/tools.toml`, the machine-readable tools inventory
        - Use standard TOML tables `[tool.<name>]` with fields `purpose`, `min`, `recorded`, `source`, `first_spec` for rustup, rust, vs_buildtools, git, gh, python, pwsh, pester, cargo_deny, jdk, ghidra, x64dbg, plus `[python_probe]` with `nmspy_default = "187080.0"` and `pymhf = "0.2.5"`
        - Re-check at implementation time: current Rust stable (rustup channel), newest Python 3.13 with a Windows installer, Pester 5 latest, cargo-deny latest, winget IDs; record any changed pin and note the check date in a header comment
        - Every `source` is a first-party vendor location (winget package of the vendor, rustup, PSGallery, crates.io, official GitHub releases)
        - _Requirements: 1.5, 2.1, 2.2_

    - [x] 2.2 Create `.vscode/extensions.json` and `.vscode/settings.json`
        - List exactly the Open VSX IDs from the design table (rust-analyzer, even-better-toml, vscode-lldb, ruff, basedpyright, ms-python.python, ms-python.debugpy, editorconfig, vscode-yaml, vscode-github-actions); re-confirm each exists on open-vsx.org; do not list `ms-python.vscode-pylance`
        - Write `settings.json` as in the design: `editor.formatOnSave`, rust-analyzer as Rust formatter, `files.watcherExclude` and `search.exclude` for `target`, `probes/.venv`, `.iss`, `reference/**/target`, `.git`; `search.useIgnoreFiles: true`; do not exclude `reference/` source from search
        - _Requirements: 4.1, 4.3, 4.4, 4.5, 22.4_

    - [x] 2.3 Write `tools/install-devtools.ps1` (core tools only)
        - Idempotent: detect each tool and its version first; install only what is missing or below `min`
        - Detection: `rustup --version`, `rustc -vV` (host must be `x86_64-pc-windows-msvc`), `vswhere.exe -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64` (any MSVC instance that links counts), `git.exe --version`, `gh.exe --version`, `py -3.13 --version` (reject a resolved path under `\WindowsApps\`), `pwsh --version`, newest `Get-Module -ListAvailable Pester`, `cargo deny --version`
        - Install: winget with the IDs from `tools/tools.toml`; `rustup toolchain install` with `rustfmt` and `clippy`; `Install-Module Pester -MinimumVersion 5.5 -Scope CurrentUser -Force -SkipPublisherCheck`; `cargo install --locked cargo-deny`
        - Before any install that needs elevation, print `USER STEP: approve the UAC prompt for <package>` with the exact winget command
        - Install each `.vscode/extensions.json` entry with `kiro.cmd --install-extension <id>` when `kiro.cmd` supports it; otherwise print a USER STEP to accept the IDE's recommended-extensions prompt
        - Write each installed version into `recorded` in `tools/tools.toml`, then regenerate `docs/tools.md` (table: tool, purpose, min, recorded, official source, first spec)
        - Never install Cheat Engine; never run `git config --global` or `--system`
        - _Requirements: 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 2.1, 2.3, 4.2, 23.6, 24.5_

    - [x] 2.4 Run the installer and record versions
        - Run `pwsh.exe -NoProfile -File tools/install-devtools.ps1` (through the bridge flags)
        - USER STEP: approve UAC for any winget install that requests elevation (for example VS Build Tools if no MSVC instance is found); pause and give the exact command
        - Expected: PowerShell 7.6.10 and existing Git/gh are detected and skipped unless below `min`; `rustc -vV` reports host `x86_64-pc-windows-msvc`; Pester 5.x and cargo-deny are present; `docs/tools.md` matches `tools/tools.toml`
        - _Requirements: 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 2.3, 4.2_

    - [x] 2.5 Write Pester tests for bridge argument passing
        - `tools/tests/dev-bridge.Tests.ps1`: call `tools/dev.ps1 echo-args` with an argument array containing a space, an apostrophe (`No Man's Sky`), `;&`, `$env:USERNAME`, double quotes, and an empty string; assert each arrives byte-for-byte and unexpanded
        - Add a case that runs the `./dev` shim through `wsl.exe`, skipped when `wsl.exe` is unavailable (CI)
        - Run `./dev test-scripts`; all tests pass
        - _Requirements: 3.3_

    - [x] 2.6 Write Pester tests for `docs/tools.md` generation
        - Feed a temp `tools.toml` to the generator function and assert every tool row and the recorded version appear
        - _Requirements: 2.1, 2.3_

- [-]   3. Checkpoint - toolchain verified
    - Ensure all tests pass, ask the user if questions arise.
    - Run `./dev test-scripts`; confirm `cargo --version`, `rustc -vV`, `cargo deny --version`, `py -3.13 --version` all succeed through the bridge
    - Commit with `git.exe` (`chore: tools inventory and workspace config`)

- [ ]   4. Create the Cargo workspace and crate skeletons
    - [ ] 4.1 Write the root `Cargo.toml`, `rust-toolchain.toml`, and `deny.toml`
        - Content as in the design: resolver 3, four members, `[workspace.package]` edition 2024 and `license = "GPL-3.0-or-later"`, workspace lints, workspace dependencies, `[profile.release]` and `[profile.dist]`
        - `rust-toolchain.toml`: channel = the Rust pin from `tools/tools.toml`, components `rustfmt`, `clippy`, target `x86_64-pc-windows-msvc`
        - Re-check each workspace dependency version on crates.io at implementation time and use the current compatible release
        - Leave `repository` as a placeholder until task 23.2 sets the real URL
        - `deny.toml` as in the design
        - _Requirements: 5.1, 5.2, 5.3, 5.4, 25.2_

    - [ ] 4.2 Create the `iss-logic` crate skeleton
        - `crates/iss-logic/Cargo.toml` with `edition.workspace = true`, `[lints] workspace = true`, `proptest` as a dev-dependency, and no Windows or game dependencies
        - `src/lib.rs` declares all modules up front so later tasks never edit it: `artifact_scan`, `version`, `vdf`, `build_marker`, `pe`, `backup_name`, `path_guard` (each an empty module file with a doc comment)
        - Add one passing proptest smoke test in `tests/smoke_props.rs` (for example, a string round-trip)
        - Verify `cargo tree -p iss-logic` shows no `windows*` or `winapi` crate
        - _Requirements: 5.1, 6.1, 6.2, 6.3, 6.4_

    - [ ] 4.3 Create the `iss-game` crate skeleton
        - Library crate, workspace lints and edition, Windows-specific items gated with `#[cfg(windows)]`, one passing `#[test]`
        - _Requirements: 6.1, 6.3_

    - [ ] 4.4 Create the `iss-dll` crate skeleton
        - `[lib] name = "iss_dll"`, `crate-type = ["cdylib", "rlib"]`; output is `iss_dll.dll`
        - Add a test asserting the configured library name (read from the crate's `Cargo.toml` via `env!("CARGO_MANIFEST_DIR")`) is not `winhttp` in any case
        - _Requirements: 6.1, 6.3, 6.5, 10.1_

    - [ ] 4.5 Create the `iss-tools` binary skeleton
        - Binary `iss-tools` using `clap` derive with subcommands `doctor` and `scan-artifacts <dir>` (stubs returning exit code 2 "not implemented"); depends on `iss-logic`
        - One passing test that parses the CLI (`Cli::command().debug_assert()`)
        - _Requirements: 6.1, 6.3_

    - [ ] 4.6 Build and test the workspace with both profiles
        - Run `./dev build`, `./dev build -Dist`, `./dev test`; every crate compiles and each crate runs at least one passing test
        - Commit `Cargo.lock`
        - _Requirements: 5.5, 6.3, 10.2_

- [ ]   5. Implement the winhttp.dll artifact guard
    - [ ] 5.1 Write the property test for the winhttp artifact scanner (test-first)
        - In `crates/iss-logic/src/artifact_scan.rs` add the signature `pub fn find_forbidden(names: &[&str]) -> Vec<String>` (body `unimplemented!()`); in `crates/iss-logic/tests/artifact_scan_props.rs` write the proptest with ≥100 cases over random file-name sets with and without `winhttp.dll` in random case
        - Tag: `// Feature: project-foundation, Property 5: The winhttp artifact scanner fails exactly when a winhttp.dll is present`
        - **Property 5: The winhttp artifact scanner fails exactly when a winhttp.dll is present**
        - **Validates: Requirements 10.2, 10.3**

    - [ ] 5.2 Implement the scanner and wire it into `iss-tools` and `dev check`
        - Implement `find_forbidden` (case-insensitive file-name match on `winhttp.dll`); make 5.1 pass
        - Implement `iss-tools scan-artifacts <dir>`: walk the directory recursively, collect file names, exit 1 with `forbidden artifact: <full path>` for each hit, exit 0 otherwise
        - In `tools/dev.ps1`, make the scan step of `check` and `ci` run `cargo run -q -p iss-tools -- scan-artifacts target`
        - Add an `iss-tools` integration test using a `tempfile` tree that contains `sub/WinHttp.DLL` and asserts exit 1 and the path in the message
        - _Requirements: 10.1, 10.2, 10.3_

- [ ]   6. Checkpoint - workspace and guard
    - Ensure all tests pass, ask the user if questions arise.
    - Run `./dev check`; it passes. Confirm no file named `winhttp.dll` exists under `target/`
    - Commit with `git.exe` (`feat: cargo workspace and winhttp guard`)

- [ ]   7. Implement the doctor's pure logic cores in `iss-logic` (test-first)
    - [ ] 7.1 Write the property test for version comparison and the doctor fail rule
        - Stub in `src/version.rs`: `Version` (parses dotted numeric like `1.100.1`, `2.53.0.windows.2`, and ISO dates like `2026-05-27`), `Ord`, and `fn classify(tool: &str, found: Option<&Version>, min: &Version) -> Status` with `Status::{Ok, Warn, Fail}`
        - `tests/version_props.rs`: total-order laws over generated triples; for generated (found, min) pairs `classify` is `Fail` iff found < min or missing, except tool `nmspy` mismatch → `Warn`
        - **Property 7: Version comparison is a total order driving the doctor's fail rule**
        - **Validates: Requirements 1.7, 21.8**

    - [ ] 7.2 Implement version parsing, comparison, and classification
        - Make 7.1 pass; add unit tests for the concrete strings above and for unparsable input (returns an error, never panics)
        - _Requirements: 1.7, 20.2, 21.8_

    - [ ] 7.3 Write the property test for the VDF KeyValues parser
        - Stub in `src/vdf.rs`: `pub fn parse(input: &[u8]) -> Result<Node, VdfError>` and `pub fn library_paths(node: &Node) -> Vec<String>`
        - `tests/vdf_props.rs`: arbitrary bytes never panic; generated well-formed `libraryfolders.vdf` documents (including paths with spaces, apostrophes, and escaped backslashes) return every `"path"`
        - **Property 1: VDF parser is robust against arbitrary input**
        - **Validates: Requirements 20.3**

    - [ ] 7.4 Implement the tolerant KeyValues parser
        - Quoted `"key" "value"` pairs, nested braces, `\\` escapes, `//` comments; make 7.3 pass; add a unit test with a fixture shaped like the real file (libraries `D:\Steam` and `C:\SteamLibrary`)
        - _Requirements: 20.3_

    - [ ] 7.5 Write the property test for the game-build marker extractor
        - Stub in `src/build_marker.rs`: `pub fn build_from_bytes(buf: &[u8]) -> Option<String>` (marker `svn.hellogames.dev`, digit run immediately before it, look-back ≤ 32 bytes, matching NMS.rs's `exe_build_id_from_bytes`)
        - `tests/build_marker_props.rs`: digit run + separator bytes + marker inside random padding returns exactly that run; buffers without the marker return `None`
        - **Property 2: Game-build marker extractor finds exactly the embedded build**
        - **Validates: Requirements 20.4, 20.5**

    - [ ] 7.6 Implement the marker extractor and the build decision rule
        - Make 7.5 pass; add `pub fn decide_build(marker: Option<&str>, resource: Option<&str>) -> BuildResult` returning the value and source (`marker+resource`, `marker`, `resource`) or `Unknown` when both are absent or they disagree; unit-test all four cases
        - _Requirements: 20.4, 20.5_

    - [ ] 7.7 Write the property test for the PE export-name reader
        - Add `object` (workspace dependency, plus its write feature as a dev-dependency if needed) to `crates/iss-logic/Cargo.toml`
        - Stub in `src/pe.rs`: `pub fn export_names(buf: &[u8]) -> Vec<String>`
        - `tests/pe_props.rs`: random and truncated bytes return an empty list without panicking; synthetic 64-bit PE files built in the test (with `object::write` or a minimal hand-assembled PE builder) with a generated export set return exactly that set
        - **Property 3: PE export-name reader is robust and exact**
        - **Validates: Requirements 20.6, 20.8**

    - [ ] 7.8 Implement the PE reader, version-resource reader, and loader identification
        - Make 7.7 pass; add `pub fn version_resource(buf: &[u8]) -> Option<VersionInfo>` (`FileVersion`, `ProductVersion` from `VS_VERSIONINFO`), `pub fn is_nmsrs_loader(buf: &[u8]) -> bool` (marker bytes `NMS.rs proxy marker` or `NMS.rs asi marker`), and `pub fn is_ultimate_asi_loader(buf: &[u8]) -> bool` (export `IsUltimateASILoader`)
        - Unit tests with synthetic buffers for each function, including a missing version resource
        - _Requirements: 20.4, 20.6, 20.8_

- [ ]   8. Implement the `iss-tools doctor` command
    - [ ] 8.1 Implement the doctor
        - CLI per design: `doctor [--game-dir <path>] [--json <path>] [--local <path>] [--format text|json|both]`
        - Tool checks driven by `tools/tools.toml`, run behind a `ToolProbe` trait so tests inject results; real probe shells out with argument arrays (see task 2.3 detection commands; Ghidra version from `application.properties`, x64dbg from the installer's version marker file; JDK via `java -version`)
        - Game path precedence: `ISS_GAME_DIR`, then `--game-dir`, then Steam discovery (`HKCU\Software\Valve\Steam` `SteamPath` via `reg.exe query` or `winreg` under `cfg(windows)`, `steamapps\libraryfolders.vdf`, `appmanifest_275850.acf` `installdir`); record Steam `buildid` as diagnostic only
        - Open game and save files with `OpenOptions::new().read(true)` only; never create, write, rename, or delete under the game or saves folders
        - Report: Game_Build via `decide_build`; nmspy version from `probes\.venv\Scripts\python.exe` via `importlib.metadata` (missing venv → warning); NMS.rs presence, loader file name, and version from `xinput9_1_0.dll`/`winmm.dll`/`version.dll`/`nms_rs.asi`; `Binaries\winhttp.dll` as a conflict; ASI loader presence
        - Write the text report to stdout, `.iss/doctor.json` and `.iss/local.toml` with the schemas from the design; exit 0 (warnings allowed), 1 on a required failure, 2 on usage error
        - _Requirements: 1.7, 20.1, 20.2, 20.3, 20.4, 20.5, 20.6, 20.7, 20.8, 20.9, 20.10, 20.11, 21.8_

    - [ ] 8.2 Write doctor fixture integration tests
        - `crates/iss-tools/tests/doctor_fixtures.rs` with `tempfile` trees: a fake game folder (named `No Man's Sky`) containing a `Binaries\NMS.exe` with marker `186923`, an NMS.rs loader with the proxy marker, a `winhttp.dll`, and a synthetic ASI loader; a fake saves folder; a fake `libraryfolders.vdf`
        - Assert: build `186923`; NMS.rs reported with loader name; winhttp conflict reported; ASI loader reported; `ISS_GAME_DIR` overrides discovery; injected missing/old tool gives exit 1; nmspy mismatch gives a warning and exit 0; JSON and `local.toml` match the schemas
        - Read-only check: hash and mtime of every fixture file are unchanged and no new file appears in the game or saves fixtures
        - Use no path inside the real NMS save folder
        - _Requirements: 1.7, 19.1, 19.2, 20.1, 20.4, 20.5, 20.6, 20.7, 20.8, 20.9, 20.10, 20.11, 21.8_

    - [ ] 8.3 Write a snapshot test for the human-readable report
        - Render the text report for a fixed `DoctorReport` value and compare with an expected string
        - _Requirements: 20.9_

    - [ ] 8.4 Run the doctor on this machine (read-only)
        - Run `./dev doctor`; expect game folder `D:\Steam\steamapps\common\No Man's Sky`, build `186923` (source `marker+resource`), and `.iss/doctor.json` plus `.iss/local.toml` written
        - Expected at this point: failures only for jdk, ghidra, x64dbg (installed in task 21) and an nmspy warning (installed in task 17); anything else must be fixed
        - _Requirements: 20.1, 20.3, 20.4, 20.9, 20.10_

- [ ]   9. Checkpoint - doctor
    - Ensure all tests pass, ask the user if questions arise.
    - Run `./dev check`; it passes. Confirm `git.exe status` does not show `.iss/`
    - Commit with `git.exe` (`feat: environment doctor`)

- [ ]   10. Implement the save backup and restore scripts
    - [ ] 10.1 Write the property test for backup-name generation (test-first)
        - Stub in `crates/iss-logic/src/backup_name.rs`: `pub fn next_backup_name(base: &str, existing: &HashSet<String>) -> String` (base `NMS-yyyyMMdd-HHmmss`, then `-2`, `-3`, …)
        - `tests/backup_name_props.rs`: for generated existing-name sets and timestamps, the result is never in the set and starts with the base
        - **Property 6: Backup-name generation never collides with an existing backup**
        - **Validates: Requirements 15.5**

    - [ ] 10.2 Implement backup-name generation in `iss-logic`
        - Make 10.1 pass; this is the reference algorithm that `backup-saves.ps1` mirrors
        - _Requirements: 15.3, 15.5_

    - [ ] 10.3 Write `tools/backup-saves.ps1`
        - Parameters `-SavesRoot` (default `$env:APPDATA\HelloGames\NMS`) and `-BackupRoot` (default `$env:USERPROFILE\NMS-Save-Backups`)
        - Refuse a `-BackupRoot` inside the repo, the game folder (from `.iss/local.toml` when present), or the saves root
        - Destination `NMS-<yyyyMMdd-HHmmss>` with `-2`, `-3`, … suffixes using the same algorithm as 10.2; never overwrite
        - Copy the tree, compare SHA-256 (`Get-FileHash`) of every source and copy, write `backup-manifest.json` (design schema), print match result
        - Exit non-zero with a named reason if the saves folder is missing or any hash mismatches; quote every path
        - _Requirements: 15.1, 15.2, 15.3, 15.4, 15.5, 15.6, 15.7_

    - [ ] 10.4 Write `tools/restore-saves.ps1`
        - Parameters `-BackupDir` (required), `-SavesRoot`, `-Confirm`, `-ConfirmPhrase`
        - Proceed only with `-ConfirmPhrase RESTORE`, or `-Confirm` plus the typed phrase `RESTORE`; anything else makes no change and exits
        - Before writing, call `backup-saves.ps1` for the current saves folder and stop if it fails
        - Verify the backup's `backup-manifest.json` hashes before copying; quote every path; exit non-zero with a clear message on any failed step
        - _Requirements: 16.1, 16.2, 16.3, 16.4_

    - [ ] 10.5 Write Pester tests for the backup script
        - `tools/tests/backup-saves.Tests.ps1`, table-driven, `TestDrive:` only: fake `st_*` folders with `save.hg`/`mf_save.hg`/`accountdata.hg`; assert copy, matching manifest hashes, timestamped name, existing backup preserved on a same-second run, non-zero exit on a missing saves folder and on a simulated hash mismatch, refusal of a backup root inside the saves root
        - Guard: fail the suite if any resolved path is under the real `%APPDATA%\HelloGames\NMS`
        - _Requirements: 15.4, 15.5, 15.6, 19.1, 19.2, 19.3_

    - [ ] 10.6 Write Pester tests for the restore script
        - `tools/tests/restore-saves.Tests.ps1`, `TestDrive:` only: no confirmation → saves unchanged; wrong phrase → unchanged; `-ConfirmPhrase RESTORE` → a pre-restore backup exists before files change and the restored files match; corrupted backup or failing pre-backup → non-zero exit and no change
        - _Requirements: 16.1, 16.2, 16.3, 16.4, 19.1, 19.2, 19.3_

- [ ]   11. Checkpoint - save scripts
    - Ensure all tests pass, ask the user if questions arise.
    - Run `./dev check` and `./dev test-scripts`; both pass. Commit with `git.exe` (`feat: save backup and restore scripts`)

- [ ]   12. Implement the guardrail hook script and create the hooks
    - [ ] 12.1 Write the property test for the path-guard classifier (test-first)
        - Write shared vectors `tools/guard/test-vectors.json` (path, protected roots, expected `ask`/`allow`) covering case, `/` and `\`, surrounding quotes, trailing separators, `..` segments, and look-alike prefixes (`...\HelloGamesX`)
        - Stub in `crates/iss-logic/src/path_guard.rs`: `pub fn classify(path: &str, roots: &[&str], name_patterns: &[&str]) -> Decision` with `Decision::{Ask, Allow}`
        - `tests/path_guard_props.rs`: proptest over generated paths under and outside generated roots with the variants above; also assert every entry in `test-vectors.json`
        - **Property 4: Path-guard classifier flags every protected path and only those**
        - **Validates: Requirements 18.2**

    - [ ] 12.2 Implement the classifier in `iss-logic`
        - Normalize (strip quotes, unify separators, lowercase, collapse `.`/`..`, trim trailing separators), then prefix-match on path-segment boundaries; name patterns `HelloGames`, `No Man's Sky`, `NMS-Save-Backups`; make 12.1 pass
        - _Requirements: 18.2_

    - [ ] 12.3 Write `tools/guard/path-guard.ps1`
        - Read the hook JSON from stdin (`[Console]::In.ReadToEnd()`); extract candidate paths (tokenize the `command` for `execute_bash`; the `path`/`targetFile`/`sourcePath`/`destinationPath` fields for file tools)
        - Protected roots: game and saves paths from `.iss/local.toml` if present, `$env:APPDATA\HelloGames\NMS`, `$env:USERPROFILE\NMS-Save-Backups`, plus the name patterns; apply the same normalization rules as 12.2
        - On a hit print `{"hookSpecificOutput":{"permissionDecision":"ask","permissionDecisionReason":"<path> is under protected root <root>"}}` and exit 0; on any error print an `ask` decision (fail-safe); otherwise exit 0 with no output
        - _Requirements: 18.1, 18.2_

    - [ ] 12.4 Write Pester tests for the path guard
        - `tools/tests/path-guard.Tests.ps1`: every entry in `tools/guard/test-vectors.json` gives the same decision as the Rust classifier; sample stdin JSON for `execute_bash`, `fs_write`, `str_replace`, `fs_append`, `delete_file`; malformed JSON and a missing `local.toml` still give `ask` for protected paths; unrelated repo paths give no output
        - _Requirements: 18.2, 19.1, 19.2_

    - [ ] 12.5 Create the two Kiro hooks with the IDE hook tool
        - Use the `createHook` tool. Do not write `.kiro/hooks/*.json` by hand
        - `save-game-guard`: trigger `PreToolUse`, actionType `command`, matcher covering `execute_bash`, `fs_write`, `str_replace`, `fs_append`, and any other file-modifying tool id in the running build (for example `delete_file`, `smart_relocate`); command runs `tools/guard/path-guard.ps1` with pwsh 7 using the bridge flags (`-NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File`) and a Windows path from `wslpath -w`
        - `fast-checks-after-task`: trigger `PostTaskExec`, actionType `command`, command `./dev check`, so failures are reported to the agent
        - Verify: pipe a sample `fs_write` JSON targeting `%APPDATA%\HelloGames\NMS\st_1\save.hg` into the exact hook command and confirm the `ask` output; confirm an unrelated path returns nothing
        - _Requirements: 18.2, 18.3, 18.4, 18.5_

- [ ]   13. Checkpoint - guardrails
    - Ensure all tests pass, ask the user if questions arise.
    - Run `./dev check` and `./dev test-scripts`; both pass. Commit with `git.exe` (`feat: guardrail hooks`), including the hook files that `createHook` produced

- [ ]   14. Write the steering documents in `.kiro/steering/`
    - [ ] 14.1 Write `product.md`, `structure.md`, and `safety.md` (all `inclusion: always`)
        - `product.md`: what ISS is, pre-alpha, NMS.rs is required and ISS never shares or overlaps its hooks
        - `structure.md`: repository layout from the design and where each kind of file belongs
        - `safety.md`: save-safety guardrails; all testing uses a backed-up test save (reference `#[[file:docs/testing/test-save.md]]`); confirmation is required before any command writes to the saves folder or the game installation; never produce `winhttp.dll`
        - _Requirements: 11.1, 11.7, 11.8, 18.1_

    - [ ] 14.2 Write `tech.md` and `testing.md` (both `inclusion: always`)
        - `tech.md`: pinned versions via `#[[file:tools/tools.toml]]` and `#[[file:docs/tools.md]]`; the one bridge (`./dev <task>` → `tools/dev.ps1`) and why; exact commands `./dev check`, `./dev build`, `./dev test`, `./dev fmt`, `./dev deny`, `./dev ci`; `./dev check` is the single fast-check definition used by the hook and CI; Git for Windows (`git.exe`) is the only Git from both Windows and WSL
        - `testing.md`: proptest for pure logic, Pester 5 for scripts against temp folders only, `./dev test-scripts`, property-test tagging convention
        - _Requirements: 3.1, 3.4, 11.1, 11.2, 11.6, 11.7, 18.5_

    - [ ] 14.3 Write the fileMatch steering documents
        - `hooking-rules.md`: `inclusion: fileMatch`, `fileMatchPattern: ["crates/iss-game/**", "crates/iss-dll/**"]`; state every rule listed in Requirement 11.3
        - `probe-conventions.md`: `fileMatchPattern: ["probes/**"]`; probes read-only by default, output to the git-ignored `probes/output/`, NMS.py pinned to the installed Game_Build
        - `re-notes-conventions.md`: `fileMatchPattern: ["docs/re-notes/**"]`; references `#[[file:docs/re-notes/conventions.md]]` instead of duplicating it
        - _Requirements: 11.3, 11.4, 11.5, 11.7_

    - [ ] 14.4 Write `game-update-procedure.md` (`inclusion: manual`)
        - Steps after a game update: run `./dev doctor`, re-pin nmspy with `./dev probe-env`, re-check NMS.rs compatibility, re-verify RE notes for the new build
        - _Requirements: 11.6_

- [ ]   15. Write the project documents
    - [ ] 15.1 Write the licensing and status documents
        - `LICENSE`: full GPL-3.0 text fetched from `https://www.gnu.org/licenses/gpl-3.0.txt`, unmodified
        - `THIRD-PARTY-NOTICES`: NMS.rs (GPL-3.0-or-later), NMS.py and pyMHF (MIT), Kismet23/nms-inventar-mods (MIT); states ISS requires NMS.rs as a separate mod
        - `README.md`: pre-alpha and not for players, requires NMS.rs separately, license GPL-3.0-or-later, build instructions (`./dev check`, `./dev build`)
        - `CONTRIBUTING.md` (developer setup: `tools/install-devtools.ps1`, the bridge, doctor, test-save rule) and `CHANGELOG.md` (Keep a Changelog format, `Unreleased` section)
        - _Requirements: 9.1, 9.2, 9.3, 9.4, 9.5_

    - [ ] 15.2 Write the roadmap and decision records
        - `docs/roadmap.md`: project-foundation → diagnosis-probes → loader-and-skeleton → search-and-grid → sort-and-organize → packaging-and-release; later specs are planned, subject to change, and not built in this spec
        - `docs/design/ADR-0001-*.md` … one per decision: GPL-3.0-or-later license, loader file name, NMS.rs required and hooks never shared, take-only grid, reach rule, organize ordering and player rules, platform scope, Vortex support, diagnosis approach; each with Decision, Context, Consequence sections
        - _Requirements: 12.1, 12.2, 12.3, 12.4_

    - [ ] 15.3 Write the RE notes conventions
        - `docs/re-notes/conventions.md`: each fact tagged Confirmed, Inferred, or Unknown with Game_Build and source; commits allowed for offsets, byte signatures, struct layouts, short notes; prohibited: game binaries, unpacked game data, saves, Ghidra projects, large decompiled listings; include a fact-entry template
        - _Requirements: 13.1, 13.2_

    - [ ] 15.4 Write the in-game checklist template and the test-save procedure
        - `docs/testing/checklist-template.md`: states each run uses a backed-up test save; ends with save the game, reload the save, dump the relevant state, compare with the expected result
        - `docs/testing/test-save.md`: establish and use a backed-up test save (`./dev backup-saves`); Steam Cloud for app 275850 (turn it off or choose local at the conflict dialog before restoring, re-enable after confirming the save loads), labelled as community guidance; protected files: every `save*.hg` and matching `mf_save*.hg`, `accountdata.hg`, `mf_accountdata.hg` in every `st_*` folder; how to map slot files to the test-save slot (pairing and auto/manual numbering)
        - _Requirements: 14.1, 14.2, 14.3, 17.1, 17.2, 17.3, 17.4_

- [ ]   16. Checkpoint - documents
    - Ensure all tests pass, ask the user if questions arise.
    - Check every steering file has valid front matter and every `#[[file:...]]` target exists; run `./dev check`; commit with `git.exe` (`docs: steering and project documents`)

- [ ]   17. Set up the Python probe environment
    - [ ] 17.1 Write `tools/setup-probe-env.ps1`
        - Parameter `-Build <id>`; default build from `.iss/local.toml` (doctor), else Unknown
        - Create `probes\.venv` with `py -3.13 -m venv`; reject an interpreter path under `\WindowsApps\` or a uv-managed path
        - Pin choice: `nmspy==<build>.0` if that version exists on PyPI (query `https://pypi.org/pypi/nmspy/json`), else `nmspy_default` from `tools/tools.toml`; when the build is known but has no matching release, print a warning naming the build and the installed nmspy version and stating probes may not work until a matching release exists
        - Write `probes/requirements.txt` with the chosen pin and `pymhf==0.2.5`; install with the venv's `python -m pip install -r`
        - Write `%APPDATA%\pymhf\nmspy\pymhf.local.toml` with `[pymhf.local_config]` `mod_dir` = the repo `probes` folder (TOML-escaped Windows path); refuse any `mod_dir` inside the game folder
        - Verify with `python -c "import nmspy, pymhf"` only; on failure exit non-zero naming the failed import; never call `run_module` or start the game
        - _Requirements: 21.1, 21.2, 21.3, 21.4, 21.5, 21.6, 21.7_

    - [ ] 17.2 Write Pester tests for probe-env pin selection
        - Mock the PyPI lookup and interpreter path: matching build → that pin; Unknown build → default pin; known build without release → default pin plus warning text; WindowsApps path → rejected
        - _Requirements: 21.1, 21.2, 21.3, 21.7_

    - [ ] 17.3 Run the probe environment setup
        - Run `./dev probe-env`; expect `nmspy==186923.0` and `pymhf==0.2.5` installed and the import check passing without launching the game
        - Run `./dev doctor`; the nmspy check now reports a match with build 186923
        - _Requirements: 21.2, 21.4, 21.5, 20.4_

- [ ]   18. Set up the read-only reference clones
    - [ ] 18.1 Write `reference/manifest.toml` and `tools/sync-reference.ps1`
        - Manifest entries for NMS.rs, NMS.py, and nms-inventar-mods as in the design; re-pin each `pinned_commit` at implementation time with `git.exe ls-remote <url> HEAD` and record the date
        - Script: for each entry, `git.exe clone` if missing, else `git.exe fetch`; then `git.exe -C <path> checkout --detach <pinned_commit>`; write the commit back to the manifest; exit non-zero on any failure
        - Verification step: run `rg --fixed-strings <search_probe>` from the repo root (honoring `.ignore`) and fail if any clone returns no match
        - _Requirements: 22.1, 22.2, 22.5, 22.6_

    - [ ] 18.2 Run and verify the reference sync
        - Run `./dev sync-reference` twice; the second run succeeds with no error
        - `git.exe ls-files reference/` lists only `reference/manifest.toml` and `reference/README.md`
        - Use the workspace `grep_search` tool to find each manifest `search_probe` inside each clone; if it cannot see `reference/`, stop and report so the design's multi-root fallback can be chosen
        - _Requirements: 22.3, 22.4, 22.5, 22.6_

    - [ ] 18.3 Write Pester tests for the sync script
        - Use local bare repositories in `TestDrive:` as remotes: first run clones at the pinned commit, second run is idempotent, a bad commit exits non-zero
        - _Requirements: 22.2, 22.6_

- [ ]   19. Seed the RE notes baseline from the reference sources
    - Write `docs/re-notes/inferred-baseline.md` using the conventions template: storage-container inventory facts, inventory layout offsets, the functions NMS.rs already hooks, the picker scroll offset, the containers-in-reach method, the item-taking method, the NMS.exe imports, the Vortex deployment behaviour, and the no-overlay fact
    - Tag every fact Inferred, with Game_Build and a source (clone path and pinned commit, or the doc it came from); where a value cannot be sourced, keep the entry and record the value as Unknown instead of guessing
    - Commit no game binaries, dumps, or large decompiled listings
    - _Requirements: 13.3, 13.4, 13.2_

- [ ]   20. Checkpoint - probes and references
    - Ensure all tests pass, ask the user if questions arise.
    - Run `./dev check` and `./dev test-scripts`; confirm `git.exe status` shows no file under `probes/.venv`, `probes/output`, or the clones; commit with `git.exe` (`feat: probe environment and reference clones`)

- [ ]   21. Install the reverse-engineering tools
    - [ ] 21.1 Extend `tools/install-devtools.ps1` with Temurin JDK 25, Ghidra, and x64dbg
        - Re-check at implementation time: latest Ghidra release asset name and published SHA-256 on `github.com/NationalSecurityAgency/ghidra/releases`, x64dbg snapshot asset and SHA-256 on `github.com/x64dbg/x64dbg/releases`, the JDK version that Ghidra release requires; update `tools/tools.toml` if they changed
        - JDK via `winget install EclipseAdoptium.Temurin.25.JDK` (print a USER STEP if UAC is requested)
        - Download Ghidra and x64dbg only from those official release URLs to `%TEMP%`, verify SHA-256 before extracting, delete the download and exit non-zero on mismatch; extract to `%LOCALAPPDATA%\ISS-DevTools\ghidra\` and `%LOCALAPPDATA%\ISS-DevTools\x64dbg\`; write a version marker file for x64dbg
        - Never install Cheat Engine; record installed versions and regenerate `docs/tools.md`
        - _Requirements: 23.1, 23.2, 23.3, 23.4, 23.6, 23.7, 1.5, 2.3_

    - [ ] 21.2 Write Pester tests for checksum handling
        - In `tools/tests/install-devtools.Tests.ps1`: a temp file with a wrong expected hash is deleted and the function exits non-zero; a matching hash keeps the file
        - _Requirements: 23.4, 23.7_

    - [ ] 21.3 Run the RE tool install and the headless Ghidra smoke test
        - USER STEP: approve UAC for the JDK install if prompted
        - Run `analyzeHeadless.bat` with a project folder under `%TEMP%` (never inside the repo) against `target\debug\iss-tools.exe`; report success or failure; delete the temp project afterwards
        - Never analyze `NMS.exe` or any game file
        - Run `./dev doctor`; jdk, ghidra, and x64dbg now pass
        - _Requirements: 23.1, 23.2, 23.5, 1.5_

- [ ]   22. Checkpoint - RE tools
    - Ensure all tests pass, ask the user if questions arise.
    - Run `./dev check` and `./dev test-scripts`; commit with `git.exe` (`feat: reverse-engineering tool installer`)

- [ ]   23. Create the GitHub repository and CI
    - [ ] 23.1 Write `.github/workflows/ci.yml`
        - `runs-on: windows-latest`, triggers `push` and `pull_request`, `permissions: contents: read`, concurrency group per ref
        - Re-verify each action SHA at implementation time (for example `gh.exe api repos/actions/checkout/git/ref/tags/<tag>`, dereferencing annotated tags) and pin to the full SHA with a version comment: `actions/checkout`, `Swatinem/rust-cache`, `taiki-e/install-action` (tool `cargo-deny`); do not use `EmbarkStudios/cargo-deny-action` (container action)
        - Steps: checkout; `rustup toolchain install` (honors `rust-toolchain.toml`); rust-cache; install cargo-deny; `Install-Module Pester -MinimumVersion 5.5 -Scope CurrentUser -Force -SkipPublisherCheck`; `pwsh -File tools/dev.ps1 ci`
        - The scan step's failure message names the offending artifact
        - _Requirements: 10.3, 18.5, 25.1, 25.2, 25.3, 25.5_

    - [ ] 23.2 Pre-flight GitHub authentication and git identity
        - Run `gh.exe auth status`. If it fails: USER STEP: run `gh.exe auth login --hostname github.com --git-protocol https --web` and complete the browser sign-in, then confirm; pause until the user confirms
        - Check `git.exe config --get user.name` and `user.email`; if either is missing, ask the user and stop; never set them
        - Get the login with `gh.exe api user -q .login`; set `repository = "https://github.com/<login>/nms-iss"` in the root `Cargo.toml` and the clone URL in `README.md`/`CONTRIBUTING.md`
        - _Requirements: 24.4, 24.5_

    - [ ] 23.3 Run the full CI locally and commit
        - Run `./dev ci`; it must pass (fmt, clippy `-D warnings`, tests, release and dist builds, winhttp scan, `cargo deny check`, Pester). Fix anything that fails before continuing
        - Confirm `git.exe ls-files` contains no `*.hg`, `*.dmp`, `NMS.exe`, game data, `.iss/`, or clone files; commit with `git.exe` (`ci: add workflow`)
        - _Requirements: 8.5, 25.2, 25.4_

    - [ ] 23.4 Create the public repository and push
        - Run `gh.exe repo create nms-iss --public --description "ISS - Inventory Search and Sort, a client-side QoL mod for No Man's Sky (pre-alpha)" --source . --remote origin --push`
        - Run `gh.exe repo edit <login>/nms-iss --add-topic no-mans-sky --add-topic nms --add-topic mod --add-topic rust --add-topic quality-of-life`
        - _Requirements: 24.1, 24.2, 24.3_

    - [ ] 23.5 Confirm the first CI run is green
        - Run `gh.exe run watch` on the push run (or `gh.exe run list --limit 1`); expect a passing result
        - If it fails, fix the cause locally, re-run `./dev ci`, and push a new commit (no force push)
        - _Requirements: 25.4, 25.5_

- [ ]   24. Final verification
    - Run `./dev doctor`: overall `ok`, or `warn` only for warnings the design allows (nmspy/build mismatch, Steam diagnostics); exit code 0; confirm `Binaries\winhttp.dll` conflict status is reported and no file in the game or saves folder changed
    - Run `gh.exe run list --branch main --limit 1` and confirm the latest CI run passed
    - Run `git.exe ls-files` and confirm: no `*.hg`, `*.dmp`, `*.pak`, `*.MBIN`, `NMS.exe`, Ghidra project files, `.iss/` files, `probes/.venv` or `probes/output` files, and no `reference/` file other than `manifest.toml` and `README.md`; `git.exe status --porcelain` is clean
    - Use the workspace `grep_search` tool to find each clone's `search_probe` string under `reference/`
    - Re-run `tools/install-devtools.ps1` in detect-only mode so `tools/tools.toml` `recorded` values match installed versions, regenerate `docs/tools.md`, then commit and push if anything changed and confirm CI stays green
    - _Requirements: 1.5, 2.3, 8.5, 20.1, 20.9, 22.3, 22.4, 22.5, 25.4_

## Notes

- Tasks marked with `*` are optional. Only extra report-format and helper-script tests are optional. All property tests and every safety test (winhttp scanner, backup naming, path guard, backup and restore Pester suites, doctor read-only fixtures, checksum handling, bridge quoting) are required.
- Property tests use `proptest` with at least 100 cases and carry the tag `// Feature: project-foundation, Property N: <title>`. Test-first tasks add a stub with `unimplemented!()` and the failing test; the next sub-task makes it pass.
- `crates/iss-logic/src/lib.rs` declares every module in task 4.2 so that later parallel tasks never edit the same file.
- The path-guard rules exist in Rust (`iss-logic`, property-tested) and in `tools/guard/path-guard.ps1` (used by the hook). `tools/guard/test-vectors.json` is read by both test suites to keep them in agreement.
- The seeded RE notes (task 19) come after the reference clones because their sources are the cloned projects.
- After task 12.5, the `fast-checks-after-task` hook runs `./dev check` after each task, and the `save-game-guard` hook asks before any tool call that touches protected paths.
- The doctor is not run in CI; the CI runner has no game install. Pester tests must not depend on real tools, the game, or real saves.

## Task Dependency Graph

```json
{
    "waves": [
        { "id": 0, "tasks": ["1.1", "1.2"] },
        { "id": 1, "tasks": ["1.3"] },
        { "id": 2, "tasks": ["2.1", "2.2"] },
        { "id": 3, "tasks": ["2.3"] },
        { "id": 4, "tasks": ["2.4"] },
        { "id": 5, "tasks": ["2.5", "2.6"] },
        { "id": 6, "tasks": ["3"] },
        { "id": 7, "tasks": ["4.1"] },
        { "id": 8, "tasks": ["4.2", "4.3", "4.4", "4.5"] },
        { "id": 9, "tasks": ["4.6"] },
        { "id": 10, "tasks": ["5.1"] },
        { "id": 11, "tasks": ["5.2"] },
        { "id": 12, "tasks": ["6"] },
        { "id": 13, "tasks": ["7.1", "7.3", "7.5", "7.7"] },
        { "id": 14, "tasks": ["7.2", "7.4", "7.6", "7.8"] },
        { "id": 15, "tasks": ["8.1"] },
        { "id": 16, "tasks": ["8.2", "8.3"] },
        { "id": 17, "tasks": ["8.4"] },
        { "id": 18, "tasks": ["9"] },
        { "id": 19, "tasks": ["10.1"] },
        { "id": 20, "tasks": ["10.2", "10.3"] },
        { "id": 21, "tasks": ["10.4", "10.5"] },
        { "id": 22, "tasks": ["10.6"] },
        { "id": 23, "tasks": ["11"] },
        { "id": 24, "tasks": ["12.1"] },
        { "id": 25, "tasks": ["12.2", "12.3"] },
        { "id": 26, "tasks": ["12.4"] },
        { "id": 27, "tasks": ["12.5"] },
        { "id": 28, "tasks": ["13"] },
        {
            "id": 29,
            "tasks": ["14.1", "14.2", "14.4", "15.1", "15.2", "15.3", "15.4"]
        },
        { "id": 30, "tasks": ["14.3"] },
        { "id": 31, "tasks": ["16"] },
        { "id": 32, "tasks": ["17.1", "18.1"] },
        { "id": 33, "tasks": ["17.2", "17.3", "18.2", "18.3"] },
        { "id": 34, "tasks": ["19"] },
        { "id": 35, "tasks": ["20"] },
        { "id": 36, "tasks": ["21.1"] },
        { "id": 37, "tasks": ["21.2", "21.3"] },
        { "id": 38, "tasks": ["22"] },
        { "id": 39, "tasks": ["23.1", "23.2"] },
        { "id": 40, "tasks": ["23.3"] },
        { "id": 41, "tasks": ["23.4"] },
        { "id": 42, "tasks": ["23.5"] },
        { "id": 43, "tasks": ["24"] }
    ]
}
```
