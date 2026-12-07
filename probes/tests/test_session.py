"""Unit tests for iss_probe.session.

The tests bind a temporary session directory only.  They deliberately do not
import ``iss_probe.adapter``, pyMHF, or ``nmspy``: those are runtime-only
game-facing modules.
"""

from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path

from iss_probe import session

SESSION_CONFIG = {
    "schema": 1,
    "session_id": "20261206T150000Z-3fa2",
    "game_build": "187408",
    "nmspy": "187080.0",
    "pymhf": "0.2.5",
    "build_mismatch": True,
    "probes": ["take_trace"],
    "backup_dir": r"C:\Users\theon\NMS-Save-Backups\NMS-test",
    "eligibility": {
        "nmspy.cGcInventoryStore.Add": {
            "status": "unique",
            "target_valid": True,
            "pattern": "48 89 5C 24 ? AB",
            "overlaps": ["QuickTransferAll/ADD"],
        }
    },
}


def read_records(path: Path) -> list[dict]:
    with path.open(encoding="utf-8") as handle:
        return [json.loads(line) for line in handle if line.strip()]


class SessionBindingTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.session_dir = Path(self._tmp.name) / "session"
        self.session_dir.mkdir()
        (self.session_dir / "session.json").write_text(
            json.dumps(SESSION_CONFIG),
            encoding="utf-8",
        )
        self.log_path = self.session_dir / "session.jsonl"

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_bind_exposes_header_and_writes_observation_and_close(self) -> None:
        bound = session.bind_session(self.session_dir)
        self.assertIs(session.current_session(), bound)

        self.assertEqual(bound.game_build, "187408")
        self.assertEqual(bound.nmspy, "187080.0")
        self.assertEqual(bound.pymhf, "0.2.5")
        self.assertTrue(bound.build_mismatch)
        self.assertEqual(bound.probes, ["take_trace"])
        self.assertEqual(
            bound.eligibility["nmspy.cGcInventoryStore.Add"]["status"],
            "unique",
        )
        self.assertEqual(
            bound.eligibility["nmspy.cGcInventoryStore.Add"]["overlaps"],
            ["QuickTransferAll/ADD"],
        )

        bound.observation("take_trace", {"value": 7})
        closing = bound.close()

        records = read_records(self.log_path)
        self.assertEqual([record["seq"] for record in records], [0, 1, 2])

        header = records[0]
        self.assertEqual(header["kind"], "header")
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
        self.assertEqual(header["session_id"], SESSION_CONFIG["session_id"])
        self.assertEqual(header["game_build"], "187408")
        self.assertEqual(header["probes"], ["take_trace"])
        self.assertTrue(header["started_at"])
        self.assertEqual(header["t"], header["started_at"])

        observation = records[1]
        self.assertEqual(observation["kind"], "observation")
        self.assertEqual(observation["probe"], "take_trace")
        self.assertEqual(observation["data"], {"value": 7})

        self.assertEqual(closing["kind"], "close")
        self.assertEqual(closing["observation_count"], 1)
        self.assertEqual(records[-1], closing)

    def test_missing_session_config_is_reported(self) -> None:
        empty_dir = Path(self._tmp.name) / "empty"
        empty_dir.mkdir()
        with self.assertRaises(session.SessionConfigError):
            session.bind_session(empty_dir)


if __name__ == "__main__":
    unittest.main()