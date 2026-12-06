# ADR-0004: Use a take-only grid

- Status: Accepted
- Date: 2026-12-06
- Requirements: 12.3, 12.4

## Decision

The search/results grid is **take-only** in its first form. It presents items from the player inventory and eligible storage containers, and a take action may move an item from an eligible container into a valid player-owned inventory slot. It is not a general two-way storage editor.

The grid does not support placing items into containers, arbitrary container-to-container transfers, free-form rearrangement of remote storage, or any action the game cannot complete through a valid item-taking path. Organize operations are separately constrained by ADR-0006; the take-only grid does not implicitly authorize them.

## Context

Moving items into and between containers has different slot, capacity, stack, and persistence behavior from taking an item into the player inventory. A read-only presentation plus a narrowly scoped take action provides useful search and retrieval without pretending to reproduce the game's full inventory UI. Diagnosis must establish the safe taking path before it is implemented.

## Consequence

The search-and-grid spec must define which results are actionable and must disable or omit actions that the take-only rule does not permit. Later two-way or cross-container behavior requires its own decision and verified game mechanics.

This boundary reduces the risk of item duplication, loss, or writes to an unintended container. It also means that a visually complete grid is not sufficient evidence that an action is safe; each action must use the diagnosed item-taking method and surface failure without changing the item state.
