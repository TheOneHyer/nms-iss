# Implementation Plan: probe-session-companion

## Overview

Build the Companion as a developer-only Rust workspace crate. Put path confinement, checklist/selector parsing, incremental tailing, run-record state, evidence, and completion logic in `iss-logic`; put the egui UI, read-only session access, screenshot import, and Windows platform code in the new `iss-companion` crate. Author the six TOML checklists, then integrate the Companion with the probe-session and run-record documentation.

Rules that apply to every task:
- Run Rust tests with `./dev test` and `./dev check`; property tests run at least 256 cases and carry `// Feature: probe-session-companion, Property N: <title>` plus `/// **Validates: Requirements …**`.
- Put universal properties in `crates/iss-logic/tests/companion_*_props.rs`; keep them free of Windows, game, GUI, and real-filesystem dependencies.
- Use `tempfile` fixtures under temporary directories for I/O and GUI integration tests. Never read or write the real game, saves, NMS-Save-Backups, or `probes/.venv`.
- All Companion writes go through the authorized Session_Directory path API. Do not add game-process access, hooks, overlays, global hotkeys, screen capture, or Probe behavior changes.
- The agent runs `probe-run` only with `-DryRun`; Probe_Sessions remain user steps on the backed-up Test_Save.

## Tasks

- [ ] 1. Set up the workspace crate and developer task
  - [ ] 1.1 Add the `iss-companion` crate and pinned dependencies
    - Add `crates/iss-companion/Cargo.toml` with library and `iss-companion` binary targets, workspace lints, and `iss-logic` as a dependency
    - Add the crate to the root workspace members
    - Add workspace dependencies pinned to `eframe =0.38.0` with `accesskit`, `clipboard`, `default_fonts`, and `glow` (no `persistence`), `image =0.25.10` with PNG/JPEG, `arboard =3.7.0` with `image-data`, `rfd =0.18.0`, `time =0.3.55`, `sha2 =0.11.3`, `windows-sys =0.61.2`, and the existing `serde`, `serde_json`, `toml`, `clap`, and `tempfile`
    - Add `sha2` to `iss-logic` for definition and evidence fingerprints; keep `iss-logic` free of GUI, Windows, and game crates
    - Update `Cargo.lock`; run `./dev build` and `./dev deny`, resolving any new license or advisory finding without weakening the safety checks
    - _Requirements: 1.1, 17.1_
  - [ ] 1.2 Add the `companion` Dev_Task
    - In `tools/dev.ps1`, add `companion [args]` as `cargo run -q -p iss-companion -- [args]` using an argument array, so a repository path containing spaces or an apostrophe stays one argument
    - Support optional `-Session`, `-OutputRoot`, `-Checklists`, and `-RepoRoot` forwarding
    - _Requirements: 1.1, 2.1_
  - [ ]* 1.3 Add Pester coverage for the new dispatch
    - Extend `tools/tests/dev-bridge.Tests.ps1` with `companion` dispatch, forwarded arguments, and failure exit-code cases under `TestDrive:`
    - _Requirements: 1.1, 17.11_
  - [ ] 1.4 Document the crate
    - Add `iss-companion` to `crates/README.md` as the developer-only external Companion with no game-process dependency
    - _Requirements: 1.1_

- [ ] 2. Implement the write-safety boundary
  - [ ] 2.1 Implement `iss_logic::companion_path`
    - Add session-id validation, `RelativeEvidencePath`, `PathPolicy`, `AuthorizedRunRecord`, and `AuthorizedScreenshot` types with private constructors
    - Accept canonical paths supplied by the app and call `path_guard::classify` for forbidden roots; `Decision::Ask` means refusal
    - Return errors naming the rejected path, failed check, and remediation; never provide an alternate less-restrictive write path
    - _Requirements: 1.6, 1.7, 1.8, 1.9, 1.11_
  - [ ]* 2.2 Write the path-confinement property test
    - **Property 3: Write authorization equals the confinement predicate**
    - **Validates: Requirements 1.6, 1.7, 1.8, 1.9, 1.11, 17.2, 17.3**
    - File: `crates/iss-logic/tests/companion_path_props.rs`
  - [ ] 2.3 Implement `SafetyRoots` and `SessionPaths` in `iss-companion/src/safety.rs`
    - Load protected roots from `.iss/local.toml` when readable, environment defaults, name patterns, and the selected metadata `backup_dir` without opening those roots
    - Canonicalize the output root and direct-child Session_Directory; authorize run-record, atomic-temp, recovery, and screenshot destinations beneath it
    - Resolve existing destinations and nearest existing ancestors so symlink, junction, and reparse-point escapes fail closed
    - _Requirements: 1.6, 1.7, 1.8, 1.9, 1.11_
  - [ ]* 2.4 Write integration tests for real path escapes and protected roots
    - Use temp output roots with absolute paths, `..`, sibling prefixes, mismatched ids, and a junction/reparse-point escape when the platform permits; skip only the unavailable reparse case with a message
    - Assert game/saves/backup roots and metadata-supplied `backup_dir` are never write targets, and input files are opened read-only
    - _Requirements: 1.6, 1.7, 1.8, 1.9, 1.11, 17.2, 17.3_

- [ ] 3. Implement Checklist_Definitions and selectors in `iss-logic`
  - [ ] 3.1 Implement `companion_checklist`
    - Add the schema-1 TOML model for definitions, steps, fields, selectors, screenshot prompts, Cross_Check prompts, phases, and evidence policy
    - Validate schema, unique step/field/selector ids, step order, required properties, source anchors, phases, field types/sources/bounds, and selector references
    - Reject a whole invalid definition with file, name, and offending field; add `DefinitionId { name, version, schema, sha256 }`
    - _Requirements: 3.1, 3.2, 3.3, 3.4, 3.5, 3.6, 3.7, 3.9, 3.11_
  - [ ]* 3.2 Write the checklist-definition property test
    - **Property 1: Checklist definition round trip and whole rejection**
    - **Validates: Requirements 3.1, 3.2, 3.3, 3.4, 3.6, 3.7, 3.9, 3.11, 10.6**
    - File: `crates/iss-logic/tests/companion_checklist_props.rs`
  - [ ] 3.3 Implement `companion_selector`
    - Validate RFC 6901 pointers, record kinds, literal scalar equality/existence rules, id/context pointers, and `none`, `marker-interval`, and `field` grouping
    - Resolve records and latest marker-interval groups deterministically; build `Observation_Reference` values with session id, selector, probe, kind, sequence, timestamp, stable id, context, marker, and layout-unverified state
    - _Requirements: 3.3, 7.1, 7.2, 7.3_
  - [ ]* 3.4 Write the selector property test
    - **Property 2: Selector evaluation equals the reference filter**
    - **Validates: Requirements 3.1, 3.3, 7.1, 7.3**
    - File: `crates/iss-logic/tests/companion_selector_props.rs`
  - [ ]* 3.5 Add unit tests for concrete definitions and selectors
    - Cover all field types, metadata/log/user sources, all grouping modes, invalid pointers, unsupported kinds, duplicate matches, and the example TOML shape in the design
    - _Requirements: 3.2, 3.3, 3.4, 3.9_

- [ ] 4. Implement session discovery and attachment
  - [ ] 4.1 Implement `iss_logic::companion_session`
    - Add the existing `session.json` metadata model with per-field errors and preserved unknown fields
    - Add identity comparison and the `ready`, `waiting-for-log`, `header-mismatch`, `identity-mismatch`, `malformed-metadata`, `unsupported-probe`, and `invalid-location` states
    - _Requirements: 2.1, 2.4, 2.5, 2.6, 2.7, 2.8, 2.9_
  - [ ] 4.2 Implement `SessionCatalog` in `iss-companion/src/session_io.rs`
    - List immediate children of the configured output root without creating it; read metadata with size limits and classify entries using `companion_session`
    - Read the header read-only for identity/integrity display and require explicit checklist selection for multi-Probe sessions
    - Integrate the user-invoked directory picker so an outside-root selection is rejected with its path and reason
    - _Requirements: 2.1, 2.2, 2.3, 2.4, 2.5, 2.6, 2.7, 2.8, 2.9_
  - [ ]* 4.3 Write the session-classification property test
    - **Property 4: Session classification and identity are exact**
    - **Validates: Requirements 2.1, 2.4, 2.5, 2.6, 2.7, 2.8, 2.9, 15.1, 15.2**
    - File: `crates/iss-logic/tests/companion_session_props.rs`
  - [ ]* 4.4 Write session-discovery integration tests
    - Cover missing output root, valid, waiting-for-log, malformed metadata, unsupported schema, unsupported Probe, multi-Probe, identity mismatch, and outside-root link fixtures
    - Assert `backup_dir` is displayed but never opened, metadata/header are read-only, and no session directory is created or deleted
    - _Requirements: 2.1, 2.2, 2.3, 2.4, 2.5, 2.6, 2.7, 2.8, 2.9, 15.1, 15.2_

- [ ] 5. Implement incremental Session_Log tailing
  - [ ] 5.1 Implement `iss_logic::companion_tail`
    - Add the incremental byte/line state machine using `session_log::{Record, RecordBody}`, pending partial lines, header validation, strictly increasing sequence checks, close state, integrity counters, and `TailStatus`
    - Track errors, anomalies, layout-unverified records, skipped hooks, dropped records, malformed lines, out-of-order lines, close end time/count, and affected line ranges
    - _Requirements: 6.2, 6.3, 6.4, 6.5, 6.6, 6.7, 6.8, 6.9, 6.10_
  - [ ]* 5.2 Write the chunking property test
    - **Property 5: Tail results are independent of chunking**
    - **Validates: Requirements 6.1, 6.2, 6.3, 6.4, 17.4**
    - File: `crates/iss-logic/tests/companion_tail_props.rs`
  - [ ]* 5.3 Write the corruption/counter property test
    - **Property 6: Tail corruption is located and later complete lines survive**
    - **Validates: Requirements 6.2, 6.3, 6.5, 6.8**
    - File: `crates/iss-logic/tests/companion_tail_props.rs`
  - [ ]* 5.4 Write the close/truncation/replacement property test
    - **Property 7: Close, truncation, and replacement states preserve evidence honestly**
    - **Validates: Requirements 6.6, 6.7, 6.9, 6.10, 10.5, 15.3**
    - File: `crates/iss-logic/tests/companion_tail_props.rs`
  - [ ] 5.5 Implement the read-only tail poller in `session_io.rs`
    - Poll every 250 ms with read access and `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`; retain the writer's ability to append
    - Detect length shrink, file identity change, unreadability, stale open logs, and user pause; emit events without stealing focus or resetting view positions
    - _Requirements: 6.1, 6.9, 6.10, 16.7_
  - [ ]* 5.6 Write tail integration tests
    - Cover append-after-tail, split multibyte/JSON lines, a trailing partial completed later, missing log then creation, malformed lines, missing close, close record, truncation, replacement, and unreadable files
    - Assert the session file content is unchanged and a writer can continue appending while the Companion reads
    - _Requirements: 6.1, 6.2, 6.3, 6.4, 6.5, 6.6, 6.7, 6.8, 6.9, 6.10, 15.3, 17.4_

- [ ] 6. Implement observation resolution and app-local annotation
  - [ ] 6.1 Implement observation resolution in `companion_selector`
    - Resolve latest Marker and latest Probe_Snapshot independently, plausible candidates for a step, marker-interval sequences, expected-id checks, and marker/snapshot mismatch anomalies
    - Return `none observed` without allocating numbers, reject absent targets while retaining typed labels, and keep expected values separate from user UI fields
    - _Requirements: 7.2, 7.4, 7.5, 7.6, 7.7, 7.8, 15.4_
  - [ ]* 6.2 Write the observation-resolution property test
    - **Property 8: Observation resolution never invents or silently chooses evidence**
    - **Validates: Requirements 7.2, 7.4, 7.5, 7.6, 7.7, 7.8, 15.4**
    - File: `crates/iss-logic/tests/companion_selector_props.rs`
  - [ ] 6.3 Implement the app-local annotation gate and hotkey bindings
    - Add the pure annotation gate for focus/modal/key/refresh/confirm/changed-target states in `iss-logic`, and consume it from `iss-companion/src/platform/keys.rs`
    - Bind F8 to Marker annotation, F6 to the checklist's primary Probe_Snapshot, and F7 where declared; show binding and focus scope and provide equivalent focusable buttons
    - Do not register an OS hotkey, install a hook, or send input; state in the UI that actions are annotations only
    - _Requirements: 1.4, 8.1, 8.2, 8.3, 8.4, 8.5, 8.6, 8.7, 8.8, 8.9_
  - [ ]* 6.4 Write the app-local annotation property test
    - **Property 9: App-local annotation requires focus, refresh, and confirmation**
    - **Validates: Requirements 1.4, 8.1, 8.3, 8.4, 8.5, 8.6, 8.9, 17.6**
    - File: `crates/iss-logic/tests/companion_annotation_props.rs`

- [ ] 7. Implement Run_Record state and durable storage
  - [ ] 7.1 Implement `iss_logic::companion_run`
    - Add the versioned Run_Record, session evidence, per-step records, annotations, revisions, provenance, `ProbeCheckStatus`, `CompletionStatus`, and optional `ui_placement`
    - Add serde round-trip support, stable Evidence_Item ids, Observation_References, anomalies, gaps, and the rule that no Confidence_Tag, Fact_Entry, or automatic checker result exists
    - Add pure `WriteTransaction` and `RecoveryPlan` models so atomic old/new outcomes and recovery confirmation are property-testable without I/O
    - _Requirements: 10.1, 10.2, 10.3, 10.4, 10.5, 10.6, 13.1, 13.2, 13.3, 13.4, 13.5, 13.6, 13.7, 13.8, 13.9_
  - [ ]* 7.2 Write the revision/resume property test
    - **Property 10: Revision history is complete and resume does not duplicate evidence**
    - **Validates: Requirements 9.6, 10.1, 10.2, 10.3, 10.4, 10.5, 11.8, 17.8**
    - File: `crates/iss-logic/tests/companion_run_props.rs`
  - [ ]* 7.3 Write the Run_Record round-trip property test
    - **Property 11: Run_Record round trip and recovery preserve durable evidence**
    - **Validates: Requirements 10.7, 10.8, 10.9, 13.1, 13.2, 13.3, 13.4, 13.5, 13.6, 13.7, 13.8, 13.9, 17.9**
    - File: `crates/iss-logic/tests/companion_run_props.rs`
  - [ ] 7.4 Implement `run_store.rs`
    - Generate run ids and paths, serialize complete records, write `run-record.json.tmp`, flush/`sync_all`, and atomically replace `run-record.json` with write-through semantics
    - Preserve malformed/current and interrupted-temp files, report recoverable ranges, create recovery records only after confirmation, and surface unsaved state on failure
    - _Requirements: 10.1, 10.5, 10.7, 10.8, 10.9, 13.9, 15.7_
  - [ ]* 7.5 Write run-store integration tests
    - Simulate interruption at each write stage, malformed records, leftover temp files, save/replace failures, checklist-version mismatches, and restart resume without duplicate Evidence_Items
    - Assert old complete records remain intact, damaged files are preserved, and retry never claims success early
    - _Requirements: 10.5, 10.6, 10.7, 10.8, 10.9, 15.6, 15.7, 17.9_

- [ ] 8. Implement field, Cross_Check, and completion logic
  - [ ] 8.1 Implement readiness and completion in `companion_run`
    - Calculate per-step and run readiness from required Markers, Probe_Snapshots, fields, screenshots, Cross_Checks, and unresolved anomalies independently of user status
    - Require explicit completion, gap reasons, save→reload→dump→compare order, correct `completed`/`completed-with-gaps` offerings, and reopen-on-edit with prior status in history
    - Include incomplete sessions, missing close, skipped hooks, layout-unverified records, marker/snapshot mismatches, and screenshot failures in the gap summary
    - _Requirements: 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8_
  - [ ]* 8.2 Write the evidence/completion property test
    - **Property 13: Evidence readiness and completion follow declared policy**
    - **Validates: Requirements 5.4, 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8**
    - File: `crates/iss-logic/tests/companion_completion_props.rs`
  - [ ] 8.3 Implement field and Cross_Check validation in `companion_run`
    - Validate string/text/integer/number/boolean/enum/timestamp fields, required state, allowed values, units, and bounds while retaining invalid text
    - Keep user, metadata, and log provenance distinct; allow metadata/log pointers only for their declared sources; require user entry/confirmation for UI values
    - Store Cross_Check wording, UI value, probe value/reference, user-selected outcome, discrepancy note, and timestamp without automatic outcome selection
    - _Requirements: 3.4, 3.5, 9.1, 9.2, 9.3, 9.4, 9.5, 9.7, 12.1, 12.2, 12.3, 12.4, 12.5, 12.6, 12.7_
  - [ ]* 8.4 Write the field/provenance property test
    - **Property 12: Field validation and provenance never cross sources**
    - **Validates: Requirements 3.4, 3.5, 9.1, 9.2, 9.3, 9.4, 9.5, 9.7, 12.2, 12.3, 12.5**
    - File: `crates/iss-logic/tests/companion_field_props.rs`
  - [ ]* 8.5 Write the Cross_Check property test
    - **Property 14: Cross_Check outcomes are user-selected and discrepancies stay visible**
    - **Validates: Requirements 12.1, 12.4, 12.6, 12.7, 13.6, 13.8**
    - File: `crates/iss-logic/tests/companion_cross_check_props.rs`
  - [ ]* 8.6 Add boundary unit tests for validation and completion
    - Cover empty/whitespace strings, bounds, enum/unit mismatches, timestamps, empty required evidence, persistence-order permutations, completed edits, and gap reasons
    - _Requirements: 9.3, 9.7, 14.3, 14.4, 14.5, 14.6, 14.7_

- [ ] 9. Implement screenshot evidence
  - [ ] 9.1 Implement the pure screenshot plan and platform abstractions
    - Add `ScreenshotPlan` to `iss_logic::companion_screenshot` for collision-resistant names, Session_Directory-relative references, associations, source/import metadata, failure outcomes, and retry naming
    - Add `ClipboardImages`, `FilePicker`, `Clock`, and `MonitorGeometry` traits with Windows implementations in `iss-companion`; read the clipboard only on explicit paste and open a picker only on user request
    - _Requirements: 11.1, 11.2, 11.3, 11.4, 11.5, 11.7, 11.8, 11.9_
  - [ ] 9.2 Implement `run_store` screenshot import
    - Validate PNG/JPEG, 25 MiB, and 8192×8192 limits; copy file images read-only or encode clipboard RGBA as PNG; create collision-resistant names with `create_new`
    - Store references, source/import metadata, step and Observation_Reference associations, captions, and preview data without modifying the original
    - _Requirements: 11.1, 11.2, 11.3, 11.4, 11.5, 11.6, 11.7, 11.8, 11.9_
  - [ ]* 9.3 Write the screenshot-plan property test
    - **Property 15: Screenshot evidence is collision-safe and preserves originals**
    - **Validates: Requirements 11.1, 11.2, 11.3, 11.4, 11.5, 11.7, 11.8, 11.9, 15.5, 17.7**
    - File: `crates/iss-logic/tests/companion_screenshot_props.rs`
  - [ ]* 9.4 Write screenshot integration tests
    - Cover PNG, JPEG, clipboard RGBA, unsupported/garbage/oversized images, destination failures, same-clock collisions, association correction, and retry after failure
    - Set known source timestamps and assert content, creation time, and write time are unchanged; assert clipboard is not read before explicit paste
    - _Requirements: 11.1, 11.2, 11.5, 11.7, 11.9, 15.5, 17.7_
    - File: `crates/iss-companion/tests/screenshots.rs`

- [ ] 10. Build the accessible egui Companion
  - [ ] 10.1 Implement the eframe shell, session selector, step list, and navigation
    - Add `app.rs` and `ui/` with the session/identity/integrity header, compatible checklist selection, current-step guidance, step list with text/symbol status and gap counts, and explicit previous/next/revisit actions
    - Show expected observations, latest Marker/Probe_Snapshot, source anchors, screenshot/Cross_Check prompts, and distinct persistence phases with the cleanup warning
    - Restore the last explicitly selected step on resume; navigation and log activity never complete a step
    - _Requirements: 2.3, 5.1, 5.2, 5.3, 5.4, 5.5, 5.7, 5.8, 7.8, 16.10_
  - [ ] 10.2 Implement the live log and integrity views
    - Show status text and last update, marker/snapshot independence, counts/details for errors, anomalies, layout-unverified records, skipped hooks, dropped records, malformed and out-of-order records, and the close state
    - Add pause, reading-position retention, and a non-disruptive `new observations available` indicator
    - Show the exact `iss-tools probe-check` command for the selected `session.jsonl` and a copy action without running it or claiming a result
    - _Requirements: 6.8, 6.10, 6.11, 16.7, 16.10_
  - [ ] 10.3 Implement annotation, field, anomaly, and Cross_Check editors
    - Add refresh-then-confirm Marker/Probe_Snapshot dialogs, candidate selection, changed-target confirmation, per-step notes, declared fields, validation messages, not-covered reasons, and anomaly editing
    - Add Cross_Check editors showing the UI prompt, probe prompt, observation/layout state, both values, and explicit match/mismatch/unresolved/not-observed choices
    - Show saved/unsaved state and revision history; preserve values across log updates and step navigation
    - _Requirements: 7.5, 7.6, 8.4, 8.6, 8.8, 8.9, 9.1, 9.2, 9.3, 9.4, 9.5, 9.6, 9.7, 12.1, 12.2, 12.3, 12.4, 12.5, 12.6, 12.7_
  - [ ] 10.4 Implement screenshot and completion UI
    - Add explicit paste and file-picker actions, prompt/step/reference selection, captions, previews, save status, relative path display, and retry on failure
    - Add per-step and run completion actions, gap summaries, complete-with-gaps reasons, final persistence order enforcement, and resume/read-only/migration-mode views
    - _Requirements: 10.5, 10.6, 10.7, 10.8, 11.3, 11.6, 11.7, 11.8, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.5, 15.6_
  - [ ] 10.5 Implement focus, accessibility, scaling, and monitor placement
    - Add a pure `iss_logic::companion_view` focus/status model consumed by the UI; supply AccessKit accessible names, explicit focus styling, logical Tab/Shift+Tab order, dialog focus containment, and non-color status text/symbols
    - Use wrapping/scrolling layouts and native scale-factor zoom through 200%; keep required actions reachable
    - Save `ui_placement` in the Run_Record, validate it with Windows monitor work areas, restore only usable rectangles, and center on the primary work area otherwise
    - _Requirements: 1.4, 16.1, 16.2, 16.3, 16.4, 16.5, 16.6, 16.7, 16.8, 16.9, 16.10_
  - [ ]* 10.6 Write the accessible-view property test
    - **Property 16: Accessible view models retain keyboard reachability and non-color state**
    - **Validates: Requirements 5.6, 16.1, 16.2, 16.3, 16.4, 16.5, 16.6, 16.7, 16.8, 16.9, 16.10, 17.10**
    - File: `crates/iss-logic/tests/companion_view_props.rs`
  - [ ]* 10.7 Write headless GUI integration tests
    - Run egui frames without a window or screen capture; assert accessible names, full keyboard reachability, visible focus, non-color statuses, 100%/150%/200% layouts, hotkey focus behavior, and stable scroll/edit positions on updates
    - Assert hotkey actions never write a Marker/Probe_Snapshot to the Session_Log
    - _Requirements: 8.3, 16.1, 16.2, 16.3, 16.4, 16.6, 16.7, 16.8, 16.9, 16.10, 17.6, 17.10_
  - [ ]* 10.8 Add the forbidden-capability source scan
    - Scan `crates/iss-companion` for `RegisterHotKey`, `SetWindowsHookEx`, `SendInput`, `keybd_event`, `mouse_event`, `OpenProcess`, `ReadProcessMemory`, `WriteProcessMemory`, `CreateRemoteThread`, screen-capture APIs/crates, and global-hotkey crates
    - Assert no NMS.py, pyMHF, game-memory, overlay, or Probe_Runner process-launch dependency is introduced
    - _Requirements: 1.1, 1.2, 1.3, 1.4, 1.5, 1.10, 8.7, 11.9, 16.6, 17.6_

- [ ] 11. Author the six Checklist_Definitions
  - [ ] 11.1 Create `docs/testing/checklists/inventory_layout.toml`
    - Include schema/name/version/source, marker and F6 snapshot selectors, common Test_Save/pre-flight/marker/probe-check/final-persistence steps, all F6 views and user UI fields, screenshot prompts, Cross_Checks, and not-covered paths
    - _Requirements: 3.8, 4.1, 4.2, 4.3, 4.9_
  - [ ] 11.2 Create `docs/testing/checklists/reach_watch.toml`
    - Include list-sample and location selectors, base interior/exterior transitions, floor/wall positions, freighter/ship transitions, quiet/active cadence, loaded-versus-listed observations, and post-reload comparison
    - _Requirements: 3.8, 4.1, 4.2, 4.4, 4.9_
  - [ ] 11.3 Create `docs/testing/checklists/take_trace.toml`
    - Include call/sequence selectors, partial/stack-fill/full-inventory cases, source/destination before/after fields, marker/call order, the unchanged-state outcome, and post-reload comparison
    - _Requirements: 3.8, 4.1, 4.2, 4.5, 4.9_
  - [ ] 11.4 Create `docs/testing/checklists/picker_scroll.toml`
    - Include mouse-wheel and controller actions for inventory and picker, first/last entries, selection/direction, separate inventory and popup offset selectors, and post-reload checks
    - _Requirements: 3.8, 4.1, 4.2, 4.6, 4.9_
  - [ ] 11.5 Create `docs/testing/checklists/item_names.toml`
    - Include the F7 selector, custom/default/custom container names, required views and snapshots, item identity/display fields, `mInventories[12]`, text pairs, fallback text, and post-reload checks
    - _Requirements: 3.8, 4.1, 4.2, 4.7, 4.9_
  - [ ] 11.6 Create `docs/testing/checklists/entry_points.toml`
    - Include window grouping by candidate/window, main-menu, world-idle, movement, inventory, frontend-page, game Sort, repeated open/close, extended idle, and per-candidate count/thread/timing observations
    - _Requirements: 3.8, 4.1, 4.2, 4.8, 4.9_
  - [ ] 11.7 Document checklist authoring and versioning
    - Add `docs/testing/checklists/README.md` describing the schema, selectors, field provenance, required/optional evidence, source anchors, version/hash compatibility, and how to add a future Probe without code changes
    - _Requirements: 3.1, 3.8, 3.10, 3.11, 4.10_
  - [ ]* 11.8 Add delivered-definition and future-definition tests
    - Load all six files from `docs/testing/checklists/` and verify Probe coverage, source anchors, selector references, user-observed UI fields, screenshot prompts, Cross_Checks, required/optional evidence, and save→reload→dump→compare order
    - Load a synthetic future-Probe definition from a temp directory and exercise session selection, navigation, annotation, screenshot, and Run_Record behavior without Companion code changes
    - _Requirements: 3.8, 3.10, 4.1, 4.2, 4.3, 4.4, 4.5, 4.6, 4.7, 4.8, 4.9, 4.10, 17.5_

- [ ] 12. Wire the runner hint and verify the integrated toolchain
  - [ ] 12.1 Print the optional Companion command from `probe-run.ps1`
    - After a successful non-dry run creates the session stubs, print `./dev companion -Session <session-id>` as an optional user action; do not launch it
    - Keep `-DryRun` write-free and leave probe loading, hooks, session files, and runner exit codes unchanged
    - _Requirements: 1.10, 2.6, 6.11_
  - [ ]* 12.2 Add Pester coverage for the runner hint
    - Extend `tools/tests/probe-run.Tests.ps1` with the optional line, argument quoting, unchanged exit codes, and `-DryRun` writing nothing under `TestDrive:`
    - _Requirements: 1.10, 17.11_
  - [ ] 12.3 Checkpoint: core, content, and script tests
    - Run `./dev check` and `./dev test-scripts`; ensure all tests pass, and ask the user if questions arise.

- [ ] 13. Integrate the probe-session documentation and run-record workflow
  - [ ] 13.1 Update `docs/testing/probe-sessions.md`
    - Add the optional Companion workflow after session creation: attach by session id, follow the data-driven checklist, Alt+Tab for app-local annotation, paste/import screenshots, and save the Run_Record
    - State the read-only boundary, that the runner hint does not launch the Companion, that `probe-check` remains separate, and that Run_Record evidence does not promote a Fact_Entry or replace the Markdown procedure
    - _Requirements: 4.2, 6.11, 10.5, 13.7, 13.8_
  - [ ] 13.2 Update `docs/testing/checklist-template.md`
    - Add optional Companion run id/Run_Record path, checklist name/version/hash, session integrity, marker/snapshot references, screenshot references, Cross_Check values/outcomes, anomalies, completion status, and user-marked `probe-check` status
    - Keep the existing Test_Save, backup, and final persistence safeguards unchanged
    - _Requirements: 12.7, 13.1, 13.3, 13.7, 14.5_
  - [ ] 13.3 Update `probes/README.md`
    - Document that `probes/output/<session-id>/companion/<run-id>/` is the only Companion output area, that `session.json` and `session.jsonl` stay untouched, and that the Companion does not need `probes/.venv`
    - _Requirements: 1.6, 1.9, 13.5, 17.1_
  - [ ] 13.4 Update steering for the new location and task
    - Update `.kiro/steering/structure.md` with `crates/iss-companion` and `docs/testing/checklists/`, `.kiro/steering/tech.md` with `companion`, and `.kiro/steering/testing.md` with the Companion property/fixture/source-scan rules and no-game/no-venv requirement
    - _Requirements: 17.1, 17.10, 17.11_
  - [ ] 13.5 Update `docs/README.md`
    - List the checklist data directory and the Companion accessibility review document alongside the existing test procedures
    - _Requirements: 4.2, 17.10_
  - [ ] 13.6 Document the manual second-monitor accessibility review
    - Add `docs/testing/companion-accessibility-review.md` with a keyboard-only, no-NMS review of focus order/visibility, accessible names, non-color status, 200% scaling, monitor restore, Alt+Tab annotation scope, and screenshot keyboard review
    - State that it supplements automated tests and does not replace the Test_Save procedure or `probe-check`
    - _Requirements: 16.1, 16.2, 16.3, 16.4, 16.5, 16.8, 16.9, 17.10_

- [ ] 14. Final checkpoint - Ensure all tests pass
  - Run `./dev check`, `./dev test-scripts`, and `./dev deny`; ensure all tests pass, and ask the user if questions arise.

## Notes

- Tasks marked with `*` are optional test tasks and can be skipped for a faster MVP. Core implementation tasks are never optional.
- Each task references the requirements it covers; the design's Properties 1 to 16 map one-to-one to the property-test tasks.
- Checkpoints are verification gates only. No task implements game-facing behavior, launches NMS/pyMHF, modifies saves, or edits the `diagnosis-probes` spec/task list.

## Task Dependency Graph

```json
{
  "waves": [
    { "id": 0, "tasks": ["1.1"] },
    { "id": 1, "tasks": ["1.2", "1.4", "2.1", "3.1", "4.1", "5.1"] },
    { "id": 2, "tasks": ["1.3", "2.3", "3.3", "4.2", "5.5", "7.1", "8.3", "11.1", "11.2", "11.3", "11.4", "11.5", "11.6", "11.7"] },
    { "id": 3, "tasks": ["2.2", "2.4", "3.2", "3.4", "3.5", "4.3", "4.4", "5.2", "5.3", "5.4", "5.6", "6.1", "7.2", "7.3", "7.4", "8.1", "8.4", "8.5", "11.8"] },
    { "id": 4, "tasks": ["6.2", "6.3", "7.5", "8.2", "8.6", "9.1"] },
    { "id": 5, "tasks": ["6.4", "9.2", "9.3", "10.1"] },
    { "id": 6, "tasks": ["9.4", "10.2", "10.3", "10.4"] },
    { "id": 7, "tasks": ["10.5"] },
    { "id": 8, "tasks": ["10.6", "10.7", "10.8"] },
    { "id": 9, "tasks": ["12.1"] },
    { "id": 10, "tasks": ["12.2"] },
    { "id": 11, "tasks": ["12.3"] },
    { "id": 12, "tasks": ["13.1", "13.2", "13.3", "13.4", "13.5", "13.6"] },
    { "id": 13, "tasks": ["14"] }
  ]
}
```
