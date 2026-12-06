# Inferred RE baseline

Seeded by project-foundation task 19 on 2026-12-06. This is a navigation baseline for the
diagnosis-probes spec, not a set of facts verified against the installed game.

## Scope, confidence, and build context

- `docs/re-notes/conventions.md` is the format authority. Every entry below is tagged
  **Inferred** as required by Requirement 13.4 and task 19. Nothing here is marked Confirmed.
- The clones were read only at the commits recorded in `reference/manifest.toml`; no clone file was
  changed. No Man's Sky was not run, no probe was run, and no game binary, save, unpacked archive,
  Ghidra project, dump, or decompiled listing was created or copied into the repository.
- The design records an installed Game_Build of **186923**, but task 19 did not independently read
  the installed game. The `Game_Build` field below therefore names the build targeted or reported
  by the cited source, not a claim that ISS has verified the fact on 186923.
- The source versions differ: NMS.rs 4.0.11 at this pin declares Game_Build **187408**
  (`reference/NMS.rs/rust/crates/nms-launcher/src/files.rs:15`), NMS.py declares package version
  **187080.0** (`reference/NMS.py/pyproject.toml:30`), and Kismet23's README reports testing on
  **184271**. Comments in those
  sources sometimes refer to still older builds; those comments are preserved in Notes rather than
  presented as fresh verification.
- Kismet23 comments saying that a value was checked "in game" are third-party reports. They remain
  Inferred here because this task did not reproduce those observations.
- Where the references do not provide an adequate source, `Value` is **Unknown** and Notes names
  the gap. Such an entry is a tracked source gap, not permission to guess or to treat an Unknown
  value as an inferred game behaviour.

Source paths below are relative to the repository root. The pinned commits are:

- NMS.rs: `9ebeada9bb78a0d370714909fef8481f113e3e80`
- NMS.py: `c6aa9494d0e10b43f3a0144fc87bd8f20934a448`
- Kismet23/nms-inventar-mods: `cad0470249e1ef75f11507072186c4a309474061`

## Storage-container inventory facts

### Storage containers occupy inventory kinds 12 through 21

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/rust/crates/nms-mods/src/craft_from_storage/lists.rs:7` and
  `game.rs:303-326` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: NMS.rs treats inventory kind IDs `0x0C..0x15` inclusive (Rust range `0x0C..0x16`) as
  Storage Container chests. `reachable_chests()` returns these kind IDs, removes duplicates, and
  caches the result for `REACH_SECONDS` (0.5 seconds). The ten kinds are ten logical storage
  inventories, not necessarily ten physically nearby objects.
- Evidence: `CHESTS` is the range above; `chest_kinds`/`filter_chests` retain only that range;
  `reachable_chests()` collects base and freighter results, calls `dedup_keep`, and caches the list.
- Notes: This is an inventory-kind fact. It does not establish that every kind 12 through 21 is
  always loaded, reachable, or safe for ISS to act on. Re-check the range on 186923.

History:
- 2026-12-06 — Inferred: seeded from the NMS.rs signature/runtime source at the pinned commit.

### Kismet23 maps mInventories[12..21] to ten named storage containers

- Tag: Inferred
- Game_Build: 184271
- Source: `reference/nms-inventar-mods/mods/lager_werkzeuge.py:48-49,98-100` and
  `mods/inventarsuche.py:64-78,1639-1651` @ `cad0470249e1ef75f11507072186c4a309474061`;
  build report at `reference/nms-inventar-mods/README.md:16-21` at the same commit.
- Date: 2026-12-06
- Value: Kismet23 defines `CONTAINERS = range(12, 22)` and labels those entries
  `Lagercontainer 0` through `Lagercontainer 9`. Its broader labels in `INVENTORY_LABELS` are
  0 = exosuit,
  1 = exosuit technology, 2 = exosuit cargo, 3 = multi-tool, 7 = freighter, 8 = freighter
  technology, 26 = nutrient-processor ingredient storage, and 32 = corvette storage.
- Evidence: `lager_werkzeuge.py` accesses `gameData.player_state.mInventories[12 + n]` for the
  ten containers and resolves drawn inventory pointers against those same slots
  (`_container_index`, lines 455-465). `inventarsuche.py` enumerates all `mInventories` entries
  and uses the labels above.
- Notes: The 26/32 labels and the "in game confirmed" comments are Kismet23's claims, not ISS
  verification. The Kismet comment at `lager_werkzeuge.py:48-49` says the game itself cannot
  display more distant storage containers in that screen, while the mod can switch among all ten
  because the player's container inventories are always loaded. That is a warning against treating
  loaded data as proof of reachability.

History:
- 2026-12-06 — Inferred: seeded from Kismet23's source and its third-party test report.

### Storage container names live in the common inventory-store structure

- Tag: Inferred
- Game_Build: 187080
- Source: `reference/NMS.py/nmspy/data/types.py:804-826` @
  `c6aa9494d0e10b43f3a0144fc87bd8f20934a448`; version at `reference/NMS.py/pyproject.toml:30`
  at the same commit.
- Date: 2026-12-06
- Value: `cGcInventoryStore` has `_total_size_ = 0x248`. `mInventoryName` is a
  `cTkFixedString0x100` at offset `0x104`; the NMS.py comment says it is often empty and is
  `BLD_STORAGE_NAME` for building inventories. NMS.rs independently names a storage name offset
  `STORE_NAME_AT = 0x104` (`craft_from_storage/lists.rs:24`, Game_Build 187408).
- Evidence: The field is part of the same `cGcInventoryStore` used for the player inventory array,
  so a storage entry can be read through the common store layout rather than through the separate
  exported `cGcInventoryContainer` data-table type.
- Notes: Kismet23's `_store_name` strips NULs and ignores `BLD_STORAGE_NAME` when building labels
  (`inventarsuche.py:1619-1623,1640-1650`, Game_Build 184271). Custom-name encoding and the exact
  display fallback on 186923 remain to be checked.

History:
- 2026-12-06 — Inferred: seeded from NMS.py, with the NMS.rs offset as a cross-source note.

## Inventory layout offsets

### cGcPlayerState inventory arrays and their strides

- Tag: Inferred
- Game_Build: 187080
- Source: `reference/NMS.py/nmspy/data/types.py:905-922` @
  `c6aa9494d0e10b43f3a0144fc87bd8f20934a448`; version at `reference/NMS.py/pyproject.toml:30`
  at the same commit.
- Date: 2026-12-06
- Value:

  | Field | Offset in `cGcPlayerState` | Element count | Element type |
  |---|---:|---:|---|
  | `mInventories` | `0x910` | `0x21` (33) | `cGcInventoryStore` |
  | `mVehicleInventories` | `0x5468` | `0x7` | `cGcInventoryStore` |
  | `mVehicleTechInventories` | `0x6460` | `0x7` | `cGcInventoryStore` |
  | `mShipInventories` | `0x7458` | `0xC` | `cGcInventoryStore` |
  | `mShipInventoriesCargo` | `0x8FC8` | `0xC` | `cGcInventoryStore` |
  | `mShipInventoriesTechOnly` | `0xAB28` | `0xC` | `cGcInventoryStore` |

  `cGcInventoryStore` is `0x248` bytes, which also gives the stride between adjacent array
  elements. Kismet23's comment at `mods/inventarsuche.py:64-67` independently states the same
  `0x21` stores at `0x910`, each `0x248` bytes (Game_Build 184271).
- Evidence: The entries are explicit ctypes `Field(..., offset)` declarations in NMS.py, not
  offsets inferred from screenshots or a save file.
- Notes: These are source-layout facts for the cited builds. They must be checked on 186923 before
  ISS reads or writes the live arrays; an incorrect base or stride affects every inventory.

History:
- 2026-12-06 — Inferred: seeded from NMS.py, with Kismet23's matching comment as corroboration.

### cGcInventoryStore field offsets

- Tag: Inferred
- Game_Build: 187080
- Source: `reference/NMS.py/nmspy/data/types.py:804-826` @
  `c6aa9494d0e10b43f3a0144fc87bd8f20934a448`; version at `reference/NMS.py/pyproject.toml:30`
  at the same commit.
- Date: 2026-12-06
- Value: `cGcInventoryStore` size `0x248`; selected fields:

  | Field | Offset | Source type |
  |---|---:|---|
  | `mxValidSlots` | `0x00` | `cTkBitArray<u64, 16> * 16` |
  | `miWidth` | `0x80` | `i16` |
  | `miHeight` | `0x82` | `i16` |
  | `miCapacity` | `0x84` | `i16` |
  | `mStore` | `0x88` | `tk_vector<cGcInventoryElement>` |
  | `mStoreHistory` | `0x98` | `tk_vector<cGcInventoryElement>` |
  | `meStackSizeGroup` | `0xB8` | `cGcInventoryStackSizeGroup` (16-bit enum) |
  | `maSpecialSlots` | `0xC0` | `tk_vector<cGcInventorySpecialSlot>` |
  | `maBaseStats` | `0xD0` | `tk_vector<cGcInventoryBaseStatEntry>` |
  | `mLayoutDescriptor` | `0xE0` | `cGcInventoryLayout` |
  | `mbAutoMaxEnabled` | `0xF8` | `bool` |
  | `mClass` | `0x100` | `cGcInventoryClass` (32-bit enum) |
  | `mInventoryName` | `0x104` | `cTkFixedString0x100` |
- Evidence: NMS.py declares the complete listed layout and total size in one structure. Kismet23's
  reader uses `miWidth`, `miHeight`, `miCapacity`, `mStore`, and `mInventoryName` through the same
  abstractions (`inventarsuche.py:1583-1593,1675-1680`, Game_Build 184271).
- Notes: The table records source declarations, not permission to write arbitrary store fields.
  In particular, modifying the `mStore` vector directly is not the source-backed item-taking path
  recorded below.

History:
- 2026-12-06 — Inferred: seeded from NMS.py's structure declarations.

### cGcInventoryElement, index, and special-slot layouts

- Tag: Inferred
- Game_Build: 187080
- Source: `reference/NMS.py/nmspy/data/exported_types.py:4441-4445,20841-20851,20893-20897` @
  `c6aa9494d0e10b43f3a0144fc87bd8f20934a448`; version at `reference/NMS.py/pyproject.toml:30`
  at the same commit.
- Date: 2026-12-06
- Value:
  - `cGcInventoryIndex`, size `0x8`: `X` at `0x0` (`i32`), `Y` at `0x4` (`i32`).
  - `cGcInventoryElement`, size `0x30`: `Id` (`TkID0x10`) at `0x0`, `Index` at `0x10`,
    `Amount` at `0x18`, `DamageFactor` at `0x1C`, `MaxAmount` at `0x20`, `Type` at `0x24`,
    `AddedAutomatically` at `0x28`, and `FullyInstalled` at `0x29`. Absolute element coordinates
    are therefore `Index.X` at element `+0x10` and `Index.Y` at `+0x14`.
  - `cGcInventorySpecialSlot`, size `0xC`: `Index` at `0x0`, `Type` at `0x8`.
- Evidence: These are explicit NMS.py layouts. NMS.rs independently uses `ELEMENT_SIZE = 0x30`,
  `ELEMENT_AMOUNT = 0x18`, and `ELEMENT_TYPE = 0x24`, with type values 0 = substance,
  1 = technology, 2 = product (`rust/crates/nms-mods/src/refiner_guard.rs:88-93`, Game_Build
  187408).
- Notes: The element size, amount offset, and type offset have two independent source lineages.
  The remaining fields still need a 186923 check before use. Kismet23's reader also guards against
  implausible vector lengths while loading screens are inconsistent
  (`inventarsuche.py:1583-1595`, Game_Build 184271).

History:
- 2026-12-06 — Inferred: seeded from NMS.py, with the small NMS.rs cross-check.

## Functions NMS.rs already hooks or patches

### Hook inventory by owner

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/rust/crates/nms-mods/src/common/hooks.rs:1-70` and the per-owner
  signature/runtime files listed in Value @ `9ebeada9bb78a0d370714909fef8481f113e3e80`.
- Date: 2026-12-06
- Value: The following is the no-overlap baseline. "Hook name" is the name NMS.rs passes to
  `Hook::install`; signature IDs in parentheses are useful when navigating the tables. Names
  prefixed "shared" have one NMS.rs detour with multiple subscribers.

  | Owner and source file | Hook names / game functions | Overlap note |
  |---|---|---|
  | NMS.rs core — `nms-mods/src/common/hooks.rs`; `nms-core/src/game/live.rs:297-309` | `UPDATE` → `cGcApplication::Update` | Core lifecycle hook. |
  | HideEmptyHover — `nms-sdk/src/sigs/hide_empty_hover.rs:23-32`; `nms-mods/src/hide_empty_hover.rs:271-279` | `DoEmptySlotPopup`, `SetPopupBasics` (`NMSPY_DoEmptySlotPopup`, `NMSPY_SetPopupBasics`) | Two distinct functions. |
  | QuickRecharge — `sigs/quick_recharge.rs:6,33-48`; `nms-mods/src/quick_recharge.rs:547-560` | `QmTriggerAction` (`TRIGGER`) | Hooks the Quick Menu action trigger. |
  | SmallerInventorySlots and QuickTransferAll — `common/hooks.rs:3-23`; `sigcheck/src/lib.rs:135-145` | Shared `DoInventorySlots` (`cGcFrontendPageFunctions::DoInventorySlots`), shared `InventorySort` (`cGcInventoryStore::Sort`) | One detour per function; do not install an ISS detour on either while NMS.rs owns it. |
  | QuickTransferAll — `nms-mods/src/quick_transfer_all/hooks.rs:49-84`; `sigs/quick_transfer_all.rs:65-92` | `QuickTransferToTarget` (`TRANSFER`, shared quick-transfer pick), `InventoryAdd` (`ADD`), `InventoryTakeKind` (`TAKE`), `SellDemand`, `AwardUnits`, `AwardNanites`; plus shared `DoInventorySlots` and `InventorySort` | `InventoryTakeKind` is the actual game taking function named by this mod. |
  | CraftFromStorage — `nms-mods/src/craft_from_storage/hooks.rs:58-68,139-300` | `CraftingInventoryChoices`, `BuildAfford`, `BuildPay`, `CountInChoices`, `RemoveFromChoices`, `ChargePopup`, `ItemSources`, `PopupBuild`, `PopupSlots`, `CookingIngredient`, `QuickTransferRow`, `QuickTransferDest`, `QuickTransferFree`, `ObjectChests`, `QuickButton`; `QUICK_PICK` uses shared `QuickTransferPick`; the signature table also declares `CHOICES`, `BUILD_AFFORD`, `BUILD_PAY`, `COUNT`, `REMOVE`, `CHARGE`, `SOURCES`, `POPUP`, `SLOTS`, `COOK_ITEM`, `QUICK_ROW`, `QUICK_DEST`, `QUICK_FREE`, `OBJECT_CHESTS`, and `QUICK_BUTTON` | Some names are NMS.rs labels rather than known game symbol names; preserve this ambiguity in later notes. |
  | InGameMenu / common options — `common/hooks.rs:39-63`; `common/options_menu.rs:326-340,395-451` | `OptionsFinalizePage` (`cGcOptionsPageUI::FinalizePage`), `OptionsEndPage`, `OptionsPageTitle`, `OptionsGameSwitcher` (`cGcFrontendPageOptions::DoGameSwitcher`), `TextInputUpdate` (`cGcFrontendTextInput::Update`), `OptionsBack` | `TextInputUpdate` is shared with PickerTweaks. |
  | GalaxyMapFilters — `nms-mods/src/galaxy_map_filters.rs:464-473` | `UpdatePanelUI`, `ApplyFilterColours`, `HasFilterScanner`, `FilterPoll` | Four hooks. |
  | PickerTweaks — `nms-mods/src/picker_tweaks/mod.rs:601-680` | `PickerPredicate`, `HeldStackTick`, `RefinerPage`; plus shared `TextInputUpdate` | The predicate, held-stack tick, and refiner page are separate hook entries. |
  | RefinerGuard — `nms-mods/src/refiner_guard.rs:6-12,449-467` | `RemovePart` | One hook at `RemovePart(tool, handle, mode)`. |
  | TradeUITweaks — `nms-mods/src/trade_ui_tweaks/mod.rs:315-334` | `SetFrontendPage` (`SHOP_PAGE`), `ShopPriceRoot` (`SHOP_Q`), `cGcFrontendPage.Confirm` (`SHOP_CONFIRM`) | Three hooks. |
  | PulseTweaks — `nms-sdk/src/sigs/pulse_tweaks.rs:8-12,150-182` | **Signature declarations only:** `UPD` (`UpdatePulseDrive`), `FIND` (`FindPulseDest` / after). The table marks both `SigUse::Hook` and declares 12 patches. | At this commit `rust/crates/nms-mods/src/` has no `pulse_tweaks` module even though `sigs/mod.rs` lists the table and the README lists the mod. Actual runtime installation is therefore not established; see the source-gap note below. |

  BiggerItemGrids, SphereSizedMining, and ToolModeBinds have no `SigUse::Hook` entry in their
  signature tables (`NEXT_PAGE`, `AWARD`, and `CAN_EQUIP` respectively are `Locate`). That does
  not mean they are patch-free; runtime patches are listed separately below.
- Evidence: `SigUse::Hook` in `nms-sdk/src/lib.rs:12-17` means a function entry is detoured;
  `SigUse::Locate` means a found address/call/patch site. `common/hooks.rs` records the shared
  function names and their one-detour rule, and `sigcheck/src/lib.rs:135-145` lists the shared
  owner/signature pairs.
- Notes: This is the baseline to consult before selecting any ISS hook. It is source-specific:
  NMS.rs refuses to run a feature when a signature is absent or ambiguous, but ISS must still
  treat overlapping hooks as a design conflict, not as a runtime check to bypass.

History:
- 2026-12-06 — Inferred: seeded from all NMS.rs signature tables and the installed-hook names
  in the mod sources.

### PulseTweaks runtime hook installation is not established at this pin

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/mod.rs:17-36` and
  `sigs/pulse_tweaks.rs:8-12,150-182`, and the `rust/crates/nms-mods/src/` tree at commit
  `9ebeada9bb78a0d370714909fef8481f113e3e80`.
- Date: 2026-12-06
- Value: Unknown for whether the released/installed source at this pin actually installs the
  declared PulseTweaks hooks. The signature table marks `UPD` (`UpdatePulseDrive`) and `FIND`
  (`FindPulseDest`) as hooks, but no `pulse_tweaks.rs` or `pulse_tweaks/` implementation exists
  under `nms-mods/src` in this commit.
- Evidence: The signature table is included in `sigs::ALL`; the source tree and mod registry were
  inspected for the corresponding implementation and no matching module was present.
- Notes: Do not cite PulseTweaks as a currently owned runtime detour without checking the actual
  NMS.rs release artifact or a later pinned commit. This does not clear ISS to patch those
  locations; the release behavior must be resolved first.

History:
- 2026-12-06 — Inferred: source discrepancy recorded instead of guessing about PulseTweaks.

### Declared CodePatch entries by owner

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/` at
  `9ebeada9bb78a0d370714909fef8481f113e3e80`, specifically `loader.rs:12-33`,
  `craft_from_storage.rs:73-149`, `galaxy_map_filters.rs:29-75`, `pulse_tweaks.rs:35-182`,
  and `trade_ui_tweaks.rs:42-109`; local Trade patches in
  `nms-mods/src/trade_ui_tweaks/patches.rs:15-41`.
- Date: 2026-12-06
- Value: The non-empty declarative patch tables contain:
  - NMS.rs core: `Hide mod warning` (patches the `IsModded` call path in the game-mode selector
    update; the modded flag itself is left set for other readers).
  - CraftFromStorage: `Refiner: storage tabs`, `Cooker Processed tab`, `Cooker filter`,
    `Cooker inventory tabs`, and `All tab order`.
  - GalaxyMapFilters: Previous/Next Filter wrap over 32 entries and Previous/Next Filter tries
    32 entries (four `CodePatch` entries).
  - PulseTweaks: 12 `Pulse in atmosphere (...)` patches for toast, charge gate, path obstruct,
    charge obstruct, planet crash, terrain crash, end audio, orbit abort, sphere stop,
    flag consumer, prox abort, and name abort. Their runtime application is unverified because
    the corresponding mod module is absent at this pin.
  - TradeUITweaks: `Shop inv store 0` through `Shop inv store 5` in the signature table, plus
    the module-local `Shop inv force` patches; `Shop Buy for` is a runtime cave patch described
    in `patches.rs`, not a fixed `CodePatch` table entry.
  The other signature tables have an empty `patches` array, but several still apply runtime
  patches, as the next entry records.
- Evidence: These labels and arrays are direct declarations in the pinned source. `CodePatch`
  application is guarded by expected original bytes, per `docs/how-it-works.md:32-54`.
- Notes: The presence of a patch table does not prove it is active for a player on this build.
  Conversely, an empty table does not imply that no code bytes are changed.

History:
- 2026-12-06 — Inferred: seeded from declarative patch tables and the module-local Trade patches.

### Runtime patch families outside the declarative tables

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/rust/crates/nms-mods/src/` at
  `9ebeada9bb78a0d370714909fef8481f113e3e80`, including
  `bigger_item_grids/mod.rs:67-96` and `sigscan.rs:415-444`;
  `craft_from_storage/mod.rs:456-484` and `patches.rs`;
  `picker_tweaks/craft.rs:4-16`; `quick_transfer_all/caves.rs:1-23,582-699`;
  `smaller_inventory_slots/patches.rs`, `layout.rs:79-118`, and `cave.rs`;
  `tool_mode_binds.rs:370-420`; and `trade_ui_tweaks/patches.rs:87-160`.
- Date: 2026-12-06
- Value: Additional runtime patch families found in the source include:
  - BiggerItemGrids: page-size/slot-filler changes and RIP-relative scale redirects.
  - CraftFromStorage: `QUICK_TEXT`, `QUICK_FREIGHTER`, refiner/cooker/list-order patches, and
    quick-row/name support. Some are fixed patches; others are runtime-built caves.
  - PickerTweaks: three craft-list recipe-`add` call redirects, active only while picker search
    is enabled; its picker first-card offset write is data, not a code patch.
  - QuickTransferAll: deposit-hover, lock-dim/filter-test, notify/toast caves, and toggleable
    award/sell toast call sites.
  - SmallerInventorySlots: filter/dim caves, custom-filter cave, extra-button hide image, and
    icon/skip stubs. Its filter block overlaps a QuickTransferAll lock-dim site; the comments in
    both mods are part of the no-overlap baseline.
  - ToolModeBinds: runtime action/Quick Menu patch caves.
  - TradeUITweaks: the `Shop Buy for` runtime call redirect and shop-inventory patches.
- Evidence: These modules allocate/write executable caves or modify instructions outside the
  declarative `CodePatch` arrays. This is why the empty `patches: &[]` rows cannot be read as
  "no patches."
- Notes: This is a family-level source inventory, not a byte-for-byte patch manifest. A complete
  de-duplicated site list is **Unknown** from the declarative tables alone. Re-scan the current
  NMS.rs modules and run its `sigcheck`/overlap logic before placing any ISS patch or hook.

History:
- 2026-12-06 — Inferred: seeded from runtime patch modules; residual completeness gap recorded.

## Picker scroll offset

### Picker popup first-card index is at popup + 0x14D18

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/rust/crates/nms-mods/src/picker_tweaks/search.rs:83-87,263-274,532-534`
  @ `9ebeada9bb78a0d370714909fef8481f113e3e80`.
- Date: 2026-12-06
- Value: `POPUP_SCROLL = 0x14D18`. NMS.rs treats this as the picker popup's own scroll offset /
  first-card index (`i32`), writes zero to return to the first card after changing a search, and
  checks that the same picker kind is still open before writing. The source comment says the
  offset was `0x14CD8` before build 183791; the unit test asserts the current constant.
- Evidence: `reset_scroll` validates `popup`, reads `i32` at `popup + POPUP_SCROLL`, and writes
  zero only when the current value is nonzero. The `0x14D18` constant and its old value are
  explicit in the source.
- Notes: This is a field in the picker popup object, not the final `lfScrollOffset` argument of
  `cGcFrontendPageFunctions::DoInventorySlots`. The latter is a separate `f32` parameter in
  NMS.py's declaration at `nmspy/data/types.py:4937-4954` (Game_Build 187080) and in NMS.rs's
  shared hook at `nms-mods/src/common/hooks.rs:4-22`. Do not substitute one for the other.
  Re-verify the popup offset on 186923 before using it.

History:
- 2026-12-06 — Inferred: seeded from PickerTweaks; the two scroll concepts were kept distinct.

## Containers-in-reach method

### NMS.rs asks game-side container selection code, not a new radius formula

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/rust/crates/nms-mods/src/craft_from_storage/game.rs:18-50,76-98,270-326`
  and `lists.rs:7,30` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`.
- Date: 2026-12-06
- Value: NMS.rs's source-backed reach method is:
  1. Locate the game's crafting/storage helper functions and the nearby-object list.
  2. Iterate `nearby_bases()`, converting nearby object IDs through the game's object-type helper
     and the base-type bit mask.
  3. For each candidate base, call the game's `base_chests(0, object_id, out)` helper and collect
     the resulting inventory kinds.
  4. Call the game's separate `reachable(out)` helper and collect its chest kinds too.
  5. Keep kinds `0x0C..0x15`, de-duplicate them, and cache the result for 0.5 seconds.
  This uses game-side container/reachability decisions rather than computing a distance from
  player coordinates in the mod.
- Evidence: `Game::new` resolves all helper addresses from the `CHOICES`/`BASE` signature regions;
  `nearby_bases` uses the nearby object-ID array and type mask; `reachable_chests` makes the two
  helper calls, de-duplicates, and caches. `Game::new` also compares two call sites to the same
  push helper before accepting the reachability-related address.
- Notes: The source does not reveal a clean public game API, and the raw helper signatures do not
  establish all failure semantics. The 0.5-second cache is NMS.rs's design choice, not a proven
  game reach timeout. ISS still needs to verify thread safety, ownership, and failure behavior on
  186923.

History:
- 2026-12-06 — Inferred: seeded from CraftFromStorage's reachable-container implementation.

### Exact range, line-of-sight, and area semantics are not sourced

- Tag: Inferred
- Game_Build: 186923
- Source: `docs/design/ADR-0005-reach-rule.md:10-17` (2026-12-06) and
  `reference/nms-inventar-mods/mods/lager_werkzeuge.py:48-49` @
  `cad0470249e1ef75f11507072186c4a309474061`.
- Date: 2026-12-06
- Value: Unknown for a numeric range, line-of-sight test, wall/floor semantics, freighter range,
  and the complete definition of "in reach" on 186923. The accepted ADR deliberately leaves these
  values open and requires diagnosis to establish the game's own interaction conditions.
- Evidence: The reference implementation delegates to game-side helpers instead of exposing a
  radius, and Kismet23 reports that the game's storage screen does not show more distant storage
  even though all ten player storage inventories are loaded. Neither source supplies the exact
  geometric rule.
- Notes: Do not infer reachability from a successfully read `mInventories[12..21]` entry or from
  the 0.5-second cache. Resolve this with a read-only probe that records the game's own container
  list as the player crosses candidate boundaries in a backed-up test save.

History:
- 2026-12-06 — Inferred: tracked as an explicit source gap required by task 19.

## Item-taking method

### Kismet23 uses Add then verified Remove, not direct vector rewrites

- Tag: Inferred
- Game_Build: 184271
- Source: `reference/nms-inventar-mods/mods/inventarsuche.py:1198-1246` @
  `cad0470249e1ef75f11507072186c4a309474061`; build report at
  `reference/nms-inventar-mods/README.md:16-21` at the same commit.
- Date: 2026-12-06
- Value: Kismet23's `holen` (take/fetch) sequence is:
  1. Resolve the source store and use `gameData.player_state.mInventories[0]` as destination.
  2. Locate the source element by item ID and `(Index.X, Index.Y)` and copy it with
     `type(el).from_buffer_copy(el)`.
  3. Call destination `cGcInventoryStore::Add(&result, &item)`.
  4. Count the destination's actual increase (`moved`); stop without removing source items if it
     is zero.
  5. Call source `cGcInventoryStore::Remove(cGcInventoryIndex { X, Y }, min(moved, amount))`.
  6. Compare source and destination deltas and report a mismatch.
  The code explicitly avoids writing the inventory vector directly.
- Evidence: `_do_fetch` implements exactly this sequence and the module header says the operation
  runs on the game thread. `lager_werkzeuge.py:770-800` uses the same Add/count/Remove pattern for
  its storage transfers. NMS.py declares `Add(this, result, item)` and
  `Remove(this, index, amount_override)` at `nmspy/data/types.py:818-831` (Game_Build 187080).
- Notes: This is a useful candidate algorithm, not yet a verified ISS call sequence. The source
  acknowledges partial moves and Add/Remove mismatches. On 186923, verify slot validity, capacity,
  stack limits, technology items, save persistence, and failure rollback on a backed-up test save.
  Also resolve the no-overlap issue: NMS.rs already owns `InventoryAdd`, `InventoryTakeKind`, and
  quick-transfer hooks.

History:
- 2026-12-06 — Inferred: seeded from Kismet23's item-taking implementation and NMS.py signatures.

### NMS.rs exposes three relevant game-native take/transfer hook points

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/rust/crates/nms-mods/src/quick_transfer_all/hooks.rs:23-24,49-84,149-178`
  and `common/hooks.rs:25-37` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`; CraftFromStorage
  uses `QUICK_PICK` through the same shared hook at
  `nms-sdk/src/sigs/craft_from_storage.rs:144`.
- Date: 2026-12-06
- Value: NMS.rs names these relevant hook points:
  - `InventoryAdd`: detour type `fn(store, result, element) -> u64`.
  - `InventoryTakeKind`: detour type `fn(player, kind, element, index: i64) -> i32`.
  - Shared `QuickTransferPick` (`QuickTransferToTarget` / `QUICK_PICK`): detour type
    `fn(dest, page, store, index, amount: i64, moved) -> u64`; the comment says `amount` occupies
    a stack slot and the return value is a `bool` in `al`.
  Whether calling any of these directly is a complete, side-effect-safe ISS take operation is
  **Unknown**; NMS.rs primarily interposes on game-driven operations rather than supplying an ISS
  API contract.
- Evidence: The hook names, signatures, and shared subscriptions are explicit in the source.
  The QuickTransferAll hooks subscribe to the transfer function and install the Add/Take detours
  once, gated by runtime state.
- Notes: This entry records where the game-native behavior is observed, not a recommendation to
  detour the same functions. Any ISS use must satisfy the ADR's no-shared-hooks rule and the
  take-only decision. A direct Add/Remove path and a game-driven quick-transfer path need separate
  verification; they are not interchangeable.

History:
- 2026-12-06 — Inferred: seeded from NMS.rs hook signatures; direct-call suitability left Unknown.

## NMS.exe imports

### Loader-relevant direct and indirect imports reported for build 186923

- Tag: Inferred
- Game_Build: 186923
- Source: `reference/NMS.rs/docs/asi-plugin.md:97-106` @
  `9ebeada9bb78a0d370714909fef8481f113e3e80`; corroborating loader explanation at
  `reference/NMS.rs/docs/how-it-works.md:5-14` at the same commit.
- Date: 2026-12-06
- Value: NMS.rs reports that NMS.exe directly imports `xinput9_1_0`, `winmm`, and `winhttp`
  (import-table read for build 186923). It reports `version` as indirect, through PlayFab, DLSS,
  and Streamline DLLs loaded by the game. It also says `dxgi` and `d3d12` are imported by
  Streamline/XeSS but are intentionally not accepted as effective ASI-loader names until tested.
- Evidence: The ASI-loader document explicitly distinguishes direct NMS.exe imports from the
  indirect `version` route; `how-it-works.md` gives the same route for `version.dll`. The source
  also notes that UAL is recognized by its `IsUltimateASILoader` export, not by filename.
- Notes: This is a design/reference-reported observation, not an import-table read performed in
  task 19. The design's environment facts likewise report build 186923. Confirm the current
  import table and each indirect loader route before relying on them. This fact does not make
  `winhttp.dll` an acceptable ISS artifact; the project's separate safety rule remains absolute.

History:
- 2026-12-06 — Inferred: seeded from NMS.rs's reported import-table observation.

## Deployment and Vortex

### Reference projects deploy into the game's ordinary mod/loader locations

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/README.md:37-45,66-77` and `docs/how-it-works.md:59-76,101-106` @
  `9ebeada9bb78a0d370714909fef8481f113e3e80`; NMS.py's corresponding instruction at
  `reference/NMS.py/README.md:28-31` @ `c6aa9494d0e10b43f3a0144fc87bd8f20934a448`.
- Date: 2026-12-06
- Value: NMS.rs's documented archive layout extracts into the game root and places the loader at
  `Binaries\xinput9_1_0.dll` (or a supported variant), the manager under `NMS.rs\`, and active
  mod folders under `GAMEDATA\MODS\<Mod>\`. `NMS.rs\stock` holds manager-installed copies,
  `NMS.rs\parked` holds parked mods, and `GAMEDATA\MODS\z_Combined Mods` receives merged UI
  files. NMS.py likewise recommends a mod directory at `GAMEDATA\MODS` and says mods can be
  installed like ordinary mods.
- Evidence: The file layout is printed in `how-it-works.md`; the player install instructions
  extract the archive into the game folder and then use the manager. NMS.py's README describes
  the same mod-folder convention and per-mod subfolders.
- Notes: These are generic file-layout facts. They do not prove that a particular archive layout
  is handled correctly by Vortex, nor do they authorize modifying the game folder in this spec.

History:
- 2026-12-06 — Inferred: seeded from NMS.rs and NMS.py deployment documentation.

### Vortex-specific deployment behavior is not sourced

- Tag: Inferred
- Game_Build: Unknown
- Source: Search of all three pinned clones for `Vortex`/`vortex` (no match);
  `docs/design/ADR-0008-vortex-support.md:10-19` (2026-12-06); generic deployment sources in
  `reference/NMS.rs/docs/how-it-works.md:101-106` @
  `9ebeada9bb78a0d370714909fef8481f113e3e80` and
  `reference/NMS.py/README.md:28-31` @ `c6aa9494d0e10b43f3a0144fc87bd8f20934a448`.
- Date: 2026-12-06
- Value: Unknown for Vortex's actual deployment mapping, archive-root rules, enable/disable
  behavior, overwrite handling, and behavior with NMS.rs present. The references support ordinary
  `GAMEDATA\MODS` and game-root placement only; they do not mention Vortex or provide a Vortex
  deployment test.
- Evidence: A case-insensitive source search found no Vortex reference in NMS.rs, NMS.py, or
  Kismet23's clone. ADR-0008 explicitly defers archive layout and Vortex/manual install tests to
  packaging-and-release and does not claim completed support.
- Notes: Do not invent a custom Vortex extension, a Vortex-only API, or a silent NMS.rs overwrite
  rule. Resolve this in packaging-and-release by testing a real Vortex Standard Deployment with a
  deterministic archive layout, and record the tested Vortex version and result then.

History:
- 2026-12-06 — Inferred: tracked as an explicit source gap required by task 19.

## No-overlay fact

### NMS.rs documents a game-native options page, not an injected overlay UI

- Tag: Inferred
- Game_Build: 187408
- Source: `reference/NMS.rs/docs/how-it-works.md:24-28` and `README.md:5-8,123-126` @
  `9ebeada9bb78a0d370714909fef8481f113e3e80`; native page implementation at
  `rust/crates/nms-mods/src/common/options_menu.rs:5-10,326-340` at the same commit.
- Date: 2026-12-06
- Value: NMS.rs's documented in-game UI path is a Mods row/page in the game's own Options menu,
  implemented with hooks and game UI widgets. Its separate `nms-rs.exe` manager is the component
  that uses egui with a CPU renderer. The reviewed signature tables do not define a DirectX
  swap-chain/`Present` overlay hook. The supported no-overlay statement is therefore: **the
  documented NMS.rs in-game settings UI does not require a third-party overlay**.
- Evidence: `how-it-works.md` says the loader adds the Mods page to the game's Options menu;
  `options_menu.rs` describes adding rows through `FinalizePage`, `EndPage`, `DoGameSwitcher`,
  and `TextInputUpdate`. The README confines egui to the manager window.
- Notes: This does not prove the stronger claim "no overlay exists anywhere in the game", nor
  does it rule out other mods' overlays. It also does not decide ISS's rendering architecture.
  No DirectX-level overlay claim was directly tested on 186923.

History:
- 2026-12-06 — Inferred: seeded from NMS.rs's documented game-native UI path.

### Kismet23's search window is outside the game window

- Tag: Inferred
- Game_Build: 184271
- Source: `reference/nms-inventar-mods/README.md:7-10,35-38` and
  `mods/inventarsuche.py:2-24,35-40` @ `cad0470249e1ef75f11507072186c4a309474061`.
- Date: 2026-12-06
- Value: Kismet23's inventory search is shown in a pyMHF/DearPyGui window described as "next to
  the game"; its GUI thread reads a Python snapshot rather than game memory. Optional in-game
  highlighting is done by changing existing inventory UI layer visibility. This is not evidence
  of an injected graphics overlay.
- Evidence: The README describes a window beside the game; the source splits game-thread reads,
  the DearPyGui GUI thread, and background readers, and uses `DoInventorySlots` to reach existing
  inventory UI layers for highlighting.
- Notes: This third-party implementation is not ISS's planned UI. It is a useful contrast to
  NMS.rs's native-page approach and warns that a separate-window prototype can later acquire
  game-UI writes if highlighting is added.

History:
- 2026-12-06 — Inferred: seeded from Kismet23's window and threading documentation.
