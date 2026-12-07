# Design Document: probe-session-companion

## Overview

probe-session-companion adds a local, external second-monitor Companion for the existing manual Probe_Sessions. It attaches read-only to a Session_Directory created by the Probe_Runner, shows data-driven checklists, tails the Session_Log, and writes only its own Run_Record and screenshot evidence beneath that Session_Directory. It never loads into NMS or pyMHF, reads game memory, installs hooks, registers global hotkeys, captures the screen, or writes to the game, saves, or backup folders.

The design keeps every decision that can be tested without a GUI in `iss-logic`: path confinement, checklist parsing and validation, record selectors, incremental log tailing, observation references, run-record state and revisions, evidence readiness, field validation, and completion rules. A new `iss-companion` crate owns the egui interface, read-only file access, screenshot import, and the small amount of Windows platform code. The existing `session_log` record model and `path_guard` classifier are reused rather than reimplemented.

### Key decisions

| Decision | Choice | Reason |
|----------|--------|--------|
| Implementation language | Rust, edition 2024, in the existing MSVC workspace | Reuses the repository's language, `./dev test`, `./dev check`, `proptest`, and pure-logic placement. It needs neither the Probe venv nor Python, satisfying Requirement 17.1. |
| Crate layout | New `crates/iss-companion` binary plus library; pure modules in `iss-logic` | Keeps GUI/I/O out of `iss-logic`; the binary is a developer tool, not a player-facing artifact. |
| GUI framework | `eframe`/`egui`, pinned `=0.38.0`, features `accesskit`, `clipboard`, `default_fonts`, `glow`; no `persistence` feature | No GUI exists in the repository. eframe is maintained, MIT/Apache-licensed, runs on Windows, and exposes AccessKit for UI Automation. Disabling `persistence` prevents framework writes outside the Session_Directory. |
| Supporting crates | `image =0.25.10` (PNG/JPEG only), `arboard =3.7.0` (`image-data`), `rfd =0.18.0`, `time =0.3.55`, `sha2 =0.11.3`, `windows-sys =0.61.2` | Image decoding/encoding and Windows clipboard image data, a user-invoked native file picker, RFC 3339 timestamps, checklist fingerprints, and monitor work-area checks. All are pinned and must pass `./dev deny`. |
| Checklist format and location | Versioned TOML in `docs/testing/checklists/`, one self-contained file per Probe | TOML matches `tools/tools.toml` and the catalogs. Keeping definitions beside the procedure makes review possible; runtime directory loading lets a new valid file appear without a code change. |
| Observation adapters | Constrained JSON Pointer selectors with equality/existence matches and named grouping modes | Covers markers, F6/F7 snapshots, reach samples, take-trace calls and sequences, picker offsets, and entry-point windows without an expression language or Probe-specific code. |
| Log tailing | Read-only polling every 250 ms, sharing read/write/delete, with a pure incremental line parser | A probe writer can keep appending. Polling avoids a platform watcher dependency and is deterministic under an injected clock. |
| Run record | JSON at `probes/output/<session-id>/companion/<run-id>/run-record.json`; screenshots under the sibling `screenshots/` directory | Multiple checklist runs can coexist without touching `session.jsonl`; every path is relative to the Session_Directory. |
| Hotkeys | egui key events handled only while the Companion window has focus; F8 marker, F6 primary Probe_Snapshot, F7 where declared | Equivalent to Alt+Tab annotation buttons. There is no `RegisterHotKey`, low-level hook, `SendInput`, or global-hotkey crate to intercept game keys. |
| Window placement | Saved as part of the Run_Record, restored only after validating the monitor work area through Win32 | Keeps Requirement 16.5 within the write boundary of Requirement 1.6. With no Run_Record there is no placement write. |
| `probe-check` | Show and copy the exact command; the user runs it and marks not-run/passed/failed/not-applicable | The Companion never claims a checker result or a Confidence_Tag. |
| Runner integration | `probe-run.ps1` prints an optional `./dev companion -Session <id>` line after creating the stubs; it does not launch the Companion | The Companion attaches to an existing session and never controls the runner, game, or pyMHF. |
| Distribution | Developer-only workspace binary launched by `./dev companion`; no installer or player package | The spec is evidence tooling, not a player-facing feature. |

### Design-phase answers

1. **GUI and packaging:** Rust with eframe, launched from the repository. No player packaging or Python runtime is added.
2. **Checklist format:** self-contained TOML under `docs/testing/checklists/` with schema `1`, definition `version`, source anchors, and a content hash. A compatibility check uses name, version, schema, and hash.
3. **Run record:** one directory per run under the Session_Directory, holding the atomic JSON record and screenshot files. Recovery preserves damaged files and asks before writing a recovery record.
4. **Session discovery:** a session list beneath the configured output root plus a user-invoked directory picker. Invalid, mismatched, incomplete, and stale sessions are labelled; the output root is never created.
5. **Observation adapters:** selectors only read JSON Pointer values and compare them with literal scalars or existence. They cannot execute code. Grouping modes are `none`, `marker-interval`, and `field` (for example a window number).
6. **Checklist versioning:** an exact name/version/schema/hash match resumes. Any mismatch opens the old record read-only; schema 1 has no automatic migration. A new run may start against the new definition and record the superseded run id.
7. **Launch integration:** the runner prints the Companion command but does not execute it.
8. **Screenshots:** PNG and JPEG files up to 25 MiB and 8192×8192, or an explicit clipboard image paste encoded as PNG. Names combine UTC, run id, a monotonic counter, and a sanitized source stem. Originals are never modified.

## Architecture

```mermaid
flowchart LR
    subgraph Repo["Repository (committed)"]
        DOCS["docs/testing/probe-sessions.md"]
        CL["docs/testing/checklists/*.toml"]
        LOGIC["iss-logic: checklist, selector, tail, run, paths"]
    end
    subgraph App["iss-companion (local process)"]
        UI["eframe/egui views"]
        VM["View models, focus order, status text"]
        IO["Read-only session discovery and tail"]
        SAFE["Path policy and SafetyRoots"]
        STORE["RunRecord and screenshot store"]
        PLAT["Clipboard, file picker, hotkeys, monitors"]
    end
    subgraph Out["probes/output/&lt;session-id&gt; (git-ignored)"]
        META["session.json"]
        LOG["session.jsonl"]
        RUN["companion/&lt;run-id&gt;/run-record.json"]
        SHOTS["companion/&lt;run-id&gt;/screenshots/*"]
    end
    GAME["NMS + pyMHF + probes"]
    USER["User: Alt+Tab, app-local keys, paste/file"]

    DOCS -.->|"source anchors"| CL
    CL -->|"read"| IO
    META -->|"read"| IO
    GAME -->|"append"| LOG
    LOG -->|"read, shared"| IO
    IO --> VM --> UI
    LOGIC --> VM
    LOGIC --> SAFE
    LOGIC --> STORE
    USER --> UI
    UI --> PLAT
    PLAT -->|"explicit paste/file image"| STORE
    STORE -->|"atomic write"| RUN
    STORE -->|"copy/encode"| SHOTS
    SAFE --> STORE
    SAFE --> IO
```

### Process boundaries

- The Companion is a normal `iss-companion.exe` process started by the user. It has no NMS.py, pyMHF, DLL, overlay, hook, or game-library dependency.
- It opens Session_Metadata and Session_Log with read access only. The Windows share mode includes read, write, and delete so the probe writer is not blocked.
- It never enumerates processes, opens a process handle, reads memory, sends input, registers a hotkey, or captures pixels. A source-scan test rejects those APIs and crates.
- Every filesystem write goes through `SessionPaths`, which first canonicalizes the Session_Directory and output root, then authorizes the final path. The authorized path type has no public constructor.

### Session attachment flow

```mermaid
sequenceDiagram
    participant U as User
    participant C as Companion
    participant F as Session files
    U->>C: Open session selector
    C->>F: Read session.json in candidate directories
    C-->>U: Valid, waiting, mismatched, malformed, stale labels
    U->>C: Attach to session and choose checklist
    C->>F: Re-read metadata/header read-only
    C->>C: Validate identity, checklist hash, path policy
    C->>F: Load or recover run record
    C->>F: Tail session.jsonl (shared read)
    U->>C: Alt+Tab, app-local annotation, paste/file screenshot
    C->>F: Atomic Run_Record update and screenshot copy only
    U->>C: Run probe-check separately and mark its status
```

## Components and Interfaces

### 1. Pure `iss-logic` modules

The crate remains free of Windows and game dependencies. New modules are exported from `lib.rs`.

| Module | Responsibility | Representative types and functions |
|--------|----------------|-------------------------------------|
| `companion_path` | Session-id and relative-path rules; the pure decision over canonical paths supplied by the app | `PathPolicy::new(output_root, session_dir, forbidden_roots)`, `authorize_run_record`, `authorize_screenshot`, `validate_session_id`, `RelativeEvidencePath` |
| `companion_checklist` | Checklist TOML model, schema validation, duplicate detection, definition identity/hash input | `ChecklistDefinition`, `ChecklistStep`, `StepField`, `FieldSource`, `ObservationSpec`, `ScreenshotPrompt`, `CrossCheckPrompt`, `EvidencePolicy`, `parse_definition`, `DefinitionId` |
| `companion_selector` | Selector validation and deterministic evaluation over `session_log::Record` values | `Selector`, `SelectorGroup`, `MatchRule`, `ObservationReference`, `resolve(records, selector)`, `latest(records, selector)` |
| `companion_tail` | Incremental JSONL state machine, header and sequence checks, close/truncation state, integrity counters | `TailState::feed(bytes)`, `TailEvent`, `IntegrityState`, `IntegrityCounters`, `TailStatus` |
| `companion_session` | Session_Metadata model, identity comparison, session-list entry state | `SessionMetadata`, `SessionIdentity`, `compare_identity`, `SessionEntryState` |
| `companion_run` | Run_Record schema, annotations/revisions, evidence readiness, field and Cross_Check validation, completion state | `RunRecord`, `StepRun`, `Annotation`, `Revision`, `CrossCheckRecord`, `readiness`, `validate_field`, `CompletionStatus`, `ProbeCheckStatus` |
| `companion_annotation` | Pure app-local annotation gate over focus, modal, key, refresh, target, and confirmation state | `AnnotationGate`, `AnnotationDecision`, `BindingScope`, `requires_fresh_confirmation` |
| `companion_view` | Pure accessibility/focus/status/placement model consumed by the GUI | `FocusOrder`, `StatusText`, `accessible_controls`, `visible_placement` |
| `companion_screenshot` | Pure screenshot naming, reference, association, metadata, and failure plan | `ScreenshotPlan`, `ScreenshotSource`, `ScreenshotFailure`, `ScreenshotName` |

`companion_tail` uses the existing `session_log::{Record, RecordBody}` types. `companion_path` calls `path_guard::classify` for forbidden game/save/backup roots; `Decision::Ask` means refusal for Companion writes. Neither module performs I/O.

### 2. `iss-companion` application modules

| Module | Responsibility |
|--------|----------------|
| `main.rs` / `cli.rs` | `clap` arguments: optional `--session`, `--output-root`, `--checklists`, `--repo-root`; starts the eframe window. Missing output root is an empty state, not an error. |
| `app.rs` | eframe `App`: owns the current view model, drains tail events, requests repaint after 250 ms, and performs no direct filesystem writes. |
| `session_io.rs` | Session discovery, metadata/header reads, shared-read tail polling, file identity and length checks, truncation/replacement detection. |
| `checklists.rs` | Loads `docs/testing/checklists/*.toml`, hashes the exact file bytes with SHA-256, reports definition errors with file and field, and rescans on request. |
| `safety.rs` | Loads forbidden roots from `.iss/local.toml` when readable, environment defaults, and the selected metadata `backup_dir`; canonicalizes roots and paths; constructs `SessionPaths` only after all checks pass. |
| `run_store.rs` | Atomic run-record persistence, recovery handling, screenshot copy/encode, and run-id/screenshot-name generation with an injected clock and counter. |
| `platform/` | Traits `Clock`, `ClipboardImages`, `FilePicker`, `MonitorGeometry`, and `AppLocalKeys`; Windows implementations. No trait method opens a process, captures a screen, registers a global hotkey, or sends input. |
| `ui/` | Session selector, step list, current-step view, log view, annotation dialogs, screenshot panel, Cross_Check editor, completion summary, and accessibility focus model. |

### 3. Checklist definitions

Each file is self-contained; schema 1 has no include mechanism. Duplicating the short common pre-flight and final persistence steps is intentional: every Probe checklist is independently versioned, reviewable, and resumable.

```toml
schema = 1
name = "inventory_layout"
version = 1
title = "Inventory layout"
probes = ["inventory_layout"]
source = "docs/testing/probe-sessions.md#1-inventory_layout"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.inventory_snapshot]
label = "F6 inventory snapshot"
kind = "observation"
probe = "inventory_layout"
group = "none"
id_pointer = "/data/snapshot"
context_pointers = ["/data/snapshot"]

[[selectors.inventory_snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[[steps]]
id = "preflight-test-save"
order = 10
phase = "preflight"
title = "Identify the Test_Save and verified backup"
instruction = "Follow test-save.md. Record the account folder, slot marker, file pairs, and verified backup."
next_action = "Record the test-save mapping and backup directory, or stop."
expected = ["A dedicated Test_Save marker", "A verified pre-session backup"]
required_markers = 0
source = "docs/testing/probe-sessions.md#common-pre-flight"

[[steps.fields]]
id = "test-save.account"
label = "Test_Save account folder"
type = "string"
required = true
source = "user"
help = "The st_* folder; this is user-observed, not read from the saves."

[[steps.fields]]
id = "session.game-build"
label = "Game_Build"
type = "string"
required = true
source = "metadata"
metadata_pointer = "/game_build"

[[steps]]
id = "stable-world-baseline"
order = 40
phase = "procedure"
title = "Capture the stable-world baseline"
instruction = "Press F8 in game, load only the recorded Test_Save, wait for stability, press F8 and then F6 in game. Alt+Tab to the Companion to annotate."
next_action = "Confirm the marker and F6 snapshot references, then enter the visible UI values."
expected = ["A new marker after the loaded world is stable", "One F6 snapshot with a snapshot number"]
required_markers = 1
source = "docs/testing/probe-sessions.md#1-inventory_layout"
allow_not_covered = true

[[steps.observations]]
selector = "inventory_snapshot"
min_count = 1

[[steps.fields]]
id = "exosuit.columns"
label = "Visible exosuit columns"
type = "integer"
unit = "slots"
required = true
source = "user"
min = 1
max = 20

[[steps.screenshots]]
id = "stable-world-grid"
prompt = "Capture the stable-world exosuit grid with the game's screenshot or clipboard mechanism."
association = "inventory_snapshot"
required = false

[[steps.cross_checks]]
id = "stable-world-capacity"
ui_prompt = "Read the exosuit capacity shown by the game UI."
probe_prompt = "Inspect the F6 store capacity value for the same marker interval."
selector = "inventory_snapshot"
value_pointer = "/data/capacity"
required_reference = true
outcomes = ["match", "mismatch", "unresolved", "not-observed"]

[[steps]]
id = "persistence-save"
order = 900
phase = "persistence-save"
# ...
```

Selector rules:

- `kind` is a `session_log` record kind; `probe` is optional; `matches` is an all-of list of `pointer` plus exactly one of `equals` or `exists = true`.
- Pointers use RFC 6901 JSON Pointer syntax into the complete record. Values are scalars; arrays and objects are not compared.
- `id_pointer`, when present, supplies the Probe-specific snapshot, call, sample, or window identity. Sequence number, timestamp, record kind, and probe are always part of the reference.
- `group = "none"` resolves one record. `group = "marker-interval"` resolves all matching records after the latest marker, or after a selected marker, as one ordered sequence. `group = "field"` groups by the value at `group_pointer` (for example `entry_points` windows).
- A selector cannot contain a script, regular expression, SQL, URL, or arbitrary JSONPath expression. Invalid pointers, duplicate match rules, unsupported kinds, and unknown step references are definition errors.

Step rules:

- `phase` is `preflight`, `procedure`, `persistence-save`, `persistence-reload`, `persistence-dump`, or `persistence-compare`. The four persistence phases are ordered and rendered distinctly.
- `source = "user"` fields can never be populated from Session_Metadata, Session_Log, a previous step, or a screenshot.
- `source = "metadata"` requires `metadata_pointer`; `source = "log"` requires a selector and `value_pointer`. Log-derived values are displayed as probe observations with provenance and layout-unverified state.
- `type` is `string`, `text`, `integer`, `number`, `boolean`, `enum`, or `timestamp`. `enum` requires `allowed`; `integer`/`number` may declare inclusive `min`/`max`; `unit` is display text and must match exactly when non-empty.
- `required = false` fields and observations do not affect readiness. `allow_not_covered` permits a user-entered gap reason instead of a successful observation.

### 4. Session discovery and attachment

`SessionCatalog` reads only immediate children of the configured output root. It never creates the root or a session directory.

| State | Condition | New run behavior |
|-------|-----------|------------------|
| `ready` | Metadata parses, schema is supported, directory name equals metadata id, and at least one loaded Probe has a compatible definition | Allowed |
| `waiting-for-log` | Metadata is valid, `session.jsonl` is absent | Checklist preparation allowed; observation claims and completion stay blocked until a valid log exists |
| `header-mismatch` | Metadata id differs from header id, or header fields are malformed/inconsistent | Run can be recorded only as an integrity gap; it is never presented as verified citation evidence |
| `identity-mismatch` | Metadata id differs from the directory name or header id values cannot be reconciled | Read-only review; no new Run_Record and no annotation writes |
| `malformed-metadata` | Missing, invalid, or unsupported `session.json` | No new-run completion; independently readable log remains reviewable |
| `unsupported-probe` | No definition applies to any loaded Probe | No checklist substitution; the Probe is named as unsupported |
| `invalid-location` | The directory resolves outside the output root | Rejected with path and reason; no read or write |

For a multi-Probe session, the user chooses one compatible definition; the Run_Record stores the selected Probe and checklist identity, and all annotations carry that context. `backup_dir` is copied into the record as metadata and added to `SafetyRoots`, but its directory is never opened.

### 5. Incremental log tailing

The app polls the log with `OpenOptions::read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)`. It reads from the previous byte offset, feeds bytes to `TailState`, and emits only new view-model events. A poll interval of 250 ms is a constant; staleness is measured with an injected clock.

`TailState` rules:

1. Only newline-terminated lines are complete. A trailing partial line stays in `pending`; appending its remainder later parses it exactly once.
2. A complete invalid JSON line or one missing required fields creates an integrity error with its 1-based line and available context. Later complete lines are still processed.
3. The first record must be a valid header with `seq = 0`, `probe = "session"`, and the required header fields. Header session ids are compared with metadata and directory.
4. Sequence numbers must be strictly increasing. The first violation records the line, previous value, and current value.
5. A valid close record sets `closed`, stores `ended_at` and `observation_count`, and keeps integrity status separate from `probe-check`. Records after close are anomalies.
6. `integrity` counts errors, anomalies, layout-unverified records, skipped hooks, dropped records, malformed lines, and out-of-order lines. Skipped hooks are never observations.
7. `TailStatus` is one of `waiting`, `live`, `paused`, `stale`, `malformed`, `truncated`, or `closed`, always with text and last-update time. `stale` means an open, readable log has produced no new bytes for the configured interval (default 30 s); it does not imply evidence loss.
8. If the app reads a length below the previous offset or a different file identity, it enters `truncated`, records the affected byte/line range, stops appending to the continuous observation list, and preserves annotations. A user-initiated rescan creates a new read generation and deduplicates Evidence_Items by session id, selector, sequence, and stable observation id.

The UI keeps the user's scroll position while reading older records and shows a "new observations available" indicator. Pausing updates does not stop the underlying read; it only holds the displayed position and count.

### 6. Observation references and annotation

An `Observation_Reference` is the stable join between a Run_Record and the log:

```json
{
  "session_id": "20261206T150000Z-3fa2",
  "selector": "inventory_snapshot",
  "probe": "inventory_layout",
  "kind": "observation",
  "records": [
    { "seq": 42, "line": 43, "t": "2026-12-06T15:02:03.456Z", "id": 3, "context": { "/data/snapshot": 3 } }
  ],
  "marker": { "seq": 40, "line": 41, "number": 4 },
  "layout_unverified": false
}
```

- Marker and Probe_Snapshot resolution are independent. The latest marker is the latest `marker` record; the latest snapshot is the latest record or group matching the active step's declared selector.
- With no matching record, the UI says `none observed`; it never allocates a number. A label for a missing reference is rejected and the typed text remains editable.
- A target is plausible when it matches the current step's selector and either its declared expected id or, for a marker-interval group, the current/selected marker interval. Multiple plausible targets are shown with their references and require a choice or an unresolved association. A marker/snapshot order or timestamp mismatch creates an anomaly with both references.
- Annotation hotkey flow: the key is read only from the focused eframe window, the tail is polled synchronously, the selected reference and current step are shown, and the user confirms. If the latest target changed since the previous display, both targets are shown and the new one must be confirmed.
- F8 defaults to the marker annotation. The checklist's primary snapshot selector binds F6; `item_names` binds its F7 selector. Other Probe_Snapshot kinds (reach samples, take-trace call sequences, picker changes, entry-point windows) can declare an app-local action and binding. Every action has a focusable button with an accessible name, and the UI states "Annotations only; no input is sent to NMS."

### 7. Run_Record and revisions

`RunRecord` is the only durable Companion state. It contains:

- `schema`, `run_id`, `session_id`, Session_Directory-relative `session_log`, checklist `{name, version, schema, sha256}`, applicable Probe, Companion version, created/updated times, current step, `ProbeCheckStatus`, and `CompletionStatus`.
- Session_Metadata and Session_Header evidence: Game_Build, `nmspy`, `pymhf`, Build_Mismatch, start time, loaded Probes, metadata `backup_dir` (recorded but never opened), and the current `SessionIntegrityState`.
- One `StepRun` per definition step: stable step id, user Completion_Status, notes, current field values with provenance (`user`, `metadata`, `log`), field/observation/screenshot/Cross_Check evidence, gaps, anomalies, and revision history.
- `ui_placement`: monitor name/work area and window position/size. It is optional and only saved with the record. Restore uses it only when `MonitorGeometry` reports a usable work area; otherwise the window is centered in the primary work area.
- No Fact_Entry, Confidence_Tag, automatic Cross_Check outcome, or `probe-check` result.

Every committed change is saved immediately. A change to an existing value appends `{at, previous, new, reason}` to that item's history; the current value is separate from superseded values. Screenshot association changes append a revision and never delete the image.

Persistence is atomic:

1. Serialize the complete record and write `run-record.json.tmp` in the run directory with an exclusive create/truncate handle.
2. Flush and call `sync_all`; close the file.
3. Replace `run-record.json` using the platform's atomic replace operation (the tested helper uses `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`).
4. Only after the replace succeeds does the UI show the new save time. A failure leaves the old file intact, marks the latest change unsaved, and keeps the in-memory value for retry.

If `run-record.json` is malformed, the app preserves it, shows the recoverable range, and creates a recovery record only after user confirmation. A leftover `.tmp` file is treated as interrupted evidence and is not silently deleted. Resume matches Evidence_Items by their stable ids and Observation_References, so it does not duplicate them.

### 8. Screenshots

- Clipboard: only the explicit "Paste screenshot" action (button or focused screenshot-panel paste) calls `ClipboardImages::get`. The RGBA image is validated and encoded as PNG. No clipboard polling.
- File: only the user-invoked `rfd` picker returns a source. The file is opened read-only, size/format/dimensions are checked, and the bytes are copied into the run's `screenshots/` directory. The original is never opened for writing and its metadata is not modified.
- Supported formats are PNG and JPEG, maximum 25 MiB and 8192×8192. Decode failure, unsupported format, or excessive size creates no Evidence_Item.
- Destination names are `yyyyMMddTHHmmss.fffZ-<run-id>-<counter>-<safe-stem>.<ext>`; `safe-stem` is a short ASCII-only slug. The destination is created with `create_new`, retrying with the next counter on collision.
- The Run_Record stores the Session_Directory-relative path, step id, Observation_Reference, optional caption, source name or `clipboard`, source modified time when available, import time, byte length, and format. Preview texture data is regenerated on demand from the saved file.
- A failed copy leaves the requirement unmet and preserves prior evidence. Re-trying uses a new name and does not duplicate a successful copy.

### 9. Safety and path policy

`SafetyRoots` always includes `%APPDATA%\HelloGames\NMS`, `%USERPROFILE%\NMS-Save-Backups`, `HelloGames`/`No Man's Sky`/`NMS-Save-Backups` name patterns, `game_dir`/`saves_dir` from `.iss/local.toml` when readable, and the selected metadata `backup_dir`. The Companion never reads those roots; it only uses their normalized text for classification. Missing `.iss/local.toml` is normal on CI and adds no root.

`SessionPaths` construction:

1. Validate the session id as one non-empty path component: no separators, drive/UNC prefix, `.`/`..`, control characters, trailing dot/space, or reserved device name.
2. Canonicalize the output root and session directory. The session directory must be the direct child named by the id and must resolve beneath the canonical output root.
3. For each write, resolve the nearest existing ancestor, canonicalize it, and require it beneath the canonical session directory. Existing destinations must also canonicalize beneath it. This catches symlink, junction, and reparse-point escapes.
4. Run the final path through `path_guard::classify` against `SafetyRoots`. `Ask` refuses the write even when the path is inside the session directory.
5. Return a path wrapper that only `run_store` can consume. Errors name the rejected path, the check that failed, and a remediation, and never retry through a less restrictive path.

### 10. UI, accessibility, and second-monitor behavior

The window has four regions: session/identity and integrity header; step list; current-step editor; and live observation/log panel. Required actions are in scrolling panels and never hover-only.

- An explicit `FocusOrder` per view lists control ids in logical order. Tab/Shift+Tab moves through it, dialogs trap focus only until dismissed, and Escape closes a dialog. Focus styling uses an explicit high-contrast stroke; focus is never removed.
- Every interactive control has a non-empty accessible name supplied through egui `WidgetInfo`/AccessKit. Statuses use words (`ready`, `waiting`, `malformed`, `completed-with-gaps`, `unsaved`) and symbols in addition to color.
- Layout uses wrapping text, `ScrollArea`, scalable fonts, and no fixed-height essential action. Zoom follows the Windows scale factor and supports 200%; a headless layout test exercises 100%, 150%, and 200%.
- New records never request focus or reset a scroll/editor position. The log view shows `new observations available` while the user is scrolled away or editing.
- Monitor restore uses the saved work area and rectangle. If the rectangle is not fully usable on an available monitor, the window is centered in the primary work area. The app is never topmost and never changes foreground activation when the log updates.

### 11. Dev tasks and documentation

| Task/file | Change |
|-----------|--------|
| `tools/dev.ps1` | Add `companion [args]`: `cargo run -q -p iss-companion -- [args]`, passing an argument array so paths with spaces stay intact. `check`/`test`/`ci` need no new command because the crate is a workspace member. |
| `crates/README.md`, `docs/README.md` | Document the new crate and checklist data location. |
| `.kiro/steering/structure.md`, `tech.md`, `testing.md` | Add `iss-companion`, `docs/testing/checklists/`, the `companion` task, and the no-game/no-venv fixture rules. |
| `docs/testing/probe-sessions.md` | Add the optional Companion workflow: after the runner stubs, run `./dev companion -Session <id>`, attach, annotate after Alt+Tab, save screenshots and Run_Record, and run `probe-check` separately. State that Run_Record evidence does not promote a Fact_Entry. |
| `docs/testing/checklist-template.md` | Add optional Run_Record path/run id, checklist name/version, marker/snapshot references, Cross_Check values, anomalies, and user-marked `probe-check` status. |
| `probes/README.md` | State that only Companion Run_Records and screenshots are added below `probes/output/<session-id>/`, and that the session files remain untouched. |
| `tools/probe-run.ps1` and Pester | After a successful non-dry run, print the optional Companion command without launching it. Keep `-DryRun` write-free. |

## Data Models

### `Session_Metadata` (read-only input)

The existing `session.json` model from diagnosis-probes is reused: `schema`, `session_id`, `game_build`, `nmspy`, `pymhf`, `build_mismatch`, `probes`, `backup_dir`, and optional `eligibility`. Unknown fields are preserved when copied into the Run_Record evidence. Missing required fields produce per-field errors.

### `ChecklistDefinition`

```text
ChecklistDefinition
  schema: u32 (=1)
  name, version, title: String
  probes: Vec<String>
  source: String
  selectors: BTreeMap<String, Selector>
  steps: Vec<ChecklistStep>            # unique id, unique order, sorted by order

ChecklistStep
  id, order, phase, title, instruction, next_action
  expected: Vec<String>
  source: String
  required_markers: u32
  observations: Vec<ObservationSpec>    # selector, min_count, optional expected_id
  fields: Vec<StepField>
  screenshots: Vec<ScreenshotPrompt>
  cross_checks: Vec<CrossCheckPrompt>
  allow_not_covered: bool

StepField
  id, label, type, required, source, help
  unit: Option<String>, allowed: Vec<String>, min/max: Option<f64>
  metadata_pointer | (selector + value_pointer) for derived sources
```

`DefinitionId` is `{name, version, schema, sha256}`; the hash is over the exact file bytes. A definition with duplicate step/field/selector ids, an unsupported schema, an unknown selector, an invalid phase, a non-contiguous requirement impossible to satisfy, or a missing required property is rejected as a whole with file, name, and field.

### `RunRecord` (durable output)

```json
{
  "schema": 1,
  "run_id": "20261206T151000.123Z-1234-0",
  "session_id": "20261206T150000Z-3fa2",
  "session_log": "session.jsonl",
  "checklist": { "name": "inventory_layout", "version": 1, "schema": 1, "sha256": "…" },
  "probe": "inventory_layout",
  "companion_version": "0.1.0",
  "created_at": "2026-12-06T15:10:00.123Z",
  "updated_at": "2026-12-06T15:22:11.456Z",
  "current_step": "stable-world-baseline",
  "probe_check": "not-run",
  "completion": "in-progress",
  "session_evidence": {
    "metadata": { "game_build": "187408", "nmspy": "187080.0", "pymhf": "0.2.5", "build_mismatch": true, "backup_dir": "…" },
    "header": { "session_id": "20261206T150000Z-3fa2", "started_at": "2026-12-06T15:00:00Z" },
    "integrity": { "status": "live", "errors": 0, "layout_unverified": 3, "skipped_hooks": 0 }
  },
  "steps": [
    {
      "step_id": "stable-world-baseline",
      "status": "in-progress",
      "notes": "",
      "fields": {
        "exosuit.columns": { "value": 10, "provenance": "user", "revisions": [] },
        "session.game-build": { "value": "187408", "provenance": "metadata", "revisions": [] }
      },
      "annotations": [
        {
          "id": "a-1",
          "label": "Stable-world F6",
          "reference": { "…": "Observation_Reference" },
          "superseded": [],
          "revisions": []
        }
      ],
      "screenshots": [],
      "cross_checks": [],
      "anomalies": [],
      "gaps": [],
      "not_covered_reason": null
    }
  ],
  "ui_placement": { "monitor": "…", "work_area": [0, 0, 2560, 1440], "rect": [2560, 100, 1280, 1000] }
}
```

Completion values are `in-progress`, `reopened`, `completed`, and `completed-with-gaps`. Per-step values are `not-started`, `in-progress`, `complete`, `complete-with-gaps`, `not-covered`, and `blocked`. `readiness` is calculated separately from the user-selected status.

### `SessionIntegrityState`

```text
status: waiting | live | paused | stale | malformed | truncated | closed | header-invalid
last_update: RFC 3339
last_seq: Option<u64>
close: Option<{ ended_at, observation_count }>
counters: { errors, anomalies, layout_unverified, skipped_hooks, dropped, malformed, out_of_order }
line_ranges: Vec<{ start_line, end_line, reason }>
```

### Compatibility rules

| Existing record | Available definition | Behavior |
|-----------------|----------------------|----------|
| name/version/schema/hash all equal | Same | Resume and deduplicate evidence |
| Same name/version, different hash | Same name/version | Read-only; definition changed without a version bump |
| Different version | Any | Read-only; start a new run and optionally record `supersedes_run_id` |
| Unsupported record or definition schema | Any | Read-only; preserve bytes and report the version |
| Definition missing | None | Read-only review of recorded steps and references; no new progression |

## Error Handling

| Situation | Behavior |
|-----------|----------|
| Output root missing | Show an empty session list and setup guidance; do not create the root |
| Session path escapes, is a link outside the root, or hits a forbidden root | Refuse with path and reason; no retry through another path |
| Metadata malformed or unsupported | Name file and field; block new-run completion; keep log review available |
| Metadata/header/directory identity mismatch | Show each value; directory mismatch is read-only, header mismatch is an integrity gap |
| Log absent | `waiting`; allow preparation only; start tailing if the file appears |
| Malformed/partial JSONL | Record line and context; defer a partial line until complete; continue later complete lines |
| Out-of-order sequence | Record first line and both sequence values; mark integrity gap |
| No close record | `open/incomplete`; never show closed/complete |
| Log shrinks, changes identity, or becomes unreadable | Stop continuous updates, mark the affected range, preserve annotations; allow an explicit deduplicated rescan |
| Definition malformed, duplicate ids, unsupported schema/version, or hash mismatch | Reject the definition or open the old run read-only with name, location, and field |
| Label target absent, ambiguous, or changed after refresh | Keep the user's text; show candidates/change; require a choice or unresolved state |
| Screenshot unsupported, too large, undecodable, or copy fails | No successful Evidence_Item; show failure and allow another source |
| Run record malformed or interrupted write | Preserve the old/damaged file and temp file; report recoverable range; ask before recovery record |
| Run record save fails | Show `unsaved`, retain memory, allow retry; never report success |
| Required evidence missing | List gaps; require evidence or a complete-with-gaps reason; block plain `completed` |
| Final persistence order violated | Record an anomaly and block the affected completion until the sequence is re-recorded |
| `probe-check` not run or not passing | Keep the user-marked status; never invent a checker result or Confidence_Tag |

## Testing Strategy

- **Property tests** (`proptest`, 256 cases per property, `crates/iss-logic/tests/companion_*_props.rs`) cover the numbered properties below. Each is tagged `// Feature: probe-session-companion, Property N: <title>` and `/// **Validates: Requirements …**`. Screenshot naming/reference/association properties use a pure `ScreenshotPlan`; the atomic write properties use a pure `WriteTransaction`/`RecoveryPlan` model. Real image/file behavior is covered by the integration tests.
- **Unit tests** (`#[test]`) cover concrete TOML examples, every selector form, each field type/error, timestamp/status text, and run-record JSON examples. They use literals and do not read the real game, saves, backups, or `probes/.venv`.
- **Integration tests** (`crates/iss-companion/tests/`) use `tempfile` directory trees with synthetic `session.json`, `session.jsonl`, checklist, screenshot, and run-record fixtures. They cover shared-read append-after-tail, partial lines, truncation/replacement, missing files, identity mismatches, symlink/junction escapes where the platform permits, screenshot originals, atomic interruption, resume without duplicates, and user-marked completion.
- **Forbidden-API source scan** reads only the Companion source and rejects `RegisterHotKey`, `UnregisterHotKey`, `SetWindowsHookEx`, `SendInput`, `keybd_event`, `mouse_event`, `OpenProcess`, `ReadProcessMemory`, `WriteProcessMemory`, `CreateRemoteThread`, screen-capture APIs/crates, and global-hotkey crates. It also verifies the crate has no pyMHF/nmspy dependency.
- **Headless GUI tests** drive egui frames without opening a window or capturing a screen. They assert that every interactive control has an accessible name, Tab order has no trap and reaches every action, focus styling is visible, status has non-color text, hotkey actions require focus, and required actions remain reachable at 100%, 150%, and 200% zoom.
- **Delivered-definition tests** load all six TOML files from `docs/testing/checklists/` and a synthetic future-Probe definition from a temp directory. They check Probe coverage, source anchors, required observation selectors, UI-value fields, screenshot prompts, Cross_Checks, and the final save/reload/dump/compare order.
- **Pester** (`tools/tests/dev-bridge.Tests.ps1`) covers dispatch of `companion`; `probe-run.Tests.ps1` covers the optional command line while `-DryRun` remains write-free. All paths stay under `TestDrive:`.
- **Manual supplement:** document a second-monitor keyboard/accessibility review in `docs/testing/`; it uses no NMS and is not an automated test. In-game Probe_Sessions remain user-run on the backed-up Test_Save.
- **Verification:** `./dev check` runs formatting, clippy with warnings denied, all Rust tests, the artifact scan, and re-lint. `./dev test-scripts` covers PowerShell. `./dev ci` includes both plus builds and `deny`.

## Correctness Properties

*A property is a characteristic or behavior that should hold true across all valid executions of a system: a formal statement about what the system should do. Properties serve as the bridge between human-readable specifications and machine-verifiable correctness guarantees.*

### Property 1: Checklist definition round trip and whole rejection

*For any* valid Checklist_Definition, rendering it as TOML and parsing the result yields the same name, version, schema, Probe list, selectors, steps, fields, prompts, and completion policy. *For any* definition with an unsupported schema, duplicate step/field/selector id, invalid selector, missing required property, or invalid phase, loading rejects the whole definition and identifies its name, location, and offending field. *For any* old Run_Record and changed definition, resumption is allowed only when name, version, schema, and content hash all match.

**Validates: Requirements 3.1, 3.2, 3.3, 3.4, 3.6, 3.7, 3.9, 3.11, 10.6**

### Property 2: Selector evaluation equals the reference filter

*For any* set of Session_Log records and any valid Selector, resolution returns exactly the records selected by an independent reference filter over the declared record kind, Probe, JSON Pointer equality/existence rules, and grouping mode. Invalid pointers, unsupported record kinds, and scripts or expressions are rejected at definition load. Marker, F6/F7 snapshot, call/sequence, and time-window selectors never satisfy one another.

**Validates: Requirements 3.1, 3.3, 7.1, 7.3**

### Property 3: Write authorization equals the confinement predicate

*For any* configured output root, Session_Directory name, session id, candidate write path, and set of forbidden roots, a write is authorized if and only if the session id is one safe path component, the resolved Session_Directory is the direct child named by that id beneath the resolved output root, the resolved destination is beneath the resolved Session_Directory, and the destination is not under any forbidden root (including the metadata `backup_dir`). Parent traversal, sibling-prefix paths, absolute escapes, case/separator variants, and unresolved safety checks are refused without an alternate path. Session_Metadata, Session_Log, definitions, and original screenshot files are never authorized targets.

**Validates: Requirements 1.6, 1.7, 1.8, 1.9, 1.11, 17.2, 17.3**

### Property 4: Session classification and identity are exact

*For any* directory name, Session_Metadata value, Session_Header value, loaded Probe list, and definition set, the session entry reports the exact metadata fields or the exact malformed fields, the classification in the design table, and every observed identity value. A Probe with no compatible definition is unsupported and never receives another Probe's checklist. A multi-Probe session requires explicit checklist selection and keeps observations in that checklist's Probe context. Metadata/header values retain source provenance in the Run_Record.

**Validates: Requirements 2.1, 2.4, 2.5, 2.6, 2.7, 2.8, 2.9, 15.1, 15.2**

### Property 5: Tail results are independent of chunking

*For any* valid or corrupted Session_Log byte sequence and any partition of that sequence into feed chunks, `TailState` produces the same complete records, errors, sequence violations, counters, and close state as feeding the bytes whole. A trailing partial line is never parsed or permanently classified as malformed until its completing bytes arrive, after which it is parsed exactly once.

**Validates: Requirements 6.1, 6.2, 6.3, 6.4, 17.4**

### Property 6: Tail corruption is located and later complete lines survive

*For any* generated Session_Log, replacing line k with invalid JSON or removing a required field produces an error at line k and preserves later complete records. Making `seq` non-increasing first at line k reports line k, the previous sequence value, and the new value. The summary counters equal an independent fold over the records, including errors, anomalies, layout-unverified records, skipped hooks, dropped records, malformed lines, and out-of-order lines; skipped hooks never count as observations.

**Validates: Requirements 6.2, 6.3, 6.5, 6.8**

### Property 7: Close, truncation, and replacement states preserve evidence honestly

*For any* record sequence, the absence of a valid close record produces `open/incomplete`, and a valid close produces `closed` with its end time and observation count without implying a `probe-check` result. When the byte length falls below the read offset or the file identity changes, the tail stops continuous updates, records the affected byte/line range, and preserves all previously captured annotations. A rescan produces a new read generation whose Evidence_Items deduplicate by session id, selector, sequence, and stable observation id.

**Validates: Requirements 6.6, 6.7, 6.9, 6.10, 10.5, 15.3**

### Property 8: Observation resolution never invents or silently chooses evidence

*For any* record set and active step, the latest Marker and latest Probe_Snapshot resolve independently. When neither exists the result is `none observed` and no number is allocated. A label for an absent record is rejected while retaining the user's text. Multiple plausible targets are all returned with references and require an explicit choice or unresolved association. Order, timestamp, or expected-id disagreement produces an anomaly with both references. Expected values and Session_Log observations never populate a user UI field.

**Validates: Requirements 7.2, 7.4, 7.5, 7.6, 7.7, 7.8, 15.4**

### Property 9: App-local annotation requires focus, refresh, and confirmation

*For any* focus state, key event, modal state, and before/after log state, an annotation action occurs only for a focused, non-modal app-local invocation; it refreshes the tail first, returns `no observation available` rather than a substitute when appropriate, and requires confirmation before saving. If the refreshed latest target differs from the displayed target, both references are shown and the new target requires a fresh confirmation. Unfocused key events produce no action and no log write.

**Validates: Requirements 1.4, 8.1, 8.3, 8.4, 8.5, 8.6, 8.9, 17.6**

### Property 10: Revision history is complete and resume does not duplicate evidence

*For any* sequence of annotation, note, field, status, screenshot-association, or Cross_Check edits, the current value equals the last committed value, and the revision history contains every previous value, new value, change time, and optional reason in order. Current values are distinguishable from superseded values. Serializing and reloading a Run_Record, or resuming after a restart, yields the same Evidence_Items without duplicates and preserves screenshot images and Session_Log references.

**Validates: Requirements 9.6, 10.1, 10.2, 10.3, 10.4, 10.5, 11.8, 17.8**

### Property 11: Run_Record round trip and recovery preserve durable evidence

*For any* valid Run_Record, serializing it to JSON and parsing it yields equal schema/run/session/checklist identity, metadata and header evidence, per-step content, provenance, relative references, Cross_Checks, anomalies, completion state, and UI placement. A simulated interruption during the atomic write leaves either the complete previous record or the complete new record, never a partial current record. A malformed current record is preserved and requires confirmation before a recovery record; a failed save is reported as unsaved and never claimed successful. The record contains only user-marked `probe-check` status and never a Confidence_Tag, Fact_Entry, or automatic checker result.

**Validates: Requirements 10.7, 10.8, 10.9, 13.1, 13.2, 13.3, 13.4, 13.5, 13.6, 13.7, 13.8, 13.9, 17.9**

### Property 12: Field validation and provenance never cross sources

*For any* Step_Field definition and entered value, validation accepts the value if and only if it satisfies the declared type, required state, allowed values, units, and bounds, and a rejection preserves the entered text. A `user` UI value can only be entered or explicitly confirmed by the user; a `metadata` value carries metadata provenance; a `log` value carries its Observation_Reference and layout-unverified state; and no source can silently populate another. A not-covered outcome requires a reason and remains a gap.

**Validates: Requirements 3.4, 3.5, 9.1, 9.2, 9.3, 9.4, 9.5, 9.7, 12.2, 12.3, 12.5**

### Property 13: Evidence readiness and completion follow declared policy

*For any* Checklist_Step policy and evidence set, readiness holds if and only if every required Marker, Probe_Snapshot, field, screenshot, and Cross_Check is present and no required anomaly remains unresolved, independently of the user-selected Completion_Status. Navigation, focus, elapsed time, and log activity never mark a step complete. Missing required evidence names each gap and blocks `completed`; `completed-with-gaps` requires an explicit reason. The final persistence outcomes pass only in save → reload → dump → compare order. Editing a completed run reopens it and retains the prior status. The gap summary includes incomplete sessions, missing close records, skipped hooks, layout-unverified records, marker/snapshot mismatches, and screenshot failures when relevant.

**Validates: Requirements 5.4, 14.1, 14.2, 14.3, 14.4, 14.5, 14.6, 14.7, 14.8, 15.8**

### Property 14: Cross_Check outcomes are user-selected and discrepancies stay visible

*For any* Cross_Check prompt, UI value, probe value, and reference state, the UI value remains user-entered, the outcome remains unset until the user selects match, mismatch, unresolved, or not-observed, and equal or unequal values never select an outcome automatically. A differing, missing, or layout-unverified observation produces a retained discrepancy/gap and never a Confirmed evidence claim. The saved record preserves wording, both values or references, outcome, discrepancy note, and timestamp.

**Validates: Requirements 12.1, 12.4, 12.6, 12.7, 13.6, 13.8**

### Property 15: Screenshot evidence is collision-safe and preserves originals

*For any* sequence of valid image imports with injected clocks and source names, accepted images receive unique collision-resistant destination names, Session_Directory-relative references, step/Observation_Reference associations, and source/import metadata. Unsupported, undecodable, oversized, or failed copies create no successful Evidence_Item and preserve prior evidence. The original file's content and timestamps are unchanged, and correcting an association never deletes the saved image.

**Validates: Requirements 11.1, 11.2, 11.3, 11.4, 11.5, 11.7, 11.8, 11.9, 15.5, 17.7**

### Property 16: Accessible view models retain keyboard reachability and non-color state

*For any* supported view state and display scale, every interactive control has a non-empty accessible name and appears exactly once in a logical focus order whose Tab/Shift+Tab traversal reaches every action without a trap; every status has a non-empty text or symbol independent of color; focus has a persistent, non-zero, contrasting indicator; required instructions and actions remain reachable through wrapping/scrolling layouts at 200% scale; every required current-step, next-action, latest Marker, latest Probe_Snapshot, save-status, and integrity element is present without hover. New observations and tail status changes leave focus, scroll position, and in-progress edits unchanged, and a saved window rectangle is restored only when it is usable on an available work area, otherwise replaced by a visible primary-monitor placement.

**Validates: Requirements 5.6, 16.1, 16.2, 16.3, 16.4, 16.5, 16.6, 16.7, 16.8, 16.9, 16.10, 17.10**

## Requirements Traceability

| Requirement | Design element | Verification |
|-------------|----------------|--------------|
| 1 | Process boundary, `SafetyRoots`, `SessionPaths`, forbidden-API scan | P3, P9; integration paths/reparse points; source scan |
| 2 | `SessionCatalog`, metadata/identity model, attachment states | P4; temp-directory discovery tests |
| 3 | TOML model, selectors, step/field/prompt schemas, validation | P1, P2, P12; delivered-definition tests |
| 4 | Six files in `docs/testing/checklists/`, source anchors, coverage checks | Delivered-definition examples and synthetic future definition |
| 5 | Step/view models, explicit navigation, persistence phases | P13, P16; headless UI examples |
| 6 | Shared-read polling and `TailState`, integrity/counters, separate probe-check instruction | P5, P6, P7; append/truncate integration tests |
| 7 | `Selector`, `Observation_Reference`, independent latest resolution | P2, P8 |
| 8 | App-local `AppLocalKeys`, confirmation flow, equivalent buttons | P9; source scan; fake platform tests |
| 9 | Field/anomaly model and provenance | P12; headless form examples |
| 10 | Run_Record revisions, compatibility, atomic store and recovery | P1, P7, P10, P11; fault-injection integration |
| 11 | Screenshot import service, limits, naming, association revisions | P15; PNG/JPEG/clipboard/file fixtures |
| 12 | Cross_Check editor and user-selected outcomes | P12, P14 |
| 13 | `RunRecord` schema, relative references, provenance, probe-check/confidence separation | P11 |
| 14 | `readiness`, completion state machine, persistence order, gap summary | P13 |
| 15 | Failure states, preserved evidence, recovery and consolidated anomalies | P4, P7, P8, P10, P11, P13, P15; integration failures |
| 16 | Focus order, AccessKit names, status text, zoom, monitor geometry | P16; headless layout/focus tests; documented manual review |
| 17 | Temp fixtures, injected clocks/files/platform, no game/venv/saves, delivered definitions | All properties; integration/source scans; Pester; `./dev check` |

## Open Decisions

These are deliberately left for implementation feedback; none changes the safety boundary or the public data formats:

1. The exact focus-ring colors and panel arrangement, provided they meet the contrast, zoom, and non-color requirements.
2. Whether the default stale interval remains 30 s or becomes a user-visible setting, provided tests inject the clock and the status semantics remain unchanged.
3. Whether a later schema adds an explicit migration path for a Checklist_Definition version change. Schema 1 always preserves the old record and opens it read-only.
4. Whether a future Companion release adds an installer. This spec ships only the repository-launched developer binary.
