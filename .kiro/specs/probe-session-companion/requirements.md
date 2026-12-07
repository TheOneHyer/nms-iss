# Requirements Document

## Introduction

**probe-session-companion** is a local, external desktop companion for manual Probe_Sessions. It gives the user a "dummy friendly" second-monitor surface for following the existing checklist, watching the live Session_Log, labelling observations, and collecting screenshots and notes as evidence. It supports the six existing diagnosis Probes without Probe-specific application code and supports future checklists through versioned data definitions.

The Companion does not participate in the game or the probe process. It reads `session.json`, `session.jsonl`, and Checklist_Definitions, accepts screenshots explicitly supplied by the user, and writes only its Run_Record and screenshot evidence beneath the existing `probes/output/<session-id>/` directory. It never writes under the game installation, the saves folder, or `%USERPROFILE%\NMS-Save-Backups`, and it does not alter Probe behavior.

The Companion assists the manual procedure in `docs/testing/probe-sessions.md` and `docs/testing/checklist-template.md`; it does not replace that procedure, the Probe_Output_Checker (`probe-check`), the RE_Notes review, or the user's comparison of a game UI value with a probe observation. A Companion-produced Run_Record is evidence to cite, not proof that a Fact_Entry is Confirmed.

### Scope Boundaries

**In scope:** session discovery and read-only session attachment; reusable Checklist_Definitions for all six current Probes and future Probes; current-step guidance and progress; live Session_Log tailing and integrity status; marker and probe-specific snapshot tracking; app-local annotation hotkeys after Alt+Tab; per-step notes, UI values, labels, anomalies, and Cross_Check records; clipboard and file screenshots; resumable Run_Records; accessibility and second-monitor behavior; automated tests using synthetic fixtures.

**Out of scope:** game overlays; DLL injection; game-process memory reads; game hooks; global hotkeys; synthetic keyboard or mouse input; game automation; launching or controlling NMS, pyMHF, or the Probe_Runner; changes to Probes, game memory, game files, saves, or backups; screen scraping or OCR of the game; automatic extraction of UI values from probe records; automatic Cross_Check agreement; replacing `probe-check`; creating or promoting RE_Notes facts automatically.

### Assumptions

1. The existing Probe_Runner creates the Session_Directory, `session.json`, and the initial session files. The Companion attaches to an existing Session_Directory and does not create a Probe_Session.
2. The user starts the game through the existing User_Step and performs every in-game action. The Companion is only an observer and note-taking tool.
3. The user reads values from the game UI and enters those values into the Companion. Probe records may supply the probe side of a comparison, but never the UI side.
4. Checklist_Definitions reproduce the current procedures in `docs/testing/probe-sessions.md`, including the common pre-flight and final persistence checks, at a recorded definition version.
5. Existing Build_Mismatch, evidence, and Cross_Check rules remain unchanged. The Companion displays session metadata and evidence gaps but does not upgrade Confidence_Tags.
6. Exact GUI framework, checklist storage format, run-record filename, screenshot filename scheme, and session-discovery mechanism are design decisions and are not fixed by these requirements.

## Glossary

- **Companion**: The external local desktop application defined by this document.
- **NMS**: No Man's Sky, the game observed by the Probes. The Companion never reads its memory or controls its process.
- **nmspy**: The NMS.py library that supplies the probe layouts and records the version named in Session_Metadata and the Session_Header.
- **pyMHF**: The Python hooking framework that hosts the Probes during a Probe_Session. The Companion neither runs under it nor controls it.
- **Probe**: One of the existing diagnosis probes: `inventory_layout`, `reach_watch`, `take_trace`, `picker_scroll`, `item_names`, or `entry_points`, or a future Probe with a compatible Session_Log and Checklist_Definition.
- **Probe_Runner**: The existing `./dev probe-run` task that checks preconditions, creates the Session_Directory and stubs, and prints the User_Step command. It does not launch NMS itself.
- **User_Step**: An action only the user performs, printed by the Probe_Runner as a `USER STEP:` line.
- **Probe venv**: The git-ignored Python virtual environment at `probes/.venv/` used to run the Probes. The Companion and its tests do not require it.
- **Probe_Session**: One user-started run of NMS with one or more Probes loaded through the existing Probe_Runner.
- **Session_Directory**: The existing `probes/output/<session-id>/` directory for one Probe_Session.
- **Session_Metadata**: The `session.json` file in a Session_Directory.
- **Session_Log**: The `session.jsonl` file in a Session_Directory.
- **Session_Header**: The first Session_Log record, which identifies the session, Game_Build, `nmspy` version, `pymhf` version, Build_Mismatch state, loaded Probes, and start time.
- **Marker**: An observation of the Probe's F8 marker sequence in the Session_Log. A Marker is produced in the game, never by the Companion.
- **Probe_Snapshot**: A Probe-specific observation such as an `inventory_layout` F6 snapshot or an `item_names` F7 snapshot, identified by its record kind and snapshot number or other stable log reference.
- **Observation_Reference**: A stable reference to a Session_Log record using its session id, sequence number, record kind, timestamp, and any Probe-specific marker, snapshot, call, or window identifier needed to locate it.
- **Checklist_Definition**: Versioned data that describes one reusable manual checklist, its applicable Probes, and its ordered Checklist_Steps. The physical format and location are design decisions.
- **Checklist_Step**: One ordered instruction with expected observations, evidence requirements, input fields, and prompts.
- **Step_Field**: A Checklist_Definition-declared value that the user enters for a Checklist_Step, such as a UI label, grid coordinate, amount, location, thread observation, or note.
- **Cross_Check**: A user-recorded comparison between a value shown by the game UI and a referenced probe observation. It does not include automatic agreement detection.
- **Run_Record**: The Companion's versioned, incrementally saved record of one checklist execution under a Session_Directory.
- **Evidence_Item**: A Marker or Probe_Snapshot label, note, Step_Field value, screenshot, anomaly, or Cross_Check retained in the Run_Record.
- **Annotation**: A user-entered label, note, Step_Field value, screenshot association, or Cross_Check value. Annotation never changes the Session_Log.
- **App_Local_Hotkey**: A keyboard shortcut that acts only while the Companion window has keyboard focus. It does not register a system-wide hotkey and does not send input to another process.
- **Session_Integrity_State**: The Companion's displayed assessment of readable Session_Metadata, Session_Header validity, JSONL parse state, sequence ordering, closing-record presence, and anomalies. It is not a `probe-check` result.
- **Completion_Status**: The user-visible state of a Checklist_Step or Run_Record, including whether required evidence is present, missing, or explicitly accepted with a recorded gap.
- **layout_unverified**: The Session_Log flag a Probe applies to an observation read through `nmspy` layouts during a Build_Mismatch. It is displayed as an evidence limitation, never upgraded by the Companion.
- **Game_Build**: The Hello Games build number recorded in Session_Metadata and the Session_Header.
- **Build_Mismatch**: The condition in which the installed `nmspy` version differs from the Game_Build.
- **Test_Save**: The dedicated, backed-up save slot defined by `docs/testing/test-save.md`.
- **RE_Notes**: The reverse-engineering notes under `docs/re-notes/`.
- **Probe_Output_Checker**: The existing `iss-tools probe-check` command, which remains the authority for Session_Log validation summaries used by the diagnosis workflow.

## Requirements

### Requirement 1: External, read-only safety boundary

**User Story:** As the project owner, I want the Companion to stay completely outside the game and probe process, so that using it cannot change the behavior or evidence of a Probe_Session.

#### Acceptance Criteria

1. THE Companion SHALL run as a separate local desktop process and SHALL NOT load as a plugin, module, library, overlay, or injected component in the NMS or pyMHF process.
2. THE Companion SHALL NOT read NMS process memory, install or invoke hooks, call game functions, patch game code, or access game state through any API other than the user-supplied Session_Metadata and Session_Log files.
3. THE Companion SHALL NOT draw over, attach a window to, capture pixels from, or synthesize keyboard or mouse input for NMS.
4. THE Companion SHALL NOT register system-wide hotkeys or install keyboard or mouse hooks. App_Local_Hotkeys SHALL operate only while the Companion has keyboard focus.
5. THE Companion SHALL use Session_Metadata, the Session_Log, and Checklist_Definitions as its only session-state inputs, except for image data explicitly pasted by the user or files explicitly selected through the screenshot file picker.
6. THE Companion SHALL confine every write to a Run_Record, the atomic temporary file used to replace that Run_Record, or a screenshot evidence file inside an existing Session_Directory whose resolved path is beneath the configured `probes/output/` root.
7. IF a Session_Directory, output path, screenshot destination, symbolic link, junction, or reparse point resolves outside `probes/output/<session-id>/`, THEN THE Companion SHALL refuse the operation and SHALL display the rejected path and reason.
8. THE Companion SHALL NOT write to the game installation, `%APPDATA%\HelloGames\NMS`, `%USERPROFILE%\NMS-Save-Backups`, a `backup_dir` named in Session_Metadata, or any other saves location, regardless of user-entered paths or metadata values.
9. THE Companion SHALL NOT modify Session_Metadata, the Session_Log, Probe source files, Checklist_Definitions, backup manifests, or an original screenshot file.
10. THE Companion SHALL NOT create or delete a Session_Directory and SHALL NOT launch, stop, or control NMS, pyMHF, the Probe_Runner, or a Probe.
11. IF a safety check cannot establish that a proposed read or write is permitted, THEN THE Companion SHALL refuse the operation, preserve existing evidence, and present an actionable error without retrying through a less restrictive path.

### Requirement 2: Session discovery, attachment, and metadata

**User Story:** As a tester, I want to open the correct probe session and see its identity and compatibility state, so that evidence is attached to the right run.

#### Acceptance Criteria

1. WHEN the user opens session selection, THE Companion SHALL list existing Session_Directories beneath `probes/output/` with each available session id, start time, loaded Probe names, Game_Build, `nmspy` version, and Build_Mismatch state.
2. WHEN the user selects a Session_Directory, THE Companion SHALL read Session_Metadata and the Session_Header without opening either file for writing.
3. THE Companion SHALL display the session id, Session_Directory, loaded Probes, start time, Game_Build, `nmspy` version, `pymhf` version, Build_Mismatch state, and available backup directory as read-only metadata; displaying `backup_dir` SHALL NOT cause the Companion to access that directory.
4. IF the Session_Metadata session id, Session_Header session id, and Session_Directory name disagree, THEN THE Companion SHALL identify the session as mismatched, name each observed value, and SHALL NOT silently merge evidence from those identities.
5. IF Session_Metadata is missing or malformed, THEN THE Companion SHALL show the missing or invalid fields and SHALL NOT present the session as ready for a new checklist run.
6. IF the Session_Log is missing while Session_Metadata is valid, THEN THE Companion SHALL show a waiting-for-log state, SHALL allow checklist preparation that does not claim observations, and SHALL begin tailing if the log is later created.
7. WHEN a session names a Probe that has no compatible Checklist_Definition, THE Companion SHALL identify that Probe as unsupported and SHALL NOT substitute another Probe's checklist.
8. WHERE a Session_Metadata file names multiple Probes, THE Companion SHALL require the user to select a compatible checklist and SHALL keep Observations and annotations associated with that checklist's Probe context.
9. THE Companion SHALL treat Session_Metadata and Session_Header values as source data rather than user-confirmed UI values and SHALL preserve those values in the Run_Record.

### Requirement 3: Data-driven Checklist_Definitions

**User Story:** As a checklist author, I want to add or revise a probe checklist as data, so that supporting a new probe does not require Companion code changes.

#### Acceptance Criteria

1. THE Companion SHALL load Checklist_Definitions from versioned data and SHALL NOT require Probe-specific rendering, navigation, logging, screenshot, or annotation branches in application code.
2. THE Checklist_Definition model SHALL include a schema version, checklist name, checklist version, applicable Probe names, source reference, and ordered Checklist_Steps.
3. THE Checklist_Step model SHALL support a stable step id, order, title, instruction text, next-action text, expected observations, required Marker expectations, required Probe_Snapshot expectations, Step_Fields, screenshot prompts, Cross_Check prompts, and completion rules.
4. THE Step_Field model SHALL support a stable field id, label, data type, required state, help text, optional unit, optional allowed values, and whether the value is user-observed, derived from Session_Metadata, or derived from a Session_Log observation.
5. THE Checklist_Definition model SHALL distinguish user-entered UI values from Session_Log-derived values so that a probe value cannot populate a field designated as a game UI observation.
6. THE Checklist_Definition model SHALL support required and optional screenshot prompts, each with instruction text and an association requirement for a Checklist_Step and a Marker or Probe_Snapshot.
7. THE Checklist_Definition model SHALL support a Cross_Check prompt that names the game UI value to observe, the relevant Session_Log record or value to inspect, the required Observation_Reference, and the comparison choices available to the user.
8. THE Checklist_Definition model SHALL represent common run-record fields, Test_Save and backup pre-flight, relevant starting state, per-Probe procedure steps, anomalies, and the final save, reload, dump, and compare sequence.
9. IF a Checklist_Definition is malformed, has an unsupported schema version, contains duplicate step or field ids, or lacks a required step property, THEN THE Companion SHALL report the definition name, location, and offending field and SHALL NOT partially present that definition as valid.
10. WHEN a valid Checklist_Definition for a new Probe is added without changing Companion code, THE Companion SHALL make that checklist available through the same session, navigation, annotation, screenshot, and Run_Record behavior used by existing Probes.
11. WHEN a Checklist_Definition version changes, THE Companion SHALL preserve existing Run_Records against their original checklist name and version and SHALL NOT silently reinterpret old annotations under the new definition.

### Requirement 4: Checklists for all existing diagnosis Probes

**User Story:** As a tester, I want the Companion to carry the actual procedures for all six diagnosis Probes, so that I can run each one without maintaining a parallel handwritten checklist.

#### Acceptance Criteria

1. THE delivered Checklist_Definitions SHALL include one compatible definition for each of `inventory_layout`, `reach_watch`, `take_trace`, `picker_scroll`, `item_names`, and `entry_points`.
2. EACH delivered Checklist_Definition SHALL identify its source section in `docs/testing/probe-sessions.md` and SHALL include the common safety, Test_Save, pre-flight, marker-protocol, Cross_Check, `probe-check`, and final persistence requirements applicable to that Probe.
3. THE `inventory_layout` definition SHALL include the main-menu and stable-world snapshots, exosuit general, technology, cargo, multi-tool, ship, vehicle/exocraft, freighter, storage-container, and post-reload F6 observations, with the visible grid, slot, item, amount, maximum, stack, and player-state fields needed for its Cross_Checks.
4. THE `reach_watch` definition SHALL include list samples, base interior and exterior transitions, floor and wall positions, freighter and ship transitions, quiet and active cadence intervals, loaded-versus-listed container observations, and the post-reload comparison.
5. THE `take_trace` definition SHALL include the partial, stack-fill, and full-inventory cases; before and after source and destination values; ordered Marker and call/sequence references; the unchanged-state outcome when no hooked call occurs; and the post-reload comparison.
6. THE `picker_scroll` definition SHALL include mouse-wheel and controller actions for the inventory page and the item picker, first and last visible entries, selection, direction, separate inventory and popup offset observations, and post-reload checks.
7. THE `item_names` definition SHALL include the custom/default/custom container-name sequence, snapshots for each required view, item identity and display-name fields, `mInventories[12]` verification, text-pair observations, fallback text, and post-reload checks.
8. THE `entry_points` definition SHALL include main-menu, world-idle, movement, inventory, frontend-page, game Sort, repeated open/close, and extended idle windows, with per-candidate count, thread, and timing observations.
9. EACH delivered Checklist_Definition SHALL distinguish required evidence from optional observations and SHALL provide a recorded not-covered or anomaly path when a required starting state or action cannot be performed.
10. THE delivered Checklist_Definitions SHALL NOT require the user to consult a hard-coded Probe procedure in the Companion source, although they MAY link to the authoritative Markdown procedure for additional explanation.

### Requirement 5: Current-step guidance and navigation

**User Story:** As a tester, I want the current step and next action to be unmistakable on a second monitor, so that I can follow the procedure without losing my place.

#### Acceptance Criteria

1. WHILE a checklist run is active, THE Companion SHALL display the current step number and total, title, full instruction, next action, expected observations, required Marker and Probe_Snapshot status, and relevant screenshot and Cross_Check prompts.
2. THE Companion SHALL display a navigable step list with each step's Completion_Status and evidence-gap count, using text or symbols in addition to color.
3. THE Companion SHALL provide explicit previous-step and next-step actions and SHALL allow the user to revisit any earlier or later step without deleting its existing Evidence_Items.
4. THE Companion SHALL require an explicit user navigation action and SHALL NOT advance or mark a step complete solely because a Marker, Probe_Snapshot, or matching-looking log record appeared.
5. WHEN the user revisits a step, THE Companion SHALL show its current annotations and retained history, distinguish expected values from user-entered actual values, and allow corrections through the revision behavior in Requirement 10.
6. THE Companion SHALL keep instructions, notes, status, and entered values readable through text wrapping and scrolling and SHALL NOT hide required instructions behind hover-only controls.
7. THE Companion SHALL visually distinguish the final save, reload, dump, and compare steps from ordinary procedure steps and SHALL state that cleanup must be finished before that sequence begins.
8. WHEN a run is resumed, THE Companion SHALL restore the last explicitly selected step and SHALL allow the user to choose a different step before continuing.

### Requirement 6: Live Session_Log tailing and integrity reporting

**User Story:** As a tester, I want the Companion to follow the growing log and report gaps honestly, so that I can see what evidence exists without treating a damaged log as complete.

#### Acceptance Criteria

1. WHEN a valid Session_Header is available, THE Companion SHALL tail Session_Log records as they are appended, using read-only access and preserving the writer's ability to continue appending.
2. THE Companion SHALL validate each record as JSON and SHALL track required record fields, monotonic sequence numbers, record kinds, timestamps, Probe names, and Observation_References.
3. IF a line is malformed or lacks a required field, THEN THE Companion SHALL record an integrity error with its line number and available context and SHALL continue processing later complete lines when possible.
4. IF a trailing partial line is present, THEN THE Companion SHALL defer that line until it is complete and SHALL NOT permanently classify a later completed version of the same line as malformed.
5. IF sequence numbers are not strictly increasing, THEN THE Companion SHALL identify the first out-of-order line and both sequence values and SHALL mark the session evidence as having an integrity gap.
6. IF the Session_Log has no closing record, THEN THE Companion SHALL display that the log is open or incomplete and SHALL NOT display it as closed or complete.
7. WHEN a valid closing record is observed, THE Companion SHALL display its end time and observation count while keeping the Session_Integrity_State separate from any `probe-check` result.
8. THE Companion SHALL display counts and details available for errors, anomalies, layout-unverified records, skipped hooks, dropped records, malformed records, and out-of-order records without treating skipped hooks as observations.
9. IF the Session_Log is truncated, replaced, shrinks, or becomes unreadable, THEN THE Companion SHALL stop presenting new observations as continuous, identify the affected byte or line range when available, and preserve already captured annotations for user review.
10. THE Companion SHALL show live, waiting, paused, stale, malformed, truncated, and closed states with a text status and last-update time, and SHALL NOT steal focus or discard the user's reading position when new records arrive.
11. THE Companion SHALL provide the existing `probe-check` command for the selected Session_Log as a separate user action or instruction and SHALL NOT claim that the Companion has performed or passed that check.

### Requirement 7: Marker and Probe_Snapshot tracking

**User Story:** As a tester, I want the latest game-produced marker and probe snapshot clearly separated, so that labels point to the observation the user actually intended.

#### Acceptance Criteria

1. THE Companion SHALL derive Marker and Probe_Snapshot identities from Session_Log records using Checklist_Definition-configured record selectors rather than Probe-specific application branches.
2. THE Companion SHALL display the latest Marker and latest Probe_Snapshot independently, including available number or id, record kind, Probe, timestamp, sequence number, and snapshot or window context.
3. THE Companion SHALL preserve the distinction between a Marker, an F6/F7 Probe_Snapshot, a `take_trace` call or sequence, and an `entry_points` time window and SHALL NOT treat one kind as proof of another.
4. WHEN no Marker or Probe_Snapshot has been observed, THE Companion SHALL display `none observed` and SHALL NOT synthesize, increment, or reserve a game Marker or Probe_Snapshot number.
5. IF a user label references an observation that is absent from the Session_Log, THEN THE Companion SHALL reject that association and SHALL retain the user's text for correction.
6. IF more than one plausible Probe_Snapshot exists for the same user annotation, THEN THE Companion SHALL show the candidates with their Observation_References and require the user to choose or mark the association unresolved.
7. IF Marker order, Probe_Snapshot order, timestamps, or checklist expectations disagree, THEN THE Companion SHALL record a marker/snapshot mismatch anomaly with both references and SHALL preserve the original records.
8. THE Companion SHALL show the expected observation next to the observed latest Marker or Probe_Snapshot without auto-filling user UI fields or declaring that the action occurred correctly.

### Requirement 8: App-local annotation hotkeys

**User Story:** As a tester, I want to Alt+Tab to the Companion and use familiar shortcuts to label the last observation, so that annotation is fast without sending input to the game.

#### Acceptance Criteria

1. THE Companion SHALL provide App_Local_Hotkeys for labelling the latest Marker and the latest Probe_Snapshot, with default bindings that include F8 for Marker annotation and F6 for Probe_Snapshot annotation where those keys do not conflict with the desktop environment.
2. WHERE a Checklist_Definition uses a different Probe_Snapshot kind, such as an `item_names` F7 observation, THE Companion SHALL display the applicable app-local annotation action and binding without changing Probe behavior.
3. WHILE NMS has keyboard focus, THE Companion SHALL perform no annotation action and SHALL NOT intercept the F8, F6, or F7 keys used by the Probe.
4. WHEN an App_Local_Hotkey is invoked, THE Companion SHALL first refresh the Session_Log view, then show the selected Observation_Reference, current Checklist_Step, and proposed label action for user confirmation.
5. IF no eligible Marker or Probe_Snapshot exists, THEN THE Companion SHALL show that no game-produced observation is available and SHALL NOT create a substitute observation.
6. IF the refreshed latest observation differs from the observation visible before the hotkey was pressed, THEN THE Companion SHALL identify the change and require confirmation of the new target before saving the Annotation.
7. THE Companion SHALL describe hotkey actions as annotations only and SHALL NOT send F8, F6, F7, text, or confirmation input to NMS or pyMHF.
8. THE Companion SHALL show the active App_Local_Hotkey bindings and their focus scope in the UI and SHALL provide equivalent keyboard-focusable buttons for every hotkey action.
9. WHEN an Annotation is saved, THE Companion SHALL associate it with the confirmed Observation_Reference and Checklist_Step and SHALL allow later correction through Requirement 10 without losing the original Annotation.

### Requirement 9: Notes, Step_Fields, and anomalies

**User Story:** As a tester, I want to record what the game showed and anything unexpected for each step, so that the run remains understandable after the session.

#### Acceptance Criteria

1. THE Companion SHALL provide per-step notes and every Step_Field declared by the active Checklist_Definition.
2. THE Companion SHALL label Step_Fields that represent game UI values as user-observed and SHALL require the user to enter or explicitly confirm each such value.
3. THE Companion SHALL validate entered values against the declared type, required state, allowed values, and units, and SHALL report validation errors next to the field without discarding the entered text.
4. THE Companion SHALL allow the user to record an anomaly with a timestamp, Checklist_Step, optional Observation_Reference, description, and effect on evidence coverage.
5. THE Companion SHALL distinguish an expected observation, an actual user-entered observation, a Session_Log-derived value, and an unresolved discrepancy in the Run_Record.
6. THE Companion SHALL preserve user-entered values when log updates, step navigation, or a temporary Session_Log error occurs.
7. WHERE a Checklist_Step permits a not-covered outcome, THE Companion SHALL require the reason and SHALL retain that outcome as a gap rather than a successful observation.

### Requirement 10: Non-destructive revisions and resume

**User Story:** As a tester, I want to correct a label or value and resume after restarting the app, so that mistakes do not destroy evidence or force me to repeat an in-game session.

#### Acceptance Criteria

1. THE Companion SHALL save each committed Annotation and Completion_Status change to the Run_Record without waiting for the Probe_Session to end.
2. WHEN a user changes an existing label, note, Step_Field value, Completion_Status, or Observation_Reference, THE Companion SHALL retain the previous value, new value, change time, and optional correction reason in revision history.
3. WHEN a user changes a screenshot association or Cross_Check value, THE Companion SHALL retain the original association or value and its history and SHALL NOT delete the underlying screenshot or Session_Log record.
4. THE Companion SHALL distinguish the current Annotation value from superseded values and SHALL make the current value and revision history available for review.
5. WHEN the Companion restarts, THE Companion SHALL reload the selected Session_Directory, Session_Metadata, Session_Log, Checklist_Definition identity, Run_Record, current annotations, revision history, and screenshot references, then resume tailing without duplicating Evidence_Items.
6. IF the Run_Record references a Checklist_Definition version that is unavailable or incompatible, THEN THE Companion SHALL preserve the Run_Record and open it in a read-only or explicitly migrated mode rather than silently applying another version.
7. IF the Run_Record is malformed or partially written, THEN THE Companion SHALL preserve the damaged file, report the recoverable range, and require user confirmation before creating a recovery record.
8. IF a Run_Record save fails, THEN THE Companion SHALL report that the latest change is not durable, retain the in-memory value when possible, and allow retry without claiming success.
9. THE Companion SHALL write Run_Record updates atomically within the Session_Directory so that a crash does not leave a partially written current record.

### Requirement 11: Screenshot evidence

**User Story:** As a tester, I want to paste or load a screenshot for the current marker or snapshot, so that visual evidence stays with the step it explains.

#### Acceptance Criteria

1. WHEN the Companion has keyboard focus, THE Companion SHALL accept an image pasted from the clipboard and an image selected through a user-invoked file picker.
2. THE Companion SHALL support at least PNG and JPEG files and Windows clipboard image data, and SHALL report an unsupported or unreadable image without creating an Evidence_Item.
3. BEFORE saving a screenshot, THE Companion SHALL require a Checklist_Step, an existing Marker or Probe_Snapshot Observation_Reference, and an optional caption, with the checklist's screenshot prompt shown to the user.
4. WHEN a screenshot is accepted, THE Companion SHALL copy it into a screenshot evidence location beneath the same Session_Directory using a collision-resistant name and SHALL record a session-relative reference in the Run_Record.
5. THE Companion SHALL leave the original file and clipboard source unchanged, SHALL record the available source filename and capture time as metadata, and SHALL NOT write metadata back to the original image.
6. THE Companion SHALL show a preview and the associated step, Marker or Probe_Snapshot, caption, save status, and relative evidence path for each saved screenshot.
7. IF a screenshot cannot be decoded, copied, or saved, THEN THE Companion SHALL show the failure, SHALL NOT add a successful screenshot reference to the Run_Record, and SHALL allow the user to retry or choose another source.
8. THE Companion SHALL retain a successfully saved screenshot when its Annotation is later corrected and SHALL represent the correction as a new association revision rather than deleting the image.
9. THE Companion SHALL NOT capture the screen, game window, or clipboard automatically and SHALL acquire clipboard content only after an explicit user paste action.

### Requirement 12: Cross_Check recording without automatic agreement

**User Story:** As a tester, I want guided prompts for comparing the game UI with the probe record, so that the RE notes receive both values and the discrepancy rather than an unsupported automatic match.

#### Acceptance Criteria

1. WHEN a Checklist_Step contains a Cross_Check prompt, THE Companion SHALL display the exact game UI location or value to observe, the relevant probe record or field to inspect, and the required Observation_Reference.
2. THE Companion SHALL store the game UI label, state, and value as user-entered data with the Checklist_Step and Observation_Reference.
3. WHERE a Session_Log contains a directly relevant probe value, THE Companion MAY display that value as a Session_Log observation with its Observation_Reference and layout-unverified state, but SHALL NOT copy it into the game UI value field.
4. THE Companion SHALL require the user to record the comparison outcome as match, mismatch, unresolved, or not-observed and SHALL allow a discrepancy note containing both values.
5. THE Companion SHALL NOT infer a UI value from probe memory, OCR, a screenshot, a previous step, or a previous session, and SHALL NOT automatically change the comparison outcome based on string or numeric equality.
6. IF the UI value and probe value differ, or the referenced observation is missing or layout-unverified, THEN THE Companion SHALL retain the discrepancy or gap in the Run_Record and SHALL NOT present the Cross_Check as Confirmed evidence.
7. THE Run_Record SHALL preserve the Cross_Check wording, UI value, probe value or reference, Observation_Reference, user-selected outcome, discrepancy note, and timestamp needed by the RE_Notes workflow.

### Requirement 13: Run_Record content and durability

**User Story:** As a reverse engineer, I want a self-describing run record tied to the exact session and checklist, so that I can cite evidence without reconstructing the tester's screen or notes.

#### Acceptance Criteria

1. THE Run_Record SHALL contain a schema version, run id, session id, Session_Directory-relative Session_Log path, checklist name and version, applicable Probe, Companion version, creation and update times, and Completion_Status.
2. THE Run_Record SHALL contain Session_Header and Session_Metadata evidence fields, including Game_Build, `nmspy` version, `pymhf` version, Build_Mismatch state, and Session_Integrity_State, without treating those values as UI Cross_Checks.
3. THE Run_Record SHALL contain every Checklist_Step's stable id, Completion_Status, notes, current Step_Field values, revision history, expected-versus-observed gaps, anomalies, Observation_References, Marker and Probe_Snapshot labels, screenshot references, and Cross_Check records.
4. THE Run_Record SHALL distinguish Session_Log-derived values, Session_Metadata-derived values, and user-entered values by provenance.
5. THE Run_Record SHALL store screenshot and Session_Log references relative to the Session_Directory when the files are inside it, so that the record remains usable after the repository is moved.
6. THE Companion SHALL preserve the original user-entered UI values and discrepancies even when a later Session_Log record supplies a different value.
7. THE Run_Record SHALL state that `probe-check` is separate and SHALL record only whether the user marked that check as not-run, passed, failed, or not-applicable, without generating a checker result.
8. THE Companion SHALL NOT create a Confirmed, Inferred, or Unknown Confidence_Tag, a Fact_Entry, or a claim of Probe_Output_Checker success on the user's behalf.
9. THE Run_Record SHALL remain readable as data after the Companion exits and SHALL NOT require the live Companion process to resolve its annotations or screenshot references.

### Requirement 14: Completion status and evidence gaps

**User Story:** As a tester, I want completion to reflect both my explicit review and any missing evidence, so that an incomplete session cannot look successful merely because I reached the last step.

#### Acceptance Criteria

1. THE Companion SHALL track evidence readiness separately from the user's Completion_Status for each Checklist_Step and for the complete run.
2. THE Companion SHALL calculate evidence readiness from declared required Markers, Probe_Snapshots, Step_Fields, screenshots, Cross_Checks, and unresolved anomalies, without deciding whether a UI value matches a probe value.
3. THE Companion SHALL require an explicit user action to mark a step complete and SHALL NOT infer completion from focus, navigation, elapsed time, or log activity.
4. IF required evidence is missing, THEN THE Companion SHALL identify each gap and SHALL require either completion of the evidence or an explicit complete-with-gaps reason before the run can finish.
5. THE final persistence sequence SHALL require the user to record the save, reload, dump, and compare outcomes in that order and SHALL preserve any deviation as an anomaly.
6. WHEN all required steps have a user-selected terminal status, THE Companion SHALL offer `completed` only when no unresolved required gap remains and otherwise SHALL offer `completed-with-gaps` with the gap summary.
7. IF a user edits a completed run, THEN THE Companion SHALL change its status to reopened or in-progress, retain the prior completion status in history, and require a new explicit completion action.
8. THE Companion SHALL include incomplete sessions, missing closing records, skipped hooks, layout-unverified records, marker/snapshot mismatches, and screenshot failures in the run's evidence-gap or anomaly summary when relevant.

### Requirement 15: Failure handling for incomplete and damaged inputs

**User Story:** As a tester, I want clear recovery behavior for broken or partial session data, so that the Companion does not hide errors or destroy what can still be reviewed.

#### Acceptance Criteria

1. IF Session_Metadata is absent, malformed, or has an unsupported schema, THEN THE Companion SHALL name the file and problem, disable new-run completion for that session, and preserve access to any independently readable Session_Log evidence.
2. IF the Session_Header is absent, malformed, or inconsistent with Session_Metadata, THEN THE Companion SHALL show the mismatch and SHALL NOT present the log as a verified session for Fact_Entry citation.
3. IF the Session_Log is malformed, truncated, out of order, or missing its closing record, THEN THE Companion SHALL preserve readable observations, mark the affected range or missing state, and keep the run eligible only for an explicit incomplete or completed-with-gaps outcome.
4. IF a Marker or Probe_Snapshot is missing, duplicated, ambiguous, or inconsistent with the checklist, THEN THE Companion SHALL retain the user's intended label and record an unresolved association or anomaly instead of silently choosing a record.
5. IF a screenshot save fails, THEN THE Companion SHALL leave the affected screenshot requirement unmet, preserve all previously saved evidence, and allow a later retry without duplicating successful copies.
6. IF a Checklist_Definition becomes unavailable after a run starts, THEN THE Companion SHALL stop new checklist progression, preserve the Run_Record and existing annotations, and allow review against the recorded checklist identity.
7. IF the Companion cannot write its own Run_Record, THEN THE Companion SHALL stop presenting new annotations as saved, show the output error, and leave Session_Metadata, Session_Log, and existing files unchanged.
8. THE Companion SHALL provide one consolidated anomaly summary that links each failure to the affected Checklist_Step and Observation_Reference when available.

### Requirement 16: Second-monitor usability and accessibility

**User Story:** As a tester using a second monitor, I want readable, keyboard-operable guidance that does not steal focus, so that I can alternate between the game and the Companion efficiently.

#### Acceptance Criteria

1. THE Companion SHALL expose every checklist, annotation, screenshot, navigation, and completion function through keyboard operation with a logical focus order and no keyboard trap.
2. THE Companion SHALL provide a persistent, clearly visible focus indicator and SHALL NOT remove focus outlines without an equivalent visible replacement.
3. THE Companion SHALL NOT communicate Completion_Status, Session_Integrity_State, required state, errors, or Cross_Check outcomes by color alone; each state SHALL have a text label or accessible symbol.
4. THE Companion SHALL use readable text, scalable controls, sufficient contrast, and resizable layouts that remain usable at Windows display scaling through 200 percent without clipping essential actions.
5. THE Companion SHALL support placement and resizing on a second monitor, SHALL preserve a usable window position across restart using only writes permitted by Requirement 1.6 when that monitor remains available, and SHALL recover to a visible display when no saved position is usable.
6. THE Companion SHALL NOT force itself to the foreground, register itself as an always-on-top game overlay, or change window focus when Session_Log records arrive.
7. WHILE the user reviews earlier log records or edits a field, THE Companion SHALL preserve the reading and editing position and SHALL provide a non-disruptive indication that newer observations are available.
8. THE Companion SHALL provide accessible names and instructions for App_Local_Hotkeys, screenshot previews, status indicators, validation errors, and Cross_Check controls.
9. THE Companion SHALL support keyboard review of screenshot captions and associations and SHALL NOT require image perception to understand the screenshot prompt or save status.
10. THE Companion SHALL make current-step text, next action, latest Marker, latest Probe_Snapshot, save status, and session integrity visible without requiring pointer hover.

### Requirement 17: Automated verification and fixture safety

**User Story:** As a developer, I want the Companion's parsing, safety, checklist, and recovery behavior tested without the real game or saves, so that regressions cannot weaken the manual evidence workflow.

#### Acceptance Criteria

1. THE automated tests SHALL use synthetic Session_Metadata, Session_Log, Checklist_Definition, screenshot, and Run_Record fixtures beneath temporary test directories and SHALL NOT require NMS, pyMHF, the Probe venv, or the real Probe output.
2. THE automated tests SHALL verify path confinement for absolute paths, parent-directory traversal, mismatched session ids, output-root escapes, and symbolic-link or reparse-point escapes available on the test platform.
3. THE automated tests SHALL verify that the game installation, saves, `%USERPROFILE%\NMS-Save-Backups`, and a metadata-supplied `backup_dir` are never write targets.
4. THE automated tests SHALL cover missing and malformed Session_Metadata, missing Session_Log, malformed and partial JSONL lines, invalid headers, out-of-order sequences, missing and present closing records, truncation, and append-after-tail behavior.
5. THE automated tests SHALL load all six delivered Checklist_Definitions, verify their required Probe coverage and referenced fields, and load a synthetic future-Probe definition without a Companion code change.
6. THE automated tests SHALL verify that app-local annotation actions require Companion focus, do not register a global hotkey in the testable platform abstraction, and never generate Marker or Probe_Snapshot records in the Session_Log.
7. THE automated tests SHALL verify clipboard and file screenshot success, unsupported images, destination failures, collision handling, session-relative references, and preservation of an original fixture file's content and timestamps.
8. THE automated tests SHALL verify that user UI values are never populated from probe memory, Cross_Check outcomes are never selected automatically, and revision history survives correction and restart.
9. THE automated tests SHALL verify Run_Record completeness, atomic recovery from an interrupted write, resume without duplicate Evidence_Items, checklist-version mismatch handling, and explicit completed versus completed-with-gaps outcomes.
10. THE automated accessibility checks SHALL cover keyboard reachability, accessible names, focus visibility, and non-color status; a manual second-monitor keyboard review SHALL supplement automated checks without launching NMS.
11. THE automated tests SHALL NOT read from or write to the real game installation, `%APPDATA%\HelloGames\NMS`, or `%USERPROFILE%\NMS-Save-Backups`, and SHALL inject output roots, clocks, file failures, and platform capabilities needed for deterministic verification.

## Design-Phase Questions

1. **GUI framework and packaging:** Which Windows desktop framework best fits a small local companion, accessible keyboard operation, clipboard images, per-user packaging, and the repository's existing tool inventory? Should it reuse Python, Rust, or another supported runtime?
2. **Checklist format and location:** Should Checklist_Definitions use TOML, JSON, YAML, or a constrained Markdown-derived format, and where should their authoritative source live? How should the six definitions stay synchronized with `docs/testing/probe-sessions.md` and `checklist-template.md` without making the Markdown hard to review?
3. **Run-record layout:** What exact filenames and schema should represent the current Run_Record, revision history, recovery copy, and screenshots beneath `probes/output/<session-id>/` while keeping the Session_Log untouched?
4. **Session discovery:** Should the Companion use an explicit directory picker, a session list, a Probe_Runner-printed launch command, or a combination? How should stale and incomplete sessions be labelled?
5. **Observation adapters:** Which generic record-selector expressions are sufficient for current and future Markers, F6/F7 snapshots, call sequences, and time windows without allowing checklist data to execute code?
6. **Checklist versioning:** When the Markdown procedure changes, what compatibility rule should determine whether an old Run_Record can resume, must remain read-only, or can be migrated with an audit entry?
7. **Launch integration:** Should the existing `probe-run` print an optional Companion launch command after the session stubs are created? The Companion itself remains unable to launch the game or pyMHF.
8. **Screenshot handling:** Which image formats, clipboard formats, size limits, filename conventions, and caption requirements best preserve evidence without altering originals or creating unbounded session output?
