"""Observe-only item identity and display-name diagnostics (Requirement 16).

Pressing F7 snapshots the item definitions needed by the exosuit inventories
(``mInventories[0..2]``) and the first storage container
(``mInventories[12]``):

* each store's item ids and types, plus the container's ``mInventoryName``
  including the ``BLD_STORAGE_NAME`` fallback;
* the matching ``cGcProductData``, ``cGcRealitySubstanceData``, and
  ``cGcTechnology`` entries from the ``cGcRealityManager`` tables, with the
  category, stack, and classification fields used by the inventory UI.

An after hook on ``cTkLanguageManagerBase::Translate_internal`` records the id
string passed to the game's text lookup and the display string it returned, so
the definition's ``Name`` and ``ID`` fields can be tied to what the player
reads.  The hook never calls ``Translate`` or ``Translate_internal``; the
argument and result pointers are read through :mod:`iss_probe.memory`.

Every game-memory read is guarded by ``VirtualQuery``.  The probe writes no
game memory, calls no game function, and marks records layout-unverified when
the session has a Build_Mismatch.
"""

from __future__ import annotations

import ctypes
import math
import struct
import threading
import time
import traceback
from dataclasses import dataclass
from typing import Any

import nmspy.data.types as nms
from nmspy.common import gameData
from nmspy.data import enums
from pymhf.core.hooking import on_key_pressed

from iss_probe import core, memory
from iss_probe.adapter import ProbeMod
from iss_probe.hooks import observe

PROBE_NAME = "item_names"
SNAPSHOT_HOTKEY = "f7"
TRANSLATE_CATALOG_ID = "nmspy.cTkLanguageManagerBase.Translate_internal"

# cGcApplication / cGcGameState / cGcPlayerState (nmspy 187080.0).
APPLICATION_MP_DATA = 0x38
APPLICATION_DATA_REALITY_MANAGER = 0x60
APPLICATION_DATA_GAME_STATE = 0xEB0
GAME_STATE_PLAYER_STATE = 0xAAD0
PLAYER_INVENTORIES = 0x910

# cGcInventoryStore (nmspy 187080.0).
STORE_STRIDE = 0x248
STORE_HEADER_SIZE = 0x204
STORE_VECTOR_OFFSET = 0x88
STORE_NAME_OFFSET = 0x104
STORE_NAME_SIZE = 0x100

# cGcInventoryElement.
ELEMENT_SIZE = 0x30
ELEMENT_INDEX = 0x10
ELEMENT_AMOUNT = 0x18
ELEMENT_MAX_AMOUNT = 0x20
ELEMENT_TYPE = 0x24

# Inventory indices from the reference baselines: 0 exosuit, 1 exosuit
# technology, 2 exosuit cargo, 12..21 the ten storage containers.
SNAPSHOT_STORES = (
    (0, "exosuit"),
    (1, "exosuit_technology"),
    (2, "exosuit_cargo"),
    (12, "storage_container_0"),
)
DEFAULT_CONTAINER_NAME_ID = "BLD_STORAGE_NAME"
STORE_ELEMENT_BOUND = 256

# cGcInventoryType values.
SUBSTANCE_TYPE = 0
TECHNOLOGY_TYPE = 1
PRODUCT_TYPE = 2

TEXT_LIMIT = 512
TEXT_CHUNK = 32
TEXT_RECORDS_PER_SECOND = 20


@dataclass(frozen=True)
class DefinitionTable:
    """One cGcRealityManager table that supplies a definition kind."""

    type_value: int
    kind: str
    manager_offset: int
    array_offset: int
    stride: int
    id_offset: int
    bound: int


DEFINITION_TABLE_FIELDS = {
    SUBSTANCE_TYPE: "mpSubstanceTable",
    TECHNOLOGY_TYPE: "mpTechnologyTable",
    PRODUCT_TYPE: "mpProductTable",
}

DEFINITION_TABLES = (
    DefinitionTable(
        type_value=SUBSTANCE_TYPE,
        kind="substance",
        manager_offset=0x08,
        array_offset=0x10,
        stride=0x1A0,
        id_offset=0xC8,
        bound=4096,
    ),
    DefinitionTable(
        type_value=TECHNOLOGY_TYPE,
        kind="technology",
        manager_offset=0x10,
        array_offset=0x0,
        stride=0x2E0,
        id_offset=0x108,
        bound=4096,
    ),
    DefinitionTable(
        type_value=PRODUCT_TYPE,
        kind="product",
        manager_offset=0x18,
        array_offset=0x0,
        stride=0x300,
        id_offset=0x150,
        bound=8192,
    ),
)


def _hex(value: int | None) -> str | None:
    if value is None:
        return None
    return f"0x{value:X}"


def _decode_bytes(raw: bytes) -> str:
    return raw.decode("utf-8", errors="backslashreplace")


def _id_bytes(raw: bytes) -> bytes:
    return raw.split(b"\0", 1)[0]


def _structure_address(value: Any) -> int | None:
    """Return the address of an nmspy structure without reading its fields."""
    if value is None:
        return None
    try:
        address = ctypes.addressof(value)
    except (TypeError, ValueError):
        try:
            address = ctypes.cast(value, ctypes.c_void_p).value
        except (TypeError, ValueError, ctypes.ArgumentError):
            return None
    if not isinstance(address, int) or address <= 0:
        return None
    return address


def _pointer_value(value: Any) -> int | None:
    """Return an integer pointer argument/result without dereferencing it."""
    if value is None:
        return None
    if isinstance(value, int):
        return value if value > 0 else None
    if isinstance(value, (bytes, str)):
        return None

    raw = getattr(value, "value", None)
    if isinstance(raw, int):
        return raw if raw > 0 else None

    try:
        address = ctypes.cast(value, ctypes.c_void_p).value
    except (TypeError, ValueError, ctypes.ArgumentError):
        return None
    if not isinstance(address, int) or address <= 0:
        return None
    return address


def _safe_read(address: int | None, size: int) -> bytes | None:
    """Read *size* bytes only after VirtualQuery approves the whole range."""
    if address is None or address <= 0 or size < 0:
        return None
    result = memory.read_bytes(address, size)
    if isinstance(result, memory.ReadFailure):
        return None
    return result


def _read_u64(address: int | None) -> int | None:
    raw = _safe_read(address, 8)
    if raw is None:
        return None
    return int.from_bytes(raw, "little", signed=False)


def _read_c_string(address: int | None, limit: int = TEXT_LIMIT) -> str | None:
    """Read a NUL-terminated UTF-8 string with bounded, guarded reads."""
    if address is None or address <= 0 or limit <= 0:
        return None

    data = bytearray()
    for offset in range(0, limit, TEXT_CHUNK):
        size = min(TEXT_CHUNK, limit - offset)
        chunk = memory.read_bytes(address + offset, size)
        if isinstance(chunk, memory.ReadFailure):
            # A chunk can straddle an unreadable page even when the string
            # ends inside it.  Fall back to byte reads so only the bytes the
            # string actually needs are required to be readable.
            for index in range(size):
                byte = memory.read_bytes(address + offset + index, 1)
                if isinstance(byte, memory.ReadFailure):
                    return None
                if byte == b"\0":
                    return _decode_bytes(bytes(data))
                data.extend(byte)
            continue

        if b"\0" in chunk:
            data.extend(chunk.split(b"\0", 1)[0])
            return _decode_bytes(bytes(data))
        data.extend(chunk)

    return _decode_bytes(bytes(data))


def _read_string_argument(value: Any) -> str | None:
    """Read a c_char_p64 hook argument or result without dereferencing it."""
    if value is None:
        return None
    if isinstance(value, bytes):
        return _decode_bytes(value.split(b"\0", 1)[0])
    if isinstance(value, str):
        return value

    raw = getattr(value, "value", None)
    if isinstance(raw, bytes):
        return _decode_bytes(raw.split(b"\0", 1)[0])
    return _read_c_string(_pointer_value(value))


def _read_default_text(value: Any) -> str | None:
    """Read the optional TkID<0x20> default-return pointer, when present."""
    address = _pointer_value(value)
    if address is None:
        return None
    raw = _safe_read(address, 0x20)
    if raw is None:
        return None
    return _decode_bytes(_id_bytes(raw))


def _fixed_text(raw: bytes, offset: int, size: int) -> str:
    return _decode_bytes(_id_bytes(raw[offset : offset + size]))


def _enum_field(enum_type: Any, value: int) -> dict[str, Any]:
    try:
        name = enum_type(value).name
    except (TypeError, ValueError, OverflowError):
        name = None
    return {"value": value, "name": name}


def _finite_or_none(value: float) -> float | None:
    return value if math.isfinite(value) else None


class ItemNamesProbe(ProbeMod):
    """Snapshot item definitions and observed localized display strings."""

    probe_name = PROBE_NAME

    def __init__(self) -> None:
        self._snapshot_lock = threading.Lock()
        self._state_lock = threading.Lock()
        self._text_lock = threading.Lock()
        self._snapshot_number = 0
        self._text_pairs: dict[str, str | None] = {}
        self._seen_pairs: set[tuple[str, str | None]] = set()
        self._text_read_failures = 0
        self._text_limiter = core.RateLimiter(
            TEXT_RECORDS_PER_SECOND,
            time.monotonic,
            self._emit_dropped,
        )
        super().__init__()

    # -- output -----------------------------------------------------------

    def _emit_dropped(self, data: Any) -> None:
        self.write_record("dropped", dict(data))

    def _current_marker(self) -> int:
        lock = getattr(self, "_iss_marker_lock", None)
        if lock is None:
            return 0
        with lock:
            return int(getattr(self, "_iss_marker_number", 0))

    def _emit(self, kind: str, data: dict[str, Any]) -> dict[str, Any]:
        """Write one record with marker and Build_Mismatch layout state."""
        fields: dict[str, Any] = {}
        marker = self._current_marker()
        if marker > 0:
            fields["marker"] = marker
        record = memory.layout_record(self._iss_session.header, fields)
        return self.write_record(kind, dict(data), **record)

    def _observation(self, data: dict[str, Any]) -> dict[str, Any]:
        return self._emit("observation", data)

    def _anomaly(
        self,
        reason: str,
        *,
        snapshot: int | None = None,
        **details: Any,
    ) -> None:
        data: dict[str, Any] = {"reason": reason}
        if snapshot is not None:
            data["snapshot"] = snapshot
        data.update(details)
        self._emit("anomaly", data)

    # -- text lookup ------------------------------------------------------

    def _translation_snapshot(self) -> dict[str, str | None]:
        with self._text_lock:
            return dict(self._text_pairs)

    def _remember_text(
        self,
        text: str,
        translated: str | None,
        default_text: str | None,
    ) -> None:
        pair = (text, translated)
        with self._text_lock:
            if pair in self._seen_pairs:
                return
            self._seen_pairs.add(pair)
            self._text_pairs[text] = translated

        if not self._text_limiter.allow(TRANSLATE_CATALOG_ID):
            return
        data: dict[str, Any] = {
            "record": "text-pair",
            "id": text,
            "string": translated,
        }
        if default_text:
            data["default"] = default_text
        self._observation(data)

    @observe(TRANSLATE_CATALOG_ID)
    @nms.cTkLanguageManagerBase.Translate_internal.after
    def on_translate_internal(
        self,
        this,
        lpacText,
        lpacDefaultReturnValue,
        _result_=None,
    ) -> None:
        """Record an id/display-string pair after the game's own lookup."""
        text = _read_string_argument(lpacText)
        if text is None:
            with self._state_lock:
                self._text_read_failures += 1
            return
        if not text:
            return

        translated = _read_string_argument(_result_)
        default_text = _read_default_text(lpacDefaultReturnValue)
        self._remember_text(text, translated, default_text)

    # -- store snapshots --------------------------------------------------

    def _read_context(
        self,
        snapshot: int,
    ) -> tuple[int, int] | None:
        """Return (player_state, reality_manager) from guarded pointers."""
        try:
            application = gameData.GcApplication
        except (SystemExit, KeyboardInterrupt):
            raise
        except BaseException as exc:
            self._anomaly(
                "application lookup failed",
                snapshot=snapshot,
                error=str(exc),
            )
            return None

        if application is None:
            self._anomaly("cGcApplication is not available", snapshot=snapshot)
            return None

        application_address = _structure_address(application)
        if application_address is None:
            self._anomaly(
                "cGcApplication has no readable address",
                snapshot=snapshot,
            )
            return None

        data_address = _read_u64(application_address + APPLICATION_MP_DATA)
        if data_address is None or data_address <= 0:
            self._anomaly(
                "cGcApplication.mpData read failed",
                snapshot=snapshot,
                application=_hex(application_address),
                address=_hex(application_address + APPLICATION_MP_DATA),
            )
            return None

        player_state = (
            data_address + APPLICATION_DATA_GAME_STATE + GAME_STATE_PLAYER_STATE
        )
        reality_manager = data_address + APPLICATION_DATA_REALITY_MANAGER
        self._observation(
            {
                "record": "context",
                "snapshot": snapshot,
                "application": _hex(application_address),
                "data": _hex(data_address),
                "player_state": _hex(player_state),
                "reality_manager": _hex(reality_manager),
            }
        )
        return player_state, reality_manager

    def _read_store(
        self,
        snapshot: int,
        index: int,
        role: str,
        player_state: int,
        translations: dict[str, str | None],
    ) -> tuple[dict[str, Any] | None, dict[int, dict[bytes, list[dict[str, Any]]]]]:
        store_address = player_state + PLAYER_INVENTORIES + index * STORE_STRIDE
        header = _safe_read(store_address, STORE_HEADER_SIZE)
        if header is None:
            self._anomaly(
                "store header read failed",
                snapshot=snapshot,
                store_index=index,
                role=role,
                address=_hex(store_address),
                size=STORE_HEADER_SIZE,
            )
            return None, {}

        name_bytes = _id_bytes(
            header[STORE_NAME_OFFSET : STORE_NAME_OFFSET + STORE_NAME_SIZE]
        )
        name = _decode_bytes(name_bytes)
        placeholder = name_bytes == DEFAULT_CONTAINER_NAME_ID.encode("ascii")
        printable = all(byte >= 0x20 and byte != 0x7F for byte in name_bytes)
        custom_name = name if name_bytes and not placeholder and printable else None
        fallback: dict[str, Any] | None = None
        if custom_name is None:
            reason = (
                "placeholder"
                if placeholder
                else "empty"
                if not name_bytes
                else "unprintable"
            )
            fallback = {
                "id": DEFAULT_CONTAINER_NAME_ID,
                "string": translations.get(DEFAULT_CONTAINER_NAME_ID),
                "reason": reason,
            }

        allocated, count, data_address = struct.unpack_from(
            "<IIQ", header, STORE_VECTOR_OFFSET
        )
        length = memory.read_vector_len(
            data_address,
            data_address + count * ELEMENT_SIZE,
            ELEMENT_SIZE,
            STORE_ELEMENT_BOUND,
        )
        items: list[dict[str, Any]] = []
        wanted: dict[int, dict[bytes, list[dict[str, Any]]]] = {}
        readable = True

        if not isinstance(length, int):
            anomaly = dict(length.get("data", {}))
            anomaly.update(
                {
                    "snapshot": snapshot,
                    "store_index": index,
                    "role": role,
                    "vector": "mStore",
                }
            )
            self._emit("anomaly", anomaly)
            readable = False
            length = 0
        elif count > allocated:
            self._anomaly(
                "vector length exceeds allocated size",
                snapshot=snapshot,
                store_index=index,
                role=role,
                length=count,
                allocated=allocated,
            )

        if length and data_address > 0:
            payload = _safe_read(data_address, length * ELEMENT_SIZE)
            if payload is None:
                self._anomaly(
                    "store element array read failed",
                    snapshot=snapshot,
                    store_index=index,
                    role=role,
                    address=_hex(data_address),
                    length=length,
                )
                readable = False
            else:
                for element_index in range(length):
                    base = element_index * ELEMENT_SIZE
                    raw_id = _id_bytes(payload[base : base + 0x10])
                    if not raw_id:
                        continue
                    type_value = struct.unpack_from("<i", payload, base + ELEMENT_TYPE)[
                        0
                    ]
                    x, y = struct.unpack_from("<ii", payload, base + ELEMENT_INDEX)
                    amount = struct.unpack_from("<i", payload, base + ELEMENT_AMOUNT)[0]
                    max_amount = struct.unpack_from(
                        "<i", payload, base + ELEMENT_MAX_AMOUNT
                    )[0]
                    item = {
                        "id": _decode_bytes(raw_id),
                        "type": type_value,
                        "x": x,
                        "y": y,
                        "amount": amount,
                        "max_amount": max_amount,
                    }
                    items.append(item)
                    occurrence = {
                        "role": role,
                        "array": "mInventories",
                        "store_index": index,
                        "x": x,
                        "y": y,
                        "amount": amount,
                    }
                    wanted.setdefault(type_value, {}).setdefault(raw_id, []).append(
                        occurrence
                    )
        elif length:
            self._anomaly(
                "store element data pointer is null",
                snapshot=snapshot,
                store_index=index,
                role=role,
                length=length,
            )
            readable = False

        store = {
            "record": "store",
            "snapshot": snapshot,
            "role": role,
            "array": "mInventories",
            "store_index": index,
            "address": _hex(store_address),
            "readable": readable,
            "name": name,
            "name_raw_hex": name_bytes.hex().upper(),
            "name_is_printable": printable,
            "name_is_placeholder": placeholder,
            "custom_name": custom_name,
            "fallback": fallback,
            "display_name": (
                custom_name
                if custom_name is not None
                else None
                if fallback is None
                else fallback["string"]
            ),
            "mStore": {
                "allocated": allocated,
                "length": count,
                "data_address": _hex(data_address),
                "bound": STORE_ELEMENT_BOUND,
                "readable": readable,
                "items": items,
            },
        }
        return store, wanted

    # -- definition snapshots --------------------------------------------

    def _definition_common(
        self,
        snapshot: int,
        table: DefinitionTable,
        table_index: int,
        address: int,
        raw_id: bytes,
    ) -> dict[str, Any]:
        item_id = _decode_bytes(raw_id)
        return {
            "record": "definition",
            "snapshot": snapshot,
            "kind": table.kind,
            "table": f"cGcRealityManager.{DEFINITION_TABLE_FIELDS[table.type_value]}",
            "table_index": table_index,
            "address": _hex(address),
            "id": item_id,
            "id_hex": raw_id.hex().upper(),
        }

    def _add_name_translations(
        self,
        definition: dict[str, Any],
        name: str,
        translations: dict[str, str | None],
    ) -> None:
        item_id = definition["id"]
        if name in translations:
            definition["name_translation"] = translations[name]
        if item_id in translations:
            definition["id_translation"] = translations[item_id]
        if "name_translation" in definition:
            definition["display_name"] = definition["name_translation"]
        elif "id_translation" in definition:
            definition["display_name"] = definition["id_translation"]

    def _product_definition(
        self,
        snapshot: int,
        table: DefinitionTable,
        table_index: int,
        address: int,
        raw: bytes,
        raw_id: bytes,
        translations: dict[str, str | None],
    ) -> dict[str, Any]:
        definition = self._definition_common(
            snapshot, table, table_index, address, raw_id
        )
        name = _fixed_text(raw, 0x1F0, 0x80)
        definition.update(
            {
                "name": name,
                "name_lower": _fixed_text(raw, 0x270, 0x80),
                "name_source": "cGcProductData.Name+0x1F0",
                "product_category": _enum_field(
                    enums.cGcProductCategory,
                    struct.unpack_from("<I", raw, 0x1E8)[0],
                ),
                "substance_category": _enum_field(
                    enums.cGcRealitySubstanceCategory,
                    struct.unpack_from("<I", raw, 0x198)[0],
                ),
                "rarity": _enum_field(
                    enums.cGcRarity,
                    struct.unpack_from("<I", raw, 0x1D8)[0],
                ),
                "legality": _enum_field(
                    enums.cGcLegality,
                    struct.unpack_from("<I", raw, 0x1C8)[0],
                ),
                "trade_category": _enum_field(
                    enums.cGcTradeCategory,
                    struct.unpack_from("<I", raw, 0x1E4)[0],
                ),
                "wiki_category": struct.unpack_from("<I", raw, 0x1EC)[0],
                "stack_multiplier": struct.unpack_from("<i", raw, 0x1E0)[0],
                "base_value": struct.unpack_from("<i", raw, 0x194)[0],
                "charge_value": struct.unpack_from("<i", raw, 0x19C)[0],
                "level": struct.unpack_from("<i", raw, 0x1CC)[0],
                "recipe_cost": struct.unpack_from("<i", raw, 0x1DC)[0],
                "craft_amount_multiplier": struct.unpack_from("<i", raw, 0x1AC)[0],
                "craft_amount_step_size": struct.unpack_from("<i", raw, 0x1B0)[0],
                "default_craft_amount": struct.unpack_from("<i", raw, 0x1B4)[0],
                "flags": {
                    "can_send_to_other_players": bool(raw[0x2F0]),
                    "consumable": bool(raw[0x2F1]),
                    "cooking_ingredient": bool(raw[0x2F2]),
                    "egg_modifier_ingredient": bool(raw[0x2F3]),
                    "good_for_selling": bool(raw[0x2F4]),
                    "is_craftable": bool(raw[0x2F5]),
                    "is_techbox": bool(raw[0x2F6]),
                    "never_pinnable": bool(raw[0x2F7]),
                    "pin_objective_easy_to_refine": bool(raw[0x2F8]),
                },
            }
        )
        self._add_name_translations(definition, name, translations)
        return definition

    def _substance_definition(
        self,
        snapshot: int,
        table: DefinitionTable,
        table_index: int,
        address: int,
        raw: bytes,
        raw_id: bytes,
        translations: dict[str, str | None],
    ) -> dict[str, Any]:
        definition = self._definition_common(
            snapshot, table, table_index, address, raw_id
        )
        name = _fixed_text(raw, 0x134, 0x20)
        definition.update(
            {
                "name": name,
                "name_lower": _fixed_text(raw, 0x154, 0x20),
                "symbol": _fixed_text(raw, 0x174, 0x20),
                "name_source": "cGcRealitySubstanceData.Name+0x134",
                "category": _enum_field(
                    enums.cGcRealitySubstanceCategory,
                    struct.unpack_from("<I", raw, 0x110)[0],
                ),
                "rarity": _enum_field(
                    enums.cGcRarity,
                    struct.unpack_from("<I", raw, 0x128)[0],
                ),
                "legality": _enum_field(
                    enums.cGcLegality,
                    struct.unpack_from("<I", raw, 0x11C)[0],
                ),
                "trade_category": _enum_field(
                    enums.cGcTradeCategory,
                    struct.unpack_from("<I", raw, 0x130)[0],
                ),
                "stack_multiplier": struct.unpack_from("<i", raw, 0x12C)[0],
                "base_value": struct.unpack_from("<i", raw, 0x10C)[0],
                "charge_value": struct.unpack_from("<i", raw, 0x114)[0],
                "flags": {
                    "cooking_ingredient": bool(raw[0x194]),
                    "easy_to_refine": bool(raw[0x195]),
                    "egg_modifier_ingredient": bool(raw[0x196]),
                    "good_for_selling": bool(raw[0x197]),
                    "only_found_at_space_pois": bool(raw[0x198]),
                    "only_found_in_purple_systems": bool(raw[0x199]),
                    "wiki_enabled": bool(raw[0x19B]),
                },
            }
        )
        self._add_name_translations(definition, name, translations)
        return definition

    def _technology_definition(
        self,
        snapshot: int,
        table: DefinitionTable,
        table_index: int,
        address: int,
        raw: bytes,
        raw_id: bytes,
        translations: dict[str, str | None],
    ) -> dict[str, Any]:
        definition = self._definition_common(
            snapshot, table, table_index, address, raw_id
        )
        name = _fixed_text(raw, 0x1C4, 0x80)
        definition.update(
            {
                "name": name,
                "name_lower": _fixed_text(raw, 0x244, 0x80),
                "name_source": "cGcTechnology.Name+0x1C4",
                "technology_category": _enum_field(
                    enums.cGcTechnologyCategory,
                    struct.unpack_from("<I", raw, 0x194)[0],
                ),
                "charge_type": _enum_field(
                    enums.cGcRealitySubstanceCategory,
                    struct.unpack_from("<I", raw, 0x1A0)[0],
                ),
                "rarity": _enum_field(
                    enums.cGcTechnologyRarity,
                    struct.unpack_from("<I", raw, 0x1B0)[0],
                ),
                "tech_shop_rarity": _enum_field(
                    enums.cGcTechnologyRarity,
                    struct.unpack_from("<I", raw, 0x1BC)[0],
                ),
                "base_value": struct.unpack_from("<i", raw, 0x190)[0],
                "charge_amount": struct.unpack_from("<i", raw, 0x198)[0],
                "charge_multiplier": _finite_or_none(
                    struct.unpack_from("<f", raw, 0x19C)[0]
                ),
                "fragment_cost": struct.unpack_from("<i", raw, 0x1A8)[0],
                "level": struct.unpack_from("<i", raw, 0x1AC)[0],
                "required_level": struct.unpack_from("<i", raw, 0x1B4)[0],
                "required_rank": struct.unpack_from("<i", raw, 0x1B8)[0],
                "value": _finite_or_none(struct.unpack_from("<f", raw, 0x1C0)[0]),
                "flags": {
                    "broken_slot_tech": bool(raw[0x2C4]),
                    "build_fully_charged": bool(raw[0x2C5]),
                    "chargeable": bool(raw[0x2C6]),
                    "core": bool(raw[0x2C7]),
                    "exclusive_primary_stat": bool(raw[0x2C8]),
                    "is_template": bool(raw[0x2C9]),
                    "never_pinnable": bool(raw[0x2CA]),
                    "primary_item": bool(raw[0x2CB]),
                    "procedural": bool(raw[0x2CC]),
                    "repair_tech": bool(raw[0x2CD]),
                    "teach": bool(raw[0x2CE]),
                    "upgrade": bool(raw[0x2CF]),
                    "uses_ammo": bool(raw[0x2D0]),
                    "wiki_enabled": bool(raw[0x2D1]),
                },
            }
        )
        self._add_name_translations(definition, name, translations)
        return definition

    def _scan_definition_table(
        self,
        snapshot: int,
        table: DefinitionTable,
        reality_manager: int,
        wanted: dict[bytes, list[dict[str, Any]]],
        translations: dict[str, str | None],
    ) -> tuple[int, int]:
        info: dict[str, Any] = {
            "record": "definition-table",
            "snapshot": snapshot,
            "kind": table.kind,
            "manager_field": DEFINITION_TABLE_FIELDS[table.type_value],
            "manager_offset": table.manager_offset,
            "array_offset": table.array_offset,
            "stride": table.stride,
            "id_offset": table.id_offset,
            "bound": table.bound,
            "wanted_ids": len(wanted),
        }

        table_address = _read_u64(reality_manager + table.manager_offset)
        if table_address is None or table_address <= 0:
            self._anomaly(
                "definition table pointer read failed",
                snapshot=snapshot,
                kind=table.kind,
                address=_hex(reality_manager + table.manager_offset),
            )
            info["readable"] = False
            self._observation(info)
            return 0, len(wanted)

        header = _safe_read(table_address + table.array_offset, 16)
        if header is None:
            self._anomaly(
                "definition table header read failed",
                snapshot=snapshot,
                kind=table.kind,
                address=_hex(table_address + table.array_offset),
            )
            info.update(
                {
                    "table_address": _hex(table_address),
                    "readable": False,
                }
            )
            self._observation(info)
            return 0, len(wanted)

        allocated, count, data_address = struct.unpack("<IIQ", header)
        length = memory.read_vector_len(
            data_address,
            data_address + count * table.stride,
            table.stride,
            table.bound,
        )
        info.update(
            {
                "table_address": _hex(table_address),
                "allocated": allocated,
                "length": count,
                "data_address": _hex(data_address),
            }
        )

        if not isinstance(length, int):
            anomaly = dict(length.get("data", {}))
            anomaly.update(
                {
                    "snapshot": snapshot,
                    "kind": table.kind,
                    "table": (
                        f"cGcRealityManager.{DEFINITION_TABLE_FIELDS[table.type_value]}"
                    ),
                }
            )
            self._emit("anomaly", anomaly)
            info["readable"] = False
            self._observation(info)
            return 0, len(wanted)

        if count > allocated:
            self._anomaly(
                "definition table length exceeds allocated size",
                snapshot=snapshot,
                kind=table.kind,
                length=count,
                allocated=allocated,
            )

        if length and data_address <= 0:
            self._anomaly(
                "definition table data pointer is null",
                snapshot=snapshot,
                kind=table.kind,
                length=length,
            )
            info["readable"] = False
            self._observation(info)
            return 0, len(wanted)

        remaining = dict(wanted)
        matched = 0
        parse = {
            SUBSTANCE_TYPE: self._substance_definition,
            TECHNOLOGY_TYPE: self._technology_definition,
            PRODUCT_TYPE: self._product_definition,
        }[table.type_value]

        for index in range(length):
            entry_address = data_address + index * table.stride
            raw_id = _safe_read(entry_address + table.id_offset, 0x10)
            if raw_id is None:
                self._anomaly(
                    "definition id read failed",
                    snapshot=snapshot,
                    kind=table.kind,
                    table_index=index,
                    address=_hex(entry_address + table.id_offset),
                )
                info["readable"] = False
                break
            raw_id = _id_bytes(raw_id)
            if raw_id not in remaining:
                continue

            raw = _safe_read(entry_address, table.stride)
            if raw is None:
                self._anomaly(
                    "definition entry read failed",
                    snapshot=snapshot,
                    kind=table.kind,
                    table_index=index,
                    address=_hex(entry_address),
                    size=table.stride,
                )
                continue

            definition = parse(
                snapshot,
                table,
                index,
                entry_address,
                raw,
                raw_id,
                translations,
            )
            definition["occurrences"] = remaining.pop(raw_id)
            matched += 1
            self._observation(definition)

        missing = len(remaining)
        for raw_id, occurrences in remaining.items():
            self._observation(
                {
                    "record": "definition-missing",
                    "snapshot": snapshot,
                    "kind": table.kind,
                    "id": _decode_bytes(raw_id),
                    "id_hex": raw_id.hex().upper(),
                    "occurrences": occurrences,
                }
            )

        info.update(
            {
                "matched_ids": matched,
                "missing_ids": missing,
            }
        )
        info.setdefault("readable", True)
        self._observation(info)
        return matched, missing

    # -- snapshot entry point --------------------------------------------

    def _snapshot(self) -> None:
        with self._state_lock:
            self._snapshot_number += 1
            snapshot = self._snapshot_number
            text_read_failures = self._text_read_failures

        context = self._read_context(snapshot)
        if context is None:
            self._observation(
                {
                    "record": "snapshot-complete",
                    "snapshot": snapshot,
                    "context_available": False,
                    "text_read_failures": text_read_failures,
                }
            )
            return
        player_state, reality_manager = context

        translations = self._translation_snapshot()
        wanted: dict[int, dict[bytes, list[dict[str, Any]]]] = {}
        stores_read = 0
        stores_failed = 0

        for index, role in SNAPSHOT_STORES:
            store, store_wanted = self._read_store(
                snapshot,
                index,
                role,
                player_state,
                translations,
            )
            if store is None:
                stores_failed += 1
                continue
            stores_read += 1
            self._observation(store)
            for type_value, entries in store_wanted.items():
                type_wanted = wanted.setdefault(type_value, {})
                for raw_id, occurrences in entries.items():
                    type_wanted.setdefault(raw_id, []).extend(occurrences)

        matched = 0
        missing = 0
        for table in DEFINITION_TABLES:
            table_matched, table_missing = self._scan_definition_table(
                snapshot,
                table,
                reality_manager,
                wanted.get(table.type_value, {}),
                translations,
            )
            matched += table_matched
            missing += table_missing

        self._observation(
            {
                "record": "snapshot-complete",
                "snapshot": snapshot,
                "context_available": True,
                "stores_read": stores_read,
                "stores_failed": stores_failed,
                "wanted_ids": {
                    table.kind: len(wanted.get(table.type_value, {}))
                    for table in DEFINITION_TABLES
                },
                "definitions_matched": matched,
                "definitions_missing": missing,
                "text_pairs_observed": len(translations),
                "text_read_failures": text_read_failures,
            }
        )

    @on_key_pressed(SNAPSHOT_HOTKEY)
    def snapshot(self) -> None:
        """Write one snapshot; key repeat cannot start a second pass."""
        if not self._snapshot_lock.acquire(blocking=False):
            self._anomaly(
                "snapshot already in progress",
                snapshot=self._snapshot_number,
            )
            return
        try:
            self._snapshot()
        except (SystemExit, KeyboardInterrupt):
            raise
        except BaseException:
            self.write_record(
                "exception",
                {
                    "hook": "item_names.snapshot",
                    "traceback": traceback.format_exc(),
                },
            )
        finally:
            self._snapshot_lock.release()
