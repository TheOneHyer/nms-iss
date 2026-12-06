# ADR-0009: Diagnose from sourced, build-specific evidence

- Status: Accepted
- Date: 2026-12-06
- Requirements: 13.1, 13.2, 13.3, 21.1, 21.2, 21.5, 23.1, 23.5

## Decision

Use a layered, **evidence-first diagnosis approach** before implementing game-memory behavior:

1. Read the pinned NMS.rs, NMS.py, and other reference sources to form hypotheses and identify existing hooks.
2. Use read-only, NMS.py/pyMHF-based probes to observe the installed Game_Build, writing output only to the git-ignored probe output area. Pin `nmspy` to the installed Game_Build when a matching release exists.
3. Use Ghidra for static analysis and x64dbg for dynamic analysis only when source and probes leave a question unresolved.
4. Record each resulting fact as **Confirmed**, **Inferred**, or **Unknown**, with its Game_Build and source. Never present an inferred offset, signature, or layout as confirmed without verification.

The current spec installs and smoke-tests the tools only. Ghidra's smoke test uses a small non-game binary; no probe launches the game, and no diagnosis result is implemented as a game hook here.

## Context

Game updates can invalidate offsets, signatures, and behavior. NMS.py releases are build-specific, and static analysis alone cannot establish whether an item move is safe under live game conditions. A single observation without a source or build number is difficult to reproduce and dangerous to reuse.

## Consequence

Diagnosis work produces reviewable notes and reproducible probe output before feature code. Later specs must cite the relevant notes and re-check them after a game update; an Unknown value stays Unknown until evidence is available.

This approach trades early experimentation for safer, auditable implementation. If a probe would need to write to the game or saves, it stops being a read-only diagnosis task and requires the normal explicit safety confirmation and the backed-up test-save procedure.
