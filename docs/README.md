# docs/

Project documentation.

- `tools.md`: human-readable tools inventory, generated from `tools/tools.toml`.
- `roadmap.md`: the planned spec sequence.
- `design/`: numbered decision records (`ADR-NNNN-*.md`).
- `testing/`: in-game checklist template and the test-save procedure.
  - [`testing/checklists/`](testing/checklists/README.md): versioned Checklist_Definition TOML files; `README.md` documents authoring and versioning.
  - [`testing/companion-accessibility-review.md`](testing/companion-accessibility-review.md): manual second-monitor keyboard and accessibility review for the Companion.
- `re-notes/`: reverse-engineering notes. Every fact is tagged Confirmed, Inferred, or Unknown with the game build and source. Never commit game binaries, unpacked game data, saves, Ghidra projects, or large decompiled listings.
