# Probe session scripts

Manual procedures for the six observe-only diagnosis probes. Each procedure produces
one `Session_Log` under `probes/output/<session-id>/` and a completed test-run record.
The logs supply the runtime evidence for the diagnosis notes; they are not automated
tests.

## Safety and scope

- Every session is a **User_Step on the backed-up Test_Save**. The agent may run
  `probe-run -DryRun`, but must not run the non-dry-run command, launch pyMHF, or
  start No Man's Sky. A user's explicit click in the Probe Workbench counts as the
  user action for that step. Without the Workbench, the user runs the printed
  `USER STEP:` command in a terminal. See
  [ADR-0011](../design/ADR-0011-probe-workbench-allowlisted-launches.md).
- Use only the dedicated, backed-up slot established by
  [test-save.md](test-save.md). Never load or change another slot. Normal in-game
  actions in these scripts can change the Test_Save; they are still user actions,
  not probe writes.
- Probes only read game state and install the reviewed observe-only hooks. They do
  not call game functions, write game memory, move an item for the player, or write
  to the game installation or saves. Do not add a mod, command, macro, cheat, or
  memory edit to make an action easier.
- Run one probe per session so its markers and records have one unambiguous meaning.
  The runner refuses NMS.rs loaders, ASI loaders, and `winhttp.dll` conflicts; do not
  bypass that gate. NMS.rs must stay absent while pyMHF is running.
- Copy [checklist-template.md](checklist-template.md) for every session. Its Run
  record, Pre-flight, Procedure, and final persistence check are part of this guide.
  Add the session directory, marker table, `probe-check` result, and Cross_Check
  comparisons described below.

## Primary path: the Probe Workbench pipeline

The Probe Workbench is the primary path. Start it with the `workbench` task from
the repository root:

```bash
./dev workbench
```

`./dev companion` is an alias of the same task. The Workbench binary needs neither
Python nor `probes/.venv/`. The `test-probes` step and the Game_Launch use the
virtual environment that the runner reports.

The pipeline runs these steps in order. Each step starts only when the user
activates its action control, and a failed step stops the pipeline until a new
attempt of that step passes:

1. Probe selection. One Probe belongs to one Pipeline_Record.
2. Pre-flight acknowledgment. The user confirms that NMS is closed, that the
   dedicated Test_Save is identified, and that only that slot will be loaded. The
   confirmation text and time are recorded.
3. `./dev check`.
4. `./dev test-probes`.
5. Dry-run `probe-run`.
6. Build_Mismatch confirmation, only when the dry run reports `build-mismatch`.
7. Real `probe-run`, after a confirmation that names the backup and the session
   directory it creates.
8. Run_Record creation, from the runner's machine-readable result.
9. Game_Launch, started by a click.
10. Session attachment.

The Workbench never stops NMS or pyMHF. It detects Session_End when the close
record is read, or when the pyMHF process has exited and the Session_Log has had
no new bytes for 5 seconds. It then runs `probe-check` on the Session_Log without
a further click.

The manual steps below are the same procedure run by hand, with the same gates
and evidence. Use them when the Workbench is not available.

## Common pre-flight

Complete these steps before every probe-specific script. The Workbench runs the
same steps through its pipeline; this list is the manual path.

1. Follow [test-save.md](test-save.md): establish the dedicated slot, identify its
   marker and automatic/manual file pairs, and keep a verified known-good backup.
   Record the account folder and slot mapping in the checklist.
2. Close NMS. Run the automated checks from the repository root:

   ```bash
   ./dev check
   ./dev test-probes
   ```

   Both must pass. Resolve a relevant doctor failure or loader conflict before
   continuing. `probe-run` repeats the doctor and signature gates immediately
   before the session.
3. Record the starting state required by the selected probe. Prepare it through
   normal play in the Test_Save only. Do not start with a missing required state
   and then treat an absent observation as proof that the game did not call a
   function.
4. Run the probe's `-DryRun` command shown in its section. The dry run runs the
   preconditions without the save backup, writes no session directory or stubs,
   and does not start the game. Continue only when it prints the plan and ends
   `DONE rc=0`.
5. For the real session, run the same command without `-DryRun`. The runner then
   performs the doctor and signature checks, rejects a running `NMS.exe`, verifies
   the probe name, runs `backup-saves`, and creates the session directory and
   stubs. Continue only when the backup succeeds and the output prints:

   - the verified backup directory;
   - `probes/output/<session-id>/`;
   - the Test_Save marker reminder;
   - the Build_Mismatch state; and
   - the exact `USER STEP:` pyMHF command, ending `DONE rc=0`.

   Record the backup and session directories. The runner's successful backup is
   the immediate pre-session backup required by the checklist. If any gate fails,
   stop; do not reuse a directory from an earlier attempt.
6. The user, not the agent, starts pyMHF. In the Workbench that is the Start
   Game_Launch click, which starts the runner's command. Without the Workbench, the
   user runs the printed pyMHF command exactly as printed. Do not replace it with a
   hand-built mod path or add another mod folder. The runner sets
   `interactive_console = false` in the session's `mods/pymhf.toml`, so pyMHF does
   not open an in-game Python prompt. Keep the pyMHF console window open for the
   whole session: closing it ends pyMHF, and pyMHF then closes NMS. Closing the
   Workbench does not stop the game.

### Attaching the Workbench to the session

After step 5 creates the Session_Directory, the Workbench attaches to it. After a
passed real `probe-run` in the pipeline, it attaches on its own. On the manual
path, the runner's optional hint `./dev companion -Session <session-id>` opens the
Workbench, because `companion` is an alias of `workbench`. The hint does not
launch the Workbench. The Workbench does not start or control NMS, pyMHF, a Probe,
or the runner, except through the pipeline steps that the user clicks. The
Markdown procedure and [checklist template](checklist-template.md) remain
authoritative.

1. Select the compatible data-driven checklist from
   [docs/testing/checklists/](checklists/README.md) and follow its current-step
   guidance. The Workbench reads `session.json`, `session.jsonl`, and the
   checklist definition. Log activity and navigation do not complete a step.
2. Perform F8/F6/F7 in the game exactly as the Probe script requires. Alt+Tab to
   the Workbench to use its app-local annotation keys or equivalent buttons, then
   confirm the refreshed Marker or Probe_Snapshot reference. These keys work only
   while the Workbench has focus, and annotation sends no input to NMS. A record
   the game already wrote registers to the current step when exactly one target
   fits. Any other record waits in the pending list until you assign it.
3. Paste a screenshot, choose one through the file picker, or attach a new image
   from a watched screenshot folder. Associate it with the current step and an
   existing Marker or Probe_Snapshot reference, and enter the user-observed UI
   values and Cross_Check outcomes. The Workbench never captures the screen or a
   game window, reads the clipboard only after an explicit paste, and never
   modifies an original image.
4. Each committed annotation, screenshot, and completion change is saved to
   `probes/output/<session-id>/companion/<run-id>/run-record.json`. Imported
   screenshots go to that run's `screenshots/` directory, and the Pipeline_Record
   and its Attempt output go to its `pipeline/` directory. Resume the same run
   after a restart rather than creating duplicate evidence.
5. At Session_End the Workbench runs `probe-check` and records a Checker_Result
   with its trigger, arguments, output, exit code, and the Session_Log length and
   SHA-256 at the start of the run. A later change to the log marks that result
   stale. The command is the one in
   [Common finish and `probe-check`](#common-finish-and-probe-check).

The Workbench writes only under the Run_Directory (the Run_Record, `pipeline/`, and
`screenshots/`) and its state directory `.iss/workbench/` in the repository. It
does not modify `session.json`, `session.jsonl`, Probe source, or checklist
definitions, and it never writes to the game installation, saves,
`%USERPROFILE%\NMS-Save-Backups`, or a metadata-supplied backup directory.

Run_Record and Checker_Result evidence do not replace this procedure, the Test_Save
and backup safeguards, or the review of `probe-check` output. Neither creates or
promotes a Fact_Entry or assigns a Confirmed, Inferred, or Unknown
Confidence_Tag. The existing evidence review, Cross_Check, and Build_Mismatch
rules still apply.

### Build_Mismatch opt-in

The runner stops when the installed `nmspy` version does not match the numeric
Game_Build unless the user explicitly supplies `-AllowBuildMismatch`. Use the
same opt-in for the dry run and the real session, for example:

```bash
./dev probe-run -Probes inventory_layout -AllowBuildMismatch -DryRun
./dev probe-run -Probes inventory_layout -AllowBuildMismatch
```

Omit the flag when the versions match. In the Workbench, the dry run is offered
with `-AllowBuildMismatch` only after an explicit Build_Mismatch confirmation. The
Workbench records that confirmation's text, Game_Build, nmspy version, and time,
and its real run uses the same value as the latest passed dry run.

The opt-in does **not** bypass the
per-hook signature checks: every installed hook must still resolve uniquely,
have a valid target, and use the same pattern as `nmspy`. Records read through
`nmspy` layouts carry `layout_unverified` during a mismatch. A Fact_Entry whose
only evidence is the mismatched session stays **Inferred** unless independent
evidence, such as the on-screen comparison or a static scan result, supports the
value. Never treat the flag as proof that the layouts match.

## Marker and hotkey protocol

| Key | Available in | Meaning |
|-----|--------------|---------|
| `F8` | every probe | Write the next marker number. `reach_watch` also forces a location sample. |
| `F6` | `inventory_layout` | Take one complete inventory/player-state snapshot. |
| `F7` | `item_names` | Take one store/definition snapshot using text pairs observed so far. |

Use F8 as a boundary, not as a substitute for the on-screen record:

1. Before each scripted action, press F8 once. Write its number, UTC time if
   visible, current location/UI, and the planned action in the checklist.
2. Perform only that action. Wait about two seconds after it so hook records and
   location samples fall clearly inside the marker interval.
3. Press F8 again before the next action and record the resulting UI state. The
   interval between marker *N* and marker *N+1* is the evidence window for the
   action labelled *N*.
4. For F6/F7, press F8 first, record the marker, then press F6/F7 once. Wait for
   the snapshot to finish before changing the UI.

Some records embed the current marker. Others do not: `inventory_layout`
snapshots use their own snapshot number, `take_trace` uses ordered `seq` values
and call ids, and `entry_points` uses one-second windows. Correlate those with
the written marker table by sequence and timestamp; do not assume a marker is
stored in every record. A marker shows ordering, not which game function ran.

Use this table in the run record:

```text
Marker | Time | Probe snapshot/window | Location and open UI | Planned action
-------+------+-----------------------+----------------------+---------------
       |      |                       |                      |
```

For the Cross_Check, record the value the game UI shows and the value in the
session record for the same marker interval. A useful form is:

```text
Cross_Check: <game UI label/state and value>; <probe record and value>
             (<marker>, <snapshot/call/window>).
```

For layout facts, this comparison is required before the Fact_Entry can be
Confirmed. If the values disagree, keep both values and the discrepancy; do not
select the probe value just because it has more digits.

## Common finish and `probe-check`

1. Finish every probe action and any required cleanup before the checklist's
   final persistence section.
2. Perform the checklist's final **save → reload → dump → compare** sequence in
   the same Test_Save slot. Each script below names its final dump and comparison.
   Never add cleanup after those four steps.
3. Exit NMS through its normal quit action and wait for the pyMHF process to
   exit. The session writer closes the log at process exit. Do not delete or edit
   the log, even if the session failed.
4. Run the Probe_Output_Checker on the actual session log:

   ```bash
   ./dev probe-check "probes/output/<session-id>/session.jsonl"
   ```

   Replace `<session-id>` with the directory printed by the real run. The input
   is `session.jsonl`, not the runner's `session.json`. In the Workbench, this
   check runs by itself at Session_End, or when a closed session is attached, and
   the Run probe-check button reruns it. Type the command yourself only on the
   manual path.
5. Continue only with exit status 0. Review counts by probe and record kind,
   errors, anomalies, layout-unverified records, skipped hooks, dropped records,
   and the closing record. A skipped hook is not an observation. A truncated log,
   malformed record, or out-of-order sequence is not complete evidence.
6. Attach the checker output and the completed checklist to the session record.
   When writing a `Method: probe` Fact_Entry, cite
   `probes/output/<session-id>/session.jsonl`, the header's Game_Build, and its
   `nmspy` version, together with the marker and Cross_Check comparisons.

---

## 1. `inventory_layout`

**Answers:** Requirement 12, DQ-01 through DQ-07: inventory-array locations and
strides, store/element/special-slot layouts, valid-slot bits, inventory indices,
stack-size groups, empty slots, and the loaded/consistent player-state signal.

**Additional starting state:** the Test_Save has an accessible base storage
container, a multi-tool, a ship, a vehicle/exocraft, and a freighter. The exosuit
general inventory contains a known substance stack and a known product stack,
with at least one empty valid slot. Exosuit technology contains a known installed
technology. Exosuit cargo contains a different known stack. Record the item
names, visible grid positions, stack amounts, and maximum amounts shown by the
UI.

**Dry run:**

```bash
./dev probe-run -Probes inventory_layout -DryRun
```

Add `-AllowBuildMismatch` only under the opt-in rule above. Complete the common
pre-flight, start the real session, and use the printed user command.

### In-game script

1. At the main menu, before loading a save, press **F8**, then **F6**. Record this
   as the no-loaded-player snapshot. Then press **F8**, load only the recorded
   Test_Save slot, confirm its marker, and wait for the world and inventory UI to
   be fully stable. Press **F8**, then **F6** for the stable-world baseline.
2. On foot, open the exosuit general inventory. Without moving items, record the
   visible columns, rows, usable slots, blocked/empty slots, and each known item's
   grid coordinate, amount, and maximum. Press **F8**, then **F6**.
3. Open exosuit technology. Record valid, invalid, and special-looking slots and
   the known technology's coordinate and charge/amount. Press **F8**, then **F6**.
4. Open exosuit cargo and record its dimensions and item coordinates/amounts.
   Press **F8**, then **F6**.
5. Display the equipped multi-tool's inventory/technology state. Record the same
   visible fields, press **F8**, then **F6**.
6. Enter the ship, open its inventory and cargo/technology views, and record the
   active ship's visible capacity and item positions. Press **F8**, then **F6**.
7. Enter the vehicle/exocraft, display its inventory if the game provides one,
   and record the visible state. Press **F8**, then **F6**.
8. Board the freighter, open the freighter inventory, and record its visible
   state and role. Press **F8**, then **F6**.
9. Return to the test base, open the prepared storage container, and record its
   in-game name, visible capacity, contents, and any special slots. Press **F8**,
   then **F6**. This snapshot still covers all arrays; the open UI supplies the
   comparison for the container's candidate `mInventories` index.
10. Before the final persistence check, return the character to the recorded safe
    base position and leave the inventories in the intended final state. Save in
    the Test_Save slot, reload that same slot, and confirm the marker. Once stable,
    press **F8**, then **F6** for the post-reload dump. Compare the post-reload UI
    with the pre-save expected state and the new snapshot with the earlier stable
    snapshots. Record any changed array, capacity, item amount, or slot state.

### Cross_Check for this probe

For each relevant marker/snapshot pair, compare:

- `mInventories` index and array name with the open game UI's exosuit general,
  technology, cargo, multi-tool, freighter, or storage-container role;
- `width`, `height`, `capacity`, `valid_count`, and `valid` coordinates with the
  visible grid dimensions and usable/blocked cells;
- each element's `id`, `type`, `x`/`y`, `amount`, and `max_amount` with the UI
  item's identity, category, grid position, and stack display;
- `stack_size_group` and the observed maximum with the UI's displayed stack limit;
- `special_slots` and empty-element representation with empty, invalid, and
  special cells in the technology/inventory grids;
- the main-menu, loading/stable-world, and post-reload `player-state` records with
  whether the UI was actually loaded and consistent.

Use the snapshot number and store `array`/`array_index` in the Cross_Check text.
For example, the prose must identify the exact UI grid that showed the capacity
and the exact F6 record that returned `capacity`; it must not cite only a marker.

After the game exits, run:

```bash
./dev probe-check "probes/output/<session-id>/session.jsonl"
```

---

## 2. `reach_watch`

**Answers:** Requirement 13, DQ-08 through DQ-12: the game-produced accessible
container list, base/freighter/ship transitions, listed versus merely loaded
containers, thread/cadence, and the unresolved range, line-of-sight, wall/floor,
and area-rule questions.

**Additional starting state:** the Test_Save has a base with at least two storage
containers, a ship, and a freighter. The character starts inside that base. From
the base you can reach the exterior boundary, another floor, and a position where
a wall blocks direct sight to the containers. Record the base/container layout
and the freighter route. A preceding `inventory_layout` session is useful for
distinguishing loaded container inventories from the game's accessible list.

**Dry run:**

```bash
./dev probe-run -Probes reach_watch -DryRun
```

Add `-AllowBuildMismatch` only under the opt-in rule. Complete the common
pre-flight and start the real session through the printed user command.

A **list sample** means: press **F8**, open the game's build/crafting UI that
checks storage ingredients, leave it open for two seconds, close it, and record
the containers the UI offers plus the location and marker. The hooks observe
lists the game produces; opening this UI is the trigger. If a particular ship,
vehicle, or freighter state offers no such UI, press F8 and wait three seconds
there anyway, then record that no list-producing UI was available. Do not invent
a list sample for that state.

### In-game script

1. Stand inside the base near the containers with a clear route to the boundary.
   Take a list sample and record the accessible containers shown by the game.
2. Move to another floor of the same base and take a list sample. Record floor
   and wall positions relative to the containers.
3. Return near the original containers, press **F8** immediately before crossing
   the base boundary, and walk slowly outside. Take a list sample just outside
   the boundary. Record the boundary indication and visible container route.
4. Outside, take one sample with a wall between the player and the containers and
   another at a similar distance with clear line of sight. Record both positions
   and what was visible; do not estimate a numeric range yet.
5. Press **F8** before re-entering the base, cross the boundary, and take another
   list sample. Repeat the inside/outside pair once so the transition is not a
   single ambiguous observation.
6. Travel to the freighter by the normal game route. Press **F8** before docking
   or boarding, enter the freighter, wait three seconds, and take a list sample
   if the UI is available. Press **F8** before leaving, exit, and take the
   exterior sample.
7. Return to the base ship. Press **F8** before entering, sit in the pilot seat,
   wait three seconds, and attempt the same list sample. Press **F8** before
   leaving the ship and take the outside sample.
8. Stand still in the base for 60 seconds to establish list-call cadence, then
   spend 60 seconds in ordinary movement and inventory/build-menu use. Press F8
   at the start of each interval and record when the UI opens or the location
   changes.
9. Return to the recorded safe base position before the final persistence check.
   Save and reload the same Test_Save slot. Once stable, press **F8** and take one
   final list sample. Compare its location and accessible containers with the
   matching pre-save sample, not merely with the immediately preceding state.

### Cross_Check for this probe

At every marker interval compare:

- the game's displayed accessible/craftable-from-storage container set with the
  records' `listed_count`, `container_kinds`, and `storage_container_kinds`;
- the recorded environment `location_name`/`transition_bucket`, player location,
  and timestamps with the actual base interior/exterior, floor, freighter, ship,
  and movement state;
- list call frequency and `thread_id`/`game_thread_id` with the 60-second quiet
  and active intervals;
- a container that the normal UI or a separate `inventory_layout` record shows
  is loaded but the game's accessible list omits, when such a case occurs.

For DQ-11, keep separate notes for numeric range, line of sight, wall/floor
semantics, freighter range, and complete area rule. Record exactly which
positions were tried. If the samples do not establish one of those aspects, the
corresponding Fact_Entry remains **Unknown**; a changed list at one doorway does
not establish a radius or a general wall rule.

After the game exits, run:

```bash
./dev probe-check "probes/output/<session-id>/session.jsonl"
```

---

## 3. `take_trace`

**Answers:** Requirement 14, DQ-13 through DQ-17: the native storage-to-exosuit
call sequence, Add/Remove behavior, source/destination amounts, partial and
full-stack moves, full-inventory behavior, and NMS.rs ownership. This session
never calls a take or transfer function from ISS.

**Additional starting state:** prepare three source cases in the same accessible
storage container and the Test_Save exosuit general inventory. Use normal play
only; do not spawn or duplicate items.

- **Partial case:** a source stack with amount greater than 1 and an exosuit with
  an empty valid destination slot.
- **Stack-fill case:** a source stack of item A and a destination stack of A whose
  current amount is below its maximum. The source amount must be greater than
  the destination's free space so taking all fills the destination to its maximum.
- **Full-inventory case:** a different source item B and an exosuit general
  inventory with every valid slot occupied and no available B stack space.

Record item names, source slot coordinates, destination slot coordinates, and
all amounts/maxima before starting. If any case cannot be prepared, mark that
requirement as not covered and obtain the missing case in a later session; do
not report it as tested.

**Dry run:**

```bash
./dev probe-run -Probes take_trace -DryRun
```

Add `-AllowBuildMismatch` only under the opt-in rule. Complete the common
pre-flight and start the real session through the printed user command.

### In-game script

1. Open the storage container and the exosuit inventory side by side in the
   game's normal transfer UI. Confirm the partial-case source and destination.
   Record both amounts immediately before the action.
2. Press **F8**. Use the game's split/take-amount control to move exactly **1**
   from the partial source stack into the empty exosuit slot. Do not perform a
   second transfer. Wait two seconds, press **F8**, and record source and
   destination amounts after the move.
3. Set up the stack-fill view without moving anything else. Record source A,
   destination A, and the destination maximum. Press **F8**, then use the game's
   normal **take all** action on source A. Wait two seconds, press **F8**, and
   record that the destination reached its maximum and how much remained in the
   source.
4. Set up the full-inventory case with source B. Record every occupied exosuit
   slot and the source amount. Press **F8**, then attempt the normal take/transfer
   of B into the full exosuit. Record any UI refusal or failure animation. Wait
   two seconds, press **F8**, and compare the source and every destination stack
   with the before record.
5. Do not repeat an action just to make the trace look symmetrical. If the game
   rejects a take before it calls a hooked function, record that outcome; an
   empty trace for that marker interval is evidence about the UI path, not a
   probe failure.
6. Leave the Test_Save in its intended state. For the final persistence check,
   save and reload the same slot, confirm the marker, and reopen the container
   and exosuit UI. Press **F8**, record the post-reload amounts, and compare them
   with the expected post-take values from steps 2 to 4. The ordered session log
   around the markers is the dump; do not perform another item move as a dump.

### Cross_Check for this probe

For each marker interval compare:

- the source and destination item names and UI slot coordinates with the trace's
  `source_slot`, `source_store`, `destination_store`, `store` identities, and
  `result_index`;
- the UI amounts before/after with `amount_before`/`amount_after`,
  `destination_amount_before`/`destination_amount_after`, and the item `amount`
  fields in `store_before`/`store_after`;
- the UI maximum and the stack-fill result with `max_amount` and the destination
  slot after the take;
- the full-inventory UI outcome with whether any Add, Remove,
  `InventoryTakeKind`, or `QuickTransferToTarget` record appears between the
  markers, including any partial move or unchanged state;
- the ordered function sequence with the single UI action that produced it.

The trace does not carry F8 on each record. Use `seq`, call ids, and marker order
to assign calls to an action. Later notes must also join these function names to
the static Scan_Report for NMS.rs ownership; do not infer ownership from the
runtime trace alone.

After the game exits, run:

```bash
./dev probe-check "probes/output/<session-id>/session.jsonl"
```

---

## 4. `picker_scroll`

**Answers:** Requirement 15, DQ-18 through DQ-21: the picker popup's `i32` at
`popup + 0x14D18`, the separate `lfScrollOffset` argument to
`cGcFrontendPageFunctions::DoInventorySlots`, mouse-wheel and controller paths,
and NMS.rs ownership.

**Additional starting state:** the exosuit general inventory has enough stacks
to require at least two pages of scrolling. A refiner or crafting-station item
picker has more entries than fit in its visible list. A controller is connected
before NMS starts so both input paths can be observed. Record the exact picker
screen used and the inventory page's initial first visible row and selected item.

**Dry run:**

```bash
./dev probe-run -Probes picker_scroll -DryRun
```

Add `-AllowBuildMismatch` only under the opt-in rule. Complete the common
pre-flight and start the real session through the printed user command.

### In-game script

1. Open the exosuit general inventory. Record the first visible item/row, last
   visible item/row, selected item, and whether the picker is closed.
2. Put the pointer over the inventory grid. Press **F8**, move the mouse wheel
   down exactly one notch, and wait one second. Record the first/last visible
   items and selected item. Press **F8**, move the wheel up one notch, and record
   the restored state.
3. Press **F8**, then use the controller direction input to move the selection
   until the inventory page scrolls. Record the input used, selection before and
   after, and first visible row. Press **F8** and scroll back with the controller.
4. Close the inventory, then open the prepared refiner/crafting-station item
   picker. Record its title, first visible card/row, last visible card/row, and
   selected entry.
5. With the pointer over the picker, press **F8**, move the mouse wheel down one
   notch, and wait one second. Record the first visible card/row and selection.
   Press **F8** and move the wheel up one notch; record the change.
6. Press **F8**, then use the controller to move through picker entries until the
   visible window changes. Record the before/after first visible card/row and
   selection. Press **F8** and scroll back with the controller.
7. Switch to a different picker category or page and back without changing an
   item. Press **F8**, then repeat one wheel action. This shows whether the same
   popup state and offset behavior apply after reopening the picker.
8. Close all popups before the final persistence check. Save and reload the same
   Test_Save slot. Reopen the same inventory page and picker, press **F8**, and
   make one wheel movement in each. Compare the post-reload first-visible values
   and direction with the pre-save observations. Do not start a craft or consume
   an item.

### Cross_Check for this probe

- For `event = inventory_slots_scroll`, compare `lf_scroll_offset` and
  `previous` with the inventory page's first visible row/item and direction.
- For `event = popup_scroll`, compare `value` and `previous` with the picker's
  first visible card/row and direction. The record must retain the separate
  identity `offset = 0x14D18`, `type = i32`, and its `source` hook.
- Compare mouse and controller marker intervals separately. An offset change on
  one path does not establish the other path.
- Record which UI was open for every value. Never substitute the picker popup
  value for the inventory page's `lfScrollOffset`, or vice versa.
- Note when no record appears because an offset did not change; the probe only
  writes changed values. Later notes join these observations to the static
  Scan_Report for NMS.rs ownership.

After the game exits, run:

```bash
./dev probe-check "probes/output/<session-id>/session.jsonl"
```

---

## 5. `item_names`

**Answers:** Requirement 16, DQ-22 through DQ-25: item ID/type to definition
table, localized display-name source, category/stack/classification fields, and
storage-container custom-name storage and fallback.

**Additional starting state:** exosuit general contains at least one product and
one substance; exosuit technology contains one technology item; exosuit cargo
contains one additional known item. One base storage container contains known
items and can be renamed through the normal game UI. Record the expected display
name, item category, rarity/classification, stack amount, and maximum shown by
the UI for every known item. F7 reads `mInventories[0]`, `[1]`, `[2]`, and `[12]`;
the open storage container must be cross-checked against index 12 rather than
assuming that a physically chosen container always occupies that index.

**Dry run:**

```bash
./dev probe-run -Probes item_names -DryRun
```

Add `-AllowBuildMismatch` only under the opt-in rule. Complete the common
pre-flight and start the real session through the printed user command.

### In-game script

1. Through the normal storage-container UI, give the prepared container the
   unique custom name `ISS-PROBE-ALPHA`. Record the UI name exactly. Open the
   exosuit general, technology, and cargo views and open each known item's detail
   view so the game itself performs and displays its text lookups.
2. Return to exosuit general. Press **F8**, then **F7**. Record this as snapshot 1.
   Keep the UI open while the snapshot completes.
3. Open the custom-named storage container and display its known item names.
   Press **F8**, then **F7** for snapshot 2. Record whether its UI contents match
   the `storage_container_0` record for `mInventories[12]`.
4. Open exosuit technology and display the technology item's name, category, and
   charge. Press **F8**, then **F7** for snapshot 3.
5. Through the normal UI, remove/reset the container's custom name so the game
   uses its unnamed fallback. Record the exact fallback shown in the UI. Reopen
   the container and display its items, press **F8**, then **F7** for snapshot 4.
6. Set the container name to a second distinct value, `ISS-PROBE-BETA`, through
   the normal UI. Reopen it, press **F8**, then **F7** for snapshot 5. This paired
   custom/default/custom sequence distinguishes stored custom text from the
   fallback instead of relying on one label.
7. Restore the container's intended original name before the final persistence
   check. Save and reload the same Test_Save slot, reopen the exosuit and
   container views, and press **F8**, then **F7** for the post-reload dump.
   Compare the restored UI names and item details with the pre-save record and
   inspect the new `store`, `definition`, and `text-pair` records.

### Cross_Check for this probe

- Match each visible product, substance, or technology to its element `id` and
  `type`, then to the `definition` record's table, `table_index`, `name`,
  `display_name`, `occurrences`, category, rarity, and stack fields. Compare only
  fields the game UI actually exposes; label the rest as not UI-visible.
- Compare the displayed localized name with `text-pair.id` → `text-pair.string`
  and the definition's `name_translation`/`id_translation`. A missing text pair
  means that lookup was not observed, not that the item has no name.
- Compare the container UI title with `store.name`, `custom_name`, and
  `display_name`; for the unnamed state, compare the fallback title with
  `fallback.id` (`BLD_STORAGE_NAME`) and `fallback.string`.
- Record whether the container contents and name actually match
  `mInventories[12]`. If they do not, keep the index mapping as an open question
  rather than attaching the name evidence to a different container.

After the game exits, run:

```bash
./dev probe-check "probes/output/<session-id>/session.jsonl"
```

---

## 6. `entry_points`

**Answers:** Requirement 17, DQ-26 through DQ-29: when each per-frame or
inventory-page candidate runs, on which thread and how often. The session records
aggregate one-second windows; it does not establish signature uniqueness or
NMS.rs ownership by itself.

**Additional starting state:** the Test_Save exosuit general inventory contains
enough differently named items that the game's own sort action visibly changes
their order. Record that order before sorting. The character starts at the test
base. No probe-specific hotkey is needed.

**Dry run:**

```bash
./dev probe-run -Probes entry_points -DryRun
```

Add `-AllowBuildMismatch` only under the opt-in rule. Complete the common
pre-flight and start the real session through the printed user command.

### In-game script

1. At the main menu, press **F8** and leave the menu idle for 60 seconds. Do not
   load another save. Press **F8**, load only the Test_Save slot, wait until the
   world is stable, press **F8**, and stand still for another 60 seconds.
2. Press **F8** and walk/run normally for 60 seconds, including camera movement.
   Press **F8** at the end and return to a safe standing position.
3. Press **F8**, open the exosuit general inventory, and leave it unchanged for
   10 seconds. Press **F8**, switch among general, technology, and cargo tabs for
   20 seconds, then scroll the grid for 10 seconds.
4. Press **F8**, open a non-inventory frontend page such as the galaxy map or
   options, leave it for 10 seconds, and return to the world. Record the exact
   page and transition direction.
5. Reopen exosuit general and record the current item order. Press **F8**, use
   the game's own **Sort** action once, wait five seconds, and record the new
   order. Press **F8** again. Do not use any external sort tool.
6. Press **F8**, then open and close the inventory five times, leaving it open
   for two seconds each time. Finish with the inventory closed.
7. Press **F8**, open the inventory page and leave it idle for 60 seconds. Press
   **F8**, close it, and leave the character idle in the world for 60 seconds.
8. Before the final persistence check, leave the character in the recorded safe
   position. Save and reload the same Test_Save slot, confirm the marker, and
   leave the world stable for 30 seconds. Open the inventory once for 10 seconds
   and close it. Compare the post-reload item order with the saved post-sort
   order and the candidate activity windows with these same UI actions.

### Cross_Check for this probe

The UI has no call counter, so the comparison is between the visible action and
the aggregate records for the same time interval:

- main-menu, world-idle, and movement intervals versus per-frame candidate
  windows for `cGcApplication::Update`, `cTkFSM::Update`, and `cTkClock::Update`;
- inventory-open, tab-switch, and scroll intervals versus
  `cGcFrontendPageFunctions::DoInventorySlots` windows;
- the single game Sort action versus `cGcInventoryStore::Sort` windows and the
  visible order change;
- frontend page transitions versus `cGcFrontendPage::SetPage` and
  `cGcFrontendManager::Activate` windows.

For each candidate, record whether it was called, its count per one-second
window, `thread_id`, and `on_game_thread`. Entry-point observations do not embed
F8; join marker `t` values to `window_start`/`window_end` and sequence order.
Calls only inside the expected UI action are useful evidence, but a skipped or
ineligible hook means that candidate was not observed. Confirm a later ISS
candidate against the static unique-signature and no-overlap evidence as well.

After the game exits, run:

```bash
./dev probe-check "probes/output/<session-id>/session.jsonl"
```
