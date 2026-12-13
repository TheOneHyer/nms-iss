---
inclusion: always
---

# Repository structure

Where each kind of file belongs. The authoritative per-directory descriptions are the READMEs in each top-level working directory (linked below); this file is the map, not a second copy.

```text
Cargo.toml  Cargo.lock  rust-toolchain.toml  deny.toml   # workspace, toolchain, license/advisory policy
.gitignore  .ignore  .gitattributes  .editorconfig       # ignore/search/line-ending rules
README.md  CONTRIBUTING.md  CHANGELOG.md  LICENSE  THIRD-PARTY-NOTICES
dev                                                     # bash shim → tools/dev.ps1
.vscode/                                                # extension recommendations, editor settings
.github/workflows/                                      # CI (windows-latest, runs tools/dev.ps1 ci)
.kiro/
  specs/<spec>/                                         # requirements.md, design.md, tasks.md
  steering/                                             # agent guidance (this folder)
  hooks/                                                # created with the IDE hook tool, not by hand
crates/
  iss-logic/                                            # pure, portable logic + proptests; no Windows/game deps
  iss-game/                                             # game-facing code, Windows-gated; hooks land here later
  iss-dll/                                              # cdylib + rlib, output iss_dll.dll (never winhttp.dll)
  iss-tools/                                            # iss-tools binary: doctor, scan-artifacts
  iss-companion/                                        # developer-only Probe Workbench (evolved Companion)
probes/                                                 # Python probe env + probe code (read-only by default)
  output/<session-id>/companion/<run-id>/               # Workbench Run_Records, pipeline/, screenshots/; git-ignored
tools/                                                  # PowerShell 7 scripts + Pester tests
  guard/                                                # path-guard hook script + shared test vectors
  tests/                                                # Pester 5 suites (temp folders only)
  tools.toml                                            # machine-readable tools inventory
docs/
  design/                                               # numbered ADRs (ADR-NNNN-*.md)
  testing/                                              # in-game checklist template + test-save procedure
    checklists/                                         # versioned Checklist_Definition TOML data
  re-notes/                                             # RE facts: tagged Confirmed/Inferred/Unknown
reference/                                              # read-only clones; only manifest.toml + README.md committed
.iss/                                                   # local.toml, doctor.json, workbench/ (state, staged build); git-ignored
```

## Placement rules

- Pure, testable logic (parsing, comparison, naming, classification) goes in `crates/iss-logic`; keep it free of Windows and game dependencies. Thin I/O wrappers and the `iss-tools` CLI go in `crates/iss-tools`. See `#[[file:crates/README.md]]`.
- The Probe Workbench (the evolved Companion) is developer-only and lives in `crates/iss-companion`; keep its pure logic in `iss-logic`. Its child-process launches belong only in `crates/iss-companion/src/platform/process_runner.rs`. Its state goes under `.iss/workbench/`, and its run evidence goes under `probes/output/<session-id>/companion/<run-id>/`. Checklist_Definitions are versioned TOML data in `docs/testing/checklists/`. See `#[[file:crates/README.md]]` and `#[[file:docs/testing/checklists/README.md]]`.
- Anything that touches the game process or its memory belongs in `crates/iss-game` or `crates/iss-dll`, and only behind `#[cfg(windows)]`.
- Windows automation (install, backup/restore, doctor wrapper, reference sync, probe-env setup) is PowerShell 7 in `tools/`; tests are Pester 5 in `tools/tests/` and use temp folders only. See `#[[file:tools/README.md]]`.
- Python exploration lives in `probes/` as read-only probes that write only to `probes/output/`. See `#[[file:probes/README.md]]`.
- Decisions and procedures are Markdown in `docs/` (ADRs in `docs/design/`, RE facts in `docs/re-notes/`, test procedures in `docs/testing/`). Do not duplicate version pins here; reference `#[[file:tools/tools.toml]]` and `#[[file:docs/tools.md]]`. See `#[[file:docs/README.md]]`.
- Cloned third-party source is read-only and untracked in `reference/`; only `reference/manifest.toml` and `reference/README.md` are committed. See `#[[file:reference/README.md]]`.
- Generated local state (`doctor.json`, `local.toml`, build output, the Workbench's state and staged build, venvs, probe output) stays git-ignored. `#[[file:.gitignore]]` and `#[[file:.ignore]]` define what is tracked versus searchable.
