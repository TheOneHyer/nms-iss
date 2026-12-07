# Diagnosis question catalog

The Question_Catalog for the **diagnosis-probes** spec. Each row is one `Diagnosis_Question`: a stable `DQ-NN` identifier, one topic, the question a later spec needs answered, the specs that depend on it with the minimum `Confidence_Tag` each needs, and the planned resolution methods.

`iss-logic::question_catalog::parse_catalog` reads only the table rows beginning `| DQ-`. The header, separator, prose, and the gap list below are not catalog rows. `iss-tools re-lint` reports question coverage against these identifiers, and `diagnosis-summary.md` turns a row whose strongest answer is below its dependent spec's minimum into a blocker.

## Conventions

- **IDs are stable.** Never renumber or reuse a `DQ-NN` id; add new questions at the end. Fact entries name these ids in their `Question` field.
- **Topic** is one of `layout`, `reach`, `taking`, `picker`, `item-names`, `entry-points`, `loading`, `ownership`.
- **Needed by** is a comma-separated list of `<spec>:<Confidence_Tag>`. The tag is the minimum the named spec needs: `Confirmed`, `Inferred`, or `Unknown`. `Unknown` means the question must remain a tracked gap for that spec and may only be closed by the verification named in the question.
- **Method** is a comma-separated list of `reference`, `static-scan`, `ghidra`, `x64dbg`, `probe`. The probe method means an observe-only Probe_Session; this spec never writes game memory or calls a game function.
- Questions target Game_Build `187408` unless the row says otherwise. A different build gets its own observations rather than an overwrite.
- The `loading` topic is answered by source review, as the design requires. `DQ-34` belongs to packaging-and-release: the allowed method vocabulary has no manual-deployment token, so its `reference` method records the Vortex documentation review and its row names the real deployment test that must close it.

## Tracked Unknown gaps

Requirement 1.3 requires a question for every gap named by an **Unknown** value in `inferred-baseline.md`. These rows are those questions:

| Gap named in `inferred-baseline.md` | Question |
|---|---|
| PulseTweaks runtime hook installation is not established at this pin | DQ-37 |
| A complete de-duplicated runtime patch site list is Unknown from the declarative tables | DQ-38 |
| Exact range, line-of-sight, and area semantics are not sourced | DQ-11 |
| Whether calling a take/transfer function directly is complete and side-effect-safe is Unknown | DQ-17 |
| Vortex-specific deployment behavior is not sourced (packaging-and-release) | DQ-34 |

## Catalog

| ID | Topic | Question | Needed by | Method |
|----|-------|----------|-----------|--------|
| DQ-01 | layout | Where do the cGcPlayerState inventory arrays mInventories, mVehicleInventories, mVehicleTechInventories, mShipInventories, mShipInventoriesCargo, and mShipInventoriesTechOnly sit on Game_Build 187408, and what are their element counts and strides? | search-and-grid:Confirmed, sort-and-organize:Confirmed | reference, static-scan, probe |
| DQ-02 | layout | What is the Game_Build 187408 layout of cGcInventoryStore, including its size and the offsets of miWidth, miHeight, miCapacity, mStore, mStoreHistory, meStackSizeGroup, maSpecialSlots, mLayoutDescriptor, mClass, and mInventoryName? | search-and-grid:Confirmed, sort-and-organize:Confirmed | reference, static-scan, probe |
| DQ-03 | layout | What are the Game_Build 187408 layouts of cGcInventoryElement, cGcInventoryIndex, and cGcInventorySpecialSlot, including their sizes and field offsets? | search-and-grid:Confirmed, sort-and-organize:Confirmed | reference, static-scan, probe |
| DQ-04 | layout | How does the Game_Build 187408 valid-slot bit array mark valid, invalid, special, and empty slots, and how is an empty inventory element represented? | search-and-grid:Confirmed, sort-and-organize:Confirmed | reference, probe |
| DQ-05 | layout | Which mInventories indices hold the exosuit, exosuit technology, exosuit cargo, multi-tool, freighter, and ten storage-container inventories on Game_Build 187408? | search-and-grid:Confirmed, sort-and-organize:Confirmed | reference, static-scan, probe |
| DQ-06 | layout | How is an inventory element's maximum stack amount determined on Game_Build 187408, including the role of the store's stack-size group and the element type? | search-and-grid:Confirmed, sort-and-organize:Confirmed | reference, ghidra, probe |
| DQ-07 | layout | Which readable signal shows that the player state and inventory arrays are loaded and consistent rather than in a loading screen or save transition? | search-and-grid:Confirmed | reference, probe |
| DQ-08 | reach | Which game function or data produces the list of containers the game treats as accessible from the player's current location on Game_Build 187408, including the base-chest and reachable helpers used by NMS.rs? | search-and-grid:Confirmed, sort-and-organize:Confirmed | reference, static-scan, ghidra, probe |
| DQ-09 | reach | How does that accessible-container list change when the player crosses a base-area boundary, boards and leaves a freighter, and enters and leaves a ship, as observed in a Probe_Session on the Test_Save? | search-and-grid:Confirmed | probe |
| DQ-10 | reach | Can a loaded storage-container inventory that the game does not list as accessible be distinguished from a listed one, and by which readable field or call? | search-and-grid:Confirmed | reference, probe |
| DQ-11 | reach | What are the numeric range, line-of-sight test, wall and floor semantics, freighter range, and complete area rule of the game's in-reach list on Game_Build 187408? This gap remains Unknown where a read-only probe cannot establish an aspect. | search-and-grid:Confirmed, sort-and-organize:Confirmed | reference, probe |
| DQ-12 | reach | On which thread is the accessible-container list produced, and how often does it change during normal play? | search-and-grid:Inferred | static-scan, probe |
| DQ-13 | taking | Which game functions run, in order, when the player moves an item from a storage container into the exosuit inventory through the game's own UI? | search-and-grid:Confirmed, sort-and-organize:Confirmed | reference, static-scan, probe |
| DQ-14 | taking | What are the source and destination amounts before and after each observed take, including a take that fills the destination stack and a take into a full inventory? | search-and-grid:Confirmed, sort-and-organize:Confirmed | probe |
| DQ-15 | taking | Which functions in the observed take sequence lie inside an NMS.rs-owned hook or patch range on Game_Build 187408? | search-and-grid:Confirmed, sort-and-organize:Inferred | static-scan, probe |
| DQ-16 | taking | How do cGcInventoryStore::Add and cGcInventoryStore::Remove behave when the game itself calls them, including partial moves, stack limits, capacity failures, and rollback? | search-and-grid:Confirmed, sort-and-organize:Confirmed | reference, probe |
| DQ-17 | taking | Is calling any take or transfer function directly from ISS safe and complete, and do the source and destination stack amounts stay correct after a direct ISS call in the later in-game verification required of search-and-grid? Suitability stays Unknown in this spec, which never calls a game function. | search-and-grid:Unknown | reference, probe |
| DQ-18 | picker | What is the Game_Build 187408 location and type of the picker popup's first-card scroll offset at popup +0x14D18, and when does it change? | search-and-grid:Confirmed | reference, static-scan, probe |
| DQ-19 | picker | How is the inventory page's lfScrollOffset passed to and retained by cGcFrontendPageFunctions::DoInventorySlots, separately from the picker popup offset? | search-and-grid:Confirmed | reference, probe |
| DQ-20 | picker | How does mouse-wheel and controller scroll input reach each scroll offset, as observed in a Probe_Session? | search-and-grid:Confirmed | probe |
| DQ-21 | picker | Which picker and scrolling functions lie inside NMS.rs-owned hook or patch ranges on Game_Build 187408? | search-and-grid:Confirmed | static-scan, probe |
| DQ-22 | item-names | How do an inventory element's Id and Type identify its product, substance, or technology definition on Game_Build 187408? | search-and-grid:Confirmed, sort-and-organize:Confirmed | reference, static-scan, probe |
| DQ-23 | item-names | Where is an item's localized display name obtained, and does the lookup require a game function call or only memory reads? | search-and-grid:Confirmed | reference, ghidra, probe |
| DQ-24 | item-names | Which item category, stack, and classification fields does the inventory UI show, and where are they read from? | search-and-grid:Confirmed, sort-and-organize:Inferred | reference, probe |
| DQ-25 | item-names | How is a custom storage-container name stored, how is it encoded, and how does the game fall back when no custom name is set? | search-and-grid:Confirmed | reference, probe |
| DQ-26 | entry-points | Is there a per-frame entry point on the game thread with a unique Game_Build 187408 signature and no nmsrs-overlap finding, and if not, why was every candidate rejected? | loader-and-skeleton:Confirmed | reference, static-scan, ghidra, probe |
| DQ-27 | entry-points | Is there an inventory-page UI entry point with a unique Game_Build 187408 signature and no nmsrs-overlap finding, and if not, why was every candidate rejected? | loader-and-skeleton:Confirmed | reference, static-scan, ghidra, probe |
| DQ-28 | entry-points | When does the game call each candidate entry point, on which thread, and how often during normal play? | loader-and-skeleton:Confirmed | static-scan, probe |
| DQ-29 | entry-points | Which hooks and patches make cGcApplication::Update, cGcFrontendPageFunctions::DoInventorySlots, and cGcInventoryStore::Sort NMS.rs-owned and unavailable to ISS while NMS.rs owns them? | loader-and-skeleton:Inferred | reference, static-scan |
| DQ-30 | loading | Does NMS.rs at its pinned commit provide a mechanism to load a separate mod DLL, and what are that mechanism's file locations, load order, and support source? | loader-and-skeleton:Confirmed | reference |
| DQ-31 | loading | Is an ASI loader running alongside NMS.rs a supported way to load a separate DLL, which direct or indirect import routes does the current NMS.exe expose, and what source supports that route? | loader-and-skeleton:Confirmed | reference |
| DQ-32 | loading | Which loading routes keep the ISS artifact named iss_dll.dll or another name other than winhttp.dll, and which names must never be produced? | loader-and-skeleton:Confirmed, packaging-and-release:Inferred | reference |
| DQ-33 | loading | If the pinned NMS.rs source establishes no supported separate-DLL route, what independently verified loading mechanism can replace the blocker, given that loader-and-skeleton must not use an ASI-loader route while it remains? | loader-and-skeleton:Confirmed | reference |
| DQ-34 | loading | How does Vortex Standard Deployment map a deterministic ISS archive beside NMS.rs, and what enable, disable, update, and overwrite behavior results? Resolve with a real Vortex deployment test in packaging-and-release; the pinned references do not mention Vortex. | packaging-and-release:Confirmed | reference |
| DQ-35 | ownership | Which functions and code sites does NMS.rs hook or patch at its pinned commit, including declarative CodePatch entries and the runtime patch families not in those tables? | loader-and-skeleton:Inferred | reference |
| DQ-36 | ownership | What is the Signature_Scanner result for every Ownership_Catalog entry on Game_Build 187408, including unique, ambiguous, missing, invalid-target, unresolved-site, and nmsrs-overlap findings? | loader-and-skeleton:Confirmed | static-scan |
| DQ-37 | ownership | Does the NMS.rs release artifact for the pinned version actually install the PulseTweaks UPD and FIND hooks and its twelve declared patches, or does their runtime ownership remain Unknown? | loader-and-skeleton:Inferred | reference |
| DQ-38 | ownership | What complete de-duplicated list of NMS.rs runtime patch sites, including runtime caves that have no declarative signature, must the overlap check cover on Game_Build 187408? | loader-and-skeleton:Inferred | reference, static-scan |
| DQ-39 | ownership | For each ambiguous, missing, or unresolved NMS.rs ownership entry on Game_Build 187408, what remains Unknown and how does that limit the overlap check? | loader-and-skeleton:Inferred | static-scan |
