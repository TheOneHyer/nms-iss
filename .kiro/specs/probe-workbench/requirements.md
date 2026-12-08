# Requirements Document

## Introduction

**probe-workbench** turns the developer-only `iss-companion` desktop app (eframe/egui 0.38, built by the completed `probe-session-companion` spec) from a read-only side companion into the Probe Workbench: the tool a developer uses to run a whole Probe_Session. On explicit user clicks it runs the pre-flight checks, prepares the session through the existing Probe_Runner, starts the exact pyMHF command the runner produces, attaches to the new Session_Log, registers game-produced Markers and Probe_Snapshots to the current checklist step, offers new screenshots from watched folders, and runs the Probe_Output_Checker when the session ends. It also fixes the readability and accessibility problems seen in use, targeting WCAG 2.2 Level AA.

The safety boundary stays narrow. The Workbench never reads or writes game memory, installs hooks, registers global hotkeys, synthesizes input, captures the screen, enumerates processes, restores saves, or stops the game. It writes only its own run directory beneath an existing Session_Directory and its own state directory under `.iss/`. The existing Probe_Runner, doctor, signature scanner, and `backup-saves` remain the only implementation of the session gates; the Workbench calls them and records their output.

### Problems this spec fixes

The user reported these problems with the current Companion window (about 1024 by 658 pixels, dark theme, three columns):

1. Dim gray body text on near-black, a small default font, and yellow headings are hard to read.
2. Status symbols render as empty boxes because the bundled egui fonts lack the glyphs, so the non-color status cue disappears (for example `□ Run_Record saved` and `status: □ stale`).
3. The live log panel spends its height on about 20 selector rows, leaving about two lines for the record stream.
4. The top status line is clipped, the stale time shows raw milliseconds (`no new log bytes for at least 213647 ms`), step rows show raw counters (`status=not-started gaps=7 required=7`) with wrapping inline buttons, and labels use jargon such as `evidence gaps: 6 (required 6)`.

### Supersession of earlier requirements

This spec supersedes the following parts of `probe-session-companion`. Every other `probe-session-companion` requirement stays in force for the Workbench.

| probe-session-companion requirement | Change in this spec |
|-------------------------------------|---------------------|
| 1.5 (only session files, explicit paste, and file picker as inputs) | Extended: Runner_Results, Checker_Results, pyMHF output files, and watched Screenshot_Source_Folders are also inputs (Requirements 6, 10, 14). |
| 1.6 (writes only inside the Session_Directory) | Extended: the Workbench_State_Directory is a second authorized write root (Requirement 20). |
| 1.10 (never launch or control the runner, pyMHF, or NMS) | Superseded by Requirements 2 to 9: allowlisted launches on explicit user action. The Workbench still never starts NMS directly and never stops it. |
| 6.11 and 13.7 (probe-check is a separate user action with a user-marked status) | Superseded by Requirement 10: the Workbench runs probe-check and records the real output and exit code. |
| 8.4 and 8.6 (refresh-then-confirm for every annotation) | Kept for app-local manual registration (Requirement 13). Records observed live in the log follow Requirements 11 and 12. |
| 11.1 and 11.9 (screenshots only from explicit paste or file picker) | Extended by Requirements 14 and 15: read-only folder watching. Clipboard reads stay explicit. |
| 5.2, 16.3, and 16.4 (symbols and "sufficient contrast") | Made measurable by Requirements 17 to 19. |

It also supersedes the `docs/testing/probe-sessions.md` rule "Only the user runs the printed `USER STEP:` command": a user's click in the Workbench is a user action. Agents still run `probe-run` only with `-DryRun` and never activate a launch.

### Scope

**In scope:** the guided pipeline; the allowlisted Process_Runner; a machine-readable Probe_Runner result; the staged Workbench build that avoids the locked-executable conflict; the pyMHF Game_Launch; Session_End detection; the automatic Probe_Output_Checker; Auto_Registration with pending, undo, and reassign; screenshot folder discovery, watching, tray, and time-correlated suggestions; the new log viewer and observation summary; plain-language status; themes, contrast, text size, reflow, spacing, target size, and focus; guaranteed glyph coverage; Run_Record schema 2 and migration; Checklist_Definition schema 2; documentation and a superseding decision record; automated tests.

**Out of scope:** overlays; DLL injection; game-memory access; hooks; global hotkeys, keyboard hooks, and input synthesis; screen or window capture and OCR; automatic UI values or Cross_Check outcomes; starting NMS other than through the runner-produced pyMHF command; stopping, suspending, or killing NMS or pyMHF; process enumeration; automated save restore; reimplementing any doctor, signature, loader, backup, or running-game gate; changes to probe hook behavior; creating or promoting a Fact_Entry or Confidence_Tag; player-facing packaging.

### Assumptions

1. pyMHF is pinned to 0.2.5 in `tools/tools.toml`. In that version `pymhf run <mods>` merges the nmspy configuration, which sets `steam_gameid = 275850` and `start_paused = true`, so pyMHF starts NMS through Steam and injects into it. When pyMHF ends after starting the game, it terminates the NMS process. With its interactive console enabled, pyMHF ends when its standard input reaches end of file. Source: `probes/.venv/Lib/site-packages/pymhf/main.py` (`run_module`).
2. Steam must already be running for pyMHF's Steam launch. pyMHF reports this itself in its console.
3. Importing pyMHF 0.2.5 creates `questionary` prompts at module level, and the installed prompt_toolkit 3.0.53 then creates a Windows console output object for standard output. That object fails when standard output is a file, pipe, or `NUL` rather than a console screen buffer. A Workbench-started pyMHF therefore needs its own console. Sources: `pymhf/__init__.py`, `prompt_toolkit/output/defaults.py`, and `prompt_toolkit/output/win32.py` in `probes/.venv`.
4. Each Probe_Session loads exactly one Probe, as `docs/testing/probe-sessions.md` requires.
5. The platform is 64-bit Windows 10 or 11 (ADR-0007). PowerShell 7 is installed at its standard 64-bit location.
6. The doctor already discovers the Steam installation from `HKCU\Software\Valve\Steam` `SteamPath`. It does not yet record that path in `.iss/local.toml`.

## Glossary

- **Workbench**: The desktop application defined by this document. It is the evolved `iss-companion` crate and binary.
- **NMS**: No Man's Sky.
- **pyMHF**: The Python hooking framework that hosts the Probes and starts NMS.
- **nmspy**: The NMS.py library whose configuration pyMHF merges.
- **Probe**: One of the six diagnosis probes (`inventory_layout`, `reach_watch`, `take_trace`, `picker_scroll`, `item_names`, `entry_points`) or a future probe with a compatible Checklist_Definition.
- **Dev_Task_Bridge**: `tools/dev.ps1`, the single dispatcher for repository tasks.
- **Dev_Task**: One `tools/dev.ps1` task run by the Workbench: `check`, `test-probes`, `probe-run`, or `probe-check`.
- **Probe_Runner**: `tools/probe-run.ps1` and `tools/lib/ProbeRun.psm1`. It runs the doctor, loader, Build_Mismatch, signature, running-game, and probe-name gates, the verified save backup, and writes the session directory and stubs.
- **Doctor**: The `iss-tools doctor` command, which writes `.iss/local.toml` and `.iss/doctor.json`.
- **Probe_Output_Checker**: `iss-tools probe-check`, run through `./dev probe-check`.
- **Process_Runner**: The single Workbench module allowed to start child processes.
- **Allowlisted_Command**: A command the Process_Runner accepts, listed in Requirement 2.1.
- **Check_Child**: A child process started for a Dev_Task. It can be cancelled.
- **Game_Launch**: The pyMHF process started from a Runner_Result, in its own console. It cannot be cancelled, signalled, or terminated by the Workbench.
- **Folder_Open**: A Windows Explorer process started to show one Screenshot_Source_Folder. The Workbench does not wait for it, track it, or stop it.
- **Runner_Result**: The machine-readable final result the Probe_Runner writes when called with `-ResultJson`.
- **Runner_Event**: One machine-readable stage line the Probe_Runner writes when called with `-ResultJson`.
- **Pipeline**: The ordered guided sequence in Requirement 4.
- **Pipeline_Step**: One stage of the Pipeline.
- **Attempt**: One execution of a Pipeline_Step, with its own outcome and output.
- **Pipeline_Record**: The durable record of one Pipeline: its Probe, every Attempt, confirmations, and output files.
- **Pipeline_Evidence**: The argument list, working directory, times, exit code, outcome, and complete output of an Attempt.
- **Build_Mismatch**: The condition in which the installed nmspy version differs from the Game_Build.
- **Build_Mismatch_Confirmation**: The user's recorded decision to continue with `-AllowBuildMismatch`.
- **Game_Build**: The Hello Games build number recorded by the Doctor.
- **Session_Directory**: `probes/output/<session-id>/`, created by the Probe_Runner.
- **Session_Metadata**: `session.json` in a Session_Directory.
- **Session_Log**: `session.jsonl` in a Session_Directory.
- **Session_End**: The point at which the Workbench treats the Probe_Session as finished (Requirement 9.3).
- **Run_Directory**: `probes/output/<session-id>/companion/<run-id>/`, the only Workbench write area inside a Session_Directory.
- **Run_Record**: `run-record.json` in a Run_Directory.
- **Workbench_State_Directory**: `<repo>/.iss/workbench/`, holding Workbench settings and Pipeline_Records not yet tied to a session.
- **Path_Policy**: The Workbench's write authorization, extending the `probe-session-companion` confinement rules to the Workbench_State_Directory.
- **Protected_Root**: The game installation, `%APPDATA%\HelloGames\NMS`, `%USERPROFILE%\NMS-Save-Backups`, the `HelloGames`, `No Man's Sky`, and `NMS-Save-Backups` name patterns, the `game_dir` and `saves_dir` from `.iss/local.toml`, and the metadata `backup_dir`.
- **Default_Target_Directory**: The workspace build output `<repo>/target/` used by `./dev check`, `./dev build`, and `./dev ci`, excluding the Staged_Build directory.
- **Staged_Build**: The Workbench build in its own target directory, started by `./dev workbench`.
- **Checker_Result**: The recorded output, exit code, and parsed report of one Probe_Output_Checker run.
- **Checklist_Definition**: Versioned TOML data in `docs/testing/checklists/` describing one checklist.
- **Checklist_Parser**: The `iss-logic` parser and validator for Checklist_Definitions.
- **Checklist_Step**: One ordered step of a Checklist_Definition.
- **Current_Step**: The Checklist_Step the user last selected in the Workbench.
- **Step_Field**: A value declared by a Checklist_Step.
- **Marker**: A Session_Log record written by the Probe when the user presses F8 in NMS.
- **Probe_Snapshot**: A Probe observation such as an F6 or F7 snapshot, a marker-interval group, or a field group, identified by a Checklist_Definition selector.
- **Registration_Selector**: A selector whose observations the Workbench registers: every Marker selector and every selector with an annotation action.
- **Grouped_Snapshot**: A Probe_Snapshot from a selector with `marker-interval` or `field` grouping.
- **Observation_Reference**: The stable reference to Session_Log records defined by `probe-session-companion`.
- **Registration**: The association of one Observation_Reference with one Checklist_Step.
- **Auto_Registration**: A Registration the Workbench makes under Requirement 11.
- **Pending_Observation**: A registrable observation that is not registered to any step.
- **Live_Record**: A Session_Log record first read by a poll after the catch-up read completed.
- **Backlog_Record**: A Session_Log record read during the catch-up read after attaching, resuming, or rescanning.
- **App_Local_Hotkey**: A key binding that acts only while the Workbench window has keyboard focus.
- **Cross_Check**: The user-recorded comparison of a game UI value with a probe value.
- **Screenshot_Source_Folder**: A folder the Workbench watches read-only for new screenshots.
- **Screenshot_Candidate**: A new image file found in a Screenshot_Source_Folder and not yet attached or dismissed.
- **Screenshot_Tray**: The Workbench area listing Screenshot_Candidates.
- **Navigation_History**: The timestamped list of Current_Step changes in a Run_Record.
- **Log_Viewer**: The Workbench panel that shows Session_Log records and Attempt output.
- **Observation_Summary**: The compact current-step list of declared Markers and Probe_Snapshots.
- **Status_Badge**: A vector-drawn shape paired with a text label that shows a status.
- **Palette**: The named set of colors for one theme.
- **Contrast_Ratio**: The WCAG 2.2 ratio (L1 + 0.05) / (L2 + 0.05) of the relative luminances of two colors.
- **Test_Suite**: The Rust, Pester, and headless GUI tests for this spec.
- **Capability_Scan**: The forbidden-capability source scan in `crates/iss-companion/tests/forbidden_capabilities.rs`.
- **Repository**: The ISS Git repository, including its documentation and steering files.
- **Test_Save**: The dedicated, backed-up save slot defined by `docs/testing/test-save.md`.
- **Fact_Entry** and **Confidence_Tag**: The RE_Notes evidence entries and their Confirmed, Inferred, or Unknown tags.

## Requirements

### Requirement 1: Safety boundary

**User Story:** As the project owner, I want the Workbench to run the session tools without gaining any power over the game or saves, so that automating the procedure cannot corrupt a save or change probe evidence.

#### Acceptance Criteria

1. THE Workbench SHALL run as a separate desktop process and SHALL NOT load into NMS or pyMHF, read or write another process's memory, install hooks, call game functions, or enumerate processes.
2. THE Workbench SHALL NOT register system-wide hotkeys, install keyboard or mouse hooks, or synthesize keyboard or mouse input for any process.
3. THE Workbench SHALL NOT capture pixels from the screen or from any window, and SHALL read clipboard image data only after an explicit user paste action.
4. THE Workbench SHALL start child processes only through the Process_Runner and only for Allowlisted_Commands.
5. THE Workbench SHALL confine its own file writes to the Run_Directory of an attached session, the Workbench_State_Directory, and the atomic temporary files used to replace files in those directories, each authorized by the Path_Policy before the write.
6. THE Workbench SHALL NOT write, rename, or delete anything under a Protected_Root or a Screenshot_Source_Folder.
7. THE Workbench SHALL open Session_Metadata, the Session_Log, Checklist_Definitions, the Session_Directory `mods/` files, pyMHF log files, `.iss/local.toml`, and Screenshot_Source_Folder files for reading only.
8. IF the Path_Policy cannot establish that a write target is inside an authorized root and outside every Protected_Root, THEN THE Workbench SHALL refuse the write, preserve existing evidence, and show the rejected path and the reason.
9. THE Workbench SHALL NOT create, build, copy, download, or rename any file to `winhttp.dll`.
10. THE Workbench SHALL NOT restore saves and SHALL NOT run `restore-saves`.
11. THE Workbench SHALL NOT modify Probe source files, Checklist_Definitions, Session_Metadata, the Session_Log, or the files the Probe_Runner writes in the Session_Directory.

### Requirement 2: Process launching discipline

**User Story:** As a developer, I want every process the Workbench starts to be one of a short, reviewed list and to be started safely, so that paths with spaces or apostrophes work and nothing unexpected runs.

#### Acceptance Criteria

1. THE Process_Runner SHALL accept only these Allowlisted_Commands: the `check` Dev_Task; the `test-probes` Dev_Task; the `probe-run` Dev_Task with `-Probes <one probe>`, `-ResultJson`, and optionally `-AllowBuildMismatch` and `-DryRun`; the `probe-check` Dev_Task with the attached Session_Log path and `--format json`; the Game_Launch from a Runner_Result; and Windows Explorer opening one enabled Screenshot_Source_Folder.
2. THE Process_Runner SHALL pass every argument as a separate element of the process argument list and SHALL NOT build a command string for a shell to interpret.
3. WHEN the Process_Runner starts a Dev_Task, THE Process_Runner SHALL start PowerShell 7 by its full 64-bit path with the arguments `-NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <repo>\tools\dev.ps1 <task> [arguments]` and the repository root as the working directory.
4. IF the PowerShell executable is missing, is not a 64-bit x86-64 executable, or lies under a `Program Files (x86)` directory, THEN THE Process_Runner SHALL refuse the launch and show the path and the reason.
5. THE Process_Runner SHALL create every Check_Child without a console window.
6. THE Process_Runner SHALL apply these Check_Child timeouts: 1800 s for `check`, 900 s for `test-probes`, 900 s for a dry-run `probe-run`, 3600 s for a real `probe-run`, and 600 s for `probe-check`.
7. WHILE a Check_Child runs, THE Workbench SHALL display each complete stdout and stderr line within 500 ms of receiving it.
8. THE Workbench SHALL store the complete stdout and stderr bytes of each Check_Child as Pipeline_Evidence up to 16 MiB per stream, and SHALL record that the stream was truncated when it exceeds that size.
9. WHEN a Check_Child ends, THE Workbench SHALL record its argument list, working directory, start time, end time, exit code, and outcome as one of passed, failed, timed-out, cancelled, or launch-error.
10. WHEN the user cancels a running Check_Child, THE Process_Runner SHALL terminate that child and every process it started, and SHALL record the outcome as cancelled.
11. IF a Check_Child exceeds its timeout, THEN THE Process_Runner SHALL terminate that child and every process it started, and SHALL record the outcome as timed-out.
12. WHILE a real `probe-run` Check_Child has reported its backup stage or a later stage, THE Workbench SHALL withhold the cancel action and SHALL display that the verified backup and session files are being written.
13. THE Process_Runner SHALL provide no operation that terminates, signals, suspends, or writes to a Game_Launch process or a Folder_Open process.
14. WHILE a Check_Child runs, THE Workbench SHALL start no other Check_Child.

### Requirement 3: Staged build and self-lock avoidance

**User Story:** As a developer, I want `./dev check` to run from inside the Workbench, so that the checks do not fail because Windows locks the running Workbench executable.

#### Acceptance Criteria

1. THE Dev_Task_Bridge SHALL provide a `workbench` task that builds `iss-companion` into a Staged_Build target directory outside the Default_Target_Directory and then starts the Workbench executable from that Staged_Build.
2. THE Dev_Task_Bridge SHALL keep the `companion` task, including its `-Session`, `-OutputRoot`, `-Checklists`, and `-RepoRoot` options, as an alias of the `workbench` task.
3. WHILE the Workbench runs from the Staged_Build, THE `check` Dev_Task SHALL complete without replacing, deleting, or waiting on the running Workbench executable.
4. WHEN the Workbench starts from an executable inside the Default_Target_Directory, THE Workbench SHALL disable the `./dev check` Pipeline_Step and SHALL display that the Workbench must be restarted with `./dev workbench`.
5. IF another Workbench instance holds the Workbench_State_Directory, THEN THE Workbench SHALL display that another instance is running and SHALL open no Run_Record or Pipeline_Record for writing.

### Requirement 4: Guided pipeline order

**User Story:** As a tester, I want the Workbench to walk me through the session preparation in the documented order and stop at the first problem, so that I cannot skip a safety gate by accident.

#### Acceptance Criteria

1. THE Workbench SHALL present the Pipeline_Steps in this order: Probe selection; pre-flight acknowledgment; `./dev check`; `./dev test-probes`; dry-run `probe-run`; Build_Mismatch_Confirmation when the dry run requires it; real `probe-run`; Run_Record creation; Game_Launch; session attachment.
2. THE Workbench SHALL start a Pipeline_Step that runs a process or writes a file only when the user activates that step's action control.
3. THE Workbench SHALL enable a Pipeline_Step's action control only when every earlier required Pipeline_Step in the same Pipeline_Record has a latest Attempt with outcome passed.
4. WHEN an Attempt ends with an outcome other than passed, THE Workbench SHALL stop the Pipeline at that step, show the reason and the last 40 output lines, and keep every later Pipeline_Step disabled until a new Attempt of that step passes.
5. WHEN the user reruns a Pipeline_Step, THE Workbench SHALL append a new Attempt and keep every earlier Attempt in the Pipeline_Record.
6. THE Workbench SHALL associate exactly one Probe with a Pipeline_Record.
7. WHEN the user selects a different Probe for an unfinished Pipeline_Record, THE Workbench SHALL keep that Pipeline_Record unchanged and start a new Pipeline_Record for the newly selected Probe.
8. WHEN the user activates the pre-flight acknowledgment, THE Workbench SHALL require confirmation that NMS is closed, that the dedicated Test_Save from `docs/testing/test-save.md` is identified, and that only that slot will be loaded, and SHALL record the confirmation text and time.
9. THE Workbench SHALL NOT start, pass, skip, or complete a Pipeline_Step because of elapsed time, focus changes, or Session_Log activity.
10. WHEN the Workbench restarts with an unfinished Pipeline_Record, THE Workbench SHALL restore its Attempts, outcomes, and confirmations and SHALL continue only through explicit user actions.

### Requirement 5: Automated check steps

**User Story:** As a tester, I want the repository checks to run from the Workbench with their output kept as evidence, so that I do not have to copy results into the checklist by hand.

#### Acceptance Criteria

1. WHEN the user activates the `./dev check` step, THE Workbench SHALL run the `check` Dev_Task and SHALL record outcome passed only for exit code 0.
2. WHEN the user activates the `./dev test-probes` step, THE Workbench SHALL run the `test-probes` Dev_Task and SHALL record outcome passed only for exit code 0.
3. IF the `test-probes` Dev_Task exits with code 4, THEN THE Workbench SHALL state that the probe virtual environment is missing and SHALL show `./dev probe-env` as a user step.
4. THE Workbench SHALL show each Attempt's elapsed time while it runs and its total duration after it ends.

### Requirement 6: Machine-readable Probe_Runner result

**User Story:** As a developer, I want the runner to report its result as data, so that the Workbench never has to parse human text to find the session or the launch command.

#### Acceptance Criteria

1. WHERE `-ResultJson` is passed, THE Probe_Runner SHALL write each Runner_Event and the final Runner_Result as one stdout line beginning with the prefix `ISS-PROBE-RUN-JSON ` followed by one single-line JSON object.
2. WHERE `-ResultJson` is passed, THE Probe_Runner SHALL keep its existing human-readable lines and SHALL keep `DONE rc=<n>` as the last stdout line.
3. THE Probe_Runner SHALL write a Runner_Event when each of these stages begins: doctor, loader conflicts, Build_Mismatch, signature scan, running game, probe names, backup, session files, and ready.
4. THE Runner_Result SHALL contain a schema version, success flag, exit code, dry-run flag, failure code and reason when failed, Game_Build, nmspy version, Build_Mismatch state, AllowBuildMismatch flag, Probe names, session id, Session_Directory, backup directory, mods directory, and the Game_Launch specification.
5. THE Game_Launch specification SHALL contain the absolute path of `probes\.venv\Scripts\pymhf.exe`, the argument list `run` followed by the absolute mods directory, the directory to prepend to `PATH`, and the human-readable command the Probe_Runner prints as the `USER STEP:` line.
6. IF `probes\.venv\Scripts\pymhf.exe` does not exist, THEN THE Probe_Runner SHALL report the Game_Launch specification as unavailable with the reason.
7. WHEN the Probe_Runner stops at the Build_Mismatch gate, THE Runner_Result SHALL report failure code `build-mismatch` with the Game_Build and the nmspy version.
8. WHERE `-DryRun` is passed, THE Probe_Runner SHALL create no Session_Directory, stub, or backup, with or without `-ResultJson`.
9. THE Probe_Runner SHALL write `interactive_console = false` in the `[pymhf]` table of the session `mods/pymhf.toml`.
10. THE Probe_Runner SHALL encode every path in the Runner_Result as a JSON string, so that spaces and apostrophes are preserved exactly.

### Requirement 7: Build_Mismatch confirmation and real probe-run

**User Story:** As a tester, I want the Workbench to make the Build_Mismatch decision explicit and to start the real session only after I confirm what it will do, so that the backup and session creation never happen by surprise.

#### Acceptance Criteria

1. WHEN a dry-run Runner_Result reports failure code `build-mismatch`, THE Workbench SHALL show the Game_Build, the nmspy version, and that layout_unverified records cannot alone confirm a fact, and SHALL require an explicit Build_Mismatch_Confirmation before it offers a dry run with `-AllowBuildMismatch`.
2. THE Workbench SHALL record each Build_Mismatch_Confirmation with the displayed text, Game_Build, nmspy version, and time.
3. THE Workbench SHALL run the real `probe-run` with the same Probe and the same AllowBuildMismatch value as the latest passed dry run in the same Pipeline_Record.
4. WHEN the user activates the real `probe-run` step, THE Workbench SHALL show that the runner will run the doctor, signature, and loader gates, refuse to continue while NMS.exe runs, create a verified save backup under `%USERPROFILE%\NMS-Save-Backups`, and create the Session_Directory, and SHALL require the user's confirmation before starting it.
5. WHEN a real `probe-run` passes, THE Workbench SHALL take the session id, Session_Directory, backup directory, and Game_Launch specification only from the Runner_Result.
6. IF the Runner_Result is missing, malformed, or disagrees with the process exit code, THEN THE Workbench SHALL record the Attempt as failed and SHALL NOT attach to a session or offer the Game_Launch.
7. IF the Session_Directory in the Runner_Result is not the direct child of the configured output root named by the session id, or its Session_Metadata names a different session id, THEN THE Workbench SHALL refuse to attach and show both values.
8. WHEN a real `probe-run` passes, THE Workbench SHALL attach to the new Session_Directory, select the compatible Checklist_Definition for the Probe, create a Run_Record, and copy the Pipeline_Record and its output files into the Run_Directory `pipeline/` folder.

### Requirement 8: Game_Launch

**User Story:** As a tester, I want to start the game with the probe attached by clicking one button, without the game being tied to the Workbench, so that closing or restarting the Workbench never ends the game.

#### Acceptance Criteria

1. WHEN the user activates the Game_Launch action, THE Workbench SHALL start only the Game_Launch specification from the Runner_Result of the real `probe-run` that created the attached session.
2. WHEN the user activates the Game_Launch action, THE Workbench SHALL first verify that the pyMHF path is `<repo>\probes\.venv\Scripts\pymhf.exe`, the mods directory is `<Session_Directory>\mods` and contains a `pymhf.toml` with `interactive_console = false`, the Run_Record is saved, and no Game_Launch is recorded for the session, and SHALL refuse the launch with the failed check when any of these is false.
3. THE Workbench SHALL start the Game_Launch in its own new console, with the console window requested minimized and not activated, in a new process group, inheriting no Workbench handle, and with breakaway from any job object that contains the Workbench.
4. IF the operating system refuses the job breakaway, THEN THE Workbench SHALL NOT start the Game_Launch and SHALL show the reason and the runner's `USER STEP:` command for the user to run in a separate terminal.
5. THE Workbench SHALL NOT place the Game_Launch process in a job object.
6. THE Workbench SHALL record the Game_Launch argument list, `PATH` prefix, working directory, start time, and process id, and, while the Workbench observes the process, its end time and exit code.
7. WHEN Session_End is detected, THE Workbench SHALL record the names, sizes, and modification times of the pyMHF log files in the Session_Directory, read without opening them for writing.
8. THE Workbench SHALL record the Game_Launch exit code as evidence without treating a nonzero code as a failed session.
9. THE Workbench SHALL allow at most one Game_Launch per Session_Directory.
10. WHILE a Game_Launch process runs, THE Workbench SHALL display that NMS must be closed through its own quit action, that the pyMHF console window must stay open because closing it ends pyMHF and pyMHF then closes NMS, and that closing the Workbench does not stop the game.
11. WHEN the Workbench exits while a Game_Launch process runs, THE Workbench SHALL leave the Game_Launch process and NMS running.

### Requirement 9: Session attachment, focus, and Session_End

**User Story:** As a tester, I want the Workbench to follow the session without ever pulling focus from the game, so that F8, F6, and F7 keep reaching the probe.

#### Acceptance Criteria

1. WHEN a Game_Launch starts, THE Workbench SHALL tail the attached Session_Log with the read-only shared tailing of `probe-session-companion` Requirement 6.
2. WHILE a Game_Launch process runs or the attached Session_Log is open, THE Workbench SHALL NOT request keyboard focus at the window level, bring its window to the foreground, request user attention, open a window or dialog, or set itself always on top, except in direct response to a user action inside the Workbench.
3. THE Workbench SHALL detect Session_End when it reads a valid close record, or when the Game_Launch process has exited and the Session_Log has produced no new bytes for 5 s.
4. WHEN Session_End is detected, THE Workbench SHALL record its time and its cause in the Run_Record.
5. WHILE the attached Session_Log is open, THE Workbench SHALL show how long ago the last record arrived as a human-readable duration.

### Requirement 10: Automatic Probe_Output_Checker

**User Story:** As a reverse engineer, I want the real checker output and exit code in the run record, so that I can cite a verified session log without retyping the checker summary.

#### Acceptance Criteria

1. WHEN Session_End is detected, THE Workbench SHALL run the `probe-check` Dev_Task on the attached Session_Log without a further user action.
2. WHEN the user activates the Run probe-check action, THE Workbench SHALL run the `probe-check` Dev_Task on the attached Session_Log.
3. WHEN the Workbench attaches to a session whose Session_Log has a valid close record and whose Run_Record has no current Checker_Result, THE Workbench SHALL run the `probe-check` Dev_Task once.
4. THE Workbench SHALL record each Checker_Result with its trigger, argument list, start and end times, exit code, complete stdout and stderr, the Session_Log byte length and SHA-256 at the start of the run, and the parsed report when stdout is valid probe-check JSON.
5. THE Workbench SHALL display a Checker_Result as passed only when the exit code is 0 and the parsed report contains `"valid": true`.
6. IF probe-check stdout is not valid probe-check JSON, THEN THE Workbench SHALL record the raw output and exit code and SHALL display the result as a checker error.
7. WHEN the Session_Log byte length or SHA-256 differs from the values recorded with a Checker_Result, THE Workbench SHALL display that Checker_Result as stale.
8. THE Workbench SHALL NOT create a Fact_Entry or a Confirmed, Inferred, or Unknown Confidence_Tag from a Checker_Result, and SHALL display that a passed check is not a Confidence_Tag.
9. THE Run_Record SHALL hold Checker_Results in place of the user-marked probe-check status of `probe-session-companion` Requirement 13.7.

### Requirement 11: Auto_Registration of game-produced observations

**User Story:** As a tester, I want each F8 marker and F6 or F7 snapshot I take in game to attach itself to the step I am on, so that I do not have to Alt+Tab after every key press.

#### Acceptance Criteria

1. WHEN the Workbench reads a Live_Record that matches a Registration_Selector, THE Workbench SHALL evaluate the Auto_Registration rules against the Current_Step at the time of that read.
2. WHEN the Live_Record is a Marker and the Current_Step is writable, is not complete, declares a required Marker count above zero, and has fewer current Marker Registrations than that count, THE Workbench SHALL register the Marker to the Current_Step.
3. WHEN the Live_Record completes an ungrouped Probe_Snapshot and the Current_Step is writable, is not complete, declares exactly one observation for that selector, matches the declared expected id when one is declared, and has fewer current Registrations for that observation than the larger of its minimum count and 1, THE Workbench SHALL register the Probe_Snapshot to the Current_Step.
4. WHEN a Grouped_Snapshot becomes complete and the Marker that opens its interval has a current Registration to exactly one step that declares the Grouped_Snapshot's selector, THE Workbench SHALL register the Grouped_Snapshot to that step.
5. THE Workbench SHALL treat a Grouped_Snapshot as complete when it reads the next Marker, a record with a later group value, or the close record.
6. IF a registrable observation does not satisfy exactly one rule target in criteria 2 to 4, THEN THE Workbench SHALL add it to the Pending_Observations with the reason and SHALL NOT register it.
7. IF a registrable observation comes from a Backlog_Record, THEN THE Workbench SHALL add it to the Pending_Observations marked as observed while the Workbench was not attached and SHALL NOT register it.
8. THE Workbench SHALL record each Auto_Registration with provenance `auto-registered`, the rule applied, the Current_Step at read time, the read time, and the Observation_Reference.
9. THE Workbench SHALL save each Auto_Registration to the Run_Record within 1 s of the read that produced it.
10. THE Workbench SHALL keep at most one current Registration for each observation.
11. THE Workbench SHALL NOT create, number, reserve, or change a Marker or Probe_Snapshot, and SHALL display `none observed` when no matching record exists.
12. THE Workbench SHALL NOT navigate steps, mark a step complete, fill a `user` Step_Field, or select a Cross_Check outcome as a result of an Auto_Registration.

### Requirement 12: Pending observations, undo, and reassign

**User Story:** As a tester, I want unassigned observations listed with a suggested step and every automatic choice reversible, so that a wrong guess never becomes hidden evidence.

#### Acceptance Criteria

1. THE Workbench SHALL list the Pending_Observations in the current-step view with their count, reason, Observation_Reference, and suggested step.
2. THE Workbench SHALL compute the suggested step as the first Checklist_Step after the Current_Step, in checklist order, that declares the observation's selector and has fewer current Registrations than it requires.
3. WHEN the user activates the assign action for a Pending_Observation, THE Workbench SHALL register it to the chosen step with provenance `user`.
4. WHEN the user activates undo on a Registration, THE Workbench SHALL supersede that Registration with a revision and return the observation to the Pending_Observations.
5. WHEN the user reassigns a Registration, THE Workbench SHALL record a revision with the previous step, the new step, the time, an optional reason, and provenance `user`.
6. WHEN a Marker Registration is undone or reassigned, THE Workbench SHALL move every Grouped_Snapshot Registration that was made through that Marker to the Pending_Observations with the reason.
7. WHEN the Workbench resumes a Run_Record, THE Workbench SHALL restore every current and superseded Registration and every Pending_Observation without duplicates.

### Requirement 13: App-local registration actions

**User Story:** As a tester, I want to keep the in-app F8 and F6 actions for the cases the automatic rules leave pending, so that I can register an observation from the keyboard after Alt+Tab.

#### Acceptance Criteria

1. THE Workbench SHALL provide App_Local_Hotkeys and equivalent buttons that register the latest Marker and the latest primary Probe_Snapshot to the Current_Step, acting only while the Workbench window has keyboard focus.
2. WHEN an App_Local_Hotkey or its button is used, THE Workbench SHALL refresh the Session_Log, show the target Observation_Reference and Current_Step, and save the Registration with provenance `user` only after the user confirms.
3. THE Workbench SHALL describe these actions as registering records the game already wrote and SHALL display that no input is sent to NMS.

### Requirement 14: Screenshot source folders

**User Story:** As a tester, I want the Workbench to find the folders my screenshot keys save into and watch them without touching them, so that I can take screenshots in game with F12 or Win+PrtScn and attach them later.

#### Acceptance Criteria

1. THE Doctor SHALL record the discovered Steam installation directory as `steam_dir` in `.iss/local.toml`.
2. THE Workbench SHALL list as Steam candidates the existing directories `<steam_dir>\userdata\<account>\760\remote\275850\screenshots` for every account directory under `<steam_dir>\userdata`.
3. THE Workbench SHALL list as the Windows screenshots candidate the folder that the Windows Screenshots known folder resolves to, so that folder redirection is honored.
4. THE Workbench SHALL list as the Xbox Game Bar candidate the folder that the Windows Captures known folder resolves to and, when that lookup fails, `Captures` inside the Videos known folder.
5. THE Workbench SHALL let the user add, remove, enable, and disable Screenshot_Source_Folders and SHALL persist those choices in the Workbench_State_Directory.
6. IF a candidate folder is missing, unreadable, or resolves under a Protected_Root, THEN THE Workbench SHALL show it as unavailable with the reason and SHALL NOT watch it.
7. WHILE a session is attached, THE Workbench SHALL list each enabled Screenshot_Source_Folder at most once per second, without descending into subfolders, reading only directory metadata.
8. THE Workbench SHALL treat a file as a Screenshot_Candidate only when its extension is `.png`, `.jpg`, or `.jpeg`, it was absent when watching of that folder started, its capture time is no earlier than 60 s before the session start, and its size and modification time are unchanged across two consecutive listings.
9. WHEN the Workbench reads a Screenshot_Candidate, THE Workbench SHALL open it for reading only with sharing that lets other programs keep writing, renaming, or deleting it.

### Requirement 15: Screenshot tray and attachment

**User Story:** As a tester, I want new screenshots offered beside the step and observation they most likely belong to, so that one click attaches each image as evidence.

#### Acceptance Criteria

1. WHEN a Screenshot_Candidate appears, THE Workbench SHALL show it in the Screenshot_Tray with a preview, file name, source folder, and capture time, without requesting focus or user attention.
2. THE Workbench SHALL suggest as the step the Checklist_Step that was current at the capture time according to the Navigation_History.
3. THE Workbench SHALL suggest as the observation the latest Marker or Probe_Snapshot matching a screenshot prompt association of the suggested step whose timestamp is at most 2 s after and at most 120 s before the capture time.
4. WHEN exactly one step, one screenshot prompt, and one observation are suggested, THE Workbench SHALL preselect them so that one activation of the Attach action saves the screenshot.
5. IF more than one observation or screenshot prompt is plausible, THEN THE Workbench SHALL list the candidates and keep the Attach action disabled until the user chooses.
6. WHEN the user attaches a Screenshot_Candidate, THE Workbench SHALL copy it into the Run_Directory screenshot folder through the existing screenshot import rules for size, format, naming, and references.
7. THE Workbench SHALL record for each attached Screenshot_Candidate its source kind, source folder identity, original file name, capture time, the suggestion shown, and whether the user changed the suggestion.
8. WHEN the user dismisses a Screenshot_Candidate, THE Workbench SHALL remove it from the Screenshot_Tray without copying it.
9. WHEN the user activates Open screenshot folder for a Screenshot_Source_Folder, THE Workbench SHALL open that folder in Windows Explorer.
10. THE Workbench SHALL NOT open Windows Explorer, or any other window, without a user action inside the Workbench.
11. THE Workbench SHALL keep the explicit clipboard paste and file-picker import of `probe-session-companion` Requirement 11.

### Requirement 16: Log_Viewer

**User Story:** As a tester, I want a large, searchable log view, so that I can read the record stream instead of two lines of it.

#### Acceptance Criteria

1. THE Log_Viewer SHALL be placeable at the right side or the bottom of the window, SHALL be resizable with a splitter that also responds to keyboard commands, and SHALL persist its placement and size in the Workbench settings.
2. WHEN the window is at least 1200 logical points wide and the Log_Viewer is at the right side, THE Log_Viewer SHALL default to at least 40 percent of the window width and the full height below the status bar.
3. THE Log_Viewer SHALL give at least 70 percent of its height to the record list.
4. THE Log_Viewer SHALL render one row per record in a monospace font showing the sequence number, UTC time, record kind, Probe, and a summary.
5. THE Log_Viewer SHALL provide follow and pause modes that keep the reading position and the new-records indicator of `probe-session-companion` Requirements 6.10 and 16.7.
6. THE Log_Viewer SHALL filter records by record kind, Probe, marker interval, and Current_Step observations, and by case-insensitive text search over the summary and the raw JSON.
7. THE Log_Viewer SHALL show the selected record's complete JSON and SHALL copy, on user action, the selected record or every record matching the active filters as JSON Lines.
8. THE Log_Viewer SHALL lay out a number of rows per frame that depends on the visible height and not on the total number of records.
9. THE Log_Viewer SHALL show the session integrity summary as one line with an expandable detail list.
10. THE Log_Viewer SHALL show each data character that no loaded font can draw as the text `[U+XXXX]` with its hexadecimal code point.
11. THE Log_Viewer SHALL show Attempt output for the selected Pipeline_Step with the same follow, pause, search, and copy controls.

### Requirement 17: Observation summary and plain-language status

**User Story:** As a tester, I want the screen to tell me in plain words what this step still needs, so that I can tell at a glance whether I may move on.

#### Acceptance Criteria

1. THE Workbench SHALL show, in the current-step view, an Observation_Summary that lists only the Markers and Probe_Snapshots declared by the Current_Step, each with its required count, registered count, and latest registered reference or `none observed`.
2. THE Workbench SHALL make the Observation_Summary collapsible and, while it is collapsed, SHALL show one line stating how many required observations are registered.
3. THE Workbench SHALL show the full list of checklist selectors only after the user expands a collapsed control.
4. THE Workbench SHALL show, in its status bar, the session, the Probe, the log state, the save state, and the Pipeline stage in at most two wrapped lines at 100 percent text size, without clipping text.
5. THE Workbench SHALL show further session details in an expandable area that moves the following content down rather than covering it.
6. THE Workbench SHALL display durations as whole seconds below 60 s, as minutes and seconds below 1 h, and as hours and minutes from 1 h, and SHALL NOT display raw millisecond counts.
7. THE Workbench SHALL display step and run status with the labels Not started, In progress, Done, Done with gaps, Not covered, Blocked, and Reopened.
8. THE Workbench SHALL describe missing evidence as `<n> required item(s) missing` or `All required evidence present`.
9. THE Workbench SHALL render each step in the step list as one selectable row containing a Status_Badge, the step number, the title, and a second line with the plain-language status, with the whole row as the selection target and no inline buttons.
10. THE Workbench SHALL use plain words such as "session log", "run record", and "probe snapshot" in visible labels and accessible names, and SHALL keep the glossary identifiers in stored data and documentation.

### Requirement 18: Visual accessibility

**User Story:** As a tester with ordinary or low vision, I want the Workbench to meet WCAG 2.2 Level AA for contrast, text size, layout, spacing, targets, and focus, so that I can read it on a second monitor.

#### Acceptance Criteria

1. THE Workbench SHALL provide Light, Dark, and System themes, where System follows the Windows app light or dark mode.
2. WHILE Windows high contrast is active, THE Workbench SHALL draw text, backgrounds, borders, selection, and focus with the Windows system colors.
3. THE Light and Dark Palettes SHALL give normal text a Contrast_Ratio of at least 4.5:1, and large text (at least 18.66 px bold or 24 px regular) at least 3:1, against every background the text appears on (WCAG 1.4.3).
4. THE Light and Dark Palettes SHALL give control boundaries, Status_Badges, and the focus indicator a Contrast_Ratio of at least 3:1 against adjacent colors (WCAG 1.4.11).
5. THE Workbench SHALL use a regular-weight body font of at least 15 logical points at 100 percent text size.
6. THE Workbench SHALL provide a text-size setting from 100 to 200 percent in 10 percent steps and SHALL apply it in addition to the Windows display scale (WCAG 1.4.4).
7. WHEN the available width is below 720 logical points, THE Workbench SHALL switch to a single-column layout with tabs for Prepare, Steps, Current step, and Log, in which only log rows and Attempt output scroll horizontally (WCAG 1.4.10).
8. WHERE wide text spacing is selected, THE Workbench SHALL render text with line height at least 1.5 times the font size, letter spacing at least 0.12 times the font size, and paragraph spacing at least 2 times the font size, without clipped or overlapping text (WCAG 1.4.12).
9. THE Workbench SHALL give every interactive target at least 24 by 24 logical points at 100 percent text size (WCAG 2.5.8).
10. THE Workbench SHALL draw a focus indicator at least 2 logical points thick around the focused control (WCAG 2.4.7).
11. WHEN a control receives keyboard focus, THE Workbench SHALL scroll it into view so that no panel, tray, or notification covers it (WCAG 2.4.11).
12. THE Workbench SHALL persist the theme, text size, and spacing choices in the Workbench settings.

### Requirement 19: Glyph coverage and non-color status

**User Story:** As a tester, I want every status to show as readable words and shapes, so that no status turns into an empty box.

#### Acceptance Criteria

1. THE Workbench SHALL compose all Workbench-authored visible text, including labels, statuses, and accessible names, from printable ASCII characters.
2. THE Workbench SHALL draw each Status_Badge as a vector shape that differs between states, next to its text label, without using a font glyph for the shape.
3. THE Workbench SHALL convey every status by text and shape in addition to color.
4. THE Workbench SHALL load a regular-weight user-interface font and a monospace font from the Windows fonts directory when those files exist, and SHALL fall back to egui's bundled fonts otherwise.
5. THE Workbench SHALL show which font files are in use in its settings view.

### Requirement 20: Workbench settings and state

**User Story:** As a developer, I want settings and unfinished pipelines to survive a restart in a safe local folder, so that the Workbench resumes where I left off without writing anywhere else.

#### Acceptance Criteria

1. THE Workbench SHALL store its settings and the Pipeline_Records not yet copied into a Run_Directory in the Workbench_State_Directory.
2. THE Workbench SHALL write settings and Pipeline_Records by writing a temporary file in the same directory and then replacing the target.
3. IF the Workbench_State_Directory or any of its ancestors below the repository root is a symbolic link, junction, or other reparse point, or the directory resolves under a Protected_Root, THEN THE Workbench SHALL refuse writes there and SHALL run with default settings.
4. IF the settings file is malformed, THEN THE Workbench SHALL keep the file unchanged, use default settings, and show the parse error.
5. WHEN a Pipeline_Record is copied into a Run_Directory, THE Workbench SHALL keep the original bytes unchanged in the Workbench_State_Directory, SHALL record the copy's path and SHA-256 in the Run_Record, and SHALL write a transfer note naming the session, run, path, and SHA-256 beside the original.

### Requirement 21: Run_Record schema 2 and migration

**User Story:** As a reverse engineer, I want the new evidence stored in a versioned run record and old records kept intact, so that earlier Companion runs remain citable.

#### Acceptance Criteria

1. THE Workbench SHALL write Run_Records with schema 2, which adds the Pipeline summary and Pipeline_Record reference, the Game_Launch record, Session_End, Checker_Results, Registration provenance and revisions, Pending_Observations, the Navigation_History, and screenshot source metadata.
2. FOR ALL valid schema 2 Run_Records, serializing to JSON and then parsing SHALL produce an equal Run_Record.
3. WHEN the Workbench opens a schema 1 Run_Record for writing, THE Workbench SHALL require user confirmation, keep a byte-identical copy named `run-record.schema-1.json` in the same Run_Directory, and record the migration and the copy's SHA-256 in the schema 2 record.
4. THE Workbench SHALL keep a migrated schema 1 user-marked probe-check status and its revisions as legacy fields and SHALL NOT convert them into a Checker_Result.
5. WHEN the user declines a schema 1 migration, THE Workbench SHALL open the schema 1 Run_Record read-only.
6. IF a Run_Record declares a schema other than 1 or 2, THEN THE Workbench SHALL open it read-only and show the schema value.

### Requirement 22: Checklist_Definition schema 2

**User Story:** As a checklist author, I want checklist fields that read the recorded check and checker results, so that the delivered checklists stop asking testers to retype command results.

#### Acceptance Criteria

1. THE Checklist_Parser SHALL accept schema 2 definitions, which add the field source `pipeline` with `pipeline_step` and `value_pointer`, and the field source `checker` with `value_pointer`.
2. THE Checklist_Parser SHALL keep accepting schema 1 definitions with their existing rules.
3. IF a schema 1 definition declares a `pipeline` or `checker` field source, THEN THE Checklist_Parser SHALL reject the definition and name the field.
4. FOR ALL valid schema 2 Checklist_Definitions, printing to TOML and then parsing SHALL produce an equivalent definition.
5. THE Workbench SHALL fill `pipeline` fields only from recorded Pipeline_Evidence and `checker` fields only from the latest current Checker_Result, SHALL show their provenance, and SHALL NOT let the user edit them or copy them into a `user` field.
6. THE six delivered Checklist_Definitions SHALL move to schema 2 with incremented versions, replacing the user-typed check, dry-run, real-run, launch-command, and probe-check count fields with `pipeline` and `checker` fields, and keeping Test_Save, game UI, Cross_Check, and review fields as `user` fields.

### Requirement 23: Documentation and decision record

**User Story:** As the project owner, I want the new authority of the Workbench written down and the procedures updated, so that every later reader knows what the app may and may not do.

#### Acceptance Criteria

1. THE Repository SHALL contain `docs/design/ADR-0011-*.md`, a decision record that supersedes the parts of `probe-session-companion` listed in this document, records the allowlist, the no-stop rule for the Game_Launch, the `interactive_console = false` setting, and the focus rule, and states that ADR-0003 and ADR-0010 still apply.
2. THE Repository SHALL describe, in `docs/testing/probe-sessions.md`, the Workbench pipeline as the primary path, keep the manual `USER STEP:` path documented, and state that a user click in the Workbench counts as the user action.
3. THE Repository SHALL record, in `docs/testing/checklist-template.md`, the Pipeline_Record reference, the Game_Launch record, and Checker_Results in place of the user-marked probe-check status.
4. THE Repository SHALL describe, in `.kiro/steering/tech.md`, `structure.md`, and `testing.md`, `crates/README.md`, `probes/README.md`, `docs/README.md`, and `docs/testing/checklists/README.md`, the `workbench` task, the Workbench_State_Directory, Run_Record schema 2, Checklist_Definition schema 2, and the new test locations.
5. THE Repository SHALL include, in `docs/testing/companion-accessibility-review.md`, manual checks for themes, high contrast, contrast spot checks, text size through 200 percent, reflow, wide spacing, target size, the Log_Viewer, the Screenshot_Tray, and keyboard-only operation of the Pipeline, all without launching NMS or pyMHF.

### Requirement 24: Automated verification

**User Story:** As a developer, I want the pipeline, registration, screenshot, and accessibility behavior tested without the game, so that the tests can never start a real session.

#### Acceptance Criteria

1. THE Test_Suite SHALL NOT launch NMS, pyMHF, Steam, or a real `probe-run`, and SHALL NOT read or write the game installation, `%APPDATA%\HelloGames\NMS`, `%USERPROFILE%\NMS-Save-Backups`, or real Probe output.
2. THE Test_Suite SHALL inject the process launcher, clocks, filesystem roots, folder listings, known-folder results, font availability, and platform capabilities that the Workbench uses.
3. THE Test_Suite SHALL keep the pure Pipeline, Auto_Registration, screenshot discovery and correlation, contrast, duration-formatting, and glyph-escaping logic in `crates/iss-logic` and test its universal properties with `proptest` at 256 or more cases per property in `crates/iss-logic/tests/workbench_*_props.rs`.
4. THE Capability_Scan SHALL allow process-launch constructs only in the Process_Runner module, allow launch targets only from the Allowlisted_Commands, keep `NMS.exe`, Steam URLs, DLL loaders, and `rundll32` forbidden as launch targets everywhere, keep hooks, input synthesis, memory access, screen capture, and global hotkeys forbidden, and restrict `windows-sys` features to an explicit allowlist.
5. THE Test_Suite SHALL render every Workbench view headlessly at 100, 150, and 200 percent text size with the Light, Dark, and a synthetic high-contrast Palette, with egui's missing-glyph policy set to fail, and SHALL check target sizes, focus visibility, reflow, and non-color status.
6. THE Test_Suite SHALL verify argument-list preservation for paths containing spaces and apostrophes through the `echo-args` Dev_Task, process-tree cancellation through a test-only child, and that the Game_Launch start method gives a test-only stand-in child a console screen buffer as standard output, where no test child runs game, pyMHF, or probe code.
7. THE Test_Suite SHALL cover with Pester the `-ResultJson` events and results for success, each gate failure, Build_Mismatch, a dry run, a missing pyMHF executable, and paths containing spaces and apostrophes, the `interactive_console = false` setting, and the `workbench` and `companion` dispatch, using `TestDrive:` only.
8. THE Test_Suite SHALL verify that the Doctor writes `steam_dir` to `.iss/local.toml` using a temporary directory.

## Confirmed decisions

The user approved these defaults during requirements review. The requirements above already assume them.

1. **pyMHF interactive console (Requirement 6.9).** When its standard input ends, pyMHF 0.2.5 exits and terminates NMS, and its interactive prompt runs Python inside the game process. Every session `mods/pymhf.toml` therefore sets `interactive_console = false`. The Game_Launch also gets its own console (Assumption 3), so this setting is a second safeguard and keeps sessions observe-only under ADR-0010. Ctrl+C in a manual terminal still ends pyMHF as before.
2. **Doctor records `steam_dir` (Requirement 14.1).** The Workbench reuses the doctor's existing Steam discovery instead of reading the registry itself.
3. **Checklist versions (Requirement 22.6).** The six checklists move to schema 2 and new versions. Any in-progress Companion run against version 1 becomes read-only under the existing versioning rules; a new run can supersede it.
4. **Crate and task names.** The crate and binary stay `iss-companion` and the output folder stays `companion/`, so existing Run_Records and path rules stay valid. The window is titled "ISS Probe Workbench". `./dev workbench` is the new task and `./dev companion` remains as an alias.
