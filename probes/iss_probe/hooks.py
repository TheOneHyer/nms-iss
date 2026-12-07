"""Observe-only hook wrappers and per-session hook eligibility.

The module is pure standard library so probe hook bodies can be tested without
importing pyMHF, ``nmspy``, or the game.  A writer may be either a callable
accepting ``(kind, data)`` or an object with a
``write_record(probe, kind, data)`` method such as ``core.SessionWriter``.
"""

from __future__ import annotations

import threading
import traceback
from collections.abc import Mapping
from functools import wraps
from typing import Any, Callable

Writer = Callable[[str, Mapping[str, Any]], Any]


def normalize_pattern(pattern: str | None) -> str:
    """Return a canonical form for catalog and ``nmspy`` byte patterns.

    Hex case and whitespace are insignificant, and ``?`` and ``??`` both mean
    a wildcard byte in the signature catalog.
    """
    if pattern is None:
        return ""
    tokens = []
    for token in str(pattern).split():
        token = token.upper()
        tokens.append("??" if token in {"?", "??"} else token)
    return " ".join(tokens)


def _write_record(
    writer: Any,
    probe: str,
    kind: str,
    data: Mapping[str, Any],
) -> None:
    """Write one record without ever letting a writer failure reach the game."""
    if writer is None:
        return

    try:
        if callable(writer):
            writer(kind, data)
        else:
            write_record = getattr(writer, "write_record", None)
            if not callable(write_record):
                return
            write_record(probe, kind, data)
    except (SystemExit, KeyboardInterrupt):
        raise
    except BaseException:
        # Logging must not change the hooked function's behaviour.  The caller
        # only learns about a writer failure through a missing log record.
        pass


def observe(
    catalog_id: str,
    writer: Writer | Any | None = None,
    *,
    probe: str = "session",
):
    """Decorate a Probe hook body with exception containment.

    The returned wrapper keeps the body's signature through
    ``functools.wraps`` because pyMHF passes ``_result_`` by parameter name.
    It always returns ``None``: for a pyMHF *before* hook that leaves the
    original arguments unchanged, and for an *after* hook it leaves the
    original result unchanged.

    If the body raises, the traceback is recorded in an ``exception`` record
    and the body is disabled for the rest of the session.  ``SystemExit`` and
    ``KeyboardInterrupt`` deliberately propagate.
    """

    def decorator(body: Callable[..., Any]) -> Callable[..., None]:
        state: dict[str, Any] = {"writer": writer, "probe": probe}
        state_lock = threading.Lock()

        @wraps(body)
        def wrapper(*args: Any, **kwargs: Any) -> None:
            if getattr(wrapper, "disabled", False):
                return None

            try:
                body(*args, **kwargs)
            except (SystemExit, KeyboardInterrupt):
                raise
            except BaseException:
                formatted = traceback.format_exc()
                with state_lock:
                    first_failure = not wrapper.disabled
                    if first_failure:
                        wrapper.disabled = True
                        wrapper._iss_disabled = True
                        try:
                            body.disabled = True
                        except BaseException:
                            pass
                if first_failure:
                    _write_record(
                        state["writer"],
                        str(state["probe"]),
                        "exception",
                        {"hook": catalog_id, "traceback": formatted},
                    )
            return None

        def set_writer(
            new_writer: Writer | Any | None, probe_name: str | None = None
        ) -> None:
            """Bind the session writer after decoration."""
            state["writer"] = new_writer
            if probe_name is not None:
                state["probe"] = probe_name

        wrapper.disabled = False
        wrapper._iss_disabled = False
        wrapper._iss_catalog_id = catalog_id
        wrapper.set_writer = set_writer
        return wrapper

    return decorator


class HookRegistry:
    """Per-session hook installation decisions.

    ``eligibility`` is the ``eligibility`` table from ``session.json``, or the
    whole session mapping containing that table.  Installing the same catalog
    id again is a no-op, including when the first attempt was skipped.
    """

    def __init__(
        self,
        eligibility: Mapping[str, Any] | None = None,
        writer: Writer | Any | None = None,
        *,
        probe: str = "session",
        session: Mapping[str, Any] | None = None,
    ) -> None:
        if session is not None:
            eligibility = session
        if eligibility is None:
            eligibility = {}
        if "eligibility" in eligibility and isinstance(
            eligibility["eligibility"], Mapping
        ):
            eligibility = eligibility["eligibility"]

        self.eligibility: dict[str, Any] = dict(eligibility)
        self.writer = writer
        self.probe = probe
        self._installed: set[str] = set()
        self._skipped: dict[str, str] = {}
        self._seen: set[str] = set()
        self._lock = threading.Lock()

    @property
    def installed(self) -> frozenset[str]:
        return frozenset(self._installed)

    @property
    def skipped(self) -> dict[str, str]:
        return dict(self._skipped)

    @property
    def seen(self) -> frozenset[str]:
        """Catalog ids already decided, whether installed or skipped."""
        with self._lock:
            return frozenset(self._seen)

    def eligible(self, catalog_id: str, nmspy_pattern: str | None) -> tuple[bool, str]:
        """Check the session's unique/target/pattern gate for one hook."""
        entry = self.eligibility.get(catalog_id)
        if entry is None:
            return False, "catalog entry is missing"
        if not isinstance(entry, Mapping):
            return False, "catalog entry is invalid"

        status = entry.get("status")
        if status != "unique":
            return False, f"signature status is {status!r}, not 'unique'"

        if entry.get("target_valid") is not True:
            return False, "target is invalid"

        if normalize_pattern(entry.get("pattern")) != normalize_pattern(nmspy_pattern):
            return False, "catalog signature differs from the nmspy pattern"

        return True, "eligible"

    def overlaps_for(self, catalog_id: str) -> list[Any]:
        """Return the overlap findings recorded for a catalog entry."""
        entry = self.eligibility.get(catalog_id)
        if not isinstance(entry, Mapping):
            return []
        overlaps = entry.get("overlaps", [])
        if isinstance(overlaps, (str, bytes)):
            return [overlaps]
        return list(overlaps)

    def install(
        self,
        catalog_id: str,
        nmspy_pattern: str | None,
        hook: Callable[..., Any] | None = None,
        *,
        probe: str | None = None,
    ) -> bool:
        """Install a hook once when eligible, recording why a hook is skipped.

        Returns ``True`` only for the first eligible installation.  A skipped
        hook gets a ``skipped-hook`` record; overlap findings are recorded as
        an ``overlap`` record but never prevent installation.  ``probe``
        overrides the registry's default probe name for the records, so one
        session-wide registry can serve several probe classes.
        """
        eligible, reason = self.eligible(catalog_id, nmspy_pattern)
        record_probe = self.probe if probe is None else str(probe)

        with self._lock:
            if catalog_id in self._seen:
                return False
            self._seen.add(catalog_id)
            if eligible:
                self._installed.add(catalog_id)
                overlaps = self.overlaps_for(catalog_id)
            else:
                self._skipped[catalog_id] = reason
                overlaps = []

        if not eligible:
            _write_record(
                self.writer,
                record_probe,
                "skipped-hook",
                {"hook": catalog_id, "reason": reason},
            )
            return False

        if hook is not None and self.writer is not None:
            set_writer = getattr(hook, "set_writer", None)
            if callable(set_writer):
                set_writer(self.writer, record_probe)

        if overlaps:
            _write_record(
                self.writer,
                record_probe,
                "overlap",
                {"hook": catalog_id, "owners": overlaps},
            )
        return True
