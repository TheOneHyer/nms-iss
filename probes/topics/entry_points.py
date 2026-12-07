"""Observe-only census of candidate entry points (Requirement 17).

The probe observes every per-frame and inventory-page candidate in
``docs/re-notes/data/signatures.toml``.  Hook bodies only increment an
in-memory counter.  Completed one-second windows are written by a
``MAIN_LOOP`` callback as one aggregate record per hook and thread; there are
no per-call records.  A record carries the candidate, its call count, the
native thread id, and whether that thread is the adapter's
``game_thread_id``.

Every hook uses its catalog id through :func:`iss_probe.hooks.observe`.
The probe makes no game calls, reads no game memory, and writes no game or
save data.
"""

from __future__ import annotations

import atexit
import ctypes
from dataclasses import dataclass, field
from datetime import datetime, timedelta
import threading
import time
import traceback
from typing import Any

import nmspy.data.types as nms
from nmspy.decorators import main_loop
from pymhf import FUNCDEF
from pymhf.core.hooking import manual_hook

from iss_probe import core
from iss_probe.adapter import ProbeMod
from iss_probe.hooks import observe

PROBE_NAME = "entry_points"

PER_FRAME = "per-frame"
INVENTORY_PAGE = "inventory-page"

# The exact catalog ids and candidates from signatures.toml.  The three
# per-frame candidates establish DQ-26; the four inventory-page candidates
# establish DQ-27.  All seven contribute the timing evidence for DQ-28.
PER_FRAME_CANDIDATES = {
    "nmspy.cGcApplication.Update": "cGcApplication::Update",
    "nmspy.cTkFSM.Update": "cTkFSM::Update",
    "nmspy.cTkClock.Update": "cTkClock::Update",
}
INVENTORY_PAGE_CANDIDATES = {
    "nmspy.cGcFrontendPageFunctions.DoInventorySlots": (
        "cGcFrontendPageFunctions::DoInventorySlots"
    ),
    "nmsrs.QuickTransferAll.SORT": "cGcInventoryStore::Sort",
    "nmspy.cGcFrontendPage.SetPage": "cGcFrontendPage::SetPage",
    "nmspy.cGcFrontendManager.Activate": "cGcFrontendManager::Activate",
}
CANDIDATES = {
    **{catalog_id: (name, PER_FRAME) for catalog_id, name in PER_FRAME_CANDIDATES.items()},
    **{
        catalog_id: (name, INVENTORY_PAGE)
        for catalog_id, name in INVENTORY_PAGE_CANDIDATES.items()
    },
}

# cGcInventoryStore::Sort has no nmspy declaration.  This is the exact
# NMS.rs pattern recorded as nmsrs.QuickTransferAll.SORT.
SORT_PATTERN = (
    "48 8B C4 55 41 57 48 8D 68 A8 48 81 EC 48 01 00 00 48 89 58 10 "
    "48 89 70 18 8B F2"
)


@dataclass
class _CountWindow:
    """Counters for one monotonic one-second bucket."""

    started_at: datetime
    counts: dict[tuple[str, int], int] = field(default_factory=dict)


class EntryPointsProbe(ProbeMod):
    """Aggregate calls to the candidate per-frame and inventory-page hooks."""

    probe_name = PROBE_NAME

    def __init__(self) -> None:
        self._counts_lock = threading.Lock()
        self._flush_lock = threading.Lock()
        self._windows: dict[int, _CountWindow] = {}
        self._aggregation_disabled = False
        super().__init__()
        # bind_session registers the writer close first, so this callback
        # runs before the writer is closed at process exit.
        atexit.register(self._flush_at_exit)

    def _record_call(self, catalog_id: str) -> None:
        """Increment one bucket without writing a per-call record."""
        if self._aggregation_disabled:
            return

        thread_id = threading.get_native_id()
        with self._counts_lock:
            # Read the clock while holding the same lock used by the flusher.
            # A call can therefore never add to a bucket after that bucket
            # has been selected and removed for writing.
            now = time.monotonic()
            window_index = int(now)
            bucket = self._windows.get(window_index)
            if bucket is None:
                started_at = core.utc_now() - timedelta(seconds=now - window_index)
                bucket = _CountWindow(started_at=started_at)
                self._windows[window_index] = bucket

            key = (catalog_id, thread_id)
            bucket.counts[key] = bucket.counts.get(key, 0) + 1

    def _flush_completed(self) -> None:
        """Write and remove every bucket whose one-second window has ended."""
        with self._flush_lock:
            with self._counts_lock:
                current_window = int(time.monotonic())
                completed = sorted(
                    index for index in self._windows if index < current_window
                )
                if not completed:
                    return
                windows = [
                    (index, self._windows.pop(index)) for index in completed
                ]

            # The adapter owns this value.  It is captured once per flush so
            # every thread in the same window uses the same game-thread
            # identity.
            game_thread_id = self.game_thread_id
            for window_index, bucket in windows:
                self._write_window(
                    window_index,
                    bucket,
                    game_thread_id=game_thread_id,
                )

    def _write_window(
        self,
        window_index: int,
        bucket: _CountWindow,
        *,
        game_thread_id: int | None,
    ) -> None:
        """Write one aggregate record per hook and native thread."""
        window_end = bucket.started_at + timedelta(seconds=1)
        window_start_text = core.format_timestamp(bucket.started_at)
        window_end_text = core.format_timestamp(window_end)

        for (catalog_id, thread_id), count in sorted(bucket.counts.items()):
            function_name, category = CANDIDATES[catalog_id]
            on_game_thread = (
                game_thread_id is not None and thread_id == game_thread_id
            )
            data: dict[str, Any] = {
                "event": "entry_point_calls",
                "hook": catalog_id,
                "function": function_name,
                "candidate": category,
                "window": window_index,
                "window_start": window_start_text,
                "window_end": window_end_text,
                "window_seconds": 1,
                "thread_id": thread_id,
                "on_game_thread": on_game_thread,
                "game_thread_id": game_thread_id,
                "count": count,
            }
            # Keep the log's standard thread fields even though this record
            # is emitted by the MAIN_LOOP flush rather than the calling
            # thread itself.
            self.observation(
                data,
                thread=thread_id,
                on_game_thread=on_game_thread,
            )

    def _disable_aggregation(self) -> None:
        """Stop flushing after a logging failure, without touching the game."""
        with self._counts_lock:
            if self._aggregation_disabled:
                return
            self._aggregation_disabled = True
        try:
            self.write_record(
                "exception",
                {
                    "hook": "entry_points.aggregate",
                    "traceback": traceback.format_exc(),
                },
            )
        except (SystemExit, KeyboardInterrupt):
            raise
        except BaseException:
            pass

    def _flush_at_exit(self) -> None:
        try:
            self._flush_completed()
        except (SystemExit, KeyboardInterrupt):
            raise
        except BaseException:
            pass

    @main_loop.before
    def _iss_entry_points_flush(self) -> None:
        """Flush completed buckets so inactive UI candidates are not lost."""
        try:
            self._flush_completed()
        except (SystemExit, KeyboardInterrupt):
            raise
        except BaseException:
            self._disable_aggregation()

    # -- Per-frame candidates (DQ-26) -------------------------------------

    @observe("nmspy.cGcApplication.Update")
    @nms.cGcApplication.Update.before
    def on_gc_application_update(self, this) -> None:
        self._record_call("nmspy.cGcApplication.Update")

    @observe("nmspy.cTkFSM.Update")
    @nms.cTkFSM.Update.before
    def on_ctk_fsm_update(self, this) -> None:
        self._record_call("nmspy.cTkFSM.Update")

    @observe("nmspy.cTkClock.Update")
    @nms.cTkClock.Update.before
    def on_ctk_clock_update(self, this) -> None:
        self._record_call("nmspy.cTkClock.Update")

    # -- Inventory-page candidates (DQ-27) --------------------------------

    @observe("nmspy.cGcFrontendPageFunctions.DoInventorySlots")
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
        self._record_call("nmspy.cGcFrontendPageFunctions.DoInventorySlots")

    @observe("nmsrs.QuickTransferAll.SORT")
    @manual_hook(
        "entry_points.cGcInventoryStore.Sort",
        pattern=SORT_PATTERN,
        func_def=FUNCDEF(
            ctypes.c_uint64,
            [ctypes.c_uint64, ctypes.c_int32],
        ),
        detour_time="before",
    )
    def on_inventory_sort(self, inventory, order) -> None:
        self._record_call("nmsrs.QuickTransferAll.SORT")

    @observe("nmspy.cGcFrontendPage.SetPage")
    @nms.cGcFrontendPage.SetPage.before
    def on_frontend_set_page(self, this, lePage) -> None:
        self._record_call("nmspy.cGcFrontendPage.SetPage")

    @observe("nmspy.cGcFrontendManager.Activate")
    @nms.cGcFrontendManager.Activate.before
    def on_frontend_manager_activate(self, this, lePage, lbTransitionRight) -> None:
        self._record_call("nmspy.cGcFrontendManager.Activate")