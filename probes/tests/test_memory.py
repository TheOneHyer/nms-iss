"""Unit tests for the safe probe memory helpers.

No test dereferences game memory. Region maps and readers are injected, and
the unreadable-range tests use a reader that fails the test if it is called.
"""

import unittest

from iss_probe import memory


PAGE_READWRITE = memory.PAGE_READWRITE
PAGE_EXECUTE_READ = memory.PAGE_EXECUTE_READ


class FakeRegion:
    def __init__(self, base, size, state=memory.MEM_COMMIT, protect=PAGE_READWRITE):
        self.BaseAddress = base
        self.RegionSize = size
        self.State = state
        self.Protect = protect


class FakeQuery:
    """A region map that returns the region containing each queried address."""

    def __init__(self, regions):
        self.regions = list(regions)
        self.calls = []

    def __call__(self, addr):
        self.calls.append(addr)
        for region in self.regions:
            if region.BaseAddress <= addr < region.BaseAddress + region.RegionSize:
                return region
        return None


def fail_reader(addr, size):
    raise AssertionError(
        "reader called for unreadable range {0:#x}+{1:#x}".format(addr, size)
    )


class ReadableTests(unittest.TestCase):
    def test_committed_writable_range_is_readable(self):
        query = FakeQuery([FakeRegion(0x1000, 0x1000)])
        self.assertTrue(memory.readable(0x1000, 0x100, query=query))
        self.assertEqual([0x1000], query.calls)

    def test_committed_executable_range_is_readable(self):
        query = FakeQuery([FakeRegion(0x1000, 0x1000, protect=PAGE_EXECUTE_READ)])
        self.assertTrue(memory.readable(0x1800, 0x20, query=query))

    def test_reserved_or_free_region_is_not_readable(self):
        for state in (0x2000, 0x10000, 0):
            with self.subTest(state=state):
                query = FakeQuery([FakeRegion(0x1000, 0x1000, state=state)])
                self.assertFalse(memory.readable(0x1000, 0x10, query=query))

    def test_noaccess_region_is_not_readable(self):
        query = FakeQuery([FakeRegion(0x1000, 0x1000, protect=memory.PAGE_NOACCESS)])
        self.assertFalse(memory.readable(0x1000, 0x10, query=query))

    def test_guard_region_is_not_readable(self):
        protect = PAGE_READWRITE | memory.PAGE_GUARD
        query = FakeQuery([FakeRegion(0x1000, 0x1000, protect=protect)])
        self.assertFalse(memory.readable(0x1000, 0x10, query=query))

    def test_missing_region_is_not_readable(self):
        query = FakeQuery([])
        self.assertFalse(memory.readable(0x1000, 0x10, query=query))

    def test_range_spanning_regions_is_readable_when_every_region_is(self):
        query = FakeQuery(
            [
                FakeRegion(0x1000, 0x1000),
                FakeRegion(0x2000, 0x1000),
                FakeRegion(0x3000, 0x1000),
            ]
        )
        self.assertTrue(memory.readable(0x1800, 0x1000, query=query))
        self.assertEqual([0x1800, 0x2000], query.calls)

    def test_range_spanning_regions_stops_at_unreadable_second_region(self):
        query = FakeQuery(
            [
                FakeRegion(0x1000, 0x1000),
                FakeRegion(0x2000, 0x1000, protect=memory.PAGE_NOACCESS),
            ]
        )
        self.assertFalse(memory.readable(0x1800, 0x1000, query=query))
        self.assertEqual([0x1800, 0x2000], query.calls)

    def test_range_starting_inside_region_uses_remaining_region(self):
        query = FakeQuery([FakeRegion(0x1000, 0x800)])
        self.assertTrue(memory.readable(0x1700, 0x100, query=query))

    def test_region_that_does_not_cover_cursor_is_rejected(self):
        query = FakeQuery([FakeRegion(0x2000, 0x1000)])
        self.assertFalse(memory.readable(0x1000, 0x10, query=query))

    def test_zero_sized_region_is_rejected_without_looping(self):
        query = FakeQuery([FakeRegion(0x1000, 0)])
        self.assertFalse(memory.readable(0x1000, 0x10, query=query))

    def test_empty_range_is_readable(self):
        self.assertTrue(memory.readable(0, 0, query=FakeQuery([])))

    def test_negative_size_or_address_is_not_readable(self):
        self.assertFalse(memory.readable(0x1000, -1, query=FakeQuery([])))
        self.assertFalse(memory.readable(-1, 1, query=FakeQuery([])))


class ReadBytesTests(unittest.TestCase):
    def test_reads_through_reader_after_readability_check(self):
        query = FakeQuery([FakeRegion(0x4000, 0x1000)])
        calls = []

        def reader(addr, size):
            calls.append((addr, size))
            return b"\xAA" * size

        result = memory.read_bytes(0x4010, 4, query=query, reader=reader)
        self.assertEqual(b"\xAA\xAA\xAA\xAA", result)
        self.assertEqual([(0x4010, 4)], calls)

    def test_unreadable_range_returns_failure_without_calling_reader(self):
        query = FakeQuery([FakeRegion(0x4000, 0x1000, protect=memory.PAGE_NOACCESS)])
        result = memory.read_bytes(0x4010, 4, query=query, reader=fail_reader)
        self.assertIsInstance(result, memory.ReadFailure)
        self.assertEqual(0x4010, result.addr)
        self.assertEqual(4, result.size)
        self.assertEqual("unreadable", result.reason)

    def test_range_crossing_into_unreadable_region_returns_failure(self):
        query = FakeQuery(
            [
                FakeRegion(0x4000, 0x1000),
                FakeRegion(0x5000, 0x1000, state=0x2000),
            ]
        )
        result = memory.read_bytes(0x4800, 0x1000, query=query, reader=fail_reader)
        self.assertIsInstance(result, memory.ReadFailure)

    def test_negative_size_returns_failure_without_calling_reader(self):
        result = memory.read_bytes(0x4000, -1, query=FakeQuery([]), reader=fail_reader)
        self.assertIsInstance(result, memory.ReadFailure)
        self.assertEqual("negative size", result.reason)

    def test_zero_size_returns_empty_bytes_without_calling_reader(self):
        result = memory.read_bytes(0x4000, 0, query=FakeQuery([]), reader=fail_reader)
        self.assertEqual(b"", result)


class ReadVectorLenTests(unittest.TestCase):
    def test_exact_multiple_returns_element_count(self):
        self.assertEqual(4, memory.read_vector_len(0x1000, 0x1010, 4, 4))
        self.assertEqual(0, memory.read_vector_len(0x1000, 0x1000, 4, 0))

    def test_negative_length_is_an_anomaly(self):
        result = memory.read_vector_len(0x1010, 0x1000, 4, 10)
        self.assertEqual("anomaly", result["kind"])
        self.assertIn("negative", result["data"]["reason"])
        self.assertEqual(-16, result["data"]["byte_length"])

    def test_non_multiple_length_is_an_anomaly(self):
        result = memory.read_vector_len(0x1000, 0x1006, 4, 10)
        self.assertEqual("anomaly", result["kind"])
        self.assertIn("multiple", result["data"]["reason"])

    def test_length_above_bound_is_an_anomaly(self):
        result = memory.read_vector_len(0x1000, 0x1028, 4, 9)
        self.assertEqual("anomaly", result["kind"])
        self.assertIn("bound", result["data"]["reason"])
        self.assertEqual(10, result["data"]["length"])
        self.assertEqual(9, result["data"]["bound"])

    def test_non_positive_element_size_is_an_anomaly(self):
        for elem_size in (0, -4):
            with self.subTest(elem_size=elem_size):
                result = memory.read_vector_len(0x1000, 0x1004, elem_size, 10)
                self.assertEqual("anomaly", result["kind"])
                self.assertIn("element size", result["data"]["reason"])


class LayoutRecordTests(unittest.TestCase):
    def test_build_mismatch_marks_record_layout_unverified(self):
        header = {"build_mismatch": True}
        record = {"kind": "observation", "data": {"value": 7}}
        result = memory.layout_record(header, record)
        self.assertIs(True, result["layout_unverified"])
        self.assertEqual(record["data"], result["data"])
        self.assertNotIn("layout_unverified", record)

    def test_matching_build_does_not_add_layout_unverified(self):
        header = {"build_mismatch": False}
        result = memory.layout_record(header, {"kind": "observation", "data": {}})
        self.assertNotIn("layout_unverified", result)

    def test_missing_build_mismatch_does_not_add_layout_unverified(self):
        result = memory.layout_record({}, {"kind": "observation", "data": {}})
        self.assertNotIn("layout_unverified", result)

    def test_fields_form_builds_a_record(self):
        header = {"build_mismatch": True}
        result = memory.layout_record(header, kind="observation", data={"value": 1})
        self.assertEqual("observation", result["kind"])
        self.assertEqual({"value": 1}, result["data"])
        self.assertIs(True, result["layout_unverified"])


if __name__ == "__main__":
    unittest.main()