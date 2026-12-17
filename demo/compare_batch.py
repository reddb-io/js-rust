"""Compare repeated orders in a single warm process per executable and round."""
import argparse
import ctypes
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time

from measure import measure


HERE = Path(__file__).resolve().parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def host_cpu_ticks():
    idle, kernel, user = [ctypes.c_ulonglong() for _ in range(3)]
    if not ctypes.WinDLL("kernel32", use_last_error=True).GetSystemTimes(
        ctypes.byref(idle), ctypes.byref(kernel), ctypes.byref(user)
    ):
        raise ctypes.WinError(ctypes.get_last_error())
    return idle.value, kernel.value + user.value


def busy_percent(start, end):
    idle, total = (b - a for a, b in zip(start, end))
    if total <= 0:
        raise ValueError("Host CPU counters did not advance")
    return round(100 * (1 - idle / total), 2)


def wait_for_idle(limit, timeout=120):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        start = host_cpu_ticks()
        time.sleep(2)
        if busy_percent(start, host_cpu_ticks()) <= limit:
            return
    raise TimeoutError(f"Host CPU load stayed above {limit}% for {timeout} seconds")


def expected(count):
    rows = []
    for i in range(count):
        order = 100 + i
        total = order + 8
        size = 2 if total < 128 else 3
        rows.append(
            f"200 {order}|pt-BR|&lt;red db&gt;|{total}|2024-02-29|3600000|application/json|"
            f"{size}B|true|/orders/{order}|receipt%20{order}.json|receipt\\.json|utf-8|json|json|"
            f"Accept, Cookie|{size - 1}|true|true|OK|orders 12\n"
        )
    return "".join(rows)


def compare(directory, before, count, rounds, oracle, start_below=None):
    original = json.loads((directory / "results.json").read_text(encoding="utf8"))
    oracle_version = subprocess.check_output([oracle, "--version"], text=True).strip()
    if oracle_version != original["reference"]:
        raise ValueError("Node source oracle version differs from the build")
    sources = {name: digest(HERE / name) for name in ("index.mjs", "order.cjs")}
    lock = digest(HERE / "package-lock.json")
    if original["sources"] != sources or original["lockSha256"] != lock:
        raise ValueError("Changed benchmark inputs")
    argv = ["--batch", str(count)]
    reference = subprocess.run(
        [oracle, str(HERE / "index.mjs"), *argv], check=True, capture_output=True, timeout=90
    )
    receipts = expected(count)
    if reference.stderr or reference.stdout.decode().split("\n", 2)[2] != receipts:
        raise ValueError("Unexpected Node source output")
    report = {
        "measuredAt": datetime.now(timezone.utc).isoformat(),
        "platform": original["platform"], "versions": original["versions"],
        "compilerSha256": original["compilerSha256"],
        "sourceBuild": original["measuredAt"], "sources": sources, "lockSha256": lock,
        "warmup": 20, "orders": count, "rounds": rounds,
        "receiptsSha256": hashlib.sha256(receipts.encode()).hexdigest(), "outputs": {},
    }
    lanes = {"node": directory, "bun": directory, "rust": directory}
    if before:
        lanes["baseline"] = before
        previous = json.loads((before / "results.json").read_text(encoding="utf8"))
        report["baselineCompilerSha256"] = previous["compilerSha256"]
        report["baselineBuild"] = previous["measuredAt"]
    with tempfile.TemporaryDirectory(prefix="orders-batch-") as temp:
        cwd = Path(temp) / "empty"
        cwd.mkdir()
        copies = {}
        for name, base in lanes.items():
            lane = "rust" if name == "baseline" else name
            meta = json.loads((base / "results.json").read_text(encoding="utf8"))
            exe = Path(temp) / name / "program.exe"
            exe.parent.mkdir()
            shutil.copyfile(base / (lane + ".exe"), exe)
            sha = digest(exe)
            if (meta["platform"] != original["platform"]
                    or meta["sources"] != sources or meta["lockSha256"] != lock
                    or sha != meta["outputs"][lane]["sha256"]):
                raise ValueError(f"Input or executable mismatch for {name}")
            report["outputs"][name] = {
                "sha256": sha, "bytes": exe.stat().st_size, "samples": [],
            }
            copies[name] = exe
        if start_below is not None:
            wait_for_idle(start_below)
            report["startBelowPercent"] = start_below
        report["roundBusyPercent"] = []
        start = previous = host_cpu_ticks()
        for i in range(rounds):
            order = list(copies)
            for name in order[i % len(order):] + order[:i % len(order)]:
                sample = measure(copies[name], argv, cwd, batch=True)
                if sample.pop("stdout") != receipts:
                    raise ValueError(f"Receipt mismatch for {name}, round {i + 1}")
                if (not all(math.isfinite(x) and x >= 0 for x in sample.values())
                        or min(sample["batchMs"], sample["authMs"], sample["routeMs"],
                               sample["peakWorkingBytes"], sample["processWallMs"]) <= 0
                        or sample["authMs"] + sample["routeMs"] > sample["batchMs"] + 0.001):
                    raise ValueError(f"Invalid timing for {name}: {sample}")
                report["outputs"][name]["samples"].append(sample)
            current = host_cpu_ticks()
            report["roundBusyPercent"].append(busy_percent(previous, current))
            previous = current
        report["hostBusyPercent"] = busy_percent(start, previous)
    for row in report["outputs"].values():
        samples = row["samples"]
        row["medianMsPerOrder"] = {
            key: statistics.median(s[key] for s in samples) / count
            for key in ["batchMs", "authMs", "routeMs"]
        }
        row["medianProcessCpuMs"] = statistics.median(s["processCpuMs"] for s in samples)
        row["corePercent"] = (100 * sum(s["processCpuMs"] for s in samples)
                              / sum(s["processWallMs"] for s in samples))
        row["maxWorkingBytes"] = max(s["peakWorkingBytes"] for s in samples)
        row["ordersPerSecond"] = 1000 / row["medianMsPerOrder"]["batchMs"]
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("--before", type=Path)
    parser.add_argument("--orders", type=int, default=500)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--start-below", type=float, help="Wait up to 120s for host CPU usage at or below this percent")
    args = parser.parse_args()
    if args.start_below is not None and not 0 < args.start_below <= 100:
        parser.error("Expected --start-below in (0, 100]")
    if not 1 <= args.orders <= 10000 or args.rounds < 1:
        parser.error("Expected 1 to 10000 orders and at least one round")
    print(json.dumps(compare(args.directory, args.before, args.orders, args.rounds,
                             os.environ.get("JS_RUST_NODE_ORACLE", "node"), args.start_below), indent=2))
