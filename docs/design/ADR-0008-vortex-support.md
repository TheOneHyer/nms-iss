# ADR-0008: Support standard Vortex deployment

- Status: Accepted
- Date: 2026-12-06
- Requirements: 12.3, 12.4

## Decision

When releases begin, ISS will support installation through **Vortex's standard mod-archive deployment** and will also support a documented manual installation. Vortex is an installation path, not a runtime dependency of ISS.

The release archive must have a deterministic layout that Vortex can deploy to the intended ISS/mod location without silently replacing or modifying NMS.rs. NMS.rs remains a separately installed and documented prerequisite. The current plan does not require a custom Vortex extension, a Vortex-only API, or direct edits to Vortex's internal state.

The exact archive layout, deployment mapping, and Vortex/manual install tests are deferred to packaging-and-release; project-foundation does not implement or claim completed Vortex support.

## Context

Vortex is a common way for No Man's Sky players to install and manage mods, while some players prefer manual installation. Supporting both avoids making a specific mod manager part of the mod's runtime. A predictable archive layout is also necessary for safe enable, disable, update, and uninstall behavior.

## Consequence

Packaging work must verify both installation routes and must ensure ISS files do not overwrite NMS.rs files or another mod's loader. Release notes must state the NMS.rs prerequisite and the supported installation steps.

If standard deployment cannot represent the required layout safely, packaging-and-release must revisit this decision before introducing a custom extension or manager-specific behavior. The foundation's doctor only reports Vortex-related deployment facts as diagnostics; it does not modify a Vortex installation.
