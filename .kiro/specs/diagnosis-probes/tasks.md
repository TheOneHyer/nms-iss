# Implementation Plan: diagnosis-probes

## Overview

Build the pure logic in `iss-logic` first (signatures, overlap, catalogs, RE notes, coverage, session logs), wrap it in three `iss-tools` commands, and wire them into `./dev`. Then build the Python probe library, the probe runner, the topic probes, and the policy documents. Finish with the static diagnosis, the user-run probe sessions, the topic notes, and the readiness summary.

Rules that apply to every task:
- Run Rust tests with `./dev test`, and run `./dev check` after each task.
- Tag property tests `// Feature: diagnosis-probes, Property N: <title>` with `/// **Validates: Requirements …**`, and run at least 256 cases.
- Probe sessions are user steps. The agent runs `probe-run` only with `-DryRun`.

## Tasks

- [ ] 1. Signature, PE image, overlap, and catalog logic in iss-logic
  - [ ] 1.1 Add the new iss-logic dependencies
    - Add `serde`, `serde_json`, `toml`, and `memchr` to `[workspace.dependencies]` (checked against crates.io) and as regular dependencies of `crates/iss-logic`
    - Run `./dev deny` and confirm the license and advisory checks pass; record the `memchr` license reasoning in the commit message
    - _Requirements: 21.1_
  - [ ] 1.2 Implement the `signature` module
    - `Pattern::parse` accepting two-hex-digit, `?`, and `??` tokens separated by any ASCII whitespace; reject empty, all-wildcard, invalid-token, and over-512-token patterns with a `PatternError` naming the token
    - `Display` rendering uppercase bytes and `??`; `find_all` anchored on the longest concrete run with `memchr::memmem`, verifying wildcards at each hit; `classify(count) -> MatchStatus`
    - Unit tests for each `PatternError` variant and for NMS.rs-style continuation whitespace
    - _Requirements: 4.1, 4.5, 5.3, 5.5, 5.6, 5.13_
  - [ ] 1.3 Write property test for pattern parsing
    - **Property 9: Pattern parse round trip and rejection**
    - **Validates: Requirements 5.13**
    - File: `crates/iss-logic/tests/signature_props.rs`
  - [ ] 1.4 Write property test for the matcher
    - **Property 10: Matcher equals the naive reference**
    - **Validates: Requirements 5.3, 5.5, 5.6**
    - File: `crates/iss-logic/tests/signature_props.rs`
  - [ ] 1.5 Implement `pe_image` and resolution rules
    - `ImageView::parse` over the `object` crate: reject non-PE and 32-bit PE with `PeError`; list executable sections with file and virtual ranges; `rva_of(file_offset)`; `contains_rva`
    - `resolve(rule, match_rva, image)` for `direct { offset }` and `rip { operand, next }`, returning `Resolved(rva)` or `InvalidTarget`
    - Unit tests with fixture builders shared with `pe.rs` tests
    - _Requirements: 5.3, 5.4, 5.7, 5.12_
  - [ ] 1.6 Write property test for planted signatures and resolution
    - **Property 11: Planted signatures resolve to their computed target**
    - **Validates: Requirements 5.4, 5.7**
    - File: `crates/iss-logic/tests/signature_props.rs`
  - [ ] 1.7 Implement the `overlap` module
    - `ResolvedRange { id, function, range: Option<Range<u64>> }`; `find_overlaps` reporting `range` intersections of half-open ranges and case-folded `function` name equality, including unresolved entries for the name rule
    - _Requirements: 5.8, 5.9_
  - [ ] 1.8 Write property test for overlap
    - **Property 12: Overlap equals interval intersection or name equality**
    - **Validates: Requirements 5.8, 5.9**
    - File: `crates/iss-logic/tests/overlap_props.rs`
  - [ ] 1.9 Implement the `catalogs` module
    - Typed `SignatureCatalog` and `OwnershipCatalog` matching the design's TOML schemas (`schema = 1`), with parse and serialize functions
    - Validation: unique ids; pattern parses through `Pattern::parse`; an empty pattern is allowed only for ownership `kind = "patch"`; `detour_len` and `len` are greater than zero
    - _Requirements: 4.1, 4.2, 4.4, 4.5, 5.13_
  - [ ] 1.10 Write property test for catalog round trip
    - **Property 8: Catalog TOML round trip**
    - **Validates: Requirements 4.1, 4.2**
    - File: `crates/iss-logic/tests/catalogs_props.rs`

- [ ] 2. RE notes, question catalog, and coverage logic in iss-logic
  - [ ] 2.1 Implement the `question_catalog` module
    - Parse the Markdown table rows beginning `| DQ-`; validate unique `DQ-NN` ids, the eight topic slugs, `Needed by` as `<spec>:<Confidence_Tag>` items, and methods from the allowed set
    - Errors name the offending identifier and row
    - _Requirements: 1.1, 1.4_
  - [ ] 2.2 Write property test for the question catalog
    - **Property 1: Question catalog parse round trip and uniqueness**
    - **Validates: Requirements 1.1, 1.4**
    - File: `crates/iss-logic/tests/question_catalog_props.rs`
  - [ ] 2.3 Implement the `re_notes` parser
    - Line-based parser following the design rules: `###` entries outside fenced code, known `- Field:` lines at column 0, continuation lines, the `History:` list, and unknown bullets kept as text
    - `FactEntry { file, title, line, fields, history }`; a renderer used by the tests
    - _Requirements: 3.1_
  - [ ] 2.4 Write property test for the fact entry round trip
    - **Property 2: Fact entry Markdown round trip**
    - **Validates: Requirements 3.1**
    - File: `crates/iss-logic/tests/re_notes_props.rs`
  - [ ] 2.5 Implement the lint rules
    - `lint(entries, catalog, installed_build) -> LintReport` with the rules from the design table: `missing-field`, `bad-tag`, `bad-date` (own Gregorian check), `bad-build`, `confirmed-no-repro`, `unknown-value`, `unknown-question`, `bad-method`, `probe-citation`, `layout-cross-check`, and the `stale-confirmed` warning
    - `LintReport::exit_code()` returns 1 when any error exists, else 0
    - _Requirements: 3.2, 3.3, 3.4, 3.5, 3.6, 3.7, 3.8, 3.9, 3.10, 3.11, 3.12, 3.14, 3.15, 12.7, 12.8_
  - [ ] 2.6 Write property test for required-field mutation
    - **Property 3: Required-field mutation is reported exactly**
    - **Validates: Requirements 3.2, 3.8**
    - File: `crates/iss-logic/tests/re_lint_props.rs`
  - [ ] 2.7 Write property test for field validators
    - **Property 4: Field validators match their definitions**
    - **Validates: Requirements 3.3, 3.4, 3.5**
    - File: `crates/iss-logic/tests/re_lint_props.rs`
  - [ ] 2.8 Write property test for rule predicates
    - **Property 5: Rule errors equal the reference predicates**
    - **Validates: Requirements 3.6, 3.7, 3.9, 3.10, 3.11, 12.7, 12.8**
    - File: `crates/iss-logic/tests/re_lint_props.rs`
  - [ ] 2.9 Write property test for exit status and staleness
    - **Property 6: Exit status and staleness warnings**
    - **Validates: Requirements 3.12, 3.14, 3.15**
    - File: `crates/iss-logic/tests/re_lint_props.rs`
  - [ ] 2.10 Implement the `coverage` module
    - `coverage(entries, catalog, build)` returning the strongest tag per question for that build, or `Unanswered`; `is_blocker(strongest, minimum)` using the rank Confirmed > Inferred > Unknown > Unanswered
    - _Requirements: 3.13, 20.1, 20.2_
  - [ ] 2.11 Write property test for coverage
    - **Property 7: Coverage equals the strongest tag, and blockers follow rank**
    - **Validates: Requirements 3.13, 20.2**
    - File: `crates/iss-logic/tests/coverage_props.rs`
  - [ ] 2.12 Add unit tests against the real notes
    - `inferred-baseline.md` parses and lints with zero errors (with an empty catalog, no `Question` fields present)
    - `conventions.md`, `diagnosis-questions.md`, and `diagnosis-summary.md` are excluded by the file selector
    - _Requirements: 2.8, 3.1_

- [ ] 3. Session log logic in iss-logic
  - [ ] 3.1 Implement the `session_log` module
    - Record model for every kind in the design table; `validate_log(text) -> LogReport` checking the header first, per-line JSON validity and required fields, strictly increasing `seq`, and a closing record (else `truncated` with the last valid `seq`)
    - `summarize` counting by probe and kind, plus errors, anomalies, layout-unverified records, skipped hooks, and dropped records
    - _Requirements: 7.2, 7.3, 7.5, 11.1, 11.2, 11.3, 11.4, 11.5_
  - [ ] 3.2 Write property test for the session log round trip
    - **Property 13: Session log round trip**
    - **Validates: Requirements 7.2, 7.3, 11.1**
    - File: `crates/iss-logic/tests/session_log_props.rs`
  - [ ] 3.3 Write property test for corruption location
    - **Property 14: Session log corruption is located**
    - **Validates: Requirements 11.2, 11.3, 11.4**
    - File: `crates/iss-logic/tests/session_log_props.rs`
  - [ ] 3.4 Write property test for summary counts
    - **Property 15: Summary counts equal a fold over records**
    - **Validates: Requirements 11.5**
    - File: `crates/iss-logic/tests/session_log_props.rs`

- [ ] 4. Checkpoint: iss-logic complete
  - Run `./dev check`; ensure all tests pass, and ask the user if questions arise.

- [ ] 5. iss-tools commands
  - [ ] 5.1 Implement `iss-tools re-lint`
    - Arguments `--notes` (default `docs/re-notes`), `--local` (default `.iss/local.toml`), `--coverage`, `--build`; read files, call `iss-logic`, print errors and warnings with file and title, and print the coverage table with `--coverage`
    - Skip the staleness warnings when no build is known; `--coverage` without a known build exits 1 with a message
    - _Requirements: 3.1, 3.12, 3.13, 3.14, 3.15_
  - [ ] 5.2 Implement `iss-tools sigscan`
    - Locate the exe from `--exe` or the Local_Config `game_dir` plus `Binaries\NMS.exe`; open read-only; compute SHA-256 (portable implementation in iss-tools, or an existing workspace dependency if available)
    - Resolve both catalogs over the executable sections; build ranges; report `unique`, `ambiguous`, `missing`, `invalid-target`, and `unresolved-site`, the overlaps, and the errors; write `.iss/sigscan.json` and a text summary
    - Exit 1 for a missing or bad PE or a bad catalog (no report written), otherwise 0
    - _Requirements: 5.1, 5.2, 5.3, 5.4, 5.5, 5.6, 5.7, 5.8, 5.9, 5.10, 5.11, 5.12, 5.13, 5.14_
  - [ ] 5.3 Write integration tests for sigscan
    - Generated 64-bit PE fixtures in `tempfile` directories covering unique, ambiguous, missing, invalid-target, range overlap, name overlap, unresolved site, a missing file, garbage, a 32-bit PE, and an invalid catalog pattern
    - Assert the Scan_Report fields and exit codes; assert that no test path points at the Installed_Binary
    - _Requirements: 5.1, 5.2, 5.10, 5.11, 5.12, 5.13, 5.14, 21.6, 21.7_
  - [ ] 5.4 Implement `iss-tools probe-check` with tests
    - Validate a Session_Log path, print the summary, and exit 1 on any error; truncation is reported as an error
    - Integration tests with fixture logs: valid, bad JSON line, out-of-order `seq`, missing header field, and truncated
    - _Requirements: 11.1, 11.2, 11.3, 11.4, 11.5, 11.6_
  - [ ] 5.5 Write integration tests for re-lint
    - Fixture note trees in `tempfile` directories: clean tree, each error rule, a warning-only tree exiting 0, and coverage output with and without `--build`
    - _Requirements: 3.13, 3.14, 3.15_

- [ ] 6. Conventions, question catalog, and catalogs content
  - [ ] 6.1 Update `docs/re-notes/conventions.md`
    - Add the `Question`, `Method`, and `Cross_Check` fields; the probe-citation rule, which applies only when `Method: probe` is declared; the Build_Mismatch rule; and a note that the linter enforces the format
    - Keep the existing fields, tags, history rules, and commit tables unchanged
    - _Requirements: 2.1, 2.2, 2.3, 2.4, 2.5, 2.6, 2.7, 2.8_
  - [ ] 6.2 Write `docs/re-notes/diagnosis-questions.md`
    - Questions `DQ-NN` covering all eight topics, with dependent specs, minimum tags, and planned methods
    - Include a question for every Unknown gap named in `inferred-baseline.md` (PulseTweaks runtime, runtime patch completeness, reach range/LOS/area semantics, direct-call take suitability, Vortex behavior marked for packaging-and-release)
    - Add a unit test that the real catalog parses and covers all eight topics
    - _Requirements: 1.1, 1.2, 1.3, 1.4_
  - [ ] 6.3 Write `docs/re-notes/data/nmsrs-ownership.toml`
    - From `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/*.rs` at the pinned commit: every `SigUse::Hook` signature (kind `hook`, len 16), every `CodePatch` (kind `patch`, `at` offset, and the length of `new`), and the `Locate` signatures that the source documents as runtime patch heads, with their lengths
    - Runtime caves with no signature get an empty pattern and a note naming the source file
    - Add a unit test that, when `reference/NMS.rs` exists, counts `SigUse::Hook` and `CodePatch` declarations and matches the catalog; it is skipped with a message when the clone is absent
    - _Requirements: 4.2, 4.3, 4.4, 4.5_
  - [ ] 6.4 Write `docs/re-notes/data/signatures.toml`
    - The `nmspy` internal hooks (`cTkFSM::StateChange`, `cTkFSMState::StateChange`, `cGcApplication::Update`, `cGcTextChatInput::ParseTextForCommands`, `cGcTextChatManager::Say`) with `nmspy_internal = true`
    - Every function the topic probes hook, with the exact `nmspy` or NMS.rs pattern, plus per-frame and inventory-page candidates from the reference sources; each entry names its source, the build that source targets, its questions, and the date
    - _Requirements: 4.1, 4.5, 8.5, 10.7_

- [ ] 7. Dev_Tasks wiring for the Rust commands
  - [ ] 7.1 Add `re-lint`, `sigscan`, and `probe-check` tasks and run `re-lint` from `check`
    - Update `tools/dev.ps1`: task switch, usage text, and comment help; `Invoke-Check` runs `iss-tools re-lint` after the artifact scan and stops on failure
    - Extend `tools/tests/dev-bridge.Tests.ps1` with dispatch cases for the new tasks and for `check` calling `re-lint`
    - _Requirements: 3.16, 6.8_

- [ ] 8. Checkpoint: static tooling complete
  - Run `./dev check` and `./dev test-scripts`; ensure all tests pass, and ask the user if questions arise.

- [ ] 9. Probe library, probe runner, and Python tests
  - [ ] 9.1 Verify how pyMHF discovers stub-defined probe classes
    - Without launching the game, use the probe venv to call pyMHF's file-parsing discovery (`_mod_infos_from_file`) and module predicate (`_is_mod_predicate`) on a generated stub that subclasses a `Mod` subclass imported from another module, and confirm how `pymhf run <folder>` selects files (`pymhf/main.py`)
    - Record the result in the design's open item; if the stub approach fails, switch the design and the later tasks to one generated single-file mod per session
    - _Requirements: 10.10_
  - [ ] 9.2 Implement `iss_probe/core.py` with unittests
    - `SessionWriter` (exclusive-create, header first, increasing `seq`, flush and fsync per record, lock, closing record); `write_artifact` path guard; `RateLimiter` with an injected clock and `dropped` records
    - Tests: path guard table (`..`, absolute, sibling-prefix), no reuse of an existing directory, header fields, flush visibility, closing record, rate-limit windows
    - _Requirements: 7.1, 7.2, 7.3, 7.4, 7.5, 7.6, 8.4, 21.2_
  - [ ] 9.3 Implement `iss_probe/hooks.py` with unittests
    - `observe(catalog_id)` wrapper that keeps the signature with `functools.wraps`, always returns `None`, and contains exceptions, then disables the body; `HookRegistry` with install-once and eligibility (unique status, valid target, normalized pattern equality); overlap recorded but not blocking
    - Tests: return-value pass-through for any body result, exception containment and disable, install-once, eligibility table including pattern mismatch and allowed overlap
    - _Requirements: 8.1, 8.2, 8.3, 8.5, 8.6, 8.7, 21.2_
  - [ ] 9.4 Implement `iss_probe/memory.py` with unittests
    - `readable` with an injectable `query` (commit state, `PAGE_NOACCESS`, `PAGE_GUARD`, region spanning); `read_bytes` returning `ReadFailure` without dereferencing; `read_vector_len` bounds; `layout_record` with the layout-unverified flag
    - Tests use an injected query and a reader that fails the test if it is called for an unreadable range
    - _Requirements: 9.1, 9.2, 9.3, 9.4, 21.2_
  - [ ] 9.5 Implement `iss_probe/session.py` and `iss_probe/adapter.py`
    - `bind_session` loads `session.json` and opens the `SessionWriter`; `ProbeMod(Mod)` with `__init_subclass__` that shadows ineligible hooks with `None` and records `skipped-hook`, a marker hotkey writing `marker` records, and `game_thread_id` from the `MAIN_LOOP` callback
    - Unittest for `bind_session` with a temp session directory; `adapter` is not imported by tests
    - _Requirements: 7.1, 8.3, 8.5, 8.6, 8.7_
  - [ ] 9.6 Write the forbidden-API source scan test
    - `probes/tests/test_forbidden_api.py` scans `probes/iss_probe/` and `probes/topics/` and fails on `memmove`, `memset`, `WriteProcessMemory`, `VirtualProtect`, assignment through `from_address`, and direct calls of `nmspy` function objects
    - _Requirements: 8.8, 21.2_
  - [ ] 9.7 Add the `test-probes` task and CI wiring
    - `tools/dev.ps1`: `test-probes` runs `probes\.venv\Scripts\python.exe -m unittest discover -s probes\tests -t probes -v`, passes the exit code through, and exits 4 with a message when the venv is missing; `ci` runs `probe-env` when `probes\.venv` is missing, then `test-probes`
    - Extend `dev-bridge.Tests.ps1` with dispatch cases for `test-probes` and the `ci` order
    - _Requirements: 21.3, 21.4_
  - [ ] 9.8 Implement `tools/lib/ProbeRun.psm1` and `tools/probe-run.ps1`
    - Script header per `powershell-scripts.md`; parameters `-Probes`, `-AllowBuildMismatch`, `-DryRun`; every external result (doctor, sigscan, process list, backup) through injectable scriptblocks
    - Gates in Requirement 10 order; session directory, `session.json` with the eligibility table, and stub files per the design; print the backup directory, session directory, Test_Save marker reminder, and Build_Mismatch state, then the `USER STEP:` line with the exact `pymhf run` command; `-DryRun` prints the plan and writes nothing
    - Register `probe-run` in `tools/dev.ps1`
    - _Requirements: 10.1, 10.2, 10.3, 10.4, 10.5, 10.6, 10.7, 10.8, 10.9, 10.10, 10.11, 10.12, 10.13, 10.14_
  - [ ] 9.9 Write Pester tests for the probe runner
    - `tools/tests/probe-run.Tests.ps1`, table-driven: Unknown build, NMS.rs or ASI loader or `winhttp.dll` present, unapproved mismatch, an `nmspy` internal hook that is not unique, a running `NMS.exe`, an unknown probe name, and a failed backup. Each stops with no session directory created
    - Happy path: stub and `session.json` contents and the `USER STEP` line; `-DryRun` writes nothing and does not call backup
    - All paths under `TestDrive:`; keep the real-saves rejection guard
    - _Requirements: 10.1, 10.2, 10.3, 10.4, 10.6, 10.7, 10.8, 10.9, 10.11, 10.12, 10.13, 21.5, 21.7_

- [ ] 10. Policy documents
  - [ ] 10.1 Write `docs/design/ADR-0010-observe-only-probe-hooks.md`
    - Allow Observe_Only_Hooks; forbid memory writes, argument or return changes, game function calls, and writes to the game or saves; supersede the hook ban in `probe-conventions.md` for these hooks only
    - List the `nmspy` internal hooks and what each does, and state that probes register no chat commands; state that observing NMS.rs-owned functions is allowed only because NMS.rs is absent during sessions, and never for ISS hooks
    - Link it from `docs/roadmap.md`'s decision list
    - _Requirements: 6.1, 6.2, 6.3, 6.4_
  - [ ] 10.2 Update steering documents
    - `probe-conventions.md`: observe-only rules with a reference to ADR-0010; `game-update-procedure.md`: per-hook Build_Mismatch checks in place of the blanket deferral; `testing.md`: the Probe_Test_Suite and `./dev test-probes`; `tech.md`: `probe-run`, `test-probes`, `sigscan`, `re-lint`, and `probe-check` in the command table
    - _Requirements: 6.5, 6.6, 6.7, 6.8_

- [ ] 11. Topic probes and session scripts
  - [ ] 11.1 Implement `probes/topics/inventory_layout.py`
    - Hotkey snapshot of every `mInventories` store and the ship and vehicle arrays through safe reads: header fields, element arrays, valid-slot bits, special slots, stack-size group, and name; layout-unverified flag under mismatch
    - _Requirements: 12.1, 12.2, 12.3, 12.4, 12.5, 12.6_
  - [ ] 11.2 Implement `probes/topics/reach_watch.py`
    - Observe the game's container-list functions from the catalog, record the listed container kinds with the thread and timestamp, and sample player location state at 2 Hz from `MAIN_LOOP`
    - _Requirements: 13.1, 13.2, 13.3, 13.5_
  - [ ] 11.3 Implement `probes/topics/take_trace.py`
    - Before and after hooks on `cGcInventoryStore::Add` and `Remove`, `InventoryTakeKind`, and `QuickTransferToTarget`; ordered trace with the thread, the store index resolved by address, and amounts before and after
    - _Requirements: 14.1, 14.2, 14.3, 14.4_
  - [ ] 11.4 Implement `probes/topics/picker_scroll.py`
    - `DoInventorySlots` before hook reading `lfScrollOffset`; picker popup scroll value at `+0x14D18` recorded on change through a safe read
    - _Requirements: 15.1, 15.2, 15.3, 15.4_
  - [ ] 11.5 Implement `probes/topics/item_names.py`
    - Hotkey snapshot of product, substance, and technology definitions for the items in the exosuit and one container; after hook on the game's text-lookup function recording id-to-string pairs; container custom names and fallback
    - _Requirements: 16.1, 16.2, 16.3, 16.4_
  - [ ] 11.6 Implement `probes/topics/entry_points.py`
    - Hooks on the per-frame and inventory-page candidates; per-second aggregated call counts per hook with thread ids and `on_game_thread`
    - _Requirements: 17.1, 17.2, 17.3_
  - [ ] 11.7 Write `docs/testing/probe-sessions.md`
    - One script per probe: preconditions (test-save procedure, `probe-run -DryRun`), the exact in-game actions, when to press the marker, what to compare on screen for Cross_Check, and how to run `probe-check` afterwards; reference `checklist-template.md` for the session record
    - _Requirements: 12.7, 13.2, 14.1, 14.2, 15.3_

- [ ] 12. Checkpoint: tooling ready for diagnosis
  - Run `./dev ci`, and run `probe-run -DryRun` for each topic probe; ensure all checks pass, and ask the user if questions arise.

- [ ] 13. Static diagnosis
  - [ ] 13.1 Scan the installed build and write `docs/re-notes/nmsrs-ownership.md`
    - Run `./dev sigscan` (reads `NMS.exe` only); record the result for every ownership entry on 187408 as Fact_Entries with `Method: static-scan`; record ambiguous or missing entries as Unknown with their effect on the overlap check
    - Resolve the PulseTweaks question from the NMS.rs release artifact listing for the pinned version, or keep it Unknown
    - _Requirements: 19.1, 19.2, 19.3_
  - [ ] 13.2 Write `docs/re-notes/loading-relationship.md`
    - From the pinned NMS.rs source and docs: whether NMS.rs loads separate mod DLLs, ASI-loader coexistence and its source, and which routes keep `iss_dll.dll` and avoid `winhttp.dll`; when no supported route is established, an Unknown entry
    - _Requirements: 18.1, 18.2, 18.3, 18.4_
  - [ ] 13.3 Record static entry-point facts
    - In `docs/re-notes/entry-points.md`: the scan status and overlap result for each per-frame and inventory-page candidate, and Fact_Entries stating that `cGcApplication::Update`, `DoInventorySlots`, and `cGcInventoryStore::Sort` are NMS.rs-owned
    - _Requirements: 17.1, 17.2, 17.4_

- [ ] 14. Probe sessions and topic notes
  - [ ] 14.1 Inventory layout session and `docs/re-notes/inventory-layout.md`
    - Print the `USER STEP` for the `inventory_layout` session; after the user runs it, run `probe-check` and write Fact_Entries with `Method: probe`, citations, and Cross_Check values from the user's on-screen comparison
    - _Requirements: 12.1, 12.2, 12.3, 12.4, 12.5, 12.6, 12.7, 12.8_
  - [ ] 14.2 Reach session and `docs/re-notes/storage-reach.md`
    - Same flow with `reach_watch`; record the reach list source, its transitions, how listed and unlisted containers can be told apart, the thread and cadence, and a separate Unknown entry for each unestablished aspect (range, line of sight, area rule)
    - _Requirements: 13.1, 13.2, 13.3, 13.4, 13.5_
  - [ ] 14.3 Take session and `docs/re-notes/item-taking.md`
    - Same flow with `take_trace`; record the call sequence, before and after amounts including a full-stack take and a full-inventory take, NMS.rs ownership per function from the Scan_Report, Add/Remove behavior, and the Unknown direct-call entry limited to stack-amount verification
    - _Requirements: 14.1, 14.2, 14.3, 14.4, 14.5, 14.6_
  - [ ] 14.4 Picker session and `docs/re-notes/picker-scroll.md`
    - Same flow with `picker_scroll`; record the popup offset and type, the page scroll offset flow, wheel and controller paths, and NMS.rs ownership
    - _Requirements: 15.1, 15.2, 15.3, 15.4_
  - [ ] 14.5 Item names session and `docs/re-notes/item-identity.md`
    - Same flow with `item_names`; record id-to-definition mapping, the display-name source and whether it needs a function call, category fields, and container custom-name storage and fallback
    - _Requirements: 16.1, 16.2, 16.3, 16.4_
  - [ ] 14.6 Entry-point session and runtime facts in `docs/re-notes/entry-points.md`
    - Same flow with `entry_points`; record when, on which thread, and how often each candidate runs, and select the per-frame and inventory-page candidates or record Unknown entries naming each rejected candidate and why
    - _Requirements: 17.1, 17.2, 17.3_

- [ ] 15. Readiness summary and roadmap
  - [ ] 15.1 Write `docs/re-notes/diagnosis-summary.md`
    - From `./dev re-lint --coverage`: per later spec, each question with its strongest tag and the minimum needed; blockers where below; Game_Build, `nmspy` version, mismatch state, and session dates; when Requirement 18.4 applies, the loading-route blocker that bars the ASI-loader route until another mechanism is independently verified
    - _Requirements: 18.5, 18.6, 20.1, 20.2, 20.3_
  - [ ] 15.2 Update `docs/roadmap.md`
    - Mark diagnosis-probes complete and loader-and-skeleton current; link the readiness summary
    - _Requirements: 20.4_

- [ ] 16. Final checkpoint
  - Run `./dev ci` and `./dev re-lint --coverage`; confirm `git status` shows no files from `probes/output/`, `.iss/`, `reference/` clones, the game folder, or saves; ask the user if questions arise.

## Notes

- Property tests map one-to-one to design Properties 1 to 15. Add no other property tests without first updating the design.
- Tasks 14.1 to 14.6 depend on user-run probe sessions on the backed-up Test_Save. The agent prints the `USER STEP` line and waits for the session output.
- If task 9.1 finds that stub discovery does not work, update the design's Probe_Runner section before starting task 9.8.

## Task Dependency Graph

```json
{
  "waves": [
    { "id": 0, "tasks": ["1.1", "6.1", "9.1", "10.1"] },
    { "id": 1, "tasks": ["1.2", "1.7", "2.1", "2.3", "3.1", "9.2", "9.3", "9.4"] },
    { "id": 2, "tasks": ["1.3", "1.4", "1.5", "1.8", "1.9", "2.2", "2.4", "2.5", "3.2", "3.3", "3.4", "6.2", "9.5", "9.7"] },
    { "id": 3, "tasks": ["1.6", "1.10", "2.6", "2.7", "2.8", "2.9", "2.10", "2.12", "6.3", "6.4", "9.6", "13.2"] },
    { "id": 4, "tasks": ["2.11"] },
    { "id": 5, "tasks": ["4"] },
    { "id": 6, "tasks": ["5.1", "5.2", "5.4"] },
    { "id": 7, "tasks": ["5.3", "5.5", "7.1"] },
    { "id": 8, "tasks": ["8"] },
    { "id": 9, "tasks": ["9.8", "11.1", "11.2", "11.3", "11.4", "11.5", "11.6"] },
    { "id": 10, "tasks": ["9.9", "10.2", "11.7"] },
    { "id": 11, "tasks": ["12"] },
    { "id": 12, "tasks": ["13.1"] },
    { "id": 13, "tasks": ["13.3", "14.1", "14.2", "14.3", "14.4", "14.5", "14.6"] },
    { "id": 14, "tasks": ["15.1"] },
    { "id": 15, "tasks": ["15.2"] },
    { "id": 16, "tasks": ["16"] }
  ]
}
```
