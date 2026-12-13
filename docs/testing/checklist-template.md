# In-game test checklist template

Copy this template for one manual test run. Every run must use a dedicated,
backed-up test save established with [test-save.md](test-save.md). Never run a
check against a save the user cares about. If the test save, its backup, or the
slot/file mapping is not recorded, stop before launching the game.

Any command that writes, renames, or deletes under the real saves folder or the
game installation requires explicit user confirmation of that exact operation
and its paths. Do not perform such a write merely because it appears in a
checklist.

## Run record

- Date/time and tester:
- Purpose and expected behaviour:
- ISS commit / build:
- Game build and NMS.rs version (from `./dev doctor`):
- Test-save account folder (`st_*`):
- Test-save slot marker and paired files:
- Backup directory and `backup-manifest.json` verification result:
- Steam Cloud state and conflict choice, if any:
- Relevant starting state (inventory, location, currencies, containers):

## Pre-flight

- [ ] The dedicated test save and its slot/file pair are identified as described
      in [test-save.md](test-save.md).
- [ ] `./dev backup-saves` completed with exit code 0 and every SHA-256 hash
      matched. Record the new backup directory above.
- [ ] The game is closed before any backup or restore operation.
- [ ] If this run follows a restore, the Steam Cloud conflict-prevention steps
      in [test-save.md](test-save.md) were completed and the test save loaded.
- [ ] Required automated checks pass (`./dev check`, plus `./dev test-scripts`
      when scripts changed).
- [ ] `./dev doctor` reports no required failure relevant to this run and no
      unresolved `Binaries\winhttp.dll` conflict.
- [ ] The read-only dump method and its output path are ready. Dump output goes
      outside the saves and game folders, normally under `probes/output/`.
- [ ] The feature/configuration under test is enabled as intended. No other
      mod or setting changes are made during the run without recording them.

## Procedure

1. [ ] Launch the game and load only the recorded test-save slot.
2. [ ] Confirm the slot's identifying marker and record the starting state.
3. [ ] Perform the test action:
   - Action:
   - Input/setup:
   - Expected result:
4. [ ] Record the observed result and any logs or screenshots:
5. [ ] Repeat with the planned variations, if any, keeping each variation and
   its expected result separate:
6. [ ] Confirm that no non-test slot was loaded or intentionally changed.

## Probe Workbench evidence

Complete this section only when the run uses the Probe Workbench, started with
`./dev workbench`. For a handwritten run, write `not used` here and leave the
fields blank. The Workbench is optional: the Run record, Pre-flight, Procedure,
and final persistence check remain required and authoritative. The Workbench
reads `session.json`, `session.jsonl`, the checklist definition, the pyMHF log
names, and any watched screenshot folder, read-only. It writes only under
`probes/output/<session-id>/companion/<run-id>/` and its state directory
`.iss/workbench/`.

### Workbench run identity

- Run id (the `companion/<run-id>/` folder):
- Run_Record path (`probes/output/<session-id>/companion/<run-id>/run-record.json`):
- Session id and Session_Directory-relative Session_Log path (`session.jsonl`):
- Checklist name:
- Checklist version and schema:
- Checklist SHA-256 (lowercase hex over the exact definition file bytes):
- Workbench version (the `iss-companion` build):
- Session_Integrity_State (status, last update, last sequence, and any affected
  byte/line ranges):
- Closing record end time and observation count, or `none observed`:
- Integrity counters and gaps (malformed, out-of-order, errors, anomalies,
  layout-unverified, skipped hooks, dropped records):

### Pipeline_Record and Game_Launch

For a Workbench run, record the Pipeline_Record that produced this session and the
Game_Launch it started. The Workbench copies the Pipeline_Record and its Attempt
output into the run's `pipeline/` folder. The copied record keeps every Attempt,
including reruns.

- Pipeline_Record path (`probes/output/<session-id>/companion/<run-id>/pipeline/pipeline-record.json`) and its SHA-256:
- Probe named by the Pipeline_Record:
- Pre-flight acknowledgment text and time:
- Attempts, one row each: step, attempt number, argument list, start and end
  time, exit code, outcome, and output file references:
- Build_Mismatch confirmation text, Game_Build, nmspy version, and time, when
  the dry run required it:
- Game_Launch argument list, `PATH` prefix, working directory, start time, and
  process id:
- Game_Launch end time and exit code, when the Workbench observed them. A nonzero
  exit code is recorded as evidence and does not by itself fail the session:
- pyMHF log files in the Session_Directory at Session_End (names, sizes, and
  modification times):
- Session_End time and cause (close record read, or pyMHF exited and the
  Session_Log stayed idle for 5 seconds):

### Marker and Probe_Snapshot references

Record the Observation_Reference for each annotation used. Do not infer or
invent a marker/snapshot number that the Session_Log does not contain.

| Step id | Evidence id | Kind (marker / Probe_Snapshot / call / sequence / window) | Observation_Reference (selector, seq/line, timestamp, stable id/context) | layout_unverified | Label / note |
|---------|-------------|-----------------------------------------------------------|---------------------------------------------------------------------------|-------------------|--------------|
|         |             |                                                           |                                                                           |                   |              |

### Screenshot references

Paths are relative to the Session_Directory. The Companion never modifies the
original image.

| Step id | Screenshot relative path | Associated Observation_Reference | Caption |
|---------|--------------------------|----------------------------------|---------|
|         |                          |                                  |         |

### Cross_Checks

Repeat one block per Cross_Check. The UI value is user-entered; the probe value
is Session_Log-derived. Never copy a probe value into the UI value field or
select an outcome from automatic equality.

- Cross_Check prompt id / step id:
- UI label, state, and user-entered value:
- Probe value and Observation_Reference (selector, seq/line, timestamp, stable
  id/context, layout-unverified state):
- User-selected outcome (`match` / `mismatch` / `unresolved` / `not-observed`):
- Discrepancy note containing both values when they differ, are missing, or are
  layout-unverified:
- Recorded time:

A missing or layout-unverified observation remains a discrepancy or evidence
gap; it is not Confirmed evidence.

### Anomalies and gaps

Repeat per anomaly: step id, timestamp, optional Observation_Reference,
description, and effect on evidence coverage. Include the not-covered reason
when a required starting state or action could not be performed.

- Anomaly / gap:
- Run-level gap summary (incomplete session, missing close, skipped hooks,
  layout-unverified records, marker/snapshot mismatches, screenshot failures):

### Completion_Status

Status is user-selected and separate from calculated evidence readiness. Offer
`completed` only when no required gap remains; otherwise offer
`completed-with-gaps` with the reason. Editing a completed run reopens it and
retains the prior status in history.

- Per-step Completion_Status and remaining evidence gaps:
- Run Completion_Status (`in-progress` / `reopened` / `completed` /
  `completed-with-gaps`):
- Completed-with-gaps reason and remaining gaps:
- The save, reload, dump, and compare outcomes are recorded in the final
  persistence check below, in that order; record any deviation as an anomaly.

### Checker_Results (`probe-check`)

The Workbench runs the Probe_Output_Checker itself: at Session_End, when it attaches
to a closed session that has no current result, and when the user activates Run
probe-check. Each run adds a Checker_Result to the Run_Record. Record what the
Workbench shows. Do not retype the summary:

- Trigger (`session-end`, `attach`, or `on-demand`) and time:
- Arguments and exit code:
- Session_Log byte length and SHA-256 at the start of the run:
- Result. `passed` requires exit code 0 and a report with `"valid": true`. A
  non-JSON stdout is a `checker error`. A result is `stale` when the Session_Log
  length or SHA-256 has changed since the run:
- Raw stdout and stderr files under the run's `pipeline/` folder:
- Checker output and review (counts by probe and record kind, errors, anomalies,
  layout-unverified records, skipped hooks, dropped records, closing record):

A passed Checker_Result is structural evidence. It is not a Confidence_Tag and
creates no Fact_Entry. For Probe evidence, a missing, failed, stale, or checker
error result leaves a gap. Follow the common finish in
[probe-sessions.md](probe-sessions.md) before citing a Fact_Entry.

On the manual path, run the Probe_Output_Checker in a terminal and record its
command, exit status, and output as an ordinary note. That note is not a
Checker_Result. A Run_Record migrated from schema 1 keeps its earlier user-marked
probe-check status as a legacy field. The migration does not convert that status
into a Checker_Result.

## Final persistence check

These are the final four steps of every run. Do not add cleanup steps after
them; finish any required cleanup before starting this section.

1. [ ] **Save the game** in the test slot using the game's save action. Record
   the save time and whether the automatic or manual save was updated.
2. [ ] **Reload the save**: leave the loaded state and load that same test-save
   slot again. Confirm it is the test slot, not a different slot or an older
   restore point.
3. [ ] **Dump the relevant state** with the run's read-only dump procedure.
   Record the dump path, the state covered, and any log needed to interpret it.
4. [ ] **Compare against the expected result**: compare the post-reload dump
   with the expected result recorded before the run, not merely with the
   pre-save observation. Record actual result, differences, and pass/fail:
