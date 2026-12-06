# ADR-0003: Require NMS.rs and never share its hooks

- Status: Accepted
- Date: 2026-12-06
- Requirements: 9.5, 11.3

## Decision

**NMS.rs is a required, separately installed mod and the loader/hooking framework for ISS.** ISS ships as its own artifact, is loaded by NMS.rs, and never replaces, bundles, or modifies NMS.rs.

ISS must not share, overlap, or detour a game function that NMS.rs already hooks or patches. Before hooking any function, later implementation work must check the pinned NMS.rs source and the running installation. If the apparent hook point is already owned by NMS.rs, ISS must find a different point; if no safe alternative is established, the affected feature stays off and the conflict is raised for a decision.

## Context

Two independent detours on the same function can corrupt call flow, argument forwarding, and teardown, breaking both mods. NMS.rs also already provides loader and compatibility behavior that ISS should not duplicate. The reference clone and the doctor's NMS.rs detection exist to make this boundary inspectable.

## Consequence

NMS.rs installation and compatibility are prerequisites, documented in the player-facing notices when releases begin. Hook work must include an NMS.rs ownership check before implementation, and any unavoidable overlap stops that feature rather than being hidden behind a load-order workaround.

ISS remains responsible only for its own hooks and state. Updates to NMS.rs or the game can invalidate a chosen hook point, so the update procedure must re-run the ownership check.
