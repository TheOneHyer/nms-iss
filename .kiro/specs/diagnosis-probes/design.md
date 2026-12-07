# Design Document: diagnosis-probes

## Overview

diagnosis-probes produces the build-specific facts that loader-and-skeleton, search-and-grid, and sort-and-organize need, and the tooling that makes those facts checkable. It follows ADR-0009 in three layers:

1. **Reference sources** (NMS.rs, NMS.py, Kismet23_mods at their pinned commits) give hypotheses and the NMS.rs ownership list.
2. **Static checks** on the installed `NMS.exe` resolve candidate and NMS.rs signatures and detect overlap, without running the game.
3. **Observe-only probe sessions** on the backed-up Test_Save confirm runtime behavior: layouts, reach, the native take path, scrolling, names, and entry-point call patterns.

Every result goes into the RE notes as a Fact_Entry, and the Notes_Linter checks those entries mechanically on every `./dev check`.

### Environment facts (2026-12-06)

| Item | Value | Source |
|------|-------|--------|
| Game_Build | `187408` (version resource) | `.iss/local.toml` |
| `nmspy` installed / newest on PyPI | `187080.0` / `187080.0` | `.iss/doctor.json`, PyPI JSON API |
| Build_Mismatch | yes | doctor warning |
| NMS.rs installed | no | `.iss/doctor.json` |
| NMS.rs pinned source target | `187408` | `reference/NMS.rs/rust/crates/nms-launcher/src/files.rs:15` |
| pyMHF | `0.2.5`, supports single-file mods and folder mods (`pymhf/main.py`) | probe venv |

### Key decisions

| Decision | Choice | Reason |
|----------|--------|--------|
| Probe hooks | Observe-only pyMHF hooks are allowed (new ADR-0010); memory writes and game function calls stay forbidden | Native takes, reach changes, and scrolling can only be seen when the game calls the function |
| NMS.rs during sessions | The Probe_Runner refuses to start when an NMS.rs loader, ASI loader, or `winhttp.dll` is present | Two hooking frameworks never detour the same process; this is also why probes may observe NMS.rs-owned functions |
| Build_Mismatch | Per-hook gate instead of a blanket stop: opt-in flag, unique-signature check, signature-equality check, and mismatch evidence capped at Inferred unless independently cross-checked | No `nmspy` 187408 release exists; static checks on the real binary are stronger than a version label |
| Where logic lives | All parsing, matching, overlap, linting, coverage, and log validation in `iss-logic`; I/O in `iss-tools`; Python probe core in pure stdlib | Matches the repo's pure-logic/property-test rule; Python core is testable without the game |
| Python tests | stdlib `unittest` in the probe venv via `./dev test-probes` | No new tool in `tools/tools.toml` |
| Signature search | Anchor on the longest concrete byte run using `memchr::memmem`, then verify wildcards | `NMS.exe` is large; a naive scan of ~150 patterns is too slow. `memchr` is MIT/Unlicense, which `deny.toml` allows through MIT |
| Catalog format | TOML in `docs/re-notes/data/` | Machine-readable, reviewable diffs, matches `tools/tools.toml` |
| RE notes parsing | Line-based parser of the existing Markdown entry format; no Markdown library | The format is simple and fixed by `conventions.md`; the parser must accept `inferred-baseline.md` unchanged |
| Loading relationship | Source review only (Requirement 18) | No probe can answer it; the pinned NMS.rs source shows no loader for third-party DLLs, so a blocker is the likely outcome |

## Architecture

```mermaid
flowchart LR
    subgraph Repo["Repository (committed)"]
        QC["diagnosis-questions.md"]
        NOTES["RE notes *.md"]
        SIG["data/signatures.toml"]
        OWN["data/nmsrs-ownership.toml"]
        LIB["probes/iss_probe/ (Probe_Library)"]
        TOP["probes/topics/*.py (Probes)"]
    end
    subgraph Rust["iss-tools (Rust)"]
        LINT["re-lint"]
        SCAN["sigscan"]
        PCHK["probe-check"]
    end
    subgraph Local["Git-ignored local state"]
        LC[".iss/local.toml"]
        DR[".iss/doctor.json"]
        SR[".iss/sigscan.json"]
        OUT["probes/output/&lt;session-id&gt;/"]
    end
    EXE["NMS.exe (read-only)"]
    RUN["tools/probe-run.ps1 (Probe_Runner)"]
    GAME["NMS process + pyMHF + probes"]

    QC --> LINT
    NOTES --> LINT
    LC --> LINT
    SIG --> SCAN
    OWN --> SCAN
    EXE --> SCAN
    LC --> SCAN
    SCAN --> SR
    RUN -->|doctor| DR
    RUN -->|sigscan| SR
    RUN -->|backup-saves| BK["NMS-Save-Backups"]
    RUN -->|session.json + stubs| OUT
    RUN -.->|USER STEP: pymhf run| GAME
    LIB --> GAME
    TOP --> GAME
    GAME -->|session.jsonl| OUT
    OUT --> PCHK
    PCHK -.->|evidence| NOTES
```

### Diagnosis workflow

```mermaid
sequenceDiagram
    participant A as Agent
    participant U as User
    participant R as Probe_Runner
    participant G as NMS + probes
    A->>A: catalog signatures, sigscan, record static facts
    A->>R: probe-run -DryRun (preconditions only)
    R-->>A: plan, eligible hooks, USER STEP line
    A->>U: session checklist (docs/testing/probe-sessions.md)
    U->>R: probe-run <probes> [-AllowBuildMismatch]
    R->>R: doctor, sigscan, backup-saves, write session.json + stubs
    R->>G: pymhf run (game starts)
    U->>G: scripted in-game actions + marker hotkey
    G-->>A: probes/output/<id>/session.jsonl
    A->>A: probe-check, write Fact_Entries, re-lint --coverage
```

## Components and Interfaces

### 1. `iss-logic` modules (pure, property-tested)

New modules. `iss-logic` gains `serde`, `serde_json`, `toml`, and `memchr` as regular dependencies (all portable, no Windows code).

| Module | Responsibility | Key items |
|--------|----------------|-----------|
| `re_notes` | Parse RE notes Markdown into `FactEntry` values; lint rules; staleness | `parse_notes(file: &str, text: &str) -> Vec<FactEntry>`, `lint(entries, &QuestionCatalog, installed_build: Option<u32>) -> LintReport` |
| `question_catalog` | Parse the catalog table | `parse_catalog(text) -> Result<QuestionCatalog, Vec<CatalogError>>` |
| `coverage` | Strongest tag per question and blocker rule | `coverage(entries, catalog, build) -> Vec<QuestionCoverage>`, `is_blocker(strongest, minimum) -> bool` |
| `signature` | Pattern parsing, matching, resolution | `Pattern::parse(&str) -> Result<Pattern, PatternError>`, `Pattern::to_string`, `find_all(&Pattern, &[u8]) -> Vec<usize>`, `classify(count) -> MatchStatus`, `resolve(rule, match_rva, image) -> Resolution` |
| `pe_image` | Section table view for RVA mapping (extends `pe.rs` usage of `object`) | `ImageView::parse(&[u8]) -> Result<ImageView, PeError>`, `executable_sections()`, `rva_of(file_offset)`, `contains_rva(rva)` |
| `overlap` | Interval and name overlap | `find_overlaps(candidates: &[ResolvedRange], owned: &[ResolvedRange]) -> Vec<Overlap>` |
| `catalogs` | Typed TOML models for both catalogs | `SignatureCatalog`, `OwnershipCatalog`, `parse_*`, `to_toml_*` |
| `session_log` | Session_Log record model, validation, summary | `validate_log(text) -> LogReport`, `summarize(records) -> LogSummary` |

#### RE notes parsing rules

- An entry starts at a line beginning `### ` outside a fenced code block and ends at the next `#`-heading at level 2 or 3 or end of file.
- A field is a line at column 0 matching `- <Name>: <value>` where `<Name>` is a known field (`Tag`, `Game_Build`, `Source`, `Date`, `Value`, `Evidence`, `Notes`, `Question`, `Method`, `Cross_Check`). Following lines that are indented or are not a new field, `History:`, or a heading belong to the current field. This keeps the multi-line tables in `inferred-baseline.md` inside `Value`.
- `History:` starts the history list; each later `- ` line is one history line.
- Unknown `- Name:` lines are kept as text of the previous field, so existing prose bullets do not break parsing.
- Excluded files: `conventions.md`, `diagnosis-questions.md`, `diagnosis-summary.md`.

#### Lint rules (errors unless marked)

| Rule | Condition |
|------|-----------|
| `missing-field` | Tag, Game_Build, Source, Date, or a non-empty History is absent |
| `bad-tag` | Tag not in {Confirmed, Inferred, Unknown} |
| `bad-date` | Date not a valid `YYYY-MM-DD` Gregorian date |
| `bad-build` | Game_Build not all ASCII digits (no sign, at least one digit) and not `Unknown` |
| `confirmed-no-repro` | Tag Confirmed and Evidence lacks a reproduction marker (`reproduce` / `Reproduce`, as in the conventions template) |
| `unknown-value` | Tag Unknown and (Value ≠ `Unknown` or Notes absent) |
| `unknown-question` | a `Question` id not in the catalog |
| `bad-method` | Method present and not in {reference, static-scan, ghidra, x64dbg, probe} |
| `probe-citation` | Method `probe` and Evidence or Source lacks a `probes/output/…/session.jsonl` path, a Game_Build, or an `nmspy` version |
| `layout-cross-check` | Tag Confirmed, answers a `layout` question, no `Cross_Check` |
| `stale-confirmed` (warning) | Tag Confirmed and Game_Build ≠ installed build |

Exit status: `1` when any error, else `0`.

#### Signature patterns

- Tokens are separated by ASCII whitespace (NMS.rs uses `\` line continuations that leave runs of spaces). A token is two hex digits, `?`, or `??`.
- A pattern must have at least one token and at least one concrete byte, and at most 512 tokens (the longest NMS.rs pattern is under 300). This bound keeps catalogs to signatures, not binary excerpts (Requirement 4.5).
- `to_string` renders `XX` uppercase and `??` for wildcards, so `parse(to_string(p)) == p`.
- Matching: choose the longest concrete run as the anchor, search it with `memmem::Finder`, and verify the full pattern at each anchor hit. The naive scan is the test reference.
- Classification: `0 → missing`, `1 → unique`, `n>1 → ambiguous(n)`.

#### Resolution rules

```toml
rule = { kind = "direct", offset = 0 }              # target = match + offset
rule = { kind = "rip", operand = 1, next = 5 }      # target = match + next + rel32(at match + operand)
```

`rip` covers `E8`/`E9` calls and jumps and RIP-relative data references. A target RVA outside every section's virtual range (and outside `SizeOfImage`) is `invalid-target`.

#### Overlap

- An ISS candidate range is `[target, target + detour_len)`, with a default `detour_len` of 16 bytes, more than the longest x64 detour prologue that MinHook-style hooks rewrite.
- An NMS.rs hook range is `[target, target + 16)`. An NMS.rs patch range is `[match + at, match + at + len)` using the patch length from NMS.rs.
- Two half-open ranges overlap if and only if `a.start < b.end && b.start < a.end`.
- A name overlap exists when the `function` fields are equal after trimming and case-folding. Name overlap does not need resolution.

### 2. `iss-tools` commands

| Command | Arguments | Output | Exit |
|---------|-----------|--------|------|
| `re-lint` | `--notes docs/re-notes`, `--local .iss/local.toml`, `--coverage`, `--build <n>` | text report; coverage table with `--coverage` | 0 / 1 |
| `sigscan` | `--exe <path>` (else `game_dir` from Local_Config + `Binaries\NMS.exe`), `--signatures`, `--ownership`, `--out .iss/sigscan.json`, `--format text\|json` | Scan_Report + text summary | 0 when scan completes; 1 on bad PE / bad catalog |
| `probe-check` | `<session.jsonl>`, `--format text\|json` | summary | 0 / 1 |

`sigscan` opens the file with `File::open` (read-only) and reads it into memory once. It never takes a write handle on any path. When `--exe` is given without a Local_Config build, the report records `game_build = "Unknown"`.

### 3. Catalogs (`docs/re-notes/data/`)

`signatures.toml` contains ISS candidates and every function a Probe hooks, including the `nmspy` internal hooks. Each entry that a Probe hooks through `nmspy` carries the exact `nmspy` pattern, so the Probe_Library can check that the pattern equals the one pyMHF will scan.

`nmsrs-ownership.toml` contains every `SigUse::Hook` signature, every `CodePatch`, and the `Locate` signatures that NMS.rs comments describe as runtime patch heads (`DEPOSIT_PATCH`, `NOTIFY_PATCH`, `FILTER`, and others), with their patch lengths. Runtime caves with no signature have an empty `pattern`.

### 4. Probe_Library (`probes/iss_probe/`)

```text
probes/
  iss_probe/
    __init__.py
    core.py        # pure stdlib: SessionWriter, RateLimiter, path guard, records
    hooks.py       # pure stdlib: observe() wrapper, HookRegistry, eligibility
    memory.py      # safe reads; VirtualQuery via ctypes kernel32, injectable
    session.py     # load session.json, bind session dir
    adapter.py     # pyMHF/nmspy glue: ProbeMod base class, marker hotkey
  topics/
    inventory_layout.py  reach_watch.py  take_trace.py
    picker_scroll.py     item_names.py   entry_points.py
  tests/
    test_core.py  test_hooks.py  test_memory.py  test_session.py  test_forbidden_api.py
```

`probes/` keeps no `.py` file at its top level, so the existing pyMHF `mod_dir = probes` setting cannot load probes by accident.

#### `core.py`

- `SessionWriter(session_dir, header)`: opens `session.jsonl` in exclusive-create mode (`"x"`), writes the header, and assigns increasing `seq` values. It calls `flush()` and `os.fsync()` after each record and is thread-safe through a lock.
- `write_artifact(rel_path, data)`: resolves `session_dir / rel_path` with `Path.resolve()` and refuses any path outside `session_dir`, recording an `error` record when it does.
- `RateLimiter(limit_per_s, clock)`: a per-hook, per-second window. When a new window starts, it emits a `dropped` record for the previous window if any records were dropped.

#### `hooks.py`

```python
def observe(catalog_id: str):
    """Decorator for probe hook bodies. The wrapped function always returns None,
    so pyMHF keeps the original arguments and return value."""
```

- The wrapper keeps the body's signature with `functools.wraps`, because pyMHF passes `_result_` by parameter name.
- The wrapper catches every `BaseException` except `SystemExit` and `KeyboardInterrupt`. It records an `exception` record with the traceback, sets the hook's `disabled` flag, and returns `None`.
- `HookRegistry.eligible(catalog_id, nmspy_pattern) -> (bool, reason)` reads the session's eligibility table. A hook is eligible when the catalog entry is `unique`, its target is valid, and `normalize(catalog.pattern) == normalize(nmspy_pattern)`. Overlap findings never block a probe hook. They are recorded as `overlap` records when the hook installs.

#### `adapter.py`

`ProbeMod(Mod)` is the base class of every topic probe.

- `__init_subclass__` shadows every pyMHF function-hook attribute whose `observe` catalog id is not eligible with `None`, so pyMHF never installs it. It records a `skipped-hook` record with the reason.
- Each hook is registered once per class, and the registry rejects duplicates.
- It registers one marker hotkey (default `F8`) that writes a `marker` record with an increasing number. The user presses it before each scripted action.
- It exposes `game_thread_id`, the native thread id first seen in the `nmspy` `MAIN_LOOP` callback, so probes can tag records `on_game_thread`.

#### `memory.py`

- `readable(addr, size, query=virtual_query) -> bool`: true only when every page of the range is `MEM_COMMIT` and its protection is not `PAGE_NOACCESS` or `PAGE_GUARD`. It is evaluated across region boundaries.
- `read_bytes(addr, size) -> bytes | ReadFailure` calls `ctypes.string_at` only after `readable` succeeds.
- `read_vector_len(begin, end, elem_size, bound)` returns an anomaly for a negative length, a non-multiple of `elem_size`, or a length above `bound`.
- `layout_record(...)` adds `"layout_unverified": true` when the session header has a Build_Mismatch.

The module imports only `ctypes` with `kernel32.VirtualQuery`, a Windows API rather than a game function. A unittest scans the `iss_probe` sources and fails on `memmove`, `WriteProcessMemory`, `VirtualProtect`, `ctypes.memset`, or `from_address` combined with an assignment. This is how Requirement 8.8 is enforced.

### 5. Topic probes

Each probe declares its hooks with catalog ids and writes typed records. Each probe has a session script in `docs/testing/probe-sessions.md`: the actions to take, when to press the marker, and what to compare on screen for Cross_Check.

| Probe | Hooks / triggers | Records | Answers |
|-------|------------------|---------|---------|
| `inventory_layout` | Hotkey snapshot; `nmspy` `player_state` singleton | Store headers (width, height, capacity, stack group, class, name), element arrays, valid-slot bits, special slots for each `mInventories` index and the ship and vehicle arrays | Req 12 |
| `reach_watch` | Observe the game's container-list functions (NMS.rs `CHOICES`, `ObjectChests`, the reachable helper) and `MAIN_LOOP` sampling at 2 Hz of player location state | Container kinds the game lists, with timestamps, the thread, and markers for base, freighter, and ship transitions | Req 13 |
| `take_trace` | `cGcInventoryStore::Add` and `Remove`, NMS.rs `TAKE` (`InventoryTakeKind`), and `QuickTransferToTarget`, before and after | Ordered call trace with thread, store index (resolved by address against the player-state arrays), and amounts before and after | Req 14 |
| `picker_scroll` | `DoInventorySlots` before hook (reads `lfScrollOffset`), picker popup functions | Scroll offset changes, popup `+0x14D18` value on change, markers for wheel and controller input | Req 15 |
| `item_names` | Hotkey snapshot of the product, substance, and technology tables; observe the game's text-lookup function after it runs | id→definition fields, observed id→display-string pairs, container custom names | Req 16 |
| `entry_points` | Candidate per-frame and inventory-page functions from the catalog | Per-second call counts per hook and thread id (aggregated, not per call) | Req 17 |

### 6. Probe_Runner (`tools/probe-run.ps1`, `tools/lib/ProbeRun.psm1`)

```text
probe-run.ps1 -Probes <name[]> [-AllowBuildMismatch] [-DryRun]
```

The precondition order follows Requirement 10. Every external result goes through an injectable scriptblock: doctor, sigscan, the process list, backup, and the pymhf launch. This lets Pester drive each gate.

1. Run `iss-tools doctor`, then read `.iss/local.toml` and `.iss/doctor.json`.
2. Stop if the build is `Unknown`, if NMS.rs, an ASI loader, or `winhttp.dll` is detected, or if there is an unapproved Build_Mismatch.
3. Run `iss-tools sigscan`. Stop if any `nmspy_internal` entry is not `unique` with a valid target.
4. Stop if an `NMS.exe` process exists.
5. Stop if a named probe has no `probes/topics/<name>.py`.
6. Run `backup-saves`, except under `-DryRun`. Stop on a non-zero exit and capture the backup directory.
7. Create `probes/output/<yyyyMMddTHHmmssZ>-<4 hex>/`. Write `session.json` with the header fields, the eligibility table from the Scan_Report, and the probe list. Write `mods/<name>.py` stubs:

   ```python
   import sys; sys.path.insert(0, r"<repo>\probes")
   from iss_probe.session import bind_session; bind_session(r"<session dir>")
   from topics.inventory_layout import InventoryLayoutProbe
   class InventoryLayout(InventoryLayoutProbe): pass
   ```

   Also write `mods/pymhf.toml` with `[pymhf] mod_dir = "{CURR_DIR}"` so `pymhf run <mods folder>` treats it as a mod folder and loads the stubs (task 9.1). It also sets `[pymhf.logging] shown = false` with `log_dir` set to the session directory, so logs stay in the git-ignored `probes/output/` tree and no log console window opens, and `[pymhf.gui] shown = false`, so pyMHF's GUI cannot take focus from NMS (pyMHF only calls hotkeys while NMS is foreground).

8. Print the backup directory, session directory, Test_Save marker reminder, and Build_Mismatch state. Then print `USER STEP:` with the exact `pymhf run` command for the session `mods` folder, which the user runs. Under `-DryRun`, print the plan and stop before step 6 writes anything.

   The runner does not launch the game itself. It prints the command, which keeps the agent rule (Requirement 10.14) structural.

Exit codes: 0 = ready (USER STEP printed), 1 = precondition failed, 2 = user step required.

**Open item, verified in task 9.1 (pyMHF 0.2.5, 2026-12-06):** the stub approach works, with one correction to the static-discovery assumption. `_mod_infos_from_file` returned `[]` for a generated stub `from base_mod import BaseProbe; class StubProbe(BaseProbe): pass` where `BaseProbe` subclasses `Mod`: `get_mod_infos` (`pymhf/core/importing.py`) only matches a class base whose name was imported directly as `Mod` from `pymhf` or `pymhf.core.mod_loader`, and it does not follow an imported subclass chain. That does not block loading. `load_mod_folder` (`pymhf/core/mod_loader.py`) uses `_mod_infos_from_file` only to skip disabled mods, and an empty result means the file is imported normally. After import, `_is_mod_predicate` found exactly `['StubProbe']`: `inspect.getmodule(StubProbe)` is the stub module, while the imported `BaseProbe` fails the same module check. `mod_manager.load_mod` registered the stub. `pymhf run <folder>` requires a `pymhf.toml` or `pyproject.toml` in the folder (CLI in `pymhf/__init__.py`). For a mod folder, `load_module` passes the folder basename as `plugin_name`, so `run_module` (`pymhf/main.py`) keeps the LIBRARY load type and `pymhf/injected.py` loads `mod_dir` from the merged config, canonicalized against the session folder. The session `mods` folder therefore needs a generated `pymhf.toml` with `[pymhf] mod_dir = "{CURR_DIR}"`; then `load_mod_folder` loads every `.py` directly in it (and, with `deep_search=True`, `.py` files in immediate subfolders). Without `mod_dir`, no mods load. No single-file fallback is needed; keep the per-probe stubs, and note that the `disabled_mods` skip cannot see them.

### 7. Dev_Tasks changes (`tools/dev.ps1`)

| Task | Action |
|------|--------|
| `check` | existing steps, then `iss-tools re-lint` |
| `re-lint [args]` | `cargo run -q -p iss-tools -- re-lint` |
| `sigscan [args]` | `cargo run -q -p iss-tools -- sigscan` |
| `probe-check [args]` | `cargo run -q -p iss-tools -- probe-check` |
| `probe-run [args]` | `tools/probe-run.ps1` in a child pwsh |
| `test-probes` | `probes\.venv\Scripts\python.exe -m unittest discover -s probes\tests -t probes -v`; exit code passed through; exit 4 with a message when the venv is missing |
| `ci` | existing steps; run `probe-env` when `probes\.venv` is missing; then `test-probes` |

### 8. Documents

| File | Content |
|------|---------|
| `docs/design/ADR-0010-observe-only-probe-hooks.md` | The decision of Requirement 6, including the `nmspy` internal hooks: `cTkFSM::StateChange` and `cTkFSMState::StateChange` (after; capture singletons and state ids), `cGcApplication::Update` (before and after; drive `MAIN_LOOP` callbacks), `cGcTextChatInput::ParseTextForCommands` and `cGcTextChatManager::Say` (before; chat commands, none registered by probes) |
| `docs/re-notes/conventions.md` | New `Question`, `Method`, and `Cross_Check` fields, the probe citation rule, and the Build_Mismatch rule |
| `docs/re-notes/diagnosis-questions.md` | Question_Catalog |
| Topic notes | `inventory-layout.md`, `storage-reach.md`, `item-taking.md`, `picker-scroll.md`, `item-identity.md`, `entry-points.md`, `loading-relationship.md`, `nmsrs-ownership.md` |
| `docs/re-notes/diagnosis-summary.md` | Readiness_Summary |
| `docs/testing/probe-sessions.md` | Per-probe session scripts, using the existing test-save procedure |
| Steering | `probe-conventions.md`, `game-update-procedure.md`, `testing.md`, `tech.md` updates (Requirement 6) |
| `docs/roadmap.md` | Status update at completion |

## Data Models

### Question_Catalog row

```markdown
| ID | Topic | Question | Needed by | Method |
|----|-------|----------|-----------|--------|
| DQ-01 | layout | Where is mInventories in cGcPlayerState on this build, and what is its stride? | search-and-grid:Confirmed, sort-and-organize:Confirmed | static-scan, probe |
```

- `Topic` ∈ {`layout`, `reach`, `taking`, `picker`, `item-names`, `entry-points`, `loading`, `ownership`}.
- `Needed by` is a comma list of `<spec>:<Confidence_Tag>`.
- `Method` is a comma list of the methods allowed by Requirement 2.2.

### Fact_Entry additions

```markdown
- Question: DQ-01, DQ-02
- Method: probe
- Cross_Check: exosuit cargo shows 48 slots in the inventory UI; miCapacity read 48 (marker 3)
```

### `signatures.toml`

```toml
schema = 1

[[entry]]
id = "nmspy.cGcInventoryStore.Add"
function = "cGcInventoryStore::Add"
pattern = "48 89 5C 24 ? 48 89 74 24 ? 55 57 41 56 48 8D 6C 24 ? 48 81 EC ? ? ? ? 41 0F 10 00"
rule = { kind = "direct", offset = 0 }
detour_len = 16
questions = ["DQ-20"]
nmspy_internal = false
source = "probes/.venv/Lib/site-packages/nmspy/data/types.py @ nmspy 187080.0"
source_build = "187080"
date = "2026-12-06"
```

### `nmsrs-ownership.toml`

```toml
schema = 1
nmsrs_commit = "9ebeada9bb78a0d370714909fef8481f113e3e80"

[[entry]]
owner = "QuickTransferAll"
name = "ADD"
function = "cGcInventoryStore::Add"
kind = "hook"            # hook | patch
pattern = "48 89 5C 24 ? ..."
rule = { kind = "direct", offset = 0 }
len = 16
source = "reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:9"
note = ""
```

### Scan_Report (`.iss/sigscan.json`)

```json
{
  "schema": 1,
  "generated_at": "2026-12-06T15:00:00Z",
  "game_build": "187408",
  "exe": "D:\\Steam\\steamapps\\common\\No Man's Sky\\Binaries\\NMS.exe",
  "exe_sha256": "…",
  "signatures": [
    { "id": "nmspy.cGcInventoryStore.Add", "status": "unique", "match_rva": "0x1234", "target_rva": "0x1234", "count": 1 }
  ],
  "ownership": [
    { "owner": "QuickTransferAll", "name": "ADD", "status": "unique", "range": ["0x1234", "0x1244"] }
  ],
  "overlaps": [
    { "signature": "nmspy.cGcInventoryStore.Add", "owner": "QuickTransferAll", "name": "ADD", "reason": "range" }
  ],
  "unresolved_sites": [ { "owner": "SmallerInventorySlots", "name": "filter cave", "note": "overlap check does not cover this site" } ],
  "errors": []
}
```

Status ∈ {`unique`, `ambiguous`, `missing`, `invalid-target`, `unresolved-site`}. `reason` ∈ {`range`, `name`}.

### `session.json` and Session_Log

`session.json` (written by the Probe_Runner, read by `bind_session`):

```json
{ "schema": 1, "session_id": "20261206T150000Z-3fa2", "game_build": "187408",
  "nmspy": "187080.0", "pymhf": "0.2.5", "build_mismatch": true,
  "probes": ["take_trace"], "backup_dir": "C:\\Users\\theon\\NMS-Save-Backups\\NMS-…",
  "eligibility": { "nmspy.cGcInventoryStore.Add": { "status": "unique", "target_valid": true, "pattern": "48 89 …", "overlaps": ["QuickTransferAll/ADD"] } } }
```

`session.jsonl` records (one JSON object per line):

| kind | Required fields (besides `seq`, `t`, `probe`, `kind`) |
|------|------------------------------------------------------|
| `header` (first, `seq` 0, `probe` = `"session"`) | `schema`, `session_id`, `game_build`, `nmspy`, `pymhf`, `build_mismatch`, `probes`, `started_at` |
| `observation` | `data` (object); optional `layout_unverified`, `thread`, `on_game_thread`, `marker` |
| `marker` | `data.number` |
| `anomaly` | `data.reason` |
| `error` | `data.message` |
| `exception` | `data.hook`, `data.traceback` |
| `skipped-hook` | `data.hook`, `data.reason` |
| `overlap` | `data.hook`, `data.owners` |
| `dropped` | `data.hook`, `data.count`, `data.window` |
| `close` (last) | `ended_at`, `observation_count` |

`t` is an RFC 3339 UTC timestamp. `seq` is a strictly increasing integer starting at 0.

## Error Handling

| Situation | Behavior |
|-----------|----------|
| Malformed RE note entry | `re-lint` error naming the file, title, and rule; `./dev check` fails |
| `inferred-baseline.md` fails new rules | Treated as a bug in the parser or rules (Requirement 2.8), not fixed by editing the baseline |
| Local_Config missing (CI) | `re-lint` skips the staleness warnings; `--coverage` needs `--build` and otherwise exits 1 with a message |
| Invalid pattern in a catalog | `sigscan` exits 1 naming the catalog file and entry id; no partial report is written |
| Missing or invalid PE | `sigscan` exits 1 naming the path |
| Ambiguous or missing signature | Reported; exit 0; the Probe_Library skips hooks that depend on it |
| `nmspy` internal hook not unique | The Probe_Runner refuses the session (exit 1) |
| Hook body exception | Contained, recorded, and the hook body disabled; the original function keeps running |
| Unreadable memory or implausible length | `ReadFailure` or `anomaly` record; no dereference |
| Game crash mid-session | Earlier records stay readable (fsync per record); `probe-check` reports `truncated` with the last `seq` |
| Backup fails | The Probe_Runner stops before writing session files |
| Output path escapes the session dir | Write refused and an `error` record written |
| No supported NMS.rs loading route | Unknown Fact_Entry, plus a blocker in the Readiness_Summary that bars the ASI-loader route (Requirements 18.4 to 18.6) |

## Testing Strategy

- **Property tests** (`proptest`, at least 256 cases each, in `crates/iss-logic/tests/*_props.rs`) cover the 15 properties below. They are tagged `// Feature: diagnosis-probes, Property N: <title>` and annotated with `/// **Validates: Requirements …**`.
- **Unit tests** (`#[test]`): the real `inferred-baseline.md` lints with zero errors; the real question catalog parses and covers all eight topics; a parse of NMS.rs's own sig tables, when `reference/` is present, matches the Ownership_Catalog hook and patch counts (skipped with a message when the clone is absent, as on CI); and exclusion of the three non-entry files.
- **Integration tests** (`crates/iss-tools/tests/`): `sigscan` on generated 64-bit PE fixtures written to `tempfile` directories, covering unique, ambiguous, missing, invalid-target, overlap, a bad PE, a 32-bit PE, and a bad catalog; `re-lint` on fixture note trees; `probe-check` on fixture logs. No test reads the Installed_Binary.
- **Probe_Test_Suite** (`unittest`, `./dev test-probes`): the output path guard (table of `..`, absolute, and sibling-prefix paths); exclusive-create of the session directory; header fields; flush visibility; closing record; observe-wrapper returning `None` for any body result; exception containment and disable; rate limiter with an injected clock; eligibility table (unique, ambiguous, missing, invalid target, pattern mismatch, overlap recorded but allowed); install-once; `readable` with an injected `query`; length bounds; the layout-unverified flag; and the forbidden-API source scan. Tests import only `core`, `hooks`, `memory`, and `session`, never `adapter`, so pyMHF and `nmspy` code paths that touch the game are not exercised.
- **Pester** (`tools/tests/probe-run.Tests.ps1`): table-driven gates for Requirement 10 with injected doctor, sigscan, process, backup, and launch results; stub and `session.json` contents; `-DryRun` writing nothing; and the `USER STEP` line. All paths are under `TestDrive:`. The existing real-saves rejection guard is kept. `dev-bridge.Tests.ps1` gains dispatch cases for the new tasks and for `check` running `re-lint`.
- **Manual sessions** follow `docs/testing/probe-sessions.md` on the backed-up Test_Save, with a `checklist-template.md` record per session. They are not part of automated suites.

## Correctness Properties

*A property is a characteristic or behavior that should hold true across all valid executions of a system: a formal statement about what the system should do. Properties connect human-readable specifications to machine-verifiable correctness guarantees.*

### Property 1: Question catalog parse round trip and uniqueness

*For any* generated list of catalog rows with valid topics and methods, rendering them as the catalog table and parsing the result yields the same rows. *For any* such list in which an identifier repeats, or a topic or method is outside the allowed sets, parsing reports an error that names the offending identifier.

**Validates: Requirements 1.1, 1.4**

### Property 2: Fact entry Markdown round trip

*For any* generated list of Fact_Entries (including multi-line indented Value fields, tables, and history lines), rendering them in the conventions format and parsing the text yields entries with the same titles, field names, field values, and history lines.

**Validates: Requirements 3.1**

### Property 3: Required-field mutation is reported exactly

*For any* valid generated Fact_Entry and *any* one of Tag, Game_Build, Source, Date, or History, removing that field produces exactly one `missing-field` error that names the file, the entry title, and that field.

**Validates: Requirements 3.2, 3.8**

### Property 4: Field validators match their definitions

*For any* string, the tag validator accepts it if and only if it is one of Confirmed, Inferred, or Unknown. The date validator accepts it if and only if it is `YYYY-MM-DD` naming a real Gregorian date, compared with an independent days-in-month model. The build validator accepts it if and only if it is `Unknown` or a non-empty string of ASCII digits. Each rejection names the file and entry title.

**Validates: Requirements 3.3, 3.4, 3.5**

### Property 5: Rule errors equal the reference predicates

*For any* generated Fact_Entry and catalog, the set of `confirmed-no-repro`, `unknown-value`, `unknown-question`, `probe-citation`, and `layout-cross-check` errors the linter reports equals the set computed by an independent predicate per rule over the same entry.

**Validates: Requirements 3.6, 3.7, 3.9, 3.10, 3.11, 12.7, 12.8**

### Property 6: Exit status and staleness warnings

*For any* generated set of entries and installed build, the linter's exit status is non-zero if and only if its error list is non-empty. Its `stale-confirmed` warnings are exactly the Confirmed entries whose Game_Build differs from the installed build, and none are reported when no installed build is known.

**Validates: Requirements 3.12, 3.14, 3.15**

### Property 7: Coverage equals the strongest tag, and blockers follow rank

*For any* catalog, entry set, and build, each question's coverage equals the maximum rank (Confirmed > Inferred > Unknown) among entries for that build that list the question, or `Unanswered` when there are none. Adding an entry never lowers any question's coverage. A question is a blocker for a spec if and only if its coverage rank is below the spec's minimum rank, with `Unanswered` ranking lowest.

**Validates: Requirements 3.13, 20.2**

### Property 8: Catalog TOML round trip

*For any* generated Signature_Catalog or Ownership_Catalog, serializing it to TOML and parsing the result yields an equal catalog.

**Validates: Requirements 4.1, 4.2**

### Property 9: Pattern parse round trip and rejection

*For any* generated pattern (tokens of hex bytes and wildcards with at least one concrete byte), `parse(to_string(p)) == p`, and parsing accepts `?` and `??` and any whitespace separation alike. *For any* string containing a token that is not two hex digits, `?`, or `??`, or that has no concrete byte, parsing returns an error.

**Validates: Requirements 5.13**

### Property 10: Matcher equals the naive reference

*For any* byte buffer and pattern, `find_all` returns exactly the offsets returned by a naive full scan, in ascending order, and `classify` of the count is `missing` for 0, `unique` for 1, and `ambiguous(n)` for n > 1.

**Validates: Requirements 5.3, 5.5, 5.6**

### Property 11: Planted signatures resolve to their computed target

*For any* random buffer from which a pattern's matches have been removed, planting the pattern once at offset `o` yields `unique` at `o`. For a `rip` rule with operand `k`, next `n`, and planted displacement `d`, the target is `o + n + d`. The result is `invalid-target` if and only if that target lies outside the image's mapped ranges.

**Validates: Requirements 5.4, 5.7**

### Property 12: Overlap equals interval intersection or name equality

*For any* sets of candidate and owned ranges with function names, `find_overlaps` reports a pair if and only if their half-open ranges intersect (`a.start < b.end && b.start < a.end`) or their case-folded function names are equal. Name pairs are reported even when either side is unresolved.

**Validates: Requirements 5.8, 5.9**

### Property 13: Session log round trip

*For any* generated valid session (a header, observation records of every kind, and a closing record), serializing it to JSON Lines and validating the text yields no errors and records equal to the generated ones.

**Validates: Requirements 7.2, 7.3, 11.1**

### Property 14: Session log corruption is located

*For any* generated valid session log: replacing line k with invalid JSON, or removing a required field from line k, yields an error at line k. Making `seq` non-increasing first at line k yields an out-of-order error at line k. Removing the closing record yields `truncated` with the last remaining `seq`.

**Validates: Requirements 11.2, 11.3, 11.4**

### Property 15: Summary counts equal a fold over records

*For any* generated valid session log, the summary's counts by probe and kind, and its counts of errors, anomalies, layout-unverified records, skipped hooks, and dropped records, equal the counts computed by folding over the generated records.

**Validates: Requirements 11.5**

## Requirements Traceability

| Requirement | Design element | Verification |
|-------------|----------------|--------------|
| 1 | Question_Catalog format, `question_catalog` | P1; unit test on real catalog; review (1.3) |
| 2 | `conventions.md` changes | Review; baseline lint unit test (2.8) |
| 3 | `re_notes`, `coverage`, `re-lint`, `check` wiring | P2 to P7; Pester dispatch (3.16) |
| 4 | Catalogs, `catalogs` | P8; ownership-count unit test (4.3); pattern bound (4.5) |
| 5 | `signature`, `pe_image`, `overlap`, `sigscan` | P9 to P12; PE fixture integration tests (5.1, 5.2, 5.10 to 5.14) |
| 6 | ADR-0010, steering updates | Review |
| 7 | `core.SessionWriter` | P13; unittest (7.1, 7.4 to 7.6) |
| 8 | `hooks.observe`, `HookRegistry`, `ProbeMod` | unittest; forbidden-API scan (8.8); stub check in task 9.1 |
| 9 | `memory` | unittest |
| 10 | `probe-run.ps1`, `ProbeRun.psm1` | Pester table tests |
| 11 | `session_log`, `probe-check` | P13 to P15; integration example (11.6) |
| 12 to 17 | Topic probes, session scripts, topic notes | Manual sessions; `re-lint` and `probe-check` on the evidence |
| 18, 19 | `loading-relationship.md`, `nmsrs-ownership.md`, `sigscan` | Source review; Scan_Report |
| 20 | `diagnosis-summary.md`, roadmap | P7 (blocker rule); review |
| 21 | Crate placement, test suites, `ci` wiring | `./dev ci`; Pester dispatch |
