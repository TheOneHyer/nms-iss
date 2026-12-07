"""Tests for iss_probe.core."""

from __future__ import annotations

import json
import tempfile
import threading
import unittest
from datetime import datetime, timezone
from pathlib import Path
from unittest import mock

from iss_probe import core

HEADER = {
    "schema": 1,
    "session_id": "20261206T150000Z-3fa2",
    "game_build": "187408",
    "nmspy": "187080.0",
    "pymhf": "0.2.5",
    "build_mismatch": True,
    "probes": ["take_trace"],
    "started_at": "2026-12-06T15:00:00Z",
}


def read_records(path: Path) -> list[dict]:
    with path.open(encoding="utf-8") as handle:
        return [json.loads(line) for line in handle if line.strip()]


class SessionDirectoryTests(unittest.TestCase):
    def test_name_contains_utc_start_time(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "output"
            started = datetime(2026, 12, 6, 15, 0, 0, tzinfo=timezone.utc)
            created = core.create_session_dir(
                root,
                now=lambda: started,
                suffix=lambda: "3fa2",
            )
            self.assertEqual(created, root / "20261206T150000Z-3fa2")
            self.assertTrue(created.is_dir())
            self.assertIn("20261206T150000Z", created.name)

    def test_existing_directory_is_not_reused(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            started = datetime(2026, 12, 6, 15, 0, 0, tzinfo=timezone.utc)
            taken = root / "20261206T150000Z-3fa2"
            taken.mkdir()
            suffixes = iter(["3fa2", "9b7c"])

            created = core.create_session_dir(
                root,
                now=lambda: started,
                suffix=lambda: next(suffixes),
            )

            self.assertEqual(created, root / "20261206T150000Z-9b7c")
            self.assertTrue(created.is_dir())
            self.assertTrue(taken.is_dir())

    def test_repeated_creation_returns_distinct_directories(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            first = core.create_session_dir(root)
            second = core.create_session_dir(root)
            self.assertNotEqual(first, second)
            self.assertTrue(first.is_dir())
            self.assertTrue(second.is_dir())


class SessionWriterTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.session_dir = self.root / "session"
        self.session_dir.mkdir()
        self.log_path = self.session_dir / "session.jsonl"

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def make_writer(self) -> core.SessionWriter:
        return core.SessionWriter(self.session_dir, HEADER)

    def test_header_is_first_record_with_required_fields(self) -> None:
        writer = self.make_writer()
        writer.close()

        records = read_records(self.log_path)
        header = records[0]
        self.assertEqual(header["kind"], "header")
        self.assertEqual(header["seq"], 0)
        self.assertEqual(header["probe"], "session")
        for field in (
            "schema",
            "session_id",
            "game_build",
            "nmspy",
            "pymhf",
            "build_mismatch",
            "probes",
            "started_at",
        ):
            self.assertIn(field, header)
        self.assertEqual(header["session_id"], HEADER["session_id"])
        self.assertEqual(header["game_build"], "187408")
        self.assertEqual(header["probes"], ["take_trace"])
        self.assertEqual(header["t"], HEADER["started_at"])

    def test_records_are_flushed_and_visible_before_close(self) -> None:
        writer = self.make_writer()
        writer.observation("take_trace", {"value": 1})
        with self.log_path.open(encoding="utf-8") as handle:
            self.assertEqual(len(handle.readlines()), 2)

        writer.observation("take_trace", {"value": 2})
        with self.log_path.open(encoding="utf-8") as handle:
            self.assertEqual(len(handle.readlines()), 3)
        writer.close()

    def test_fsync_runs_after_each_record(self) -> None:
        with mock.patch.object(core.os, "fsync", wraps=core.os.fsync) as fsync:
            writer = self.make_writer()
            writer.observation("take_trace", {"value": 1})
            writer.close()
        self.assertEqual(fsync.call_count, 3)

    def test_closing_record_has_end_time_and_observation_count(self) -> None:
        writer = self.make_writer()
        writer.observation("take_trace", {"value": 1})
        writer.observation("take_trace", {"value": 2})
        writer.write_record("take_trace", "anomaly", {"reason": "test"})

        closing = writer.close()
        records = read_records(self.log_path)

        self.assertEqual(closing["kind"], "close")
        self.assertEqual(closing["probe"], "session")
        self.assertEqual(closing["observation_count"], 2)
        self.assertTrue(closing["ended_at"])
        self.assertEqual(closing["t"], closing["ended_at"])
        self.assertEqual(records[-1], closing)
        self.assertEqual([r["seq"] for r in records], [0, 1, 2, 3, 4])
        self.assertEqual(writer.close(), closing)

    def test_write_artifact_inside_session_dir(self) -> None:
        writer = self.make_writer()
        binary_path = writer.write_artifact("artifacts/data.bin", b"\x00\x01")
        text_path = writer.write_artifact("note.txt", "hello")
        writer.close()

        self.assertEqual(binary_path, (self.session_dir / "artifacts" / "data.bin").resolve())
        self.assertEqual(text_path, (self.session_dir / "note.txt").resolve())
        self.assertEqual(binary_path.read_bytes(), b"\x00\x01")
        self.assertEqual(text_path.read_text(encoding="utf-8"), "hello")

    def test_path_guard_refuses_outside_paths(self) -> None:
        cases = {
            "parent": "../escape.txt",
            "absolute": str(self.root / "escape.txt"),
            "sibling-prefix": str(self.root / "session-evil" / "escape.txt"),
        }
        writer = self.make_writer()
        for name, rel_path in cases.items():
            with self.subTest(name=name):
                self.assertIsNone(writer.write_artifact(rel_path, b"escape"))
        writer.close()

        errors = [r for r in read_records(self.log_path) if r["kind"] == "error"]
        self.assertEqual(len(errors), len(cases))
        for error in errors:
            self.assertTrue(error["data"]["message"])
        self.assertFalse((self.root / "escape.txt").exists())
        self.assertFalse((self.root / "session-evil").exists())

    def test_concurrent_writes_keep_seq_strictly_increasing(self) -> None:
        writer = self.make_writer()

        def worker(worker_id: int) -> None:
            for index in range(25):
                writer.observation("take_trace", {"worker": worker_id, "index": index})

        threads = [threading.Thread(target=worker, args=(n,)) for n in range(4)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        closing = writer.close()

        records = read_records(self.log_path)
        self.assertEqual([r["seq"] for r in records], list(range(len(records))))
        observations = [r for r in records if r["kind"] == "observation"]
        self.assertEqual(len(observations), 100)
        self.assertEqual(closing["observation_count"], 100)


class RateLimiterTests(unittest.TestCase):
    def test_new_window_emits_dropped_record_for_previous_window(self) -> None:
        now = [10.0]
        emitted: list[dict] = []
        limiter = core.RateLimiter(2, clock=lambda: now[0], emit=emitted.append)

        self.assertTrue(limiter.allow("hook.a"))
        self.assertTrue(limiter.allow("hook.a"))
        self.assertFalse(limiter.allow("hook.a"))
        self.assertFalse(limiter.allow("hook.a"))
        now[0] = 10.9
        self.assertFalse(limiter.allow("hook.a"))
        self.assertEqual(emitted, [])

        now[0] = 11.0
        self.assertTrue(limiter.allow("hook.a"))
        self.assertEqual(emitted, [{"hook": "hook.a", "count": 3, "window": 10}])

    def test_windows_are_tracked_per_hook(self) -> None:
        now = [0.0]
        emitted: list[dict] = []
        limiter = core.RateLimiter(1, clock=lambda: now[0], emit=emitted.append)

        self.assertTrue(limiter.allow("hook.a"))
        self.assertFalse(limiter.allow("hook.a"))
        self.assertTrue(limiter.allow("hook.b"))

        now[0] = 1.0
        self.assertTrue(limiter.allow("hook.b"))
        self.assertTrue(limiter.allow("hook.a"))
        self.assertEqual(emitted, [{"hook": "hook.a", "count": 1, "window": 0}])

    def test_no_dropped_record_when_nothing_was_dropped(self) -> None:
        now = [0.0]
        emitted: list[dict] = []
        limiter = core.RateLimiter(2, clock=lambda: now[0], emit=emitted.append)

        self.assertTrue(limiter.allow("hook.a"))
        self.assertTrue(limiter.allow("hook.a"))
        now[0] = 1.0
        self.assertTrue(limiter.allow("hook.a"))
        self.assertEqual(emitted, [])


if __name__ == "__main__":
    unittest.main()
