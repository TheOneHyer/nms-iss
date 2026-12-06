# ADR-0001: License under GPL-3.0-or-later

- Status: Accepted
- Date: 2026-12-06
- Requirements: 9.1, 9.2, 25.2

## Decision

License ISS under the **GNU General Public License v3.0 or later (GPL-3.0-or-later)**. The repository's `LICENSE` file contains the unmodified GPL-3.0 text, and the Cargo workspace declares `GPL-3.0-or-later` as its license. Keep the license identifier and third-party notices consistent across source files, crates, and release artifacts.

This is a licensing decision only; no feature implementation is part of this record.

## Context

ISS is intended to be a fully open-source client-side mod, and it requires the separately distributed NMS.rs project, which is also GPL-3.0-or-later. The project also uses permissively licensed reference material and dependencies, including NMS.py and pyMHF under MIT. A single explicit project license makes the obligations for source and binary distribution clear and lets CI reject incompatible dependencies.

## Consequence

Distributors of ISS, including modified versions, must comply with GPL-3.0-or-later. Source and release packaging must preserve the license and third-party notices, and dependency license checks must remain part of `cargo deny check` in CI.

ISS must remain a separate work from NMS.rs rather than bundling or relicensing it. If a dependency's license cannot be used compatibly with GPL-3.0-or-later, that dependency must not be accepted; replacing the project license requires a superseding ADR.
