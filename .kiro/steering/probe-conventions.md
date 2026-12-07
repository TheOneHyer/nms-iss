---
inclusion: fileMatch
fileMatchPattern: ["probes/**"]
---

# Probe conventions

Probes are diagnosis tools for the read-only `diagnosis-probes` work. They observe game state; they do not modify it.

- Probes are read-only. Never write game memory, change save files, or write under the game installation or the saves folder. The only permitted hooks are Observe_Only_Hooks installed through the Probe_Library under `#[[file:docs/design/ADR-0010-observe-only-probe-hooks.md]]`; each calls the original function with the original arguments and returns the original return value. Never patch a game function outside that wrapper, change a hooked function's arguments or return value, call a game function, register chat commands, or add callbacks that change game behavior. Any other exception needs its own reviewed decision and the safety confirmation in `#[[file:.kiro/steering/safety.md]]`.
- Install an Observe_Only_Hook only when its Signature_Catalog entry resolves uniquely on the Installed_Binary for the current Game_Build and its signature equals the one `nmspy` uses; otherwise skip it and record the reason. A Probe may observe an NMS.rs-owned function only because the Probe_Runner refuses to start while an NMS.rs loader, an ASI loader, or a `winhttp.dll` conflict is present; this exception never extends to ISS hooks.
- Write probe output only to the git-ignored `probes/output/` folder. Do not write output beside the probe source, into the repository elsewhere, into the game folder, or into the saves folder. Keep generated dumps and logs out of Git.
- Pin NMS.py (`nmspy`) to the installed Game_Build. Use `tools/setup-probe-env.ps1` (through `./dev probe-env`) to select a published `nmspy==<Game_Build>.0` and the `pymhf` version it requires; do not hand-edit a version into the virtual environment.
- Treat the Game_Build as unknown until the doctor establishes it from the game executable. Never substitute the Steam depot build id or guess a build. When the build is unknown or has no matching release, the setup script's documented default pin is only a fallback; report the mismatch and do not treat the probe environment as build-compatible.
- Verify the environment by importing `nmspy` and `pymhf` only. Probe setup and import checks must never call `run_module`, launch NMS, or load a mod into the game.
- Keep reusable probe configuration in `probes/`, with the virtual environment at the git-ignored `probes/.venv/`. Do not install probe dependencies into the system Python.
