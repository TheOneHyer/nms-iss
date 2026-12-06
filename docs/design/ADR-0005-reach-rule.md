# ADR-0005: Restrict actions to containers in reach

- Status: Accepted
- Date: 2026-12-06
- Requirements: 12.3, 12.4

## Decision

Only containers that are **in reach of the player through normal gameplay in the current location** are eligible for ISS storage actions. Search and the take-only grid must not grant remote access through walls, across the current area, or to containers whose reachability cannot be established.

Use the game's own reachability/interaction conditions rather than inventing a global inventory view. The diagnosis-probes spec must establish and record how the game determines that a container is in reach, including any relevant Game_Build-specific limits. Until that behavior is confirmed, the exact range, line-of-sight, and area semantics remain **Unknown** and must not be guessed in implementation.

## Context

The intended feature is an extension of what the player can legitimately do at a storage location, not an unrestricted remote-storage browser. Treating stale or distant container data as actionable could make the UI claim an item is available when the game cannot complete the transfer.

## Consequence

The set of actionable containers can change as the player moves or as the game's interaction state changes. The UI must derive eligibility from the diagnosed reach rule, exclude a container when reachability is uncertain, and re-check reachability before acting.

Later specs must test boundary and failure cases against a backed-up test save. Any broader reach behavior, such as a deliberately supported remote-storage feature, would be a new product decision and would require evidence that it preserves the game's intended constraints.
