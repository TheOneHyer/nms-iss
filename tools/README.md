# tools/

Developer scripts and the tools inventory.

- `dev.ps1`: the task dispatcher behind the `./dev` shim (the single WSL→Windows bridge).
- Setup and safety scripts: tool installer, save backup and restore, reference sync, probe environment setup.
- `guard/`: the path-guard script used by the save-game guardrail hook.
- `tests/`: Pester 5 tests for these scripts. Tests use temporary folders only, never the real saves.
- `tools.toml`: machine-readable tools inventory (purpose, minimum and recorded versions, official source).
