# RE notes conventions

Reverse-engineering notes record what ISS knows about No Man's Sky internals so later specs can rely on it. The notes are only useful if a reader can tell how much to trust each fact and on which game build it was established, so every entry carries a confidence tag, a Game_Build, and a source.

This file defines the format. It contains no game facts itself; seeded facts live in their own files (for example `inferred-baseline.md`, written by task 19).

## Required fields for every fact

Every recorded fact, however small, must include:

| Field | Meaning |
|-------|---------|
| `Tag` | One of **Confirmed**, **Inferred**, or **Unknown** (see below). |
| `Game_Build` | The Hello Games build the fact applies to, for example `186923`. Use `Unknown` when the build could not be read; never substitute the Steam depot build id. |
| `Source` | Where the fact came from: a reference clone path plus pinned commit, a Ghidra/x64dbg observation with the analysis date, a probe output file, or a named document. |
| `Date` | When the entry was written or last re-verified (`YYYY-MM-DD`). |

A fact without a tag, Game_Build, or source is incomplete and must not be committed.

## Additional fields (diagnosis-probes)

An entry may also carry the following fields. They are optional: entries written before they
were introduced, including every entry in `inferred-baseline.md`, remain valid without them.

| Field | Meaning |
|-------|---------|
| `Question` | The `DQ-NN` identifiers of the Diagnosis_Questions in `diagnosis-questions.md` that the entry answers, comma-separated. |
| `Method` | How the entry was produced: one of `reference`, `static-scan`, `ghidra`, `x64dbg`, or `probe`. |
| `Cross_Check` | A comparison of the entry's value with a value shown in the game's own UI on the Test_Save, for example `exosuit cargo shows 48 slots in the inventory UI; miCapacity read 48 (marker 3)`. A layout entry needs this field before it can be tagged Confirmed. |

### Probe citations

A Fact_Entry with `Method: probe` must name, in its `Source` or `Evidence`, the Session_Log path
(`probes/output/…/session.jsonl`), the Game_Build, and the `nmspy` version of the Probe_Session
that produced it. This citation rule applies only to an entry whose declared `Method` is `probe`;
entries with any other Method do not need it.

### Probe sessions with a Build_Mismatch

A Fact_Entry whose only evidence comes from a Probe_Session with a Build_Mismatch is tagged
**Inferred** unless its Evidence includes a check that does not depend on `nmspy` layouts, such
as a Signature_Scanner result or a value shown in the game's own UI. A mismatched session alone
never justifies **Confirmed**.

### Format enforcement

The format is enforced by the linter, `iss-tools re-lint`, which `./dev check` runs after the
other fast checks. It reports missing required fields, invalid tags, dates, builds, and methods,
unknown `Question` identifiers, missing probe citations, missing `Cross_Check` on Confirmed
layout entries, and empty histories. An entry that fails the linter must not be committed.

## Confidence tags

- **Confirmed** — Verified directly against the installed game build by a reproducible observation: a headless/Ghidra or x64dbg session, a read-only probe dump, or the doctor reading the installed files. The entry states how to reproduce the observation.
- **Inferred** — Derived from a reference source (NMS.rs, NMS.py, Kismet23_mods, vendor documentation) or from another fact, but not yet observed on the installed game. The source must name the clone path and pinned commit, or the document, it came from.
- **Unknown** — The value cannot be sourced, the installed build cannot be read, or sources disagree. Keep the entry as a tracked gap with what was tried; never fill it with a guess.

### How confidence changes with verification

Confidence moves only on evidence, and every move is recorded in the entry's history:

- **Unknown → Inferred**: a reference source or document supplies a value. Record the source and commit.
- **Inferred → Confirmed**: the fact is reproduced on the installed Game_Build with the method recorded in the entry (for example a Ghidra observation or a read-only probe). Record the Game_Build and the verification date.
- **Confirmed → Inferred** (or **Unknown**): a game update changes the build, the observation can no longer be reproduced, or a second source contradicts it. Do not silently keep a Confirmed tag across a build change; re-verify or downgrade with the reason.
- A contradicting observation is never deleted. Record both values, their builds and sources, and mark the fact `Unknown` until the disagreement is resolved.

When the game updates, entries stay build-specific: add a new observation for the new Game_Build rather than overwriting the old one, so history remains readable.

## Reusable entry format

Copy this block for each fact. Keep one fact per entry so tags and builds never get mixed.

```markdown
### <short fact title>

- Tag: Inferred
- Game_Build: 186923
- Source: reference/NMS.rs/<path/to/file> @ <pinned commit>
- Date: 2026-11-28
- Value: <the offset, signature, layout, or short statement; use "Unknown" if unsourced>
- Evidence: <how the source supports this, or the reproduction steps for Confirmed>
- Notes: <optional caveats, related entries, open questions>
- Question: <optional DQ-NN ids this fact answers>
- Method: <optional: reference | static-scan | ghidra | x64dbg | probe>
- Cross_Check: <optional comparison with the value shown in the game UI on the Test_Save>

History:
- 2026-11-28 — Inferred: seeded from <source>.
```

For a Confirmed entry, replace the `Source`/`Evidence` lines with the observation method and where its output lives, for example:

```markdown
- Source: Ghidra headless analysis of Binaries\NMS.exe, project in %TEMP%, <date>
- Evidence: instruction at <RVA> reads <operand>; reproduce with <steps>
```

For an Unknown entry, keep the title and set `Value: Unknown`, and describe in `Notes` what was tried and what would resolve it. Do not delete an Unknown entry to make the notes look complete.

## What may be committed

| Allowed | Examples |
|---------|----------|
| Offsets | RVAs, struct field offsets, vtable indices |
| Byte signatures | short hex patterns with wildcards and the build they were read from |
| Struct layouts | field names, types, sizes, and padding, as text or a small table |
| Short notes | a few sentences of explanation, source references, confidence history |
| Small excerpts | the minimum decompiled lines needed to justify a fact, paraphrased where possible |

## What must not be committed

| Prohibited | Reason |
|------------|--------|
| Game binaries (`NMS.exe`, DLLs, archives) | Copyrighted, large, and covered by `.gitignore` |
| Unpacked game data (`*.MBIN`, `*.pak`, extracted assets) | Same; generated from the install |
| Save files (`*.hg`) or anything copied out of the saves folder | Personal data and irrelevant to RE |
| Ghidra projects (`*.gpr`, `*.rep/`) | Large, machine-specific, and regenerable |
| Large decompiled listings | Commit only the short excerpt that supports a fact, with the address and build; regenerate the rest locally |

Reference clones under `reference/` are read-only and git-ignored; cite them by path and pinned commit rather than copying their source into these notes.

## File organization

- One topic per file, kebab-case name, for example `inventory-layout.md` or `nmsrs-hooked-functions.md`.
- Group related facts under headings inside the file; keep each entry in the format above.
- Name a file for the topic, not the build. Build-specific observations belong in the entries, not in a separate file per build.
- When a fact is superseded, keep the old entry and add the new observation with its own build and history rather than rewriting history.
- Any `Unknown` entry should name what would resolve it so the diagnosis-probes spec can pick it up.
