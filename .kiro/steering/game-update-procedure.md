---
inclusion: manual
---

# NMS game-update procedure

Use this procedure after No Man's Sky updates and before any probe, hook, packaging, or in-game test work. Treat the previous build's pins, offsets, signatures, hook targets, and compatibility conclusions as unverified until they are checked against the new installation.

## Safety rules

- Follow `#[[file:.kiro/steering/safety.md]]` and `#[[file:docs/testing/test-save.md]]`. All in-game testing uses a backed-up test save.
- Require explicit user confirmation before any command writes to the game installation or the saves folder. Never bypass or suppress the save-game guard. If a step needs such a write, show the exact paths and operation and wait for confirmation.
- Never produce, copy, install, or rename any artifact to `winhttp.dll`. If the doctor reports `Binaries\winhttp.dll`, treat it as a conflict and stop; do not remove or replace it without explicit confirmation.
- Preparation and automated verification in this procedure do not launch NMS.

## 1. Preserve and verify the current saves

Before restoring anything or running an in-game test, run:

```text
./dev backup-saves
```

Continue only when the command exits successfully and its manifest reports that every SHA-256 hash matched. Keep the backup outside the repository, game folder, and saves folder as the backup script requires. A failed or unverified backup is a stop condition.

If a restore becomes necessary, follow the test-save procedure rather than copying files manually. Steam Cloud handling, restore confirmation, and the pre-restore backup are covered there.

## 2. Detect the installed build and mismatches

Run the read-only doctor:

```text
./dev doctor
```

Review the console report, `.iss/doctor.json`, and `.iss/local.toml`:

- Record the reported `Game_Build` and its source. The Steam `buildid` is only a diagnostic and is not the Hello Games build number.
- Resolve missing or outdated required tools before continuing. The doctor's exit code and individual tool statuses are authoritative.
- Review NMS.rs presence, version, and loader identity; the `nmspy` version/match warning; ASI loader presence; and the `winhttp.dll` conflict status. An `nmspy` mismatch is a warning, not evidence of compatibility.
- If the build is `Unknown`, stop build-dependent compatibility work. Do not infer it from the Steam build id, an old `tools/tools.toml` pin, NMS.rs metadata, file dates, or an online guess. First restore reliable marker/version-resource detection.

## 3. Re-check NMS.rs and the probe environment

- Review the installed NMS.rs release and its reference source against the new `Game_Build`, including its stated target and hooked-function list. Do not run ISS probes or hooks against an installation whose NMS.rs compatibility is unknown. ISS must never overlap an NMS.rs hook or patch; see `#[[file:.kiro/steering/hooking-rules.md]]`.
- Installing, updating, removing, or replacing NMS.rs or an ASI loader writes to the game folder and therefore requires the confirmation safeguard above.
- For a reliably detected build, run `./dev probe-env` to select the matching `nmspy` release when one exists and verify imports. Follow `#[[file:.kiro/steering/probe-conventions.md]]`; setup must not launch the game.
- If no matching `nmspy` release exists, retain the script's explicit mismatch warning. The documented default pin is only a fallback, not a compatible pin; the Build_Mismatch then gates each probe session instead of blocking all probes. `./dev probe-run` exits unless the user passes `-AllowBuildMismatch`, runs the Signature_Scanner, and installs each Observe_Only_Hook only when its Signature_Catalog entry is `unique` for the current Game_Build and equals the signature `nmspy` uses; a failing hook is skipped with the reason recorded in the Session_Log. The Probe_Runner also stops when any hook `nmspy` installs itself is `ambiguous`, `missing`, or `invalid-target`.
- Facts whose only evidence comes from a Build_Mismatch Probe_Session stay Inferred unless an independent check that does not use the `nmspy` layouts, such as a Signature_Scanner result or a value shown in the game's own UI, supports them.
- Never pass a guessed build to `./dev probe-env`. If the build is `Unknown`, leave build-dependent work blocked; the setup script's documented Unknown-build fallback does not establish compatibility.

## 4. Re-check references and reverse-engineering facts

Run:

```text
./dev sync-reference
```

Review the resulting sources at the commits pinned in `reference/manifest.toml`; `#[[file:reference/README.md]]` explains the manifest and the read-only clone rules. Re-pin deliberately when adopting a reviewed upstream revision; do not treat a successful clone or fetch as proof that the source supports the new game build.

Re-read the seeded baseline `docs/re-notes/inferred-baseline.md` and any other relevant notes against the new build. Apply `#[[file:docs/re-notes/conventions.md]]`:

- Re-source each offset, signature, layout, import, and hooked-function claim before carrying it forward.
- Tag facts for the new `Game_Build` with their actual confidence and source. Prior-build confirmation does not automatically confirm a fact for this build.
- Record unsupported values as `Unknown`; never guess them. Keep game binaries, unpacked data, saves, Ghidra projects, and large decompiled listings out of Git.

## 5. Re-run verification

After any pin, documentation, code, or script change, run the relevant checks:

```text
./dev check
./dev test-scripts
```

`./dev check` is the shared fast-check entry point and includes the `winhttp.dll` artifact scan. Run `./dev ci` before pushing compatibility or tooling changes. Also confirm that no unexpected files under the game folder, saves folder, `.iss/`, `probes/output/`, or `reference/` clones entered Git.

Only after these checks pass may later work use `#[[file:docs/testing/checklist-template.md]]` for a confirmed, backed-up test-save run. Any failed required check, unresolved `winhttp.dll` conflict, unknown build needed by the task, or unverified save backup blocks that run.
