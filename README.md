# ISS - Inventory Search and Sort

A client-side quality-of-life mod for No Man's Sky on PC: search, quick sort,
and organize for inventory grids, built on a safety bar that keeps your saves
intact.

## Status

**Pre-alpha. Not for players.** ISS is early groundwork: the development
environment, tooling, and reverse-engineering notes. There is no player-facing
feature and no release yet. Do not install it to play.

## Requirements

ISS requires [NMS.rs](https://github.com/skythebro/NMS.rs) to be installed
separately as the mod loader and hooking framework. ISS ships as its own
artifact and is loaded by NMS.rs; it never replaces, bundles, or modifies
NMS.rs.

- Platform: Windows PC (Steam) only for now.
- License: GPL-3.0-or-later. See [LICENSE](LICENSE) and
  [THIRD-PARTY-NOTICES](THIRD-PARTY-NOTICES).

## Build

ISS builds with the native Windows MSVC Rust toolchain through a single
WSL-to-Windows bridge. From the repository root:

```bash
./dev check    # fast checks: format, clippy, tests, winhttp artifact scan
./dev build    # build the workspace (development profile)
```

Other tasks include `./dev test`, `./dev fmt`, `./dev deny`, and `./dev ci`.
See [docs/tools.md](docs/tools.md) for the required tools and
[CONTRIBUTING.md](CONTRIBUTING.md) for full developer setup.

## Layout

- `crates/` - the Cargo workspace (`iss-logic`, `iss-game`, `iss-dll`,
  `iss-tools`).
- `probes/` - read-only Python diagnosis probes (NMS.py / pyMHF).
- `tools/` - PowerShell 7 scripts for install, checks, save backup and restore.
- `docs/` - tools inventory, roadmap, decision records, RE notes, and test
  procedures.
- `reference/` - read-only, uncommitted clones of NMS.rs, NMS.py, and
  Kismet23/nms-inventar-mods.

## License

ISS is free software licensed under the GNU General Public License, version 3
or later (GPL-3.0-or-later). See [LICENSE](LICENSE).

Third-party projects and their licenses are listed in
[THIRD-PARTY-NOTICES](THIRD-PARTY-NOTICES).
