# Contributing to ISS

Thanks for your interest in ISS (Inventory Search and Sort). This project is
pre-alpha and not for players; contributions currently mean developer
environment, tooling, reverse-engineering groundwork, and documentation.

## Requirements

ISS requires [NMS.rs](https://github.com/skythebro/NMS.rs) as a separately
installed mod. ISS never bundles, replaces, modifies, or shares hooks with
NMS.rs.

Development targets Windows PC (Steam). The repository uses Git for Windows
(`git.exe`) as the only Git, from both Windows and WSL. Do not use Linux `git`
or a Linux Rust toolchain for this repository, and never change global or
system Git configuration.

## Developer setup

1. Install the toolchain (idempotent; installs only what is missing):

   ```powershell
   pwsh -NoProfile -File tools/install-devtools.ps1
   ```

   This installs and records the Rust MSVC toolchain, MSVC Build Tools,
   Python 3.13, cargo-deny, and the other tools listed in
   [docs/tools.md](docs/tools.md). Approve any User_Step it prints (for
   example a UAC prompt) when asked.

2. Run the environment doctor to confirm the setup and discover local paths:

   ```bash
   ./dev doctor
   ```

   The doctor is read-only against the game and saves. It writes discovered
   values to the git-ignored `.iss/local.toml` and a report to
   `.iss/doctor.json`.

3. Verify the workspace:

   ```bash
   ./dev check
   ```

## Running Windows tools

From WSL, `./dev <task> [args...]` is the single bridge to native Windows
tooling:

```text
./dev (bash shim) -> PowerShell 7 tools/dev.ps1 -> cargo/rustc, git.exe, gh.exe, py, ...
```

Use the task dispatcher for builds and checks instead of invoking tools by
hand:

| Command | Purpose |
|---------|---------|
| `./dev check` | Format check, clippy with warnings denied, workspace tests, `winhttp.dll` artifact scan |
| `./dev build` | Build the workspace (development profile); `-Dist` builds the distribution profile |
| `./dev test` | Run the Rust workspace tests |
| `./dev fmt` | Apply `cargo fmt --all` |
| `./dev deny` | Run the license and advisory check |
| `./dev ci` | The full local equivalent of CI |
| `./dev test-scripts` | Run the Pester 5 script tests |

Every path is quoted; the repository path contains spaces and the game folder
(`No Man's Sky`) contains an apostrophe.

## Tests

- Pure logic lives in `crates/iss-logic` with `proptest` property tests plus
  `#[test]` unit tests. I/O wrappers have fixture integration tests.
- PowerShell scripts have Pester 5 tests under `tools/tests/`. Tests use
  temporary folders only: never the real game installation, the real saves
  folder, or a real save backup.
- Run Rust tests with `./dev test` and script tests with `./dev test-scripts`.
  `./dev check` runs the fast checks.

## Test-save rule

All in-game testing uses a backed-up test save. Never experiment against a
save you care about.

1. Establish a dedicated test save following
   [docs/testing/test-save.md](docs/testing/test-save.md).
2. Before a session, back up the saves:

   ```bash
   ./dev backup-saves
   ```

3. Follow the Steam Cloud steps in the test-save procedure before restoring,
   and restore only through `./dev restore-saves` with the typed `RESTORE`
   confirmation.

Ask for confirmation before any command that writes, renames, or deletes
under the game installation, the saves folder (`%APPDATA%\HelloGames\NMS`),
or `%USERPROFILE%\NMS-Save-Backups`.

## Safety rules

- Never create, copy, download, build, or rename anything to `winhttp.dll`.
  The crate output is `iss_dll.dll`, and the artifact scan in `./dev check`
  and CI fails the build if a `winhttp.dll` appears under `target/`.
- Never share or overlap NMS.rs hooks. Check whether NMS.rs already hooks or
  patches a game function before hooking it.
- Do not commit game binaries, unpacked game data, saves, Ghidra projects,
  memory dumps, or large decompiled listings.

## Commits

Run `./dev check` (and `./dev test-scripts` when scripts change) before
committing. Keep game data, saves, and generated output out of Git.
