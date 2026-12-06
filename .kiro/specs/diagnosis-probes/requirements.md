# Requirements Document

## Introduction

**diagnosis-probes** is the second ISS spec. It establishes the game-build-specific facts that the loader-and-skeleton, search-and-grid, and sort-and-organize specs need before they write any game-facing code. It follows ADR-0009: form hypotheses from the pinned reference sources, verify them on the installed game with static analysis and read-only probes, and record every result in the RE notes as Confirmed, Inferred, or Unknown with its Game_Build and source.

The spec builds the tooling for that work and then uses it:

- a catalog of the questions later specs need answered, and a linter that checks the RE notes against the conventions and the catalog;
- a read-only static signature scanner for the installed `NMS.exe`, including a check against the functions and code that NMS.rs hooks or patches;
- a Python probe library and probe runner for observe-only pyMHF probe sessions on a backed-up test save, plus a checker for the probe output;
- the diagnosis notes themselves, one file per topic, and a readiness summary for the later specs.

Nothing in this spec changes game state. Probes may read memory and install observe-only hooks; they never write game memory, change a function's arguments or return value, call a game function, or write to the game installation or the saves folder. ISS still installs no hook of its own and ships nothing to players.

### Scope Boundaries

**In scope:** the question catalog; RE notes convention extensions and the notes linter; the signature catalog, the NMS.rs ownership catalog, and the static signature scanner; the observe-only probe policy (a new decision record and steering updates); the probe library, probe runner, probe output checker, and their tests; the topic probes; diagnosis notes for inventory and storage layouts, containers in reach, item-taking paths, picker and scrolling behavior, item identity and display names, UI and per-frame entry points, and the loading relationship with NMS.rs; and the readiness summary.

**Out of scope:** any ISS hook, patch, or DLL loaded into the game; calling game functions from a probe; writing game memory; any item movement performed by ISS or a probe; changes to the game installation, NMS.rs installation, or saves; Ghidra projects or decompiled listings in Git; and any player-facing feature.

### Assumptions

These defaults let the work proceed. Each may be corrected during review.

1. **Installed build.** The doctor reports Game_Build `187408` (version resource) on 2026-12-06. The newest published `nmspy` is `187080.0`, so the probe environment currently has a Build_Mismatch. The pinned NMS.rs commit targets `187408`.
2. **Build mismatch handling.** Because no matching `nmspy` exists, `game-update-procedure.md` currently defers build-dependent probes. This spec replaces that blanket deferral with per-hook checks: a probe session under a Build_Mismatch needs an explicit opt-in, installs only hooks whose signatures resolve uniquely on the Installed_Binary, and cannot by itself promote a fact to Confirmed.
3. **Observe-only hooks.** The user chose to allow pyMHF hooks that only read and log. This needs a new decision record and changes to `probe-conventions.md`, which currently forbids probes from hooking game functions.
4. **NMS.rs absent during probe sessions.** The doctor reports NMS.rs as not installed. Probe sessions run only while no NMS.rs loader is present, so that two hooking frameworks never detour functions in the same process. NMS.rs ownership is established from its pinned source and by resolving its signatures statically on the Installed_Binary.
5. **Who runs the game.** A probe session launches No Man's Sky, so it is a User_Step. The agent prepares the session and analyzes its output, but never launches the game.
6. **Python tests.** Probe library tests use the Python standard library `unittest` module inside the probe virtual environment, so no new tool enters `tools/tools.toml`.
7. **File locations.** The question catalog is `docs/re-notes/diagnosis-questions.md`; machine-readable catalogs live in `docs/re-notes/data/`; the scanner report is written to the git-ignored `.iss/sigscan.json`; probe sessions write to `probes/output/<session-id>/`.

## Glossary

- **ISS**: Inventory Search and Sort, the No Man's Sky mod this project builds.
- **NMS**: No Man's Sky, Steam application 275850, with executable `Binaries\NMS.exe`.
- **NMS.rs**: the separately installed mod loader and mod pack that ISS requires, cloned read-only at the commit recorded in `reference/manifest.toml`.
- **NMS.py**: the Python modding library `nmspy`, whose version number names the Game_Build it targets.
- **pyMHF**: the Python hooking framework `pymhf` that `nmspy` depends on.
- **Kismet23_mods**: the reference project Kismet23/nms-inventar-mods, used only as a source of ideas and inferred facts.
- **Game_Build**: the Hello Games build number of the installed `NMS.exe`, as recorded by the Doctor in the Local_Config. It is never the Steam depot build id.
- **Installed_Binary**: the `Binaries\NMS.exe` file of the installed game, which this spec only reads.
- **Doctor**: the existing read-only environment check `iss-tools doctor` (`./dev doctor`).
- **Local_Config**: the git-ignored `.iss/local.toml` written by the Doctor.
- **Doctor_Report**: the git-ignored `.iss/doctor.json` written by the Doctor.
- **Build_Mismatch**: the state in which the installed `nmspy` version does not equal the Game_Build.
- **RE_Notes**: the Markdown files under `docs/re-notes/`.
- **RE_Conventions**: `docs/re-notes/conventions.md`, the format authority for RE_Notes.
- **Fact_Entry**: one fact recorded in RE_Notes in the RE_Conventions entry format.
- **Confidence_Tag**: the Tag field of a Fact_Entry: Confirmed, Inferred, or Unknown.
- **Diagnosis_Question**: one numbered question, with an identifier of the form `DQ-NN`, that a later spec needs answered.
- **Question_Catalog**: `docs/re-notes/diagnosis-questions.md`, the list of Diagnosis_Questions.
- **Notes_Linter**: the `iss-tools re-lint` command that validates RE_Notes and reports question coverage.
- **Signature_Catalog**: `docs/re-notes/data/signatures.toml`, the candidate game functions and data references with byte signatures and their sources.
- **Ownership_Catalog**: `docs/re-notes/data/nmsrs-ownership.toml`, the functions and code sites that NMS.rs hooks or patches at its pinned commit, with signatures and sources.
- **Signature_Scanner**: the `iss-tools sigscan` command that reads the Installed_Binary and resolves catalog signatures.
- **Scan_Report**: the git-ignored `.iss/sigscan.json` written by the Signature_Scanner.
- **NMS.rs_Owned_Range**: the byte range in the Installed_Binary that an Ownership_Catalog entry resolves to and that NMS.rs detours or patches.
- **Probe**: a pyMHF mod under `probes/` that observes one diagnosis topic.
- **Probe_Library**: the shared Python package under `probes/` that every Probe uses for output, hooks, and memory reads.
- **Observe_Only_Hook**: a pyMHF hook installed by a Probe that reads and logs, and leaves the function's arguments, return value, and memory unchanged.
- **Probe_Runner**: the `./dev probe-run` task that checks preconditions and starts a Probe_Session.
- **Probe_Session**: one run of NMS with selected Probes loaded, started by the user.
- **Session_Log**: the JSON Lines file a Probe_Session writes under `probes/output/<session-id>/`.
- **Probe_Output_Checker**: the `iss-tools probe-check` command that validates a Session_Log.
- **Probe_Test_Suite**: the `unittest` tests for the Probe_Library, run by `./dev test-probes`.
- **Test_Save**: the dedicated, backed-up save slot defined in `docs/testing/test-save.md`.
- **Save_Backup_Script**: the existing `./dev backup-saves` task.
- **Readiness_Summary**: `docs/re-notes/diagnosis-summary.md`, the per-spec status of the Diagnosis_Questions.
- **Observe_Only_ADR**: the new decision record under `docs/design/` that allows Observe_Only_Hooks in Probes.
- **User_Step**: an action only the user performs, printed as a `USER STEP:` line.
- **Agent**: the Kiro agent working in this repository.
- **Dev_Tasks**: the `./dev <task>` entry points dispatched by `tools/dev.ps1`, such as `check`, `ci`, and `test-probes`.

## Requirements

### Requirement 1: Diagnosis question catalog

**User Story:** As the author of a later spec, I want the facts I depend on listed as numbered questions, so that I can see which are answered and how reliably before I write game-facing code.

#### Acceptance Criteria

1. THE Question_Catalog SHALL list each Diagnosis_Question with a unique identifier of the form `DQ-NN`, a topic, the question text, the later specs that depend on it, and the minimum Confidence_Tag each dependent spec needs.
2. THE Question_Catalog SHALL contain Diagnosis_Questions covering inventory and storage layouts, containers in reach, item-taking paths, picker and scrolling behavior, item identity and display names, UI and per-frame entry points, the loading relationship with NMS.rs, and NMS.rs hook and patch ownership.
3. THE Question_Catalog SHALL include, for each Unknown entry in `docs/re-notes/inferred-baseline.md` that names a gap, a Diagnosis_Question that tracks that gap.
4. THE Question_Catalog SHALL state the resolution method planned for each Diagnosis_Question: reference source, static scan, static analysis with Ghidra, dynamic analysis with x64dbg, or Probe_Session.

### Requirement 2: RE notes convention extensions

**User Story:** As a reverse engineer, I want each fact linked to the question it answers and to the method that produced it, so that coverage and trust can be checked mechanically.

#### Acceptance Criteria

1. THE RE_Conventions SHALL define a `Question` field that lists the Diagnosis_Question identifiers a Fact_Entry answers.
2. THE RE_Conventions SHALL define a `Method` field whose value is one of `reference`, `static-scan`, `ghidra`, `x64dbg`, or `probe`.
3. THE RE_Conventions SHALL require that a Fact_Entry with Method `probe` names the Session_Log path, Game_Build, and `nmspy` version of the Probe_Session that produced it.
4. THE RE_Conventions SHALL state that the citation rule of criterion 3 applies only to a Fact_Entry whose declared Method field is `probe`.
5. THE RE_Conventions SHALL define a `Cross_Check` field that records a comparison of a Fact_Entry's value with a value shown in the game's own UI on the Test_Save.
6. THE RE_Conventions SHALL state that a Fact_Entry whose only evidence comes from a Probe_Session with a Build_Mismatch is tagged Inferred unless its Evidence includes a check that does not depend on the `nmspy` layouts, such as a Signature_Scanner result or a value shown in the game's own UI.
7. THE RE_Conventions SHALL keep the existing required fields, Confidence_Tag definitions, history rules, and commit restrictions.
8. WHEN the RE_Conventions gain the new fields, THE existing Fact_Entries in `docs/re-notes/inferred-baseline.md` SHALL remain valid without the new fields.

### Requirement 3: RE notes linter

**User Story:** As a developer, I want the RE notes checked automatically, so that incomplete or mis-tagged facts are caught before they are committed.

#### Acceptance Criteria

1. WHEN the Notes_Linter runs, THE Notes_Linter SHALL parse every Fact_Entry in RE_Notes except `conventions.md`, `diagnosis-questions.md`, and `diagnosis-summary.md`.
2. IF a Fact_Entry lacks a Tag, Game_Build, Source, or Date field, THEN THE Notes_Linter SHALL report an error that names the file, the entry title, and the missing field.
3. IF a Fact_Entry has a Tag other than Confirmed, Inferred, or Unknown, THEN THE Notes_Linter SHALL report an error that names the file, the entry title, and the invalid value.
4. IF a Fact_Entry has a Date that is not a valid `YYYY-MM-DD` calendar date, THEN THE Notes_Linter SHALL report an error that names the file and the entry title.
5. IF a Fact_Entry has a Game_Build that is neither a decimal build number nor `Unknown`, THEN THE Notes_Linter SHALL report an error that names the file and the entry title.
6. IF a Fact_Entry tagged Confirmed lacks reproduction steps in its Evidence field, THEN THE Notes_Linter SHALL report an error that names the file and the entry title.
7. IF a Fact_Entry tagged Unknown has a Value other than `Unknown` or lacks a Notes field, THEN THE Notes_Linter SHALL report an error that names the file and the entry title.
8. IF a Fact_Entry has a History section with no line, THEN THE Notes_Linter SHALL report an error that names the file and the entry title.
9. IF a Fact_Entry names a Diagnosis_Question identifier that is not in the Question_Catalog, THEN THE Notes_Linter SHALL report an error that names the file, the entry title, and the identifier.
10. IF a Fact_Entry with Method `probe` lacks the Session_Log path, Game_Build, or `nmspy` version, THEN THE Notes_Linter SHALL report an error that names the file and the entry title.
11. IF a Fact_Entry tagged Confirmed answers a Diagnosis_Question whose Question_Catalog topic is inventory and storage layouts and lacks a Cross_Check field, THEN THE Notes_Linter SHALL report an error that names the file and the entry title and states that the entry must be tagged Inferred until the cross-check is added.
12. WHILE the Local_Config records a Game_Build, THE Notes_Linter SHALL report a warning for each Fact_Entry tagged Confirmed whose Game_Build differs from the recorded Game_Build.
13. WHEN the Notes_Linter is run with `--coverage`, THE Notes_Linter SHALL print, for each Diagnosis_Question, the strongest Confidence_Tag among the Fact_Entries for the current Game_Build that answer it, or `Unanswered` when none answers it.
14. WHEN the Notes_Linter finds at least one error, THE Notes_Linter SHALL exit with a non-zero status.
15. WHEN the Notes_Linter finds no error, THE Notes_Linter SHALL exit with status 0, including when it reports warnings.
16. THE `./dev check` task SHALL run the Notes_Linter after the existing checks and SHALL stop at the first failure.

### Requirement 4: Signature and ownership catalogs

**User Story:** As a reverse engineer, I want candidate functions and NMS.rs-owned code recorded in machine-readable catalogs, so that both can be resolved on the installed build and compared.

#### Acceptance Criteria

1. THE Signature_Catalog SHALL record, for each entry, a unique identifier, a function or data name, a byte signature in hexadecimal with `?` or `??` wildcards, an optional resolution rule (direct match, RIP-relative call, or RIP-relative data reference with its operand offset), the Diagnosis_Question identifiers it serves, the source path and pinned commit, the Game_Build the source targets, and a date.
2. THE Ownership_Catalog SHALL record, for each NMS.rs hook or patch at the pinned commit, the NMS.rs feature that owns it, the hook or patch name, the kind (`hook` or `patch`), the byte signature and resolution rule from NMS.rs, the number of bytes NMS.rs detours or patches, the source path, and the pinned commit.
3. THE Ownership_Catalog SHALL include every `SigUse::Hook` entry and every `CodePatch` entry declared in the NMS.rs signature tables at the pinned commit.
4. WHERE an NMS.rs runtime patch site cannot be expressed as a signature from the NMS.rs source, THE Ownership_Catalog SHALL record the site with kind `patch`, an empty signature, and a note naming the source file that applies it.
5. THE Signature_Catalog and the Ownership_Catalog SHALL contain only byte signatures, offsets, and names, and SHALL NOT contain game binary excerpts longer than a signature.

### Requirement 5: Static signature scanner

**User Story:** As a reverse engineer, I want to resolve catalog signatures on the installed `NMS.exe` without running the game, so that I know which candidates exist on this build and whether they collide with NMS.rs.

#### Acceptance Criteria

1. THE Signature_Scanner SHALL open the Installed_Binary for reading only and SHALL NOT write to the game installation or the saves folder.
2. THE Signature_Scanner SHALL locate the Installed_Binary from the Local_Config, or from a path given with `--exe`.
3. WHEN the Signature_Scanner resolves a signature, THE Signature_Scanner SHALL search the executable sections of the Installed_Binary and SHALL report the number of matches.
4. WHEN a signature matches exactly once, THE Signature_Scanner SHALL report the match as `unique` with its relative virtual address and, where a resolution rule applies, the resolved target address.
5. IF a signature matches more than once, THEN THE Signature_Scanner SHALL report it as `ambiguous` with the match count and SHALL NOT report a resolved address for it.
6. IF a signature does not match, THEN THE Signature_Scanner SHALL report it as `missing`.
7. IF a resolution rule points outside the Installed_Binary's mapped image, THEN THE Signature_Scanner SHALL report the entry as `invalid-target`.
8. WHEN the byte range that a uniquely resolved Signature_Catalog entry would detour intersects an NMS.rs_Owned_Range, THE Signature_Scanner SHALL report an `nmsrs-overlap` finding that names both entries.
9. WHEN a Signature_Catalog entry names the same game function as an Ownership_Catalog entry, THE Signature_Scanner SHALL report an `nmsrs-overlap` finding that names both entries, whether or not either signature resolves.
10. IF an Ownership_Catalog entry has an empty signature, THEN THE Signature_Scanner SHALL report the entry as `unresolved-site` and SHALL state in the Scan_Report that the overlap check does not cover that site.
11. THE Signature_Scanner SHALL write the Scan_Report with the Game_Build, the SHA-256 of the Installed_Binary, the scan time, and the result of every catalog entry.
12. IF the Installed_Binary is absent or is not a valid 64-bit PE file, THEN THE Signature_Scanner SHALL exit with a non-zero status and a message naming the path.
13. IF a catalog entry has an invalid signature pattern, THEN THE Signature_Scanner SHALL report an error that names the catalog file and entry identifier and SHALL exit with a non-zero status.
14. THE Signature_Scanner SHALL exit with status 0 when the scan completes, including when entries are `ambiguous`, `missing`, `invalid-target`, `unresolved-site`, or overlapping.

### Requirement 6: Observe-only probe policy

**User Story:** As the project owner, I want the rules that allow observe-only hooks written down, so that probes can watch the game without changing it.

#### Acceptance Criteria

1. THE Observe_Only_ADR SHALL allow Probes to install Observe_Only_Hooks and SHALL forbid Probes from writing game memory, changing a hooked function's arguments or return value, calling game functions, and writing to the game installation or the saves folder.
2. THE Observe_Only_ADR SHALL record that the decision supersedes the hook prohibition in `probe-conventions.md` only for Observe_Only_Hooks.
3. THE Observe_Only_ADR SHALL list the hooks that `nmspy` installs itself in every Probe_Session, state what each one does, and state that Probes register no chat commands or other callbacks that let those hooks change game behavior.
4. THE Observe_Only_ADR SHALL state that a Probe may observe a function that NMS.rs hooks or patches only because the Probe_Runner guarantees that NMS.rs is not loaded during a Probe_Session, and that this exception does not extend to ISS hooks.
5. THE `probe-conventions.md` steering document SHALL state the observe-only rules and SHALL reference the Observe_Only_ADR.
6. THE `game-update-procedure.md` steering document SHALL describe the per-hook Build_Mismatch checks of Requirements 8 and 10 in place of the blanket deferral of build-dependent probes.
7. THE `testing.md` steering document SHALL describe the Probe_Test_Suite and the `./dev test-probes` task.
8. THE `tech.md` steering document SHALL list the `probe-run`, `test-probes`, `sigscan`, and `re-lint` tasks in its command table.

### Requirement 7: Probe library output and session records

**User Story:** As a reverse engineer, I want every probe session to produce one self-describing log in the probe output folder, so that a fact can name exactly where its evidence came from.

#### Acceptance Criteria

1. WHEN a Probe_Session starts, THE Probe_Library SHALL create a new directory `probes/output/<session-id>/` whose name contains the UTC start time and does not reuse an existing directory.
2. THE Probe_Library SHALL write the Session_Log as JSON Lines whose first record is a session header with the schema version, session identifier, Game_Build, `nmspy` version, `pymhf` version, Build_Mismatch flag, loaded Probe names, and start time.
3. THE Probe_Library SHALL write each observation as one JSON record with a monotonic sequence number, a timestamp, the Probe name, a record kind, and a data object.
4. IF a Probe requests an output path that resolves outside `probes/output/<session-id>/`, THEN THE Probe_Library SHALL refuse the write and SHALL record an error in the Session_Log.
5. WHEN a Probe_Session ends normally, THE Probe_Library SHALL write a closing record with the end time and the count of observation records.
6. THE Probe_Library SHALL flush the Session_Log after each record so that a crash leaves every earlier record readable.

### Requirement 8: Observe-only hooks and failure containment

**User Story:** As a player of the test save, I want probe hooks that cannot change or crash the game, so that observing it does not alter what is observed.

#### Acceptance Criteria

1. THE Probe_Library SHALL provide the only hook wrapper that Probes use, and that wrapper SHALL call the original function with the original arguments and SHALL return the original return value.
2. IF a Probe's hook body raises an exception, THEN THE Probe_Library SHALL catch the exception, SHALL record it in the Session_Log, and SHALL disable that hook body for the rest of the Probe_Session while the original function continues to run.
3. THE Probe_Library SHALL install each Observe_Only_Hook at most once per Probe_Session.
4. WHILE a hook body has recorded more than a configured number of records per second, THE Probe_Library SHALL drop further records from that hook for the current second and SHALL record the number dropped.
5. THE Probe_Library SHALL install an Observe_Only_Hook only for a function whose Signature_Catalog entry the Signature_Scanner reported as `unique` for the current Game_Build and whose catalog signature equals the signature `nmspy` uses for that function.
6. IF a Probe requests a hook that fails the check in criterion 5, THEN THE Probe_Library SHALL skip that hook and SHALL record the skipped hook and the reason in the Session_Log.
7. WHEN a Probe installs an Observe_Only_Hook on a function that has an `nmsrs-overlap` finding, THE Probe_Library SHALL record the overlap in the Session_Log.
8. THE Probe_Library SHALL NOT expose an operation that writes game memory or calls a game function.

### Requirement 9: Safe memory reads

**User Story:** As a reverse engineer, I want memory reads that fail safely, so that a wrong pointer or a stale layout produces a logged anomaly instead of a crash.

#### Acceptance Criteria

1. THE Probe_Library SHALL check that an address range is committed and readable before reading it.
2. IF an address range is not readable, THEN THE Probe_Library SHALL return a read failure to the Probe and SHALL NOT dereference the range.
3. WHEN a Probe reads a vector or array header, THE Probe_Library SHALL reject a length that is negative or larger than a caller-supplied bound and SHALL report the rejection as an anomaly.
4. WHEN a Probe records a structure read through an `nmspy` layout during a Build_Mismatch, THE Probe_Library SHALL mark the record as layout-unverified.

### Requirement 10: Probe runner

**User Story:** As the user, I want one command that checks every precondition before I start a probe session, so that a session never runs against an unprotected save or an unsafe setup.

#### Acceptance Criteria

1. WHEN the Probe_Runner starts, THE Probe_Runner SHALL run the Doctor and SHALL read the Game_Build from the Local_Config.
2. IF the Game_Build is `Unknown`, THEN THE Probe_Runner SHALL exit with a non-zero status without starting a Probe_Session.
3. IF the Doctor_Report shows an NMS.rs loader, an ASI loader, or a `winhttp.dll` conflict, THEN THE Probe_Runner SHALL exit with a non-zero status naming the detected file without starting a Probe_Session.
4. IF the Doctor_Report shows a Build_Mismatch and the user did not pass `-AllowBuildMismatch`, THEN THE Probe_Runner SHALL exit with a non-zero status that names the Game_Build and the installed `nmspy` version without starting a Probe_Session.
5. WHEN the preconditions in criteria 2 to 4 pass, THE Probe_Runner SHALL run the Signature_Scanner and SHALL pass the Scan_Report to the Probe_Library for the hook checks of Requirement 8.
6. IF an `NMS.exe` process is running, THEN THE Probe_Runner SHALL exit with a non-zero status without starting a Probe_Session.
7. IF the Scan_Report shows a hook that `nmspy` installs itself as `ambiguous`, `missing`, or `invalid-target`, THEN THE Probe_Runner SHALL exit with a non-zero status naming that hook without starting a Probe_Session.
8. IF a named Probe does not exist under `probes/`, THEN THE Probe_Runner SHALL exit with a non-zero status naming the Probe without starting a Probe_Session.
9. WHEN the preconditions in criteria 2 to 8 pass, THE Probe_Runner SHALL run the Save_Backup_Script and SHALL continue only when the Save_Backup_Script exits with status 0.
10. THE Probe_Runner SHALL load only the Probes the user names on its command line.
11. WHEN all preconditions pass, THE Probe_Runner SHALL print the backup directory, the session directory, the Test_Save marker reminder, and the Build_Mismatch state before starting the game through pyMHF.
12. WHERE `-DryRun` is given, THE Probe_Runner SHALL run every precondition check except the Save_Backup_Script, SHALL print the plan, and SHALL NOT start the game.
13. THE Probe_Runner SHALL print its non-dry-run invocation as a User_Step for the user to run.
14. THE Agent SHALL NOT run the Probe_Runner without `-DryRun`.

### Requirement 11: Probe output checker

**User Story:** As a reverse engineer, I want session logs validated before I cite them, so that a truncated or malformed log is not used as evidence.

#### Acceptance Criteria

1. WHEN the Probe_Output_Checker reads a Session_Log, THE Probe_Output_Checker SHALL validate that the first record is a session header with every field required by Requirement 7.2.
2. IF a Session_Log record is not valid JSON or lacks a required field, THEN THE Probe_Output_Checker SHALL report an error naming the line number.
3. IF the sequence numbers in a Session_Log are not strictly increasing, THEN THE Probe_Output_Checker SHALL report an error naming the first out-of-order line.
4. IF a Session_Log has no closing record, THEN THE Probe_Output_Checker SHALL report the log as truncated and SHALL report the last valid sequence number.
5. THE Probe_Output_Checker SHALL print a summary with the record counts by Probe and kind, the counts of errors, anomalies, layout-unverified records, skipped hooks, and dropped records.
6. WHEN the Probe_Output_Checker finds at least one error, THE Probe_Output_Checker SHALL exit with a non-zero status.

### Requirement 12: Inventory and storage layout diagnosis

**User Story:** As the author of search-and-grid and sort-and-organize, I want the inventory structures confirmed on the installed build, so that reading items, slots, stacks, and capacity is correct.

#### Acceptance Criteria

1. THE RE_Notes SHALL record Fact_Entries for the Game_Build `187408` location and stride of the `cGcPlayerState` inventory arrays listed in `inferred-baseline.md`.
2. THE RE_Notes SHALL record Fact_Entries for the Game_Build `187408` layouts of `cGcInventoryStore`, `cGcInventoryElement`, `cGcInventoryIndex`, and the valid-slot bit array.
3. THE RE_Notes SHALL record which `mInventories` indices hold the exosuit, exosuit technology, exosuit cargo, multi-tool, freighter, and storage-container inventories on Game_Build `187408`.
4. THE RE_Notes SHALL record how the maximum stack amount of an inventory element is determined, including the role of the stack-size group of the inventory.
5. THE RE_Notes SHALL record how a slot is identified as valid, invalid, or special, and how the game represents an empty slot.
6. THE RE_Notes SHALL record a signal by which a Probe can tell that the player state is loaded and consistent, as opposed to a loading screen or save transition.
7. WHEN a layout Fact_Entry is tagged Confirmed, THE Fact_Entry SHALL include a Cross_Check field that compares its value with a value shown in the game's own inventory UI on the Test_Save.
8. IF a layout Fact_Entry has no Cross_Check field, THEN THE Fact_Entry SHALL be tagged Inferred or Unknown.

### Requirement 13: Containers-in-reach diagnosis

**User Story:** As the author of search-and-grid, I want the game's own definition of a reachable container recorded, so that ISS offers actions only for containers the player could open normally (ADR-0005).

#### Acceptance Criteria

1. THE RE_Notes SHALL record the game function or data that produces the list of containers the game itself treats as accessible from the player's current location on Game_Build `187408`.
2. THE RE_Notes SHALL record how that list changes when the player moves into and out of a base's area, boards and leaves a freighter, and enters and leaves a ship, as observed by a Probe_Session on the Test_Save.
3. THE RE_Notes SHALL record whether a loaded storage-container inventory that the game does not list as accessible can be distinguished from a listed one.
4. IF the observations do not establish the numeric range, the line-of-sight test, or the area rule of the reach list, THEN THE RE_Notes SHALL record a separate Unknown Fact_Entry, naming what was tried, for each of those aspects that is not established, including when another aspect is established.
5. THE RE_Notes SHALL record on which thread the reach list is produced and how often it changes during normal play.

### Requirement 14: Item-taking path diagnosis

**User Story:** As the author of search-and-grid, I want the game's native take and transfer path recorded, so that the take-only grid (ADR-0004) can later use a path the game itself uses.

#### Acceptance Criteria

1. THE RE_Notes SHALL record the sequence of game functions the game calls when the player moves an item from a storage container into the exosuit inventory through the game's own UI, as observed by a Probe_Session on the Test_Save.
2. THE RE_Notes SHALL record the before and after amounts in the source and destination inventories for each observed take, including a take that fills the destination stack and a take into a full inventory.
3. THE RE_Notes SHALL record, for each function in the observed sequence, whether it lies inside an NMS.rs_Owned_Range.
4. THE RE_Notes SHALL record the observed behavior of the candidate add and remove functions named in `inferred-baseline.md` when the game itself calls them.
5. THE RE_Notes SHALL keep the suitability of calling any take or transfer function directly from ISS as an Unknown Fact_Entry that names the in-game verification the search-and-grid spec must perform.
6. THE in-game verification named in criterion 5 SHALL be limited to a direct ISS call of the take or transfer function and SHALL check that the source and destination stack amounts are correct after the call.

### Requirement 15: Picker and scrolling diagnosis

**User Story:** As the author of search-and-grid, I want the picker and inventory-page scrolling behavior recorded, so that a results grid can scroll and select without fighting the game's UI.

#### Acceptance Criteria

1. THE RE_Notes SHALL record the Game_Build `187408` location and type of the picker popup's scroll offset named in `inferred-baseline.md`.
2. THE RE_Notes SHALL record how the inventory page's scroll offset is passed to and kept by the slot-drawing function, kept separate from the picker popup's scroll offset.
3. THE RE_Notes SHALL record how scroll input from the mouse wheel and from controller input reaches the scroll offset, as observed by a Probe_Session.
4. THE RE_Notes SHALL record which picker and scrolling functions lie inside an NMS.rs_Owned_Range.

### Requirement 16: Item identity and display names

**User Story:** As the author of search-and-grid, I want to know how an item ID maps to the name and category the player sees, so that search matches what the player reads on screen.

#### Acceptance Criteria

1. THE RE_Notes SHALL record how an inventory element's item ID and type identify its product, substance, or technology definition on Game_Build `187408`.
2. THE RE_Notes SHALL record where the localized display name of an item is obtained and whether the lookup needs a game function call or only memory reads.
3. THE RE_Notes SHALL record which item category fields the game shows in its inventory UI and where they are read from.
4. THE RE_Notes SHALL record how a custom name given to a storage container is stored and how the game falls back when no custom name is set.

### Requirement 17: UI and per-frame entry points

**User Story:** As the author of loader-and-skeleton, I want candidate entry points that NMS.rs does not own, so that ISS can run each frame and draw its UI without sharing an NMS.rs hook (ADR-0003).

#### Acceptance Criteria

1. THE RE_Notes SHALL record at least one candidate per-frame entry point on the game thread that has a unique signature on Game_Build `187408` and no `nmsrs-overlap` finding, or an Unknown Fact_Entry that names every candidate rejected and why.
2. THE RE_Notes SHALL record at least one candidate inventory-page UI entry point that has a unique signature on Game_Build `187408` and no `nmsrs-overlap` finding, or an Unknown Fact_Entry that names every candidate rejected and why.
3. THE RE_Notes SHALL record, for each candidate entry point, when the game calls it, on which thread, and how often, as observed by a Probe_Session.
4. THE RE_Notes SHALL record that `cGcApplication::Update`, `cGcFrontendPageFunctions::DoInventorySlots`, and `cGcInventoryStore::Sort` are NMS.rs-owned and are not ISS candidates while NMS.rs owns them.

### Requirement 18: Loading relationship with NMS.rs

**User Story:** As the author of loader-and-skeleton, I want to know how a separate ISS artifact can be loaded alongside NMS.rs, so that ISS never replaces or modifies NMS.rs (ADR-0002, ADR-0003).

#### Acceptance Criteria

1. THE RE_Notes SHALL record, from the NMS.rs source at its pinned commit, whether NMS.rs provides a mechanism to load a separate mod DLL, and the mechanism's file locations and load order if it does.
2. THE RE_Notes SHALL record whether an ASI loader running alongside NMS.rs is a supported way to load a separate DLL, with the source for that support.
3. THE RE_Notes SHALL record which loading routes keep the ISS artifact name `iss_dll.dll` or use a name other than `winhttp.dll`.
4. IF the NMS.rs source does not establish a supported loading route for a separate DLL, THEN THE RE_Notes SHALL record an Unknown Fact_Entry for the loading route.
5. IF the NMS.rs source does not establish a supported loading route for a separate DLL, THEN THE Readiness_Summary SHALL list the loading route as a blocker for loader-and-skeleton that remains until a different loading mechanism is independently verified.
6. IF the NMS.rs source does not establish a supported loading route for a separate DLL, THEN THE Readiness_Summary SHALL state that loader-and-skeleton SHALL NOT use an ASI-loader route while the blocker remains.

### Requirement 19: NMS.rs ownership on the installed build

**User Story:** As a developer, I want NMS.rs's hooks and patches resolved on the installed `NMS.exe`, so that the no-overlap rule is checked against real addresses, not only names.

#### Acceptance Criteria

1. THE RE_Notes SHALL record the Signature_Scanner result for every Ownership_Catalog entry on Game_Build `187408`.
2. THE RE_Notes SHALL record, for the PulseTweaks entries declared without a runtime module, whether the NMS.rs release artifact for the pinned version installs them, or keep that question Unknown.
3. WHEN an Ownership_Catalog entry is `ambiguous` or `missing` on Game_Build `187408`, THE RE_Notes SHALL record the entry as Unknown for that build and SHALL name the effect on the overlap check.

### Requirement 20: Readiness summary and roadmap

**User Story:** As the project owner, I want one page that says what each later spec can rely on, so that I can decide when to start loader-and-skeleton.

#### Acceptance Criteria

1. THE Readiness_Summary SHALL list, for each later spec, every Diagnosis_Question it depends on with the strongest Confidence_Tag reported by the Notes_Linter coverage output and the minimum Confidence_Tag that spec needs.
2. THE Readiness_Summary SHALL list as a blocker every Diagnosis_Question whose strongest Confidence_Tag is below the minimum a dependent spec needs.
3. THE Readiness_Summary SHALL state the Game_Build, the `nmspy` version, the Build_Mismatch state, and the date of the Probe_Sessions it relies on.
4. WHEN this spec completes, THE `docs/roadmap.md` document SHALL mark diagnosis-probes as complete and loader-and-skeleton as the current spec.

### Requirement 21: Automated tests and safety for the tooling

**User Story:** As a developer, I want the new tools tested without the real game or saves, so that the tooling is trustworthy and cannot touch protected files.

#### Acceptance Criteria

1. THE iss-logic crate SHALL contain the parsing and classification logic of the Notes_Linter, the signature pattern parser and matcher, the overlap check, and the Session_Log parser, free of Windows and game dependencies.
2. THE Probe_Test_Suite SHALL test the Probe_Library output path restriction, session header, hook wrapper pass-through, exception containment, rate limiting, hook eligibility check, and length bounds without launching the game.
3. WHEN `./dev test-probes` runs, THE task SHALL run the Probe_Test_Suite in the probe virtual environment and SHALL exit with a non-zero status when any test fails.
4. THE `./dev ci` task SHALL create the probe virtual environment through `./dev probe-env` when it is absent and SHALL run the Probe_Test_Suite.
5. THE Pester tests for the Probe_Runner SHALL use injected Doctor, Signature_Scanner, Save_Backup_Script, and process results and SHALL use `TestDrive:` for every filesystem fixture.
6. THE Signature_Scanner tests SHALL use small generated PE fixtures and SHALL NOT read the Installed_Binary.
7. THE automated tests SHALL NOT read from or write to the game installation, `%APPDATA%\HelloGames\NMS`, or `%USERPROFILE%\NMS-Save-Backups`.
