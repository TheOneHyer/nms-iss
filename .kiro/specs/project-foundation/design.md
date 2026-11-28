# Design Document

## Overview

This design turns the **project-foundation** requirements into a concrete, buildable development environment for ISS (Inventory Search and Sort). Nothing here loads, hooks, patches, or launches No Man's Sky. The deliverables are: an idempotent tool installer and a recorded tools inventory, a documented WSL→Windows command bridge, Kiro workspace configuration, a four-crate Cargo workspace that compiles and tests, repository scaffolding and documents, save backup/restore scripts plus an environment doctor, agent guardrail hooks, a Python probe environment verified by import only, read-only reference clones that stay searchable but uncommitted, reverse-engineering tools from official sources, and a public GitHub repository whose CI is green on the first push.

The design makes the mechanism decisions that `requirements.md` deliberately left open, and it records the facts those decisions rest on. Facts were checked on the developer's own machine and against upstream sources during design; each load-bearing fact is cited inline.

### Environment facts verified during design

All checked on 2026-11-28 in this workspace unless noted.

| Fact | Value found | How checked |
|------|-------------|-------------|
| WSL distro | Ubuntu on WSL2, kernel 6.6.87.2 | `uname -a` |
| Windows PowerShell | 5.1.26100 (ships with Windows) | `powershell.exe $PSVersionTable` |
| PowerShell 7 (64-bit) | 7.6.10 at `C:\Program Files\PowerShell\7\pwsh.exe` | `pwsh.exe $PSVersionTable`, `Is64BitProcess=True` |
| Git for Windows | 2.56.1 (winget), `git.exe` on PATH 2.53.0.windows.2 | `git.exe --version`, winget |
| Git `core.autocrlf` | unset (global), `true` (system, set by Git for Windows) | `git.exe config --get` |
| GitHub CLI | 2.106.0 (winget), `gh.exe` 2.97.0 present | `gh.exe --version`, winget |
| Kiro CLI | `kiro.cmd` supports `--install-extension`, `--list-extensions --show-versions` | `kiro.cmd --help` |
| Default `python.exe` | resolves to `...\WindowsApps\python.exe` (Microsoft Store stub) | `command -v python.exe` |
| Steam install | `D:\Steam` (HKCU `Software\Valve\Steam` `SteamPath`) | `reg.exe query` |
| Steam libraries | `D:\Steam`, `C:\SteamLibrary` (from `libraryfolders.vdf`) | read `libraryfolders.vdf` |
| NMS install | `D:\Steam\steamapps\common\No Man's Sky`, `installdir "No Man's Sky"` | read `appmanifest_275850.acf` |
| NMS Steam `buildid` | `26924890` (differs from Hello Games build number) | read `appmanifest_275850.acf` |
| NMS Hello Games build | `186923` (marker + version resource) | read `Binaries\NMS.exe` (read-only) |

These confirm two design-critical points: the repo path `C:\Repos\NMS Mods\ISS - Inventory Search and Sort` contains spaces and the game folder `No Man's Sky` contains an apostrophe (quoting must survive both), and the Steam build id (`26924890`) is not the Hello Games build number (`186923`), so the two are not interchangeable for `nmspy` pinning.

## Architecture

### Component map

```mermaid
flowchart LR
  subgraph WSL["WSL shell (agent + developer)"]
    shim["./dev shim (bash)\nwslpath -w"]
    lgit["Linux git\n(not used for this repo)"]
  end

  subgraph Bridge["Windows_Tool_Bridge"]
    dev["tools/dev.ps1 (pwsh 7)\ntasks: check fmt build test doctor\nbackup-saves restore-saves\nsync-reference probe-env test-scripts deny"]
  end

  subgraph Win["Native Windows tools"]
    cargo["cargo / rustc\n(MSVC toolchain)"]
    gitw["git.exe (Git for Windows)\nthe single Git for this repo"]
    ghw["gh.exe"]
    py["py -3.13 (python.org)"]
    isstools["iss-tools.exe (doctor)"]
  end

  subgraph Repo["Repository (C:\\Repos\\...\\ISS ...)"]
    crates["crates/ probes/ tools/ docs/\n.kiro/steering/ .github/workflows/"]
    iss[".iss/ (git-ignored)\nlocal.toml doctor.json"]
    ref["reference/ (clones, git-ignored,\nripgrep-visible via .ignore)"]
  end

  subgraph External["External, read-only"]
    game["Game folder\nNo Man's Sky\\Binaries (READ-ONLY)"]
    saves["Saves %APPDATA%\\HelloGames\\NMS (READ-ONLY to doctor)"]
    backups["%USERPROFILE%\\NMS-Save-Backups\\\n(outside repo/game/saves)"]
  end

  shim --> dev
  dev --> cargo
  dev --> gitw
  dev --> ghw
  dev --> py
  dev --> isstools
  cargo --> crates
  isstools -. read .-> game
  isstools -. read .-> saves
  isstools --> iss
  dev -- backup/restore --> saves
  dev -- writes --> backups
  dev --> ref
  lgit -. avoided .-> Repo
```

### Key architectural decisions

| # | Decision | Rationale |
|---|----------|-----------|
| A1 | One command entry point: `tools/dev.ps1 <task>` run under **PowerShell 7** (`pwsh`), fronted by a `./dev` bash shim that translates paths with `wslpath -w`. | Single documented bridge (Req 3.1). pwsh 7 is already installed (7.6.10, 64-bit) and behaves consistently with CI's preinstalled pwsh; its argument handling and `$args` array avoid the quirks of Windows PowerShell 5.1. |
| A2 | The bridge invokes Windows tools directly (`cargo`, `git.exe`, `gh.exe`, `py`); Rust builds use the MSVC toolchain. | Req 3.2. `cargo` installed by rustup with `x86_64-pc-windows-msvc` links against MSVC natively. |
| A3 | `git.exe` (Git for Windows) is the only Git for this repo, from both Windows and WSL. Line endings are governed by committed `.gitattributes`; **no** change to the user's git config. | Req 3.4, Req 8.4, Req 24.5. Avoids index/CRLF conflicts between two Git builds. |
| A4 | The environment doctor is a **Rust binary** (`iss-tools doctor`), wrapped by `dev doctor`. | PE parsing, export-table reading, build-marker extraction and VDF parsing need to be reliable and unit-testable with fixtures, and later specs (`sigcheck`) need PE reading in Rust anyway. Tool-version checks shell out to each tool. |
| A5 | Save backup/restore and the `dev` task runner are **PowerShell 7**; script tests use **Pester 5**. | Native Windows file semantics, `Get-FileHash`, robocopy-free copy with hashing; Pester is the standard PowerShell test runner. |
| A6 | Reference clones live in `reference/`, excluded from Git but re-included for ripgrep via a committed `.ignore`. | Req 22.3–22.5. Verified below. |
| A7 | CI runs `pwsh -File tools/dev.ps1 check` — the same single fast-check entry point the guardrail hook uses. | Req 18.5, Req 25.2. One definition of "the checks", invoked by both. |

## Components and Interfaces

All scripts quote every path, set `$ErrorActionPreference = 'Stop'` (PowerShell) or equivalent, and return documented exit codes. "Bridge call" means `powershell.exe`/`pwsh.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <winpath> <task> [args...]`.

### The bridge: `./dev` (bash shim) and `tools/dev.ps1`

**`./dev`** (repo root, executable bash): resolves `tools/dev.ps1` to a Windows path with `wslpath -w`, then execs pwsh 7 passing every remaining argument as a separate array element — never building a command string. Chosen invocation:

```bash
#!/usr/bin/env bash
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
pwsh="/mnt/c/Program Files/PowerShell/7/pwsh.exe"
exec "$pwsh" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass \
  -File "$(wslpath -w "$here/tools/dev.ps1")" "$@"
```

Because arguments pass through `exec` as a C-level `argv` array and pwsh receives them into `$args` without a shell re-parse, a path containing a space or apostrophe (`D:\Steam\steamapps\common\No Man's Sky`) stays one argument. This was verified: passing `"D:\Steam\...\No Man's Sky"`, `a b`, `say "hi"`, empty string, `x;y&z`, and `$env:USERNAME` reproduced each argument byte-for-byte in `$args`, and `$env:USERNAME` was not expanded (Req 3.3).

**`tools/dev.ps1`**: a task dispatcher. Finds Windows tools via `PATH` and rustup's `~/.cargo/bin`; if `cargo` is not on `PATH` it sources `$env:USERPROFILE\.cargo\env` equivalents. Tasks:

| Task | Action | Exit code |
|------|--------|-----------|
| `check` | **Single fast-check entry point.** `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`; then the winhttp artifact scan. | 0 all pass; non-zero on first failure, naming the step |
| `fmt` | `cargo fmt --all` | passthrough |
| `build` | `cargo build --workspace` (and `--profile dist` when `-Dist`) | passthrough |
| `test` | `cargo test --workspace` | passthrough |
| `deny` | `cargo deny check` | passthrough |
| `doctor` | `cargo run -p iss-tools -- doctor` (release in CI) | passthrough from the binary |
| `backup-saves` | run `tools/backup-saves.ps1` | passthrough |
| `restore-saves` | run `tools/restore-saves.ps1` (args forwarded) | passthrough |
| `sync-reference` | run `tools/sync-reference.ps1` | passthrough |
| `probe-env` | run `tools/setup-probe-env.ps1` | passthrough |
| `test-scripts` | run Pester against `tools/tests/` | non-zero if any test fails |
| `ci` | `check` + `deny` + `test-scripts` | non-zero on first failure |

`dev.ps1` never embeds argument values into a string passed to another shell; it calls executables with argument arrays (`& $exe @cargoArgs`).

### `iss-tools` binary — `iss-tools doctor`

CLI: `iss-tools doctor [--game-dir <path>] [--json <path>] [--local <path>] [--format text|json|both]`.

- **Inputs:** `ISS_GAME_DIR` env var (highest precedence for the game path, Req 20.11); else Steam discovery; `tools/tools.toml` for minimum versions; optional `--game-dir` override for tests.
- **Reads only** (Req 20.1): opens game and save files read-only (`OpenOptions::new().read(true)`), never creates, writes, or deletes anything under the game folder or the saves folder. All output goes to `.iss/` in the repo.
- **Checks:** each tool's installed version vs `tools/tools.toml` minimums (Req 20.2, 1.7); Steam game folder via `libraryfolders.vdf` (Req 20.3); installed Game_Build via the NMS.exe marker with a version-resource cross-check, else `Unknown` (Req 20.4, 20.5); whether installed `nmspy` matches the build (Req 20.4, warning only — Req 21.8); NMS.rs presence, loader file name, and version (Req 20.6); `Binaries\winhttp.dll` conflict (Req 20.7); ASI loader presence (Req 20.8).
- **Outputs:** human-readable text to stdout and a machine-readable `.iss/doctor.json` (Req 20.9); discovered values, including the game path, written to `.iss/local.toml` (Req 20.10).
- **Exit codes:** `0` = all required checks pass (warnings allowed); `1` = a required check failed (missing/old tool per Req 1.7, except the `nmspy`/build mismatch which is a warning per Req 21.8); `2` = usage error.

#### Game build detection (Req 20.4–20.5)

Verified against `github.com/skythebro/NMS.rs` (`rust/crates/nms-launcher/src/files.rs`): NMS.rs finds the Hello Games build by scanning `NMS.exe` for the ASCII marker `svn.hellogames.dev`, then reading the run of decimal digits immediately preceding it (looking back up to 32 bytes) — function `exe_build_id_from_bytes`. [Content was rephrased for compliance with licensing restrictions.] On the installed executable this marker appears once, preceded by `186923` (`...%NAME%\x00\x00186923\x00\x00https://svn.hellogames.dev/...`), matching NMS.rs's `MADE_FOR = "186923"`.

Design:
- **Primary:** replicate NMS.rs's marker scan (same algorithm, so results agree with the mod the user runs).
- **Cross-check:** read the PE `VS_VERSIONINFO` `ProductVersion`/`FileVersion` resource, which on this build also reads `186923` (verified).
- **Rule:** if the marker scan and the version resource both yield a build and agree, report it as Confirmed-by-two-sources. If only one yields a value, report that value. If they disagree, or neither yields a value, report **Unknown** (Req 20.5) — never a guess.
- The Steam `appmanifest_275850.acf` `buildid` (`26924890`) is deliberately **not** used as the build number; it is a Steam depot build id on a different scale (verified: `26924890` ≠ `186923`). The doctor records it only as a diagnostic field.

#### NMS.rs / ASI loader detection (Req 20.6, 20.8)

Verified against `nms-launcher/src/proxy.rs`:
- A loader file is NMS.rs's if it contains the marker bytes `NMS.rs proxy marker` (DLL builds) or `NMS.rs asi marker` (the `.asi` build) — identity is by marker, never by file name. Candidate names: `xinput9_1_0.dll`, `winmm.dll`, `version.dll`, or `nms_rs.asi`.
- An Ultimate ASI Loader is a `Binaries\` DLL whose PE export table contains `IsUltimateASILoader` (Req 20.8). The doctor parses the export table (via the `object` crate) rather than scanning raw bytes, matching NMS.rs's `export_names` approach.
- **NMS.rs version:** read from the loader DLL's PE `VS_VERSIONINFO` `FileVersion` resource. NMS.rs sets this at build time from its release version (`nms-proxy/build.rs`, via `winresource`), so it is present in every shipped loader DLL regardless of the name it was installed under. `NMS.rs\stock\stock.json` holds per-mod versions for NMS.rs's own manager, not the loader version, so the version resource is the reliable source. If the resource is absent, report the version as Unknown but still report NMS.rs as present.
- **Conflict:** if `Binaries\winhttp.dll` exists, report it as a conflict (Req 20.7) — an export-less `winhttp.dll` would stop `NMS.exe` from starting.

#### Steam library + game folder (Req 20.3)

Steam install is read from the registry (`HKCU\Software\Valve\Steam` → `SteamPath`, verified `D:\Steam`). `steamapps\libraryfolders.vdf` is Valve KeyValues text; the doctor parses it with a small tolerant KeyValues reader (quoted `"key" "value"` pairs, nested braces) rather than a regex, collecting every `"path"`. For each library it checks `steamapps\appmanifest_275850.acf` and resolves the game folder as `<library>\steamapps\common\<installdir>` (verified `installdir = "No Man's Sky"`). `ISS_GAME_DIR`, if set, overrides all discovery (Req 20.11).

### `tools/backup-saves.ps1` (Req 15)

CLI: `backup-saves.ps1 [-SavesRoot <path>] [-BackupRoot <path>]`.
- Defaults: `-SavesRoot` = `$env:APPDATA\HelloGames\NMS` (Req 15.1); `-BackupRoot` = `$env:USERPROFILE\NMS-Save-Backups` (Req 15.2 — outside repo, game, and saves). Both overridable so tests use temp folders (Req 19.1–19.2).
- Destination: `<BackupRoot>\NMS-<yyyyMMdd-HHmmss>\` (Req 15.3). If that path already exists (same-second run), append `-2`, `-3`, … so an existing backup is never overwritten (Req 15.5).
- Copies the tree, then computes SHA-256 of every source file and its copy with `Get-FileHash` and compares; writes a `backup-manifest.json` (schema below) recording each file, size, and hash, and whether all hashes matched (Req 15.4).
- Exit `0` on verified success; non-zero with a named reason if the saves folder is missing or any hash mismatches (Req 15.6). Every path is quoted (Req 15.7).

### `tools/restore-saves.ps1` (Req 16)

CLI: `restore-saves.ps1 -BackupDir <path> [-SavesRoot <path>] [-Confirm] [-ConfirmPhrase <text>]`.
- Safe by default: refuses to write unless confirmation is given. Confirmation is scriptable but not accidental — the caller must either pass `-Confirm` **and** type the exact phrase `RESTORE` at the prompt, or pass `-ConfirmPhrase RESTORE` non-interactively (used by tests). Any other input makes no change and exits (Req 16.1, 16.3).
- Before writing, it backs up the current saves folder by calling `backup-saves.ps1` (Req 16.2).
- Quotes every path; exits non-zero with a clear message if any step fails (Req 16.4).

### `tools/sync-reference.ps1` (Req 22)

CLI: `sync-reference.ps1 [-Manifest reference/manifest.toml]`.
- Clones `NMS.rs`, `NMS.py`, and `Kismet23_mods` into `reference/` with `git.exe`, checks each out at its pinned commit from the manifest, and records/refreshes the commit in the manifest (Req 22.1, 22.2). Re-running fetches and resets each clone to its pinned commit without error (idempotent, Req 22.6).
- Verification step: greps a known string in each clone through the workspace search path (`rg`) and fails if any is not found (Req 22.5).

### `tools/setup-probe-env.ps1` (Req 21)

CLI: `setup-probe-env.ps1 [-Build <id>]`.
- Creates `probes\.venv` with the python.org 3.13 interpreter via the `py` launcher: `py -3.13 -m venv probes\.venv`. Rejects a Store or uv-managed interpreter by inspecting the resolved path (reject `\WindowsApps\`, reject a `uv`-managed path) (Req 21.1).
- Chooses the `nmspy` pin: the detected Game_Build (from the doctor) if a matching PyPI release exists, else the default pin in `tools/tools.toml`; installs `pymhf` at the version `nmspy` requires (`==0.2.5`) (Req 21.2, 21.3).
- Writes pyMHF's `mod_dir` to `%APPDATA%\pymhf\nmspy\pymhf.local.toml` pointing at the repo `probes` folder — never a folder inside the game install (Req 21.4). Format verified below.
- Verifies by `python -c "import nmspy, pymhf"` (no game launch); exits non-zero naming the failed import if that fails (Req 21.5, 21.6).
- Emits the Req 21.7 warning (and the doctor emits the Req 21.8 warning) when the build is known but no matching `nmspy` exists.

### Guardrail hooks (Req 18) — designed here, created later with the IDE hook tool

Two hooks, defined as `.kiro/hooks/*.json` created via Kiro's `createHook` tool (Req 18.4), not hand-written.

1. **`save-game-guard` (PreToolUse).** Matcher regex `^(execute_bash|fs_write|str_replace|fs_append)$` (broad enough to cover shell and every file-create/edit tool). Command action runs `pwsh -NoProfile -File tools/guard/path-guard.ps1`, which reads the tool-call JSON from stdin, extracts candidate paths (for `execute_bash`, tokenizes the command; for file tools, the `path`), and classifies each against the protected roots: the game path and saves path from `.iss/local.toml`, plus `%APPDATA%\HelloGames\NMS`, plus the name patterns `HelloGames` and `No Man's Sky`, plus `NMS-Save-Backups`. If any candidate is under a protected root, it prints `{"hookSpecificOutput":{"permissionDecision":"ask","permissionDecisionReason":"..."}}` and exits 0 (Req 18.2). **Fail-safe:** any script error on a matched call also emits `ask` (never silent allow). Non-matching calls exit fast with no output.
2. **`fast-checks-after-task` (PostTaskExec).** Command action runs the bridge `dev check` — the single fast-check entry point (Req 18.3, 18.5) — and reports failures back to the agent.

The classifier lives in `tools/guard/path-guard.ps1` and is unit-testable with sample stdin JSON (Pester). Hook schema used (verified against kiro.dev/docs/hooks): top-level `version: "v1"`, `hooks: [{name, trigger, matcher, action:{type:"command", command}}]`; PreToolUse matcher is a regex against the tool id; exit 0 with the decision JSON on stdout yields the "ask" prompt.

The matching steering rule (Req 18.1) lives in `safety.md` (always-included).

### Installer: `tools/install-devtools.ps1` (Req 1, 2, 23)

Idempotent: checks for each tool first and installs only what is missing; prints each `User_Step` (UAC elevation, browser sign-in) with the exact command or clicks (Req 1.6). Uses winget where an official package exists (verified IDs/versions in the data-models section). For Ghidra and x64dbg it downloads the official GitHub release asset, verifies the published SHA-256 before use, and discards the download and exits non-zero on mismatch (Req 23.3, 23.4, 23.7). It records each installed version into `tools/tools.toml` and regenerates the human table in `docs/tools.md` (Req 1.5, 2.3). It does **not** install Cheat Engine (Req 23.6) and makes no change to global git config (Req 24.5).

### CI workflow `.github/workflows/ci.yml` (Req 25)

Runs on `windows-latest` (Req 25.1), `permissions: contents: read`, a concurrency group per ref, triggered on `push` and `pull_request`. Steps: checkout; install the toolchain honoring `rust-toolchain.toml` (`rustup toolchain install`); cache; install `cargo-deny`; run `pwsh -File tools/dev.ps1 ci` (which runs `check` + `deny` + the winhttp scan + Pester). Every third-party action is pinned to a full commit SHA with a version comment (Req 25.3). Because the checks are the same script the developer runs locally, the first push is green (Req 25.4).

Action pinning note (verified 2026-11-28; the tasks phase re-verifies): `actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1`, `Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2.9.3`, `taiki-e/install-action@073e1fd0bc889c9aee68dbaaa927cde1b5653a83 # v2.90.11` (used to install `cargo-deny`). **`EmbarkStudios/cargo-deny-action` is deliberately not used**: it is a Docker container action, and container actions do not run on `windows-latest` GitHub-hosted runners. `cargo-deny` is installed via `taiki-e/install-action` and run through `dev deny`.

## Data Models

### `tools/tools.toml` (machine-readable tools inventory, read by the doctor)

```toml
# Source of truth for minimum/pinned versions. docs/tools.md is generated from this.
schema = 1

[tool.rustup]      purpose = "Rust toolchain installer"          min = "1.28.0"  recorded = "1.29.3"  source = "winget:Rustlang.Rustup"               first_spec = "project-foundation"
[tool.rust]        purpose = "Rust compiler + cargo (MSVC host)" min = "1.100.1" recorded = "1.100.1" source = "rustup:stable-x86_64-pc-windows-msvc"  first_spec = "project-foundation"
[tool.vs_buildtools] purpose = "MSVC C++ toolchain + Windows SDK (linker, cc)" min = "17.0" recorded = "" source = "winget:Microsoft.VisualStudio.2022.BuildTools" first_spec = "project-foundation"
[tool.git]         purpose = "Git for Windows (the single Git)"  min = "2.50"    recorded = "2.56.1"  source = "winget:Git.Git"                       first_spec = "project-foundation"
[tool.gh]          purpose = "GitHub CLI (repo create + auth)"   min = "2.90"    recorded = "2.106.0" source = "winget:GitHub.cli"                     first_spec = "project-foundation"
[tool.python]      purpose = "python.org 3.13 for probe venv"    min = "3.13.0"  recorded = "3.13.17" source = "winget:Python.Python.3.13"            first_spec = "project-foundation"
[tool.pwsh]        purpose = "PowerShell 7 (bridge + scripts)"   min = "7.4"     recorded = "7.6.10"  source = "winget:Microsoft.PowerShell"          first_spec = "project-foundation"
[tool.pester]      purpose = "PowerShell test runner (v5)"       min = "5.5"     recorded = "5.9.1"   source = "psgallery:Pester"                     first_spec = "project-foundation"
[tool.cargo_deny]  purpose = "License + advisory check"          min = "0.18"    recorded = "0.22.2"  source = "cargo-install:cargo-deny"             first_spec = "project-foundation"
[tool.jdk]         purpose = "JDK 25 for Ghidra 12.2"            min = "25"      recorded = "25.0.5"  source = "winget:EclipseAdoptium.Temurin.25.JDK" first_spec = "project-foundation"
[tool.ghidra]      purpose = "Static RE"                          min = "12.2"    recorded = "12.2"    source = "github:NationalSecurityAgency/ghidra" first_spec = "project-foundation"
[tool.x64dbg]      purpose = "Dynamic RE (portable)"             min = "2026-05-27" recorded = "2026-05-27" source = "github:x64dbg/x64dbg"              first_spec = "project-foundation"

[python_probe]
nmspy_default = "187080.0"   # used only when Game_Build is Unknown (Req 21.3)
pymhf = "0.2.5"              # the version nmspy requires (verified on PyPI)
```

(`[tool.x]  a = ..` inline form is illustrative; the implemented file uses standard TOML tables. The point is the fields: `purpose`, `min`, `recorded`, `source`, `first_spec`.)

### `.iss/local.toml` (git-ignored; written by the doctor)

```toml
schema = 1
generated_at = "2026-11-28T12:00:00Z"
game_dir = "D:\\Steam\\steamapps\\common\\No Man's Sky"
game_dir_source = "steam-libraryfolders"   # or "ISS_GAME_DIR" or "manual"
saves_dir = "C:\\Users\\theon\\AppData\\Roaming\\HelloGames\\NMS"
game_build = "186923"                        # or "unknown"
game_build_source = "marker+resource"        # marker | resource | marker+resource | unknown
steam_buildid = "26924890"                   # diagnostic only
```

### `.iss/doctor.json` (git-ignored; written by the doctor)

```json
{
  "schema": 1,
  "generated_at": "2026-11-28T12:00:00Z",
  "overall": "ok",
  "tools": [
    {"name": "rust", "required": true, "found": "1.100.1", "min": "1.100.1", "status": "ok"}
  ],
  "game": {
    "dir": "D:\\Steam\\steamapps\\common\\No Man's Sky",
    "dir_source": "steam-libraryfolders",
    "build": "186923",
    "build_source": "marker+resource",
    "steam_buildid": "26924890"
  },
  "nmsrs": {"installed": true, "loader_file": "xinput9_1_0.dll", "version": "4.0.9"},
  "conflicts": {"winhttp_dll": false, "asi_loader": false},
  "nmspy": {"installed": "186923.0", "matches_build": true, "status": "ok"},
  "warnings": [],
  "failures": []
}
```

`status` ∈ `ok | warn | fail`; `overall` is `fail` if any required check failed, else `warn` if any warning, else `ok`. The `nmspy`/build mismatch produces `warn`, never `fail` (Req 21.8).

### `backup-manifest.json` (one per backup)

```json
{
  "schema": 1,
  "created_at": "2026-11-28T12:00:00Z",
  "source_root": "C:\\Users\\theon\\AppData\\Roaming\\HelloGames\\NMS",
  "backup_dir": "C:\\Users\\theon\\NMS-Save-Backups\\NMS-20261128-120000",
  "algorithm": "SHA256",
  "all_hashes_matched": true,
  "files": [
    {"relative_path": "st_12345\\save.hg", "size": 1234567, "sha256": "ab12...", "verified": true}
  ]
}
```

### `reference/manifest.toml` (committed; clones are not)

```toml
schema = 1

[repo.nmsrs]
name = "NMS.rs"
url = "https://github.com/skythebro/NMS.rs"
path = "reference/NMS.rs"
pinned_commit = "4cfe65ddc6916fe9d498c131072a929f78e4e2e0"  # main @ 2026-11-28; re-pin in tasks phase
license = "GPL-3.0-or-later"
search_probe = "svn.hellogames.dev"   # known string used by the Req 22.5 verification

[repo.nmspy]
name = "NMS.py"
url = "https://github.com/monkeyman192/NMS.py"
path = "reference/NMS.py"
pinned_commit = "c6aa9494d0e10b43f3a0144fc87bd8f20934a448"
license = "MIT"
search_probe = "nmspy"

[repo.kismet]
name = "nms-inventar-mods"
url = "https://github.com/Kismet23/nms-inventar-mods"
path = "reference/nms-inventar-mods"
pinned_commit = "cad0470249e1ef75f11507072186c4a309474061"
license = "MIT"
search_probe = "inventar"
```

### Reference clones: searchable but uncommitted (Req 22.3–22.5)

Verified with ripgrep 14.1.0 (the version backing `grep_search`/`file_search`) in a scratch repo:
- `.git/info/exclude` and `.gitignore` both make ripgrep skip a path by default.
- A `.ignore` or `.rgignore` file takes precedence over `.gitignore`, and a `!` whitelist re-includes. The directory form `!/reference/` did **not** re-include; the glob form `!/reference/*` did.
- A nested clone's own `.gitignore` (e.g. `target/`) still applies, so clone build output stays hidden — a bonus.

Chosen mechanism (committed, workspace-wide, no reliance on local-only state):

`.gitignore` (repo root) contains:
```
/reference/*
!/reference/manifest.toml
!/reference/README.md
```
`.ignore` (repo root, committed) contains:
```
# Re-include read-only reference clones for ripgrep-based search tools only.
# Clones stay out of git via .gitignore; this affects search, not version control.
!/reference/*
```
Result, verified: `git ls-files` reports only `reference/manifest.toml` (and `README.md`) — zero clone files (Req 22.3); `rg` finds strings inside the clones (Req 22.4, 22.5). Kiro `settings.json` must **not** exclude `reference/` from search; it excludes only `reference/**/target/` and `**/.git/` from the file watcher to avoid watching large or binary clone content without hiding the source. Fallback if a future Kiro build ignores `.ignore`: keep clones outside the repo and add them as a second root in a `.code-workspace` multi-root workspace (noted in Risks).

### pyMHF local config (Req 21.4) — verified against pyMHF source

`pymhf` reads its per-plugin local config from `%APPDATA%\pymhf\<plugin_name>\pymhf.local.toml`, and for `nmspy` the plugin name is `nmspy` (`pymhf/main.py` `load_module`; `APPDATA_DIR = os.environ["APPDATA"]`). The file is parsed as `settings.get("pymhf", {})` and the loader reads the `local_config` sub-table, so `mod_dir` must sit at `[pymhf.local_config]`:

```toml
[pymhf.local_config]
mod_dir = "C:\\Repos\\NMS Mods\\ISS - Inventory Search and Sort\\probes"
```

Writing to `%APPDATA%` is acceptable — it is outside the game folder and the saves folder. `nmspy`'s bundled `pymhf.toml` already sets `steam_gameid = 275850` and `exe = "NMS.exe"`, so only `mod_dir` needs seeding.

## Cargo workspace and crates (Req 5, 6, 10)

### Root `Cargo.toml`

```toml
[workspace]
resolver = "3"                       # resolver 3 is the edition-2024 default
members = ["crates/iss-logic", "crates/iss-game", "crates/iss-dll", "crates/iss-tools"]

[workspace.package]
edition = "2024"
license = "GPL-3.0-or-later"
repository = "https://github.com/<user>/nms-iss"
rust-version = "1.100"
publish = false

[workspace.lints.rust]
unsafe_op_in_unsafe_fn = "deny"
unused_must_use = "deny"
rust_2024_compatibility = "warn"

[workspace.lints.clippy]
all = { level = "warn", priority = -1 }
pedantic = { level = "warn", priority = -1 }
module_name_repetitions = "allow"
missing_errors_doc = "allow"

[workspace.dependencies]
serde = { version = "1.0.229", features = ["derive"] }
serde_json = "1.0.154"
toml = "1.0"
object = "0.41"      # PE parsing (export table, sections, version resource helpers)
clap = { version = "4", features = ["derive"] }
proptest = "1.12"
tempfile = "3"

[profile.release]
opt-level = 3
lto = "thin"

[profile.dist]
inherits = "release"
lto = "fat"
codegen-units = 1
panic = "abort"
strip = "symbols"
```

Versions verified current on crates.io (2026-11-28): serde 1.0.229, serde_json 1.0.154, toml 1.2.3, object 0.41.0, clap 4.6.10, proptest 1.12.0, tempfile 3.27.0. `Cargo.lock` is committed so builds and CI are reproducible (Req 5.5).

**PE library choice:** `object` over `goblin`/`pelite`. `object` is actively maintained, used across the Rust toolchain ecosystem, reads 64-bit PE section tables and export directories cleanly, and parses resource directories for the version resource — everything the doctor needs. `goblin` is also capable; `pelite` is comparatively less active (last release 2022). Chosen for maintenance and breadth.

### `rust-toolchain.toml`

```toml
[toolchain]
channel = "1.100.1"
components = ["rustfmt", "clippy"]
targets = ["x86_64-pc-windows-msvc"]
profile = "minimal"
```

Rust stable is `1.100.1` as of 2026-11-25 (verified via the rustup release channel), matching requirements Assumption 1. On `windows-latest`, rustup is preinstalled but (rustup ≥ 1.28) no longer auto-installs the toolchain named by `rust-toolchain.toml`; CI runs `rustup toolchain install` (no arguments) to honor the file.

### Crates

| Crate | Type | Key config | Test |
|-------|------|-----------|------|
| `iss-logic` | lib | No Windows/game deps (Req 6.2). `proptest` dev-dep. Hosts pure, portable logic reused by `iss-tools` (VDF parse model, version compare, path-guard classification, backup-name generation). | ≥1 proptest smoke test (Req 6.4) + unit tests |
| `iss-game` | lib | Windows-specific scaffolding gated with `#![cfg(windows)]`/`#[cfg(windows)]`; empty skeleton for later hook specs. | ≥1 test (Req 6.3) |
| `iss-dll` | cdylib + rlib | `[lib] name = "iss_dll"` so output is `iss_dll.dll`, never `winhttp.dll` (Req 6.5, 10.1). | ≥1 test incl. a compile-time/test assertion that the configured lib name is not `winhttp` (Req 10.1) |
| `iss-tools` | bin `iss-tools` | Hosts the doctor and the winhttp artifact scanner. Depends on `iss-logic`, `object`, `serde`, `serde_json`, `toml`, `clap`. | unit + fixture + proptest |

Example `crates/iss-dll/Cargo.toml` fragment:
```toml
[lib]
name = "iss_dll"
crate-type = ["cdylib", "rlib"]

[lints]
workspace = true
```

### winhttp.dll guard (Req 10)

Two independent guards:
1. **Build-config invariant:** no crate sets an output name of `winhttp`; `iss-dll` is pinned to `iss_dll`. A test in `iss-dll` asserts `env!("CARGO_PKG_NAME")`/the configured lib name is not `winhttp` (Req 10.1).
2. **Artifact scan:** `dev check` and CI walk `target/` after building and fail, naming the file, if any entry matches `winhttp.dll` case-insensitively (Req 10.2, 10.3). Implemented in `iss-tools` (`iss-tools scan-artifacts <dir>`) so it is testable with a fixture tree.

### `deny.toml` (Req 25.2 license + advisory check)

```toml
[advisories]
version = 2
yanked = "deny"

[licenses]
version = 2
allow = ["GPL-3.0-or-later", "MIT", "Apache-2.0", "BSD-3-Clause", "ISC", "Unicode-3.0", "Zlib", "BSD-2-Clause"]
confidence-threshold = 0.9

[bans]
multiple-versions = "warn"

[sources]
unknown-registry = "deny"
unknown-git = "deny"
```

GPL-3.0-or-later is the project license; the allow-list carries the permissive licenses that GPL-3.0 can incorporate. `cargo deny check` runs advisories, licenses, bans, and sources.

## Kiro workspace configuration (Req 4)

### `.vscode/extensions.json`

All IDs verified present on open-vsx.org (2026-11-28) with the versions shown; the agent can install them because `kiro.cmd --install-extension <id>` is supported (verified).

| Extension ID (Open VSX) | Open VSX version | Role |
|-------------------------|------------------|------|
| `rust-lang.rust-analyzer` | 0.4.3135 | Rust language server (Req 4.3) |
| `tamasfe.even-better-toml` | 0.21.2 | TOML (Req 4.3) |
| `vadimcn.vscode-lldb` (CodeLLDB) | 1.12.3 | Debugger for Rust MSVC targets (Req 4.3) |
| `charliermarsh.ruff` | 2026.98.0 | Python lint/format (Req 4.3) |
| `detachhead.basedpyright` | 1.40.2 | Open VSX Python language server (Req 4.3; Pylance is not on Open VSX — Req 4.5) |
| `ms-python.python` | 2026.10.0 | Python support |
| `ms-python.debugpy` | 2026.6.0 | Python debug |
| `editorconfig.editorconfig` | 0.18.2 | `.editorconfig` support |
| `redhat.vscode-yaml` | 2.1.* | YAML (CI files) |
| `github.vscode-github-actions` | 0.32.3 | Actions workflow editing |

Microsoft Pylance (`ms-python.vscode-pylance`) is omitted — confirmed **not found** on Open VSX (Req 4.5). Optionally `ms-vscode.powershell` (2025.4.0, present on Open VSX) for script editing.

### `.vscode/settings.json` (Req 4.4)

```json
{
  "editor.formatOnSave": true,
  "[rust]": { "editor.defaultFormatter": "rust-lang.rust-analyzer" },
  "files.watcherExclude": {
    "**/target/**": true,
    "**/reference/**/target/**": true,
    "**/.git/**": true,
    "probes/.venv/**": true,
    "**/.iss/**": true
  },
  "search.exclude": {
    "**/target": true,
    "**/probes/.venv": true,
    "reference/**/target": true
  },
  "search.useIgnoreFiles": true
}
```

`search.exclude` hides build output and the venv but **not** `reference/` source, so reference clones stay searchable (Req 22.4). `search.useIgnoreFiles: true` keeps the `.ignore` whitelist effective.

Extension install is attempted by the installer; if it cannot, `.vscode/extensions.json` prompts the user (Req 4.2).

## Steering documents (Req 11)

All under `.kiro/steering/`. Inclusion front matter verified against kiro.dev/docs/steering: `inclusion: always | fileMatch | manual`, and `fileMatchPattern` accepts an **array** of globs (so one file can target two crates without brace globs).

| File | Inclusion | fileMatchPattern | Content outline |
|------|-----------|------------------|-----------------|
| `product.md` | always | — | What ISS is, pre-alpha status, that NMS.rs is required and ISS never shares its hooks (Req 11.1) |
| `tech.md` | always | — | Pinned tool versions and exact build/test/lint commands; how agents use the bridge and `git.exe`; references `#[[file:tools/tools.toml]]` and `#[[file:docs/tools.md]]` instead of duplicating versions (Req 11.1, 11.2, 11.7, 3.4) |
| `structure.md` | always | — | Repository layout and where each kind of file belongs (Req 11.1) |
| `safety.md` | always | — | Save-safety guardrails; all testing uses a backed-up test save; confirmation required before any command writes to saves or game install (Req 11.1, 11.8, 18.1) |
| `hooking-rules.md` | fileMatch | `["crates/iss-game/**", "crates/iss-dll/**"]` | Signatures unique or feature off; bytes checked before writing and undone the same way; hooks installed once, switched with atomic flags; every argument incl. stack forwarded; detours never panic, use `try_lock`; state changes logged once; ISS never overlaps a function NMS.rs hooks or patches (Req 11.3) |
| `probe-conventions.md` | fileMatch | `["probes/**"]` | Probes read-only by default; output to git-ignored folder; NMS.py pinned to the installed Game_Build (Req 11.4) |
| `re-notes-conventions.md` | fileMatch | `["docs/re-notes/**"]` | Fact tagging and the commit/prohibit rules (Req 11.5, 13.1, 13.2) |
| `testing.md` | always | — | Dual testing approach, how to run `dev check`/`dev test-scripts` (Req 11.6) |
| `game-update-procedure.md` | manual | — | Steps when the game updates (re-pin nmspy, re-run doctor) (Req 11.6) |

Array `fileMatchPattern` is the verified-supported way to match both game crates; if a future surface rejects arrays, split `hooking-rules.md` into two files (noted in Risks).

## Documents (Req 7, 9, 12, 13, 14, 17)

| Path | Purpose |
|------|---------|
| `README.md` | Pre-alpha, not for players; build instructions; requires NMS.rs (Req 9.3, 9.5) |
| `CONTRIBUTING.md`, `CHANGELOG.md` | Dev setup; change log (Req 9.4) |
| `LICENSE` | Full GPL-3.0 text, applied as GPL-3.0-or-later (Req 9.1) |
| `THIRD-PARTY-NOTICES` | NMS.rs (GPL-3.0), NMS.py + pyMHF (MIT), Kismet23_mods (MIT); states ISS requires NMS.rs (Req 9.2, 9.5) |
| per-directory `README.md` | One in each top-level working dir stating what belongs there (Req 7.3) |
| `docs/tools.md` | Human tools inventory, generated from `tools/tools.toml` (Req 2.1, 2.2) |
| `docs/roadmap.md` | Spec sequence: project-foundation → diagnosis-probes → loader-and-skeleton → search-and-grid → sort-and-organize → packaging-and-release; later specs planned, subject to change, not built here (Req 12.1, 12.2) |
| `docs/design/ADR-NNNN-*.md` | Lightweight numbered ADRs, each stating decision/context/consequence (Req 12.4), one per already-made decision: GPL-3.0-or-later; loader file name; NMS.rs required + never shares hooks; take-only grid; reach rule; organize ordering and player rules; platform scope; Vortex support; diagnosis approach (Req 12.3) |
| `docs/re-notes/conventions.md` | Every fact tagged Confirmed/Inferred/Unknown with Game_Build + source; permits offsets/signatures/struct layouts/short notes; prohibits game binaries, unpacked data, saves, Ghidra projects, large decompiled listings (Req 13.1, 13.2) |
| `docs/re-notes/inferred-baseline.md` | Seeded facts, each tagged **Inferred** with Game_Build + source (Req 13.3, 13.4): storage-container inventory facts, inventory layout offsets, functions NMS.rs already hooks, picker scroll offset, containers-in-reach method, item-taking method, NMS.exe imports, Vortex deployment behaviour, no-overlay fact |
| `docs/testing/checklist-template.md` | In-game test checklist ending in save → reload → dump → compare; each run on a backed-up test save (Req 14.1, 14.2, 14.3) |
| `docs/testing/test-save.md` | Establish/use a backed-up test save; Steam Cloud behaviour for app 275850 and the steps preventing a cloud-vs-local conflict; identifies the protected files and how to map files to slots (Req 17.1–17.4) |

### Repository tree (final)

```
.
├─ Cargo.toml  Cargo.lock  rust-toolchain.toml  deny.toml
├─ .gitignore  .gitattributes  .editorconfig  .ignore
├─ README.md  CONTRIBUTING.md  CHANGELOG.md  LICENSE  THIRD-PARTY-NOTICES
├─ dev                      # bash shim → tools/dev.ps1
├─ .vscode/                 # extensions.json, settings.json
├─ .github/workflows/ci.yml
├─ .kiro/
│  ├─ specs/project-foundation/{requirements.md,design.md,tasks.md}
│  ├─ steering/*.md
│  └─ hooks/*.json          # created later with the IDE hook tool
├─ crates/
│  ├─ iss-logic/            # pure, portable logic + proptests
│  ├─ iss-game/             # windows-gated skeleton
│  ├─ iss-dll/              # cdylib → iss_dll.dll
│  └─ iss-tools/            # bin: doctor, scan-artifacts
├─ probes/                  # .venv (ignored), requirements, README
├─ tools/
│  ├─ dev.ps1  install-devtools.ps1
│  ├─ backup-saves.ps1  restore-saves.ps1
│  ├─ sync-reference.ps1  setup-probe-env.ps1
│  ├─ guard/path-guard.ps1
│  ├─ tools.toml
│  └─ tests/                # Pester specs
├─ docs/{tools.md,roadmap.md,design/,testing/,re-notes/}
├─ reference/               # clones (ignored), manifest.toml, README.md
└─ .iss/                    # local.toml, doctor.json (ignored)
```

## Reverse-engineering tools (Req 23)

- **Ghidra 12.2** — asset `ghidra_12.2_PUBLIC_20261016.zip`, published SHA-256 `2c2cd776db3c1f6a097ba418922378ac3649cadd5e844a6f5f088ae628a7be67` (from the official release). Requires JDK 25; installed via Temurin 25 (`winget EclipseAdoptium.Temurin.25.JDK`, 25.0.5). After install, run a headless Ghidra analysis of a small non-game binary (e.g. a tiny C exe built with the MSVC toolchain, or `iss_dll.dll`) and report success (Req 23.1, 23.5).
- **x64dbg** — portable snapshot `snapshot_2026-05-27_12-11.zip`, published SHA-256 `d41966dfc5b435a372798245300ca0ab7bb8e48bdbf48512c6fb20fcca427697`, matching the Assumption-1 pin `2026-05-27` (Req 23.2).
- Both come only from their official GitHub releases (`NationalSecurityAgency/ghidra`, `x64dbg/x64dbg`); each download is checksum-verified before use, and a mismatch discards the download and exits non-zero (Req 23.3, 23.4, 23.7).
- Install location: `%LOCALAPPDATA%\ISS-DevTools\{ghidra,x64dbg}\` — outside the repo, user-scoped, no elevation (Req 23 placement). Cheat Engine is never installed (Req 23.6).

## GitHub repository (Req 24)

- Pre-flight: `gh auth status` must pass; if not, present the browser sign-in as a `User_Step` with exact instructions (Req 24.4). Check `git.exe config user.name`/`user.email`; if either is missing, ask the user rather than setting them (verified both are currently set) (Req 24.5).
- Create: `gh repo create nms-iss --public --description "ISS — Inventory Search and Sort, a client-side QoL mod for No Man's Sky (pre-alpha)" --source . --push`, default branch `main` (Req 24.1, 24.3).
- Topics: `gh repo edit --add-topic no-mans-sky,nms,mod,rust,quality-of-life,...` (Req 24.2).
- Because `dev ci` runs locally with the same script before the first push, CI is green on push (Req 24.3 + Req 25.4).

## Python probe environment details (Req 21)

- Interpreter: `py -3.13 -m venv probes\.venv`; reject a resolved path under `\WindowsApps\` (Store stub, verified as the default `python.exe` here) or a uv-managed path.
- `probes/requirements.txt` is written at setup with the chosen pin, e.g. `nmspy==186923.0` (the installed build matches a published release — verified `nmspy 186923.0` exists on PyPI), which transitively pins `pymhf[gui,http_api]==0.2.5`. If the build is Unknown, use `nmspy==187080.0` from `tools/tools.toml` (Req 21.3).
- All native dependencies publish Python 3.13 Windows wheels (verified: `cyminhook` 0.1.6 cp313, `pyrun-injected` 0.2.1 cp313, `iced-x86` abi3, `dearpygui` 2.3.1 cp313, `pywin32` 312 cp313, `psutil` abi3), so the venv builds without a compiler.
- Verification: `import nmspy, pymhf`. Verified safe: `nmspy.__init__` imports data modules only, and `pymhf.__init__` imports its modules without starting a process — the game is launched only by `run_module`, which the import does not call (Req 21.5).

## Correctness Properties

*A property is a characteristic or behavior that should hold true across all valid executions of a system — essentially, a formal statement about what the system should do. Properties serve as the bridge between human-readable specifications and machine-verifiable correctness guarantees.*

This spec is mostly installation, scaffolding, configuration, and documents, which are not amenable to property-based testing — those criteria are verified with example, smoke, and integration tests (see Testing Strategy). A small set of **pure functions** in `iss-logic` and `iss-tools` carry genuine universal properties: the KeyValues/VDF parser, the game-build marker extractor, the PE export-name reader, the path-guard classifier, the winhttp artifact scanner, the backup-name generator, and version comparison. Each is implemented as a pure core in `iss-logic` (no I/O), so it can be driven by `proptest` with hundreds of generated inputs; the thin I/O wrappers around them are covered by example/integration tests.

### Property 1: VDF parser is robust against arbitrary input

*For all* input byte sequences (including random, truncated, and malformed data), parsing Steam's `libraryfolders.vdf` KeyValues text terminates without panicking and returns either a structured error or a value; and *for all* well-formed KeyValues documents, the parser recovers every `"path"` entry it contains.

**Validates: Requirements 20.3**

### Property 2: Game-build marker extractor finds exactly the embedded build

*For all* byte buffers constructed by placing a decimal digit run immediately before the marker `svn.hellogames.dev` (with arbitrary surrounding bytes), the extractor returns exactly that digit run; and *for all* buffers that do not contain the marker, it returns no build (reported as Unknown rather than a guess).

**Validates: Requirements 20.4, 20.5**

### Property 3: PE export-name reader is robust and exact

*For all* byte buffers that are not valid 64-bit PE files with an export table (including random bytes and truncated headers), the export-name reader returns an empty list without panicking; and *for all* synthetic PE files built with a known set of export names, it returns exactly that set — so marker/export-based detection of an NMS.rs loader and of an Ultimate ASI Loader (`IsUltimateASILoader`) is well-defined on any file.

**Validates: Requirements 20.6, 20.8**

### Property 4: Path-guard classifier flags every protected path and only those

*For all* file-system paths that resolve under a protected root (the game folder, the saves folder, `%APPDATA%\HelloGames\NMS`, or the save-backup root) — across upper/lower case, forward and backward slashes, surrounding quotes, and trailing separators — the classifier returns `ask`; and *for all* paths that do not resolve under any protected root, it returns `allow`. On any internal error it returns `ask` (fail-safe).

**Validates: Requirements 18.2**

### Property 5: The winhttp artifact scanner fails exactly when a winhttp.dll is present

*For all* sets of build-artifact file names, the scanner reports failure if and only if at least one name equals `winhttp.dll` compared case-insensitively, and when it fails the reported message names that offending artifact.

**Validates: Requirements 10.2, 10.3**

### Property 6: Backup-name generation never collides with an existing backup

*For all* sets of already-existing backup directory names and any base timestamp, the generated backup directory name is not a member of that set, so creating it never overwrites or alters an existing backup.

**Validates: Requirements 15.5**

### Property 7: Version comparison is a total order driving the doctor's fail rule

*For all* triples of parsed tool versions, comparison is a total order (reflexive, antisymmetric, transitive, and total); and *for all* (found, minimum) version pairs, the doctor classifies a required tool as failing if and only if the found version is lower than the minimum — with the single exception that a `nmspy`/Game_Build mismatch is classified as a warning, never a failure.

**Validates: Requirements 1.7, 21.8**

## Error Handling

General rules: PowerShell scripts set `$ErrorActionPreference = 'Stop'` and `Set-StrictMode -Version Latest`; the bash shim uses `set -euo pipefail`; Rust code returns `Result` and the `iss-tools` binary maps errors to exit codes, never panicking on external input.

| Situation | Handling | Exit |
|-----------|----------|------|
| Required tool missing or below `min` (Req 1.7) | Doctor lists it under `failures` with found/min | `1` |
| `nmspy` version ≠ Game_Build (Req 21.8) | Doctor lists it under `warnings`, names build + installed version | `0` |
| Game_Build unreadable or sources disagree (Req 20.5) | Report build `Unknown`; never guess | `0` (warn) |
| `libraryfolders.vdf` missing/garbage (Req 20.3) | Parser returns an error; doctor reports game dir not found; honors `ISS_GAME_DIR` if set | `0` with warning, or `1` only if a required game check depends on it |
| Saves folder missing on backup (Req 15.6) | Named error message | non-zero |
| Backup hash mismatch (Req 15.4, 15.6) | Report which file mismatched | non-zero |
| Restore without confirmation (Req 16.1, 16.3) | No write; message that confirmation is required | `0` (no-op) or `2` per caller |
| Restore step fails mid-way (Req 16.4) | Clear message; pre-restore backup already taken | non-zero |
| Import of `nmspy`/`pymhf` fails (Req 21.6) | Name the failed import | non-zero |
| RE-tool checksum mismatch (Req 23.7) | Discard download; name expected vs actual | non-zero |
| winhttp.dll found in artifacts (Req 10.3) | Name the offending file | non-zero (CI fails) |
| `gh auth status` fails (Req 24.4) | Print the browser sign-in `User_Step`; stop before repo create | non-zero |
| Guard script errors on a matched tool call (Req 18.2) | Emit `ask` (fail-safe), never silent allow | `0` with ask |

## Testing Strategy

### Dual approach

- **Property tests (`proptest`, Rust, ≥100 iterations each)** cover the seven pure-logic properties above. Each test is tagged with a comment `Feature: project-foundation, Property N: <text>` and lives next to its crate. We do not hand-roll input generation beyond `proptest` strategies, and we do not implement a PBT framework from scratch.
- **Unit/example tests (Rust `#[test]`, PowerShell Pester 5 table-driven)** cover specific examples, edge cases, and error conditions: the winhttp-name config assertion (Req 10.1), the `ISS_GAME_DIR` override (Req 20.11), the Req 21.8 three-value status mapping, the bridge argument-passing edge cases (space/apostrophe/semicolon — Req 3.3), and the restore confirmation logic (Req 16).
- **Integration/smoke tests** cover build/test of the workspace (Req 5.5, 6.3), the doctor against fixture game/save trees (Req 20, incl. the read-only guarantee by asserting fixture mtimes/hashes are unchanged and no files are created), reference-clone search verification (Req 22.5), probe-env import check (Req 21.5), the headless Ghidra smoke run (Req 23.5), and CI being green (Req 25.4).

PowerShell scripts are tested with **Pester 5** using **table-driven** cases (not property-based) against temporary folders; no test uses any path inside the real NMS save folder (Req 19.1–19.3). Pester 5 must be installed explicitly because Windows ships Pester 3.4.0 (verified on this machine); the pin is recorded in `tools/tools.toml` and the doctor checks it.

### Property → test placement

| Property | Crate / file | Generated inputs |
|----------|--------------|------------------|
| P1 VDF parser robustness | `iss-logic` (parser), `iss-tools` wrapper | random bytes + generated well-formed KeyValues |
| P2 build-marker extractor | `iss-logic` | digit runs + marker + random padding; buffers without marker |
| P3 PE export reader | `iss-logic`/`iss-tools` | random bytes + synthetic PE with known exports |
| P4 path-guard classifier | `iss-logic` | protected/outside paths × case/slash/quote/trailing variants |
| P5 winhttp scanner | `iss-tools` | random file-name sets with/without `winhttp.dll` |
| P6 backup-name generator | `iss-logic` | existing-name sets + base timestamps |
| P7 version compare + fail rule | `iss-logic` | version triples + (found,min) pairs |

### The single fast-check definition

`tools/dev.ps1 check` is the one place the fast checks live (fmt check, clippy `-D warnings`, workspace tests, winhttp scan). The PostTaskExec guard hook and CI both invoke it (Req 18.5, 25.2), so local and CI results cannot drift.

## Requirements Traceability

| Requirement | Satisfied by (design element) |
|-------------|-------------------------------|
| 1.1–1.6 | `tools/install-devtools.ps1`; records versions into `tools/tools.toml`; prints User_Steps |
| 1.7 | `iss-tools doctor` fail rule + Property 7 |
| 2.1–2.3 | `tools/tools.toml` schema + generated `docs/tools.md` |
| 3.1–3.4 | `./dev` shim + `tools/dev.ps1` (bridge); argument-array invocation; `git.exe` rule in `tech.md` |
| 4.1–4.5 | `.vscode/extensions.json` (Open VSX IDs), `.vscode/settings.json`, installer |
| 5.1–5.5 | root `Cargo.toml`, `rust-toolchain.toml`, workspace lints/profiles, committed `Cargo.lock` |
| 6.1–6.5 | four crates; `iss-logic` portable + proptest; `iss-dll` lib name `iss_dll` |
| 7.1–7.3 | repository tree + per-directory READMEs |
| 8.1–8.5 | `.gitignore`, `.gitattributes`, `.editorconfig`, `.ignore`; git ls-files check |
| 9.1–9.5 | `LICENSE`, `THIRD-PARTY-NOTICES`, `README.md`, `CONTRIBUTING.md`, `CHANGELOG.md` |
| 10.1–10.3 | `iss-dll` name config + `iss-tools scan-artifacts` + Property 5; CI step |
| 11.1–11.8 | steering docs table with inclusion modes + `#[[file:...]]` references |
| 12.1–12.4 | `docs/roadmap.md`, `docs/design/ADR-*.md` |
| 13.1–13.4 | `docs/re-notes/conventions.md`, `docs/re-notes/inferred-baseline.md` |
| 14.1–14.3 | `docs/testing/checklist-template.md` |
| 15.1–15.7 | `tools/backup-saves.ps1` + `backup-manifest.json` + Property 6 |
| 16.1–16.4 | `tools/restore-saves.ps1` (typed-phrase/`-ConfirmPhrase`, pre-restore backup) |
| 17.1–17.4 | `docs/testing/test-save.md` |
| 18.1–18.5 | `safety.md` rule; `save-game-guard` + `fast-checks-after-task` hooks; `path-guard.ps1` + Property 4; single `dev check` |
| 19.1–19.3 | Pester suite in `tools/tests/` + Rust fixture tests, temp folders only |
| 20.1–20.11 | `iss-tools doctor` (read-only; VDF/build/PE detection; text+JSON; `local.toml`; `ISS_GAME_DIR`) + Properties 1–3, 7 |
| 21.1–21.8 | `tools/setup-probe-env.ps1`, `probes/.venv`, `pymhf.local.toml` seeding, import check, warnings |
| 22.1–22.6 | `tools/sync-reference.ps1`, `reference/manifest.toml`, `.gitignore`+`.ignore` recipe |
| 23.1–23.7 | installer Ghidra/x64dbg from official releases + checksum verify + headless smoke |
| 24.1–24.5 | `gh repo create`/`edit`; auth + git-identity pre-flight (no global config change) |
| 25.1–25.5 | `.github/workflows/ci.yml` on windows-latest; SHA-pinned actions; runs `dev ci` |

## User Steps (actions only the user can perform)

Collected in one place (installer and setup print these at the right moment):

1. **UAC elevation** for Visual Studio Build Tools and any machine-wide installer invoked by `winget` — approve the Windows prompt.
2. **GitHub browser sign-in**: run `gh auth login` and complete the browser flow if `gh auth status` fails (Req 24.4).
3. **Git identity**: if `git config user.name` or `user.email` is unset, provide the values when asked; the installer will not set them (Req 24.5). (Both are currently set on this machine.)
4. **Kiro extensions**: if `kiro --install-extension` is unavailable in the running build, accept the IDE prompt to install the recommended extensions from `.vscode/extensions.json` (Req 4.2).
5. **Steam Cloud for restore** (Req 17.2): before restoring a local save, turn off Steam Cloud for No Man's Sky (or choose "local" at the conflict dialog), then re-enable after confirming the restored save loads.

## Risks and open items

- **Kiro extension CLI**: `kiro.cmd --install-extension` is present in the installed build (verified). If a user's build lacks it, fall back to the `.vscode/extensions.json` prompt (Req 4.2 already allows this).
- **ripgrep `.ignore` in Kiro's tools**: the whitelist recipe is verified with ripgrep 14.1.0 on the CLI. If Kiro's `grep_search`/`file_search` apply extra ignore logic that hides `reference/`, fall back to keeping clones outside the repo and adding them as a second root in a `.code-workspace` (multi-root). The Req 22.5 verification task catches this.
- **Steam Cloud facts**: the save-slot file pairing (`save.hg`/`mf_save.hg`, odd=auto/even=manual, inside `st_*` folders) and "disable Steam Cloud before restoring" are community-sourced (NMS Steam forums), not official Hello Games documentation; `docs/testing/test-save.md` states them as community guidance and the restore script's pre-backup makes the procedure safe regardless.
- **GitHub Actions SHAs**: pinned SHAs (checkout v7.0.1, rust-cache v2.9.3, install-action v2.90.11) were looked up on 2026-11-28; the tasks phase re-verifies them before writing the workflow.
- **VS Build Tools version**: `winget Microsoft.VisualStudio.2022.BuildTools` (17.14) is the documented default; `Microsoft.VisualStudio.BuildTools` (2026, 18.12) also exists and this machine already has VC x64 tools via VS Community 2026. The doctor accepts any MSVC instance that can link (detected via `vswhere -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64`), so either satisfies Req 1.2.
- **`nmspy` default pin**: requirements Assumption 2 names `187080.0` as the default; the installed build `186923` has a matching `nmspy==186923.0` on PyPI, so the probe env uses the matching version and emits no mismatch warning. `187080.0` is used only when the build is Unknown.

## Requirements feedback

No contradictory or infeasible requirements were found. Two clarifications worth recording, both resolved within the design without changing requirements:

1. **Req 22.3 vs. Assumption 8** — Req 22.3 requires `git ls-files` to report zero files "from the Reference_Clones", while Assumption 8 wants `reference/manifest.toml` recorded and discoverable. These are compatible: the manifest and a `reference/README.md` are project files (not clone files) and are committed via `.gitignore` whitelists, while every cloned repository's files stay untracked. The design treats "zero files from the Reference_Clones" as "zero files belonging to the cloned repositories", which both statements support.
2. **Req 25.2 + the `windows-latest` constraint (Req 25.1)** — the common `EmbarkStudios/cargo-deny-action` is a Docker container action and cannot run on the Windows runner. The design satisfies the license-and-advisory check by installing `cargo-deny` (via `taiki-e/install-action`) and running `cargo deny check` through `dev deny`, which keeps the check on `windows-latest` as required.
