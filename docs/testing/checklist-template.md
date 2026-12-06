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
