# Design Document: probe-workbench

## Overview

probe-workbench evolves the `iss-companion` crate from a read-only side companion into the Probe Workbench: the tool a developer uses to run a whole Probe_Session. It keeps the crate name, the `iss-companion.exe` binary, and the `probes/output/<session-id>/companion/<run-id>/` output area, so existing Run_Records and path rules remain valid, and it renames the window to "ISS Probe Workbench".

The Workbench adds four capabilities on top of the existing Companion:

1. A **guided pipeline** that runs `./dev check`, `./dev test-probes`, a dry-run `probe-run`, a real `probe-run`, the pyMHF Game_Launch, and `./dev probe-check`, each only on an explicit user click, stopping at the first failure and keeping every output as evidence.
2. **Auto_Registration** of the Markers and Probe_Snapshots the probe writes to the live log, attached to the current step when exactly one target is plausible, with pending, undo, and reassign and no keyboard capture.
3. **Read-only screenshot folder watching** for Steam, Windows, and Xbox Game Bar captures, with a tray that suggests the step and observation by time correlation and attaches with one click.
4. An **accessible, readable UI**: Light/Dark/System themes meeting WCAG 2.2 AA, a guaranteed-glyph status system, a large resizable Log_Viewer, a compact observation summary, and plain-language status.

The safety boundary stays narrow. The only new power is starting a short allowlist of child processes on explicit user action, through a single Process_Runner module. The Workbench never reads game memory, installs hooks, registers global hotkeys, synthesizes input, captures the screen, enumerates processes, restores saves, or stops the game. The existing Probe_Runner, doctor, signature scanner, and `backup-saves` stay the only implementation of the session gates; the Workbench calls them and records their output.

As in `probe-session-companion`, every decision that can be tested without a GUI lives in `iss-logic`: the pipeline state machine, runner-result parsing, auto-registration, screenshot discovery and correlation, contrast and palette math, duration formatting, glyph escaping, the Run_Record and Checklist_Definition schema changes, and checker-result parsing. The `iss-companion` crate owns the egui UI, the Process_Runner, folder watching, the Windows platform code, and the Workbench state store.

### Key decisions

| Decision | Choice | Reason |
|----------|--------|--------|
| Crate, binary, output folder | Keep `iss-companion`, `iss-companion.exe`, and `companion/<run-id>/`; retitle the window | Existing Run_Records, `SessionPaths`, and the output-root rules stay valid; only the product name changes (Requirement 25 confirmed decisions). |
| New task | `./dev workbench` builds into a staged target directory and launches from it; `./dev companion` is an alias | A running `.exe` under `target/` is locked, so `cargo test --workspace` inside `./dev check` would fail; the Staged_Build moves the running binary out of the default `target/` (Requirement 3). |
| Process launching | One `platform/process_runner.rs` module, an injected `ProcessRunner` trait, and a fixed Allowlisted_Command set | The forbidden-capability scan can allow process launch in exactly one module and reject it everywhere else (Requirement 2, 24.4). |
| Check children | Spawned with piped stdout/stderr, assigned to a per-child kill-on-close job object, line-streamed to the UI | Lets the UI stream output and cancel the whole process tree deterministically (Requirement 2.7, 2.10, 2.11). |
| Game_Launch | `CREATE_NEW_CONSOLE | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB`, `SW_SHOWMINNOACTIVE`, inherited (not redirected) stdio, no job assignment | pyMHF 0.2.5 imports `questionary`, which makes prompt_toolkit build a Windows console output object; a redirected or null stdout makes that fail, so pyMHF needs a real console. Breakaway keeps NMS alive when the Workbench closes. Inherited stdio avoids `STARTF_USESTDHANDLES`, so the new console supplies real screen buffers. |
| Runner contract | `probe-run.ps1 -ResultJson` emits `ISS-PROBE-RUN-JSON <json>` event and result lines beside the human text | The Workbench reads data, not human text, for the session id, directory, and launch command (Requirement 6). |
| pyMHF console | The runner writes `interactive_console = false` into every session `mods/pymhf.toml` | A Workbench-started pyMHF would exit (and close NMS) when its stdin ends, and the in-game Python prompt is write-capable; disabling it keeps sessions observe-only (Requirement 6.9, confirmed decision 1). |
| Auto_Registration | Pure classifier over the current step, the record, the checklist, and existing registrations; registers only on a unique plausible target | No keyboard capture is needed and no observation is ever invented or silently chosen (Requirement 11, decision A). |
| Screenshots | Read-only folder listing with an injected lister and known-folder resolver; a tray with time-correlated suggestions; copy on explicit attach | Steam F12 ignores a non-foreground app and opening Explorer would steal focus, so watching is passive and never auto-opens a window (Requirement 14, 15, decision B). |
| Theme and glyphs | Light/Dark/System palettes with computed WCAG contrast, bundled-or-system fonts, and vector Status_Badges | Fixes the dim text, tofu status boxes, and yellow-on-black headings; a headless test sets egui's missing-glyph policy to panic (Requirement 18, 19). |
| Schemas | Run_Record schema 2 and Checklist_Definition schema 2, both additive, with migration and read-only fallback | New evidence has a versioned home and old Companion runs stay citable (Requirement 21, 22). |
| State | `.iss/workbench/` holds settings and not-yet-attached Pipeline_Records | A second authorized write root under the repo, git-ignored, outside every Protected_Root (Requirement 20). |

### Research findings

- **pyMHF launch and shutdown.** `pymhf run <mods-folder>` reads the session `pymhf.toml`, merges nmspy's configuration (which sets `steam_gameid = 275850` and `start_paused = true`), starts NMS through Steam, injects, and runs. When pyMHF ends after starting the game it terminates the NMS process, and with `interactive_console = true` it ends when its stdin reaches end of file (`run_module` in `probes/.venv/Lib/site-packages/pymhf/main.py`). The Workbench therefore must give the Game_Launch its own console and never close its stdin. Content was rephrased from the installed sources for compliance.
- **pyMHF needs a console.** Importing `pymhf` builds `questionary` prompts at module scope, and prompt_toolkit 3.0.53 then calls `create_output()`, which on Windows constructs a console output object bound to the standard-output screen buffer; a file, pipe, or `NUL` makes that construction fail. `CREATE_NEW_CONSOLE` with inherited stdio gives pyMHF a fresh console (`prompt_toolkit/output/defaults.py`, `.../output/win32.py`).
- **New console vs. redirected stdio in Rust.** `std::process::Command` sets `STARTF_USESTDHANDLES` only when stdio is piped or nulled; with inherited stdio and `CREATE_NEW_CONSOLE` the child allocates a usable console. Sources: [std CommandExt](https://doc.rust-lang.org/std/os/windows/process/trait.CommandExt.html) and [rust-lang/rust#105203](https://github.com/rust-lang/rust/issues/105203). `creation_flags` and `show_window` are stable (since 1.16.0); no nightly API is needed.
- **Job breakaway.** A child started with `CREATE_BREAKAWAY_FROM_JOB` leaves the Workbench's job only if that job allows breakaway; otherwise `CreateProcess` fails with access denied, which the Workbench treats as the fallback case ([Job Objects](https://learn.microsoft.com/en-ca/windows/win32/procthread/job-objects)).
- **Screenshot folders.** Steam overlay screenshots live under `<steam>\userdata\<account>\760\remote\275850\screenshots`; Win+PrtScn uses the Windows Screenshots known folder (`FOLDERID_Screenshots`); Xbox Game Bar uses the Captures known folder or `Videos\Captures`. All resolve through `SHGetKnownFolderPath`, honoring redirection ([Known Folders](https://learn.microsoft.com/en-ca/windows/win32/shell/known-folders)). Content was rephrased for compliance.
- **egui 0.38 glyph handling.** `epaint::text::Fonts::has_glyph` reports whether the installed fonts can draw a character, and `MissingGlyphPolicy::Panic` makes a missing glyph fail instead of drawing tofu, which the headless tests use ([epaint Fonts](https://docs.rs/epaint/0.38.0/epaint/text/struct.Fonts.html)).
- **WCAG 2.2 contrast.** The ratio is `(L1 + 0.05) / (L2 + 0.05)` over relative luminances `0.2126 R + 0.7152 G + 0.0722 B` of linearized sRGB channels, using the 0.04045 threshold ([Relative luminance](https://www.w3.org/WAI/WCAG21/Understanding/relative-luminance.html)). A spreadsheet computation confirmed the chosen Dark and Light palettes clear 4.5:1 for body text and 3:1 for borders and focus on every background they use.

## Architecture

```mermaid
flowchart TB
    subgraph Repo["Repository (committed)"]
        DEV["tools/dev.ps1 (workbench task)"]
        PR["tools/probe-run.ps1 + ProbeRun.psm1 (-ResultJson)"]
        DOC["iss-tools doctor (writes steam_dir)"]
        CHK["iss-tools probe-check (--format json)"]
        CL["docs/testing/checklists/*.toml (schema 2)"]
        LOGIC["iss-logic: pipeline, runner, registration, screenshot, theme, run, checklist, checker"]
    end
    subgraph App["iss-companion (Workbench process)"]
        UI["egui views: pipeline, steps, current step, log, tray, settings"]
        PIPE["pipeline orchestration"]
        PROC["platform/process_runner (ONLY launch module)"]
        WATCH["screenshot folder watcher (read-only)"]
        STORE["RunStore + state_store (.iss/workbench)"]
        SAFE["SafetyRoots + Path_Policy"]
        PLAT["platform: known folders, fonts, theme, clock"]
    end
    subgraph Out["probes/output/<session-id> (git-ignored)"]
        META["session.json / session.jsonl (read)"]
        RUN["companion/<run-id>/run-record.json (schema 2)"]
        PIPEOUT["companion/<run-id>/pipeline/ (attempt output, launch logs)"]
        SHOTS["companion/<run-id>/screenshots/"]
    end
    SRC["Steam / Pictures\\Screenshots / Videos\\Captures (read)"]
    GAME["pyMHF + NMS (own console)"]

    UI --> PIPE
    PIPE --> PROC
    PROC -->|"check / test-probes / probe-run / probe-check"| DEV
    DEV --> PR
    DEV --> DOC
    DEV --> CHK
    PROC -->|"Game_Launch (own console, breakaway)"| GAME
    GAME -->|"append"| META
    META -->|"read, shared"| PIPE
    CL -->|"read"| PIPE
    SRC -->|"list, read"| WATCH
    WATCH --> UI
    LOGIC --> PIPE
    LOGIC --> STORE
    SAFE --> STORE
    PIPE --> STORE
    STORE -->|"atomic write"| RUN
    STORE -->|"attempt output, launch logs"| PIPEOUT
    STORE -->|"copy"| SHOTS
    SAFE --> PROC
```

### Process and safety boundaries

- The Workbench is one `iss-companion.exe` process. It has no NMS.py, pyMHF, DLL, overlay, or hook dependency and never opens a process handle, reads memory, or enumerates processes.
- `platform/process_runner.rs` is the only module that starts a child process. Every launch target is an Allowlisted_Command built from a fixed template; no command is ever assembled into a shell string. The forbidden-capability scan permits process-launch constructs only in this module and permits launch targets only from the allowlist.
- Check children run under a per-child Windows job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so cancel and timeout terminate the whole tree. The Game_Launch is never assigned to a job and is started with `CREATE_BREAKAWAY_FROM_JOB` so closing the Workbench cannot end it.
- Every Workbench write goes through the Path_Policy, which extends the `probe-session-companion` confinement to a second root, the Workbench_State_Directory. Reads of session files, checklists, pyMHF logs, `.iss/local.toml`, and Screenshot_Source_Folders are opened read-only with sharing that lets the writers keep writing.

### Pipeline sequence

```mermaid
sequenceDiagram
    participant U as User
    participant W as Workbench
    participant P as Process_Runner
    participant R as probe-run.ps1
    participant G as pyMHF + NMS
    U->>W: Select Probe, acknowledge pre-flight
    U->>W: Run ./dev check
    W->>P: check (job, piped)
    P-->>W: streamed lines, exit code
    U->>W: Run ./dev test-probes
    U->>W: Dry-run probe-run (-ResultJson -DryRun)
    W->>P: probe-run dry
    P->>R: run gates only
    R-->>W: ISS-PROBE-RUN-JSON events + result
    alt Build_Mismatch
        U->>W: Confirm -AllowBuildMismatch
    end
    U->>W: Real probe-run (confirm backup + session write)
    W->>P: probe-run real (-ResultJson)
    R-->>W: Runner_Result (session id, dir, launch spec)
    W->>W: validate, create Run_Record, copy Pipeline_Record
    U->>W: Launch game
    W->>P: Game_Launch (own console, breakaway)
    P->>G: pymhf run <mods>
    G-->>W: session.jsonl grows (read-only tail)
    Note over U,G: In game: F8/F6/F7; Auto_Registration to current step
    U->>G: Quit NMS
    W->>W: Session_End detected
    W->>P: probe-check --format json
    P-->>W: Checker_Result recorded
```

## Components and Interfaces

### 1. Pure `iss-logic` modules

New modules exported from `lib.rs`, all free of Windows, GUI, game, process, and real-filesystem dependencies.

| Module | Responsibility | Representative types and functions |
|--------|----------------|-------------------------------------|
| `workbench_pipeline` | Pipeline state machine, step enablement, Build_Mismatch gating, probe-change, append-only attempts | `PipelineStep`, `AttemptOutcome`, `Attempt`, `PipelineRecord`, `Confirmation`, `step_enabled`, `next_actionable`, `append_attempt`, `change_probe`, `required_steps` |
| `workbench_runner` | Prefixed-JSON Runner_Event/Runner_Result model, line parsing, and attach validation | `RunnerEvent`, `RunnerResult`, `GameLaunchSpec`, `RunnerFailureCode`, `parse_runner_line`, `validate_result`, `AttachPlan`, `RunnerRejection` |
| `workbench_registration` | Auto_Registration classifier, suggested step, undo/reassign/cascade over registrations | `Registrable`, `RegistrationRule`, `AutoDecision`, `classify`, `suggested_step`, `Registration`, `RegistrationLedger`, `undo`, `reassign` |
| `workbench_screenshot` | Candidate eligibility and step/observation time correlation | `CandidateMeta`, `CandidateState`, `is_candidate`, `suggest_step`, `suggest_observations`, `Suggestion` |
| `workbench_theme` | Palettes, WCAG contrast, duration formatting, glyph escaping, badge shapes, status labels | `Theme`, `Palette`, `relative_luminance`, `contrast_ratio`, `check_palette`, `format_duration`, `escape_undrawable`, `BadgeShape`, `status_label` |
| `workbench_checker` | Checker_Result model and probe-check JSON parsing | `CheckerResult`, `CheckerReport`, `parse_probe_check`, `checker_passed`, `is_stale` |

The Run_Record schema-2 additions live in `companion_run` (its `RunRecord` is the one durable schema) and the field-source additions live in `companion_checklist`, so the existing selector, tail, path, and session modules are reused unchanged.

#### `workbench_pipeline`

`PipelineStep` is an ordered enum: `ProbeSelection`, `Preflight`, `Check`, `TestProbes`, `DryRun`, `BuildMismatchConfirm`, `RealRun`, `RunRecordCreate`, `GameLaunch`, `Attach`. `required_steps` returns the subset that must pass before a later step enables; `BuildMismatchConfirm` is required only when the latest `DryRun` attempt reported `RunnerFailureCode::BuildMismatch`.

```text
AttemptOutcome = Running | Passed | Failed | TimedOut | Cancelled | LaunchError
Attempt { step, args: Vec<String>, cwd, started_at, ended_at: Option, exit_code: Option<i32>,
          outcome, stdout_ref: Option<String>, stderr_ref: Option<String>, truncated: bool }
PipelineRecord { schema: 1, pipeline_id, probe, allow_build_mismatch: bool,
                 preflight: Option<PreflightAck>, build_mismatch_confirmations: Vec<Confirmation>,
                 attempts: Vec<Attempt>, created_at, updated_at, outputs_dir, copied_to: Option<CopyRef> }
```

`step_enabled(record, step)` returns true exactly when every earlier `required_steps` entry has a latest attempt with outcome `Passed` and, for `BuildMismatchConfirm`, when it is required and not yet confirmed. `append_attempt` only pushes; it never edits an earlier attempt. The module exposes no transition for elapsed time, focus, or log activity, so Requirement 4.9 holds by construction.

#### `workbench_runner`

`parse_runner_line(line)` returns `Some(RunnerLine)` only when the line starts with the exact prefix `ISS-PROBE-RUN-JSON ` and the remainder is one JSON object; every other stdout line (including the human text and `DONE rc=<n>`) returns `None`. `RunnerResult` and `RunnerEvent` derive `Serialize`/`Deserialize` so the round-trip property holds. `validate_result(result, output_root)` returns `AttachPlan` when the result is successful, its `session_dir` is the direct child of `output_root` named by `session_id`, and its `GameLaunchSpec` is present; otherwise it returns a `RunnerRejection` that carries both the expected and the observed values. The metadata session-id comparison in Requirement 7.7 reuses `companion_session::compare_identity` once the directory is read.

#### `workbench_registration`

`classify(current_step, registrable, definition, ledger, source)` returns `AutoDecision::Register { step, rule }` only when the registrable observation satisfies exactly one rule target against the current step and that target has a free slot, and `source` is `Live`; otherwise it returns `AutoDecision::Pending { reason }`. The three rules mirror Requirement 11.2 to 11.4: a Marker fills a required-marker slot on the current step; an ungrouped Probe_Snapshot fills its single declared observation on the current step; a Grouped_Snapshot follows the unique step to which its opening Marker is registered. A Backlog observation is always `Pending` with reason `observed-before-attach`. `RegistrationLedger` keeps one current `Registration` per observation plus superseded revisions; `undo` and `reassign` append revisions, and undoing or reassigning a Marker returns every Grouped_Snapshot registered through it to pending. `suggested_step` returns the first checklist step after the current step that declares the observation's selector and has a free slot.

#### `workbench_screenshot`

`is_candidate(meta, watch_start, session_start, previous)` returns `Eligible` only when the extension is `.png`, `.jpg`, or `.jpeg`, the file was absent at `watch_start`, `meta.capture_time >= session_start - 60s`, and its size and modification time equal `previous`'s; otherwise it returns a state naming the failing clause. `suggest_step(nav_history, capture_time)` returns the step current at `capture_time` according to the Navigation_History. `suggest_observations(step, records, capture_time)` returns the step's prompt-associated observations whose record timestamp is within `[capture_time - 120s, capture_time + 2s]`, ordered newest first; the UI preselects when exactly one step, prompt, and observation result and otherwise leaves Attach disabled.

#### `workbench_theme`

`contrast_ratio(a, b)` computes the WCAG ratio from `relative_luminance`. `check_palette(palette)` returns the list of pairs that fail 4.5:1 (body text), 3:1 (large text), or 3:1 (borders, badges, focus); the two delivered palettes pass with no failures. `format_duration(ms)` renders whole seconds below 60 s, `m:ss` below 1 h, and `h:mm` from 1 h, never a raw millisecond count. `escape_undrawable(text, drawable)` maps each character the `drawable` predicate rejects to `[U+XXXX]` and leaves the rest unchanged, so printable ASCII with full coverage is the identity. `BadgeShape` is a pure mapping from a status to a distinct vector shape id.

#### `workbench_checker`

`parse_probe_check(stdout)` returns `Some(CheckerReport)` only when stdout is one probe-check JSON object. `checker_passed(exit_code, report)` is true only when `exit_code == 0` and `report.valid`. `is_stale(result, length, sha256)` is true when the attached log's length or hash differs from the values recorded with the result. The checker never produces a Fact_Entry or Confidence_Tag.

### 2. `companion_run` schema 2

`RUN_RECORD_SCHEMA` becomes `2`. The reader accepts schema 1 and 2; the writer always writes 2. New optional fields, all `#[serde(default)]` so a schema-1-shaped value still parses during migration:

- `pipeline: Option<PipelineSummary>` and the copied `PipelineRecord` reference with its path and SHA-256.
- `game_launch: Option<GameLaunchRecord>` with the argument list, PATH prefix, working directory, start time, process id, end time, exit code, and the recorded pyMHF log-file listing.
- `session_end: Option<SessionEnd>` with the time and cause.
- `checker_results: Vec<CheckerResult>`.
- `pending_observations: Vec<PendingObservation>` and registration provenance (`auto-registered` or `user`) plus revisions on each annotation.
- `navigation_history: Vec<NavigationEntry>`.
- `screenshot_source: Option<ScreenshotSourceMeta>` on each screenshot evidence item.
- `legacy_probe_check: Option<LegacyProbeCheck>` holding a migrated schema-1 user-marked status and its revisions, never converted into a `CheckerResult`.

`migrate_from_schema_1(record, bytes)` produces a schema-2 record, records the migration note and the SHA-256 of the preserved `run-record.schema-1.json`, and moves the old `probe_check` status into `legacy_probe_check`. A record whose schema is neither 1 nor 2 is opened read-only.

### 3. `companion_checklist` schema 2

`schema` accepts `1` or `2`. Two new `FieldSource` variants are valid only in schema 2:

- `FieldSource::Pipeline { pipeline_step, value_pointer }` reads a value from recorded Pipeline_Evidence for a named step.
- `FieldSource::Checker { value_pointer }` reads a value from the latest current Checker_Result.

A schema-1 definition that declares either source is rejected naming the field. Both sources are derived, not user-entered: they carry provenance and the Workbench never lets the user edit them or copy them into a `user` field, reusing the existing provenance rule. Printing and parsing a schema-2 definition is a round-trip.

### 4. `iss-companion` application modules

| Module | Responsibility |
|--------|----------------|
| `platform/process_runner.rs` | The only process-launch module. `ProcessRunner` trait with `run_check_child`, `cancel`, `spawn_game_launch`, `open_folder`; a Windows implementation using job objects, `CREATE_NEW_CONSOLE`, and `CREATE_BREAKAWAY_FROM_JOB`; a test implementation for the Test_Suite. |
| `pipeline.rs` | Binds UI pipeline actions to `workbench_pipeline` and the Process_Runner, streams Check_Child output, writes Pipeline_Records through `state_store`, applies `validate_result`, and creates the Run_Record on a passed real run. |
| `state_store.rs` | Reads and writes `.iss/workbench/` settings and not-yet-attached Pipeline_Records atomically, through the Path_Policy. |
| `screenshots/watch.rs` | Lists enabled Screenshot_Source_Folders at most once per second through an injected `DirLister`, applies `is_candidate`, and feeds the tray. |
| `platform/known_folders.rs` | `SHGetKnownFolderPath` for Screenshots, Captures, and Videos, and Steam `userdata` enumeration from `steam_dir`. |
| `platform/fonts.rs` | Finds a UI font and a monospace font under the Windows fonts directory, falling back to egui's bundled fonts. |
| `platform/theme.rs` | Reads the Windows app light/dark mode and high-contrast state and the system colors. |
| `ui/` | Reworked views: `theme`, `pipeline`, `step_list`, `current_step`, `observation_summary`, `log_view`, `screenshot_tray`, `status_bar`, `settings`, plus the existing editors, completion, and screenshot panels. |

### 5. Process_Runner

```rust
pub trait ProcessRunner {
    fn run_check_child(&self, spec: &CheckChildSpec, sink: &mut dyn FnMut(OutputLine)) -> CheckHandle;
    fn cancel(&self, handle: &CheckHandle);
    fn spawn_game_launch(&self, spec: &GameLaunchSpec) -> Result<GameLaunchHandle, LaunchError>;
    fn open_folder(&self, folder: &AuthorizedReadPath);
}
```

`CheckChildSpec` names an Allowlisted_Command, the repository root, and the timeout. The Windows implementation starts `C:\Program Files\PowerShell\7\pwsh.exe` (verified 64-bit and not under `Program Files (x86)`) with `-NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <repo>\tools\dev.ps1 <task> [args]`, piped stdout/stderr, no window, assigned to a kill-on-close job. Cancel and timeout call `TerminateJobObject`. `spawn_game_launch` sets the PATH prefix from the `GameLaunchSpec`, inherited stdio, the three creation flags, and `SW_SHOWMINNOACTIVE`; an access-denied spawn is reported as `LaunchError::JobBreakaway` so the UI shows the fallback. `open_folder` starts `explorer.exe` with one authorized folder and does not wait. No trait method opens a process handle of another process, reads memory, registers a hotkey, or captures a screen.

### 6. Pipeline orchestration

`pipeline.rs` holds the current `PipelineRecord` and a channel of `OutputLine`s. Each UI action checks `step_enabled`, starts the matching Allowlisted_Command, and appends an `Attempt`. The dry-run and real-run attempts parse `ISS-PROBE-RUN-JSON` lines into a `RunnerResult`; a Build_Mismatch failure drives the confirmation step; a passed real run runs `validate_result`, creates the Run_Record through `RunStore`, copies the Pipeline_Record and its output files into the Run_Directory `pipeline/` folder, and records the copy's SHA-256 in both records. Stdout and stderr are stored up to 16 MiB per stream in the `pipeline/` folder with a truncation note.

### 7. Auto_Registration flow

The tail already distinguishes new records from the catch-up read. When the poller reports a batch, `pipeline.rs` marks records read during the first catch-up after attach, resume, or rescan as Backlog and the rest as Live. For each record matching a Registration_Selector it calls `classify` with the current step at read time and applies the decision: a `Register` appends an annotation with provenance `auto-registered` and the rule name and saves within one second; a `Pending` adds a `PendingObservation`. Marker completion for Grouped_Snapshots is detected when the next Marker, a later group value, or the close record is read. Undo, reassign, and the app-local F8/F6 actions use the same ledger; the app-local actions keep the refresh-then-confirm flow from `probe-session-companion` Requirement 8.

### 8. Screenshot watching and tray

`screenshots/watch.rs` resolves candidates from `platform/known_folders.rs` and the user's configured folders, then lists each enabled folder at most once per second through an injected `DirLister` (directory metadata only, no recursion). A file becomes a Screenshot_Candidate through `is_candidate` across two consecutive stable listings. The tray shows a preview, name, folder, and capture time without requesting focus. `suggest_step` and `suggest_observations` drive the preselected step, prompt, and observation; one activation of Attach copies the file through the existing screenshot import service, recording the source kind, folder identity, original name, capture time, suggestion, and whether the user changed it. Open screenshot folder calls `open_folder`; nothing opens a window without a user action. The explicit paste and file-picker import stay.

### 9. UI, theme, and accessibility

The window has a status bar, a Prepare/pipeline area, a step list, a current-step view with the Observation_Summary and Screenshot_Tray, and the Log_Viewer. `ui/theme.rs` applies the selected `Palette`, the text-size multiplier (100 to 200 percent in addition to the Windows scale), and the spacing option, and installs the discovered fonts. Under Windows high contrast it uses the system colors. Status is shown with a vector `BadgeShape`, a text label, and color; no status is color-only. The Log_Viewer is dockable right or bottom, resizable by a keyboard-reachable splitter, monospace, with follow/pause, kind/probe/marker/step filters, text search, record-JSON view, and copy, and it virtualizes rows by viewport height. The Observation_Summary lists only the current step's declared Markers and snapshots and collapses to one line. Durations use `format_duration`; step rows are single selectable rows with a Status_Badge and a plain-language second line and no inline buttons. Focus is a 2-point indicator scrolled into view; every target is at least 24 by 24 points; below 720 points the layout becomes a single column with Prepare, Steps, Current step, and Log tabs.

### 10. Tools and documentation

| Change | Detail |
|--------|--------|
| `tools/dev.ps1` | Add `workbench`: build `iss-companion` with `CARGO_TARGET_DIR` set to `<repo>\.iss\workbench\build` (outside `target/`), then run the staged `iss-companion.exe` with the forwarded `-Session/-OutputRoot/-Checklists/-RepoRoot`. Keep `companion` as an alias. |
| `tools/lib/ProbeRun.psm1` | Add `-ResultJson`: emit `ISS-PROBE-RUN-JSON` event lines at each gate and a final result line; keep human text and `DONE rc=<n>`. Set `interactive_console = false` in `New-ProbeRunPymhfConfig`. Extend the Runner_Result with the Game_Launch specification from `Get-ProbeRunPymhfCommand`. |
| `tools/probe-run.ps1` | Accept and forward `-ResultJson`. |
| `iss-tools doctor` | Record the discovered Steam directory as `steam_dir` in `.iss/local.toml` (reuse `steam_path_from_registry`/`discover_in_steam`). |
| Docs | `docs/design/ADR-0011-*.md`; updates to `docs/testing/probe-sessions.md`, `checklist-template.md`, `companion-accessibility-review.md`, `.kiro/steering/tech.md`, `structure.md`, `testing.md`, `crates/README.md`, `probes/README.md`, `docs/README.md`, `docs/testing/checklists/README.md`. |
| Checklists | The six `docs/testing/checklists/*.toml` move to schema 2 with incremented versions, replacing user-typed check/dry-run/real-run/launch/probe-check fields with `pipeline` and `checker` fields and keeping Test_Save, game UI, Cross_Check, and review fields as `user`. |

## Data Models

### `RunnerResult` (read from the Probe_Runner)

```json
{
  "schema": 1,
  "stage": "ready",
  "success": true,
  "exit_code": 0,
  "dry_run": false,
  "failure_code": null,
  "game_build": "187408",
  "nmspy": "187080.0",
  "build_mismatch": true,
  "allow_build_mismatch": true,
  "probes": ["inventory_layout"],
  "session_id": "20261206T150000Z-3fa2",
  "session_dir": "C:\\Repos\\...\\probes\\output\\20261206T150000Z-3fa2",
  "backup_dir": "C:\\Users\\theon\\NMS-Save-Backups\\NMS-20261206T145900Z",
  "mods_dir": "C:\\Repos\\...\\probes\\output\\20261206T150000Z-3fa2\\mods",
  "game_launch": {
    "available": true,
    "pymhf_exe": "C:\\Repos\\...\\probes\\.venv\\Scripts\\pymhf.exe",
    "args": ["run", "C:\\Repos\\...\\probes\\output\\20261206T150000Z-3fa2\\mods"],
    "path_prefix": "C:\\Repos\\...\\probes\\.venv\\Scripts",
    "user_step": "$env:Path = '...;' + $env:Path; & '...\\pymhf.exe' run '...\\mods'"
  }
}
```

`failure_code` is one of `doctor`, `loader`, `build-mismatch`, `signature`, `running-game`, `probe-name`, `backup`, `session-write`, or `null` on success. Runner_Event lines share the schema with only the `stage`, `success`, and `failure_code` fields meaningful.

### `GameLaunchRecord` (written in the Run_Record)

```json
{
  "args": ["run", "...\\mods"],
  "path_prefix": "...\\.venv\\Scripts",
  "working_dir": "...",
  "process_id": 12345,
  "started_at": "2026-12-06T15:11:00.000Z",
  "ended_at": "2026-12-06T15:40:12.000Z",
  "exit_code": 0,
  "pymhf_logs": [{ "name": "pymhf.log", "size": 10240, "modified": "2026-12-06T15:40:11Z" }]
}
```

### `CheckerResult`

```json
{
  "trigger": "session-end",
  "args": ["probe-check", "...\\session.jsonl", "--format", "json"],
  "started_at": "2026-12-06T15:40:20Z",
  "ended_at": "2026-12-06T15:40:21Z",
  "exit_code": 0,
  "log_length": 83213,
  "log_sha256": "…",
  "report": { "valid": true, "records": 412, "errors": 0, "anomalies": 0, "layout_unverified": 3, "skipped_hooks": 0 },
  "raw_stdout_ref": "pipeline/checker-1.stdout.txt",
  "raw_stderr_ref": "pipeline/checker-1.stderr.txt"
}
```

`trigger` is `session-end`, `on-demand`, or `attach`. A result with a non-JSON stdout stores `report: null` and displays as a checker error.

### `PipelineSummary` and `PipelineRecord`

The Run_Record stores a `PipelineSummary` (probe, per-step latest outcome, confirmations, and the copied record reference). The full `PipelineRecord` is copied into `companion/<run-id>/pipeline/pipeline-record.json`; the original stays in `.iss/workbench/` with a transfer note.

### Registration provenance

Each annotation gains `provenance` (`auto-registered` or `user`), the rule name for auto registrations, and a revision list. `PendingObservation` holds the Observation_Reference, the reason, the suggested step, and whether it came from a Backlog read.

### Checklist schema 2 field sources

```toml
[[steps.fields]]
id = "checks.dev-check"
label = "./dev check result"
type = "enum"
required = true
source = "pipeline"
pipeline_step = "check"
value_pointer = "/outcome"
help = "Filled from the recorded ./dev check attempt; not user-entered."

[[steps.fields]]
id = "probe-check.valid"
label = "probe-check valid"
type = "boolean"
required = true
source = "checker"
value_pointer = "/report/valid"
help = "Filled from the recorded probe-check result."
```

### Compatibility

| Existing record | Behavior |
|-----------------|----------|
| schema 2 | Resume read-write. |
| schema 1, user confirms migration | Copy to `run-record.schema-1.json`, write schema 2, keep legacy probe-check status. |
| schema 1, user declines | Open read-only. |
| other schema | Open read-only, show the value. |
| Checklist_Definition schema 1 (unchanged file) | Loads as before. |
| Checklist_Definition schema 1 with a `pipeline`/`checker` source | Rejected, naming the field. |

## Correctness Properties

*A property is a characteristic or behavior that should hold true across all valid executions of a system: a formal statement about what the system should do. Properties serve as the bridge between human-readable specifications and machine-verifiable correctness guarantees.*

### Property 1: Pipeline enablement and append-only history

*For any* `PipelineRecord` and any sequence of append and probe-change operations, a Pipeline_Step is enabled if and only if every earlier required step has a latest Attempt with outcome passed and, where it is required, the Build_Mismatch step is confirmed; appending an Attempt preserves every earlier Attempt; a non-passed latest Attempt leaves every later step disabled; changing the Probe leaves the existing record unchanged and starts a new one; and no elapsed-time, focus, or log input changes any step state.

**Validates: Requirements 4.3, 4.4, 4.5, 4.7, 4.9, 7.1, 7.2**

### Property 2: Runner line round trip and prefix isolation

*For any* `RunnerResult` or `RunnerEvent`, serializing it and parsing the prefixed line yields an equal value with every path string preserved exactly, and *for any* interleaving of human-readable runner lines, `DONE rc=<n>`, and prefixed JSON lines, only the prefixed lines parse and each yields its original value.

**Validates: Requirements 6.1, 6.2, 6.4, 6.10**

### Property 3: Runner result validation and attach rejection

*For any* `RunnerResult` and configured output root, `validate_result` returns an attach plan if and only if the result is successful, its session directory is the direct child of the output root named by the session id, and its Game_Launch specification is present; otherwise it returns a rejection that names both the expected and the observed session id and directory.

**Validates: Requirements 6.6, 7.5, 7.6, 7.7**

### Property 4: Auto_Registration registers only a unique live target

*For any* checklist, current step, registrable observation, record source, and existing registrations, the classifier returns a registration to the current step if and only if the observation is live and satisfies exactly one registration rule with a free slot on that step; otherwise it returns a pending result carrying a reason; a backlog observation is always pending; the result never creates, numbers, or alters a Marker or Probe_Snapshot and never changes a step status, field, or navigation.

**Validates: Requirements 11.1, 11.2, 11.3, 11.4, 11.6, 11.7, 11.11, 11.12**

### Property 5: Registration ledger, cascade, and resume

*For any* sequence of auto registrations, user assignments, undos, and reassignments, the ledger keeps exactly one current Registration per observation and a complete revision history; undoing or reassigning a Marker returns every Grouped_Snapshot registered through that Marker to the pending set; the suggested step for a pending observation is the first later step declaring its selector with a free slot; and serializing then reloading the ledger reproduces the same current and pending sets without duplicates.

**Validates: Requirements 11.10, 12.2, 12.3, 12.4, 12.5, 12.6, 12.7**

### Property 6: Screenshot candidate eligibility

*For any* file metadata, watch-start listing, session start time, and previous listing, a file is a Screenshot_Candidate if and only if its extension is `.png`, `.jpg`, or `.jpeg`, it was absent at watch start, its capture time is no earlier than 60 seconds before the session start, and its size and modification time are unchanged from the previous listing; a rejected file names the clause it failed.

**Validates: Requirements 14.8**

### Property 7: Screenshot correlation

*For any* Navigation_History and set of observation records, the suggested step for a capture time is the step that was current at that time, and the suggested observations are exactly the current step's prompt-associated observations whose record timestamp lies within 120 seconds before and 2 seconds after the capture time; a single resulting step, prompt, and observation preselects an enabled Attach action, while more than one leaves Attach disabled.

**Validates: Requirements 15.2, 15.3, 15.4, 15.5**

### Property 8: Session_End detection

*For any* close-record state, Game_Launch exit state, and idle duration, Session_End holds if and only if a valid close record was read, or the Game_Launch process has exited and the Session_Log has produced no new bytes for at least five seconds.

**Validates: Requirements 9.3**

### Property 9: Checker pass predicate and staleness

*For any* exit code and probe-check stdout, the Checker_Result is displayed as passed if and only if the exit code is zero and the parsed report has `valid` true; non-JSON stdout yields a checker error that retains the raw output and exit code; and a result is stale exactly when the attached log's length or SHA-256 differs from the values recorded with it.

**Validates: Requirements 10.5, 10.6, 10.7**

### Property 10: Contrast ratio

*For any* pair of sRGB colors, `contrast_ratio` lies in the closed interval from 1 to 21, is symmetric in its arguments, and equals the WCAG ratio computed from an independent relative-luminance calculation.

**Validates: Requirements 18.3, 18.4**

### Property 11: Duration formatting

*For any* nonnegative millisecond value, `format_duration` renders whole seconds below one minute, minutes and seconds below one hour, and hours and minutes from one hour, and never renders a bare millisecond count.

**Validates: Requirements 9.5, 17.6**

### Property 12: Glyph escaping and ASCII identity

*For any* string and font-coverage predicate, `escape_undrawable` leaves every covered character unchanged and replaces every uncovered character with `[U+XXXX]` carrying its hexadecimal code point; applied to printable ASCII with full coverage it is the identity.

**Validates: Requirements 16.10, 19.1**

### Property 13: Status badge distinctness

*For any* two distinct status values of the same status kind, `BadgeShape` assigns distinct shape ids, and every status value has a non-empty text label.

**Validates: Requirements 17.7, 19.2, 19.3**

### Property 14: Run_Record schema 2 round trip and schema 1 migration

*For any* valid schema 2 Run_Record, serializing to JSON and parsing yields an equal record; *for any* valid schema 1 Run_Record, migration preserves a byte-identical schema 1 copy, keeps the user-marked probe-check status as a legacy field without converting it into a Checker_Result, and a declined migration opens the record read-only.

**Validates: Requirements 21.1, 21.2, 21.3, 21.4, 21.5**

### Property 15: Checklist schema 2 round trip and source rejection

*For any* valid schema 2 Checklist_Definition, printing to TOML and parsing yields an equivalent definition in which every `pipeline` and `checker` field keeps its derived provenance; *for any* schema 1 definition that declares a `pipeline` or `checker` field source, loading rejects the definition and names the field.

**Validates: Requirements 22.1, 22.3, 22.4, 22.5**

### Property 16: Workbench state authorization and settings round trip

*For any* repository root, Workbench_State_Directory, and candidate write path, a write is authorized if and only if the resolved path is inside the state directory, no ancestor below the repository root is a reparse point, and the path is outside every Protected_Root; and *for any* valid settings value, serializing and parsing yields an equal value while a malformed settings input yields the default settings and leaves the stored bytes unchanged.

**Validates: Requirements 20.2, 20.3, 20.4**

### Property 17: Argument-list preservation

*For any* repository path, probe name, and flag set containing spaces or apostrophes, the Process_Runner's argument builder produces a vector whose elements reproduce each input value exactly once, with no splitting, quoting, or shell metacharacter interpretation.

**Validates: Requirements 2.2**

## Error Handling

| Situation | Behavior |
|-----------|----------|
| Workbench started from inside `target/` | Disable the `./dev check` step and show that the Workbench must be restarted with `./dev workbench`. |
| Another instance holds `.iss/workbench/` | Show that another instance is running; open no record for writing. |
| PowerShell 7 missing, 32-bit, or under `Program Files (x86)` | Refuse the launch; show the path and reason. |
| A Check_Child fails, times out, or is cancelled | Stop the Pipeline at that step; record the outcome and the last 40 lines; keep later steps disabled. |
| Cancel requested after the backup stage of a real `probe-run` | Withhold cancel; show that the backup and session files are being written. |
| Runner_Result missing, malformed, or disagreeing with the exit code | Record the Attempt as failed; do not attach or offer the Game_Launch. |
| Session directory or id disagrees with the Runner_Result | Refuse to attach; show both values. |
| Build_Mismatch at the dry run | Require an explicit Build_Mismatch_Confirmation before offering the `-AllowBuildMismatch` dry run. |
| Game_Launch pre-checks fail (pyMHF path, mods folder, `interactive_console`, unsaved record, existing launch) | Refuse the launch; show the failed check. |
| Job breakaway refused | Do not start the Game_Launch; show the reason and the runner's `USER STEP:` command. |
| pyMHF console closed by the user | Session_End is detected by the exited process and idle log; recorded as evidence, not a Workbench failure. |
| Screenshot folder missing, unreadable, or under a Protected_Root | Show it unavailable with the reason; do not watch it. |
| Screenshot copy fails | Leave the requirement unmet; preserve prior evidence; allow retry. |
| Run_Record is schema 1 | Require migration confirmation or open read-only; preserve the original bytes. |
| Run_Record schema is neither 1 nor 2 | Open read-only; show the schema value. |
| Checklist defines a `pipeline`/`checker` source under schema 1 | Reject the definition; name the field. |
| `.iss/workbench/` or an ancestor is a reparse point, or resolves under a Protected_Root | Refuse writes there; run with default settings. |
| Settings file malformed | Keep the file; use defaults; show the parse error. |
| Probe-check stdout not JSON | Record the raw output and exit code; display a checker error. |

## Testing Strategy

The suite follows the repository conventions: pure universal properties in `crates/iss-logic/tests/workbench_*_props.rs` with `proptest` at 256 or more cases, tagged `// Feature: probe-workbench, Property N: <title>` and annotated `/// **Validates: Requirements …**`; concrete unit tests for examples and edge cases; integration tests with temp fixtures in `crates/iss-companion/tests/`; Pester 5 for the runner and dispatcher; and headless GUI tests. No test launches NMS, pyMHF, Steam, or a real `probe-run`, and no test reads or writes the game installation, saves, backups, or real probe output.

- **Property tests** (`workbench_*_props.rs`) implement Properties 1 to 17, one proptest each, with injected clocks and synthetic data. Property 10's palette check is paired with example tests that assert each delivered palette passes AA. Reused `probe-session-companion` path-confinement coverage is extended for the Workbench_State_Directory in Property 16.
- **Unit tests** cover `RunnerFailureCode` mapping, status labels and missing-evidence phrasing, the badge-shape table, the duration buckets at their boundaries, and concrete schema-2 TOML and Run_Record JSON examples.
- **Integration tests** (`crates/iss-companion/tests/`) use `tempfile` trees and an injected `ProcessRunner`, `DirLister`, known-folder resolver, clock, and font availability. They cover: streaming and cancellation of a test-only Check_Child; process-tree kill; the Game_Launch start method giving a test-only stand-in child a console screen buffer and failing closed on refused breakaway; screenshot discovery across synthetic Steam, Screenshots, and Captures trees; tray suggestions; Run_Record schema-1 migration preserving bytes; and the staged-build self-lock avoidance using a stubbed build.
- **Forbidden-capability source scan** is extended to permit process-launch constructs only in `platform/process_runner.rs`, permit launch targets only from the Allowlisted_Commands (`dev.ps1`, `pymhf.exe`, `explorer.exe`), keep `NMS.exe`, Steam URLs, DLL loaders, and `rundll32` forbidden as targets everywhere, keep hooks, input synthesis, memory access, screen capture, and global hotkeys forbidden, and restrict `windows-sys` features to an explicit allowlist that adds only the console, job-object, and known-folder features this spec needs.
- **Headless GUI tests** render every view with an in-memory `egui::Context` at 100, 150, and 200 percent text size, with the Light, Dark, and a synthetic high-contrast palette, and with `MissingGlyphPolicy::Panic`, asserting accessible names, focus order and 2-point focus visibility, 24-by-24 targets, single-column reflow below 720 points, the Log_Viewer height share and virtualization, the collapsed Observation_Summary, non-color status, and no window or focus request when a record or Screenshot_Candidate arrives.
- **Pester tests** cover `-ResultJson` events and results for success, each gate failure, Build_Mismatch, a dry run, a missing pyMHF executable, and paths with spaces and apostrophes; the `interactive_console = false` setting; and the `workbench` and `companion` dispatch, all under `TestDrive:`.
- **Doctor test** verifies `steam_dir` is written to `.iss/local.toml` from a temp Steam tree.
- **Verification entry points**: `./dev check` runs formatting, clippy, all Rust tests, the artifact scan, and re-lint; `./dev test-scripts` runs Pester; `./dev ci` runs both plus builds and `deny`. The manual `docs/testing/companion-accessibility-review.md` supplement adds theme, high-contrast, text-size, reflow, spacing, target-size, Log_Viewer, and tray checks without launching NMS.

## Requirements Traceability

| Requirement | Design element | Verification |
|-------------|----------------|--------------|
| 1 | Process/safety boundary, Path_Policy, read-only opens | P16, P17; source scan; integration path tests |
| 2 | `platform/process_runner.rs`, job objects, allowlist | P17; source scan; cancellation/timeout integration |
| 3 | `workbench` task, staged build, in-`target/` guard | Pester dispatch; staged-build integration |
| 4 | `workbench_pipeline` enablement and history | P1; pipeline unit tests |
| 5 | Check and test-probes steps | Integration with injected runner |
| 6 | `-ResultJson` events/result, `workbench_runner` | P2; Pester |
| 7 | Build_Mismatch gate, `validate_result`, attach | P1, P3; Pester; integration |
| 8 | `spawn_game_launch`, console, breakaway | Integration stand-in child; refused-breakaway case |
| 9 | Tail reuse, focus rule, Session_End | P8; headless focus test |
| 10 | `workbench_checker`, automatic run on Session_End | P9; integration |
| 11 | `workbench_registration` classifier | P4; integration |
| 12 | Registration ledger, pending/undo/reassign | P5; integration resume |
| 13 | App-local actions over the ledger | Headless focus; integration |
| 14 | `known_folders`, `screenshots/watch`, `is_candidate` | P6; integration trees |
| 15 | Tray, `suggest_step`/`suggest_observations`, import reuse | P7; integration |
| 16 | `ui/log_view` rework, virtualization, glyph escape | P12; headless Log_Viewer test |
| 17 | Observation_Summary, status bar, `format_duration`, step rows | P11, P13; headless summary test |
| 18 | `workbench_theme`, `ui/theme`, platform theme | P10; headless scale/contrast tests; palette examples |
| 19 | Fonts, vector badges, ASCII text | P12, P13; headless panic-on-tofu test |
| 20 | `state_store`, Path_Policy extension | P16; integration reparse/protected tests |
| 21 | `companion_run` schema 2 and migration | P14; integration migration |
| 22 | `companion_checklist` schema 2 sources | P15; delivered-definition tests |
| 23 | ADR-0011 and doc updates | Delivered-definition and doc review |
| 24 | Temp fixtures, injected platform, source scan, doctor `steam_dir` | All properties; integration; source scan; Pester; doctor test |

## Open design decisions

These are left for implementation feedback and do not change the safety boundary or the stored formats:

1. The exact Dark and Light palette hex values, provided `check_palette` reports no failures. The design records a candidate palette that already passes.
2. The staged-build directory name under `.iss/workbench/`, provided it stays outside `target/` and is git-ignored.
3. Whether the Log_Viewer's default dock is right or bottom, provided it meets the height-share and resize requirements.
4. Whether screenshot watching uses polling only or adds an optional directory-change notification, provided the test injects the lister and polling remains the default.
