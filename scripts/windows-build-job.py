"""Constrain the entire build tree, including rustc and linker children."""

import ctypes as c
from ctypes import wintypes as w
import os
import re
import subprocess
import sys


class BasicLimits(c.Structure):
    _fields_ = [
        ("process_time", c.c_longlong), ("job_time", c.c_longlong),
        ("flags", w.DWORD), ("min_working_set", c.c_size_t),
        ("max_working_set", c.c_size_t), ("processes", w.DWORD),
        ("affinity", c.c_size_t), ("priority", w.DWORD), ("scheduling", w.DWORD),
    ]


class ExtendedLimits(c.Structure):
    _fields_ = [
        ("limits", BasicLimits), ("io", c.c_ulonglong * 6),
        ("process_limit", c.c_size_t), ("job_limit", c.c_size_t),
        ("process_peak", c.c_size_t), ("job_peak", c.c_size_t),
    ]


def memory_limit(value):
    match = re.fullmatch(r"([1-9][0-9]*)([KMGT]?)", value, re.IGNORECASE)
    if not match:
        raise ValueError("JS_RUST_LIMIT_MEMORY must be positive bytes or a size like 3G")
    size = int(match[1]) << (10 * " KMGT".index(match[2].upper()))
    if size > c.c_size_t(-1).value:
        raise ValueError("JS_RUST_LIMIT_MEMORY exceeds the address space")
    return size


def check(result):
    if not result:
        raise c.WinError(c.get_last_error())


def run(command):
    kernel = c.WinDLL("kernel32", use_last_error=True)
    kernel.CreateJobObjectW.restype = w.HANDLE
    info = ExtendedLimits()
    info.limits.flags = 0x200 | 0x2000  # JOB_MEMORY and KILL_ON_JOB_CLOSE
    info.job_limit = memory_limit(os.environ.get("JS_RUST_LIMIT_MEMORY", "3G"))
    job = w.HANDLE(kernel.CreateJobObjectW(None, None))
    check(job)
    try:
        check(kernel.SetInformationJobObject(job, 9, c.byref(info), c.sizeof(info)))
        # The bootstrap cannot spawn the command before job assignment.
        # Build commands run without interactive input. All arguments stay
        # separate and only the gate byte travels through the pipe.
        with subprocess.Popen(
            [sys.executable, "-I", __file__, "--child", *command],
            stdin=subprocess.PIPE,
        ) as child:
            check(kernel.AssignProcessToJobObject(job, w.HANDLE(child._handle)))
            child.communicate(b"1")
            check(kernel.QueryInformationJobObject(job, 9, c.byref(info), c.sizeof(info), None))
            print(
                f"js-rust Windows job peak {info.job_peak / 2**20:.1f} MiB"
                f" / {info.job_limit / 2**20:.1f} MiB",
                file=sys.stderr,
            )
            return child.returncode
    finally:
        kernel.CloseHandle(job)


if __name__ == "__main__":
    try:
        if sys.argv[1:2] == ["--child"]:
            if sys.stdin.buffer.read(1) != b"1":
                sys.exit(1)
            sys.exit(subprocess.call(sys.argv[2:], stdin=subprocess.DEVNULL))
        if sys.argv[1:2] != ["--run"] or len(sys.argv) < 3:
            raise ValueError("expected --run followed by a build command")
        sys.exit(run(sys.argv[2:]))
    except (ValueError, OSError) as error:
        print(f"js-rust Windows job failed: {error}", file=sys.stderr)
        sys.exit(1)
