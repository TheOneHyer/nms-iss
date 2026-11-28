# reference/

Read-only clones of reference projects (NMS.rs, NMS.py, Kismet23/nms-inventar-mods), kept so agents and developers can search them.

- Clones are read-only. Do not edit them.
- Clones are not committed. `.gitignore` excludes everything here except this file and `manifest.toml`.
- `.ignore` re-includes the clones for ripgrep-based search tools only.
- `manifest.toml` records each repository URL, license, and pinned commit. `./dev sync-reference` clones or updates each repository to that commit.
