"""Observe-only trace of the game's native take/transfer path.

The probe records the before and after state of the four functions named by
Requirement 14:

* ``cGcInventoryStore::Add`` and ``cGcInventoryStore::Remove`` (nmspy);
* ``InventoryTakeKind`` (NMS.rs ``QuickTransferAll`` ``TAKE``);
* ``QuickTransferToTarget`` (NMS.rs ``QuickTransferAll`` ``TRANSFER``).

Every game-memory access goes through :mod:`iss_probe.memory`, which checks
``VirtualQuery`` before reading.  The probe never calls a game function and
never writes game memory.  Store indexes are resolved by address against the
player-state arrays, using the player-state pointer from ``InventoryTakeKind``
or the ``nmspy`` application/game-state pointers when it is available.

The after hooks are installed per instance by :meth:`TakeTraceProbe._install_after_hooks`.
The adapter registers one hook attribute per catalog id, so declaring the
before and after attributes together would make the adapter shadow the second
one.  The before attributes use the normal adapter path; the after attributes
remain plain methods until the instance adds them to pyMHF's hook set.
"""

from __future__ import annotations

import ctypes
import struct
import threading
from typing import Any

import nmspy.data.types as nms
from pymhf.core.hooking import static_function_hook

from iss_probe import memory
from iss_probe.adapter import ProbeMod
from iss_probe.hooks import observe

PROBE_NAME = "take_trace"

CATALOG_ADD = "nmspy.cGcInventoryStore.Add"
CATALOG_REMOVE = "nmspy.cGcInventoryStore.Remove"
CATALOG_TAKE = "nmsrs.QuickTransferAll.TAKE"
CATALOG_TRANSFER = "nmsrs.QuickTransferAll.TRANSFER"

# Exact patterns from docs/re-notes/data/signatures.toml for the two
# NMS.rs-owned functions that have no nmspy declaration.
TAKE_PATTERN = "48 83 EC 48 44 8B D2 41 BB FF FF FF FF 41 83 EA 04 74"
TRANSFER_PATTERN = (
    "48 89 5C 24 ? 48 89 74 24 ? 55 41 56 41 57 48 8B EC 48 81 EC ? ? ? ? "
    "48 8B DA 4C 8B F9 49 8B D1 49 8B C8 49 8B F1 4D 8B F0 E8"
)

# nmspy 187080.0 layouts (Game_Build 187080).  The session may run with a
# Build_Mismatch; every record is therefore marked layout-unverified by
# memory.layout_record when the session header says so.
STORE_STRIDE = 0x248
STORE_VECTOR = 0x88  # tk_vector<cGcInventoryElement>: alloc, size, data
ELEMENT_SIZE = 0x30
ELEMENT_INDEX = 0x10
ELEMENT_AMOUNT = 0x18
ELEMENT_MAX_AMOUNT = 0x20
ELEMENT_TYPE = 0x24
ELEMENT_INSTALLED = 0x29
MAX_STORE_ELEMENTS = 512

# cGcApplication.mpData, cGcApplication.Data.mGameState,
# cGcGameState.mPlayerState (nmspy/data/types.py).
APPLICATION_MP_DATA = 0x38
APPLICATION_DATA_GAME_STATE = 0xEB0
GAME_STATE_PLAYER_STATE = 0xAAD0

# name, byte offset from cGcPlayerState, element count.
PLAYER_ARRAYS = (
    ("mInventories", 0x910, 0x21),
    ("mVehicleInventories", 0x5468, 0x07),
    ("mVehicleTechInventories", 0x6460, 0x07),
    ("mShipInventories", 0x7458, 0x0C),
    ("mShipInventoriesCargo", 0x8FC8, 0x0C),
    ("mShipInventoriesTechOnly", 0xAB28, 0x0C),
)


@static_function_hook(TAKE_PATTERN)
def _inventory_take_kind_target(
    player: ctypes.c_uint64,
    kind: ctypes.c_int32,
    element: ctypes.c_uint64,
    index: ctypes.c_int64,
) -> ctypes.c_int32:
    """Signature-only declaration of NMS.rs ``InventoryTakeKind``."""


@static_function_hook(TRANSFER_PATTERN)
def _quick_transfer_to_target_target(
    dest: ctypes.c_uint64,
    page: ctypes.c_uint64,
    store: ctypes.c_uint64,
    index: ctypes.c_uint64,
    amount: ctypes.c_int64,
    moved: ctypes.c_uint64,
) -> ctypes.c_uint64:
    """Signature-only declaration of NMS.rs ``QuickTransferToTarget``."""


def _hex(value: int | None) -> str | None:
    if value is None:
        return None
    return f"0x{value:X}"


def _as_int(value: Any) -> int | None:
    """Convert a ctypes scalar/pointer hook argument to an integer."""
    if value is None:
        return None
    if isinstance(value, bool):
        return int(value)
    if isinstance(value, int):
        return value
    if isinstance(value, ctypes._SimpleCData):
        try:
            return int(value.value)
        except (TypeError, ValueError, OverflowError):
            return None
    if isinstance(value, ctypes._Pointer):
        try:
            return ctypes.cast(value, ctypes.c_void_p).value
        except (TypeError, ValueError, ctypes.ArgumentError):
            return None
    if isinstance(value, ctypes.Structure):
        try:
            return ctypes.addressof(value)
        except (TypeError, ValueError):
            return None
    try:
        return int(value)
    except (TypeError, ValueError, OverflowError):
        return None


def _as_address(value: Any) -> int | None:
    """Return a usable address, treating zero and negative values as absent."""
    address = _as_int(value)
    if address is None or address <= 0:
        return None
    return address


def _read_bytes(address: int | None, size: int) -> bytes | None:
    if address is None or address <= 0 or size < 0:
        return None
    result = memory.read_bytes(address, size)
    if isinstance(result, memory.ReadFailure):
        return None
    return result


def _read_u32(address: int | None) -> int | None:
    raw = _read_bytes(address, 4)
    if raw is None:
        return None
    return int.from_bytes(raw, "little", signed=False)


def _read_i32(address: int | None) -> int | None:
    raw = _read_bytes(address, 4)
    if raw is None:
        return None
    return int.from_bytes(raw, "little", signed=True)


def _read_u64(address: int | None) -> int | None:
    raw = _read_bytes(address, 8)
    if raw is None:
        return None
    return int.from_bytes(raw, "little", signed=False)


def _index_parts(value: Any) -> tuple[int, int] | None:
    """Read a ``cGcInventoryIndex`` passed by value as X/Y."""
    if value is None:
        return None
    if isinstance(value, (tuple, list)) and len(value) >= 2:
        x = _as_int(value[0])
        y = _as_int(value[1])
        if x is not None and y is not None:
            return x, y
        return None
    if isinstance(value, dict):
        x = _as_int(value.get("X", value.get("x")))
        y = _as_int(value.get("Y", value.get("y")))
        if x is not None and y is not None:
            return x, y
        return None

    x_value = getattr(value, "X", None)
    y_value = getattr(value, "Y", None)
    if x_value is not None and y_value is not None:
        x = _as_int(x_value)
        y = _as_int(y_value)
        if x is not None and y is not None:
            return x, y

    packed = _as_int(value)
    if packed is None:
        return None
    x = ctypes.c_int32(packed & 0xFFFFFFFF).value
    y = ctypes.c_int32((packed >> 32) & 0xFFFFFFFF).value
    return x, y


def _read_index_at(address: int | None) -> tuple[int, int] | None:
    raw = _read_bytes(address, 8)
    if raw is None:
        return None
    return struct.unpack("<ii", raw)


def _index_record(index: tuple[int, int] | None) -> dict[str, int] | None:
    if index is None:
        return None
    return {"x": index[0], "y": index[1]}


def _item_from_bytes(raw: bytes, *, slot: int | None = None) -> dict[str, Any]:
    item_id_raw = raw[:16].split(b"\x00", 1)[0]
    if item_id_raw and all(0x20 <= byte < 0x7F for byte in item_id_raw):
        item_id = item_id_raw.decode("ascii")
    else:
        item_id = item_id_raw.hex().upper()
    item: dict[str, Any] = {
        "id": item_id,
        "x": int.from_bytes(
            raw[ELEMENT_INDEX : ELEMENT_INDEX + 4], "little", signed=True
        ),
        "y": int.from_bytes(
            raw[ELEMENT_INDEX + 4 : ELEMENT_INDEX + 8], "little", signed=True
        ),
        "amount": int.from_bytes(
            raw[ELEMENT_AMOUNT : ELEMENT_AMOUNT + 4], "little", signed=True
        ),
        "max_amount": int.from_bytes(
            raw[ELEMENT_MAX_AMOUNT : ELEMENT_MAX_AMOUNT + 4], "little", signed=True
        ),
        "type": int.from_bytes(
            raw[ELEMENT_TYPE : ELEMENT_TYPE + 4], "little", signed=True
        ),
        "installed": bool(raw[ELEMENT_INSTALLED]),
    }
    if slot is not None:
        item["slot"] = slot
    return item


def _vector_header(address: int | None) -> tuple[int, int, int] | None:
    """Return ``(allocated, count, data)`` for a store's mStore vector."""
    raw = _read_bytes(address + STORE_VECTOR if address else None, 16)
    if raw is None:
        return None
    allocated, count, data = struct.unpack("<IIQ", raw)
    if count > MAX_STORE_ELEMENTS:
        return None
    if allocated and count > allocated:
        return None
    if count and data <= 0:
        return None
    return allocated, count, data


def _read_store(address: int | None) -> dict[str, Any]:
    """Read a compact, JSON-safe view of one store's element vector."""
    if address is None:
        return {"readable": False, "reason": "no store address"}

    header = _read_bytes(address + STORE_VECTOR, 16)
    if header is None:
        return {"readable": False, "reason": "vector header unreadable"}

    allocated, count, data = struct.unpack("<IIQ", header)
    view: dict[str, Any] = {
        "readable": False,
        "allocated": allocated,
        "count": count,
        "data_address": _hex(data),
        "items": [],
    }
    if count > MAX_STORE_ELEMENTS:
        view["reason"] = "element count above bound"
        return view
    if allocated and count > allocated:
        view["reason"] = "element count above allocation"
        return view
    if count and data <= 0:
        view["reason"] = "null element data"
        return view

    if count:
        raw = _read_bytes(data, count * ELEMENT_SIZE)
        if raw is None:
            view["reason"] = "element array unreadable"
            return view
        items = [
            _item_from_bytes(
                raw[slot * ELEMENT_SIZE : (slot + 1) * ELEMENT_SIZE], slot=slot
            )
            for slot in range(count)
        ]
    else:
        items = []

    view["readable"] = True
    view["items"] = [
        {
            "slot": item["slot"],
            "x": item["x"],
            "y": item["y"],
            "amount": item["amount"],
            "id": item["id"],
            "type": item["type"],
        }
        for item in items
    ]
    return view


def _read_element(address: int | None) -> dict[str, Any]:
    if address is None:
        return {"readable": False, "reason": "no element address"}
    raw = _read_bytes(address, ELEMENT_SIZE)
    if raw is None:
        return {"address": _hex(address), "readable": False}
    element = _item_from_bytes(raw)
    element["address"] = _hex(address)
    element["readable"] = True
    return element


def _find_item(
    view: dict[str, Any] | None,
    index: tuple[int, int] | None,
) -> dict[str, Any] | None:
    if not view or not view.get("readable") or index is None:
        return None
    for item in view.get("items", []):
        if item["x"] == index[0] and item["y"] == index[1]:
            return item
    return None


def _slot_amount(
    view: dict[str, Any] | None,
    index: tuple[int, int] | None,
) -> int | None:
    if not view or not view.get("readable") or index is None:
        return None
    item = _find_item(view, index)
    return 0 if item is None else int(item["amount"])


def _matching_items(view: dict[str, Any] | None, item_id: str) -> list[dict[str, Any]]:
    if not view or not view.get("readable") or not item_id:
        return []
    return [
        {"x": item["x"], "y": item["y"], "amount": item["amount"]}
        for item in view.get("items", [])
        if item["id"] == item_id
    ]


def _matching_amount(view: dict[str, Any] | None, item_id: str) -> int | None:
    if not view or not view.get("readable") or not item_id:
        return None
    matches = _matching_items(view, item_id)
    if not matches:
        return 0
    return sum(int(item["amount"]) for item in matches)


def _low_i32(value: int | None) -> int | None:
    if value is None:
        return None
    return ctypes.c_int32(value & 0xFFFFFFFF).value


class TakeTraceProbe(ProbeMod):
    """Ordered, read-only trace of the native add/remove/take/transfer calls."""

    probe_name = PROBE_NAME

    def __init__(self) -> None:
        self._tls = threading.local()
        self._call_lock = threading.Lock()
        self._call_counter = 0
        self._player_state_address: int | None = None
        super().__init__()
        self._install_after_hooks()

    # -- per-instance after hooks -----------------------------------------

    def _install_after_hooks(self) -> None:
        """Add the after detours after the adapter has registered the befores.

        The adapter treats a second attribute with an already-seen catalog id
        as a duplicate.  A before/after pair is not a duplicate: pyMHF adds
        both detours to the same ``FuncHook``.  Registering the after methods
        here keeps the eligibility gate (only when the catalog id installed)
        without requiring a second catalog entry.
        """
        installed = {getattr(hook, "_iss_catalog_id", None) for hook in self.hooks}
        specs = (
            ("add_after", CATALOG_ADD, nms.cGcInventoryStore.Add),
            ("remove_after", CATALOG_REMOVE, nms.cGcInventoryStore.Remove),
            ("take_after", CATALOG_TAKE, _inventory_take_kind_target),
            ("transfer_after", CATALOG_TRANSFER, _quick_transfer_to_target_target),
        )
        for method_name, catalog_id, target in specs:
            if catalog_id not in installed:
                continue
            body = getattr(type(self), method_name, None)
            if not callable(body):
                continue
            wrapped = observe(catalog_id)(body)
            set_writer = getattr(wrapped, "set_writer", None)
            if callable(set_writer):
                set_writer(self._iss_session.writer, str(self.probe_name))
            decorated = target.after(wrapped)
            self.hooks.add(decorated.__get__(self, type(self)))

    # -- call pairing and trace records -----------------------------------

    def _new_call_id(self) -> int:
        with self._call_lock:
            self._call_counter += 1
            return self._call_counter

    def _push(self, name: str, context: dict[str, Any]) -> None:
        stack = getattr(self._tls, name, None)
        if stack is None:
            stack = []
            setattr(self._tls, name, stack)
        stack.append(context)

    def _pop(self, name: str) -> dict[str, Any] | None:
        stack = getattr(self._tls, name, None)
        if not stack:
            return None
        return stack.pop()

    def _trace(
        self,
        function: str,
        catalog_id: str,
        phase: str,
        call_id: int | None,
        **data: Any,
    ) -> None:
        payload: dict[str, Any] = {
            "function": function,
            "catalog_id": catalog_id,
            "phase": phase,
            "call_id": call_id,
        }
        payload.update(data)
        record = memory.layout_record(
            self._iss_session.header,
            {"data": payload},
        )
        observation_data = record.pop("data")
        self.observation(observation_data, **record)

    # -- player-state / store resolution ----------------------------------

    def _player_base(self) -> int | None:
        if self._player_state_address is not None:
            return self._player_state_address

        try:
            from nmspy.common import gameData

            application = getattr(gameData, "GcApplication", None)
            if application is None:
                return None
            application_address = ctypes.addressof(application)
        except Exception:
            return None

        data_pointer = _read_u64(application_address + APPLICATION_MP_DATA)
        if not data_pointer:
            return None
        candidate = data_pointer + APPLICATION_DATA_GAME_STATE + GAME_STATE_PLAYER_STATE
        if _read_bytes(candidate + PLAYER_ARRAYS[0][1], STORE_STRIDE) is None:
            return None
        self._player_state_address = candidate
        return candidate

    def _remember_player(self, player: int | None) -> int | None:
        if player is None:
            return self._player_base()
        if _read_bytes(player + PLAYER_ARRAYS[0][1], STORE_STRIDE) is not None:
            if self._player_state_address is None:
                self._player_state_address = player
            return player
        return self._player_base()

    def _store_identity(self, address: int | None) -> dict[str, Any]:
        identity: dict[str, Any] = {
            "address": _hex(address),
            "array": None,
            "index": None,
        }
        if address is None:
            return identity

        base = self._player_base()
        if base is None:
            identity["reason"] = "player-state unavailable"
            return identity

        for array_name, array_offset, count in PLAYER_ARRAYS:
            array_start = base + array_offset
            relative = address - array_start
            if 0 <= relative < count * STORE_STRIDE:
                identity["array"] = array_name
                identity["index"] = relative // STORE_STRIDE
                identity["offset_in_store"] = relative % STORE_STRIDE
                identity["exact"] = relative % STORE_STRIDE == 0
                return identity
        identity["reason"] = "not in a player-state store array"
        return identity

    def _element_store(self, address: int | None) -> dict[str, Any]:
        unresolved: dict[str, Any] = {
            "address": _hex(address),
            "array": None,
            "index": None,
        }
        if address is None:
            return unresolved

        base = self._player_base()
        if base is None:
            unresolved["reason"] = "player-state unavailable"
            return unresolved

        for array_name, array_offset, count in PLAYER_ARRAYS:
            for index in range(count):
                store = base + array_offset + index * STORE_STRIDE
                header = _vector_header(store)
                if header is None:
                    continue
                _, element_count, data = header
                relative = address - data
                if 0 <= relative < element_count * ELEMENT_SIZE:
                    if relative % ELEMENT_SIZE != 0:
                        continue
                    identity = self._store_identity(store)
                    identity["element_slot"] = relative // ELEMENT_SIZE
                    return identity
        unresolved["reason"] = "not inside a player-state store element array"
        return unresolved

    def _kind_store(self, kind: int | None) -> dict[str, Any] | None:
        if kind is None or not 0 <= kind < PLAYER_ARRAYS[0][2]:
            return None
        base = self._player_base()
        if base is None:
            return None
        return self._store_identity(base + PLAYER_ARRAYS[0][1] + kind * STORE_STRIDE)

    @staticmethod
    def _identity_address(identity: dict[str, Any] | None) -> int | None:
        if not identity:
            return None
        address = identity.get("address")
        if not isinstance(address, str) or not address.startswith("0x"):
            return None
        try:
            value = int(address, 16)
        except ValueError:
            return None
        return value or None

    # -- Add ---------------------------------------------------------------

    def _before_add(self, this: Any, result: Any, item: Any) -> None:
        store_address = _as_address(this)
        item_address = _as_address(item)
        result_address = _as_address(result)

        store_identity = self._store_identity(store_address)
        store_before = _read_store(store_address)
        item_before = _read_element(item_address)
        item_store = self._element_store(item_address)
        call_id = self._new_call_id()

        self._push(
            "add",
            {
                "call_id": call_id,
                "store": store_identity,
                "store_before": store_before,
                "item_before": item_before,
                "item_store": item_store,
            },
        )
        self._trace(
            "cGcInventoryStore::Add",
            CATALOG_ADD,
            "before",
            call_id,
            store=store_identity,
            result_address=_hex(result_address),
            item=item_before,
            item_store=item_store,
            store_before=store_before,
            element_amount_before=item_before.get("amount"),
        )

    def _after_add(
        self, this: Any, result: Any, item: Any, result_value: Any = None
    ) -> None:
        context = self._pop("add") or {}
        store_address = _as_address(this)
        item_address = _as_address(item)
        result_address = _as_address(result)

        result_index = _read_index_at(result_address)
        store_after = _read_store(store_address)
        item_after = _read_element(item_address)
        store_before = context.get("store_before")
        item_before = context.get("item_before")
        destination_before = _slot_amount(store_before, result_index)
        destination_after = _slot_amount(store_after, result_index)

        self._trace(
            "cGcInventoryStore::Add",
            CATALOG_ADD,
            "after",
            context.get("call_id"),
            unpaired=True if context.get("call_id") is None else None,
            store=context.get("store") or self._store_identity(store_address),
            result_address=_hex(result_address),
            result_index=_index_record(result_index),
            result_value=_as_int(result_value),
            item_store=context.get("item_store") or self._element_store(item_address),
            item_before=item_before,
            item_after=item_after,
            amount_before=destination_before,
            amount_after=destination_after,
            element_amount_before=(item_before or {}).get("amount"),
            element_amount_after=item_after.get("amount"),
            destination_slot_before=_find_item(store_before, result_index),
            destination_slot_after=_find_item(store_after, result_index),
            store_before=store_before,
            store_after=store_after,
        )

    # -- Remove ------------------------------------------------------------

    def _before_remove(self, this: Any, index: Any, amount_override: Any) -> None:
        store_address = _as_address(this)
        slot = _index_parts(index)
        store_before = _read_store(store_address)
        slot_before = _find_item(store_before, slot)
        amount_before = _slot_amount(store_before, slot)
        call_id = self._new_call_id()

        self._push(
            "remove",
            {
                "call_id": call_id,
                "store": self._store_identity(store_address),
                "slot": slot,
                "store_before": store_before,
                "slot_before": slot_before,
                "amount_before": amount_before,
            },
        )
        self._trace(
            "cGcInventoryStore::Remove",
            CATALOG_REMOVE,
            "before",
            call_id,
            store=self._store_identity(store_address),
            slot=_index_record(slot),
            amount_override=_as_int(amount_override),
            slot_before=slot_before,
            amount_before=amount_before,
            store_before=store_before,
        )

    def _after_remove(
        self,
        this: Any,
        index: Any,
        amount_override: Any,
        result_value: Any = None,
    ) -> None:
        context = self._pop("remove") or {}
        store_address = _as_address(this)
        slot = _index_parts(index) or context.get("slot")
        store_after = _read_store(store_address)
        slot_after = _find_item(store_after, slot)
        amount_before = context.get("amount_before")
        amount_after = _slot_amount(store_after, slot)

        self._trace(
            "cGcInventoryStore::Remove",
            CATALOG_REMOVE,
            "after",
            context.get("call_id"),
            unpaired=True if context.get("call_id") is None else None,
            store=context.get("store") or self._store_identity(store_address),
            slot=_index_record(slot),
            amount_override=_as_int(amount_override),
            result_value=_as_int(result_value),
            slot_before=context.get("slot_before"),
            slot_after=slot_after,
            amount_before=amount_before,
            amount_after=amount_after,
            store_before=context.get("store_before"),
            store_after=store_after,
        )

    # -- InventoryTakeKind -------------------------------------------------

    def _before_take(self, player: Any, kind: Any, element: Any, index: Any) -> None:
        player_address = _as_address(player)
        self._remember_player(player_address)
        kind_value = _as_int(kind)
        element_address = _as_address(element)

        element_before = _read_element(element_address)
        element_store = self._element_store(element_address)
        kind_store = self._kind_store(kind_value)
        store_address = self._identity_address(element_store) or self._identity_address(
            kind_store
        )
        store_before = _read_store(store_address)
        call_id = self._new_call_id()

        self._push(
            "take",
            {
                "call_id": call_id,
                "store_address": store_address,
                "store_before": store_before,
                "element_before": element_before,
                "element_store": element_store,
                "kind_store": kind_store,
            },
        )
        self._trace(
            "InventoryTakeKind",
            CATALOG_TAKE,
            "before",
            call_id,
            player_state=_hex(player_address),
            kind=kind_value,
            take_index=_as_int(index),
            element=element_before,
            element_store=element_store,
            kind_store=kind_store,
            store_before=store_before,
            amount_before=element_before.get("amount"),
        )

    def _after_take(
        self,
        player: Any,
        kind: Any,
        element: Any,
        index: Any,
        result_value: Any = None,
    ) -> None:
        context = self._pop("take") or {}
        player_address = _as_address(player)
        self._remember_player(player_address)
        kind_value = _as_int(kind)
        element_address = _as_address(element)

        element_after = _read_element(element_address)
        store_address = context.get("store_address")
        if store_address is None:
            element_store = self._element_store(element_address)
            kind_store = self._kind_store(kind_value)
            store_address = self._identity_address(
                element_store
            ) or self._identity_address(kind_store)
        else:
            element_store = context.get("element_store")
            kind_store = context.get("kind_store")
        store_after = _read_store(store_address)

        self._trace(
            "InventoryTakeKind",
            CATALOG_TAKE,
            "after",
            context.get("call_id"),
            unpaired=True if context.get("call_id") is None else None,
            player_state=_hex(player_address),
            kind=kind_value,
            take_index=_as_int(index),
            result_value=_as_int(result_value),
            element_store=element_store,
            kind_store=kind_store,
            element_before=context.get("element_before"),
            element_after=element_after,
            amount_before=(context.get("element_before") or {}).get("amount"),
            amount_after=element_after.get("amount"),
            store_before=context.get("store_before"),
            store_after=store_after,
        )

    # -- QuickTransferToTarget --------------------------------------------

    def _before_transfer(
        self,
        dest: Any,
        page: Any,
        store: Any,
        index: Any,
        amount: Any,
        moved: Any,
    ) -> None:
        source_address = _as_address(store)
        dest_address = _as_address(dest)
        index_address = _as_address(index)
        amount_value = _as_int(amount)
        moved_address = _as_address(moved)

        source_identity = self._store_identity(source_address)
        dest_identity = self._store_identity(dest_address)
        source_slot = _read_index_at(index_address)
        source_before = _read_store(source_address)
        destination_before = _read_store(dest_address)
        source_slot_before = _find_item(source_before, source_slot)
        amount_before = _slot_amount(source_before, source_slot)
        item_id = str((source_slot_before or {}).get("id") or "")
        call_id = self._new_call_id()

        self._push(
            "transfer",
            {
                "call_id": call_id,
                "source": source_identity,
                "destination": dest_identity,
                "source_slot": source_slot,
                "source_before": source_before,
                "destination_before": destination_before,
                "source_slot_before": source_slot_before,
                "amount_before": amount_before,
                "item_id": item_id,
            },
        )
        self._trace(
            "QuickTransferToTarget",
            CATALOG_TRANSFER,
            "before",
            call_id,
            source_store=source_identity,
            destination_store=dest_identity,
            page=_as_int(page),
            source_slot=_index_record(source_slot),
            source_slot_address=_hex(index_address),
            amount_argument=amount_value,
            amount_argument_i32=_low_i32(amount_value),
            moved_address=_hex(moved_address),
            source_slot_before=source_slot_before,
            amount_before=amount_before,
            source_before=source_before,
            destination_before=destination_before,
            destination_amount_before=_matching_amount(destination_before, item_id),
            destination_items_before=_matching_items(destination_before, item_id),
        )

    def _after_transfer(
        self,
        dest: Any,
        page: Any,
        store: Any,
        index: Any,
        amount: Any,
        moved: Any,
        result_value: Any = None,
    ) -> None:
        context = self._pop("transfer") or {}
        source_address = _as_address(store)
        dest_address = _as_address(dest)
        index_address = _as_address(index)
        amount_value = _as_int(amount)
        moved_address = _as_address(moved)

        source_slot = _read_index_at(index_address) or context.get("source_slot")
        source_after = _read_store(source_address)
        destination_after = _read_store(dest_address)
        source_slot_after = _find_item(source_after, source_slot)
        source_before = context.get("source_before")
        destination_before = context.get("destination_before")
        item_id = str(context.get("item_id") or "")
        amount_before = context.get("amount_before")
        amount_after = _slot_amount(source_after, source_slot)

        self._trace(
            "QuickTransferToTarget",
            CATALOG_TRANSFER,
            "after",
            context.get("call_id"),
            unpaired=True if context.get("call_id") is None else None,
            source_store=context.get("source") or self._store_identity(source_address),
            destination_store=context.get("destination")
            or self._store_identity(dest_address),
            page=_as_int(page),
            source_slot=_index_record(source_slot),
            source_slot_address=_hex(index_address),
            amount_argument=amount_value,
            amount_argument_i32=_low_i32(amount_value),
            moved_address=_hex(moved_address),
            moved_value_u32=_read_u32(moved_address),
            moved_value_u64=_read_u64(moved_address),
            result_value=_as_int(result_value),
            source_slot_before=context.get("source_slot_before"),
            source_slot_after=source_slot_after,
            amount_before=amount_before,
            amount_after=amount_after,
            source_before=source_before,
            source_after=source_after,
            destination_before=destination_before,
            destination_after=destination_after,
            destination_amount_before=_matching_amount(destination_before, item_id),
            destination_amount_after=_matching_amount(destination_after, item_id),
            destination_items_before=_matching_items(destination_before, item_id),
            destination_items_after=_matching_items(destination_after, item_id),
        )

    # -- pyMHF hooks -------------------------------------------------------

    @nms.cGcInventoryStore.Add.before
    @observe(CATALOG_ADD)
    def add_before(self, this: Any, result: Any, lItem: Any) -> None:
        self._before_add(this, result, lItem)

    def add_after(
        self, this: Any, result: Any, lItem: Any, _result_: Any = None
    ) -> None:
        self._after_add(this, result, lItem, _result_)

    @nms.cGcInventoryStore.Remove.before
    @observe(CATALOG_REMOVE)
    def remove_before(self, this: Any, lIndex: Any, liAmountOverride: Any) -> None:
        self._before_remove(this, lIndex, liAmountOverride)

    def remove_after(
        self,
        this: Any,
        lIndex: Any,
        liAmountOverride: Any,
        _result_: Any = None,
    ) -> None:
        self._after_remove(this, lIndex, liAmountOverride, _result_)

    @_inventory_take_kind_target.before
    @observe(CATALOG_TAKE)
    def take_before(self, player: Any, kind: Any, element: Any, index: Any) -> None:
        self._before_take(player, kind, element, index)

    def take_after(
        self,
        player: Any,
        kind: Any,
        element: Any,
        index: Any,
        _result_: Any = None,
    ) -> None:
        self._after_take(player, kind, element, index, _result_)

    @_quick_transfer_to_target_target.before
    @observe(CATALOG_TRANSFER)
    def transfer_before(
        self,
        dest: Any,
        page: Any,
        store: Any,
        index: Any,
        amount: Any,
        moved: Any,
    ) -> None:
        self._before_transfer(dest, page, store, index, amount, moved)

    def transfer_after(
        self,
        dest: Any,
        page: Any,
        store: Any,
        index: Any,
        amount: Any,
        moved: Any,
        _result_: Any = None,
    ) -> None:
        self._after_transfer(dest, page, store, index, amount, moved, _result_)
