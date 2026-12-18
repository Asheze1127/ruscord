"""Read-only process accounting via macOS libproc or Windows PSAPI, Python 3.10+."""

import ctypes as c
import os
import sys
from dataclasses import dataclass


@dataclass(frozen=True)
class Process:
    start: int
    cpu: float  # user + system seconds
    memory: int  # macOS physical footprint / Windows private working set
    secondary: int  # macOS RSS / Windows private bytes


def descendants(root, entries):
    children = {}
    for pid, parent in entries:
        children.setdefault(parent, set()).add(pid)
    seen, todo = set(), {root}
    while todo:
        current = todo.pop()
        seen.add(current)
        todo.update(children.get(current, set()) - seen)
    return seen


def function(lib, name, result, *arguments):
    fn = getattr(lib, name)
    fn.argtypes = arguments
    fn.restype = result
    return fn


class Usage(c.Structure):
    # SDK sys/resource.h, rusage_info_v0
    _fields_ = [("uuid", c.c_uint8 * 16)] + [
        (field, c.c_uint64)
        for field in (
            "user",
            "system",
            "idle_wakeups",
            "interrupts",
            "pageins",
            "wired",
            "resident",
            "footprint",
            "start",
            "exit",
        )
    ]


class Mac:
    sizes = ["physical_footprint", "rss"]

    def __init__(self):
        lib = c.CDLL("/usr/lib/libSystem.B.dylib", use_errno=True)
        self.usage = function(lib, "proc_pid_rusage", c.c_int, c.c_int, c.c_int, c.POINTER(Usage))
        self.list_pids = function(
            lib, "proc_listpids", c.c_int, c.c_uint32, c.c_uint32, c.POINTER(c.c_int), c.c_int
        )
        timebase = (c.c_uint32 * 2)()
        if function(lib, "mach_timebase_info", c.c_int, c.POINTER(c.c_uint32))(timebase):
            raise OSError("mach_timebase_info failed")
        self.seconds_per_tick = timebase[0] / timebase[1] / 1e9

    def process(self, pid):
        usage = Usage()
        if self.usage(pid, 0, c.byref(usage)):
            raise OSError(c.get_errno(), os.strerror(c.get_errno()))
        if usage.exit:
            raise ProcessLookupError(pid)
        cpu = (usage.user + usage.system) * self.seconds_per_tick
        return Process(usage.start, cpu, usage.footprint, usage.resident)

    def tree(self, root):
        result, pending = {}, {root}
        buffer = (c.c_int * 1024)()
        while pending:
            pid = pending.pop()
            result[pid] = self.process(pid)
            # libproc.h returns bytes, PROC_PPID_ONLY is defined in sys/proc_info.h.
            c.set_errno(0)
            count = self.list_pids(6, pid, buffer, c.sizeof(buffer))
            if count < 0 or (not count and c.get_errno()):
                raise OSError(c.get_errno(), os.strerror(c.get_errno()))
            if count >= c.sizeof(buffer) or count % c.sizeof(c.c_int):
                raise OSError("invalid or truncated child PID list")
            pending.update(set(buffer[: count // c.sizeof(c.c_int)]) - result.keys() - {0})
        return result


class Entry(c.Structure):
    # PROCESSENTRY32W
    _fields_ = [
        ("size", c.c_uint32),
        ("usage", c.c_uint32),
        ("pid", c.c_uint32),
        ("heap", c.c_size_t),
        ("module", c.c_uint32),
        ("threads", c.c_uint32),
        ("parent", c.c_uint32),
        ("priority", c.c_int32),
        ("flags", c.c_uint32),
        ("file", c.c_uint16 * 260),
    ]


class Memory(c.Structure):
    # PROCESS_MEMORY_COUNTERS_EX2
    _fields_ = (
        [("size", c.c_uint32), ("faults", c.c_uint32)]
        + [
            (field, c.c_size_t)
            for field in (
                "peak_ws",
                "ws",
                "peak_paged",
                "paged",
                "peak_nonpaged",
                "nonpaged",
                "pagefile",
                "peak_pagefile",
                "private_bytes",
                "private_ws",
            )
        ]
        + [("shared_commit", c.c_uint64)]
    )


class Windows:
    sizes = ["private_working_set", "private_bytes"]

    def __init__(self):
        lib = c.WinDLL("kernel32", use_last_error=True)
        handle, dword, ok = c.c_void_p, c.c_uint32, c.c_int
        self.close = function(lib, "CloseHandle", ok, handle)
        self.snapshot = function(lib, "CreateToolhelp32Snapshot", handle, dword, dword)
        self.first = function(lib, "Process32FirstW", ok, handle, c.POINTER(Entry))
        self.next = function(lib, "Process32NextW", ok, handle, c.POINTER(Entry))
        self.open = function(lib, "OpenProcess", handle, dword, ok, dword)
        # FILETIME consists of little-endian low/high DWORDs, no padding.
        self.times = function(lib, "GetProcessTimes", ok, handle, *([c.POINTER(c.c_uint64)] * 4))
        self.memory = function(lib, "K32GetProcessMemoryInfo", ok, handle, c.POINTER(Memory), dword)

    def process(self, pid):
        handle = self.open(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
        if not handle:
            raise c.WinError(c.get_last_error())
        try:
            created, exited, kernel, user = (c.c_uint64() for _ in range(4))
            if not self.times(handle, created, exited, kernel, user):
                raise c.WinError(c.get_last_error())
            # Sentinel prevents older OSes returning EX instead of EX2 going unnoticed.
            mem = Memory(size=c.sizeof(Memory), private_ws=c.c_size_t(-1).value)
            if not self.memory(handle, c.byref(mem), mem.size):
                raise c.WinError(c.get_last_error())
            if mem.size < c.sizeof(mem) or mem.private_ws == c.c_size_t(-1).value:
                raise OSError("PROCESS_MEMORY_COUNTERS_EX2 unavailable")
            cpu = (kernel.value + user.value) / 1e7
            return Process(created.value, cpu, mem.private_ws, mem.private_bytes)
        finally:
            self.close(handle)

    def tree(self, root):
        snapshot = self.snapshot(2, 0)  # TH32CS_SNAPPROCESS
        if snapshot == c.c_void_p(-1).value:
            raise c.WinError(c.get_last_error())
        entries = []
        try:
            entry = Entry(size=c.sizeof(Entry))
            if not self.first(snapshot, entry):
                raise c.WinError(c.get_last_error())
            while True:
                entries.append((entry.pid, entry.parent))
                if not self.next(snapshot, entry):
                    if c.get_last_error() != 18:  # ERROR_NO_MORE_FILES
                        raise c.WinError(c.get_last_error())
                    break
        finally:
            self.close(snapshot)
        return {pid: self.process(pid) for pid in descendants(root, entries)}


def reader():
    if c.sizeof(c.c_void_p) != 8:
        raise OSError("64-bit Python required")
    if sys.platform == "darwin":
        return Mac()
    if sys.platform == "win32":
        return Windows()
    raise OSError("requires macOS or Windows")
