"""Measure a Windows executable, including CPU time and memory at process exit."""
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import subprocess
import sys
import time


class Memory(c.Structure):
    _fields_ = [("size", w.DWORD), ("faults", w.DWORD)] + [
        (name, c.c_size_t) for name in (
            "peak_working", "working", "peak_paged", "paged", "peak_nonpaged",
            "nonpaged", "private", "peak_private",
        )
    ]


def measure(exe, args, cwd):
    kernel = c.WinDLL("kernel32", use_last_error=True)
    psapi = c.WinDLL("psapi", use_last_error=True)
    env = dict(os.environ, PATH="")
    for name in ("NODE_OPTIONS", "NODE_PATH", "JS_RUST_TRACE_PHASES", "JS_RUST_TRACE_THROW"):
        env.pop(name, None)
    start = time.perf_counter_ns()
    with subprocess.Popen(
        [str(exe), *args], cwd=cwd, env=env, stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    ) as child:
        try:
            out, err = child.communicate(timeout=60)
        except subprocess.TimeoutExpired:
            child.kill()
            child.communicate()
            raise
        wall = (time.perf_counter_ns() - start) / 1e6
        # CPython keeps the process handle open through the Popen context.
        handle = w.HANDLE(int(child._handle))
        counters = Memory()
        counters.size = c.sizeof(counters)
        if not psapi.GetProcessMemoryInfo(handle, c.byref(counters), counters.size):
            raise c.WinError(c.get_last_error())
        created, exited, system, user = [c.c_ulonglong() for _ in range(4)]
        if not kernel.GetProcessTimes(handle, c.byref(created), c.byref(exited),
                                      c.byref(system), c.byref(user)):
            raise c.WinError(c.get_last_error())
        if child.returncode or err or counters.peak_working == 0:
            raise RuntimeError((child.returncode, err[:800], counters.peak_working))
        return dict(
            wallMs=round(wall, 2), userMs=round(user.value / 10000, 3),
            kernelMs=round(system.value / 10000, 3),
            cpuMs=round((system.value + user.value) / 10000, 3),
            peakWorkingBytes=counters.peak_working, peakCommitBytes=counters.peak_private,
            stdout=out.decode("utf-8"),
        )


if __name__ == "__main__":
    exe, cwd, *args = sys.argv[1:]
    print(json.dumps(measure(Path(exe).resolve(), args, cwd)))
