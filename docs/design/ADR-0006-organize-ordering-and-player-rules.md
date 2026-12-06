# ADR-0006: Make organize deterministic and player-controlled

- Status: Accepted
- Date: 2026-12-06
- Requirements: 12.3, 12.4

## Decision

Organize is an **explicit, player-initiated operation**, never a background or automatic rearrangement. Its default processing order is deterministic: the player inventory first, then eligible containers in a stable, documented order with stable tie-breakers within each inventory.

Organize must obey the game's item-class, slot, stack, and capacity rules; must not modify player-protected slots or containers; and must leave an item in place when no valid destination exists. It must not drop items, overwrite an incompatible slot, or report success for a partially applied plan. A detailed category/order table and any configurable player preferences are deferred to the sort-and-organize spec, but they must preserve these rules.

## Context

Sorting across several inventories is only safe when the same starting state produces the same plan and every planned move is valid. Automatic moves, unstable container ordering, or ambiguous player preferences can make items appear to vanish and make failures difficult to reproduce. Player protection and game-native constraints are more important than maximizing the number of items moved.

## Consequence

The sort-and-organize spec must define the concrete default ordering and player-facing options before implementation, then cover them with deterministic logic tests and in-game tests on a backed-up test save. The operation must expose or log a clear result, including moves it declined to make.

If a plan cannot be completed safely, the implementation must stop without inventing a fallback destination. Adding automatic sorting, changing protected-slot semantics, or adopting a different cross-inventory order requires a superseding decision.
