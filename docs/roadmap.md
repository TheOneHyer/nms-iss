# ISS roadmap

## Status

**project-foundation** is the current spec. It establishes the development environment, repository, safety tooling, documentation, and reverse-engineering groundwork. It does not implement a player-facing feature or load anything into No Man's Sky.

Every spec after project-foundation is **planned, subject to change, and not built in this spec**. The order below is the intended sequence, not a commitment that the scope or boundaries of a later spec cannot change. Diagnosis results may move work between later specs or add a spec, but a change to a recorded product decision requires a new or superseding decision record under `design/`.

## Planned sequence

### 1. project-foundation (current)

Create the reproducible Windows development environment, the four-crate Cargo workspace, save-safety tooling, the read-only environment doctor, guardrail hooks, the probe environment, read-only reference clones, reverse-engineering tools, and CI. Establish the product and safety decisions that later specs must follow.

### 2. diagnosis-probes

Use reference sources, read-only NMS.py/pyMHF probes, and reverse-engineering notes to establish the game-build-specific facts needed by the features: inventory and storage layouts, the picker and scrolling behavior, containers in reach, item-taking paths, and which functions NMS.rs already hooks or patches. Record each fact with its confidence, Game_Build, and source.

### 3. loader-and-skeleton

Implement the runtime loading and hook skeleton for the artifact produced by ISS, using the established NMS.rs relationship. Install only the required hooks, apply the hook-safety rules, and verify lifecycle behavior against a backed-up test save. No search, sort, or organize feature is implied by this skeleton.

### 4. search-and-grid

Add inventory search and the take-only results grid over the player inventory and containers that satisfy the reach rule. Add the safety behavior needed to keep every displayed action consistent with what the game can actually perform.

### 5. sort-and-organize

Add explicit quick-sort and organize operations using the recorded ordering, stack, capacity, and player-protection rules. The implementation must make every item movement deterministic, valid, and recoverable under the test-save procedure.

### 6. packaging-and-release

Produce and verify the distributable artifacts, the supported manual and Vortex installation paths, release documentation, third-party notices, and the release checks. This is also where a release workflow and any player-facing packaging details are finalized; they are not implemented by project-foundation.

## Decision records

The decisions that constrain these planned specs are recorded in [`design/`](design/):

- [ADR-0001: License under GPL-3.0-or-later](design/ADR-0001-gpl-3-0-or-later-license.md)
- [ADR-0002: Keep the crate loader filename `iss_dll.dll`](design/ADR-0002-loader-file-name.md)
- [ADR-0003: Require NMS.rs and never share its hooks](design/ADR-0003-require-nms-rs-without-shared-hooks.md)
- [ADR-0004: Use a take-only grid](design/ADR-0004-take-only-grid.md)
- [ADR-0005: Restrict actions to containers in reach](design/ADR-0005-reach-rule.md)
- [ADR-0006: Make organize deterministic and player-controlled](design/ADR-0006-organize-ordering-and-player-rules.md)
- [ADR-0007: Target Windows PC Steam only](design/ADR-0007-platform-scope.md)
- [ADR-0008: Support standard Vortex deployment](design/ADR-0008-vortex-support.md)
- [ADR-0009: Diagnose from sourced, build-specific evidence](design/ADR-0009-diagnosis-approach.md)
- [ADR-0010: Allow observe-only probe hooks](design/ADR-0010-observe-only-probe-hooks.md)
