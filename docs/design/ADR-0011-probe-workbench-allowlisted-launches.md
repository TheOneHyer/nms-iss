# ADR-0011: Allow allowlisted launches from the Probe Workbench

- Status: Accepted
- Date: 2026-12-09
- Requirements: 23.1, 23.2, 23.3, 23.4, 23.5

## Decision

The Probe Workbench is the evolved `iss-companion` crate and binary, which the window titles "ISS Probe Workbench". It may start child processes only through its single Process_Runner, and only for these Allowlisted_Commands:

1. `check`, run as `./dev check`.
2. `test-probes`, run as `./dev test-probes`.
3. `probe-run` with `-Probes <one probe>` and `-ResultJson`, plus `-AllowBuildMismatch` and `-DryRun` when the user sets them.
4. `probe-check` with the attached `session.jsonl` path and `--format json`.
5. The Game_Launch: the `pymhf.exe run <mods directory>` specification that a real `probe-run` Runner_Result supplies.
6. Windows Explorer, opening one enabled Screenshot_Source_Folder.

Each Dev_Task starts the verified 64-bit PowerShell 7 with `-NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <repo>\tools\dev.ps1 <task> [arguments]`. Every argument is a separate element of the argument vector, and no shell command string is built. The `echo-args` diagnostic task exists in `tools/dev.ps1` and in a test-only variant of the command type. It is not on this list, and its only construction sites are test helpers that the application does not call.

A Game_Launch starts in its own console, in a new process group, with breakaway from any job object that contains the Workbench. The Workbench places it in no job. No operation in the Workbench stops, signals, suspends, kills, or writes to a Game_Launch or a Folder_Open process. Its handle only observes the exit. Closing the Workbench leaves the game running. The user ends the session through NMS's own quit action. Closing the pyMHF console ends pyMHF, and pyMHF then closes NMS (probe-workbench Requirements 8.10 and 8.11).

The runner writes `interactive_console = false` in the `[pymhf]` table of every session `mods/pymhf.toml`. With the setting false, pyMHF waits for its end event and does not read standard input. Ctrl+C in a manual terminal still ends pyMHF.

The focus rule has three parts. While a Game_Launch runs or an attached Session_Log is open, the Workbench does not request window-level keyboard focus, bring its window to the foreground, request user attention, open a window or dialog, or set itself always on top. The one exception is a direct response to a user action inside the Workbench (Requirement 9.2). App_Local_Hotkeys, meaning F8 for a Marker, F6 for the primary Probe_Snapshot, and any binding a Checklist_Definition declares, act only while the Workbench window has keyboard focus and no text field is active. The Workbench registers no global hotkey, installs no keyboard or mouse hook, and synthesizes no input. The Capability_Scan in `crates/iss-companion/tests/forbidden_capabilities.rs` enforces this by rejecting the hotkey, hook, and input-synthesis APIs and the `Win32_UI_Input_KeyboardAndMouse` windows-sys feature.

This decision also supersedes the `docs/testing/probe-sessions.md` rule "Only the user runs the printed `USER STEP:` command". A user's explicit click in the Workbench is a user action. Agents still run `probe-run` only with `-DryRun` and never activate a launch.

### Superseded probe-session-companion requirements

The table below lists the parts of `probe-session-companion` that this decision supersedes, as recorded in the Supersession table of the `probe-workbench` requirements. Requirements 1.5, 1.6, 8.4, 8.6, 11.1, 11.9, 5.2, 16.3, and 16.4 are extended, kept, or made measurable rather than removed. The table gives the exact change for each. Every other `probe-session-companion` requirement stays in force for the Workbench.

| probe-session-companion requirement | Change recorded by this ADR |
|-------------------------------------|-----------------------------|
| 1.5 (only session files, explicit paste, and file picker as inputs) | Extended. Runner_Results, Checker_Results, pyMHF output files, and watched Screenshot_Source_Folders are also inputs (probe-workbench Requirements 6, 10, and 14). |
| 1.6 (writes only inside the Session_Directory) | Extended. The Workbench_State_Directory `<repo>/.iss/workbench/` is a second authorized write root (probe-workbench Requirement 20). |
| 1.10 (never launch or control the runner, pyMHF, or NMS) | Superseded by probe-workbench Requirements 2 to 9: allowlisted launches on explicit user action. The Workbench still never starts NMS directly and never stops it. |
| 6.11 and 13.7 (`probe-check` is a separate user action with a user-marked status) | Superseded by probe-workbench Requirement 10. The Workbench runs `probe-check` and records the real output and exit code. |
| 8.4 and 8.6 (refresh, then confirm, for every annotation) | Kept for app-local manual registration (probe-workbench Requirement 13). Records observed live follow Requirements 11 and 12. |
| 11.1 and 11.9 (screenshots only from explicit paste or file picker) | Extended by probe-workbench Requirements 14 and 15: read-only folder watching. Clipboard reads stay explicit. |
| 5.2, 16.3, and 16.4 (symbols and "sufficient contrast") | Made measurable by probe-workbench Requirements 17 to 19. |

ADR-0003 (require NMS.rs and never share its hooks) and ADR-0010 (allow observe-only probe hooks) still apply. This record changes neither. The Workbench loads into no process and installs no hook. Probe hooks stay observe-only under ADR-0010, and `interactive_console = false` keeps the in-game Python prompt off, which the observe-only rule requires. The Probe_Runner keeps its NMS.rs and `winhttp.dll` conflict gates.

This record adds no tool version. Versions stay pinned in `tools/tools.toml`, and the generated inventory is `docs/tools.md`.

## Context

The Companion from `probe-session-companion` was read-only. The user ran the printed `USER STEP:` command, ran the checks by hand, and marked the `probe-check` result. The Workbench runs the same gates in the same order, with one explicit click per step, and records each output as evidence. The existing Probe_Runner, doctor, signature scanner, and `backup-saves` still enforce every gate. The Workbench calls them and does not reimplement them.

Three facts about pyMHF 0.2.5 shape these rules. First, `pymhf run` starts NMS through Steam and ends the NMS process when pyMHF ends after starting it. Second, with the interactive console on, pyMHF reads Python commands from standard input, and the commands run inside the game process. At end of file, `input()` raises an error that pyMHF does not catch in that loop, so its cleanup runs and ends the NMS process it started. Third, importing pyMHF 0.2.5 creates prompt_toolkit output that fails unless standard output is a real console, so a Workbench-started pyMHF needs its own console. The first two facts come from `probes/.venv/Lib/site-packages/pymhf/main.py`. The Steam launch is at lines 281 and 282, where `steam_gameid` selects a `steam://rungameid/` launch. The cleanup that ends a started game is at lines 642 to 655, where `REMOVE_SELF` and `start_exe` are both true by default (lines 44 and 244). The interactive input loop is at lines 583 to 606. The third fact comes from the research findings in the `probe-workbench` design and was not re-verified for this record.

The no-stop rule follows from the first fact. If the Workbench stopped pyMHF, it would also end the game, and closing the Workbench must not end a session. Breakaway from the Workbench's job keeps the game alive after the Workbench exits. If Windows refuses the breakaway, the Workbench starts nothing and shows the runner's command for the user to run in a separate terminal.

## Consequence

The Workbench can now start a short, fixed list of processes on a click. A new launch target, argument pattern, or launch path needs a superseding decision and a matching change to the allowlist and the Capability_Scan.

The no-stop rule means the Workbench cannot end a hung game. Recovery is the NMS quit action or closing the pyMHF console, as it would be without the Workbench.

The rules are enforced by the Process_Runner module boundary, the Capability_Scan, the Pester tests for `-ResultJson` and `interactive_console = false`, and the Process_Runner tests that use a test-only stand-in child. The Test_Suite never launches NMS, pyMHF, Steam, or a real `probe-run`. The manual review in `docs/testing/companion-accessibility-review.md` covers the Workbench surfaces without starting the game.
