"""Bind a probe session directory to the process-wide probe runtime.

The Probe_Runner writes ``session.json`` before pyMHF starts.  ``bind_session``
loads that file, opens the :class:`core.SessionWriter` (which creates
``session.jsonl`` exclusively), and exposes the session header and eligibility
table to the probes.

The module is pure standard library: tests can bind a session without
importing pyMHF, ``nmspy``, or :mod:`iss_probe.adapter`.
"""

from __future__ import annotations

import atexit
import json
import threading
from pathlib import Path
from typing import Any, Mapping

from . import core, hooks

SESSION_CONFIG_NAME = "session.json"


class SessionConfigError(ValueError):
    """``session.json`` is missing or does not describe a usable session."""


def _load_config(session_dir: Path) -> dict[str, Any]:
    config_path = session_dir / SESSION_CONFIG_NAME
    try:
        with config_path.open(encoding="utf-8") as handle:
            config = json.load(handle)
    except FileNotFoundError as exc:
        raise SessionConfigError(f"session config not found: {config_path}") from exc
    except (OSError, json.JSONDecodeError) as exc:
        raise SessionConfigError(
            f"cannot read session config {config_path}: {exc}"
        ) from exc

    if not isinstance(config, Mapping):
        raise SessionConfigError(f"session config must be a JSON object: {config_path}")
    return dict(config)


def _require_fields(config: Mapping[str, Any], config_path: Path) -> None:
    missing = [
        name
        for name in (
            "schema",
            "session_id",
            "game_build",
            "nmspy",
            "pymhf",
            "build_mismatch",
            "probes",
        )
        if name not in config
    ]
    if missing:
        raise SessionConfigError(
            f"{config_path} is missing required field(s): {', '.join(missing)}"
        )

    probes = config["probes"]
    if not isinstance(probes, (list, tuple)) or not all(
        isinstance(name, str) for name in probes
    ):
        raise SessionConfigError(f"{config_path}: 'probes' must be a list of strings")

    if "eligibility" in config and not isinstance(config["eligibility"], Mapping):
        raise SessionConfigError(f"{config_path}: 'eligibility' must be an object")


class ProbeSession:
    """The bound session header plus the writer shared by every probe.

    ``header`` is the header record written to ``session.jsonl``.  The
    convenience attributes (``game_build``, ``nmspy``, ``pymhf``,
    ``build_mismatch``, ``probes``) and ``eligibility`` are what the adapter
    needs when it decides which hooks may be installed.
    """

    def __init__(
        self,
        session_dir: str | Path,
        config: Mapping[str, Any],
    ) -> None:
        self.session_dir = Path(session_dir)
        self.config_path = self.session_dir / SESSION_CONFIG_NAME
        _require_fields(config, self.config_path)

        self.config: dict[str, Any] = dict(config)
        self.session_id = str(config["session_id"])
        self.game_build = str(config["game_build"])
        self.nmspy = str(config["nmspy"])
        self.pymhf = str(config["pymhf"])
        self.build_mismatch = bool(config["build_mismatch"])
        self.probes = list(config["probes"])
        self.eligibility: dict[str, Any] = dict(config.get("eligibility") or {})
        self.backup_dir = config.get("backup_dir")

        self.started_at = str(
            config.get("started_at") or core.format_timestamp(core.utc_now())
        )
        self.header: dict[str, Any] = {
            "schema": int(config["schema"]),
            "session_id": self.session_id,
            "game_build": self.game_build,
            "nmspy": self.nmspy,
            "pymhf": self.pymhf,
            "build_mismatch": self.build_mismatch,
            "probes": list(self.probes),
            "started_at": self.started_at,
            "eligibility": self.eligibility,
        }

        self.writer = core.SessionWriter(self.session_dir, self.header)
        # One registry per session: the same catalog id is installed at most
        # once even when more than one probe class is loaded.
        self.hook_registry = hooks.HookRegistry(
            self.eligibility,
            writer=self.writer,
        )

        self._game_thread_lock = threading.Lock()
        self._game_thread_id: int | None = None

    @property
    def game_thread_id(self) -> int | None:
        """Native thread id first seen in the ``nmspy`` MAIN_LOOP callback."""
        with self._game_thread_lock:
            return self._game_thread_id

    def set_game_thread_id(self, thread_id: int) -> int:
        """Record the first MAIN_LOOP thread id and return the active value."""
        with self._game_thread_lock:
            if self._game_thread_id is None:
                self._game_thread_id = int(thread_id)
            return self._game_thread_id

    def write_record(
        self,
        probe: str,
        kind: str,
        data: Mapping[str, Any] | None = None,
        **fields: Any,
    ) -> dict[str, Any]:
        return self.writer.write_record(probe, kind, data, **fields)

    def observation(
        self,
        probe: str,
        data: Mapping[str, Any],
        **fields: Any,
    ) -> dict[str, Any]:
        return self.writer.observation(probe, data, **fields)

    def close(self) -> dict[str, Any]:
        """Write the closing record once and close the Session_Log."""
        return self.writer.close()


_current_session: ProbeSession | None = None
_current_lock = threading.Lock()


def bind_session(session_dir: str | Path) -> ProbeSession:
    """Load ``session.json`` and open the session log for *session_dir*.

    The returned :class:`ProbeSession` is also available through
    :func:`current_session`, which is what the adapter and topic probes use.
    Binding a second session in one process replaces the first binding; the
    caller is expected to close the previous session.
    """
    global _current_session

    directory = Path(session_dir)
    session = ProbeSession(directory, _load_config(directory))

    with _current_lock:
        _current_session = session
    atexit.register(session.close)
    return session


def current_session() -> ProbeSession | None:
    """Return the session bound with :func:`bind_session`, if any."""
    with _current_lock:
        return _current_session


def require_session() -> ProbeSession:
    """Return the bound session or raise when no session is bound."""
    session = current_session()
    if session is None:
        raise RuntimeError("no probe session is bound; call bind_session first")
    return session
