# Implementation Plan: probe-workbench

## Overview

Evolve the existing `iss-companion` crate into the Probe Workbench. Build the pure logic first in `iss-logic` (pipeline, runner parsing, auto-registration, screenshot rules, theme/contrast, checker, and the two schema bumps), then the single Process_Runner, the Windows platform adapters, and the reworked egui UI in `iss-companion`. Finish with the schema-2 checklist data and the documentation and decision record. Each task builds on the previous ones and ends by wiring new logic into the running application.

Rules that apply to every task:
- Run Rust tests with `./dev test` and `./dev check`. Property tests run at least 256 cases and carry `// Feature: probe-workbench, Property N: <title>` plus `/// **Validates: Requirements …**`.
- Put universal properties in `crates/iss-logic/tests/workbench_*_props.rs`; keep them free of Windows, game, GUI, process, and real-filesystem dependencies.
- Use `tempfile` fixtures and injected process launcher, clocks, directory listers, known-folder resolvers, and font availability for I/O and GUI integration tests in `crates/iss-companion/tests/`. Never read or write the real game, saves, `NMS-Save-Backups`, real Probe output, or `probes/.venv`, and never launch NMS, pyMHF, Steam, or a real `probe-run`.
- Start child processes only through `platform/process_runner.rs`, only for the Allowlisted_Commands, and always with argument arrays. Keep the forbidden-capability scan rejecting hooks, input synthesis, memory access, screen capture, global hotkeys, and launch targets outside the allowlist.
- The agent runs `probe-run` only with `-DryRun`. Probe_Sessions remain user actions on the backed-up Test_Save.

## Tasks

- [ ] 1. Set up dependencies and the `workbench` task
  - [ ] 1.1 Add Workbench dependencies and features
    - In the root `Cargo.toml`, add the `windows-sys` features the Workbench needs (console allocation and `SW_SHOWMINNOACTIVE`, job objects, process creation flags, and `SHGetKnownFolderPath`) to the workspace `windows-sys` entry, and enable them in `crates/iss-companion/Cargo.toml` under the existing `cfg(windows)` block
    - Update `Cargo.lock`; run `./dev build` and `./dev deny`, resolving any new license or advisory finding without weakening the safety checks
    - _Requirements: 2.1, 8.3, 14.2_
  - [ ] 1.2 Add the `workbench` Dev_Task and `companion` alias
    - In `tools/dev.ps1`, add a `workbench` task that builds `iss-companion` with `CARGO_TARGET_DIR` set to a git-ignored staged directory under `.iss\workbench\build` (outside `target\`) and then runs the staged `iss-companion.exe`, forwarding `-Session`, `-OutputRoot`, `-Checklists`, and `-RepoRoot` as the clap long options
    - Make `companion` dispatch to the same `workbench` implementation
    - _Requirements: 3.1, 3.2, 3.3_
  - [ ]* 1.3 Add Pester coverage for the new dispatch
    - Extend `tools/tests/dev-bridge.Tests.ps1` with `workbench` and `companion` dispatch, staged target-directory selection, forwarded arguments, and argument preservation for paths with spaces and apostrophes under `TestDrive:`
    - _Requirements: 3.1, 3.2, 24.7_

- [ ] 2. Make the Probe_Runner report machine-readable results
  - [ ] 2.1 Add `-ResultJson` and set `interactive_console = false`
    - In `tools/lib/ProbeRun.psm1`, add a `-ResultJson` switch that writes one `ISS-PROBE-RUN-JSON ` prefixed single-line JSON object for each gate stage and for the final result, keeping the existing human lines and the final `DONE rc=<n>`
    - Include in the Runner_Result the schema, success, exit code, dry-run flag, failure code and reason, Game_Build, nmspy, Build_Mismatch, AllowBuildMismatch, probes, session id, session directory, backup directory, mods directory, and the Game_Launch specification from `Get-ProbeRunPymhfCommand`, reporting the launch specification unavailable when `pymhf.exe` is missing
    - Set `interactive_console = false` in the `[pymhf]` table written by `New-ProbeRunPymhfConfig`
    - Add and forward `-ResultJson` in `tools/probe-run.ps1`; keep `-DryRun` write-free
    - _Requirements: 6.1, 6.2, 6.3, 6.4, 6.5, 6.6, 6.7, 6.8, 6.9, 6.10_
  - [ ]* 2.2 Add Pester coverage for the runner result
    - Extend `tools/tests/probe-run.Tests.ps1` with `-ResultJson` events and results for success, each gate failure, Build_Mismatch, a dry run, a missing `pymhf.exe`, and paths with spaces and apostrophes, and assert `interactive_console = false`, all under `TestDrive:`
    - _Requirements: 24.7_

- [ ] 3. Record the Steam directory in the doctor
  - [ ] 3.1 Write `steam_dir` to `.iss/local.toml`
    - In `crates/iss-tools/src/doctor/`, carry the discovered Steam installation path from `steam.rs` into the `LocalConfig` written by `mod.rs`/`report.rs` as a `steam_dir` field, leaving it empty when Steam was not found
    - _Requirements: 14.1_
  - [ ]* 3.2 Add a doctor unit test for `steam_dir`
    - Add a test that the doctor writes `steam_dir` from a temporary Steam tree and omits it when discovery fails
    - _Requirements: 24.8_

- [ ] 4. Implement the pipeline state machine
  - [ ] 4.1 Implement `iss_logic::workbench_pipeline`
    - Add `PipelineStep`, `AttemptOutcome`, `Attempt`, `PreflightAck`, `Confirmation`, and `PipelineRecord`, with `required_steps`, `step_enabled`, `next_actionable`, `append_attempt` (append-only), and `change_probe` (keep the old record, start a new one)
    - Make `step_enabled` require every earlier required step's latest attempt to be passed and the Build_Mismatch step confirmed when required; expose no time, focus, or log transition
    - Export from `lib.rs` and add unit tests for the enablement table and the Build_Mismatch gate
    - _Requirements: 4.1, 4.2, 4.3, 4.4, 4.5, 4.6, 4.7, 4.8, 4.9, 4.10, 7.1, 7.2_
  - [ ]* 4.2 Write the pipeline property test
    - **Property 1: Pipeline enablement and append-only history**
    - **Validates: Requirements 4.3, 4.4, 4.5, 4.7, 4.9, 7.1, 7.2**
    - File: `crates/iss-logic/tests/workbench_pipeline_props.rs`

- [ ] 5. Implement runner parsing and command arguments
  - [ ] 5.1 Implement `iss_logic::workbench_runner`
    - Add `RunnerEvent`, `RunnerResult`, `GameLaunchSpec`, and `RunnerFailureCode` with serde, `parse_runner_line` that decodes only `ISS-PROBE-RUN-JSON ` lines, and `validate_result` returning an `AttachPlan` or a `RunnerRejection` carrying expected and observed session id and directory
    - Add the pure Allowlisted_Command argument builder that produces a `Vec<String>` for each Dev_Task and the Game_Launch, preserving every path element exactly
    - Export from `lib.rs` and add unit tests for the failure-code mapping and for a mixed stdout stream
    - _Requirements: 2.1, 2.2, 6.1, 6.4, 6.7, 6.10, 7.5, 7.6, 7.7_
  - [ ]* 5.2 Write the runner round-trip property test
    - **Property 2: Runner line round trip and prefix isolation**
    - **Validates: Requirements 6.1, 6.2, 6.4, 6.10**
    - File: `crates/iss-logic/tests/workbench_runner_props.rs`
  - [ ]* 5.3 Write the runner validation property test
    - **Property 3: Runner result validation and attach rejection**
    - **Validates: Requirements 6.6, 7.5, 7.6, 7.7**
    - File: `crates/iss-logic/tests/workbench_runner_validate_props.rs`
  - [ ]* 5.4 Write the argument-preservation property test
    - **Property 17: Argument-list preservation**
    - **Validates: Requirements 2.2**
    - File: `crates/iss-logic/tests/workbench_command_props.rs`

- [ ] 6. Implement Auto_Registration logic
  - [ ] 6.1 Implement `iss_logic::workbench_registration`
    - Add `Registrable`, `RegistrationRule`, `AutoDecision`, `Registration`, and `RegistrationLedger`, with `classify` (register only a unique live target, else pending with a reason; backlog always pending), `suggested_step`, `undo`, `reassign`, and the Marker cascade that returns grouped snapshots to pending
    - Keep one current registration per observation and never create, number, or alter a Marker or Probe_Snapshot
    - Export from `lib.rs` and add unit tests for each rule and the cascade
    - _Requirements: 11.1, 11.2, 11.3, 11.4, 11.5, 11.6, 11.7, 11.8, 11.10, 11.11, 11.12, 12.1, 12.2, 12.3, 12.4, 12.5, 12.6, 12.7_
  - [ ]* 6.2 Write the classifier property test
    - **Property 4: Auto_Registration registers only a unique live target**
    - **Validates: Requirements 11.1, 11.2, 11.3, 11.4, 11.6, 11.7, 11.11, 11.12**
    - File: `crates/iss-logic/tests/workbench_registration_props.rs`
  - [ ]* 6.3 Write the ledger property test
    - **Property 5: Registration ledger, cascade, and resume**
    - **Validates: Requirements 11.10, 12.2, 12.3, 12.4, 12.5, 12.6, 12.7**
    - File: `crates/iss-logic/tests/workbench_ledger_props.rs`

- [ ] 7. Implement screenshot discovery and correlation logic
  - [ ] 7.1 Implement `iss_logic::workbench_screenshot`
    - Add `CandidateMeta`, `CandidateState`, `is_candidate`, `suggest_step`, `suggest_observations`, and `Suggestion`, applying the extension, absence-at-watch-start, capture-time, and stability rules and the navigation-history and time-window correlation
    - Export from `lib.rs` and add unit tests for each eligibility clause and the window boundaries
    - _Requirements: 14.8, 15.2, 15.3, 15.4, 15.5_
  - [ ]* 7.2 Write the candidate eligibility property test
    - **Property 6: Screenshot candidate eligibility**
    - **Validates: Requirements 14.8**
    - File: `crates/iss-logic/tests/workbench_screenshot_props.rs`
  - [ ]* 7.3 Write the correlation property test
    - **Property 7: Screenshot correlation**
    - **Validates: Requirements 15.2, 15.3, 15.4, 15.5**
    - File: `crates/iss-logic/tests/workbench_correlation_props.rs`

- [ ] 8. Implement checker-result and Session_End logic
  - [ ] 8.1 Implement `iss_logic::workbench_checker`
    - Add `CheckerResult`, `CheckerReport`, `parse_probe_check`, `checker_passed`, `is_stale`, and the pure `session_end` predicate over the close-record, process-exit, and idle-duration state
    - Export from `lib.rs` and add unit tests for valid, non-JSON, and failing probe-check output and for the 5-second idle threshold
    - _Requirements: 9.3, 10.4, 10.5, 10.6, 10.7, 10.8_
  - [ ]* 8.2 Write the Session_End property test
    - **Property 8: Session_End detection**
    - **Validates: Requirements 9.3**
    - File: `crates/iss-logic/tests/workbench_session_end_props.rs`
  - [ ]* 8.3 Write the checker property test
    - **Property 9: Checker pass predicate and staleness**
    - **Validates: Requirements 10.5, 10.6, 10.7**
    - File: `crates/iss-logic/tests/workbench_checker_props.rs`

- [ ] 9. Implement theme, contrast, duration, glyphs, and badges
  - [ ] 9.1 Implement `iss_logic::workbench_theme`
    - Add `Theme`, `Palette`, `relative_luminance`, `contrast_ratio`, `check_palette`, the Dark and Light palettes that pass AA, `format_duration`, `escape_undrawable`, `BadgeShape`, and `status_label`
    - Export from `lib.rs` and add unit tests asserting each delivered palette passes `check_palette` and the status-label and missing-evidence phrasing
    - _Requirements: 9.5, 17.6, 17.7, 17.8, 18.3, 18.4, 19.1, 19.2, 19.3_
  - [ ]* 9.2 Write the contrast property test
    - **Property 10: Contrast ratio**
    - **Validates: Requirements 18.3, 18.4**
    - File: `crates/iss-logic/tests/workbench_contrast_props.rs`
  - [ ]* 9.3 Write the duration-formatting property test
    - **Property 11: Duration formatting**
    - **Validates: Requirements 9.5, 17.6**
    - File: `crates/iss-logic/tests/workbench_duration_props.rs`
  - [ ]* 9.4 Write the glyph-escaping property test
    - **Property 12: Glyph escaping and ASCII identity**
    - **Validates: Requirements 16.10, 19.1**
    - File: `crates/iss-logic/tests/workbench_glyph_props.rs`
  - [ ]* 9.5 Write the badge-distinctness property test
    - **Property 13: Status badge distinctness**
    - **Validates: Requirements 17.7, 19.2, 19.3**
    - File: `crates/iss-logic/tests/workbench_badge_props.rs`

- [ ] 10. Implement Run_Record schema 2 and migration
  - [ ] 10.1 Extend `iss_logic::companion_run` to schema 2
    - Raise the written schema to 2, accept 1 and 2 on read, and add the optional pipeline summary, Game_Launch record, Session_End, Checker_Results, registration provenance and revisions, Pending_Observations, Navigation_History, screenshot source metadata, and legacy probe-check fields
    - Add `migrate_from_schema_1` that preserves a byte-identical copy, keeps the legacy status without converting it, and records the migration and copy SHA-256; open a record with an unknown schema read-only
    - Add unit tests for a concrete schema-2 record and the migration
    - _Requirements: 10.9, 21.1, 21.3, 21.4, 21.5, 21.6_
  - [ ]* 10.2 Write the run-record property test
    - **Property 14: Run_Record schema 2 round trip and schema 1 migration**
    - **Validates: Requirements 21.1, 21.2, 21.3, 21.4, 21.5**
    - File: `crates/iss-logic/tests/workbench_run_schema_props.rs`

- [ ] 11. Implement Checklist_Definition schema 2
  - [ ] 11.1 Extend `iss_logic::companion_checklist` to schema 2
    - Accept `schema = 2`, add the `pipeline` and `checker` field sources with their pointers, and reject those sources under schema 1 naming the field; keep the derived provenance and non-editable rule
    - Add unit tests for the new sources and the schema-1 rejection
    - _Requirements: 22.1, 22.2, 22.3, 22.5_
  - [ ]* 11.2 Write the checklist-schema property test
    - **Property 15: Checklist schema 2 round trip and source rejection**
    - **Validates: Requirements 22.1, 22.3, 22.4, 22.5**
    - File: `crates/iss-logic/tests/workbench_checklist_schema_props.rs`

- [ ] 12. Implement the Workbench state store
  - [ ] 12.1 Implement `iss_logic::workbench_state`
    - Add the settings model, defaults, the parse-or-default loader, and the path authorization that extends the confinement predicate to the Workbench_State_Directory and refuses a reparse-point ancestor or a Protected_Root resolution
    - Export from `lib.rs` and add unit tests for the authorization and the malformed-settings default
    - _Requirements: 20.1, 20.2, 20.3, 20.4_
  - [ ]* 12.2 Write the state-authorization property test
    - **Property 16: Workbench state authorization and settings round trip**
    - **Validates: Requirements 20.2, 20.3, 20.4**
    - File: `crates/iss-logic/tests/workbench_state_props.rs`
  - [ ] 12.3 Implement `iss-companion/src/state_store.rs`
    - Read and write `.iss/workbench/` settings and not-yet-attached Pipeline_Records atomically through the authorization from task 12.1, keeping originals unchanged when a record is copied into a Run_Directory
    - _Requirements: 20.1, 20.2, 20.5_

- [ ] 13. Checkpoint - logic complete
  - Run `./dev check` and `./dev test-scripts`; ensure all tests pass, ask the user if questions arise.

- [ ] 14. Implement the Process_Runner and update the capability scan
  - [ ] 14.1 Implement `platform/process_runner.rs`
    - Add the `ProcessRunner` trait and a Windows implementation that starts PowerShell 7 by its verified full 64-bit path for Check children with piped output, no window, and a kill-on-close job object; cancels and times out by terminating the job; spawns the Game_Launch with inherited stdio, `CREATE_NEW_CONSOLE | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB`, and `SW_SHOWMINNOACTIVE`, reporting a refused breakaway as a launch error; and opens one folder in Explorer without waiting
    - Add a test implementation with injected outcomes and streamed lines; export the trait and specs from `platform/mod.rs`
    - _Requirements: 2.3, 2.4, 2.5, 2.6, 2.7, 2.8, 2.9, 2.10, 2.11, 2.12, 2.13, 2.14, 8.1, 8.2, 8.3, 8.4, 8.5, 8.6, 15.9, 15.10_
  - [ ] 14.2 Extend the forbidden-capability source scan
    - Allow process-launch constructs only in `process_runner.rs`, allow launch targets only from the Allowlisted_Commands (`dev.ps1`, `pymhf.exe`, `explorer.exe`), keep `NMS.exe`, Steam URLs, DLL loaders, and `rundll32` forbidden as targets everywhere else, keep hooks, input synthesis, memory access, screen capture, and global hotkeys forbidden, and restrict the `windows-sys` features to the explicit allowlist from task 1.1
    - _Requirements: 24.4_
  - [ ]* 14.3 Write Process_Runner integration tests
    - Use a test-only stand-in child that runs no game, pyMHF, or probe code to verify streaming, process-tree cancellation and timeout, that the Game_Launch start method gives the child a console screen buffer, and that a refused breakaway falls back to the launch error
    - _Requirements: 24.1, 24.2, 24.6_

- [ ] 15. Implement the Windows platform adapters
  - [ ] 15.1 Add known folders, fonts, and theme adapters
    - Add `platform/known_folders.rs` (`SHGetKnownFolderPath` for Screenshots, Captures, and Videos, and Steam `userdata` enumeration from `steam_dir`), `platform/fonts.rs` (UI and monospace font discovery with a bundled-font fallback), and `platform/theme.rs` (Windows light/dark mode, high contrast, and system colors), each behind an injectable trait with a test implementation; export them from `platform/mod.rs`
    - _Requirements: 14.2, 14.3, 14.4, 18.1, 18.2, 19.4, 19.5_

- [ ] 16. Wire pipeline orchestration and Run_Record creation
  - [ ] 16.1 Implement `iss-companion/src/pipeline.rs` and attach on a passed real run
    - Drive the Pipeline through the Process_Runner and `workbench_pipeline`, stream Check_Child output, store attempts and output in the `pipeline/` folder with truncation notes, withhold cancel after the backup stage, parse the Runner_Result, gate the Build_Mismatch confirmation, and on a passed real run run `validate_result`, create the Run_Record through `RunStore`, and copy the Pipeline_Record and its output into the Run_Directory; wire it into `app.rs`
    - _Requirements: 2.7, 2.8, 2.12, 4.1, 4.2, 4.3, 4.4, 4.5, 4.10, 5.1, 5.2, 5.3, 5.4, 7.3, 7.4, 7.8, 8.7, 8.8, 20.5, 21.1, 22.6_
  - [ ]* 16.2 Write pipeline orchestration integration tests
    - Use the injected Process_Runner and temp fixtures to verify the stop-at-first-failure order, Build_Mismatch gating, attach-and-create on a passed real run, Pipeline_Record copy with SHA-256, and the in-`target/` self-lock guard with a stubbed staged build
    - _Requirements: 3.3, 3.4, 3.5, 24.1, 24.2_

- [ ] 17. Implement screenshot folder watching and the tray
  - [ ] 17.1 Implement `screenshots/watch.rs` and the tray wiring
    - List enabled Screenshot_Source_Folders at most once per second through an injected directory lister, apply `is_candidate`, drive the tray with `suggest_step`/`suggest_observations`, attach with one click through the existing screenshot import, record source metadata, open a folder only on a user action, and keep the explicit paste and file-picker import; wire into `app.rs`
    - _Requirements: 14.5, 14.6, 14.7, 14.9, 15.1, 15.6, 15.7, 15.8, 15.11_
  - [ ]* 17.2 Write screenshot-watch integration tests
    - Use synthetic Steam, Screenshots, and Captures trees and an injected known-folder resolver to verify discovery, candidate detection across stable listings, tray suggestions, and that originals are never modified
    - _Requirements: 24.1, 24.2_

- [ ] 18. Apply the theme, fonts, and status badges in the UI
  - [ ] 18.1 Implement `ui/theme.rs` and status badges
    - Apply the selected Palette, the text-size multiplier, the spacing option, the discovered fonts, and the system colors under high contrast; draw vector Status_Badges with text labels; render undrawable log characters through `escape_undrawable`; wire into `app.rs` and the settings view
    - _Requirements: 16.10, 18.1, 18.2, 18.5, 18.6, 18.8, 18.12, 19.2, 19.3, 19.4, 19.5_
  - [ ]* 18.2 Write headless theme and badge tests
    - Render views with the Light, Dark, and a synthetic high-contrast palette and with egui's missing-glyph policy set to fail, asserting non-color status and badge distinctness
    - _Requirements: 24.5_

- [ ] 19. Rebuild the Log_Viewer
  - [ ] 19.1 Implement the dockable, searchable `ui/log_view.rs`
    - Make the viewer dockable right or bottom, resizable by a keyboard-reachable splitter, monospace, with at least 70 percent of its height for records, follow/pause, kind/probe/marker/step filters, text search, record-JSON view, copy, viewport-height virtualization, and the collapsible integrity summary; persist placement in the settings
    - _Requirements: 16.1, 16.2, 16.3, 16.4, 16.5, 16.6, 16.7, 16.8, 16.9, 16.11_
  - [ ]* 19.2 Write headless Log_Viewer tests
    - Verify the height share, virtualization count independent of total records, filters, search, and that new records do not move the reading position
    - _Requirements: 24.5_

- [ ] 20. Rebuild the observation summary, status bar, and step rows
  - [ ] 20.1 Implement `ui/observation_summary.rs`, `ui/status_bar.rs`, and the step rows
    - Show only the current step's declared observations with required and registered counts and a collapsed one-line form, a two-line non-clipping status bar with `format_duration`, plain-language labels, and single-row steps with a Status_Badge and a status second line and no inline buttons; apply the single-column reflow below 720 points
    - _Requirements: 17.1, 17.2, 17.3, 17.4, 17.5, 17.6, 17.7, 17.8, 17.9, 17.10, 18.7_
  - [ ]* 20.2 Write headless summary and reflow tests
    - Verify the collapsed summary line, the two-line status bar without clipping, single-row step selection, and single-column reflow at a narrow width
    - _Requirements: 24.5_

- [ ] 21. Wire the pipeline UI, auto-registration, Session_End, and automatic probe-check
  - [ ] 21.1 Implement `ui/pipeline.rs`, `ui/screenshot_tray.rs`, `ui/settings.rs`, and the app wiring
    - Render the guided Pipeline with per-step action controls and evidence, mark Live versus Backlog records and apply `classify` to register to the current step with pending/undo/reassign and the app-local F8/F6 actions, hold focus during a session, detect Session_End, run `probe-check` automatically and on demand and record the Checker_Result, and expose theme, text-size, spacing, folder, and font settings; apply the 2-point focus indicator scrolled into view and 24-by-24 targets
    - _Requirements: 8.9, 8.10, 8.11, 9.1, 9.2, 9.4, 9.5, 10.1, 10.2, 10.3, 11.9, 13.1, 13.2, 13.3, 18.9, 18.10, 18.11_
  - [ ]* 21.2 Write headless pipeline, tray, and accessibility tests
    - Verify keyboard-only operation of the Pipeline, that auto-registration and new records never request focus or complete a step, app-local action focus scope, focus visibility and target size, and keyboard-only tray attachment, at 100, 150, and 200 percent text size
    - _Requirements: 13.1, 24.1, 24.2, 24.5_

- [ ] 22. Checkpoint - application complete
  - Run `./dev check` and `./dev test-scripts`; ensure all tests pass, ask the user if questions arise.

- [ ] 23. Move the delivered checklists to schema 2
  - [ ] 23.1 Convert the six Checklist_Definitions
    - Update `docs/testing/checklists/inventory_layout.toml`, `reach_watch.toml`, `take_trace.toml`, `picker_scroll.toml`, `item_names.toml`, and `entry_points.toml` to `schema = 2` with incremented versions, replacing the user-typed check, dry-run, real-run, launch-command, and probe-check count fields with `pipeline` and `checker` fields and keeping Test_Save, game UI, Cross_Check, and review fields as `user`
    - _Requirements: 22.6_
  - [ ]* 23.2 Update the delivered-definition tests
    - Extend `crates/iss-companion/tests/checklist_definitions.rs` to load the six schema-2 files and a synthetic schema-2 future-probe definition and to assert the `pipeline` and `checker` field sources
    - _Requirements: 24.1, 24.5_

- [ ] 24. Write the decision record and documentation
  - [ ] 24.1 Add ADR-0011 and update the procedures and steering
    - Add `docs/design/ADR-0011-*.md` recording the superseded `probe-session-companion` requirements, the allowlist, the no-stop Game_Launch rule, `interactive_console = false`, and the focus rule, and that ADR-0003 and ADR-0010 still apply; update `docs/testing/probe-sessions.md`, `docs/testing/checklist-template.md`, `docs/testing/companion-accessibility-review.md`, `.kiro/steering/tech.md`, `structure.md`, `testing.md`, `crates/README.md`, `probes/README.md`, `docs/README.md`, and `docs/testing/checklists/README.md`
    - _Requirements: 23.1, 23.2, 23.3, 23.4, 23.5_

- [ ] 25. Final checkpoint - full verification
  - Run `./dev check`, `./dev test-scripts`, and `./dev deny`; ensure all tests pass, ask the user if questions arise.

## Notes

- Tasks marked with `*` are optional test tasks and are not implemented by a coding agent unless requested; the core implementation tasks are never optional.
- Each property test implements exactly one design property, runs at least 256 cases, and carries the feature, property number, and `**Validates**` annotation.
- The pure logic lands in `iss-logic` first so the UI tasks wire finished, tested behavior into the application. Checkpoints validate incrementally.
- Process launching exists only in `platform/process_runner.rs`; the capability scan in task 14.2 enforces that boundary.

## Task Dependency Graph

```json
{
  "waves": [
    { "id": 0, "tasks": ["1.1"] },
    { "id": 1, "tasks": ["1.2", "2.1", "3.1", "10.1", "11.1"] },
    { "id": 2, "tasks": ["1.3", "2.2", "3.2", "10.2", "11.2", "4.1"] },
    { "id": 3, "tasks": ["5.1", "4.2"] },
    { "id": 4, "tasks": ["6.1", "5.2", "5.3", "5.4"] },
    { "id": 5, "tasks": ["7.1", "6.2", "6.3"] },
    { "id": 6, "tasks": ["8.1", "7.2", "7.3"] },
    { "id": 7, "tasks": ["9.1", "8.2", "8.3"] },
    { "id": 8, "tasks": ["12.1", "9.2", "9.3", "9.4", "9.5"] },
    { "id": 9, "tasks": ["12.3", "12.2"] },
    { "id": 10, "tasks": ["13"] },
    { "id": 11, "tasks": ["14.1"] },
    { "id": 12, "tasks": ["14.2", "14.3", "15.1"] },
    { "id": 13, "tasks": ["16.1"] },
    { "id": 14, "tasks": ["16.2", "17.1"] },
    { "id": 15, "tasks": ["17.2", "18.1"] },
    { "id": 16, "tasks": ["18.2", "19.1"] },
    { "id": 17, "tasks": ["19.2", "20.1"] },
    { "id": 18, "tasks": ["20.2", "21.1"] },
    { "id": 19, "tasks": ["21.2"] },
    { "id": 20, "tasks": ["22"] },
    { "id": 21, "tasks": ["23.1", "24.1"] },
    { "id": 22, "tasks": ["23.2"] },
    { "id": 23, "tasks": ["25"] }
  ]
}
```
