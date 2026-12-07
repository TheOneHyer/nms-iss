"""pyMHF/nmspy glue for the observe-only diagnosis probes.

This module is imported only at runtime by generated session stubs.  The
probe test suite never imports it: importing pyMHF or ``nmspy`` touches the
game-facing runtime, so the eligibility and output logic stays in the pure
stdlib modules ``core``, ``hooks``, ``memory``, and ``session``.

A probe declares its hooks with :func:`iss_probe.hooks.observe` and a pyMHF
function-hook decorator.  ``ProbeMod.__init_subclass__`` checks each hook's
catalog id against the bound session's eligibility table and replaces an
ineligible hook with ``None`` before pyMHF collects class members.  Eligible
hooks are registered once per session; overlaps are recorded but never block.
"""

from __future__ import annotations

import threading
from typing import Any, ClassVar, Iterator, Mapping

from pymhf import Mod
from pymhf.core.hooking import on_key_pressed

from nmspy.decorators import main_loop

from . import hooks, session as session_module

DEFAULT_MARKER_HOTKEY = "f8"


def _probe_name(cls: type) -> str:
    """Return the Session_Log probe name for a class or generated stub."""
    explicit = getattr(cls, "probe_name", None)
    if isinstance(explicit, str) and explicit:
        return explicit

    module_name = getattr(cls, "__module__", "") or ""
    leaf = module_name.rsplit(".", 1)[-1]
    if leaf and leaf != "__main__":
        return leaf
    return cls.__name__


def _hook_attributes(cls: type) -> Iterator[tuple[str, Any]]:
    """Yield ``(name, attribute)`` for every pyMHF function hook on *cls*."""
    for name in dir(cls):
        try:
            attribute = getattr(cls, name)
        except Exception:
            continue
        if callable(attribute) and getattr(attribute, "_is_funchook", False):
            yield name, attribute


def _inherited_processed_hooks(cls: type) -> set[str]:
    processed: set[str] = set()
    for base in cls.__mro__[1:]:
        processed.update(getattr(base, "_iss_processed_hook_names", frozenset()))
    return processed


def _safe_skip_record(probe_session: Any, probe: str, hook: str, reason: str) -> None:
    """Write a ``skipped-hook`` record without breaking class creation."""
    try:
        probe_session.write_record(
            probe,
            "skipped-hook",
            {"hook": hook, "reason": reason},
        )
    except (SystemExit, KeyboardInterrupt):
        raise
    except BaseException:
        # Logging must never stop pyMHF from loading the remaining probes.
        pass


def _register_hooks(cls: type, probe_session: Any) -> None:
    """Register the class's observe hooks once and shadow ineligible ones.

    Attributes inherited from a probe class that was already processed are
    left alone, so the generated stub does not re-register (or accidentally
    shadow) its base probe's hooks.  A hook without an ``observe`` catalog id
    is treated as ineligible: only the wrapped observe-only path is allowed.
    """
    own_attributes = set(cls.__dict__)
    already_processed = set(cls.__dict__.get("_iss_processed_hook_names", frozenset()))
    inherited_processed = _inherited_processed_hooks(cls)
    newly_processed: set[str] = set()

    probe_name = _probe_name(cls)
    registry = probe_session.hook_registry

    for name, hook in _hook_attributes(cls):
        if name in already_processed:
            continue
        if name not in own_attributes and name in inherited_processed:
            continue
        newly_processed.add(name)

        catalog_id = getattr(hook, "_iss_catalog_id", None)
        if not isinstance(catalog_id, str) or not catalog_id:
            setattr(cls, name, None)
            _safe_skip_record(
                probe_session,
                probe_name,
                name,
                "hook is not wrapped by iss_probe.hooks.observe",
            )
            continue

        nmspy_pattern = getattr(hook, "_hook_pattern", None)

        # A second attribute for a catalog id already decided in this session
        # must not reach pyMHF: it would install the same function twice.
        if catalog_id in registry.seen:
            setattr(cls, name, None)
            continue

        if registry.install(
            catalog_id,
            nmspy_pattern,
            hook,
            probe=probe_name,
        ):
            continue

        # Ineligible hooks are recorded by HookRegistry.install.
        setattr(cls, name, None)

    cls._iss_processed_hook_names = frozenset(
        already_processed | inherited_processed | newly_processed
    )


class ProbeMod(Mod):
    """Base class of every topic probe.

    ``__init_subclass__`` shadows ineligible function hooks with ``None`` so
    pyMHF never installs them.  Eligible hooks are registered through the
    session's :class:`hooks.HookRegistry`, which records overlap findings but
    does not block installation.

    The class also provides the one marker hotkey (default F8) and captures
    the native thread id of the first ``nmspy`` MAIN_LOOP callback.
    """

    probe_name: ClassVar[str | None] = None

    def __init_subclass__(cls, **kwargs: Any) -> None:
        super().__init_subclass__(**kwargs)
        probe_session = session_module.current_session()
        if probe_session is not None:
            _register_hooks(cls, probe_session)

    def __init__(self) -> None:
        probe_session = session_module.current_session()
        if probe_session is None:
            # Fail closed: without a session there is no eligibility table and
            # no log, so pyMHF must not install the probe's hooks.
            raise RuntimeError(
                "no probe session is bound; call bind_session before loading a probe"
            )

        self._iss_session = probe_session
        if not isinstance(getattr(type(self), "probe_name", None), str):
            self.probe_name = _probe_name(type(self))
        self._iss_marker_lock = threading.Lock()
        self._iss_marker_number = 0

        # Covers a probe class imported before bind_session() and subclasses
        # created without a bound session.
        _register_hooks(type(self), probe_session)

        super().__init__()

        # pyMHF has now populated the hook and callback collections.  Record
        # that this probe was instantiated so a hotkey failure can be told
        # apart from a probe that never loaded.  This is log-only: it calls no
        # game function and writes nowhere except the Session_Log.
        self.write_record(
            "observation",
            {
                "event": "probe-started",
                "probe": str(self.probe_name),
                "hotkeys": sorted(
                    f"{func._hotkey}:{func._hotkey_press}"
                    for func in self._hotkey_funcs
                ),
                "function_hooks": len(self.hooks),
                "custom_callbacks": len(self._custom_callbacks),
            },
        )

    @property
    def game_thread_id(self) -> int | None:
        """Native thread id first seen in the ``nmspy`` MAIN_LOOP callback."""
        return self._iss_session.game_thread_id

    def write_record(
        self,
        kind: str,
        data: Mapping[str, Any] | None = None,
        **fields: Any,
    ) -> dict[str, Any]:
        """Write a record tagged with the current thread when useful."""
        thread_id = threading.get_native_id()
        fields.setdefault("thread", thread_id)
        game_thread_id = self.game_thread_id
        if game_thread_id is not None:
            fields.setdefault("on_game_thread", thread_id == game_thread_id)
        return self._iss_session.write_record(
            str(self.probe_name),
            kind,
            data,
            **fields,
        )

    def observation(
        self,
        data: Mapping[str, Any],
        **fields: Any,
    ) -> dict[str, Any]:
        """Write an ``observation`` record for this probe."""
        return self.write_record("observation", data, **fields)

    @main_loop.before
    def _iss_capture_game_thread(self) -> None:
        """Remember the first native thread id that runs the game main loop."""
        self._iss_session.set_game_thread_id(threading.get_native_id())

    @on_key_pressed(DEFAULT_MARKER_HOTKEY)
    def _iss_marker(self) -> None:
        """Write a marker record with the next per-probe number."""
        with self._iss_marker_lock:
            self._iss_marker_number += 1
            number = self._iss_marker_number
        self.write_record("marker", {"number": number})
