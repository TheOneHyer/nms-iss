"""Observe the game's container-reach lists and player location state.

The probe installs observe-only hooks on the three ``reach_watch`` targets in
``docs/re-notes/data/signatures.toml``.  Hook bodies only read the list that
the game has already produced; they never call the game or modify its memory.
A ``MAIN_LOOP`` sampler records player location state twice per second and the
inherited F8 marker is included on subsequent observations so base, freighter,
and ship transitions can be aligned during analysis.
"""

from __future__ import annotations

import ctypes
import json
from pathlib import Path
import struct
import threading
import time
import traceback
from typing import Any, Callable

from nmspy.common import gameData
from nmspy.decorators import main_loop
from pymhf import FUNCDEF
from pymhf.core.hooking import manual_hook, on_key_pressed

from iss_probe import core, memory
from iss_probe import session as session_module
from iss_probe.adapter import DEFAULT_MARKER_HOTKEY, ProbeMod
from iss_probe.hooks import observe

CHOICES_ID = "nmsrs.CraftFromStorage.CHOICES"
OBJECT_CHESTS_ID = "nmsrs.CraftFromStorage.OBJECT_CHESTS"
REACHABLE_HELPER_ID = "nmsrs.CraftFromStorage.REACHABLE_HELPER"

# Exact patterns from signatures.toml (source_build 187408).  The reachable
# helper uses the CHOICES pattern as its anchor; its actual target is the
# rel32 call at anchor + 0x1CA, described by the catalog's rip rule.
CHOICES_PATTERN = (
    "89 54 24 10 48 89 4C 24 08 55 53 56 57 41 57 48 8B EC 48 81 EC "
    "80 00 00 00 49 8B 40 08 49 8D 70 08 49 8B D8 41 0F B6 F9"
)
OBJECT_CHESTS_PATTERN = (
    "4C 8B DC 49 89 4B 08 53 57 48 81 EC C8 00 00 00 0F B7 0A B8 FF FF 00 00"
)
REACHABLE_ANCHOR_PATTERN = CHOICES_PATTERN
REACHABLE_OPERAND_OFFSET = 459
REACHABLE_NEXT_OFFSET = 463

LIST_COUNT_OFFSET = 0x4
LIST_DATA_OFFSET = 0x8
MAX_LIST_ENTRIES = 256
MIN_REASONABLE_POINTER = 0x10000

# NMS.rs chest-kind labels, used only to make the raw list easier to read.
STORAGE_CHEST_KINDS = frozenset(range(0x0C, 0x16))
PANTRY_KIND = 0x1A
FISH_KIND = 0x1D

LOCATION_SAMPLE_INTERVAL_SECONDS = 0.5
LIST_RECORDS_PER_SECOND = 20

PLAYER_STATE_LOCATION_OFFSET = 0x860
PLAYER_STATE_PREVIOUS_LOCATION_OFFSET = 0x878
PLAYER_LOCATION_SIZE = 0x18

ENVIRONMENT_READ_SIZE = 0x478
ENVIRONMENT_INSIDE_ATMOSPHERE_OFFSET = 0x2EC
ENVIRONMENT_LOCATION_OFFSET = 0x468
ENVIRONMENT_LOCATION_STABLE_OFFSET = 0x474

ENVIRONMENT_LOCATIONS = {
    0x00: "None",
    0x01: "Default",
    0x02: "SpaceStation",
    0x03: "PlanetOnFoot",
    0x04: "PlanetInShip",
    0x05: "PlanetInVehicle",
    0x06: "Underwater",
    0x07: "Cave",
    0x08: "IndoorInBase",
    0x09: "Freighter",
    0x0A: "FreighterInternals",
    0x0B: "AbandonedFreighter",
    0x0C: "InFleet",
    0x0D: "InSpaceObject",
    0x0E: "Nexus",
    0x0F: "Anomaly",
}


def _integer(value: Any) -> int | None:
    """Parse an integer from a session/Scan_Report field, if possible."""
    if isinstance(value, bool):
        return None
    if isinstance(value, int):
        return value
    if isinstance(value, str):
        try:
            return int(value, 0)
        except ValueError:
            return None
    return None


def _target_from_mapping(mapping: Any, catalog_id: str) -> int | None:
    """Return a resolved target RVA from a session-style mapping."""
    if not isinstance(mapping, dict):
        return None
    entry = mapping.get(catalog_id)
    if not isinstance(entry, dict):
        return None
    for key in ("target_rva", "target_offset", "rva"):
        target = _integer(entry.get(key))
        if target is not None and target > 0:
            return target
    return None


def _target_from_sigscan(catalog_id: str) -> int | None:
    """Read a current Scan_Report target without writing anything."""
    report_path = Path(__file__).resolve().parents[2] / ".iss" / "sigscan.json"
    try:
        with report_path.open(encoding="utf-8") as handle:
            report = json.load(handle)
    except (OSError, ValueError):
        return None
    return _target_from_mapping(
        {entry.get("id"): entry for entry in report.get("signatures", []) if isinstance(entry, dict)},
        catalog_id,
    )


def _resolve_reachable_helper_target() -> tuple[int | None, str]:
    """Resolve the helper target described by the catalog's RIP rule.

    The session's eligibility table is preferred when it carries a resolved
    target.  Otherwise the current Scan_Report is consulted, followed by a
    read-only anchor lookup.  Only the rel32 operand is read from game memory,
    through :func:`memory.read_bytes`.
    """
    current = session_module.current_session()
    if current is not None:
        target = _target_from_mapping(current.eligibility, REACHABLE_HELPER_ID)
        if target is not None:
            return target, ""

    target = _target_from_sigscan(REACHABLE_HELPER_ID)
    if target is not None:
        return target, ""

    try:
        from pymhf.core import _internal
        from pymhf.core.memutils import find_pattern_in_binary

        base = getattr(_internal, "BASE_ADDRESS", 0)
        if not isinstance(base, int) or base <= 0:
            return None, "game module base is not available"

        anchor_rva = find_pattern_in_binary(REACHABLE_ANCHOR_PATTERN, False)
        if anchor_rva is None:
            return None, "reachable helper anchor signature was not found"

        operand = memory.read_bytes(
            base + anchor_rva + REACHABLE_OPERAND_OFFSET, 4
        )
        if isinstance(operand, memory.ReadFailure):
            return None, f"could not read reachable helper rel32: {operand.reason}"

        displacement = int.from_bytes(operand, "little", signed=True)
        return anchor_rva + REACHABLE_NEXT_OFFSET + displacement, ""
    except (SystemExit, KeyboardInterrupt):
        raise
    except BaseException as exc:
        return None, f"reachable helper target resolution failed: {exc}"


_REACHABLE_HELPER_OFFSET, _REACHABLE_HELPER_ERROR = (
    _resolve_reachable_helper_target()
)


def _reachable_helper_decorator(func: Callable[..., Any]) -> Callable[..., Any]:
    """Decorate the helper hook, or leave it inert when unresolved.

    Passing both ``offset`` and ``pattern`` makes pyMHF install at the resolved
    helper address while the adapter still compares the catalog pattern.  An
    unresolved target gets no function-hook attribute, so pyMHF cannot install
    it by falling back to the shared anchor signature.
    """
    if _REACHABLE_HELPER_OFFSET is None:
        func._iss_unresolved_catalog_id = REACHABLE_HELPER_ID
        return func
    return manual_hook(
        "reach_watch.ReachableContainerHelper",
        offset=_REACHABLE_HELPER_OFFSET,
        pattern=REACHABLE_ANCHOR_PATTERN,
        func_def=FUNCDEF(None, [ctypes.c_uint64]),
    )(func)


def _address_of(value: Any) -> int | None:
    """Return the mapped address of an nmspy structure, if available."""
    if value is None:
        return None
    try:
        address = ctypes.addressof(value)
    except (TypeError, ValueError):
        try:
            address = ctypes.cast(value, ctypes.c_void_p).value
        except (TypeError, ValueError):
            return None
    if not isinstance(address, int) or address <= 0:
        return None
    return address


def _read_failure(failure: memory.ReadFailure) -> dict[str, Any]:
    return {
        "address": failure.addr,
        "size": failure.size,
        "reason": failure.reason,
    }


def _location_from_bytes(raw: bytes) -> dict[str, int]:
    planet, solar, voxel_x, voxel_y, voxel_z, reality = struct.unpack(
        "<iiiiii", raw
    )
    return {
        "planet_index": planet,
        "solar_system_index": solar,
        "voxel_x": voxel_x,
        "voxel_y": voxel_y,
        "voxel_z": voxel_z,
        "reality_index": reality,
    }


def _environment_location_name(value: int) -> str:
    return ENVIRONMENT_LOCATIONS.get(value, f"Unknown(0x{value:X})")


def _transition_bucket(location: int) -> str:
    if location == 0x08:
        return "base"
    if location in {0x09, 0x0A}:
        return "freighter"
    if location == 0x04:
        return "ship"
    if location == 0x05:
        return "vehicle"
    if location in {0x03, 0x06, 0x07}:
        return "planet"
    if location in {0x02, 0x0E}:
        return "station"
    return "other"


def _is_storage_container_kind(kind: int) -> bool:
    return kind in STORAGE_CHEST_KINDS or kind in {PANTRY_KIND, FISH_KIND}


class ReachWatchProbe(ProbeMod):
    """Record container-list contents and 2 Hz player location samples."""

    probe_name = "reach_watch"

    def __init__(self) -> None:
        self._reach_lock = threading.Lock()
        self._list_call_counts: dict[str, int] = {}
        self._next_location_sample = 0.0
        self._last_location_sample: float | None = None
        self._location_sample_count = 0
        self._location_sampling_disabled = False
        self._list_limiter = core.RateLimiter(
            LIST_RECORDS_PER_SECOND,
            time.monotonic,
            self._emit_dropped,
        )
        super().__init__()
        self._record_unresolved_helper()

    def _emit_dropped(self, data: Any) -> None:
        self.write_record("dropped", dict(data))

    def _record_unresolved_helper(self) -> None:
        if _REACHABLE_HELPER_OFFSET is not None:
            return
        eligible, _ = self._iss_session.hook_registry.eligible(
            REACHABLE_HELPER_ID, REACHABLE_ANCHOR_PATTERN
        )
        if eligible:
            self._iss_session.write_record(
                self.probe_name,
                "skipped-hook",
                {
                    "hook": REACHABLE_HELPER_ID,
                    "reason": _REACHABLE_HELPER_ERROR
                    or "reachable helper target is unresolved",
                },
            )

    def _current_marker(self) -> int:
        lock = getattr(self, "_iss_marker_lock", None)
        if lock is None:
            return 0
        with lock:
            return int(getattr(self, "_iss_marker_number", 0))

    def _record_fields(self, marker: int | None = None) -> dict[str, Any]:
        fields: dict[str, Any] = {}
        marker_number = self._current_marker() if marker is None else marker
        if marker_number > 0:
            fields["marker"] = int(marker_number)
        if self._iss_session.header.get("build_mismatch", False):
            fields["layout_unverified"] = True
        return fields

    def _next_list_call(self, source: str) -> int:
        with self._reach_lock:
            count = self._list_call_counts.get(source, 0) + 1
            self._list_call_counts[source] = count
            return count

    def _read_list(self, list_address: int) -> dict[str, Any]:
        """Read a game-produced ``{capacity,count,data}`` integer list safely."""
        if list_address < MIN_REASONABLE_POINTER:
            return {
                "address": list_address,
                "readable": False,
                "reason": "null or implausible list pointer",
            }

        header = memory.read_bytes(list_address, 0x10)
        if isinstance(header, memory.ReadFailure):
            return {
                "address": list_address,
                "readable": False,
                "failure": _read_failure(header),
            }

        capacity, count, data = struct.unpack("<iiQ", header)
        snapshot: dict[str, Any] = {
            "address": list_address,
            "capacity": capacity,
            "count": count,
            "data": data,
            "readable": True,
        }
        if count < 0:
            snapshot["readable"] = False
            snapshot["reason"] = "negative list count"
            return snapshot
        if count > MAX_LIST_ENTRIES:
            snapshot["readable"] = False
            snapshot["reason"] = "list count exceeds bound"
            return snapshot
        if count and data < MIN_REASONABLE_POINTER:
            snapshot["readable"] = False
            snapshot["reason"] = "list data pointer is null or implausible"
            return snapshot

        kinds: list[int] = []
        failures: list[dict[str, Any]] = []
        for index in range(count):
            raw = memory.read_bytes(data + index * 4, 4)
            if isinstance(raw, memory.ReadFailure):
                failures.append({"index": index, "failure": _read_failure(raw)})
                continue
            kinds.append(int.from_bytes(raw, "little", signed=True))

        snapshot["kinds"] = kinds
        snapshot["listed_count"] = len(kinds)
        snapshot["storage_kinds"] = [
            kind for kind in kinds if _is_storage_container_kind(kind)
        ]
        if failures:
            snapshot["read_failures"] = failures
        return snapshot

    def _observe_list(
        self,
        *,
        source: str,
        catalog_id: str,
        list_address: int,
        **context: Any,
    ) -> None:
        call_index = self._next_list_call(source)
        if not self._list_limiter.allow(source):
            return

        snapshot = self._read_list(list_address)
        marker = self._current_marker()
        kinds = list(snapshot.get("kinds", []))
        data: dict[str, Any] = {
            "source": source,
            "hook": catalog_id,
            "call_index": call_index,
            "timestamp": core.format_timestamp(core.utc_now()),
            "thread_id": threading.get_native_id(),
            "game_thread_id": self.game_thread_id,
            "list": snapshot,
            "listed_count": snapshot.get("listed_count", 0),
            "container_kinds": kinds,
            "storage_container_kinds": list(snapshot.get("storage_kinds", [])),
        }
        data.update(context)
        fields = self._record_fields(marker)
        self.observation(data, **fields)

        if snapshot.get("readable") is False and snapshot.get("failure") is not None:
            self.write_record(
                "anomaly",
                {
                    "reason": "container list read failed",
                    "hook": catalog_id,
                    "source": source,
                    "failure": snapshot["failure"],
                },
                **fields,
            )
        elif snapshot.get("read_failures"):
            self.write_record(
                "anomaly",
                {
                    "reason": "one or more container kinds could not be read",
                    "hook": catalog_id,
                    "source": source,
                    "failures": snapshot["read_failures"],
                },
                **fields,
            )

    def _begin_location_sample(self, force: bool) -> tuple[int, float, float | None] | None:
        now = time.monotonic()
        with self._reach_lock:
            if self._location_sampling_disabled:
                return None
            if not force and now < self._next_location_sample:
                return None
            if not force:
                self._next_location_sample = now + LOCATION_SAMPLE_INTERVAL_SECONDS
            self._location_sample_count += 1
            sample_index = self._location_sample_count
            previous = self._last_location_sample
            self._last_location_sample = now
        return sample_index, now, None if previous is None else now - previous

    def _read_environment(self, address: int) -> dict[str, Any]:
        raw = memory.read_bytes(address, ENVIRONMENT_READ_SIZE)
        if isinstance(raw, memory.ReadFailure):
            return {
                "available": True,
                "address": address,
                "readable": False,
                "failure": _read_failure(raw),
            }

        matrix = struct.unpack_from("<12f", raw, 0)
        up = struct.unpack_from("<3f", raw, 0x40)
        location = int.from_bytes(
            raw[
                ENVIRONMENT_LOCATION_OFFSET : ENVIRONMENT_LOCATION_OFFSET + 4
            ],
            "little",
            signed=False,
        )
        location_stable = int.from_bytes(
            raw[
                ENVIRONMENT_LOCATION_STABLE_OFFSET : ENVIRONMENT_LOCATION_STABLE_OFFSET
                + 4
            ],
            "little",
            signed=False,
        )
        return {
            "available": True,
            "address": address,
            "readable": True,
            "player_matrix": list(matrix),
            "player_up": list(up),
            "inside_planet_atmosphere": bool(
                raw[ENVIRONMENT_INSIDE_ATMOSPHERE_OFFSET]
            ),
            "location": location,
            "location_name": _environment_location_name(location),
            "location_stable": location_stable,
            "location_stable_name": _environment_location_name(location_stable),
            "transition_bucket": _transition_bucket(location),
        }

    def _sample_location(
        self,
        *,
        reason: str,
        marker: int | None = None,
        force: bool = False,
        from_main_loop: bool = False,
    ) -> None:
        sample = self._begin_location_sample(force)
        if sample is None:
            return
        sample_index, sampled_monotonic, since_previous = sample

        if from_main_loop:
            # The adapter owns the game-thread id.  Setting it here as well
            # makes the first 2 Hz sample self-describing even if callback
            # ordering differs between pyMHF versions.
            self._iss_session.set_game_thread_id(threading.get_native_id())

        data: dict[str, Any] = {
            "sample": "player_location",
            "sample_index": sample_index,
            "reason": reason,
            "timestamp": core.format_timestamp(core.utc_now()),
            "thread_id": threading.get_native_id(),
            "game_thread_id": self.game_thread_id,
            "monotonic": sampled_monotonic,
            "seconds_since_previous_sample": since_previous,
            "sample_interval_seconds": LOCATION_SAMPLE_INTERVAL_SECONDS,
        }

        try:
            player_state = gameData.player_state
        except (SystemExit, KeyboardInterrupt):
            raise
        except BaseException as exc:
            player_state = None
            data["player_state_error"] = str(exc)

        if player_state is None:
            data["player_state"] = {"available": False}
        else:
            player_address = _address_of(player_state)
            if player_address is None:
                data["player_state"] = {
                    "available": True,
                    "address_available": False,
                }
            else:
                player_info: dict[str, Any] = {
                    "available": True,
                    "address": player_address,
                }
                location_raw = memory.read_bytes(
                    player_address + PLAYER_STATE_LOCATION_OFFSET,
                    PLAYER_LOCATION_SIZE * 2,
                )
                if isinstance(location_raw, memory.ReadFailure):
                    player_info["readable"] = False
                    player_info["failure"] = _read_failure(location_raw)
                else:
                    player_info["readable"] = True
                    player_info["location"] = _location_from_bytes(
                        location_raw[:PLAYER_LOCATION_SIZE]
                    )
                    player_info["previous_location"] = _location_from_bytes(
                        location_raw[PLAYER_LOCATION_SIZE:]
                    )
                data["player_state"] = player_info

        try:
            player_environment = gameData.player_environment
        except (SystemExit, KeyboardInterrupt):
            raise
        except BaseException as exc:
            player_environment = None
            data["environment_error"] = str(exc)

        if player_environment is None:
            data["environment"] = {"available": False}
        else:
            environment_address = _address_of(player_environment)
            if environment_address is None:
                data["environment"] = {
                    "available": True,
                    "address_available": False,
                }
            else:
                data["environment"] = self._read_environment(
                    environment_address
                )

        self.observation(data, **self._record_fields(marker))

    @main_loop.before
    def _iss_reach_location_tick(self) -> None:
        """Sample player location state at 2 Hz from MAIN_LOOP."""
        try:
            self._sample_location(reason="main_loop", from_main_loop=True)
        except (SystemExit, KeyboardInterrupt):
            raise
        except BaseException:
            self._location_sampling_disabled = True
            self.write_record(
                "exception",
                {
                    "hook": "reach_watch.location_sample",
                    "traceback": traceback.format_exc(),
                },
            )

    @on_key_pressed(DEFAULT_MARKER_HOTKEY)
    def _iss_marker(self) -> None:
        """Write the inherited marker and a forced location sample."""
        super()._iss_marker()
        with self._iss_marker_lock:
            marker = int(self._iss_marker_number)
        self._sample_location(reason="marker", marker=marker, force=True)

    @observe(CHOICES_ID, probe="reach_watch")
    @manual_hook(
        "reach_watch.CraftingInventoryChoices",
        pattern=CHOICES_PATTERN,
        func_def=FUNCDEF(
            ctypes.c_uint64,
            [ctypes.c_uint64, ctypes.c_int32, ctypes.c_uint64, ctypes.c_uint8],
        ),
    )
    def _after_choices(
        self,
        owner: int,
        context: int,
        choices: int,
        include_tech: int,
        _result_: int = 0,
    ) -> None:
        self._observe_list(
            source="CraftingInventoryChoices",
            catalog_id=CHOICES_ID,
            list_address=int(choices),
            owner=int(owner),
            context=int(context),
            include_tech=int(include_tech),
            result=int(_result_),
        )

    @observe(OBJECT_CHESTS_ID, probe="reach_watch")
    @manual_hook(
        "reach_watch.ObjectChests",
        pattern=OBJECT_CHESTS_PATTERN,
        func_def=FUNCDEF(
            ctypes.c_uint64,
            [ctypes.c_uint64, ctypes.c_uint64, ctypes.c_uint64],
        ),
    )
    def _after_object_chests(
        self,
        owner: int,
        object_id_pointer: int,
        out: int,
        _result_: int = 0,
    ) -> None:
        object_id: int | None = None
        if object_id_pointer >= MIN_REASONABLE_POINTER:
            raw = memory.read_bytes(object_id_pointer, 2)
            if not isinstance(raw, memory.ReadFailure):
                object_id = int.from_bytes(raw, "little", signed=False)
        self._observe_list(
            source="ObjectChests",
            catalog_id=OBJECT_CHESTS_ID,
            list_address=int(out),
            owner=int(owner),
            object_id_pointer=int(object_id_pointer),
            object_id=object_id,
            result=int(_result_),
        )

    @observe(REACHABLE_HELPER_ID, probe="reach_watch")
    @_reachable_helper_decorator
    def _after_reachable_helper(
        self,
        out: int,
        _result_: int | None = None,
    ) -> None:
        self._observe_list(
            source="ReachableContainerHelper",
            catalog_id=REACHABLE_HELPER_ID,
            list_address=int(out),
            result=None if _result_ is None else int(_result_),
        )