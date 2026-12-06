# Backed-up test-save procedure

All in-game ISS testing uses a dedicated, backed-up test save. Never experiment
against a save the user cares about. The procedure below protects the whole
saves tree because an account folder can contain more than one game slot.

## Safety boundary

- Treat `%APPDATA%\HelloGames\NMS` and the game installation as read-only by
  default. Before any command that writes, renames, or deletes there, state the
  exact operation and paths and wait for explicit user confirmation. This
  includes restoring a backup, deploying files into the game folder, and
  deleting a reported `winhttp.dll` conflict.
- A normal `./dev backup-saves` reads the saves and writes a new, verified
  backup outside the saves folder and game installation. It is the normal
  backup flow. Any other write under `%USERPROFILE%\NMS-Save-Backups` also
  needs confirmation.
- Do not copy save files by hand as a substitute for the restore script, and
  never restore while No Man's Sky is running.
- Do not bypass the `save-game-guard` hook. Its prompt is a backstop, not a
  substitute for the user's explicit confirmation.
- Never commit a save, manifest, or dump to Git.

## 1. Establish the test save

1. Close No Man's Sky. Run a baseline backup of the current saves, then create
   the test save only after the user has confirmed that the in-game operation
   may write the real saves:

   ```bash
   ./dev backup-saves
   ```

   Continue only when the command exits 0 and reports that every SHA-256 hash
   matched. The backup is a timestamped directory under
   `%USERPROFILE%\NMS-Save-Backups`, with a `backup-manifest.json`; an existing
   backup is never overwritten.

2. Create a separate, disposable in-game save slot reserved for ISS testing.
   Do not overwrite or continue a slot the user cares about. Give it a stable,
   recognisable marker, such as a dedicated test player name, and record that
   marker in the run notes. Use only that slot for manual checks.

3. Use the slot's normal automatic and manual saves while establishing it.
   Let the game finish saving, then exit cleanly. Close the game before the
   next backup.

4. Identify the slot's files using section 3 below, record them, and make a
   fresh backup of the established test save:

   ```bash
   ./dev backup-saves
   ```

   Record the resulting backup directory and the tested slot's relative file
   paths from `backup-manifest.json`. This is the known-good test-save backup.

## 2. Back up before every test session

Run the following from the repository root before launching a manual test:

```bash
./dev backup-saves
```

The script copies the complete saves tree, hashes every source file and copy,
and writes `backup-manifest.json`. Do not start the test unless it exits 0 and
reports matching hashes. Keep the printed backup path with the test record.

The default locations are:

| Purpose | Path |
|---------|------|
| Saves read by the backup | `%APPDATA%\HelloGames\NMS` |
| New timestamped backups | `%USERPROFILE%\NMS-Save-Backups` |

The destination is outside the repository, saves folder, and game folder. The
script refuses unsafe destinations and never overwrites an existing backup.
`-DryRun` reports the plan without writing anything:

```bash
./dev backup-saves -DryRun
```

A backup protects the files as they were at that time. It does not protect
changes made by the game after the backup, so restore a backup only after the
normal pre-restore backup has also succeeded.

## 3. Protected files and slot identification

### Every account folder is protected

Under every `%APPDATA%\HelloGames\NMS\st_*` account folder, protect all of the
following, not only the files for the current slot:

- every `save*.hg` file;
- its matching `mf_save*.hg` manifest (`save2.hg` pairs with
  `mf_save2.hg`, not with `mf_save.hg`);
- `accountdata.hg`; and
- `mf_accountdata.hg`.

The `st_*` folder identifies an account, not a single save slot. Different
accounts can be present, so do not infer that there is only one saves folder.
The backup script's whole-tree copy covers all of them. Do not delete or
rename files to remove an unused slot.

### Community-observed pairing

The file-pairing guidance in this section is community guidance, not an
official Hello Games file-format specification. It can change with a game
update. Confirm the mapping by observation and an in-game load before relying
on it. The community reports used for this procedure describe a game slot as
two save states, each with a matching `mf_` manifest:

| Pair | Automatic restore-point files | Manual-save files |
|------|-------------------------------|-------------------|
| First | `save.hg`, `mf_save.hg` | `save2.hg`, `mf_save2.hg` |
| Second | `save3.hg`, `mf_save3.hg` | `save4.hg`, `mf_save4.hg` |
| Third | `save5.hg`, `mf_save5.hg` | `save6.hg`, `mf_save6.hg` |

In this numbering scheme, pair *N* uses save numbers `2N-1` (automatic) and
`2N` (manual), except that `save1.hg` is named `save.hg`. There is no
`save1.hg`. The matching manifest repeats the same base name after `mf_`.
Sources: [Steam Community slot-pair notes](https://steamcommunity.com/app/275850/discussions/0/2254559285377326878/) and
[manual-save/account-backup notes](https://steamcommunity.com/app/275850/discussions/0/601906763100347250/). Content was rephrased for compliance with licensing restrictions.

The pair number is not a reliable label for the currently displayed slot
position. Community reports note that the load screen orders slots using
save timestamps and that deleted or recreated slots can make the order
non-obvious. A pair can contain an older automatic restore point and a newer
manual save, or the reverse. Use the game's timestamps and the marker to tell
them apart.

### Identify which files belong to the backed-up test save

Do not rely on `save.hg` being the test slot. Determine the mapping for each
account and record it with the backup:

1. Close the game. In the load screen or run notes, record the test slot's
   marker and its displayed automatic/manual save times before closing it.
2. In each `st_*` folder, list the save and manifest files with their sizes and
   `LastWriteTime` values. This is a read-only operation; do not open files for
   writing. In PowerShell, for example:

   ```powershell
   Get-ChildItem -LiteralPath (Join-Path $env:APPDATA 'HelloGames\NMS') `
     -Directory -Filter 'st_*' |
     ForEach-Object {
       Get-ChildItem -LiteralPath $_.FullName -File |
         Where-Object { $_.Name -like 'save*.hg' -or $_.Name -like 'mf_*.hg' } |
         Sort-Object LastWriteTime -Descending |
         Select-Object FullName, Length, LastWriteTime
     }
   ```

3. Compare the listing with the previous backup or listing. A controlled save
   of only the test slot should advance that slot's pair (and possibly account
   data), not another slot's pair. Match each `save*.hg` with its same-suffix
   `mf_save*.hg` file. Keep both automatic and manual members in the record.
4. Cross-check the candidate files against the `relative_path` and timestamp
   information in the new backup's `backup-manifest.json`. The manifest proves
   what was copied, but does not by itself prove which in-game slot produced a
   file.
5. Confirm the mapping by loading the recorded test slot in game and checking
   its marker and timestamps. If the marker or changed-file evidence does not
   agree, stop and do not restore. Never rename files to force a slot order.

Record at least:

```text
Account folder: st_<account-id>
Test-slot marker:
Automatic files: save<N>.hg + mf_save<N>.hg
Manual files: save<M>.hg + mf_save<M>.hg
Other account files covered by the whole-tree backup:
Known-good backup directory:
Observed in-game save times:
```

## 4. Steam Cloud and restoring without a sync conflict

Steam app **275850** can synchronise save data through Steam Cloud. A restore
changes the local files while the game is closed; a later cloud sync can then
see local and cloud copies as different. Choosing the cloud copy at that point
can replace the restored save, while choosing local can upload the restored
test state. Steam's exact wording varies by client version.

The following conflict-prevention sequence is **community guidance**, not a
Hello Games guarantee. It is deliberately conservative because an incorrect
cloud choice can undo a restore.

### Before restoring

1. Close No Man's Sky on this PC. Let any already-running Steam sync finish
   before changing settings. If another PC may have changed the same saves,
   resolve that first rather than allowing it to sync over this restore.
2. In Steam, open **Library → No Man's Sky → Properties → General → Steam
   Cloud** and turn cloud sync **off** for app 275850 before restoring. Leave
   the game closed. This is the preferred conflict-prevention path.
3. If Steam presents a cloud-conflict dialog before restoring, do not select
   the cloud/download option. Choose the **local files** option only when the
   local copy is the state you intend to keep and the known-good backup is
   already verified. If you cannot tell which copy is which, cancel the
   restore, leave Cloud off, and return to the backup/identification steps.
4. Confirm the exact backup directory, destination saves folder, and the fact
   that a restore will overwrite matching local files. Wait for the user's
   explicit confirmation before running the restore command. The script will
   verify the selected backup and make a fresh pre-restore backup first.
5. Preview the restore plan without changing either folder:

   ```bash
   ./dev restore-saves -BackupDir 'C:\Users\<user>\NMS-Save-Backups\NMS-<timestamp>' -DryRun
   ```

   Check that the backup directory is the intended test-save backup.

### Restore and re-enable Cloud

1. With Cloud still off and the game closed, run the restore only after the
   explicit confirmation described above:

   ```bash
   ./dev restore-saves -BackupDir 'C:\Users\<user>\NMS-Save-Backups\NMS-<timestamp>' -ConfirmPhrase RESTORE
   ```

   `RESTORE` is the script's required, case-sensitive confirmation. The
   interactive `-Confirm` form also requires typing that exact phrase. Any
   other response leaves the saves unchanged. A failed verification or failed
   pre-restore backup stops the restore.

2. Start No Man's Sky with Cloud still off. Load only the recorded test slot
   and confirm its marker and expected state. Do not save in any other slot.
3. Exit the game cleanly. Only after the test save has loaded correctly,
   re-enable **Steam Cloud** for app 275850 in the same Properties page.
4. On the next launch or sync, if Steam reports a conflict, choose the
   **local files / upload local** option only if the restored test save is the
   copy you want to keep. Do not choose the cloud/download option. Wait for
   Steam to finish syncing before another restore or test.

If the wrong state loads, do not save. Close the game, turn Cloud off again,
and stop for confirmation before attempting another restore. Keep the
pre-restore backup so the previous state can be recovered.

## 5. Use the test save

- Before each session, run `./dev backup-saves` and record the verified backup.
- Use only the dedicated test slot, following
  [checklist-template.md](checklist-template.md), and finish with the required
  save → reload → dump → compare sequence.
- Restore only through `./dev restore-saves` after the confirmation and Steam
  Cloud steps above. Do not restore over a save the user cares about.
- After a game update, re-check the slot/file mapping and the test save before
  trusting an older backup. Follow
  [game-update-procedure.md](../../.kiro/steering/game-update-procedure.md).
