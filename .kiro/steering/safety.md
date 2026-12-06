---
inclusion: always
---

# Safety

Save games and the game installation are off-limits for writes unless the user has confirmed that exact action. Treat them as read-only by default, including from scripts, tests, and probes.

## Test saves

- All in-game testing uses a backed-up test save. Never experiment against a save the user cares about. `#[[file:docs/testing/test-save.md]]` is the single procedure: establish the test save, run `./dev backup-saves` before a session, and follow the Steam Cloud steps before restoring.
- The doctor is read-only against the game and saves: it opens files for reading only and writes only to `.iss/` in the repo. The guard hook (`save-game-guard`, implemented by `#[[file:tools/guard/path-guard.ps1]]`) asks before any tool call that touches the game folder, the saves folder, or the save-backup folder; do not bypass it.
- Backup and restore scripts must keep their safety contract: backups are verified by SHA-256 and never overwritten; restore requires the typed `RESTORE` confirmation and takes a fresh pre-restore backup first. Do not "simplify" either away.

## Confirmation before writes

Ask for and wait for explicit user confirmation before any command that writes, renames, or deletes under:

- the game installation (for example `D:\Steam\steamapps\common\No Man's Sky`), including deploying loaders, mods, or configs there;
- the saves folder (`%APPDATA%\HelloGames\NMS`) or a restored backup target;
- `%USERPROFILE%\NMS-Save-Backups` when the action is not the normal `backup-saves` flow.

Read-only inspection (listing, reading, hashing) does not need confirmation. The path guard's `ask` is a backstop, not a substitute for telling the user what will change and waiting.

## Never produce winhttp.dll

Never create, build, copy, download, or rename anything to `winhttp.dll`. A broken or export-less `Binaries\winhttp.dll` stops `NMS.exe` from starting, and another mod's loader may already own that name.

- `crates/iss-dll` outputs `iss_dll.dll`; keep that name invariant and keep its test asserting the configured library name is not `winhttp`.
- The artifact scan in `./dev check` and CI fails the build if any `winhttp.dll` appears under `target/`; do not remove or weaken it.
- Do not commit game binaries, unpacked game data, saves, Ghidra projects, dumps, or large decompiled listings. `#[[file:.gitignore]]` enforces the common cases; the RE-notes rules in `#[[file:docs/README.md]]` cover the rest.
