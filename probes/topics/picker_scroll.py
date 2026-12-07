"""Observe-only picker and inventory-page scrolling (Requirement 15).

The probe records the two scroll values that the picker questions keep
separate:

* the inventory page's ``lfScrollOffset`` argument passed to
  ``cGcFrontendPageFunctions::DoInventorySlots``; and
* the picker popup's first-card scroll index, an ``i32`` at
  ``popup + 0x14D18``.

Every popup address comes from a hook argument.  It is converted to an integer
without being dereferenced, and the value is read through
:func:`iss_probe.memory.read_bytes`, which checks the range with
``VirtualQuery`` first.  A bad address or unreadable range becomes a
``ReadFailure`` and an ``anomaly`` record; the probe never dereferences it.

Observations carry the adapter's current F8 marker number, so the session
script can correlate mouse-wheel and controller input with the offset that
changed.  Every hook uses a ``signatures.toml`` catalog id and the observe-only
wrapper; the probe makes no game calls and writes no game memory.
"""

from __future__ import annotations

import ctypes
import math
import threading
from typing import Any

import nmspy.data.types as nms
from pymhf import FUNCDEF
from pymhf.core.hooking import manual_hook

from iss_probe import hooks, memory
from iss_probe.adapter import ProbeMod

# PickerTweaks' picker popup first-card index, build 187408.
POPUP_SCROLL_OFFSET = 0x14D18
POPUP_SCROLL_SIZE = 4
POPUP_SCROLL_TYPE = "i32"

# ``nmsrs.PickerTweaks.PREDICATE`` from docs/re-notes/data/signatures.toml.
# The predicate receives the picker popup as its first argument and runs every
# frame while the picker is open, which makes it the authoritative source for
# the popup address.
PREDICATE_PATTERN = (
    "48 89 5C 24 10 48 89 74 24 18 57 48 83 EC 50 49 8B F9 49 8B F0 "
    "48 8B DA 4C 8B D1 4D 85 C0 75 ?"
)


def _address_of(value: Any) -> int | None:
    """Return a pyMHF pointer argument's address without reading memory.

    ``pyMHF`` passes pointer parameters as ctypes pointers or integers.  A
    null, zero, or unrecognized value returns ``None`` so the caller records a
    failure instead of computing an address from it.
    """
    if value is None:
        return None
    if isinstance(value, int):
        return value if value > 0 else None

    raw = getattr(value, "value", None)
    if isinstance(raw, int):
        return raw if raw > 0 else None

    try:
        raw = ctypes.cast(value, ctypes.c_void_p).value
    except Exception:
        return None
    if not isinstance(raw, int) or raw <= 0:
        return None
    return raw


def _json_number(value: float) -> float | str:
    """Keep the session log valid JSON if a float is ever non-finite."""
    return value if math.isfinite(value) else repr(value)


def _same_float(previous: float | None, current: float) -> bool:
    if previous is None:
        return False
    if math.isnan(previous) and math.isnan(current):
        return True
    return previous == current


class PickerScrollProbe(ProbeMod):
    """Record page and picker scroll offsets without changing either."""

    probe_name = "picker_scroll"

    def __init__(self) -> None:
        super().__init__()
        self._scroll_lock = threading.Lock()
        self._slot_scroll: float | None = None
        self._popup_scroll: int | None = None
        self._read_failure_keys: set[tuple[str, int | None, str]] = set()

    def _current_marker(self) -> int:
        """Return the adapter's current marker number (0 before the first)."""
        lock = getattr(self, "_iss_marker_lock", None)
        if lock is None:
            return 0
        with lock:
            return int(getattr(self, "_iss_marker_number", 0))

    def _record_fields(self) -> dict[str, Any]:
        """Return the current marker and layout-unverified state."""
        fields: dict[str, Any] = {}
        marker = self._current_marker()
        if marker > 0:
            fields["marker"] = marker
        if self._iss_session.header.get("build_mismatch", False):
            fields["layout_unverified"] = True
        return fields

    def _record_popup_failure(
        self,
        source: str,
        popup: int | None,
        address: int | None,
        failure: memory.ReadFailure | str,
    ) -> None:
        """Record one anomaly for a popup address or read that is not safe."""
        if isinstance(failure, memory.ReadFailure):
            reason = failure.reason
            detail = {
                "addr": failure.addr,
                "size": failure.size,
                "reason": failure.reason,
            }
        else:
            reason = str(failure)
            detail = {"reason": reason}

        key = (source, popup, reason)
        with self._scroll_lock:
            if key in self._read_failure_keys:
                return
            self._read_failure_keys.add(key)

        data: dict[str, Any] = {
            "reason": "picker popup scroll read failed",
            "source": source,
            "offset": POPUP_SCROLL_OFFSET,
            "type": POPUP_SCROLL_TYPE,
            "read_failure": detail,
        }
        if popup is not None:
            data["popup"] = popup
        if address is not None:
            data["address"] = address
        self.write_record("anomaly", data, **self._record_fields())

    def _observe_popup_scroll(self, popup_value: Any, source: str) -> None:
        """Safely read ``popup + 0x14D18`` and record a changed value."""
        popup = _address_of(popup_value)
        if popup is None:
            self._record_popup_failure(
                source,
                None,
                None,
                "popup address is null or not a pointer",
            )
            return

        address = popup + POPUP_SCROLL_OFFSET
        result = memory.read_bytes(address, POPUP_SCROLL_SIZE)
        if isinstance(result, memory.ReadFailure):
            self._record_popup_failure(source, popup, address, result)
            return

        value = int.from_bytes(result, "little", signed=True)
        with self._scroll_lock:
            previous = self._popup_scroll
            if previous == value:
                return
            self._popup_scroll = value

        self.observation(
            {
                "event": "popup_scroll",
                "source": source,
                "popup": popup,
                "address": address,
                "offset": POPUP_SCROLL_OFFSET,
                "type": POPUP_SCROLL_TYPE,
                "value": value,
                "previous": previous,
            },
            **self._record_fields(),
        )

    def _observe_page_scroll(
        self,
        lf_scroll_offset: Any,
        page: Any,
        layer: Any,
        inventory: Any,
    ) -> None:
        value = float(lf_scroll_offset)
        with self._scroll_lock:
            previous = self._slot_scroll
            if _same_float(previous, value):
                return
            self._slot_scroll = value

        data: dict[str, Any] = {
            "event": "inventory_slots_scroll",
            "lf_scroll_offset": _json_number(value),
            "previous": None if previous is None else _json_number(previous),
        }
        for name, raw in (
            ("page", page),
            ("layer", layer),
            ("inventory", inventory),
        ):
            address = _address_of(raw)
            if address is not None:
                data[name] = address

        self.observation(data, **self._record_fields())

    @hooks.observe("nmspy.cGcFrontendPageFunctions.DoInventorySlots")
    @nms.cGcFrontendPageFunctions.DoInventorySlots.before
    def on_do_inventory_slots(
        self,
        lpPage,
        lpInventoryGuiLayer,
        lpInventory,
        lEmptySlotActions,
        liInventoryRenderSlotsWide,
        lPopupActions,
        lbDisabled,
        lMinIndex,
        liSlotWidth,
        liSlotHeight,
        lbCanHideSlots,
        liRenderWidth,
        liRenderHeight,
        lbDoCompareScreenSpecialCase,
        lfScrollOffset,
    ) -> None:
        """Record the page scroll argument and sample the popup offset."""
        self._observe_page_scroll(
            lfScrollOffset,
            lpPage,
            lpInventoryGuiLayer,
            lpInventory,
        )
        self._observe_popup_scroll(lpPage, "DoInventorySlots")

    @hooks.observe("nmspy.cGcFrontendPageFunctions.DoItemPopup")
    @nms.cGcFrontendPageFunctions.DoItemPopup.before
    def on_do_item_popup(
        self,
        lpPage,
        lpParentSlot,
        lItem,
        leType,
        lbDisabled,
        lRecipeId,
        lpStore,
    ) -> None:
        self._observe_popup_scroll(lpPage, "DoItemPopup")

    @hooks.observe("nmspy.cGcFrontendPageFunctions.DoEmptySlotPopup")
    @nms.cGcFrontendPageFunctions.DoEmptySlotPopup.before
    def on_do_empty_slot_popup(
        self,
        lpPage,
        lpSlot,
        lEmptySlotActions,
        lIndex,
        lpCurrentInventory,
    ) -> None:
        self._observe_popup_scroll(lpPage, "DoEmptySlotPopup")

    @hooks.observe("nmspy.cGcFrontendPageFunctions.SetPopupBasics")
    @nms.cGcFrontendPageFunctions.SetPopupBasics.before
    def on_set_popup_basics(
        self,
        lpParentLayer,
        lpacTitle,
        lColour,
        lpacDescription,
        lpacSubtitle,
        lpacType,
        lpacTechTreeCost,
        lpacTechTreeCostAlt,
        lbSpecialSubtitle,
        liAmountToShow,
        lLayerIDOverride,
    ) -> None:
        self._observe_popup_scroll(lpParentLayer, "SetPopupBasics")

    @hooks.observe("nmsrs.PickerTweaks.PREDICATE")
    @manual_hook(
        "picker_scroll.PickerPredicate",
        pattern=PREDICATE_PATTERN,
        func_def=FUNCDEF(
            restype=ctypes.c_uint32,
            argtypes=[
                ctypes.c_uint64,
                ctypes.c_uint64,
                ctypes.c_uint64,
                ctypes.c_uint64,
            ],
        ),
        detour_time="before",
    )
    def on_picker_predicate(self, popup, element, state, out) -> None:
        """Sample the picker offset while the picker is open."""
        self._observe_popup_scroll(popup, "PickerPredicate")
