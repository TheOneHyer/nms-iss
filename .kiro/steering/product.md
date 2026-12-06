---
inclusion: always
---

# Product

ISS (Inventory Search and Sort) is a client-side quality-of-life mod for No Man's Sky. It adds search and sorting to inventory grids. All work so far is development environment and reverse-engineering groundwork; there is no player-facing feature yet.

- Status: **pre-alpha, not for players**. Do not describe ISS as released or ready to install.
- Platform: Windows PC (Steam) only for now. See `#[[file:docs/roadmap.md]]` for the planned spec sequence and scope.

## NMS.rs is required

ISS requires [NMS.rs](https://github.com/skythebro/NMS.rs) to be installed separately as the mod loader and hooking framework. ISS ships as its own artifact and is loaded by NMS.rs; it never replaces, bundles, or modifies NMS.rs.

- Never share or overlap NMS.rs hooks. Before hooking any game function, check whether NMS.rs already hooks or patches it; if it does, find another point or ask. Two mods detouring the same function will break both.
- ISS hooks only what it needs, in its own crate (`crates/iss-game`, `crates/iss-dll`). See `hooking-rules.md` for the hook discipline that applies to that code.
- ISS is GPL-3.0-or-later and NMS.rs is a separate GPL-3.0-or-later project; see `#[[file:THIRD-PARTY-NOTICES]]` for the licensing relationship.

## What belongs in this repo

Development environment, pure logic, tooling, documentation, and probes. Game binaries, unpacked game data, saves, and decompiled game code never belong here; see `structure.md` and `safety.md`.
