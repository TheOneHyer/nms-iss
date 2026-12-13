# Checklist definition authoring

This directory contains the `Checklist_Definition` TOML files used by the Probe
Workbench (the evolved Probe Session Companion). The Workbench accepts schema 1 and
schema 2. Each file's `schema` line says which one it uses. A definition is data:
it describes the applicable Probe names, the Session_Log selectors, and the ordered
steps. The Workbench renders and records that data without Probe-specific code.

The authoritative procedures remain `docs/testing/probe-sessions.md`,
`docs/testing/test-save.md`, and `docs/testing/checklist-template.md`. A
definition reproduces the applicable procedure at a recorded version; it does
not replace those documents, `probe-check`, the Test_Save procedure, or the
user's comparison of the game UI with a probe observation.

## Files and loading

- Put one self-contained `*.toml` file per checklist here, named after its
  checklist `name` (`inventory_layout.toml`, for example). Schema 1 has no
  include mechanism; common pre-flight and final persistence steps are
  intentionally repeated so every file is independently versioned and
  reviewable.
- The Workbench loads the configured checklist directory at startup and on
  rescan. The default is `docs/testing/checklists/`; `--checklists <dir>` (or
  `./dev workbench -Checklists <dir>`) selects another directory. Adding a valid
  file and rescanning is enough; no Workbench rebuild or Probe-specific code is
  needed.
- The file name is not the checklist identity. `name` is. Session matching uses
  `probes`: a definition is compatible when one of its Probe names is loaded in
  `session.json`. A session with no compatible definition reports that Probe as
  unsupported rather than substituting another checklist. A multi-Probe session
  requires an explicit checklist choice and, when the definition covers more
  than one loaded Probe, an explicit Probe context.
- Keep `name` stable across revisions. Changing it creates a different
  checklist identity for resume purposes.

The six delivered files are useful patterns:

| File | Pattern it demonstrates |
|------|-------------------------|
| `inventory_layout.toml` | F6 player-state/snapshot/store selectors, per-store matches, `field` groups for indexed arrays, UI fields and Cross_Checks |
| `reach_watch.toml` | `marker-interval` location and container-list samples, optional loaded/listed cases |
| `take_trace.toml` | Ordered call sequences in a marker interval, before/after values, unchanged-state outcomes |
| `picker_scroll.toml` | Separate inventory-page and picker-popup selectors, mouse and controller paths |
| `item_names.toml` | F7 snapshots, store/role selectors, fallback and custom-name evidence |
| `entry_points.toml` | `field` grouping by one-second window and by candidate, per-candidate count/thread/timing fields |

The `schema` line in each file states its schema. Check that line, not this table,
when you need a file's current version.

## Top-level shape

```toml
schema = 1
name = "example_probe"
version = 1
title = "Example probe"
probes = ["example_probe"]
source = "docs/testing/probe-sessions.md#example-probe"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[[steps]]
id = "preflight-test-save"
order = 10
phase = "preflight"
title = "Identify the Test_Save and verified backup"
instruction = "Follow test-save.md and record the slot mapping and verified backup."
next_action = "Record the mapping, or stop before launching the game."
source = "docs/testing/test-save.md#2-back-up-before-every-test-session"
```

| Key | Required | Meaning and validation |
|-----|----------|------------------------|
| `schema` | yes | Integer. Supported values are `1` and `2`. Schema 2 adds the `pipeline` and `checker` field sources; schema 1 rejects them and names the field. |
| `name` | yes | Non-empty stable checklist name. Part of `DefinitionId`. |
| `version` | yes | Monotonic integer checklist version. Part of `DefinitionId`. |
| `title` | yes | Non-empty human-readable title. |
| `probes` | yes | Non-empty array of non-empty, unique Probe names. Use the exact names from Session_Metadata. |
| `source` | yes | Non-empty source anchor for the definition as a whole. |
| `selectors` | no | Map of stable selector ids to selectors. Every selector referenced by a step must exist. |
| `steps` | yes | At least one step. Ids and `order` values must be unique, and steps must appear in ascending `order`. |

A source anchor is repository-relative text, normally
`docs/testing/probe-sessions.md#...` plus the relevant section, with
`docs/testing/test-save.md` and `docs/testing/checklist-template.md` for the
common safety and persistence steps. The parser requires non-empty source text
but does not resolve the link, so anchor accuracy is a review responsibility.
Use the existing anchors such as `#common-pre-flight`,
`#marker-and-hotkey-protocol`, `#common-finish-and-probe-check`, and the
Probe-specific sections `#1-inventory_layout` through `#6-entry_points`.

## Selectors

A selector is a constrained, read-only adapter over complete Session_Log
records. It can read RFC 6901 JSON Pointers and compare literal scalars or
existence. It cannot contain a script, regular expression, SQL, URL, or
arbitrary JSONPath.

Declare selectors in the top-level map. The map key is the stable selector id
referenced by observations, log fields, screenshot associations, and
Cross_Checks.

```toml
[selectors.snapshot]
label = "F6 snapshot completion"
kind = "observation"
probe = "example_probe"
group = "none"
id_pointer = "/data/snapshot"
context_pointers = ["/data/snapshot", "/data/store_count"]

[[selectors.snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"
```

| Key | Required | Meaning and validation |
|-----|----------|------------------------|
| `label` | yes | Non-empty UI label. |
| `kind` | yes | One of `header`, `observation`, `marker`, `anomaly`, `error`, `exception`, `skipped-hook`, `overlap`, `dropped`, `close`. |
| `probe` | no | Non-empty Probe name filter. Set it when only one Probe's records should match. |
| `group` | no | `none` (default), `marker-interval`, or `field`. |
| `id_pointer` | no | Pointer to the Probe-specific snapshot, call, sample, or window identity. |
| `context_pointers` | no | Unique pointers copied into the Observation_Reference context. |
| `group_pointer` | conditional | Required for `group = "field"`; rejected for `none` and `marker-interval`. |
| `matches` | no | All-of match rules. Each rule needs a unique `pointer` and exactly one of `equals` or `exists = true`. |
| `annotation` | no | Optional app-local annotation action for this selector; see below. |

`equals` accepts a string, integer, finite float, or boolean. Arrays, tables,
and datetimes are not comparison literals. Duplicate match pointers,
unsupported kinds, and invalid group settings reject the definition.

Pointers use RFC 6901: a non-empty pointer starts with `/`, `~` must be escaped
as `~0` or `~1`, and control characters are rejected. The empty pointer (`""`)
is the valid whole-document pointer. Sequence number, timestamp, record kind,
and Probe are always part of the resulting reference; `id_pointer` adds the
Probe-specific identity.

### App-local annotation bindings

A selector may expose an annotation action. The action is data, so a new
Probe does not require a Workbench branch. `action` is `marker` or
`probe-snapshot`; `primary = true` marks the checklist's primary
Probe_Snapshot; `binding` is an optional function key from F1 through F24; and
`label` is an optional accessible-name override.

```toml
[selectors.snapshot.annotation]
action = "probe-snapshot"
primary = true
binding = "F7"
```

The Workbench defaults a Marker action to F8 and the primary Probe_Snapshot to
F6. A declared binding replaces that default, so a Probe that uses F7 in game
declares F7 without changing Probe behavior. Non-primary actions without a
binding remain available as buttons. Every action has an equivalent
keyboard-focusable button, and all bindings are app-local: they act only while
the Workbench window has focus and are annotations only, never input sent to NMS.

When no selector declares `primary = true`, the first required observation of
kind `observation` is the primary; a later declaration can make that choice
explicit without relying on step order.

Grouping modes:

- `none` resolves one matching record. Use it for a marker, a snapshot
  completion, or a particular store record.
- `marker-interval` resolves the ordered matching records after the latest
  marker, or after a selected marker. Use it for the records produced by one
  F8-bounded action, such as take-trace calls or reach-watch samples.
- `field` groups matching records by the scalar at `group_pointer`. Use it for
  repeated identities such as an `entry_points` one-second `window`, a
  candidate hook, or a ship inventory array index.

A selector match is an observation filter, not proof that the planned game
action happened. Expected values, actual user entries, and log-derived values
stay distinct in the Run_Record.

## Steps, phases, and order

Every `[[steps]]` entry requires these keys:

| Key | Meaning |
|-----|---------|
| `id` | Non-empty stable step id, unique in the definition. Keep it stable across revisions so old Run_Records remain understandable. |
| `order` | Unique unsigned integer. Steps must be listed in ascending order; leave gaps such as 10, 20, 100, 900 for later insertion. |
| `phase` | `preflight`, `procedure`, `persistence-save`, `persistence-reload`, `persistence-dump`, or `persistence-compare`. |
| `title` | Non-empty short title. |
| `instruction` | Non-empty full instruction. State the user-only and observe-only action explicitly. |
| `next_action` | Non-empty action the tester takes after this step. |
| `source` | Non-empty anchor into the authoritative procedure. |

Optional step keys:

| Key | Default | Meaning |
|-----|---------|---------|
| `expected` | `[]` | Human-readable expected observations. These are expectations, not evidence. |
| `required_markers` | `0` | Number of Marker records required for this step. |
| `observations` | `[]` | Selector-based Probe_Snapshot requirements; see below. |
| `fields` | `[]` | Declared values; see below. |
| `screenshots` | `[]` | Screenshot prompts; see below. |
| `cross_checks` | `[]` | Cross_Check prompts; see below. |
| `allow_not_covered` | `false` | Permits an explicit, reasoned not-covered gap; see below. |

### Observations and required evidence

An observation expectation names a defined selector and a required count:

```toml
[[steps.observations]]
selector = "snapshot"
min_count = 1
expected_id = 3
```

`min_count` is required. `min_count = 0` makes the expectation optional.
`expected_id` is optional and, when present, must be a literal scalar. For a
`marker-interval` or `field` selector, the count is over matching records, not
over F8 markers.

Evidence readiness is derived from the declarations, independently of the
user's completion status:

- `required_markers` greater than zero requires that many Marker records.
- Observations with `min_count > 0` are required; `min_count = 0` is optional.
- Fields with `required = true` are required, regardless of source.
- Screenshots with `required = true` are required.
- Cross_Checks with `required_reference = true` require an
  Observation_Reference.

Navigation or a matching-looking log record never completes a step. The user
explicitly navigates and marks completion; edits reopen the prior status with
revision history.

## Fields and provenance

A `[[steps.fields]]` entry declares one value and where it may come from:

```toml
[[steps.fields]]
id = "exosuit.columns"
label = "Visible exosuit columns"
type = "integer"
required = true
source = "user"
unit = "slots"
min = 1
max = 20
help = "Read the visible column count from the game UI."
```

| Key | Required | Meaning |
|-----|----------|---------|
| `id` | yes | Non-empty field id, unique within the step. |
| `label` | yes | Non-empty UI label. |
| `type` | yes | `string`, `text`, `integer`, `number`, `boolean`, `enum`, or `timestamp`. |
| `required` | yes | Whether the field participates in evidence readiness. |
| `source` | yes | `user`, `metadata`, or `log`; the provenance rules are below. |
| `help` | yes | Help text shown with the field. |
| `unit` | no | Unit display text. A declared non-empty unit is checked exactly; a field with no unit rejects a supplied unit. |
| `allowed` | conditional | Unique values. Required and non-empty for `enum`. |
| `min` / `max` | no | Inclusive finite bounds, allowed only for `integer` and `number`; `min` must not exceed `max`. |
| `metadata_pointer` | conditional | Required for `source = "metadata"`; forbidden for the other sources. |
| `selector` | conditional | Required for `source = "log"` and must name a defined selector; forbidden for the other sources. |
| `value_pointer` | conditional | Required for `source = "log"`; forbidden for the other sources. |

`timestamp` values must be RFC 3339. `string` is short text, `text` is
multi-line text, `boolean` is true/false, and `enum` restricts a value to
`allowed`. Invalid entered text is retained with the validation error so the
user can correct it.

Provenance is strict:

- `source = "user"` is a value the user enters or explicitly confirms. It is
  the only source for a game UI observation. It cannot declare
  `metadata_pointer`, `selector`, or `value_pointer`, and it is never
  auto-populated from metadata, the log, a previous step, or a screenshot.
- `source = "metadata"` derives a value from `session.json` through
  `metadata_pointer`, such as `/session_id`, `/game_build`, `/nmspy`,
  `/pymhf`, `/build_mismatch`, `/started_at`, or `/backup_dir`. It is source
  data, not a user-confirmed UI value. `backup_dir` is displayed only; the
  Workbench never opens it.
- `source = "log"` derives a value from the selected Session_Log observation
  through `value_pointer`. It remains a probe observation with its
  Observation_Reference and `layout_unverified` state. Do not copy it into a
  `user` field. Use separate user and log fields when both sides of a
  comparison are needed.

### Pipeline and checker sources (schema 2)

Schema 2 adds two derived sources. Neither is user-entered, and each keeps its
provenance visible in the editor.

- `source = "pipeline"` takes its value from the recorded evidence of one
  Pipeline_Step. Declare `pipeline_step` with that step's identifier and
  `value_pointer` with an RFC 6901 pointer into the step's recorded Attempt
  evidence. The identifiers are `probe-selection`, `preflight`, `check`,
  `test-probes`, `dry-run`, `build-mismatch-confirm`, `real-run`,
  `run-record-create`, `game-launch`, and `attach`.
- `source = "checker"` takes its value from the latest current Checker_Result.
  Declare `value_pointer` with an RFC 6901 pointer into that result. A result
  whose Session_Log has changed since it ran is stale, and a stale value is not
  current evidence.

```toml
[[steps.fields]]
id = "check.outcome"
label = "./dev check outcome"
type = "enum"
required = true
source = "pipeline"
pipeline_step = "check"
value_pointer = "/outcome"
allowed = ["passed", "failed", "timed-out", "cancelled", "launch-error"]
help = "Derived from the recorded check attempt. Not user-entered."

[[steps.fields]]
id = "checker.valid"
label = "probe-check report valid"
type = "boolean"
required = true
source = "checker"
value_pointer = "/report/valid"
help = "Derived from the latest Checker_Result. Not user-entered."
```

Pipeline and checker values never become `user` values, and they never stand in
for a game UI observation. The parser accepts both sources in schema 2 and
rejects them in schema 1. The editor validates these fields, but it does not yet
read the Pipeline_Evidence or Checker_Result values into them. A required
pipeline or checker field therefore has no value in the editor until that link exists.

## Screenshots

A `[[steps.screenshots]]` prompt belongs to its step and declares the
Observation_Reference association:

```toml
[[steps.screenshots]]
id = "baseline-grid"
prompt = "Capture the exosuit grid and the snapshot number context."
association = "snapshot"
required = false
```

- `id` is unique among the step's screenshot prompts; `prompt` is non-empty.
- `association` must name a defined selector. The imported screenshot is
  associated with that selector's Observation_Reference (a marker selector is
  valid for an F8-boundary screenshot).
- `required` defaults to `false`. A required screenshot counts toward
  readiness; a failed import leaves the requirement unmet and preserves prior
  evidence.
- The user supplies the image through explicit paste, the file picker, or an
  attach from a watched screenshot folder. The Workbench copies it into the run's
  evidence directory and never modifies the original.

## Cross_Checks and user-selected outcomes

A `[[steps.cross_checks]]` prompt joins a user-observed UI value to a
probe-side value:

```toml
[[steps.cross_checks]]
id = "baseline-capacity"
ui_prompt = "Read the exosuit capacity shown by the game UI."
probe_prompt = "Inspect the capacity on the F6 snapshot for the same marker interval."
selector = "snapshot"
value_pointer = "/data/capacity"
required_reference = true
outcomes = ["match", "mismatch", "unresolved", "not-observed"]
```

- `id` is unique among the step's Cross_Checks; both prompts are non-empty.
- `selector` must name a defined selector and `value_pointer` identifies the
  probe value. `required_reference = true` makes the Observation_Reference
  required; the default is `false`.
- `outcomes` must contain exactly the four supported choices, each once:
  `match`, `mismatch`, `unresolved`, `not-observed`.
- The user reads the game UI and selects the outcome. The Workbench never
  infers agreement, auto-fills the UI value, or hides a discrepancy. The
  Run_Record keeps the UI value, probe value/reference, selected outcome,
  discrepancy note, and timestamp.

## Not-covered outcomes

Set `allow_not_covered = true` when a step's starting state or action may be
unavailable. The user must enter a reason, and the step records a not-covered
gap rather than a successful observation. The gap remains visible in the
completion summary; it does not silently satisfy required evidence or turn the
run into a clean pass. Use it for conditional cases such as an unavailable
vehicle, freighter, controller, or required inventory state. Do not use it to
skip a state that was actually observed, and never invent the missing
observation.

## Final persistence ordering

Finish every probe action and all cleanup before the final four phases. No
cleanup, save, item move, or extra probe action belongs after them. The
Workbench renders these phases distinctly and completion enforces their order.

| Phase | Delivered `order` convention | Purpose |
|-------|------------------------------|---------|
| `persistence-save` | 900 | Save only the recorded Test_Save slot; record save time and files. |
| `persistence-reload` | 910 | Leave the loaded state and load that same slot; confirm its marker and expected state. |
| `persistence-dump` | 920 | Capture the post-reload state with the run's read-only dump/snapshot procedure. |
| `persistence-compare` | 930 | Compare the post-reload dump with the pre-save expected state and record pass/fail/unresolved with discrepancies. |

Multiple dump steps are allowed; `picker_scroll.toml` uses orders 920 and 925
for its inventory and picker dumps before the compare step at 930. Use
`docs/testing/probe-sessions.md#common-finish-and-probe-check` or
`docs/testing/checklist-template.md#final-persistence-check` as the source.
The ordered Session_Log is the dump; do not perform another in-game action as a
substitute.

## Version, hash, and old Run_Records

Each loaded file has a `DefinitionId` with four parts:

```text
name + version + schema + sha256
```

`sha256` is lowercase hex SHA-256 over the exact file bytes. Comments,
whitespace, line endings, and formatting all affect it. The hash is not a hash
of only the semantic fields.

Compatibility behavior:

- An exact name/version/schema/hash match resumes the existing Run_Record.
- Any mismatch, including an edited file with an unchanged `version`, means the
  old record is not silently reinterpreted. The Workbench preserves it and
  opens it read-only or in an explicitly migrated mode. Neither schema 1 nor
  schema 2 migrates old Run_Records automatically.
- A new run may start against the new definition and record the superseded run
  id. The old evidence remains available for review under its original
  checklist identity.
- Do not edit a Run_Record, force a version back, or rename a checklist to make
  an old record appear compatible. Keep the old definition available when
  read-only review is needed.

Practical versioning rules:

1. Keep `name` stable for the lifetime of the checklist.
2. Bump `version` for any intentional content change: steps, fields, selectors,
   wording that changes the action, evidence policy, or ordering. Treat every
   byte edit as compatibility-affecting, because the hash changes even for a
   comment-only edit.
3. Use `schema = 1` unless the definition needs a schema 2 source. Then use
   `schema = 2`. A schema change does not migrate old Run_Records automatically.
4. If a correction must preserve an in-progress run, finish and cite that run
   against the old definition before switching to the new version.

## Malformed definitions are rejected whole

Loading is all-or-nothing per file. The Workbench reports the file, definition
name when available, offending field path, and reason, and does not partially
present that definition. Fix the file and rescan; other valid definitions stay
usable.

Common rejection reasons include:

- malformed TOML, non-UTF-8 bytes, an unsupported `schema`, a missing required
  property, or empty required text;
- duplicate step ids or orders, steps listed out of ascending order, duplicate
  field ids, duplicate selector/context/match ids, or duplicate prompt ids
  within their prompt kind;
- an unknown selector reference;
- invalid JSON Pointers, invalid `matches`, unsupported record kinds,
  `group = "field"` without `group_pointer`, or `group_pointer` on another
  group mode;
- invalid field source/pointer combinations, an `enum` without `allowed`,
  `min`/`max` on a non-numeric field, non-finite or reversed bounds;
- Cross_Checks that omit one of the four outcomes, repeat one, or name an
  unsupported outcome;
- a `pipeline` or `checker` field source in a schema 1 definition, a `pipeline`
  source without `pipeline_step`, or `pipeline_step` on any other source.

## Adding a future Probe without code changes

1. Make sure the Probe writes ordinary Session_Log records with stable `kind`
   values and JSON-pointer-addressable data. The Workbench reads those records;
   it cannot add Probe behavior or infer a UI value.
2. Add the authoritative procedure section to
   `docs/testing/probe-sessions.md`, including safety, pre-flight, marker
   protocol, Cross_Checks, `probe-check`, and final persistence requirements.
3. Add `docs/testing/checklists/<probe>.toml` with `schema = 1`, a stable
   `name`, `version = 1`, `title`, `probes = ["<probe>"]`, and the new source
   anchor.
4. Define selectors for the F8 marker and the Probe's observations. Prefer
   narrow `matches`, use `marker-interval` for one-action windows, and use
   `field` only when a grouping pointer exists.
5. Add pre-flight, starting-state, procedure, and final persistence steps.
   Declare every game UI value as `source = "user"`; use `metadata` and `log`
   only for their actual sources. Add required/optional evidence,
   screenshots, Cross_Checks, and `allow_not_covered` where a real case may be
   unavailable.
6. Load or rescan the checklist directory and confirm the new definition
   appears for a session that loads that Probe. Exercise step navigation,
   marker/snapshot annotation, fields, screenshots, Cross_Checks, and a
   Run_Record. No rendering, navigation, logging, screenshot, or annotation
   branch should need to change.

The following minimal definition is valid schema 1. It demonstrates all three
field sources, an optional screenshot, a Cross_Check, and the four final
persistence phases. Replace the example source anchor with the real
future-Probe procedure section.

```toml
schema = 1
name = "future_probe"
version = 1
title = "Future probe"
probes = ["future_probe"]
source = "docs/testing/probe-sessions.md#future-probe"

[selectors.marker]
label = "F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.snapshot]
label = "Future probe snapshot"
kind = "observation"
probe = "future_probe"
group = "none"
id_pointer = "/data/snapshot"
context_pointers = ["/data/snapshot", "/data/count"]

[[selectors.snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[[steps]]
id = "preflight-test-save"
order = 10
phase = "preflight"
title = "Identify the Test_Save and verified backup"
instruction = "Follow test-save.md, identify the dedicated slot, and record the verified pre-session backup."
next_action = "Record the slot mapping and backup, or stop before launching the game."
source = "docs/testing/test-save.md#2-back-up-before-every-test-session"

[[steps.fields]]
id = "session.game-build"
label = "Game_Build"
type = "string"
required = true
source = "metadata"
metadata_pointer = "/game_build"
help = "The build recorded in session.json, not a user-confirmed UI value."

[[steps]]
id = "capture-baseline"
order = 100
phase = "procedure"
title = "Capture the baseline"
instruction = "Press F8, perform the future probe's snapshot action, then enter the visible UI count."
next_action = "Annotate the marker and snapshot, enter the UI value, and complete the Cross_Check."
expected = ["One F8 marker", "One snapshot-complete record"]
required_markers = 1
source = "docs/testing/probe-sessions.md#future-probe"
allow_not_covered = true

[[steps.observations]]
selector = "snapshot"
min_count = 1

[[steps.fields]]
id = "ui.visible-count"
label = "Visible count"
type = "integer"
required = true
source = "user"
unit = "items"
min = 0
help = "Read this from the game UI; never copy it from the probe record."

[[steps.fields]]
id = "probe.count"
label = "Probe count"
type = "integer"
required = false
source = "log"
selector = "snapshot"
value_pointer = "/data/count"
help = "The probe-side observation for the same snapshot."

[[steps.screenshots]]
id = "baseline-ui"
prompt = "Capture the game UI and the snapshot context."
association = "snapshot"
required = false

[[steps.cross_checks]]
id = "baseline-count"
ui_prompt = "Read the visible count shown by the game UI."
probe_prompt = "Inspect /data/count on the selected snapshot."
selector = "snapshot"
value_pointer = "/data/count"
required_reference = true
outcomes = ["match", "mismatch", "unresolved", "not-observed"]

[[steps]]
id = "persistence-save"
order = 900
phase = "persistence-save"
title = "Save the Test_Save"
instruction = "Finish all cleanup, then save only the recorded Test_Save slot."
next_action = "Record the save time and the updated save/manifest pair."
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps]]
id = "persistence-reload"
order = 910
phase = "persistence-reload"
title = "Reload the same Test_Save"
instruction = "Load the same recorded slot and confirm its marker and expected state."
next_action = "Confirm the slot before taking the post-reload snapshot."
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps]]
id = "persistence-dump"
order = 920
phase = "persistence-dump"
title = "Dump the post-reload state"
instruction = "With the reloaded world stable, press F8 and capture one post-reload snapshot."
next_action = "Record the post-reload Observation_Reference."
source = "docs/testing/checklist-template.md#final-persistence-check"
required_markers = 1

[[steps.observations]]
selector = "snapshot"
min_count = 1

[[steps]]
id = "persistence-compare"
order = 930
phase = "persistence-compare"
title = "Compare with the pre-save expected state"
instruction = "Compare the post-reload snapshot with the baseline and record every difference."
next_action = "Record pass, fail, or unresolved; do not perform cleanup afterwards."
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps.cross_checks]]
id = "persistence-count"
ui_prompt = "Read the post-reload visible count from the game UI."
probe_prompt = "Inspect /data/count on the post-reload snapshot."
selector = "snapshot"
value_pointer = "/data/count"
required_reference = true
outcomes = ["match", "mismatch", "unresolved", "not-observed"]
```
