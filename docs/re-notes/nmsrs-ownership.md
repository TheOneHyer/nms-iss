# NMS.rs ownership on Game_Build 187408

Static-scan results for every entry in `docs/re-notes/data/nmsrs-ownership.toml` (NMS.rs `9ebeada9bb78a0d370714909fef8481f113e3e80`, tag `v4.0.11`) on the installed Game_Build `187408`. The scan ran `tools/dev.ps1 sigscan` at `2026-12-06T23:25:13Z` against `D:\Steam\steamapps\common\No Man's Sky\Binaries\NMS.exe` (SHA-256 `6b656b4f213c0f310e5a5b89f684829913f21812b67cae8aa846c480d0f12521`); the machine-readable report is `.iss/sigscan.json`. Ranges are half-open RVA intervals `[start, end)`. A `unique` static resolution records where NMS.rs would hook or patch; it does not by itself prove that the released mod is installed or enabled. The PulseTweaks release-install question is answered separately below.

### Ownership scan coverage on 187408

- Tag: Confirmed
- Game_Build: 187408
- Source: `tools/dev.ps1 sigscan`; `.iss/sigscan.json` generated `2026-12-06T23:25:13Z`; `NMS.exe` SHA-256 `6b656b4f213c0f310e5a5b89f684829913f21812b67cae8aa846c480d0f12521`; `docs/re-notes/data/nmsrs-ownership.toml` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: 109 ownership entries: 104 `unique`, 0 `ambiguous`, 1 `missing`, 0 `invalid-target`, 4 `unresolved-site`; 15 candidate/ownership range overlaps. Four runtime sites without fixed signatures are outside the range check.
- Evidence: `sigscan` completed with exit code 0 and reports the counts above. The candidate signature `nmsrs.CraftFromStorage.REACHABLE_HELPER` is `invalid-target` at match RVA `0x5ad2d0`; no ISS candidate ownership range uses it. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read `.iss/sigscan.json`.
- Notes: Ambiguous, missing, and unresolved-site ownership results are recorded as Unknown per entry below. A scan of a different `NMS.exe` hash is a different observation.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: all 109 ownership entries scanned on 187408.

### PulseTweaks is not installed by the NMS.rs v4.0.11 release

- Tag: Inferred
- Game_Build: 187408
- Source: official NMS.rs release `v4.0.11` (https://github.com/skythebro/NMS.rs/releases/tag/v4.0.11), asset `NMS.rs-4.0.11.zip`; `reference/NMS.rs/release.py:70-86` and `reference/NMS.rs/dev/test_release_rust.py:84` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: No. The pinned release artifact does not ship or install PulseTweaks, so its `UPD`, `FIND`, and twelve declared patches have no runtime ownership in NMS.rs v4.0.11. Their static scan ranges below remain catalog facts only.
- Evidence: The `v4.0.11` tag points at pinned commit `9ebeada9bb78a0d370714909fef8481f113e3e80` (commit subject `fix: support game build 187408`). The main release zip was downloaded from the official release URL to `%TEMP%\iss-nmsrs-4.0.11.zip`; its SHA-256 `09f8f1b52820e3266005dab071782f416dd4335a14182ffeaf7edb85c7ca2b93` matches the published digest. `tar -tf` on that zip lists no path containing `PulseTweaks`, and `NMS.rs/stock/stock.json` lists 15 stock mods, none named PulseTweaks. At the same commit, `release.py` `RUST_STOCK_MODS` omits PulseTweaks and `dev/test_release_rust.py` asserts `not [n for n in names if "pulsetweaks" in n.lower()]`. Reproduce: download the official main zip, verify the published SHA-256, list its entries, and read `NMS.rs/stock/stock.json`; then compare `release.py` at the pinned commit.
- Notes: This is a source/artifact review, not an observation of a running game, so it stays Inferred under the conventions. A future release that adds PulseTweaks needs a new observation; the absence of a runtime module is why the declarative PulseTweaks rows alone must not be treated as runtime ownership.
- Question: DQ-37
- Method: reference

History:
- 2026-12-06 — Inferred: official v4.0.11 artifact and pinned release source omit PulseTweaks.

### Candidate/NMS.rs range overlaps on 187408

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` `overlaps` array from `tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`; `NMS.exe` SHA-256 `6b656b4f213c0f310e5a5b89f684829913f21812b67cae8aa846c480d0f12521`
- Date: 2026-12-06
- Value: 15 range overlaps, all between a candidate signature and an NMS.rs-owned range:

  | Candidate signature | NMS.rs owner/site | Reason |
  |---|---|---|
  | `nmspy.cGcApplication.Update` | `NMS.rs core/UPDATE` | `range` |
  | `nmspy.cGcInventoryStore.Add` | `QuickTransferAll/ADD` | `range` |
  | `nmsrs.QuickTransferAll.TAKE` | `QuickTransferAll/TAKE` | `range` |
  | `nmsrs.QuickTransferAll.TRANSFER` | `QuickTransferAll/TRANSFER` | `range` |
  | `nmsrs.QuickTransferAll.TRANSFER` | `CraftFromStorage/QUICK_PICK` | `range` |
  | `nmsrs.CraftFromStorage.CHOICES` | `CraftFromStorage/CHOICES` | `range` |
  | `nmsrs.CraftFromStorage.OBJECT_CHESTS` | `CraftFromStorage/OBJECT_CHESTS` | `range` |
  | `nmspy.cGcFrontendPageFunctions.DoInventorySlots` | `SmallerInventorySlots/NMSPY_DoInventorySlots` | `range` |
  | `nmspy.cGcFrontendPageFunctions.DoInventorySlots` | `QuickTransferAll/NMSPY_DoInventorySlots` | `range` |
  | `nmspy.cGcFrontendPageFunctions.DoEmptySlotPopup` | `HideEmptyHover/NMSPY_DoEmptySlotPopup` | `range` |
  | `nmspy.cGcFrontendPageFunctions.SetPopupBasics` | `HideEmptyHover/NMSPY_SetPopupBasics` | `range` |
  | `nmsrs.PickerTweaks.PREDICATE` | `PickerTweaks/PREDICATE` | `range` |
  | `nmsrs.QuickTransferAll.SORT` | `SmallerInventorySlots/SORT` | `range` |
  | `nmsrs.QuickTransferAll.SORT` | `QuickTransferAll/SORT` | `range` |
  | `nmspy.cGcFrontendPage.SetPage` | `TradeUITweaks/SHOP_PAGE` | `range` |

- Evidence: Each row is emitted by `find_overlaps` for half-open RVA intervals on this scan. Two ownership rows also share an address with another owner: `QuickTransferAll/TRANSFER` and `CraftFromStorage/QUICK_PICK` both resolve to `[0x6a9de0, 0x6a9df0)`, and `SmallerInventorySlots/SORT` and `QuickTransferAll/SORT` both resolve to `[0x4e26f0, 0x4e2700)`. Reproduce: run `tools/dev.ps1 sigscan` and read the `overlaps` array and ownership rows.
- Notes: These are static address relationships, not proof that both mods are active in one process. The four `unresolved-site` rows and the missing `PulseTweaks/PATCH_OBS` row are not represented in this overlap table.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: 15 range overlaps emitted on 187408.

### Runtime patch-site coverage remains incomplete

- Tag: Unknown
- Game_Build: 187408
- Source: `.iss/sigscan.json` `unresolved_sites` and ownership rows, `2026-12-06T23:25:13Z`; `docs/re-notes/data/nmsrs-ownership.toml` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: Unknown
- Evidence: `sigscan` reports four `unresolved-site` entries (`BiggerItemGrids/PREV_PAGE`, `SCALE_REDIRECT_SLOT_FILLER`, `SCALE_REDIRECT_TRANSFER_DOTS`, `SCALE_REDIRECT_PRODUCT_DOTS`) and one `missing` entry (`PulseTweaks/PATCH_OBS`). Reproduce: run `tools/dev.ps1 sigscan` and read those rows.
- Notes: A complete de-duplicated runtime patch-site list is therefore not established by the declarative tables plus this scan. The four BiggerItemGrids rewrites are installed runtime sites with no fixed signature, so they are the material overlap-check gap for the v4.0.11 artifact. `PulseTweaks/PATCH_OBS` has no match on 187408, and DQ-37 finds PulseTweaks absent from the release. Resolving the complete list requires per-site Ghidra observations on 187408 or new unique signatures; each gap also has its own Unknown entry.
- Question: DQ-38, DQ-39
- Method: static-scan

History:
- 2026-12-06 — Unknown: four unresolved runtime sites and one missing signature remain.

## Per-entry scan results

Each entry below corresponds one-to-one with a row of the Ownership_Catalog. `range` is the half-open RVA interval the scanner resolved; the length is 16 bytes for a hook and the catalog `len` for a patch.

### NMS.rs core/UPDATE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `NMS.rs core/UPDATE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/loader.rs:24` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `cGcApplication::Update`; kind `hook`; range `[0x2ddbf0, 0x2ddc00)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x2ddbf0, 0x2ddc00)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `NMS.rs core/UPDATE` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmspy.cGcApplication.Update` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### HideEmptyHover/NMSPY_DoEmptySlotPopup

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `HideEmptyHover/NMSPY_DoEmptySlotPopup` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/hide_empty_hover.rs:28` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `DoEmptySlotPopup`; kind `hook`; range `[0x6dc910, 0x6dc920)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6dc910, 0x6dc920)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `HideEmptyHover/NMSPY_DoEmptySlotPopup` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmspy.cGcFrontendPageFunctions.DoEmptySlotPopup` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### HideEmptyHover/NMSPY_SetPopupBasics

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `HideEmptyHover/NMSPY_SetPopupBasics` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/hide_empty_hover.rs:29` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `SetPopupBasics`; kind `hook`; range `[0x6ac7b0, 0x6ac7c0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6ac7b0, 0x6ac7c0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `HideEmptyHover/NMSPY_SetPopupBasics` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmspy.cGcFrontendPageFunctions.SetPopupBasics` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### SphereSizedMining/STROKE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `SphereSizedMining/STROKE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/sphere_sized_mining.rs:21` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `cGcTerrainEditorBeam::ApplyTerrainEditStroke`; kind `hook`; range `[0x15ca020, 0x15ca030)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x15ca020, 0x15ca030)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `SphereSizedMining/STROKE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### SphereSizedMining/STROKE_AWARD

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `SphereSizedMining/STROKE_AWARD` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/sphere_sized_mining.rs:22` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Terrain edit resource award`; kind `hook`; range `[0x15ca800, 0x15ca810)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x15ca800, 0x15ca810)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `SphereSizedMining/STROKE_AWARD` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### SmallerInventorySlots/SORT

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `SmallerInventorySlots/SORT` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/smaller_inventory_slots.rs:41` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Inventory sort`; kind `hook`; range `[0x4e26f0, 0x4e2700)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x4e26f0, 0x4e2700)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `SmallerInventorySlots/SORT` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmsrs.QuickTransferAll.SORT` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### SmallerInventorySlots/NMSPY_DoInventorySlots

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `SmallerInventorySlots/NMSPY_DoInventorySlots` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/smaller_inventory_slots.rs:42` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `cGcFrontendPageFunctions::DoInventorySlots`; kind `hook`; range `[0x6c8390, 0x6c83a0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6c8390, 0x6c83a0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `SmallerInventorySlots/NMSPY_DoInventorySlots` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmspy.cGcFrontendPageFunctions.DoInventorySlots` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### TradeUITweaks/SHOP_Q

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `TradeUITweaks/SHOP_Q` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/trade_ui_tweaks.rs:88` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Shop quantity`; kind `hook`; range `[0x892d60, 0x892d70)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x892d60, 0x892d70)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `TradeUITweaks/SHOP_Q` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### TradeUITweaks/SHOP_PAGE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `TradeUITweaks/SHOP_PAGE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/trade_ui_tweaks.rs:92` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Shop page`; kind `hook`; range `[0x8fa110, 0x8fa120)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x8fa110, 0x8fa120)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `TradeUITweaks/SHOP_PAGE` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmspy.cGcFrontendPage.SetPage` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### TradeUITweaks/SHOP_CONFIRM

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `TradeUITweaks/SHOP_CONFIRM` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/trade_ui_tweaks.rs:97` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Shop confirm`; kind `hook`; range `[0x907cc0, 0x907cd0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x907cc0, 0x907cd0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `TradeUITweaks/SHOP_CONFIRM` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickRecharge/TRIGGER

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickRecharge/TRIGGER` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_recharge.rs:36` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Quick menu trigger action`; kind `hook`; range `[0x1567bd0, 0x1567be0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x1567bd0, 0x1567be0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickRecharge/TRIGGER` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/TRANSFER

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/TRANSFER` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:68` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Inventory transfer`; kind `hook`; range `[0x6a9de0, 0x6a9df0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6a9de0, 0x6a9df0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/TRANSFER` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmsrs.QuickTransferAll.TRANSFER` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/SORT

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/SORT` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:69` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Inventory sort`; kind `hook`; range `[0x4e26f0, 0x4e2700)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x4e26f0, 0x4e2700)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/SORT` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmsrs.QuickTransferAll.SORT` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/ADD

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/ADD` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:70` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `cGcInventoryStore::Add`; kind `hook`; range `[0x4de390, 0x4de3a0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x4de390, 0x4de3a0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/ADD` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmspy.cGcInventoryStore.Add` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/TAKE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/TAKE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:71` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Inventory take`; kind `hook`; range `[0x5962e0, 0x5962f0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x5962e0, 0x5962f0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/TAKE` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmsrs.QuickTransferAll.TAKE` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/AWARD_UNITS

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/AWARD_UNITS` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:72` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Award units`; kind `hook`; range `[0x5afd80, 0x5afd90)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x5afd80, 0x5afd90)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/AWARD_UNITS` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/AWARD_NANITES

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/AWARD_NANITES` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:73` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Award nanites`; kind `hook`; range `[0x5afe30, 0x5afe40)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x5afe30, 0x5afe40)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/AWARD_NANITES` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/SELL_DEMAND

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/SELL_DEMAND` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:74` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Sell demand`; kind `hook`; range `[0xee2e20, 0xee2e30)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0xee2e20, 0xee2e30)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/SELL_DEMAND` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/NMSPY_DoInventorySlots

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/NMSPY_DoInventorySlots` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:89` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `cGcFrontendPageFunctions::DoInventorySlots`; kind `hook`; range `[0x6c8390, 0x6c83a0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6c8390, 0x6c83a0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/NMSPY_DoInventorySlots` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmspy.cGcFrontendPageFunctions.DoInventorySlots` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/CHOICES

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/CHOICES` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:121` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Craft recipe choices`; kind `hook`; range `[0x5ad2d0, 0x5ad2e0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x5ad2d0, 0x5ad2e0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/CHOICES` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmsrs.CraftFromStorage.CHOICES` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/BUILD_AFFORD

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/BUILD_AFFORD` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:122` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Craft build affordability`; kind `hook`; range `[0x5a9090, 0x5a90a0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x5a9090, 0x5a90a0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/BUILD_AFFORD` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/BUILD_PAY

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/BUILD_PAY` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:123` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Craft build payment`; kind `hook`; range `[0x5ab100, 0x5ab110)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x5ab100, 0x5ab110)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/BUILD_PAY` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/COUNT

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/COUNT` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:124` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Craft item count`; kind `hook`; range `[0x5a11c0, 0x5a11d0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x5a11c0, 0x5a11d0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/COUNT` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/REMOVE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/REMOVE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:125` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Craft item removal`; kind `hook`; range `[0x596350, 0x596360)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x596350, 0x596360)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/REMOVE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/CHARGE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/CHARGE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:126` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Craft charge`; kind `hook`; range `[0x6d6a70, 0x6d6a80)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6d6a70, 0x6d6a80)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/CHARGE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/SOURCES

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/SOURCES` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:127` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Craft inventory sources`; kind `hook`; range `[0x5a21b0, 0x5a21c0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x5a21b0, 0x5a21c0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/SOURCES` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/POPUP

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/POPUP` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:130` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Item popup`; kind `hook`; range `[0x6ce430, 0x6ce440)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6ce430, 0x6ce440)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/POPUP` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/SLOTS

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/SLOTS` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:131` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Inventory slots`; kind `hook`; range `[0x6da4e0, 0x6da4f0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6da4e0, 0x6da4f0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/SLOTS` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/COOK_ITEM

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/COOK_ITEM` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:138` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Cook item`; kind `hook`; range `[0x6e5300, 0x6e5310)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6e5300, 0x6e5310)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/COOK_ITEM` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/QUICK_ROW

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/QUICK_ROW` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:139` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Quick transfer row`; kind `hook`; range `[0x6ec060, 0x6ec070)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6ec060, 0x6ec070)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/QUICK_ROW` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/QUICK_DEST

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/QUICK_DEST` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:142` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Quick transfer destination`; kind `hook`; range `[0x6ebd20, 0x6ebd30)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6ebd20, 0x6ebd30)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/QUICK_DEST` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/QUICK_FREE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/QUICK_FREE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:143` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Quick transfer free slot`; kind `hook`; range `[0x6a9750, 0x6a9760)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6a9750, 0x6a9760)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/QUICK_FREE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/QUICK_PICK

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/QUICK_PICK` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:144` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Quick transfer picker`; kind `hook`; range `[0x6a9de0, 0x6a9df0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6a9de0, 0x6a9df0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/QUICK_PICK` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmsrs.QuickTransferAll.TRANSFER` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/OBJECT_CHESTS

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/OBJECT_CHESTS` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:145` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Object chests`; kind `hook`; range `[0x5becf0, 0x5bed00)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x5becf0, 0x5bed00)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/OBJECT_CHESTS` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmsrs.CraftFromStorage.OBJECT_CHESTS` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/QUICK_BUTTON

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/QUICK_BUTTON` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:146` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Quick transfer button`; kind `hook`; range `[0x9083e0, 0x9083f0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x9083e0, 0x9083f0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/QUICK_BUTTON` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/UPD

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/UPD` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:155` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `UpdatePulseDrive`; kind `hook`; range `[0x17dd880, 0x17dd890)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x17dd880, 0x17dd890)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/UPD` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/FIND

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/FIND` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:156` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `FindPulseDest / FindPulseDestAfter`; kind `hook`; range `[0x5b7860, 0x5b7870)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x5b7860, 0x5b7870)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/FIND` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### InGameMenu/FINALIZE_PAGE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `InGameMenu/FINALIZE_PAGE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/ingame_options.rs:94` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `cGcFrontendPageOptions::FinalizePage`; kind `hook`; range `[0x1bd120, 0x1bd130)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x1bd120, 0x1bd130)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `InGameMenu/FINALIZE_PAGE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### InGameMenu/END_PAGE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `InGameMenu/END_PAGE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/ingame_options.rs:95` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `cGcFrontendPageOptions::EndPage`; kind `hook`; range `[0x1bd410, 0x1bd420)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x1bd410, 0x1bd420)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `InGameMenu/END_PAGE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### InGameMenu/PAGE_TITLE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `InGameMenu/PAGE_TITLE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/ingame_options.rs:96` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Options page title`; kind `hook`; range `[0x6f42a0, 0x6f42b0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6f42a0, 0x6f42b0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `InGameMenu/PAGE_TITLE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### InGameMenu/GAME_SWITCHER

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `InGameMenu/GAME_SWITCHER` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/ingame_options.rs:97` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `cGcFrontendPageOptions::DoGameSwitcher`; kind `hook`; range `[0x6f4680, 0x6f4690)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6f4680, 0x6f4690)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `InGameMenu/GAME_SWITCHER` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### InGameMenu/TEXT_UPDATE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `InGameMenu/TEXT_UPDATE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/ingame_options.rs:103` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `cGcFrontendTextInput::Update`; kind `hook`; range `[0x6f2ae0, 0x6f2af0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6f2ae0, 0x6f2af0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `InGameMenu/TEXT_UPDATE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### InGameMenu/OPTIONS_BACK

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `InGameMenu/OPTIONS_BACK` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/ingame_options.rs:104` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Options page back`; kind `hook`; range `[0x6fa180, 0x6fa190)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6fa180, 0x6fa190)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `InGameMenu/OPTIONS_BACK` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### GalaxyMapFilters/UPDATE_PANEL_UI

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `GalaxyMapFilters/UPDATE_PANEL_UI` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/galaxy_map_filters.rs:62` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `cGcGalaxyMapUI::SolarInfoPanel::UpdatePanelUI`; kind `hook`; range `[0x138dba0, 0x138dbb0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x138dba0, 0x138dbb0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `GalaxyMapFilters/UPDATE_PANEL_UI` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### GalaxyMapFilters/APPLY_COLOURS

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `GalaxyMapFilters/APPLY_COLOURS` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/galaxy_map_filters.rs:63` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `ApplyFilterColours`; kind `hook`; range `[0x137de40, 0x137de50)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x137de40, 0x137de50)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `GalaxyMapFilters/APPLY_COLOURS` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### GalaxyMapFilters/FILTER_GATE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `GalaxyMapFilters/FILTER_GATE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/galaxy_map_filters.rs:64` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `HasFilterScanner`; kind `hook`; range `[0x137dba0, 0x137dbb0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x137dba0, 0x137dbb0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `GalaxyMapFilters/FILTER_GATE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### GalaxyMapFilters/FILTER_POLL

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `GalaxyMapFilters/FILTER_POLL` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/galaxy_map_filters.rs:65` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Galaxy map filter poll`; kind `hook`; range `[0x1375d60, 0x1375d70)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x1375d60, 0x1375d70)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `GalaxyMapFilters/FILTER_POLL` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PickerTweaks/PREDICATE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PickerTweaks/PREDICATE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/picker_tweaks.rs:155` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Picker card predicate`; kind `hook`; range `[0x6dbb60, 0x6dbb70)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x6dbb60, 0x6dbb70)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PickerTweaks/PREDICATE` ownership row in `.iss/sigscan.json`.
- Notes: Overlap finding: `nmsrs.PickerTweaks.PREDICATE` (range) shares this range.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PickerTweaks/HELD_TICK

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PickerTweaks/HELD_TICK` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/picker_tweaks.rs:156` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Held-stack input tick`; kind `hook`; range `[0x906080, 0x906090)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x906080, 0x906090)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PickerTweaks/HELD_TICK` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PickerTweaks/REFINER_PAGE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PickerTweaks/REFINER_PAGE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/picker_tweaks.rs:157` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Refiner page`; kind `hook`; range `[0x8246d0, 0x8246e0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x8246d0, 0x8246e0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PickerTweaks/REFINER_PAGE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### RefinerGuard/REMOVE_PART

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `RefinerGuard/REMOVE_PART` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/refiner_guard.rs:99` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `RemovePart`; kind `hook`; range `[0x3d84d0, 0x3d84e0)` (16 bytes).
- Evidence: `sigscan` resolved the catalog hook pattern to `[0x3d84d0, 0x3d84e0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `RefinerGuard/REMOVE_PART` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### NMS.rs core/MOD_WARNING

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `NMS.rs core/MOD_WARNING` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/loader.rs:13` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Hide mod warning`; kind `patch`; range `[0x30e85c, 0x30e860)` (4 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x30e85c, 0x30e860)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `NMS.rs core/MOD_WARNING` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/REFINER_TAB

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/REFINER_TAB` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:73` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Refiner: storage tabs`; kind `patch`; range `[0x6ced17, 0x6ced1d)` (6 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6ced17, 0x6ced1d)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/REFINER_TAB` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/COOKER_TAB_PATCH

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/COOKER_TAB_PATCH` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:81` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Cooker Processed tab`; kind `patch`; range `[0x6dbe02, 0x6dbe06)` (4 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6dbe02, 0x6dbe06)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/COOKER_TAB_PATCH` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/COOKER_FILTER_PATCH

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/COOKER_FILTER_PATCH` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:91` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Cooker filter`; kind `patch`; range `[0x6cf6ec, 0x6cf6f2)` (6 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6cf6ec, 0x6cf6f2)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/COOKER_FILTER_PATCH` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/COOKER_STRIP_PATCH

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/COOKER_STRIP_PATCH` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:99` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Cooker inventory tabs`; kind `patch`; range `[0x6d074d, 0x6d0753)` (6 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6d074d, 0x6d0753)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/COOKER_STRIP_PATCH` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/ORDER_PATCH

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/ORDER_PATCH` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:107` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `All tab order`; kind `patch`; range `[0x6ea588, 0x6ea58b)` (3 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6ea588, 0x6ea58b)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/ORDER_PATCH` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### GalaxyMapFilters/POLL_PREV

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `GalaxyMapFilters/POLL_PREV` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/galaxy_map_filters.rs:30` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Galaxy map: Previous Filter wraps over 32 entries`; kind `patch`; range `[0x1375db3, 0x1375dc3)` (16 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x1375db3, 0x1375dc3)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `GalaxyMapFilters/POLL_PREV` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### GalaxyMapFilters/POLL_PREV_TRIES

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `GalaxyMapFilters/POLL_PREV_TRIES` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/galaxy_map_filters.rs:37` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Galaxy map: Previous Filter tries 32 entries`; kind `patch`; range `[0x1375dd6, 0x1375dd7)` (1 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x1375dd6, 0x1375dd7)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `GalaxyMapFilters/POLL_PREV_TRIES` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### GalaxyMapFilters/POLL_NEXT

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `GalaxyMapFilters/POLL_NEXT` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/galaxy_map_filters.rs:44` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Galaxy map: Next Filter wraps over 32 entries`; kind `patch`; range `[0x1375e16, 0x1375e21)` (11 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x1375e16, 0x1375e21)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `GalaxyMapFilters/POLL_NEXT` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### GalaxyMapFilters/POLL_NEXT_TRIES

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `GalaxyMapFilters/POLL_NEXT_TRIES` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/galaxy_map_filters.rs:51` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Galaxy map: Next Filter tries 32 entries`; kind `patch`; range `[0x1375e32, 0x1375e33)` (1 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x1375e32, 0x1375e33)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `GalaxyMapFilters/POLL_NEXT_TRIES` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/PATCH_ATMO_TOAST

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/PATCH_ATMO_TOAST` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:36` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Pulse in atmosphere (toast)`; kind `patch`; range `[0x17de0c8, 0x17de0d1)` (9 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x17de0c8, 0x17de0d1)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/PATCH_ATMO_TOAST` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/PATCH_GATE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/PATCH_GATE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:45` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Pulse in atmosphere (charge gate)`; kind `patch`; range `[0x17e6905, 0x17e690b)` (6 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x17e6905, 0x17e690b)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/PATCH_GATE` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/PATCH_OBS

- Tag: Unknown
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/PATCH_OBS` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:53` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: Unknown
- Evidence: `sigscan` reports `missing` for this patch entry (function `Pulse in atmosphere (path obstruct)`), so no owned range is available. Reproduce: run `tools/dev.ps1 sigscan` and read the `PulseTweaks/PATCH_OBS` ownership row in `.iss/sigscan.json`.
- Notes: The signature has zero matches on 187408, so the scanner has no range for this declared pulse path-obstruction patch. The range overlap check cannot compare an ISS candidate with this site; that is a coverage gap, not evidence of safety. It would be resolved by re-deriving the 187408 signature from the pinned runtime writer or a Ghidra observation. DQ-37 separately finds that the v4.0.11 release does not install PulseTweaks at all.
- Question: DQ-36, DQ-39
- Method: static-scan

History:
- 2026-12-06 — Unknown: `missing` on 187408; overlap effect recorded.

### PulseTweaks/PATCH_CHARGE_OBS

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/PATCH_CHARGE_OBS` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:61` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Pulse in atmosphere (charge obstruct)`; kind `patch`; range `[0x17e5625, 0x17e5632)` (13 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x17e5625, 0x17e5632)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/PATCH_CHARGE_OBS` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/PATCH_CRASH

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/PATCH_CRASH` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:71` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Pulse in atmosphere (planet crash)`; kind `patch`; range `[0x17e528c, 0x17e529f)` (19 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x17e528c, 0x17e529f)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/PATCH_CRASH` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/PATCH_GEO

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/PATCH_GEO` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:85` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Pulse in atmosphere (terrain crash)`; kind `patch`; range `[0x17e52d7, 0x17e5300)` (41 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x17e52d7, 0x17e5300)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/PATCH_GEO` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/PATCH_DEST

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/PATCH_DEST` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:101` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Pulse in atmosphere (end audio)`; kind `patch`; range `[0x17e520a, 0x17e520c)` (2 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x17e520a, 0x17e520c)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/PATCH_DEST` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/PATCH_ORBIT

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/PATCH_ORBIT` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:109` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Pulse in atmosphere (orbit abort)`; kind `patch`; range `[0x17e40b5, 0x17e40bd)` (8 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x17e40b5, 0x17e40bd)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/PATCH_ORBIT` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/PATCH_SURFACE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/PATCH_SURFACE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:117` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Pulse in atmosphere (sphere stop)`; kind `patch`; range `[0x17e8469, 0x17e846b)` (2 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x17e8469, 0x17e846b)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/PATCH_SURFACE` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/PATCH_FLAG

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/PATCH_FLAG` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:126` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Pulse in atmosphere (flag consumer)`; kind `patch`; range `[0x17e51e5, 0x17e51e7)` (2 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x17e51e5, 0x17e51e7)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/PATCH_FLAG` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/PATCH_PROX

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/PATCH_PROX` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:134` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Pulse in atmosphere (prox abort)`; kind `patch`; range `[0x17e15cc, 0x17e15ce)` (2 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x17e15cc, 0x17e15ce)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/PATCH_PROX` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PulseTweaks/PATCH_NAME

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PulseTweaks/PATCH_NAME` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/pulse_tweaks.rs:142` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Pulse in atmosphere (name abort)`; kind `patch`; range `[0x17e3de2, 0x17e3de6)` (4 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x17e3de2, 0x17e3de6)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PulseTweaks/PATCH_NAME` ownership row in `.iss/sigscan.json`.
- Notes: Static site only: DQ-37 finds that the v4.0.11 release does not install PulseTweaks, so this range is not runtime-owned by that artifact.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### TradeUITweaks/SHOP_INV_STORE_0

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `TradeUITweaks/SHOP_INV_STORE_0` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/trade_ui_tweaks.rs:42` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Shop inv store 0`; kind `patch`; range `[0x85bb3c, 0x85bb44)` (8 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x85bb3c, 0x85bb44)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `TradeUITweaks/SHOP_INV_STORE_0` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### TradeUITweaks/SHOP_INV_STORE_1

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `TradeUITweaks/SHOP_INV_STORE_1` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/trade_ui_tweaks.rs:49` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Shop inv store 1`; kind `patch`; range `[0x85bb56, 0x85bb5e)` (8 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x85bb56, 0x85bb5e)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `TradeUITweaks/SHOP_INV_STORE_1` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### TradeUITweaks/SHOP_INV_STORE_2

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `TradeUITweaks/SHOP_INV_STORE_2` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/trade_ui_tweaks.rs:56` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Shop inv store 2`; kind `patch`; range `[0x85bb70, 0x85bb78)` (8 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x85bb70, 0x85bb78)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `TradeUITweaks/SHOP_INV_STORE_2` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### TradeUITweaks/SHOP_INV_STORE_3

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `TradeUITweaks/SHOP_INV_STORE_3` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/trade_ui_tweaks.rs:63` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Shop inv store 3`; kind `patch`; range `[0x864072, 0x864079)` (7 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x864072, 0x864079)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `TradeUITweaks/SHOP_INV_STORE_3` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### TradeUITweaks/SHOP_INV_STORE_4

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `TradeUITweaks/SHOP_INV_STORE_4` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/trade_ui_tweaks.rs:70` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Shop inv store 4`; kind `patch`; range `[0x86409b, 0x8640a2)` (7 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x86409b, 0x8640a2)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `TradeUITweaks/SHOP_INV_STORE_4` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### TradeUITweaks/SHOP_INV_STORE_5

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `TradeUITweaks/SHOP_INV_STORE_5` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/trade_ui_tweaks.rs:77` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Shop inv store 5`; kind `patch`; range `[0x8640c4, 0x8640cb)` (7 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x8640c4, 0x8640cb)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `TradeUITweaks/SHOP_INV_STORE_5` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/QUICK_TEXT

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/QUICK_TEXT` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:141` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Quick Transfer container names`; kind `patch`; range `[0x6d427f, 0x6d4284)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6d427f, 0x6d4284)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/QUICK_TEXT` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### CraftFromStorage/QUICK_FREIGHTER

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `CraftFromStorage/QUICK_FREIGHTER` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/craft_from_storage.rs:140` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Quick Transfer freighter storage row`; kind `patch`; range `[0x6d3157, 0x6d3177)` (32 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6d3157, 0x6d3177)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `CraftFromStorage/QUICK_FREIGHTER` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/AWARD_UNITS_PATCH

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/AWARD_UNITS_PATCH` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:72` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Award units voice call`; kind `patch`; range `[0x5afdd7, 0x5afddc)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x5afdd7, 0x5afddc)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/AWARD_UNITS_PATCH` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/AWARD_NANITES_PATCH

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/AWARD_NANITES_PATCH` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:73` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Award nanites voice call`; kind `patch`; range `[0x5afe87, 0x5afe8c)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x5afe87, 0x5afe8c)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/AWARD_NANITES_PATCH` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/DEPOSIT_PATCH

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/DEPOSIT_PATCH` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:80` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Deposit button pass`; kind `patch`; range `[0x6c3eae, 0x6c3eb6)` (8 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6c3eae, 0x6c3eb6)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/DEPOSIT_PATCH` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/FILTER

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/FILTER` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:81` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Inventory lock dim`; kind `patch`; range `[0x6c93d0, 0x6c93d5)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6c93d0, 0x6c93d5)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/FILTER` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/NOTIFY_PATCH

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/NOTIFY_PATCH` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:82` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Sort click notice`; kind `patch`; range `[0x6c8901, 0x6c8906)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6c8901, 0x6c8906)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/NOTIFY_PATCH` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/SELL_TOAST_PATCH

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/SELL_TOAST_PATCH` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:85` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Sell toast voice call`; kind `patch`; range `[0x866eea, 0x866eef)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x866eea, 0x866eef)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/SELL_TOAST_PATCH` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### QuickTransferAll/SELL_VOICE_PATCH

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `QuickTransferAll/SELL_VOICE_PATCH` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/quick_transfer_all.rs:86` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Sell voice call`; kind `patch`; range `[0x8678a3, 0x8678a8)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x8678a3, 0x8678a8)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `QuickTransferAll/SELL_VOICE_PATCH` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### BiggerItemGrids/NEXT_PAGE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `BiggerItemGrids/NEXT_PAGE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/bigger_item_grids.rs:17` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Slot filler next page`; kind `patch`; range `[0x6dac79, 0x6dac7f)` (6 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6dac79, 0x6dac7f)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `BiggerItemGrids/NEXT_PAGE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### BiggerItemGrids/PREV_PAGE

- Tag: Unknown
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `BiggerItemGrids/PREV_PAGE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/bigger_item_grids.rs:10` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: Unknown
- Evidence: `sigscan` reports `unresolved-site` for this patch entry (function `Slot filler previous page`), so no owned range is available. Reproduce: run `tools/dev.ps1 sigscan` and read the `BiggerItemGrids/PREV_PAGE` ownership row in `.iss/sigscan.json`.
- Notes: This runtime 3-byte immediate patch has no fixed signature and is found only inside the slot filler at runtime. It is an `unresolved-site`, so the static range overlap check does not cover it and an ISS candidate could overlap it undetected. Resolving it requires a Ghidra/slot-filler-body observation on 187408 or a future catalog signature.
- Question: DQ-36, DQ-39
- Method: static-scan

History:
- 2026-12-06 — Unknown: `unresolved-site` on 187408; overlap effect recorded.

### BiggerItemGrids/SCALE_REDIRECT_SLOT_FILLER

- Tag: Unknown
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `BiggerItemGrids/SCALE_REDIRECT_SLOT_FILLER` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/bigger_item_grids.rs:12` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: Unknown
- Evidence: `sigscan` reports `unresolved-site` for this patch entry (function `Slot filler page-scale load`), so no owned range is available. Reproduce: run `tools/dev.ps1 sigscan` and read the `BiggerItemGrids/SCALE_REDIRECT_SLOT_FILLER` ownership row in `.iss/sigscan.json`.
- Notes: This 8-byte RIP-relative float-load redirect is found by scanning the slot-filler body at runtime and has no fixed signature. It is an `unresolved-site`, outside the static range overlap check, so overlap with this rewrite is Unknown. Resolving it requires a Ghidra/slot-filler-body observation on 187408 or a future catalog signature.
- Question: DQ-36, DQ-39
- Method: static-scan

History:
- 2026-12-06 — Unknown: `unresolved-site` on 187408; overlap effect recorded.

### BiggerItemGrids/SCALE_REDIRECT_TRANSFER_DOTS

- Tag: Unknown
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `BiggerItemGrids/SCALE_REDIRECT_TRANSFER_DOTS` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/bigger_item_grids.rs:12` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: Unknown
- Evidence: `sigscan` reports `unresolved-site` for this patch entry (function `Transfer Items page dots`), so no owned range is available. Reproduce: run `tools/dev.ps1 sigscan` and read the `BiggerItemGrids/SCALE_REDIRECT_TRANSFER_DOTS` ownership row in `.iss/sigscan.json`.
- Notes: This 8-byte page-scale redirect is located at runtime through the TRANSFER_RECEIVE_DESC anchor and has no fixed signature. It is an `unresolved-site`, outside the static range overlap check, so overlap with this rewrite is Unknown. Resolving it requires a Ghidra observation on 187408 or a future catalog signature.
- Question: DQ-36, DQ-39
- Method: static-scan

History:
- 2026-12-06 — Unknown: `unresolved-site` on 187408; overlap effect recorded.

### BiggerItemGrids/SCALE_REDIRECT_PRODUCT_DOTS

- Tag: Unknown
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `BiggerItemGrids/SCALE_REDIRECT_PRODUCT_DOTS` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/bigger_item_grids.rs:12` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: Unknown
- Evidence: `sigscan` reports `unresolved-site` for this patch entry (function `Craft Product page dots`), so no owned range is available. Reproduce: run `tools/dev.ps1 sigscan` and read the `BiggerItemGrids/SCALE_REDIRECT_PRODUCT_DOTS` ownership row in `.iss/sigscan.json`.
- Notes: This 8-byte page-scale redirect is located at runtime through the PRODUCTS_ALL anchor and has no fixed signature. It is an `unresolved-site`, outside the static range overlap check, so overlap with this rewrite is Unknown. Resolving it requires a Ghidra observation on 187408 or a future catalog signature.
- Question: DQ-36, DQ-39
- Method: static-scan

History:
- 2026-12-06 — Unknown: `unresolved-site` on 187408; overlap effect recorded.

### SmallerInventorySlots/FILTER_DIM

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `SmallerInventorySlots/FILTER_DIM` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/smaller_inventory_slots.rs:37` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Extra filter dim test`; kind `patch`; range `[0x6c94a7, 0x6c94ad)` (6 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6c94a7, 0x6c94ad)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `SmallerInventorySlots/FILTER_DIM` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### SmallerInventorySlots/FILTER_CUSTOM

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `SmallerInventorySlots/FILTER_CUSTOM` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/smaller_inventory_slots.rs:37` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Custom filter test`; kind `patch`; range `[0x6c93de, 0x6c93e6)` (8 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6c93de, 0x6c93e6)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `SmallerInventorySlots/FILTER_CUSTOM` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### SmallerInventorySlots/BUTTONS_TIPS

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `SmallerInventorySlots/BUTTONS_TIPS` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/smaller_inventory_slots.rs:38` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Extra filter button tooltips`; kind `patch`; range `[0x6c362d, 0x6c3631)` (4 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6c362d, 0x6c3631)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `SmallerInventorySlots/BUTTONS_TIPS` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### SmallerInventorySlots/BUTTONS_ICON_0

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `SmallerInventorySlots/BUTTONS_ICON_0` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/smaller_inventory_slots.rs:38` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Extra filter button icon 0`; kind `patch`; range `[0x6c397e, 0x6c3985)` (7 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6c397e, 0x6c3985)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `SmallerInventorySlots/BUTTONS_ICON_0` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### SmallerInventorySlots/BUTTONS_ICON_1

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `SmallerInventorySlots/BUTTONS_ICON_1` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/smaller_inventory_slots.rs:38` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Extra filter button icon 1`; kind `patch`; range `[0x6c3a44, 0x6c3a4b)` (7 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6c3a44, 0x6c3a4b)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `SmallerInventorySlots/BUTTONS_ICON_1` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### SmallerInventorySlots/BUTTONS_COUNT

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `SmallerInventorySlots/BUTTONS_COUNT` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/smaller_inventory_slots.rs:38` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Extra filter button count`; kind `patch`; range `[0x6c3c66, 0x6c3c67)` (1 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6c3c66, 0x6c3c67)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `SmallerInventorySlots/BUTTONS_COUNT` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### SmallerInventorySlots/BUTTONS_SKIP

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `SmallerInventorySlots/BUTTONS_SKIP` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/smaller_inventory_slots.rs:38` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Extra filter controller skip`; kind `patch`; range `[0x6c3a84, 0x6c3aa0)` (28 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6c3a84, 0x6c3aa0)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `SmallerInventorySlots/BUTTONS_SKIP` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### SmallerInventorySlots/HIDE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `SmallerInventorySlots/HIDE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/smaller_inventory_slots.rs:39` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Extra filter hide`; kind `patch`; range `[0x6c3cbc, 0x6c3cc1)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6c3cbc, 0x6c3cc1)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `SmallerInventorySlots/HIDE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### TradeUITweaks/SHOP_BUYFOR

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `TradeUITweaks/SHOP_BUYFOR` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/trade_ui_tweaks.rs:90` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Shop buy-for call`; kind `patch`; range `[0x865716, 0x86571b)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x865716, 0x86571b)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `TradeUITweaks/SHOP_BUYFOR` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### ToolModeBinds/FILTER_LOOP

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `ToolModeBinds/FILTER_LOOP` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/tool_mode_binds.rs:64` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Quick Menu weapon row filter`; kind `patch`; range `[0x1563d0d, 0x1563d1b)` (14 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x1563d0d, 0x1563d1b)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `ToolModeBinds/FILTER_LOOP` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### ToolModeBinds/ACTION_SITE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `ToolModeBinds/ACTION_SITE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/tool_mode_binds.rs:65` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Quick Menu weapon action call`; kind `patch`; range `[0x157065f, 0x1570664)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x157065f, 0x1570664)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `ToolModeBinds/ACTION_SITE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PickerTweaks/CRAFT_LIST_ADD_295

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PickerTweaks/CRAFT_LIST_ADD_295` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/picker_tweaks.rs:170` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Craft list technology add call`; kind `patch`; range `[0x6dead5, 0x6deada)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6dead5, 0x6deada)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PickerTweaks/CRAFT_LIST_ADD_295` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PickerTweaks/CRAFT_LIST_ADD_4BE

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PickerTweaks/CRAFT_LIST_ADD_4BE` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/picker_tweaks.rs:170` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Craft list technology add call`; kind `patch`; range `[0x6decfe, 0x6ded03)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6decfe, 0x6ded03)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PickerTweaks/CRAFT_LIST_ADD_4BE` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### PickerTweaks/CRAFT_LIST_ADD_7E9

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `PickerTweaks/CRAFT_LIST_ADD_7E9` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/picker_tweaks.rs:170` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Craft list product add call`; kind `patch`; range `[0x6df029, 0x6df02e)` (5 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x6df029, 0x6df02e)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `PickerTweaks/CRAFT_LIST_ADD_7E9` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### GalaxyMapFilters/LIST_IDS

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `GalaxyMapFilters/LIST_IDS` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/galaxy_map_filters.rs:70` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Galaxy map filter list ids`; kind `patch`; range `[0x138ba43, 0x138ba47)` (4 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x138ba43, 0x138ba47)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `GalaxyMapFilters/LIST_IDS` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.

### GalaxyMapFilters/LIST_BOUND

- Tag: Confirmed
- Game_Build: 187408
- Source: `.iss/sigscan.json` ownership row `GalaxyMapFilters/LIST_BOUND` (`tools/dev.ps1 sigscan`, `2026-12-06T23:25:13Z`, `NMS.exe` SHA-256 `6b656b4f…2521`); `docs/re-notes/data/nmsrs-ownership.toml` row sourced to `reference/NMS.rs/rust/crates/nms-sdk/src/sigs/galaxy_map_filters.rs:71` @ `9ebeada9bb78a0d370714909fef8481f113e3e80`
- Date: 2026-12-06
- Value: `unique`; function `Galaxy map filter list bound`; kind `patch`; range `[0x138bc9b, 0x138bc9c)` (1 bytes).
- Evidence: `sigscan` resolved the catalog patch pattern to `[0x138bc9b, 0x138bc9c)` on 187408. Reproduce: run `tools/dev.ps1 sigscan` from the repository root and read the `GalaxyMapFilters/LIST_BOUND` ownership row in `.iss/sigscan.json`.
- Question: DQ-36
- Method: static-scan

History:
- 2026-12-06 — Confirmed: unique static-scan range resolved on 187408.
