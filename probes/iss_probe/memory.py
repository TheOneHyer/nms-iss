"""Safe, read-only process-memory helpers for probes.

Every read is guarded by ``VirtualQuery`` so a stale pointer or a bad layout
produces a failure value instead of an access violation. The module uses only
the standard library and ``ctypes``; it exposes no operation that writes
memory, changes protection, or calls a game function.
"""

from dataclasses import dataclass
import ctypes


MEM_COMMIT = 0x1000
PAGE_NOACCESS = 0x01
PAGE_GUARD = 0x100
PAGE_READWRITE = 0x04
PAGE_EXECUTE_READ = 0x20

_PROTECT_MASK = 0xFF


class MEMORY_BASIC_INFORMATION(ctypes.Structure):
    """The subset of the Win32 structure returned by ``VirtualQuery``."""

    _fields_ = [
        ("BaseAddress", ctypes.c_void_p),
        ("AllocationBase", ctypes.c_void_p),
        ("AllocationProtect", ctypes.c_ulong),
        ("PartitionId", ctypes.c_ushort),
        ("RegionSize", ctypes.c_size_t),
        ("State", ctypes.c_ulong),
        ("Protect", ctypes.c_ulong),
        ("Type", ctypes.c_ulong),
    ]


@dataclass(frozen=True)
class ReadFailure:
    """A refused read: the requested range was not safe to dereference."""

    addr: int
    size: int
    reason: str = "unreadable"


if hasattr(ctypes, "WinDLL"):
    _kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    _virtual_query_proc = _kernel32.VirtualQuery
    _virtual_query_proc.argtypes = [
        ctypes.c_void_p,
        ctypes.POINTER(MEMORY_BASIC_INFORMATION),
        ctypes.c_size_t,
    ]
    _virtual_query_proc.restype = ctypes.c_size_t
else:  # pragma: no cover - the probe suite runs on Windows
    _virtual_query_proc = None


def virtual_query(addr):
    """Return the ``VirtualQuery`` region containing *addr*, or ``None``."""
    if _virtual_query_proc is None:
        return None

    info = MEMORY_BASIC_INFORMATION()
    result = _virtual_query_proc(
        ctypes.c_void_p(addr), ctypes.byref(info), ctypes.sizeof(info)
    )
    if result == 0:
        return None
    return info


def _protection_is_readable(protect):
    if protect == 0:
        return False
    if protect & PAGE_GUARD:
        return False
    return (protect & _PROTECT_MASK) != PAGE_NOACCESS


def readable(addr, size, query=virtual_query):
    """Return true only when every page of ``[addr, addr + size)`` is readable.

    ``query`` defaults to :func:`virtual_query` and is injectable so tests can
    describe a synthetic region map. Regions can be larger or smaller than the
    requested range; the walk stops only after the whole range is covered.
    """
    if not isinstance(addr, int) or not isinstance(size, int):
        return False
    if addr < 0 or size < 0:
        return False
    if size == 0:
        return True

    end = addr + size
    cursor = addr

    while cursor < end:
        region = query(cursor)
        if region is None:
            return False

        try:
            base = int(region.BaseAddress)
            region_size = int(region.RegionSize)
            state = int(region.State)
            protect = int(region.Protect)
        except (AttributeError, TypeError, ValueError):
            return False

        # VirtualQuery returns the region containing the queried address. A
        # synthetic query that starts above the cursor would leave a gap.
        if base > cursor:
            return False
        region_end = base + region_size
        if region_end <= cursor:
            return False

        if state != MEM_COMMIT:
            return False
        if not _protection_is_readable(protect):
            return False

        cursor = region_end

    return True


def read_bytes(addr, size, query=virtual_query, reader=None):
    """Read *size* bytes from *addr*, or return a :class:`ReadFailure`.

    ``reader`` defaults to ``ctypes.string_at`` and is resolved at call time.
    The reader is never called when the range is not readable.
    """
    if not isinstance(size, int):
        return ReadFailure(addr, size, "invalid size")
    if size < 0:
        return ReadFailure(addr, size, "negative size")
    if size == 0:
        return b""
    if not readable(addr, size, query=query):
        return ReadFailure(addr, size)

    if reader is None:
        reader = ctypes.string_at

    try:
        return reader(addr, size)
    except OSError as exc:
        return ReadFailure(addr, size, "read failed: {0}".format(exc))


def _anomaly(reason, **details):
    data = {"reason": reason}
    data.update(details)
    return {"kind": "anomaly", "data": data}


def read_vector_len(begin, end, elem_size, bound):
    """Return the element count of a vector, or an anomaly record.

    The byte length must be non-negative, a multiple of *elem_size*, and the
    resulting element count must not exceed *bound*.
    """
    byte_length = end - begin
    common = {
        "begin": begin,
        "end": end,
        "elem_size": elem_size,
        "bound": bound,
    }

    if byte_length < 0:
        return _anomaly("negative length", byte_length=byte_length, **common)
    if elem_size <= 0:
        return _anomaly("non-positive element size", **common)
    if byte_length % elem_size != 0:
        return _anomaly(
            "length is not a multiple of element size",
            byte_length=byte_length,
            **common
        )

    length = byte_length // elem_size
    if length > bound:
        return _anomaly("length above bound", length=length, **common)
    return length


def layout_record(header, record=None, **fields):
    """Return a copy of *record* marked layout-unverified on Build_Mismatch.

    The session header is the first Session_Log record. During a mismatch an
    ``nmspy`` layout may not match the running game, so records read through
    that layout carry ``"layout_unverified": true`` for the probe checker.
    """
    result = dict(record) if record is not None else {}
    result.update(fields)

    if header.get("build_mismatch", False):
        result["layout_unverified"] = True
    return result