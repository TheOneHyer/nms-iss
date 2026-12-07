# ADR-0010: Allow observe-only probe hooks

- Status: Accepted
- Date: 2026-12-06
- Requirements: 6.1, 6.2, 6.3, 6.4

## Decision

Probes in the `diagnosis-probes` spec may install **Observe_Only_Hooks**: pyMHF hooks that read and log only. The Probe_Library provides the only wrapper for them; each wrapper calls the original function with the original arguments and returns the original return value, so the game's arguments, return value, and memory stay unchanged.

Probes must not write game memory, change a hooked function's arguments or return value, call a game function, or write to the game installation or the saves folder. Probe output goes only to the git-ignored `probes/output/<session-id>/` area. Any hook that would need to do one of those things remains forbidden and requires a new reviewed decision and the normal explicit safety confirmation.

This decision supersedes the blanket hook prohibition in `.kiro/steering/probe-conventions.md` for Observe_Only_Hooks only. All other probe restrictions remain in force. Hook eligibility stays narrow: a hook installs only when its Signature_Catalog entry resolves uniquely on the Installed_Binary for the current Game_Build and equals the signature `nmspy` uses; otherwise the Probe_Library skips it and records the reason.

### nmspy internal hooks

Every Probe_Session loads `nmspy`'s internal mods, which install the following hooks before any probe hook. They are part of the framework, not probe hooks:

| Hook | Detour | What it does |
|------|--------|--------------|
| `cTkFSM::StateChange` | after | One-shot: maps the `cGcApplication` singleton from the `this` pointer, because `cGcApplication` derives from `cTkFSM`, and stores it in `nmspy`'s `gameData`. This is how probes obtain the application instance. |
| `cTkFSMState::StateChange` | after | Reads the new state id from its fixed-string argument, logs it, and dispatches pyMHF state-change callbacks for that state id. |
| `cGcApplication::Update` | before and after | Drives pyMHF's `MAIN_LOOP` custom callbacks once per frame: before callbacks in the before hook and after callbacks in the after hook. |
| `cGcTextChatInput::ParseTextForCommands` | before | Reads entered chat text, handles `nmspy`'s `/mod` and `/pymodlist` commands by dispatching pyMHF terminal-command (`tc::`) callbacks, and rewrites the message text shown by the game. |
| `cGcTextChatManager::Say` | before | Appends `nmspy`'s mod-command help lines to the game's invalid-command message. |

Probes register no chat commands and no terminal-command callbacks, and they add no callback to the chat hooks. The only callbacks they may register are `MAIN_LOOP` callbacks that read and log under the observe-only rules; no probe callback may change game behavior.

### Observing NMS.rs-owned functions

A Probe may observe a function that NMS.rs hooks or patches at its pinned commit only because the Probe_Runner refuses to start while an NMS.rs loader, an ASI loader, or a `winhttp.dll` conflict is present. With NMS.rs absent, no second detour framework runs in the same process, which is the conflict ADR-0003 guards against. The Session_Log records each such overlap.

This exception is for diagnosis probes only. It never extends to ISS hooks: loader-and-skeleton and later specs must still perform the ADR-0003 ownership check and must not detour or patch a function NMS.rs owns.

## Context

Several facts can only be observed when the game itself calls a function: native take order, reach-list changes, per-frame entry points, and scrolling. Static signature scans cannot establish those behaviors. The blanket hook ban in `probe-conventions.md` therefore blocked the dynamic half of the diagnosis approach while offering no runtime observation at all.

Two independent detours on one function can corrupt call flow and teardown, which is why ADR-0003 forbids shared hooks. Probe sessions avoid that condition by running only while NMS.rs is absent, and the Probe_Runner enforces the precondition before any hook installs. Observe-only hooks also contain their own failure: a hook body exception is caught and recorded, the body is disabled for the rest of the session, and the original function keeps running. The probe environment currently has a Build_Mismatch (`nmspy` `187080.0` against Game_Build `187408`), so per-hook signature checks, not the version label, decide whether a hook may install.

## Consequence

Probe sessions may now observe runtime behavior, but only through the Probe_Library wrapper, and every session log records installed, skipped, and overlapping hooks so that the evidence shows which observations actually ran. A crash or a skipped hook yields missing evidence, never a fabricated result; facts stay tagged Inferred or Unknown until the required evidence exists.

The decision does not make probes a modding sandbox. Adding a write path, a game function call, argument or return changes, chat-command registration, or any callback that alters behavior requires a superseding decision and, where it touches saves, the backed-up test-save procedure. ISS itself still installs no hooks in this spec, and later ISS hook work remains bound by ADR-0003 and the NMS.rs ownership catalog.
