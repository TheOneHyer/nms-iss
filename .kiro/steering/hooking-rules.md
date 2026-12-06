---
inclusion: fileMatch
fileMatchPattern: ["crates/iss-game/**", "crates/iss-dll/**"]
---

# Hooking rules

These rules apply to every hook and patch in `crates/iss-game` and `crates/iss-dll`. The loader-and-skeleton and later feature specs implement them; the project-foundation spec installs no hooks.

## Target selection

- Never hook or patch a function NMS.rs already hooks or patches. Check the current NMS.rs source first; if the only suitable point is already owned, find another point or stop and ask. Two detours on one function break both mods.
- Identify a target by a unique signature or verified address, not by a guess. If the signature is not unique, or the expected bytes do not match, the feature stays off. Do not fall back to a nearby or similarly shaped function.
- Keep hooking and game-memory code Windows-gated in these crates. Do not add game or Windows dependencies to `iss-logic`.

## Patching and restoration

- Read the target bytes before writing and compare them with the expected original bytes. Write only after that check succeeds.
- Save the original bytes so the patch can be undone. Undo through the same checked write path: verify the current bytes, restore the saved bytes, and verify the result. Never leave an unverified or partial patch active.
- A failed check, write, or restore disables the affected feature and leaves the game running unpatched. Report the failure instead of retrying blindly.

## Hook lifecycle

- Install each hook once per process. Switch behavior on and off with atomic flags; do not repeatedly detour, unhook, and re-hook the same target.
- Forward every argument to the original function, including stack arguments and floating-point/vector arguments. Do not reconstruct the call with a guessed subset of the signature.
- Preserve the original return value and calling convention. Forwarding must not alter registers or stack state that the original call expects.

## Detour safety

- A detour must never panic. No `unwrap`, `expect`, indexing panic, or panic across the FFI boundary; catch and contain failures inside the detour and fall back to the original behavior.
- Use `try_lock` for shared state. If the lock is unavailable, skip the optional ISS work and call the original function rather than blocking or deadlocking the game thread.
- Keep detour work short and non-reentrant. Do not call back into a hooked function, allocate unnecessarily, perform file I/O, or wait on another thread from inside the detour.

## Logging

- Log each state change once: hook installed, feature enabled, feature disabled, patch applied, and patch restored. Do not log once per call or once per frame.
- Include the target, reason, and result needed to diagnose the transition. Keep per-call tracing out of normal logs.

## Verification

- Exercise hooks only through the loader-and-skeleton work and only against a backed-up test save, following `#[[file:docs/testing/test-save.md]]`.
- Before any in-game run, re-check NMS.rs compatibility and the target bytes for the installed Game_Build. A game update invalidates prior signatures until they are re-verified.
