"""Replay an archived receipt with two native builds in rotating order."""
import hashlib
import json
from pathlib import Path
import shutil
import statistics
import sys
import tempfile

from measure import measure


def compare(original, candidate, reference_file):
    reference = json.loads(reference_file.read_text(encoding="utf-8"))
    receipt = next(item for item in reference["references"] if item["args"] == ["123"])
    expected = receipt["stdout"]
    report = {"reference": receipt, "directDependencies": reference["directDependencies"]}
    with tempfile.TemporaryDirectory(prefix="orders-pair-") as temp:
        cwd = Path(temp) / "empty"
        cwd.mkdir()
        copies = {}
        for lane, source in [("before", original), ("after", candidate)]:
            target = Path(temp) / lane / "program.exe"
            target.parent.mkdir()
            shutil.copyfile(source, target)
            digest = hashlib.sha256(target.read_bytes()).hexdigest()
            if lane == "before" and digest != reference["outputs"]["rust"]["sha256"]:
                raise ValueError("Baseline executable does not match the archived report")
            report[lane] = {"sha256": digest, "bytes": target.stat().st_size, "samples": []}
            copies[lane] = target
        for i in range(11):
            for lane in (list(copies) if i % 2 == 0 else list(reversed(copies))):
                sample = measure(copies[lane], receipt["args"], cwd)
                if sample.pop("stdout") != expected:
                    raise ValueError(f"Unexpected output from {lane}")
                if i:
                    report[lane]["samples"].append(sample)
        for lane in copies:
            samples = report[lane]["samples"]
            report[lane]["medians"] = {
                k: statistics.median(row[k] for row in samples) for k in samples[0]
            }
            report[lane]["maxWorkingBytes"] = max(row["peakWorkingBytes"] for row in samples)
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    compare(*(Path(value) for value in sys.argv[1:]))
