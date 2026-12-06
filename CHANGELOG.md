# Changelog

All notable changes to ISS (Inventory Search and Sort) are documented in this
file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Repository scaffold: directory layout, ignore/search/line-ending rules,
  per-directory READMEs, and the `./dev` WSL-to-Windows tool bridge
  (`tools/dev.ps1`).
- Developer toolchain installer (`tools/install-devtools.ps1`) with the
  machine-readable inventory `tools/tools.toml` and generated
  `docs/tools.md`, plus Kiro extension recommendations and settings.
- Cargo workspace (Rust edition 2024, MSVC) with the `iss-logic`, `iss-game`,
  `iss-dll`, and `iss-tools` crate skeletons.
- `winhttp.dll` artifact guard: `iss-tools scan-artifacts` runs as part of
  `./dev check` and CI.
- Read-only environment doctor (`iss-tools doctor`) with tool, game-build,
  NMS.rs, loader, and conflict checks.
- Save safety tooling: `backup-saves.ps1`, `restore-saves.ps1`, and the
  path-guard script with the save-game and fast-check guardrail hooks.
- Licensing and status documents: `LICENSE` (GPL-3.0-or-later),
  `THIRD-PARTY-NOTICES`, `README.md`, and `CONTRIBUTING.md`.

[Unreleased]: https://github.com/<user>/nms-iss/commits/main
