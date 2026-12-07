"""Observe-only inventory and storage layout snapshots.

Pressing F6 records every ``cGcPlayerState`` inventory array through the
safe-read helpers in :mod:`iss_probe.memory`.  The snapshot covers
``mInventories`` and the vehicle, vehicle-tech, ship, ship-cargo, and
ship-tech arrays:

- store headers: width, height, capacity, stack-size group, class, name;
- ``mStore`` and ``mStoreHistory`` element arrays;
- the ``mxValidSlots`` bit array;
- ``maSpecialSlots``.

The probe reads the player state only through the ``nmspy`` singleton and
never calls a game function or writes game memory.  Every record read through
an ``nmspy`` layout is marked ``layout_unverified`` when the session has a
Build_Mismatch.
"""

from __future__ import annotations

import math
import struct
import threading
import traceback
from typing import Any

from pymhf.core.hooking import on_key_pressed
from pymhf.core.memutils import get_addressof

from nmspy.common import gameData
from nmspy.data import enums

from iss_probe import memory
from iss_probe.adapter import ProbeMod

SNAPSHOT_HOTKEY = "f6"

# cGcPlayerState array locations from the pinned NMS.py layout.
STORE_STRIDE = 0x248
INVENTORY_ARRAYS = (
    ("mInventories", 0x910, 0x21),
    ("mVehicleInventories", 0x5468, 0x7),
    ("mVehicleTechInventories", 0x6460, 0x7),
    ("mShipInventories", 0x7458, 0xC),
    ("mShipInventoriesCargo", 0x8FC8, 0xC),
    ("mShipInventoriesTechOnly", 0xAB28, 0xC),
)

# cGcInventoryStore fields.  The header read stops after mInventoryName; the
# remaining bytes of the 0x248-byte store are not needed by this probe.
STORE_HEADER_SIZE = 0x204
VALID_SLOT_WORD_COUNT = 16
VALID_SLOT_ROW_COUNT = 16
WIDTH_OFFSET = 0x80
HEIGHT_OFFSET = 0x82
CAPACITY_OFFSET = 0x84
STORE_VECTOR_OFFSET = 0x88
STORE_HISTORY_VECTOR_OFFSET = 0x98
STACK_SIZE_GROUP_OFFSET = 0xB8
SPECIAL_SLOTS_VECTOR_OFFSET = 0xC0
CLASS_OFFSET = 0x100
NAME_OFFSET = 0x104
NAME_SIZE = 0x100

ELEMENT_SIZE = 0x30
SPECIAL_SLOT_SIZE = 0xC

# mxValidSlots is 16 rows of 16 bits.  The vector bounds keep a corrupt length
# from turning into a large read; normal stores are far below them.
GRID_BOUND = 16
STORE_ELEMENT_BOUND = 256
STORE_HISTORY_BOUND = 256
SPECIAL_SLOT_BOUND = 256


def _decode_c_string(raw: bytes) -> str:
    """Decode one NUL-terminated fixed string without reading past it."""
    return raw.split(b"\0", 1)[0].decode("utf-8", errors="backslashreplace")


def _finite_or_none(value: float) -> float | None:
    """Keep the session log strict JSON when a layout read yields NaN/Inf."""
    return value if math.isfinite(value) else None


def _enum_name(enum_type: Any, value: int) -> str | None:
    try:
        return enum_type(value).name
    except (TypeError, ValueError):
        return None


class InventoryLayoutProbe(ProbeMod):
    """Snapshot inventory stores and their slot metadata on demand."""

    probe_name = "inventory_layout"

    def __init__(self) -> None:
        self._snapshot_lock = threading.Lock()
        self._snapshot_number = 0
        super().__init__()

    def _write_anomaly(
        self,
        reason: str,
        *,
        snapshot: int,
        **details: Any,
    ) -> None:
        data = {"reason": reason, "snapshot": snapshot}
        data.update(details)
        self.write_record("anomaly", data)

    def _layout_observation(self, data: dict[str, Any]) -> dict[str, Any]:
        """Write an observation with the mismatch flag at record level."""
        record = memory.layout_record(
            self._iss_session.header,
            {"data": dict(data)},
        )
        payload = record.pop("data")
        return self.observation(payload, **record)

    def _read_bytes(
        self,
        address: int,
        size: int,
        label: str,
        *,
        snapshot: int,
        context: dict[str, Any],
    ) -> bytes | None:
        result = memory.read_bytes(address, size)
        if isinstance(result, memory.ReadFailure):
            self._write_anomaly(
                result.reason,
                snapshot=snapshot,
                read=label,
                address=f"0x{address:X}",
                size=size,
                **context,
            )
            return None
        return result

    def _read_vector(
        self,
        store_header: bytes,
        offset: int,
        elem_size: int,
        bound: int,
        label: str,
        *,
        snapshot: int,
        context: dict[str, Any],
    ) -> tuple[dict[str, Any], bytes | None]:
        """Read one ``tk_vector`` using its allocated size and data pointer."""
        allocated, count, data_address = struct.unpack_from(
            "<IIQ", store_header, offset
        )
        info: dict[str, Any] = {
            "allocated": allocated,
            "length": count,
            "data_address": f"0x{data_address:X}",
            "bound": bound,
            "readable": False,
        }

        if count > allocated:
            self._write_anomaly(
                "vector length exceeds allocated size",
                snapshot=snapshot,
                vector=label,
                length=count,
                allocated=allocated,
                **context,
            )

        # The nmspy tk_vector stores a length and pointer rather than begin/end
        # pointers.  Feed the equivalent byte range through the library's
        # bounded length check before reading any element.
        length = memory.read_vector_len(
            data_address,
            data_address + count * elem_size,
            elem_size,
            bound,
        )
        if not isinstance(length, int):
            anomaly = dict(length.get("data", {}))
            anomaly.update(
                {
                    "snapshot": snapshot,
                    "vector": label,
                    "data_address": f"0x{data_address:X}",
                    "length": count,
                    "allocated": allocated,
                }
            )
            anomaly.update(context)
            self.write_record("anomaly", anomaly)
            return info, None

        info["length"] = length
        if length == 0:
            info["readable"] = True
            return info, b""

        payload = self._read_bytes(
            data_address,
            length * elem_size,
            label,
            snapshot=snapshot,
            context=context,
        )
        if payload is None:
            return info, None

        info["readable"] = True
        return info, payload

    def _decode_elements(
        self, payload: bytes | None, length: int
    ) -> list[dict[str, Any]]:
        if payload is None:
            return []

        elements: list[dict[str, Any]] = []
        for index in range(length):
            base = index * ELEMENT_SIZE
            element_type = struct.unpack_from("<I", payload, base + 0x24)[0]
            damage_factor = struct.unpack_from("<f", payload, base + 0x1C)[0]
            elements.append(
                {
                    "element_index": index,
                    "id": _decode_c_string(payload[base : base + 0x10]),
                    "x": struct.unpack_from("<i", payload, base + 0x10)[0],
                    "y": struct.unpack_from("<i", payload, base + 0x14)[0],
                    "amount": struct.unpack_from("<i", payload, base + 0x18)[0],
                    "damage_factor": _finite_or_none(damage_factor),
                    "max_amount": struct.unpack_from("<i", payload, base + 0x20)[0],
                    "type": {
                        "value": element_type,
                        "name": _enum_name(enums.cGcInventoryType, element_type),
                    },
                    "added_automatically": payload[base + 0x28] != 0,
                    "fully_installed": payload[base + 0x29] != 0,
                }
            )
        return elements

    def _decode_special_slots(
        self,
        payload: bytes | None,
        length: int,
    ) -> list[dict[str, Any]]:
        if payload is None:
            return []

        slots: list[dict[str, Any]] = []
        for index in range(length):
            base = index * SPECIAL_SLOT_SIZE
            slot_type = struct.unpack_from("<I", payload, base + 0x8)[0]
            slots.append(
                {
                    "slot_index": index,
                    "x": struct.unpack_from("<i", payload, base)[0],
                    "y": struct.unpack_from("<i", payload, base + 0x4)[0],
                    "type": {
                        "value": slot_type,
                        "name": _enum_name(
                            enums.cGcInventorySpecialSlotType,
                            slot_type,
                        ),
                    },
                }
            )
        return slots

    def _snapshot_store(
        self,
        snapshot: int,
        array_name: str,
        array_index: int,
        store_address: int,
    ) -> bool:
        context = {"array": array_name, "array_index": array_index}
        header = self._read_bytes(
            store_address,
            STORE_HEADER_SIZE,
            "cGcInventoryStore header",
            snapshot=snapshot,
            context=context,
        )
        if header is None:
            return False

        width, height, capacity = struct.unpack_from("<hhh", header, WIDTH_OFFSET)
        stack_size_group = struct.unpack_from("<H", header, STACK_SIZE_GROUP_OFFSET)[0]
        class_id = struct.unpack_from("<I", header, CLASS_OFFSET)[0]
        name = _decode_c_string(header[NAME_OFFSET : NAME_OFFSET + NAME_SIZE])
        valid_words = struct.unpack_from(f"<{VALID_SLOT_WORD_COUNT}Q", header, 0)

        valid_coordinates: list[list[int]] = []
        for y in range(min(max(height, 0), VALID_SLOT_ROW_COUNT)):
            word = valid_words[y]
            for x in range(min(max(width, 0), GRID_BOUND)):
                if word & (1 << x):
                    valid_coordinates.append([x, y])

        store_vector, store_payload = self._read_vector(
            header,
            STORE_VECTOR_OFFSET,
            ELEMENT_SIZE,
            STORE_ELEMENT_BOUND,
            "mStore",
            snapshot=snapshot,
            context=context,
        )
        store_vector["elements"] = self._decode_elements(
            store_payload,
            store_vector["length"],
        )

        history_vector, history_payload = self._read_vector(
            header,
            STORE_HISTORY_VECTOR_OFFSET,
            ELEMENT_SIZE,
            STORE_HISTORY_BOUND,
            "mStoreHistory",
            snapshot=snapshot,
            context=context,
        )
        history_vector["elements"] = self._decode_elements(
            history_payload,
            history_vector["length"],
        )

        special_vector, special_payload = self._read_vector(
            header,
            SPECIAL_SLOTS_VECTOR_OFFSET,
            SPECIAL_SLOT_SIZE,
            SPECIAL_SLOT_BOUND,
            "maSpecialSlots",
            snapshot=snapshot,
            context=context,
        )
        special_vector["slots"] = self._decode_special_slots(
            special_payload,
            special_vector["length"],
        )

        data: dict[str, Any] = {
            "record": "store",
            "snapshot": snapshot,
            "array": array_name,
            "array_index": array_index,
            "address": f"0x{store_address:X}",
            "stride": STORE_STRIDE,
            "width": width,
            "height": height,
            "capacity": capacity,
            "stack_size_group": {
                "value": stack_size_group,
                "name": _enum_name(
                    enums.cGcInventoryStackSizeGroup,
                    stack_size_group,
                ),
            },
            "class": {
                "value": class_id,
                "name": _enum_name(enums.cGcInventoryClass, class_id),
            },
            "name": name,
            "valid_slots": {
                "words": [f"{word:016X}" for word in valid_words],
                "valid": valid_coordinates,
                "valid_count": len(valid_coordinates),
            },
            "store": store_vector,
            "store_history": history_vector,
            "special_slots": special_vector,
        }
        self._layout_observation(data)
        return True

    def _find_player_state(self, snapshot: int) -> Any | None:
        try:
            if gameData.GcApplication is None:
                return None
            return gameData.player_state
        except Exception as exc:
            self._write_anomaly(
                "player-state lookup failed",
                snapshot=snapshot,
                error=str(exc),
            )
            return None

    def _player_state_signal(
        self,
        snapshot: int,
        address: int,
    ) -> tuple[bool, dict[str, Any]]:
        """Read the candidate loaded/consistent signal for DQ-07."""
        if address == 0:
            return False, {"address": "0x0", "readable": False}

        name_raw = self._read_bytes(
            address,
            NAME_SIZE,
            "cGcPlayerState.mNameWithTitle",
            snapshot=snapshot,
            context={},
        )
        name = None if name_raw is None else _decode_c_string(name_raw)

        store_zero_address = address + INVENTORY_ARRAYS[0][1]
        store_zero_header = self._read_bytes(
            store_zero_address,
            STORE_HEADER_SIZE,
            "cGcPlayerState.mInventories[0] header",
            snapshot=snapshot,
            context={},
        )

        store_zero: dict[str, Any] = {
            "address": f"0x{store_zero_address:X}",
            "readable": store_zero_header is not None,
        }
        plausible = False
        if store_zero_header is not None:
            width, height, capacity = struct.unpack_from(
                "<hhh", store_zero_header, WIDTH_OFFSET
            )
            store_zero.update({"width": width, "height": height, "capacity": capacity})
            plausible = (
                0 < width <= GRID_BOUND
                and 0 < height <= GRID_BOUND
                and 0 < capacity <= width * height
            )
            store_zero["plausible"] = plausible

        consistent = name is not None and store_zero_header is not None and plausible
        signal = {
            "address": f"0x{address:X}",
            "readable": name is not None,
            "name_with_title": name,
            "mInventories_zero": store_zero,
            "consistent": consistent,
            "rule": (
                "mNameWithTitle readable and mInventories[0] header readable "
                "with 1..16 width/height and 1..width*height capacity"
            ),
        }
        return consistent, signal

    def _snapshot(self) -> None:
        self._snapshot_number += 1
        snapshot = self._snapshot_number

        player_state = self._find_player_state(snapshot)
        if player_state is None:
            self._layout_observation(
                {
                    "record": "player-state",
                    "snapshot": snapshot,
                    "available": False,
                }
            )
            self._write_anomaly(
                "player state is not available",
                snapshot=snapshot,
            )
            return

        base_address = int(get_addressof(player_state))
        if base_address == 0:
            self._layout_observation(
                {
                    "record": "player-state",
                    "snapshot": snapshot,
                    "available": False,
                }
            )
            self._write_anomaly(
                "player state has no readable address",
                snapshot=snapshot,
            )
            return

        consistent, signal = self._player_state_signal(snapshot, base_address)
        self._layout_observation(
            {
                "record": "player-state",
                "snapshot": snapshot,
                "available": True,
                **signal,
            }
        )

        store_count = 0
        readable_count = 0
        for array_name, offset, count in INVENTORY_ARRAYS:
            for array_index in range(count):
                store_count += 1
                store_address = base_address + offset + (array_index * STORE_STRIDE)
                if self._snapshot_store(
                    snapshot,
                    array_name,
                    array_index,
                    store_address,
                ):
                    readable_count += 1

        self._layout_observation(
            {
                "record": "snapshot-complete",
                "snapshot": snapshot,
                "player_state_consistent": consistent,
                "store_count": store_count,
                "readable_store_count": readable_count,
            }
        )

    @on_key_pressed(SNAPSHOT_HOTKEY)
    def snapshot(self) -> None:
        """Write one snapshot; key repeat cannot start a second pass."""
        if not self._snapshot_lock.acquire(blocking=False):
            self._write_anomaly(
                "snapshot already in progress",
                snapshot=self._snapshot_number,
            )
            return
        try:
            self._snapshot()
        except Exception:
            self.write_record(
                "exception",
                {
                    "hook": "inventory_layout.snapshot",
                    "traceback": traceback.format_exc(),
                },
            )
        finally:
            self._snapshot_lock.release()
