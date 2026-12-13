# docs/

Project documentation.

- `tools.md`: human-readable tools inventory, generated from `tools/tools.toml`.
- `roadmap.md`: the planned spec sequence.
- `design/`: numbered decision records (`ADR-NNNN-*.md`). [ADR-0011](design/ADR-0011-probe-workbench-allowlisted-launches.md) records the Probe Workbench's allowlisted launches and the parts of `probe-session-companion` it supersedes.
- `testing/`: in-game checklist template, the probe session procedure, and the test-save procedure.
  - [`testing/checklists/`](testing/checklists/README.md): versioned Checklist_Definition TOML files; `README.md` documents authoring and versioning.
  - [`testing/companion-accessibility-review.md`](testing/companion-accessibility-review.md): manual second-monitor keyboard and accessibility review for the Probe Workbench, including its theme, scale, Log_Viewer, Screenshot_Tray, and pipeline checks.
- `re-notes/`: reverse-engineering notes. Every fact is tagged Confirmed, Inferred, or Unknown with the game build and source. Never commit game binaries, unpacked game data, saves, Ghidra projects, or large decompiled listings.
