# Manual second-monitor keyboard and accessibility review

This is the manual supplement to the automated accessibility checks for the
Probe Workbench (`iss-companion`). It exercises the real desktop window with a
keyboard, a second monitor when available, and synthetic session data only. It
covers `probe-session-companion` Requirements 16.1, 16.2, 16.3, 16.4, 16.5, 16.8,
16.9, and 17.10, including the Alt+Tab annotation and screenshot workflows needed
to review them. Section 10 covers the Workbench surfaces of `probe-workbench`
Requirements 16 to 19 and 23.5: themes, high contrast, contrast spot checks, text
size, reflow, wide spacing, target size, the Log_Viewer, the Screenshot_Tray, and
keyboard-only operation of the pipeline.

**This review supplements automated tests. It does not replace them, the
backed-up [Test_Save procedure](test-save.md), the authoritative
[Probe-session procedure](probe-sessions.md), the
[checklist template](checklist-template.md), or `probe-check`.** A pass here is
not evidence that a Probe observation is correct and does not create or promote
a Fact_Entry or Confidence_Tag. Real Probe_Sessions remain user-run checks on a
backed-up Test_Save, with a separate `probe-check` result.

This review also does **not** establish WCAG conformance. Full validation needs
manual testing with the relevant assistive technologies and an expert
accessibility review. Record unavailable tools or hardware as a limitation,
not as a pass.

## Safety and scope

- Do not launch NMS, pyMHF, Steam, a Probe, or a real `probe-run`. This review
  needs neither the game nor real saves. Do not activate `Start Game_Launch`, the
  real `probe-run` step, or the dry-run `probe-run` step in the Workbench.
- Do not use `probes/.venv`, Python, NMS.py, or `nmspy`. The Workbench is a Rust
  developer tool. Its pipeline check in section 10 runs only against the empty
  fixture repository root described there.
- Do not point the Workbench at the real `probes/output/`, a real session, or a
  real `backup_dir`. Every `-OutputRoot`, `-Checklists`, `-RepoRoot`,
  `session.json`, `session.jsonl`, screenshot, and Run_Record used below is
  synthetic and beneath a new temporary directory.
- The fixture deliberately names a `backup_dir` that must not exist. It is only
  metadata: the Workbench must display it without opening or creating it.
- Use only the synthetic images described below. Do not copy a real game image,
  save data, personal information, or another application's content into the
  review evidence.
- Do not manually edit a real Run_Record. The optional placement-fallback
  simulation edits only the synthetic Run_Record created in this temporary
  fixture, after closing the Companion.
- If the Companion shows a real session or any path outside the temporary
  fixture, stop the review, close it, and report the path. Do not "test" a write
  there.
- No command in this procedure writes to the game installation,
  `%APPDATA%\HelloGames\NMS`, or `%USERPROFILE%\NMS-Save-Backups`.

## When to run and result rules

Run this review after a change to Companion focus handling, AccessKit names,
status presentation, scaling/layout, monitor placement, annotation hotkeys, or
screenshot controls, and before relying on those controls in a real session.
Record the automated checks separately; the manual review is not a substitute
for `./dev check` or the headless GUI suite.

Use these result values:

| Result | Meaning |
|--------|---------|
| `PASS` | The stated behavior was exercised and the expected result was observed. |
| `FAIL` | The behavior was exercised and the expected result was not observed. Record the actual result and an issue link. |
| `BLOCKED` | The check could not be exercised. Record the environmental reason and what remains unverified; this is not a pass. |
| `N/A` | The optional variant does not apply, for example no UIA inspection tool is installed. Explain why. Core keyboard, non-color, 200%, and fallback checks may not be waived as `N/A` merely because automation covers them. |

The overall result is `PASS` only when every required check passes. A `FAIL` or
`BLOCKED` on a required check makes the overall review incomplete or failed.

## Review record

Copy these fields into the review issue, pull request, or test record.

| Field | Entry |
|-------|-------|
| Date/time and reviewer | |
| Repository commit and Companion version | |
| Automated checks run and result | |
| Windows version/build | |
| Monitor count, arrangement, and display names, if shown by Windows | |
| Primary and secondary resolutions | |
| Original Windows scale, per monitor | |
| Scale(s) actually exercised | |
| Keyboard layout/language | |
| Assistive technology or UIA tool and version, or `not available` | |
| Temporary fixture root | |
| Synthetic session id and Run_Record path | |
| Second-monitor test method: physical / simulated missing monitor / blocked | |
| Failures, limitations, and issue links | |
| Original scale and monitor layout restored | |
| Temporary fixture retained or removed | |
| Overall result | |

Use this result table. Keep one row per check and put concrete observations in
the actual/evidence column, such as the focused control names heard, the text
shown for a status, or the rectangle observed after restart.

| ID | Check | Expected result | Actual observation/evidence | Result | Issue/notes |
|----|-------|-----------------|-----------------------------|--------|-------------|
| F1 | Forward and reverse focus order | Logical Tab and Shift+Tab order; no unintended trap or skipped action | | | |
| F2 | Complete keyboard operation | Every required function is reachable without a pointer | | | |
| F3 | Persistent focus indicator | Focus remains clearly visible on each control and at 200% | | | |
| F4 | Dialog focus | Modal focus is contained, Escape dismisses, and focus returns logically | | | |
| N1 | Accessible names | Controls have meaningful names, roles, states, and instructions | | | |
| N2 | Non-hover guidance | Current step, next action, latest observations, save state, and integrity are visible without hover | | | |
| N3 | Errors and Cross_Checks | Validation errors and all Cross_Check controls have non-color, accessible text | | | |
| S1 | Completion and integrity status | Text or symbols convey state without relying on color | | | |
| S2 | Save, required, and error status | `saved`, `unsaved`, required, failures, and gaps are textual as well as visual | | | |
| Z1 | 200% scaling | Required content and actions remain reachable without clipping essential actions | | | |
| M1 | Second-monitor restore | Usable position and size return on the available second monitor after restart | | | |
| M2 | Unusable-monitor fallback | Window recenters visibly on a usable primary display | | | |
| H1 | Alt+Tab annotation scope | F8/F6/F7 in another app cause no Companion action and no evidence write | | | |
| H2 | Focused annotation | Focused keys refresh and require confirmation; equivalent buttons work | | | |
| H3 | Annotation notices | Bindings, focus scope, and annotations-only behavior are readable | | | |
| C1 | Keyboard file import | File picker, prompt, reference, and association are keyboard-operable | | | |
| C2 | Keyboard clipboard paste | Paste occurs only on explicit activation and saves as clipboard evidence | | | |
| C3 | Nonvisual screenshot review | Prompt, association, caption, preview name, and save status are understandable without image perception | | | |
| C4 | Failed import recovery | Failure is textual, previous evidence remains, and retry is keyboard-operable | | | |
| T1 | Fixture integrity | Session files and originals are unchanged; only the synthetic output area and the fixture's `.iss\workbench\` state are written | | | |
| TH1 | Themes | Light, Dark, and System each keep body text, headings, borders, and focus readable, and no status is shown by color alone | | | |
| HC1 | High contrast | Windows high-contrast mode uses system colors, and every status keeps its text label | | | |
| CS1 | Contrast spot checks | Sampled body text meets 4.5:1, and large text, borders, badges, and focus meet 3:1 | | | |
| TX1 | Text size | 100, 150, and 200 percent keep status text and required actions reachable without clipping | | | |
| RF1 | Reflow | Below 720 logical points the window shows one column with Prepare, Steps, Current step, and Log tabs, and only the selected tab takes focus | | | |
| SP1 | Wide spacing | The Wide text spacing option keeps wrapped text, status text, and controls usable | | | |
| TG1 | Target size | Every interactive control is at least 24 by 24 points, with a visible 2-point focus outline | | | |
| LV1 | Log_Viewer | Placement, splitter, record height, filters, search, pause, copy, and escapes behave as section 10 describes | | | |
| ST1 | Screenshot_Tray | Candidates appear without taking focus, and Attach and Dismiss work from the keyboard | | | |
| PL1 | Keyboard-only pipeline | The pipeline is operable by keyboard alone, stops at the first failing step, and advances only on explicit clicks | | | |

## 1. Prepare the synthetic fixture

Use a new 64-bit PowerShell 7 window on the Windows desktop. Keep this window
available for the paths and hashes. The setup creates a checklist, valid
Session_Metadata and Session_Log records, two marked PNGs, and an invalid image
for the failure path. It never creates the metadata `backup_dir`.

```powershell
$ReviewRoot = Join-Path ([IO.Path]::GetTempPath()) (
    'iss-companion-a11y-' + [Guid]::NewGuid().ToString('N')
)
$OutputRoot = Join-Path $ReviewRoot 'probes\output'
$SessionId = '20261206T150000Z-a11y'
$SessionDir = Join-Path $OutputRoot $SessionId
$ChecklistRoot = Join-Path $ReviewRoot 'checklists'
$RepoRoot = Join-Path $ReviewRoot 'repo'
$BackupDir = Join-Path $ReviewRoot 'backup-must-not-be-created'
$FileImage = Join-Path $ReviewRoot 'synthetic-grid.png'
$PasteImage = Join-Path $ReviewRoot 'synthetic-paste.png'
$BadImage = Join-Path $ReviewRoot 'not-an-image.png'

New-Item -ItemType Directory -Force -Path $SessionDir, $ChecklistRoot, $RepoRoot |
    Out-Null

function Write-Utf8([string]$Path, [string]$Text) {
    [IO.File]::WriteAllText($Path, $Text, [Text.UTF8Encoding]::new($false))
}

$metadata = [ordered]@{
    schema = 1
    session_id = $SessionId
    started_at = '2026-12-06T15:00:00Z'
    game_build = '187408'
    nmspy = '187080.0'
    pymhf = '0.2.5'
    build_mismatch = $false
    probes = @('a11y_review')
    backup_dir = $BackupDir
}
Write-Utf8 (Join-Path $SessionDir 'session.json') (
    $metadata | ConvertTo-Json -Compress
)

$log = @'
{"seq":0,"t":"2026-12-06T15:00:00Z","probe":"session","kind":"header","schema":1,"session_id":"20261206T150000Z-a11y","game_build":"187408","nmspy":"187080.0","pymhf":"0.2.5","build_mismatch":false,"probes":["a11y_review"],"started_at":"2026-12-06T15:00:00Z"}
{"seq":1,"t":"2026-12-06T15:00:01Z","probe":"a11y_review","kind":"marker","data":{"number":1}}
{"seq":2,"t":"2026-12-06T15:00:02Z","probe":"a11y_review","kind":"observation","data":{"record":"snapshot-complete","snapshot":1,"capacity":48},"layout_unverified":false}
{"seq":3,"t":"2026-12-06T15:00:03Z","probe":"a11y_review","kind":"observation","data":{"record":"secondary-snapshot","snapshot":2,"capacity":24},"layout_unverified":false}
{"seq":4,"t":"2026-12-06T15:01:00Z","probe":"a11y_review","kind":"close","ended_at":"2026-12-06T15:01:00Z","observation_count":2}
'@
Write-Utf8 (Join-Path $SessionDir 'session.jsonl') ($log + "`n")

$definition = @'
schema = 1
name = "a11y_review"
version = 1
title = "Synthetic accessibility review"
probes = ["a11y_review"]
source = "docs/testing/probe-sessions.md#common-pre-flight"

[selectors.marker]
label = "Synthetic F8 marker"
kind = "marker"
id_pointer = "/data/number"

[selectors.marker.annotation]
action = "marker"
binding = "F8"

[selectors.snapshot]
label = "Synthetic F6 snapshot"
kind = "observation"
probe = "a11y_review"
group = "none"
id_pointer = "/data/snapshot"
context_pointers = ["/data/snapshot", "/data/capacity"]

[[selectors.snapshot.matches]]
pointer = "/data/record"
equals = "snapshot-complete"

[selectors.snapshot.annotation]
action = "probe-snapshot"
primary = true
binding = "F6"

[selectors.secondary]
label = "Synthetic F7 snapshot"
kind = "observation"
probe = "a11y_review"
group = "none"
id_pointer = "/data/snapshot"
context_pointers = ["/data/snapshot", "/data/capacity"]

[[selectors.secondary.matches]]
pointer = "/data/record"
equals = "secondary-snapshot"

[selectors.secondary.annotation]
action = "probe-snapshot"
binding = "F7"
label = "Annotate synthetic F7 snapshot"

[[steps]]
id = "preflight"
order = 10
phase = "preflight"
title = "Synthetic preflight"
instruction = "Confirm that this review uses only the synthetic temporary session."
next_action = "Continue to the synthetic observation step."
expected = ["Synthetic metadata and header identities match"]
source = "docs/testing/test-save.md#2-back-up-before-every-test-session"

[[steps.fields]]
id = "session.game-build"
label = "Synthetic Game_Build"
type = "string"
required = true
source = "metadata"
metadata_pointer = "/game_build"
help = "Source data from the synthetic session.json; not a game UI value."

[[steps]]
id = "observe"
order = 20
phase = "procedure"
title = "Review annotations, fields, screenshot, and Cross_Check"
instruction = "Use the keyboard to annotate the synthetic records and exercise every editor. No game action is required or permitted."
next_action = "Save the annotations, synthetic field values, screenshot evidence, and Cross_Check outcome."
expected = ["One synthetic Marker", "One synthetic F6 snapshot", "One synthetic F7 snapshot"]
required_markers = 1
allow_not_covered = true
source = "docs/testing/probe-sessions.md#marker-and-hotkey-protocol"

[[steps.observations]]
selector = "snapshot"
min_count = 1
expected_id = 1

[[steps.observations]]
selector = "secondary"
min_count = 0

[[steps.fields]]
id = "ui.columns"
label = "Visible columns"
type = "integer"
required = true
source = "user"
unit = "slots"
min = 1
max = 20
help = "Enter a synthetic user-observed value, such as 8. This is not read from the log."

[[steps.fields]]
id = "ui.note"
label = "Synthetic review note"
type = "text"
required = false
source = "user"
help = "Optional keyboard and screen-reader test text."

[[steps.fields]]
id = "probe.capacity"
label = "Probe capacity"
type = "integer"
required = false
source = "log"
selector = "snapshot"
value_pointer = "/data/capacity"
help = "A Session_Log-derived synthetic value with its own provenance."

[[steps.screenshots]]
id = "synthetic-grid"
prompt = "Import the synthetic grid image and review its caption and association without relying on image perception."
association = "snapshot"
required = true

[[steps.cross_checks]]
id = "synthetic-capacity"
ui_prompt = "Enter a synthetic UI capacity. Do not copy the probe value."
probe_prompt = "Inspect capacity on the synthetic F6 snapshot."
selector = "snapshot"
value_pointer = "/data/capacity"
required_reference = true
outcomes = ["match", "mismatch", "unresolved", "not-observed"]

[[steps]]
id = "persistence-save"
order = 900
phase = "persistence-save"
title = "Synthetic final save"
instruction = "Review the synthetic final save phase. Do not save any game."
next_action = "Continue to the synthetic reload phase."
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps]]
id = "persistence-reload"
order = 910
phase = "persistence-reload"
title = "Synthetic final reload"
instruction = "Review the synthetic reload phase. Do not load any save."
next_action = "Continue to the synthetic dump phase."
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps]]
id = "persistence-dump"
order = 920
phase = "persistence-dump"
title = "Synthetic final dump"
instruction = "Review the synthetic dump phase and its distinct persistence status."
next_action = "Continue to the synthetic compare phase."
source = "docs/testing/checklist-template.md#final-persistence-check"

[[steps]]
id = "persistence-compare"
order = 930
phase = "persistence-compare"
title = "Synthetic final compare"
instruction = "Review the synthetic compare phase. No game state is compared."
next_action = "Finish the review and record the results."
source = "docs/testing/checklist-template.md#final-persistence-check"
'@
Write-Utf8 (Join-Path $ChecklistRoot 'a11y_review.toml') $definition

Add-Type -AssemblyName System.Drawing
$bitmap = [System.Drawing.Bitmap]::new(800, 500)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$graphics.Clear([System.Drawing.Color]::White)
$font = [System.Drawing.Font]::new('Segoe UI', 28)
$graphics.DrawString(
    'Synthetic accessibility review - not game evidence',
    $font,
    [System.Drawing.Brushes]::Black,
    20,
    20
)
$bitmap.Save($FileImage, [System.Drawing.Imaging.ImageFormat]::Png)
$font.Dispose()
$graphics.Dispose()
$bitmap.Dispose()
Copy-Item -LiteralPath $FileImage -Destination $PasteImage
Write-Utf8 $BadImage 'This is deliberately not a PNG or JPEG.'

$SessionHashBefore = Get-FileHash -Algorithm SHA256 -LiteralPath (
    Join-Path $SessionDir 'session.json'
), (Join-Path $SessionDir 'session.jsonl')
$ImageHashBefore = Get-FileHash -Algorithm SHA256 -LiteralPath $FileImage, $PasteImage

Write-Output "Fixture root: $ReviewRoot"
Write-Output "File-picker image: $FileImage"
Write-Output "Clipboard image: $PasteImage"
```

For the clipboard case, place the synthetic image on the clipboard only if it
is safe to replace its current contents. Preserve anything you need first. If
the Windows clipboard command is unavailable in this PowerShell apartment,
open the synthetic PNG in an image editor with the keyboard and copy it there
instead; do not substitute a real screenshot.

```powershell
Add-Type -AssemblyName System.Windows.Forms
$clipboardImage = [System.Drawing.Image]::FromFile($PasteImage)
[System.Windows.Forms.Clipboard]::SetImage($clipboardImage)
$clipboardImage.Dispose()
```

Do not copy anything else between this step and the clipboard-paste check.

## 2. Start without a real output root

From the repository root in PowerShell 7, start the Workbench with the output,
checklist, and repository roots redirected to the fixture. Do not omit these
arguments and fall back to the real repository output, checklist, or `.iss` paths.
`companion` is an alias of `workbench` and accepts the same arguments.

```powershell
.\tools\dev.ps1 workbench `
    -Session $SessionId `
    -OutputRoot $OutputRoot `
    -Checklists $ChecklistRoot `
    -RepoRoot $RepoRoot
```

The Workbench state for this run goes under `$RepoRoot\.iss\workbench\`. The
`workbench` task also builds the staged executable into the real repository's
`.iss\workbench\build` folder, which is git-ignored build output. That folder is
not Probe output and is not part of the fixture.

Use only the keyboard from this point until the review is complete:

- Tab and Shift+Tab move focus.
- Enter or Space activates the focused button.
- Enter opens a focused combo box; arrow keys choose an item; Enter confirms;
  Escape closes the popup.
- Alt+Tab switches applications.
- Escape dismisses a Companion dialog.
- Alt+F4 closes the Companion when a restart is required.

A restart uses the same command and the same fixture. The app must be closed
before any optional synthetic Run_Record edit.

## 3. Keyboard focus order and visibility

1. In the `Session` combo box, choose the synthetic session and confirm that
   the identity/integrity area says the session is `ready`. Check the session
   id, Game_Build, nmspy, pymhf, Build_Mismatch, and `backup_dir` text. The
   backup path is displayed only.
2. In `Compatible checklist`, choose `a11y_review`, then activate
   `Open / resume checklist run`.
3. Activate `Next step` to reach `Review annotations, fields, screenshot, and
   Cross_Check`.
4. Traverse the whole window with Tab. Reverse with Shift+Tab. Repeat through
   the annotation buttons, notes, fields, Cross_Check, screenshot controls,
   completion controls, live-log controls, and step navigation.
5. Confirm every action has a sensible position in the visible task order.
   Focus must not jump unpredictably, disappear, become stuck, or skip a
   required action. Off-screen content must scroll into view as it receives
   focus; dragging a scrollbar or using a pointer is not required.
6. Confirm the current step, next action, latest game-produced Marker, latest
   Probe_Snapshot, save status, and session integrity are visible as text,
   without hovering. The synthetic records are not game evidence.
7. Open an annotation dialog with its button. Tab and Shift+Tab must remain
   inside the modal while it is open. Escape must close it and return focus to
   a logical control. This is intentional modal containment, not a keyboard
   trap.
8. At each stop, check the persistent focus outline against both light and dark
   surrounding content. It must remain visible without hover and must not be
   reduced to a color-only hint. Repeat representative checks at 200% in
   section 6.

Record any skipped, duplicate, hidden, or ambiguous control in F1 through F4.
Record missing no-hover guidance in N2.

## 4. Accessible names and instructions

If Narrator is available, toggle it with Win+Ctrl+Enter. Accessibility
Insights, Inspect, or another already-installed UIA tool may be used instead.
Do not install a tool or send fixture data to a network service for this
review. Record the tool and version. If neither a screen reader nor UIA
inspection is available, record N1 as `N/A` with that reason and still perform
the visible-label and keyboard checks.

With the synthetic run open, inspect at least:

- `Session`, `Refresh sessions`, `Open folder...`, `Compatible checklist`, and
  `Open / resume checklist run`;
- `Previous step`, `Next step`, and each `Revisit` button, including the step
  and status context;
- the Marker and Probe_Snapshot annotation actions, including the action's
  key/binding and step, and the text `Annotations only; no input is sent to
  NMS.` and `App-local: active only while the Companion window is focused.`;
- `Per-step notes`, each field's label/required/provenance/help, and its
  validation message. Save an empty required `Visible columns` field, then
  enter an out-of-range value such as `99`; the error must be adjacent text and
  the entered text must remain available for correction;
- every Cross_Check input, explicit outcome choice, `Refresh probe value`, and
  `Save Cross_Check`. Outcome choices must expose names such as `match` and
  `mismatch`, plus selected state, not only a colored circle;
- `Screenshot step`, `Screenshot prompt`, `Screenshot observation reference`,
  `Screenshot caption`, `Paste screenshot from clipboard`, and `Choose
  screenshot image file`;
- `Pause live log`, the `Run probe-check` control, the probe-check status text,
  step/run completion controls, and save status. The Workbench runs `probe-check`
  itself, so its status text must describe the Checker_Result. Record any
  wording that says the Workbench does not run `probe-check`;
- the screenshot preview's accessible name after a caption is saved. Image
  perception is not required to understand the prompt, association, or save
  status.

A name such as "button" without the action, or a state conveyed only by a
color swatch, is a failure. Also listen or inspect for useful instructions on
compound annotation, screenshot, and Cross_Check controls. Record the actual
names and any missing context in N1 and N3.

## 5. Non-color status review

Review each state as text first. Do not infer a result from a green, yellow, or
red swatch.

| State to exercise | Required non-color evidence |
|-------------------|------------------------------|
| Session ready and synthetic run open | `ready`, session identity text, and explicit Probe/checklist context |
| Step not started, in progress, complete, complete-with-gaps, or reopened | A text status and/or a distinct symbol such as `○`, `◐`, `✓`, `!`, or `■`, plus gap counts |
| Session log closed | `closed` text and the closing time/count; this is not a `probe-check` result |
| Run_Record saved | `saved` text and/or `✓ saved` |
| Dirty notes, field, caption, or Cross_Check | `UNSAVED` text and/or `! unsaved` |
| Required field or screenshot | The word `required`, not only an accent color |
| Validation error or failed import | A text error that names the problem and remains with the entered text or prior evidence |
| Cross_Check not answered or answered | `no outcome selected` or the selected outcome's text and symbol/state |
| Evidence gaps | Named gaps and required-gap counts; a completed-with-gaps reason remains visible |

Optionally repeat the inspection with a grayscale filter only if one is already
available and the reviewer can restore the display setting. The text/symbol
check is required either way. Record the exact non-color text seen in S1 and
S2. Color can supplement these states but cannot be the only difference.

## 6. Windows scaling through 200%

Record the original scale. Keep the synthetic run open on the observation step.
Use Windows Settings with the keyboard (Win+I, System, Display, Scale) to set
the test display to 200%. If Windows requires sign-out for the selected mode,
stop and record the limitation rather than changing unrelated display drivers
or registry settings.

At 200%:

1. Resize the Companion smaller and larger using the keyboard. Windows key
   combinations can move/maximize the window; Alt+Space opens the window menu
   for keyboard sizing where supported by the Windows language.
2. Tab through every region. The current instruction, next action, expected
   observations, marker/snapshot status, annotation actions, fields,
   validation text, screenshot controls, Cross_Check choices, and completion
   actions must remain reachable by scrolling. No essential action may be
   permanently clipped off-screen.
3. Open and dismiss each dialog, including annotation, the native file picker,
   and completion. Confirm that focus and the visible focus indicator survive
   the scale change.
4. Check wrapping, overlap, truncation, and text contrast. Source anchors may
   be reviewed in their scrollable text; required actions may not be hidden
   behind hover-only controls.
5. Repeat representative checks at 150% and 100% when those modes are
   available. The required acceptance boundary is 200%.
6. Restore the original scale after this section or after the monitor checks,
   whichever comes later, and record that restoration.

Use Z1 to record the actual scale, window sizes, any clipped text/action, and
the keyboard path used to reach the final completion action.

## 7. Second-monitor placement and unusable-monitor fallback

A normal launch must not force itself to the foreground or become an overlay.
When synthetic log activity arrives, it must not take focus. These checks are
secondary to the explicit placement test below.

### M1: restore on an available second monitor

1. With the run open, use Win+Shift+Left or Win+Shift+Right to move the
   Companion to the second monitor. Resize it with the keyboard and leave it
   at a recognizable, non-maximized position and size.
2. Wait for the saved state to be `saved`, then close with Alt+F4.
3. Inspect the synthetic Run_Record read-only. Its `ui_placement` should contain
   the monitor/work area and a usable `[x, y, width, height]` rectangle. The
   Run_Record must remain beneath the temporary Session_Directory.
4. Relaunch with the same command. Open/resume the same synthetic run if it is
   not restored automatically.
5. Confirm that the window returns to the second monitor at the saved usable
   position and size, with no title bar or essential action outside the work
   area. Confirm that opening the run does not steal focus from the application
   that was active before the restore.

If no second monitor exists, record M1 as `BLOCKED` or `N/A` with the reason
and continue with the simulated fallback below.

### M2: fall back when the saved monitor is unusable

Preferred physical-display method:

1. Save a usable second-monitor placement and close the Companion.
2. Use Win+P and the keyboard to select `PC screen only`, or otherwise disable
   the second display through the normal Windows display UI. Do not unplug
   hardware or change display drivers.
3. Relaunch with the same fixture. The saved monitor is now unavailable, so
   the Workbench must appear fully visible and centered on the primary usable
   work area, not at off-screen coordinates or only as a taskbar entry.
4. Restore the original monitor layout with Win+P (`Extend`) and confirm that
   the display arrangement is back to its recorded state.

Temp-only simulation when no second monitor is available:

1. Close the Companion. Locate the one synthetic Run_Record:

   ```powershell
   $RunRecord = Get-ChildItem -LiteralPath (Join-Path $SessionDir 'companion') `
       -Filter 'run-record.json' -File -Recurse |
       Select-Object -First 1
   $RunRecord.FullName
   ```

2. Edit **only this temporary synthetic fixture** so the saved monitor name
   cannot match a real display. Preserve the JSON structure and all evidence:

   ```powershell
   $record = Get-Content -LiteralPath $RunRecord.FullName -Raw | ConvertFrom-Json
   if ($null -eq $record.PSObject.Properties['ui_placement']) {
       Add-Member -InputObject $record -NotePropertyName 'ui_placement' -NotePropertyValue $null
   }
   $record.ui_placement = [pscustomobject]@{
       monitor = 'SYNTHETIC-MISSING-MONITOR'
       work_area = @(0, 0, 1920, 1080)
       rect = @(100, 100, 1280, 800)
   }
   Write-Utf8 $RunRecord.FullName ($record | ConvertTo-Json -Depth 100)
   ```

3. Relaunch with the same command. The unknown monitor must produce a visible
   primary-work-area placement, not a window at an unusable saved location.
   Confirm keyboard focus and required actions work in the recovered window.
4. Do not copy this technique to a real Run_Record; real records are preserved
   evidence, not test configuration.

Record M1/M2 with the monitor method, observed before/after rectangles when
available, and the fallback result. A simulation covers only unknown-monitor
fallback; it does not prove behavior with every physical display arrangement.

## 8. Alt+Tab and app-local annotation scope

First prove that the keys are not global:

1. Open Notepad or another harmless text editor. Keep the Companion running
   with the synthetic run on the observation step.
2. Record hashes of the synthetic Session_Log and current Run_Record. Focus
   Notepad and press F8, F6, and F7 once each. Do not press a Companion button.
3. The Workbench must not come to the foreground, show an annotation dialog,
   consume a queued action, save a label, or change either file. The keys must
   not be registered as global hotkeys or sent back to Notepad.
4. Alt+Tab to the Companion. No annotation dialog may appear merely because a
   function key was pressed in Notepad. Compare the hashes and record H1.

Then exercise focused, confirmed annotations:

1. Focus the Companion and move focus to a non-text control, such as an
   annotation button. The app intentionally ignores annotation keys while a
   text input is active. Press F8. The Marker annotation action must refresh
   the synthetic log and show the proposed Marker reference, current step, and
   confirmation action. Enter a label such as `Synthetic marker 1`, save it,
   and verify the saved text and Observation_Reference.
2. Press F6 for the primary synthetic snapshot and F7 for the declared
   secondary synthetic snapshot. Each must show its own reference and require
   confirmation. Neither action may invent a Marker or Probe_Snapshot.
3. Repeat at least one action through its keyboard-focusable button. The button
   must have the same refresh/confirmation behavior as its key.
4. While a dialog is open, verify that function keys do not start a second
   annotation behind the modal. Escape must dismiss it.
5. Check that the UI displays the binding and focus scope and says that the
   actions are annotations only. No input is sent to NMS, Notepad, or another
   process.
6. Compare the Session_Log hash after all annotation actions. The Workbench
   must not write a Marker or Probe_Snapshot to `session.jsonl`.

Record H1 through H3 with the key, focused application, dialog/reference shown,
and hashes. Any action while Notepad has focus is a failure of the app-local
boundary. An annotation key only proposes a registration, which is saved after
refresh and confirmation. It starts no process and runs no pipeline step or
`probe-check`.

## 9. Keyboard-only screenshot import, paste, caption, and association

Use the synthetic observation step's `Screenshot evidence` panel. Keep the
images at the paths printed during fixture setup.

### File picker and association

1. Tab to `Screenshot step` and choose the synthetic observation step. Tab to
   `Screenshot prompt` and choose `synthetic-grid`.
2. Tab to `Screenshot observation reference`. Its visible text must identify
   the existing synthetic F6 snapshot or another existing synthetic reference.
   Choose the F6 reference with the keyboard. Do not type a fabricated
   Observation_Reference.
3. Enter a draft caption in `Screenshot caption`.
4. Activate `Choose image file...` with Enter or Space. In the native picker,
   use the keyboard to focus the path field (normally Ctrl+L), enter the
   recorded `$FileImage` path, and activate Open.
5. Verify text for the imported file, Session_Directory-relative path,
   `synthetic-grid` prompt, F6 association, PNG format, byte count, source
   name, import time, and `saved` status. The original file must not be moved
   or modified.

### Clipboard paste

1. Return to the Companion after the synthetic image was placed on the
   clipboard during setup. Do not copy another image.
2. Select the same prompt and an existing reference, then activate `Paste
   screenshot` with the keyboard.
3. Verify that a second evidence item is saved with source `clipboard`, a
   collision-safe relative path, prompt and reference text, and save status.
   Clipboard access must occur only after this activation; the Companion must
   not poll or capture the screen.

### Caption, preview, and nonvisual review

1. For each saved screenshot, focus `Caption for screenshot <id>`, enter or
   change a caption, and activate `Save screenshot caption`.
2. Verify the caption text and `caption: saved` or `UNSAVED` state without
   looking at the image. Review the prompt, relative path, association, format,
   source, and save status as text.
3. With a screen reader or UIA tool, inspect the preview's accessible name,
   such as `Screenshot preview: <caption>`. If image decoding fails, a textual
   `Preview unavailable` message must still leave the evidence metadata
   reviewable. No required action may depend on perceiving the pixels.
4. If the current UI offers association correction, change the selected
   existing reference with the keyboard and verify that the saved association
   text changes without deleting the image. If it does not offer correction,
   record that limitation; do not edit the Run_Record to simulate it.

### Failure and preservation

1. Activate `Choose image file...` and select `$BadImage` using only the
   keyboard.
2. Verify a textual failure such as `FAILED screenshot`, the reason, and an
   unmet screenshot requirement. The two successful images and their captions
   must remain present and unchanged.
3. Use the keyboard retry action when available, or explicitly choose a valid
   source again. A retry must not duplicate a successful copy.

Record C1 through C4 with the prompt, reference summary, source, relative path,
caption, save status, and the exact failure text. The screenshot requirement is
reviewed through text and keyboard operation, not by judging the synthetic
image's appearance.

## 10. Probe Workbench surfaces

Run this section in the Workbench started by section 2, or in a second instance
with the same fixture arguments. Close the first instance before starting a
second one, because a second instance opens nothing for writing while the first
holds the state directory (probe-workbench Requirement 3.5). Use only the
synthetic fixture. Do not activate `Start Game_Launch`, the real `probe-run`
step, a dry-run `probe-run` step, or any other control that starts NMS, pyMHF, or
a real session.

### Themes and high contrast (TH1, HC1)

1. In the settings view, select `Light`, then `Dark`, then `System`, using the
   keyboard. Each choice repaints the whole window at once, including the status
   bar, the step list, the current step, and the Log_Viewer.
2. In each theme, confirm that body text, headings, step titles, control borders,
   and the focus outline stand out from their background. Confirm that each status
   (for example `Not started`, `Done with gaps`, or `Blocked`) appears as text next
   to its badge, not as color alone.
3. For HC1, switch Windows to a high-contrast theme from the keyboard (Settings,
   Accessibility, Contrast themes). Under Windows high contrast, the window uses
   the system colors whatever Workbench theme is selected. Record whether it
   followed the change without a restart. Afterward, restore the original Windows
   contrast setting and record that you did.

### Contrast spot checks (CS1)

1. Choose three sampled areas: body text on the window background, a heading, and
   a status label on its panel. Read their colors with a color picker that is
   already installed. If none is installed, record CS1 as `BLOCKED` and do not
   install one.
2. For each pair, compute the WCAG 2.2 contrast ratio. Take each color's relative
   luminance as `0.2126 R + 0.7152 G + 0.0722 B` over linearized sRGB channels.
   The ratio is `(L1 + 0.05) / (L2 + 0.05)`, where L1 is the lighter color. Body
   text needs at least 4.5:1. Large text, borders, badges, and the focus outline
   need at least 3:1.
3. Record each pair, its ratio, and whether it passed. The palette constants are in
   `crates/iss-logic/src/workbench_theme.rs` (`Palette::light()` and
   `Palette::dark()`). The automated tests check those constants. This spot check
   confirms the rendered pixels.

### Text size, reflow, and wide spacing (TX1, RF1, SP1)

1. Text size: use `Increase text size` and `Decrease text size` to set 100, 150,
   and 200 percent. Each step changes the size by 10 percent. At each size, the
   status bar shows the session, Probe, log state, save state, and Pipeline stage
   in at most two wrapped lines without clipping. Step rows, action buttons, and
   Log_Viewer controls stay reachable by scrolling.
2. Reflow: resize the window below 720 logical points wide. The three columns
   become a tab bar with `Prepare`, `Steps`, `Current step`, and `Log`. Tab
   through the window and confirm that no control on an unselected tab takes
   focus. Restore the window size afterward.
3. Wide spacing: select `Wide` under `Text spacing`, then `Normal`. Wide spacing
   adds space between lines and widgets. Confirm that no text overlaps or clips and
   that every status remains readable.

### Target size and focus (TG1)

1. Measure at least one button, one radio button, one combo box, and one step row.
   Measure in physical pixels from a screenshot, then divide by the Windows display
   scale. Each interactive target must be at least 24 by 24 points.
2. At 100, 150, and 200 percent, Tab across the window. Each focused control shows
   a 2-point outline that stays visible on light and dark surroundings. A focused
   control that is off-screen scrolls into view.

### Log_Viewer (LV1)

1. Placement: with the settings this fixture started with, select `Right` and
   check the Log_Viewer's width in a window at least 1200 logical points wide. It
   should be at least 40 percent of the window width and span the full height below
   the status bar, unless the fixture had changed that setting. Select `Bottom` and
   confirm that the Log_Viewer moves to the bottom. Then select `Right` again.
2. Splitter: Tab to the control named `Log viewer splitter, <placement> dock,
   <percent> percent. Drag or use arrow keys to resize.` On a right dock, the Left
   and Right arrow keys resize it. On a bottom dock, the Up and Down arrow keys do.
   Each key press moves 5 percent. Restart the Workbench and confirm that the
   placement and size were kept.
3. Record height: the record list must have at least 70 percent of the Log_Viewer
   height. The controls and the integrity summary use the rest.
4. Filters and search: use `Record kind filter`, `Probe filter`, and
   `Marker interval filter`. Then type in `Search records`, which searches the
   summary and the raw JSON. Each filter narrows the rows, and clearing it restores
   them.
5. Pause and follow: activate `Pause live log`. While it is paused, a new record
   must not move the reading position. Activate `Resume live log` to follow again.
6. Copy: select a record and activate `Copy selected record JSON`. Apply a filter
   and activate `Copy filtered records as JSON Lines`. Paste into a text editor that
   is already open, check that each line is one JSON object, and close the editor
   without saving. Record the clipboard change under section 12.
7. Escapes: a character that no loaded font can draw must show as `[U+XXXX]` with
   its hexadecimal code point. If the synthetic fixture contains no such character,
   record this item as `N/A` with that reason. Do not place one in a Session_Log to
   test it.
8. Checker text: the probe-check text and its `Copy probe-check command` control
   describe the Workbench's own checker. The text must not say that the Workbench
   does not run `probe-check`. Record the exact wording you see.

### Screenshot_Tray (ST1)

1. Create a folder inside `$ReviewRoot`, for example `$ReviewRoot\watched`. In
   settings, under `Screenshot source folders`, enter its full path in the custom
   folder field and activate `Add custom screenshot folder`. Confirm that it is
   listed as enabled. Create the folder before adding it, because files that already
   exist when watching starts are not candidates.
2. Copy `$FileImage` into the watched folder under a new name, such as
   `synthetic-watched.png`. A candidate appears under the `Screenshot tray` heading
   within a few seconds. It shows a preview named `Screenshot preview: <file name>`,
   the file name, the source folder, and the capture time. The Workbench must not
   take focus or bring its window forward when the candidate appears.
3. Keyboard attachment: when exactly one step, one screenshot prompt, and one
   observation are preselected, Tab to `Attach screenshot candidate` and press
   Enter. The image then appears under `Screenshot evidence` with its save status.
   Hash the watched file before and after, and confirm that it did not change. If
   the Attach control stays disabled, record the reason. Choose the step, prompt,
   and observation with the keyboard, then activate Attach.
4. Ambiguous case: copy a second image. When more than one step, prompt, or
   observation fits, the tray shows `Choose one suggested step, screenshot prompt,
   and observation:` and `Attach screenshot candidate` stays disabled until you
   choose.
5. Dismiss: Tab to `Dismiss screenshot candidate` and press Enter. The candidate
   leaves the tray, and nothing is added to the Run_Record.
6. Open folder: `Open screenshot folder` opens Windows Explorer on that folder only
   after you activate it. Close Explorer afterward. The Workbench must not reopen
   or refocus Explorer on its own.

### Keyboard-only pipeline (PL1)

Use only the keyboard, and only the fixture. The fixture repository root is empty,
so the `check` Dev_Task cannot reach the real `tools\dev.ps1`. Its failure is part
of the test. Do not activate any other pipeline control.

1. Tab through the pipeline controls in the Prepare area, in this order: Probe
   selection, Acknowledge pre-flight checks, Run ./dev check, Run ./dev
   test-probes, Run dry-run probe-run, Confirm and run real probe-run, and Start
   Game_Launch. Each control must be enabled or disabled as its state says, and a
   disabled control must not respond to the keyboard. The steps after Run ./dev
   check must be disabled.
2. Probe selection: choose the synthetic probe `a11y_review` if the Workbench
   offers it. If it does not, record PL1 as `BLOCKED`. Do not choose a real Probe
   name in this fixture.
3. Activate `Acknowledge pre-flight checks` from the keyboard after confirming each
   statement it shows. The confirmation text and time must appear.
4. Activate `Run ./dev check` from the keyboard. Expected: the attempt ends with an
   outcome other than `passed`, the reason and the last 40 output lines appear, and
   `Run ./dev test-probes`, `Run dry-run probe-run`, `Confirm and run real
   probe-run`, and `Start Game_Launch` stay disabled.
5. Leave the window alone for 60 seconds, then click a neutral area and confirm the
   same state. No step may start or complete because time passed, the focus moved,
   or the Session_Log changed.
6. Activate `Run ./dev check` once more. The Workbench appends a second attempt and
   keeps the first one visible in the attempt history.
7. Close the Workbench and start it again with the same fixture arguments. The
   unfinished Pipeline_Record and its attempts must come back. No step may run at
   startup.

Record TH1 through PL1 in the result table with what you observed. For CS1, record
each sampled pair and its ratio. For TG1, record each measured size. For ST1, record
the file names and hashes. For PL1, record the attempt outcome and the disabled
controls you saw.

## 11. Final integrity and safety check

After closing the Companion, return to the setup PowerShell window and run:

```powershell
$SessionHashAfter = Get-FileHash -Algorithm SHA256 -LiteralPath (
    Join-Path $SessionDir 'session.json'
), (Join-Path $SessionDir 'session.jsonl')
$ImageHashAfter = Get-FileHash -Algorithm SHA256 -LiteralPath $FileImage, $PasteImage

$SessionHashBefore | Format-Table Path, Hash -AutoSize
$SessionHashAfter | Format-Table Path, Hash -AutoSize
$ImageHashBefore | Format-Table Path, Hash -AutoSize
$ImageHashAfter | Format-Table Path, Hash -AutoSize
Test-Path -LiteralPath $BackupDir
Get-ChildItem -LiteralPath $ReviewRoot -Recurse -File |
    Select-Object -ExpandProperty FullName
```

Confirm:

- both session-file hashes and both original-image hashes are unchanged;
- `Test-Path $BackupDir` is `False`;
- Workbench writes are only the Run_Record, its atomic temporary replacement, the
  `pipeline\` and `screenshots\` folders beneath
  `$SessionDir\companion\<run-id>\`, and the state directory
  `$RepoRoot\.iss\workbench\`;
- the only write outside the fixture is the staged build output under the
  repository's `.iss\workbench\build` folder, which is build output and not Probe
  evidence;
- no real Probe output, saves, backup, or game path was touched;
- any failed import left prior screenshot evidence intact;
- the review record identifies the synthetic run and the resulting evidence
  without calling it real Probe evidence.

This integrity check supports T1. It does not replace the Probe_Output_Checker
run that the Workbench records for an actual Session_Log.

## 12. Close out and clean up

1. Complete the result table, including actual observations and issue links.
   Distinguish an unavailable Narrator/UIA tool or second monitor from a pass.
2. Restore the original Windows scale, contrast setting, and monitor layout.
   Confirm the Workbench did not leave another application activated or alter its
   input. Close every Workbench instance, and confirm that a Game_Launch was never
   started during the review.
3. Restore any clipboard content the reviewer preserved before the synthetic
   paste. The fixture cannot restore arbitrary clipboard formats automatically.
4. Keep the fixture until failures are triaged. When it is no longer needed,
   and only after verifying that `$ReviewRoot` is still the recorded directory
   beneath the system temporary directory, remove it:

   ```powershell
   $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
   $resolvedReview = [IO.Path]::GetFullPath($ReviewRoot)
   if (-not $resolvedReview.StartsWith(
       $tempRoot,
       [StringComparison]::OrdinalIgnoreCase
   )) {
       throw "Refusing to remove a fixture outside the temporary root: $resolvedReview"
   }
   Remove-Item -LiteralPath $resolvedReview -Recurse -Force -Confirm:$false
   ```

5. Record whether the fixture was retained or removed. A retained fixture
   remains synthetic test material and must not be cited as Probe evidence.

## Minimum review sign-off

- All required keyboard, focus, non-color, 200%, placement/fallback,
  annotation-scope, screenshot, and integrity rows have a recorded result.
- Every Workbench row in section 10 (TH1 through PL1) has a recorded result.
- Every `FAIL` or `BLOCKED` has an actual observation, impact, and issue or
  follow-up owner.
- The review names the automated checks it supplements and does not claim
  that `probe-check`, the Test_Save procedure, or a real Probe_Session ran.
- The limitations of this manual review are explicit. Full WCAG validation
  still requires manual testing with assistive technologies and an expert
  accessibility review.
