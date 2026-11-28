# Requirements Document

## Introduction

ISS (Inventory Search and Sort) is a client-side, fully open-source quality-of-life mod for No Man's Sky on PC. This spec, **project-foundation**, is the first spec of the project. Its goal is a verified development environment and repository that are ready for the diagnosis-probes spec to begin immediately.

Nothing in this spec loads into, hooks, patches, or launches the game. This spec installs and records developer tools, configures the Kiro workspace, scaffolds the Cargo workspace and repository, writes steering and project documents, provides save-safety tooling and an environment "doctor", sets up a read-only Python probe environment and read-only reference clones, installs reverse-engineering tools from official sources, and creates the public GitHub repository with a green CI pipeline.

The product's feature set (search, quick sort, organize, the safety bar), the winhttp proxy loader, hooks, and all game-memory work belong to later specs and are out of scope here. They appear only in the roadmap and decision-record documents that this spec produces.

### Scope Boundaries

**In scope:** developer tools and their recorded versions; a tools inventory document; a documented way for agents to run native Windows tools from WSL; Kiro workspace extensions and settings; the root Cargo workspace and four compiling crate skeletons with tests; the repository directory layout, ignore files, licensing files, and status documents; steering documents; roadmap, decision records, reverse-engineering notes conventions with seeded facts, and an in-game checklist template; save backup and restore scripts with a test-save procedure document; agent guardrail steering and Kiro hooks; an environment doctor script; a Python probe environment that verifies by import only; read-only reference clones and a sync script; Ghidra and x64dbg from official sources; and the public GitHub repository with CI.

**Out of scope:** anything that loads into, hooks, patches, or launches the game; the winhttp proxy; NMS.rs as a Cargo dependency; packaging, Vortex testing, the Nexus page and API key, and the release workflow; MBINCompiler and HGPAKtool; and controller support.

### Assumptions

These are the defaults chosen so that work can proceed without blocking. Each may be corrected during review.

1. **Pinned tool versions** (recorded in the tools inventory and verified by the doctor): Rust stable `1.100.1` installed through rustup with the `x86_64-pc-windows-msvc` host and the `rustfmt` and `clippy` components; Visual Studio Build Tools with the MSVC C++ toolchain and the Windows SDK (latest available at install time); Git for Windows (latest); GitHub CLI (latest); Python `3.13.17` from python.org (the newest 3.13 that still publishes a Windows installer; 3.13.18 is source-only, and pyMHF does not yet support 3.14); `cargo-deny` (latest) for the license and advisory check; Ghidra `12.2` with Eclipse Temurin JDK `25`; and x64dbg portable snapshot `2026-05-27`.
2. **Python probe pins:** `nmspy` is pinned to the version that matches the installed game build; when the installed build cannot be determined, `nmspy==187080.0` is used as the default. `pymhf==0.2.5` is the version `nmspy` requires.
3. **GitHub repository:** public, named `nms-iss`, created under the user's GitHub account with the GitHub CLI, with a description and topics set.
4. **License and advisory check:** `cargo-deny`.
5. **Kiro extensions (Open VSX identifiers):** `rust-lang.rust-analyzer`, `vadimcn.vscode-lldb` (CodeLLDB), `tamasfe.even-better-toml`, `charliermarsh.ruff`, `detachhead.basedpyright` as the Open VSX Python language server (Microsoft's Pylance is not published on Open VSX), plus `ms-python.python`, `ms-python.debugpy`, `editorconfig.editorconfig`, `redhat.vscode-yaml`, and `github.vscode-github-actions`.
6. **Game-path override environment variable:** `ISS_GAME_DIR` (mirroring NMS.rs's `NMS_GAME_DIR`).
7. **Local discovered configuration:** written to a git-ignored `.iss/local.toml`; the doctor's machine-readable report is written to a git-ignored `.iss/doctor.json`.
8. **Reference clones:** stored under a top-level `reference/` directory that is excluded from Git history yet remains discoverable by the workspace search tools, with the pinned commit of each clone recorded in `reference/manifest.toml`.
9. **Save backups:** written under `%USERPROFILE%\NMS-Save-Backups\`, which is outside the repository, the game folder, and the saves folder.
10. **One Git:** Git for Windows is the single Git used from both Windows and WSL, to avoid index and line-ending conflicts.
11. **Windows tool bridge:** agents run native Windows tools from WSL through `powershell.exe -NoProfile -File` wrapper scripts (or an equivalent task runner), documented in steering.
12. **Repository layout:** the `crates/`, `probes/`, `tools/`, `docs/`, `.kiro/steering/`, and `.github/workflows/` structure described in the project brief.
13. **Continuous integration:** runs on the `windows-latest` GitHub-hosted runner.

## Glossary

- **ISS**: Inventory Search and Sort, the No Man's Sky mod product this project builds.
- **NMS**: No Man's Sky, the target game. The Steam application identifier is 275850 and the game executable is `Binaries\NMS.exe`.
- **NMS.rs**: the Rust quality-of-life mod pack at github.com/skythebro/NMS.rs (GPL-3.0-or-later), version 4.0.9 targeting game build 186923, listed as a required mod for ISS.
- **NMS.py**: the Python modding library `nmspy` at github.com/monkeyman192/NMS.py (MIT), whose published version number equals the game build it targets.
- **pyMHF**: the Python modding and hooking framework `pymhf` (MIT) that `nmspy` depends on.
- **Kismet23_mods**: the project Kismet23/nms-inventar-mods (MIT), used only as a source of ideas and inferred facts.
- **Game_Build**: the numeric build identifier of the installed `NMS.exe` (for example, 186923 or 187080).
- **Setup_Process**: the tool-installation and version-recording activity of this spec, including any installer scripts it provides.
- **Tools_Inventory**: the document that lists every developer tool with its purpose, version, official source, and the spec that first needs it.
- **Windows_Tool_Bridge**: the single documented mechanism that lets an agent run a native Windows tool from the WSL shell.
- **Workspace_Config**: the Kiro workspace configuration, comprising `.vscode/extensions.json` and `.vscode/settings.json`.
- **Cargo_Workspace**: the root Rust Cargo workspace defined by the top-level `Cargo.toml`.
- **ISS_Repository**: the Git repository for ISS and the set of files it tracks.
- **Crate_Skeleton**: a compiling member crate of the Cargo_Workspace (`iss-logic`, `iss-game`, `iss-dll`, or `iss-tools`).
- **Steering_Docs**: the documents under `.kiro/steering/` that guide agents.
- **Roadmap_Doc**: the document `docs/roadmap.md` describing the plan and spec sequence.
- **Decision_Records**: the decision-record documents under `docs/design/`.
- **RE_Notes**: the reverse-engineering notes and their conventions under `docs/re-notes/`.
- **Checklist_Template**: the in-game test checklist template under `docs/testing/`.
- **Save_Backup_Script**: the script that backs up the NMS save folder.
- **Save_Restore_Script**: the script that restores a previously made save backup.
- **Test_Save_Doc**: the document `docs/testing/` that describes the backed-up test-save procedure, including Steam Cloud behaviour.
- **Guardrail_Hook**: a Kiro agent hook created through the IDE hook tool that enforces a save-safety or quality guardrail.
- **Script_Test_Suite**: the automated tests that exercise the backup, restore, and doctor scripts against temporary folders.
- **Doctor_Script**: the read-only environment "doctor" that checks tools, the game folder, and conflicts.
- **Local_Config**: the git-ignored `.iss/local.toml` file that holds values discovered by the Doctor_Script, such as the game path.
- **Probe_Environment**: the Python virtual environment under `probes/` used to run diagnosis probes in a later spec.
- **Reference_Clones**: the read-only clones of NMS.rs, NMS.py, and Kismet23_mods kept for the agent to search.
- **Reference_Sync_Script**: the script that fetches and updates the Reference_Clones to their pinned commits.
- **RE_Tools**: the reverse-engineering tools Ghidra and x64dbg installed by this spec.
- **GitHub_Repository**: the public remote repository hosted on the user's GitHub account.
- **CI_Workflow**: the GitHub Actions workflow defined in `.github/workflows/ci.yml`.
- **User_Step**: an action that only the user can perform, such as approving a UAC elevation prompt or signing in to a browser.

## Requirements

### Requirement 1: Developer toolchain installation and version recording

**User Story:** As the ISS developer, I want every required developer tool installed and its exact version recorded, so that builds and later specs run on a known, reproducible toolchain.

#### Acceptance Criteria

1. THE Setup_Process SHALL install the Rust toolchain through rustup with the `x86_64-pc-windows-msvc` host toolchain and the `rustfmt` and `clippy` components.
2. THE Setup_Process SHALL install the Visual Studio Build Tools MSVC C++ toolchain and a Windows SDK sufficient to link `x86_64-pc-windows-msvc` Rust builds and to compile C code.
3. THE Setup_Process SHALL install Git for Windows, the GitHub CLI, and Python 3.13 obtained from python.org.
4. THE Setup_Process SHALL install the `cargo-deny` tool used by the license and advisory check.
5. WHEN installation of a tool completes, THE Setup_Process SHALL record the installed version string of that tool in the Tools_Inventory.
6. WHERE a tool installation requires administrator elevation or an interactive sign-in, THE Setup_Process SHALL present that action as a User_Step with the exact command or click sequence to perform.
7. IF a required tool is absent or reports a version lower than the version pinned in the Tools_Inventory, THEN THE Doctor_Script SHALL report that tool as failing and SHALL exit with a non-zero status, except for the `nmspy` mismatch that Requirement 21 classifies as a warning.

### Requirement 2: Tools inventory document

**User Story:** As a contributor, I want a single document that describes every tool, so that I understand what to install, from where, and why.

#### Acceptance Criteria

1. THE Tools_Inventory SHALL record, for each developer tool, the purpose of that tool, the pinned or recorded version, the official download source, and the spec that first requires that tool.
2. THE Tools_Inventory SHALL identify the official source of each downloaded binary as a first-party vendor location.
3. WHEN a tool version recorded by the Setup_Process differs from the version written in the Tools_Inventory, THE Tools_Inventory SHALL be updated so that the recorded version and the installed version agree.

### Requirement 3: Running Windows tools from WSL

**User Story:** As an agent operating in a WSL shell, I want one documented way to run native Windows build and test tools, so that commands behave consistently and paths are handled safely.

#### Acceptance Criteria

1. THE Steering_Docs SHALL document exactly one mechanism, the Windows_Tool_Bridge, by which an agent runs a native Windows tool from the WSL shell.
2. THE Windows_Tool_Bridge SHALL run Rust build, test, format, and lint commands with the native Windows MSVC toolchain rather than a Linux toolchain.
3. WHEN a path handled by the Windows_Tool_Bridge contains a space or an apostrophe, THE Windows_Tool_Bridge SHALL preserve that path as a single argument without nested shell quoting.
4. THE Steering_Docs SHALL state that Git for Windows is the single Git used from both Windows and WSL for the ISS_Repository.

### Requirement 4: Kiro workspace configuration

**User Story:** As a developer opening the project in Kiro, I want the right extensions and editor settings applied, so that language support, formatting, and large-folder excludes work out of the box.

#### Acceptance Criteria

1. THE Workspace_Config SHALL list the recommended extensions in `.vscode/extensions.json`, and each listed extension SHALL be available on the Open VSX registry.
2. WHERE the agent is able to install a recommended extension, THE Setup_Process SHALL install that extension; otherwise THE Workspace_Config SHALL rely on `.vscode/extensions.json` to prompt the user.
3. THE Workspace_Config SHALL include a rust-analyzer language extension, a TOML extension, a debugging extension compatible with Rust MSVC targets, an Open VSX Python language extension, and the Ruff extension.
4. THE Workspace_Config SHALL set `.vscode/settings.json` to enable format-on-save and to exclude large build, reference, and probe-output folders from file watching and search indexing.
5. THE Workspace_Config SHALL omit any extension that is published only on the Microsoft Marketplace and absent from Open VSX.

### Requirement 5: Root Cargo workspace configuration

**User Story:** As a developer, I want a correctly configured root Cargo workspace, so that all crates share one edition, a pinned toolchain, shared lints, and defined build profiles.

#### Acceptance Criteria

1. THE Cargo_Workspace SHALL declare Rust edition 2024 for every member crate.
2. THE Cargo_Workspace SHALL pin the Rust toolchain in a `rust-toolchain.toml` file that names the stable channel and the `x86_64-pc-windows-msvc` target.
3. THE Cargo_Workspace SHALL define shared lint settings that apply to every member crate.
4. THE Cargo_Workspace SHALL define a release profile and a separate distribution profile.
5. WHEN `cargo build` is run against the Cargo_Workspace with the pinned toolchain, THE Cargo_Workspace SHALL compile every member crate without error.

### Requirement 6: Compiling crate skeletons with tests

**User Story:** As a developer, I want each of the four crates to exist as a compiling skeleton with at least one passing test, so that later specs extend working crates and CI has something to verify.

#### Acceptance Criteria

1. THE Cargo_Workspace SHALL contain the member crates `iss-logic`, `iss-game`, `iss-dll`, and `iss-tools`.
2. THE Cargo_Workspace SHALL define `iss-logic` as a crate that contains no Windows-specific or game-specific code.
3. WHEN `cargo test` is run against the Cargo_Workspace, each of the four Crate_Skeleton members SHALL execute at least one test and every executed test SHALL pass.
4. THE `iss-logic` crate SHALL declare `proptest` as a development dependency and SHALL contain at least one property-based smoke test that passes.
5. THE `iss-dll` crate SHALL be configured so that its build output file name is not `winhttp.dll`.

### Requirement 7: Repository directory structure

**User Story:** As a contributor, I want the planned directory structure in place with a short README in each folder, so that I know where each kind of file belongs.

#### Acceptance Criteria

1. THE ISS_Repository SHALL contain the directories `crates/iss-logic`, `crates/iss-game`, `crates/iss-dll`, `crates/iss-tools`, `probes`, `tools`, `docs`, `.kiro/steering`, and `.github/workflows`.
2. THE ISS_Repository SHALL contain the documentation subdirectories `docs/design`, `docs/testing`, and `docs/re-notes`.
3. THE ISS_Repository SHALL include in each top-level working directory a README that states what content belongs in that directory.

### Requirement 8: Repository metadata and ignore rules

**User Story:** As a developer, I want ignore and attribute files that keep game data and generated output out of version control, so that no game binary, save, or large artifact is ever committed.

#### Acceptance Criteria

1. THE ISS_Repository SHALL contain a `.gitignore`, a `.gitattributes`, and an `.editorconfig` file at the repository root.
2. THE `.gitignore` SHALL exclude game binaries, unpacked game data, save files, Ghidra projects, memory dumps, and probe output folders from version control.
3. THE `.gitignore` SHALL exclude the Reference_Clones directory and the Local_Config from version control.
4. THE `.gitattributes` SHALL define consistent line-ending handling so that one Git configuration does not rewrite line endings differently from another.
5. WHEN `git status` is run after the Setup_Process completes, THE ISS_Repository SHALL report no game binary, save file, dump, or reference-clone file as tracked or staged.

### Requirement 9: Licensing and project status documents

**User Story:** As a user and as a contributor, I want clear licensing, attribution, and status documents, so that the project's license, its third-party credits, and its pre-alpha status are unambiguous.

#### Acceptance Criteria

1. THE ISS_Repository SHALL contain a `LICENSE` file holding the full text of the GNU General Public License version 3, applied as GPL-3.0-or-later.
2. THE ISS_Repository SHALL contain a `THIRD-PARTY-NOTICES` file that credits NMS.rs under GPL-3.0, NMS.py and pyMHF under MIT, and Kismet23_mods under MIT.
3. THE `README.md` SHALL state that the project status is pre-alpha and not intended for players, and SHALL provide build instructions.
4. THE ISS_Repository SHALL contain a `CONTRIBUTING.md` that describes the developer setup and a `CHANGELOG.md`.
5. THE `README.md` and the `THIRD-PARTY-NOTICES` file SHALL state that ISS requires NMS.rs as a separate mod.

### Requirement 10: winhttp.dll build safety guard

**User Story:** As a developer, I want a hard guarantee that no build in this spec produces a file named winhttp.dll, so that an export-less winhttp.dll can never be placed where it would stop NMS.exe from starting.

#### Acceptance Criteria

1. THE Cargo_Workspace SHALL configure zero crates to emit a build artifact named `winhttp.dll`.
2. WHEN the Cargo_Workspace is built with any defined profile, THE build SHALL produce zero files named `winhttp.dll`.
3. IF a file named `winhttp.dll` is found among the build artifacts, THEN THE CI_Workflow SHALL fail with a message that names the offending artifact.

### Requirement 11: Steering documents

**User Story:** As an agent working on later specs, I want concise steering documents with the correct inclusion modes, so that the right guidance loads automatically for the files I edit.

#### Acceptance Criteria

1. THE Steering_Docs SHALL include always-included documents for product overview, technical stack, repository structure, and safety.
2. THE technical-stack steering document SHALL record the pinned tool versions and the exact build, test, and lint commands, and SHALL describe how agents run Windows tools through the Windows_Tool_Bridge.
3. THE Steering_Docs SHALL include a hooking-rules document configured with `inclusion: fileMatch` whose pattern matches `crates/iss-game` and `crates/iss-dll`, and that document SHALL state the rules that signatures must be unique or the feature stays off, that bytes are checked before writing and undone the same way, that hooks are installed once and switched with atomic flags, that every argument including stack arguments is forwarded, that detours do not panic and use try_lock, that state changes are logged once, and that ISS never overlaps a function NMS.rs hooks or patches.
4. THE Steering_Docs SHALL include a probe-conventions document configured with `inclusion: fileMatch` whose pattern matches `probes`, stating that probes are read-only by default, that probe output goes to a git-ignored folder, and that the NMS.py version is pinned to the installed Game_Build.
5. THE Steering_Docs SHALL include a reverse-engineering-notes conventions document configured with `inclusion: fileMatch` whose pattern matches `docs/re-notes`.
6. THE Steering_Docs SHALL include a testing document and a game-update-procedure document, and the game-update-procedure document SHALL be configured with `inclusion: manual`.
7. WHERE a steering document needs the content of another repository file, THE steering document SHALL reference that file with the `#[[file:relative/path]]` syntax rather than duplicating the content.
8. THE Steering_Docs SHALL include a safety document that states the save-safety guardrails and that all testing uses a backed-up test save.

### Requirement 12: Roadmap and decision records

**User Story:** As a stakeholder, I want the plan and the decisions already made captured in documents, so that the spec sequence and the rationale behind fixed choices are recorded without being built now.

#### Acceptance Criteria

1. THE Roadmap_Doc SHALL describe the planned spec sequence beginning with project-foundation and followed by the diagnosis-probes, loader-and-skeleton, search-and-grid, sort-and-organize, and packaging-and-release specs.
2. THE Roadmap_Doc SHALL state that the specs after project-foundation are planned and subject to change and are not built in this spec.
3. THE Decision_Records SHALL contain one record for each decision already made, covering the GPL-3.0-or-later license, the loader file name, the requirement that NMS.rs is required and that ISS never shares its hooks, the take-only grid, the reach rule, the organize ordering and player rules, the platform scope, Vortex support, and the diagnosis approach.
4. THE Decision_Records SHALL each state the decision, the context, and the consequence.

### Requirement 13: Reverse-engineering notes conventions and seeded facts

**User Story:** As someone documenting game internals, I want a notes convention and an initial seeded notes file, so that every fact carries a confidence level, a build, and a source, and no prohibited game data is committed.

#### Acceptance Criteria

1. THE RE_Notes conventions document SHALL require every recorded fact to be tagged as Confirmed, Inferred, or Unknown, and to record the Game_Build and the source of that fact.
2. THE RE_Notes conventions document SHALL permit committing offsets, byte signatures, struct layouts, and short notes, and SHALL prohibit committing game binaries, unpacked game data, save files, Ghidra projects, and large decompiled listings.
3. THE ISS_Repository SHALL contain an initial RE_Notes file seeded with the storage-container inventory facts, the inventory layout offsets, the list of functions NMS.rs already hooks, the picker scroll offset, the containers-in-reach method, the item-taking method, the NMS.exe imports, the Vortex deployment behaviour, and the no-overlay fact.
4. THE seeded RE_Notes file SHALL tag every seeded fact as Inferred and SHALL record the Game_Build and source for each seeded fact.

### Requirement 14: In-game test checklist template

**User Story:** As a tester, I want a reusable in-game checklist template, so that every manual test run ends with a save, a reload, a dump, and a comparison.

#### Acceptance Criteria

1. THE Checklist_Template SHALL reside under `docs/testing`.
2. THE Checklist_Template SHALL end with steps to save the game, reload the save, dump the relevant state, and compare the dump against the expected result.
3. THE Checklist_Template SHALL state that each run is performed on a backed-up test save.

### Requirement 15: Save backup script

**User Story:** As a developer about to test, I want a reliable save backup script, so that my real NMS saves are copied safely and verified before any risky operation.

#### Acceptance Criteria

1. THE Save_Backup_Script SHALL copy the NMS save folder located at `%APPDATA%\HelloGames\NMS`.
2. THE Save_Backup_Script SHALL write the backup to a destination outside the ISS_Repository, outside the game folder, and outside the saves folder.
3. THE Save_Backup_Script SHALL name each backup with a timestamp.
4. WHEN a backup copy finishes, THE Save_Backup_Script SHALL verify the copy against the source by hash and SHALL report whether the hashes match.
5. WHEN the computed destination path already exists, THE Save_Backup_Script SHALL write to a new timestamped path so that the existing backup is preserved.
6. IF the save folder cannot be found or the hash verification fails, THEN THE Save_Backup_Script SHALL exit with a non-zero status and a message that names the failure.
7. THE Save_Backup_Script SHALL quote every file-system path it uses.

### Requirement 16: Save restore script

**User Story:** As a developer recovering a save, I want a restore script that is safe by default, so that I cannot overwrite the current state without confirmation and a fresh backup.

#### Acceptance Criteria

1. WHEN a restore is requested, THE Save_Restore_Script SHALL require explicit confirmation before writing to the saves folder.
2. BEFORE writing a restored save, THE Save_Restore_Script SHALL back up the current state of the saves folder.
3. IF the explicit confirmation is not given, THEN THE Save_Restore_Script SHALL make no change to the saves folder and SHALL exit.
4. THE Save_Restore_Script SHALL quote every file-system path it uses and SHALL exit with a non-zero status and a clear message when a restore step fails.

### Requirement 17: Test-save procedure document

**User Story:** As a tester, I want a documented test-save procedure that addresses Steam Cloud, so that restoring a local save does not get reverted or conflicted by cloud sync.

#### Acceptance Criteria

1. THE Test_Save_Doc SHALL describe how to establish and use a backed-up test save for all in-game testing.
2. THE Test_Save_Doc SHALL describe how Steam Cloud sync for application 275850 interacts with restored local saves and SHALL state the steps that prevent a cloud-versus-local conflict from reverting a restored save.
3. THE Test_Save_Doc SHALL identify every `save*.hg` file and the matching `mf_save*.hg` manifest, together with `accountdata.hg` and `mf_accountdata.hg`, within every `st_*` account folder as the files the procedure protects.
4. THE Test_Save_Doc SHALL explain how to identify which `save*.hg` and `mf_save*.hg` files belong to the save slot that holds the backed-up test save.

### Requirement 18: Agent guardrails

**User Story:** As a cautious developer, I want steering rules and Kiro hooks that guard the saves and the game install, so that risky commands are confirmed and fast checks run automatically.

#### Acceptance Criteria

1. THE Steering_Docs SHALL contain a rule that requires confirmation before any command writes to the saves folder or to the game installation.
2. WHEN a command would write to the saves folder or to the game installation, THE Guardrail_Hook SHALL prompt for confirmation before that command runs.
3. WHEN a spec task completes, THE Guardrail_Hook SHALL run the fast quality checks (the Rust format check, the clippy lint run, and the workspace test suite) through the Windows_Tool_Bridge and SHALL report any failure.
4. THE Guardrail_Hook definitions SHALL be created with the Kiro IDE hook tool rather than by hand-writing hook JSON files.
5. THE ISS_Repository SHALL define the fast quality checks in exactly one script or command, documented in the technical-stack steering document, that the Guardrail_Hook and the CI_Workflow both invoke to run those checks.

### Requirement 19: Script test suite

**User Story:** As a developer, I want the safety scripts tested against temporary folders, so that their behaviour is verified without ever touching the real saves.

#### Acceptance Criteria

1. THE Script_Test_Suite SHALL exercise the Save_Backup_Script, the Save_Restore_Script, and the Doctor_Script against temporary folders.
2. THE Script_Test_Suite SHALL use no path inside the real NMS save folder.
3. WHEN the Script_Test_Suite runs, THE Script_Test_Suite SHALL verify that the Save_Backup_Script preserves an existing backup, that the Save_Restore_Script backs up the current state before restoring, and that each script exits with a non-zero status on a simulated failure.

### Requirement 20: Environment doctor script

**User Story:** As a developer or agent, I want a read-only doctor script that inspects the environment, so that I get a human-readable and machine-readable report of tools, the game, and known conflicts without changing anything.

#### Acceptance Criteria

1. THE Doctor_Script SHALL perform only read operations against the game folder and the saves folder.
2. THE Doctor_Script SHALL check each developer tool and report its installed version.
3. THE Doctor_Script SHALL locate the Steam game folder for application 275850 by reading Steam's `steamapps\libraryfolders.vdf`.
4. THE Doctor_Script SHALL report the installed Game_Build and SHALL report whether the installed `nmspy` version matches that Game_Build.
5. IF the installed Game_Build cannot be read reliably, THEN THE Doctor_Script SHALL report the build as Unknown rather than reporting a guessed value.
6. THE Doctor_Script SHALL report whether NMS.rs is installed, and WHERE NMS.rs is installed THE Doctor_Script SHALL report the loader file name and the NMS.rs version.
7. WHEN `Binaries\winhttp.dll` exists in the game folder, THE Doctor_Script SHALL report that file as a conflict.
8. THE Doctor_Script SHALL report whether an ASI loader is present in the game folder.
9. THE Doctor_Script SHALL emit both a human-readable report and a machine-readable JSON report.
10. THE Doctor_Script SHALL write discovered values, including the game path, to the Local_Config.
11. WHERE the `ISS_GAME_DIR` environment variable is set, THE Doctor_Script SHALL use its value as the game path in preference to auto-discovery.

### Requirement 21: Python probe environment

**User Story:** As a developer preparing for the diagnosis-probes spec, I want a Python probe environment set up and verified by import, so that nmspy and pyMHF are ready without launching the game.

#### Acceptance Criteria

1. THE Probe_Environment SHALL be a Python virtual environment created from the python.org Python 3.13 interpreter.
2. THE Probe_Environment SHALL install `nmspy` pinned to the version that matches the installed Game_Build, and SHALL install the `pymhf` version that the pinned `nmspy` requires.
3. IF the installed Game_Build cannot be determined, THEN THE Probe_Environment SHALL install the default pinned `nmspy` version recorded in the Tools_Inventory.
4. THE Probe_Environment SHALL configure pyMHF to load mods from the repository's `probes` folder by setting `mod_dir` in `%APPDATA%\pymhf\nmspy\pymhf.local.toml` rather than from a folder inside the game installation.
5. WHEN the Probe_Environment setup verifies its installation, THE verification SHALL import `nmspy` and `pymhf` and SHALL NOT launch the game.
6. IF importing `nmspy` or `pymhf` fails, THEN the Probe_Environment setup SHALL exit with a non-zero status and a message that names the failed import.
7. IF the installed Game_Build is determined and no `nmspy` version published on PyPI matches that Game_Build, THEN THE Probe_Environment setup SHALL install the default pinned `nmspy` version recorded in the Tools_Inventory and SHALL report the mismatch as a warning that names the Game_Build and the installed `nmspy` version and states that probes may not work until a matching `nmspy` version is released.
8. IF the installed Game_Build is determined and no `nmspy` version published on PyPI matches that Game_Build, THEN THE Doctor_Script SHALL report the mismatch as a warning rather than a failure, naming the Game_Build and the installed `nmspy` version.

### Requirement 22: Reference source clones

**User Story:** As an agent, I want read-only clones of the reference projects that my search tools can see, so that I can study NMS.rs, NMS.py, and Kismet23_mods without committing them into our history.

#### Acceptance Criteria

1. THE Reference_Sync_Script SHALL clone NMS.rs, NMS.py, and Kismet23_mods into the Reference_Clones directory.
2. THE Reference_Sync_Script SHALL check out each clone at a recorded pinned commit and SHALL record each pinned commit in the reference manifest.
3. THE ISS_Repository SHALL exclude the Reference_Clones directory from Git history so that `git ls-files` reports zero files from the Reference_Clones.
4. THE Reference_Clones SHALL be discoverable by the workspace search tools that use ripgrep.
5. WHEN the Reference_Sync_Script verifies the setup, THE verification SHALL confirm that a known string present in each clone is returned by the workspace search tool.
6. WHEN the Reference_Sync_Script is run again after a successful run, THE Reference_Sync_Script SHALL update the clones to their pinned commits without producing an error.

### Requirement 23: Reverse-engineering tools

**User Story:** As a reverse engineer, I want Ghidra and x64dbg installed from official sources and smoke-tested, so that static and dynamic analysis tools are ready and trustworthy.

#### Acceptance Criteria

1. THE Setup_Process SHALL install Ghidra together with the JDK version that the installed Ghidra release requires.
2. THE Setup_Process SHALL install x64dbg as a portable build.
3. THE Setup_Process SHALL obtain Ghidra and x64dbg only from their official first-party sources.
4. WHERE a published checksum is available for a downloaded reverse-engineering tool, THE Setup_Process SHALL verify the download against that checksum before use.
5. WHEN Ghidra installation completes, THE Setup_Process SHALL run a headless Ghidra analysis of a small non-game binary and SHALL report whether that analysis succeeds.
6. THE Setup_Process SHALL NOT install Cheat Engine.
7. IF a checksum verification fails for a downloaded reverse-engineering tool, THEN THE Setup_Process SHALL discard the download and exit with a non-zero status.

### Requirement 24: GitHub repository

**User Story:** As the project owner, I want a public GitHub repository created and the initial commit pushed, so that ISS is hosted and ready for collaboration.

#### Acceptance Criteria

1. THE GitHub_Repository SHALL be created as a public repository under the user's GitHub account.
2. THE GitHub_Repository SHALL have a description and topics set.
3. WHEN the initial scaffold is complete, THE Setup_Process SHALL push the initial commit to the GitHub_Repository.
4. WHERE signing in to GitHub requires the user in a browser, THE Setup_Process SHALL present the sign-in as a User_Step with exact instructions.
5. THE Setup_Process SHALL make no change to the user's global Git configuration, and IF `user.name` or `user.email` is not configured, THEN THE Setup_Process SHALL ask the user to provide those values rather than setting them automatically.

### Requirement 25: Continuous integration

**User Story:** As a maintainer, I want a CI workflow that enforces formatting, lints, tests, and license checks and is green on the first push, so that quality gates run on every change from the start.

#### Acceptance Criteria

1. THE CI_Workflow SHALL run on the `windows-latest` GitHub-hosted runner.
2. THE CI_Workflow SHALL run a formatting check, a clippy lint run with warnings treated as errors, the workspace test suite, and a license-and-advisory check.
3. THE CI_Workflow SHALL pin every third-party GitHub Action to a full commit SHA.
4. WHEN the initial commit is pushed, THE CI_Workflow SHALL complete with a passing result.
5. IF the formatting check, the clippy run, the test suite, or the license-and-advisory check fails, THEN THE CI_Workflow SHALL report a failing result.
