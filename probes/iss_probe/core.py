"""Session output, artifact path guarding, and per-hook rate limiting.

Pure standard library. The writer appends JSON Lines to
``<session_dir>/session.jsonl`` and nothing else. Every record is flushed and
``fsync``-ed before the next one is written, so a game crash leaves all
aliased records readable.
"""

from __future__ import annotations

import json
import math
import os
import secrets
import threading
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Callable, Mapping

SESSION_LOG_NAME = "session.jsonl"
OUTPUT_ROOT = Path(__file__).resolve().parent.parent / "output"

# Fields a caller may add to a record without being able to rewrite the
# envelope (seq, t, probe, kind, data).
_EXTRA_FIELDS = frozenset({"layout_unverified", "thread", "on_game_thread", "marker"})


def utc_now() -> datetime:
    """Current time as an aware UTC datetime."""
    return datetime.now(timezone.utc)


def format_timestamp(moment: datetime) -> str:
    """Render an RFC 3339 UTC timestamp."""
    if moment.tzinfo is None:
        moment = moment.replace(tzinfo=timezone.utc)
    return (
        moment.astimezone(timezone.utc)
        .isoformat(timespec="microseconds")
        .replace("+00:00", "Z")
    )


def create_session_dir(
    output_root: str | os.PathLike[str] = OUTPUT_ROOT,
    *,
    now: Callable[[], datetime] | None = None,
    suffix: Callable[[], str] | None = None,
    max_attempts: int = 100,
) -> Path:
    """Create a new session directory and return it.

    The name is ``<UTC start>-<4 hex>``. The directory is created with
    ``mkdir()`` without ``exist_ok``, so an existing directory is never
    reused; a collision draws a new suffix.
    """
    root = Path(output_root)
    root.mkdir(parents=True, exist_ok=True)
    clock = now or utc_now
    token = suffix or (lambda: secrets.token_hex(2))

    for _ in range(max_attempts):
        started = clock()
        if started.tzinfo is None:
            started = started.replace(tzinfo=timezone.utc)
        stamp = started.astimezone(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
        candidate = root / f"{stamp}-{token()}"
        try:
            candidate.mkdir()
        except FileExistsError:
            continue
        return candidate

    raise FileExistsError(f"could not create a unique session directory under {root}")


class SessionWriter:
    """Exclusive-create JSON Lines session log.

    The header is written first with ``seq`` 0. Later records get strictly
    increasing sequence numbers. The lock covers sequence assignment and the
    write itself, so concurrent hook threads cannot interleave records.
    """

    def __init__(self, session_dir: str | os.PathLike[str], header: Mapping[str, Any]):
        self.session_dir = Path(session_dir)
        self.log_path = self.session_dir / SESSION_LOG_NAME
        self._lock = threading.Lock()
        self._seq = 0
        self._observation_count = 0
        self._closed = False
        self._close_record: dict[str, Any] | None = None
        self._file = self.log_path.open("x", encoding="utf-8", newline="\n")

        started_at = str(header.get("started_at") or format_timestamp(utc_now()))
        header_record = {
            "seq": 0,
            "t": started_at,
            "probe": "session",
            "kind": "header",
            "schema": int(header["schema"]),
            "session_id": str(header["session_id"]),
            "game_build": str(header["game_build"]),
            "nmspy": str(header["nmspy"]),
            "pymhf": str(header["pymhf"]),
            "build_mismatch": bool(header["build_mismatch"]),
            "probes": list(header["probes"]),
            "started_at": started_at,
        }
        with self._lock:
            self._append_locked(header_record)
            self._seq = 1

    def __enter__(self) -> SessionWriter:
        return self

    def __exit__(self, exc_type: object, exc: object, traceback: object) -> bool:
        self.close()
        return False

    @property
    def observation_count(self) -> int:
        with self._lock:
            return self._observation_count

    def write_record(
        self,
        probe: str,
        kind: str,
        data: Mapping[str, Any] | None = None,
        **fields: Any,
    ) -> dict[str, Any]:
        """Append one record and return it.

        ``fields`` may add the optional observation fields
        ``layout_unverified``, ``thread``, ``on_game_thread``, and ``marker``.
        """
        unknown = set(fields) - _EXTRA_FIELDS
        if unknown:
            raise ValueError(f"unsupported record fields: {sorted(unknown)}")

        with self._lock:
            if self._closed:
                raise RuntimeError("session log is closed")
            record: dict[str, Any] = {
                "seq": self._seq,
                "t": format_timestamp(utc_now()),
                "probe": probe,
                "kind": kind,
            }
            if data is not None:
                record["data"] = dict(data)
            record.update(fields)
            self._append_locked(record)
            self._seq += 1
            if kind == "observation":
                self._observation_count += 1
            return record

    def observation(
        self,
        probe: str,
        data: Mapping[str, Any],
        **fields: Any,
    ) -> dict[str, Any]:
        """Append an ``observation`` record."""
        return self.write_record(probe, "observation", data, **fields)

    def error(self, message: str, probe: str = "session") -> dict[str, Any]:
        """Append an ``error`` record."""
        return self.write_record(probe, "error", {"message": message})

    def resolve_artifact_path(self, rel_path: str | os.PathLike[str]) -> Path:
        """Resolve ``session_dir / rel_path`` and require it to stay inside."""
        root = self.session_dir.resolve()
        candidate = (self.session_dir / rel_path).resolve()
        if not candidate.is_relative_to(root):
            raise ValueError(f"path resolves outside the session directory: {rel_path!r}")
        return candidate

    def write_artifact(
        self,
        rel_path: str | os.PathLike[str],
        data: str | bytes | bytearray | memoryview,
    ) -> Path | None:
        """Write an artifact below the session directory.

        A path that resolves outside the session directory is refused and
        recorded as an ``error`` record. Returns the written path, or ``None``
        when refused.
        """
        try:
            target = self.resolve_artifact_path(rel_path)
        except (OSError, ValueError) as error:
            self.error(f"refused artifact path {os.fspath(rel_path)!r}: {error}")
            return None

        target.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(data, str):
            target.write_text(data, encoding="utf-8")
        else:
            target.write_bytes(bytes(data))
        return target

    def close(self) -> dict[str, Any]:
        """Write the closing record once and close the file."""
        with self._lock:
            if self._close_record is not None:
                return self._close_record
            ended_at = format_timestamp(utc_now())
            record = {
                "seq": self._seq,
                "t": ended_at,
                "probe": "session",
                "kind": "close",
                "ended_at": ended_at,
                "observation_count": self._observation_count,
            }
            self._append_locked(record)
            self._seq += 1
            self._closed = True
            self._file.close()
            self._close_record = record
            return record

    def _append_locked(self, record: Mapping[str, Any]) -> None:
        line = json.dumps(record, sort_keys=True, separators=(",", ":"))
        self._file.write(line + "\n")
        self._file.flush()
        os.fsync(self._file.fileno())


class _HookWindow:
    __slots__ = ("window", "kept", "dropped")

    def __init__(self, window: int):
        self.window = window
        self.kept = 0
        self.dropped = 0


class RateLimiter:
    """Per-hook, per-second record budget.

    ``clock`` returns seconds, for example ``time.monotonic``. The first
    ``limit_per_s`` calls for a hook in a window return ``True``; later calls
    return ``False`` and are counted. When a later call opens a new window,
    ``emit`` receives ``{"hook", "count", "window"}`` for the previous window
    if any calls were dropped.
    """

    def __init__(
        self,
        limit_per_s: int,
        clock: Callable[[], float],
        emit: Callable[[Mapping[str, Any]], None] | None = None,
    ):
        if limit_per_s < 0:
            raise ValueError("limit_per_s must be non-negative")
        self.limit_per_s = int(limit_per_s)
        self._clock = clock
        self._emit = emit
        self._lock = threading.Lock()
        self._windows: dict[str, _HookWindow] = {}

    def allow(self, hook: str) -> bool:
        """Return whether a record for ``hook`` fits in the current window."""
        window = math.floor(self._clock())
        dropped: dict[str, Any] | None = None

        with self._lock:
            state = self._windows.get(hook)
            if state is None or state.window != window:
                if state is not None and state.dropped:
                    dropped = {
                        "hook": hook,
                        "count": state.dropped,
                        "window": state.window,
                    }
                state = _HookWindow(window)
                self._windows[hook] = state

            if state.kept < self.limit_per_s:
                state.kept += 1
                allowed = True
            else:
                state.dropped += 1
                allowed = False

        if dropped is not None and self._emit is not None:
            self._emit(dropped)
        return allowed
