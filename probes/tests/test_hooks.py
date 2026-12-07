"""Tests for the observe-only hook wrapper and hook registry.

No test imports pyMHF, ``nmspy``, or ``iss_probe.adapter``.  Writers and
eligibility tables are injected so the tests need no game.
"""

from __future__ import annotations

import inspect
import unittest

from iss_probe import hooks


class RecordingWriter:
    """Callable session-writer stand-in that records ``(kind, data)`` pairs."""

    def __init__(self) -> None:
        self.records: list[tuple[str, dict]] = []

    def __call__(self, kind, data) -> None:
        self.records.append((kind, dict(data)))


class SessionWriterDouble:
    """Object-shaped writer with the ``SessionWriter.write_record`` API."""

    def __init__(self) -> None:
        self.records: list[tuple[str, str, dict]] = []

    def write_record(self, probe, kind, data) -> None:
        self.records.append((probe, kind, dict(data)))


class ObserveTests(unittest.TestCase):
    def test_signature_is_preserved_and_result_keyword_reaches_body(self) -> None:
        marker = object()
        seen = []

        @hooks.observe("test.hook")
        def body(self, value, scale=1, _result_=None):
            seen.append((self, value, scale, _result_))
            return "body result"

        self.assertEqual(
            list(inspect.signature(body).parameters),
            ["self", "value", "scale", "_result_"],
        )
        self.assertIsNone(body("self", 4, scale=3, _result_=marker))
        self.assertEqual(seen, [("self", 4, 3, marker)])

    def test_wrapper_returns_none_for_every_body_result(self) -> None:
        results = [None, 0, 42, "text", ("tuple",), object()]
        for body_result in results:
            with self.subTest(body_result=type(body_result).__name__):
                writer = RecordingWriter()

                @hooks.observe("test.result", writer=writer)
                def body():
                    return body_result

                self.assertIsNone(body())
                self.assertEqual(writer.records, [])

    def test_exception_is_recorded_and_disables_body_for_session(self) -> None:
        writer = RecordingWriter()
        calls = []

        @hooks.observe("test.failing", writer=writer, probe="take_trace")
        def body(value):
            calls.append(value)
            raise RuntimeError("boom")

        self.assertIsNone(body(1))
        self.assertTrue(body.disabled)
        self.assertTrue(body._iss_disabled)
        self.assertEqual(calls, [1])

        self.assertEqual(len(writer.records), 1)
        kind, data = writer.records[0]
        self.assertEqual(kind, "exception")
        self.assertEqual(data["hook"], "test.failing")
        self.assertIn("RuntimeError: boom", data["traceback"])

        self.assertIsNone(body(2))
        self.assertEqual(calls, [1])
        self.assertEqual(len(writer.records), 1)

    def test_non_exit_base_exceptions_are_contained(self) -> None:
        class ProbeFailure(BaseException):
            pass

        writer = RecordingWriter()

        @hooks.observe("test.base_exception", writer=writer)
        def body():
            raise ProbeFailure("contained")

        self.assertIsNone(body())
        self.assertTrue(body.disabled)
        self.assertEqual(writer.records[0][0], "exception")

    def test_system_exit_and_keyboard_interrupt_propagate(self) -> None:
        for exception_type in (SystemExit, KeyboardInterrupt):
            with self.subTest(exception_type=exception_type.__name__):
                writer = RecordingWriter()

                @hooks.observe("test.exit", writer=writer)
                def body():
                    raise exception_type()

                with self.assertRaises(exception_type):
                    body()
                self.assertFalse(body.disabled)
                self.assertEqual(writer.records, [])

    def test_session_writer_object_and_writer_rebinding(self) -> None:
        writer = SessionWriterDouble()
        unused = RecordingWriter()

        @hooks.observe("test.rebind", writer=unused)
        def body():
            raise ValueError("rebound")

        body.set_writer(writer, "inventory_layout")
        self.assertIsNone(body())

        self.assertEqual(len(writer.records), 1)
        probe, kind, data = writer.records[0]
        self.assertEqual(probe, "inventory_layout")
        self.assertEqual(kind, "exception")
        self.assertEqual(data["hook"], "test.rebind")
        self.assertEqual(unused.records, [])


class HookRegistryTests(unittest.TestCase):
    def setUp(self) -> None:
        self.entries = {
            "unique": {
                "status": "unique",
                "target_valid": True,
                "pattern": "48 89 5C 24 ? AB",
            },
            "ambiguous": {
                "status": "ambiguous",
                "target_valid": True,
                "pattern": "48 89 5C 24 ? AB",
            },
            "missing": {
                "status": "missing",
                "target_valid": False,
                "pattern": "48 89 5C 24 ? AB",
            },
            "invalid_target": {
                "status": "unique",
                "target_valid": False,
                "pattern": "48 89 5C 24 ? AB",
            },
            "pattern_mismatch": {
                "status": "unique",
                "target_valid": True,
                "pattern": "48 89 5C 24 ? AC",
            },
            "overlap": {
                "status": "unique",
                "target_valid": True,
                "pattern": "48 89 5C 24 ? AB",
                "overlaps": ["QuickTransferAll/ADD"],
            },
        }
        self.pattern = "48 89 5c 24 ?? ab"

    def test_normalized_pattern_equality(self) -> None:
        self.assertEqual(
            hooks.normalize_pattern(" 48  89 5C 24 ? Ab "),
            hooks.normalize_pattern("48 89 5c 24 ?? ab"),
        )

    def test_eligibility_table(self) -> None:
        registry = hooks.HookRegistry(self.entries)
        cases = [
            ("unique", True),
            ("ambiguous", False),
            ("missing", False),
            ("invalid_target", False),
            ("pattern_mismatch", False),
            ("overlap", True),
            ("not_in_catalog", False),
        ]
        for catalog_id, expected in cases:
            with self.subTest(catalog_id=catalog_id):
                eligible, reason = registry.eligible(catalog_id, self.pattern)
                self.assertIs(eligible, expected)
                self.assertTrue(reason)

    def test_failed_eligibility_reasons_name_the_failed_gate(self) -> None:
        registry = hooks.HookRegistry(self.entries)
        cases = {
            "ambiguous": "unique",
            "invalid_target": "target",
            "pattern_mismatch": "pattern",
            "not_in_catalog": "missing",
        }
        for catalog_id, reason_part in cases.items():
            with self.subTest(catalog_id=catalog_id):
                _, reason = registry.eligible(catalog_id, self.pattern)
                self.assertIn(reason_part, reason)

    def test_install_is_once_per_session(self) -> None:
        writer = RecordingWriter()
        registry = hooks.HookRegistry(
            {"schema": 1, "eligibility": self.entries},
            writer=writer,
            probe="take_trace",
        )

        self.assertTrue(registry.install("overlap", self.pattern))
        self.assertFalse(registry.install("overlap", self.pattern))
        self.assertEqual(registry.installed, frozenset({"overlap"}))
        self.assertEqual(registry.skipped, {})
        self.assertEqual(len(writer.records), 1)

        kind, data = writer.records[0]
        self.assertEqual(kind, "overlap")
        self.assertEqual(data["hook"], "overlap")
        self.assertEqual(data["owners"], ["QuickTransferAll/ADD"])

    def test_skipped_hook_is_recorded_once_with_reason(self) -> None:
        writer = RecordingWriter()
        registry = hooks.HookRegistry(self.entries, writer=writer)

        self.assertFalse(registry.install("pattern_mismatch", self.pattern))
        self.assertFalse(registry.install("pattern_mismatch", self.pattern))
        self.assertEqual(registry.installed, frozenset())
        self.assertIn("pattern", registry.skipped["pattern_mismatch"])
        self.assertEqual(len(writer.records), 1)

        kind, data = writer.records[0]
        self.assertEqual(kind, "skipped-hook")
        self.assertEqual(data["hook"], "pattern_mismatch")
        self.assertIn("pattern", data["reason"])

    def test_install_binds_session_writer_to_observed_hook(self) -> None:
        writer = RecordingWriter()
        registry = hooks.HookRegistry(
            self.entries,
            writer=writer,
            probe="take_trace",
        )

        @hooks.observe("unique")
        def body():
            raise LookupError("installed writer")

        self.assertTrue(registry.install("unique", self.pattern, body))
        self.assertIsNone(body())
        self.assertEqual(writer.records[0][0], "exception")
        self.assertEqual(writer.records[0][1]["hook"], "unique")


if __name__ == "__main__":
    unittest.main()