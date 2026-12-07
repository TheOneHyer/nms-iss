# Loading relationship with NMS.rs

Source review of the pinned NMS.rs source and documentation for the ISS loading relationship.
The pin is `9ebeada9bb78a0d370714909fef8481f113e3e80`, NMS.rs 4.0.11 for Game_Build `187408`
(`reference/manifest.toml`, `reference/NMS.rs/README.md`, and
`reference/NMS.rs/rust/crates/nms-launcher/src/files.rs`).

No game binary was run and no loader was installed during this review. Reference-only facts are
therefore **Inferred**, not **Confirmed**. The in-game ASI tests reported in NMS.rs's own
`docs/asi-plugin.md` are third-party evidence, not ISS reproduction. No game binary, decompiled
listing, save, or loader artifact is included here.

Automated `re-lint` verification is pending task 5.1: `tools/dev.ps1` does not yet expose that
command. The entries below were manually checked against `docs/re-notes/conventions.md`.

## Separate mod DLL loading

### NMS.rs registers its built-in mods rather than loading separate mod DLLs

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/rust/crates/nms-proxy/src/lib.rs` (`DllMain`),
  `reference/NMS.rs/rust/crates/nms-proxy/src/boot.rs` (`run`), and
  `reference/NMS.rs/rust/crates/nms-mods/src/lib.rs` (`MODS`, `register`, `is_installed`) at
  `9ebeada9bb78a0d370714909fef8481f113e3e80`; `reference/NMS.rs/docs/how-it-works.md` at the
  same commit.
- Date: 2026-12-06
- Value: The pinned NMS.rs loader starts its own boot thread and registers the compile-time Rust
  mod constructors in `nms_mods::MODS`. A folder under `GAMEDATA\MODS\<mod>` enables or disables
  one of those built-in mods; it is not a third-party DLL discovery or registration mechanism.
  The reviewed source and docs provide no mechanism, file-location rule, or load-order API by
  which NMS.rs loads a separate ISS DLL.
- Evidence: `DllMain` only starts `boot::run`. `boot::run` creates the registry and calls
  `nms_mods::register`; `register` iterates the fixed `MODS` table, whose entries are Rust
  function pointers compiled into NMS.rs. `how-it-works.md` likewise describes registration of
  the mods in `crates/nms-mods`. The reviewed loader and mod-registration paths contain no
  third-party DLL discovery step. This is evidence about the stock source at this pin, not a
  claim about an undocumented or modified NMS.rs build.
- Notes: `GAMEDATA\MODS` content loading and AMUMSS/UI merging must not be confused with native
  DLL loading. The exported NMS.rs detour entry points belong to its hook implementation and are
  not a documented external mod-loading API.
- Question: DQ-30
- Method: reference

History:
- 2026-12-06 — Inferred: established from the pinned NMS.rs loader and static mod-registration source.

## ASI-loader coexistence

### An ASI loader can coexist with NMS.rs by loading NMS.rs itself as `nms_rs.asi`

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/docs/asi-plugin.md`, `reference/NMS.rs/docs/players.md`,
  `reference/NMS.rs/release.py` (`ASI_FILE`, `ASI_README`, `make_asi_zip`), and
  `reference/NMS.rs/rust/crates/nms-launcher/src/proxy.rs` (`asi_target`, `asi_warnings`) at
  `9ebeada9bb78a0d370714909fef8481f113e3e80`. The ASI document cites
  `ThirteenAG/Ultimate-ASI-Loader` master `source/loader/main.cpp`, `startup/startup.cpp`,
  `core/loader.cpp`, and `plugins/plugins.cpp`, read by the NMS.rs author on 2026-11-26.
- Date: 2026-12-06
- Value: ASI-loader coexistence is documented for NMS.rs's own loader: Ultimate ASI Loader (UAL)
  can remain `Binaries\xinput9_1_0.dll` while NMS.rs is installed as `Binaries\nms_rs.asi`.
  If `LoadFromScriptsOnly=1`, the NMS.rs manager places it at `Binaries\scripts\nms_rs.asi`.
  This establishes a supported route for the NMS.rs ASI artifact, not a supported route for a
  separate ISS DLL or for an arbitrary DLL named `iss_dll.dll`.
- Evidence: `docs/asi-plugin.md` reports that UAL calls `LoadLibraryW` on `.asi` plugins and that
  NMS.rs needs no `InitializeASI` export because its `DllMain` starts the same boot thread as the
  proxy builds. `players.md` documents the ASI zip and preservation of the existing UAL file.
  `release.py` builds that archive with `Binaries/nms_rs.asi` and without
  `Binaries/xinput9_1_0.dll`. `asi_target` chooses the loader folder, or `scripts` for a
  scripts-only configuration, so NMS.rs loads before later UAL plugin folders. NMS.rs's document
  reports two Windows in-game runs with UAL, including one beside Imperial Galactic Map; those
  runs and the cited UAL source were not independently reproduced by ISS and do not name an ISS
  DLL-loading interface.
- Notes: Do not shorten this fact to "an ASI loader supports a separate ISS DLL". The supported
  plugin here is `nms_rs.asi`, built from the `as-asi` feature. A later ISS route would need its
  own independent support evidence and a backed-up test-save verification.
- Question: DQ-31
- Method: reference

History:
- 2026-12-06 — Inferred: recorded the documented UAL/NMS.rs coexistence route and its limits.

## Loader names and the ISS artifact

### NMS.rs loader names avoid `winhttp.dll`, but none establishes an `iss_dll.dll` route

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/README.md` (build/release section), `reference/NMS.rs/release.py`
  (`PROXY_DLL`, `PROXY_VARIANTS`, `ASI_FILE`), `reference/NMS.rs/docs/how-it-works.md`,
  `reference/NMS.rs/docs/players.md`, and `reference/NMS.rs/docs/asi-plugin.md` at
  `9ebeada9bb78a0d370714909fef8481f113e3e80`; ISS naming decision in
  `docs/design/ADR-0002-loader-file-name.md`.
- Date: 2026-12-06
- Value: The loader filenames packaged by this NMS.rs pin are `Binaries\xinput9_1_0.dll` (the
  default proxy), `Binaries\winmm.dll` and `Binaries\version.dll` (alternate proxies), and
  `Binaries\nms_rs.asi` (the ASI build). None of those NMS.rs release artifacts is
  `winhttp.dll`, and none is `iss_dll.dll`. The source review establishes no loading route that
  keeps an ISS artifact named `iss_dll.dll` loadable. Renaming ISS to an NMS.rs proxy or ASI
  filename is not an established supported route: those names belong to the separately installed
  NMS.rs loader and have its exports, markers, and manager ownership rules. ISS therefore keeps
  its build output named `iss_dll.dll` and must never produce `winhttp.dll`; a loadable deployment
  name and route remain unresolved.
- Evidence: `how-it-works.md` identifies `xinput9_1_0.dll` and `winmm.dll` as names imported by
  `NMS.exe`, and `version.dll` as a name reached through PlayFab, DLSS, and Streamline DLLs
  loaded by the game. `release.py` packages exactly the three proxy names plus `nms_rs.asi`;
  `players.md` warns that only one mod can own a given proxy filename. `asi-plugin.md` records
  that UAL itself has a `winhttp` build among its possible names, but that is not an NMS.rs
  loader filename and does not make `winhttp.dll` permissible for ISS. ADR-0002 independently
  requires `iss_dll.dll` and forbids a `winhttp.dll` artifact.
- Notes: This entry records naming compatibility only. It does not supply a loader for
  `iss_dll.dll`, and it does not authorize a future rename. Any deployment name other than the
  build output requires a separate decision and independent verification. The import surfaces
  above come from NMS.rs source/docs; this task did not independently inspect the Game_Build
  187408 import table. The ASI document's direct-import observation explicitly names build
  186923, so it is not treated here as fresh 187408 verification.
- Question: DQ-31, DQ-32
- Method: reference

History:
- 2026-12-06 — Inferred: enumerated NMS.rs release names and separated them from the unresolved ISS route.

## Unresolved ISS loading route

### Supported loading of a separate ISS DLL remains Unknown

- Tag: Unknown
- Game_Build: 187408
- Source: pinned-source review recorded in this file at NMS.rs
  `9ebeada9bb78a0d370714909fef8481f113e3e80`; `docs/design/ADR-0002-loader-file-name.md` and
  `docs/design/ADR-0003-require-nms-rs-without-shared-hooks.md`.
- Date: 2026-12-06
- Value: Unknown
- Evidence: The pinned NMS.rs source has a static built-in mod registry, and its documented
  external-loader support loads `nms_rs.asi`, not a separate ISS DLL. No supported route for
  `iss_dll.dll`, or for another independently verified ISS deployment name, was established by
  this review. No in-game loader experiment was run.
- Notes: This is the loading-route blocker for `loader-and-skeleton` (DQ-30 through DQ-33). To
  resolve it, obtain a supported, documented external-mod mechanism from NMS.rs or independently
  verify a different mechanism that preserves NMS.rs as the required separate loader/framework,
  never shares its hooks, and uses neither `winhttp.dll` nor an export-less collision with a
  system DLL. Verify load order and coexistence on Game_Build 187408 with the backed-up Test_Save
  before raising confidence. Until then, an ASI-loader route is not an approved ISS route and
  `iss_dll.dll` remains the required build artifact name.
- Question: DQ-30, DQ-31, DQ-32, DQ-33
- Method: reference

History:
- 2026-12-06 — Unknown: no supported separate-ISS-DLL route was established from the pinned source and docs.
