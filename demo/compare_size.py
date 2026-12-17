"""Account for the on-disk bytes in verified Windows demo builds."""
import argparse
import hashlib
import json
from pathlib import Path
import struct


def inspect_exe(path, expected):
    data = path.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    if digest != expected["sha256"] or len(data) != expected["bytes"]:
        raise ValueError(f"Executable differs from results.json in {path}")
    pe, = struct.unpack_from("<I", data, 60)
    if data[:2] != b"MZ" or data[pe:pe + 4] != b"PE\0\0":
        raise ValueError(f"Expected a Windows executable in {path}")
    count, optional_size = struct.unpack_from("<H12xH", data, pe + 6)
    table = pe + 24 + optional_size
    sections = {}
    end = 0
    for index in range(count):
        # SizeOfRawData includes alignment padding. VirtualSize describes memory.
        raw_name, size, offset = struct.unpack_from("<8s8xII", data, table + index * 40)
        name = raw_name.rstrip(b"\0").decode("ascii")
        if size:
            if offset < end or offset + size > len(data):
                raise ValueError(f"Invalid section layout in {path}")
            end = offset + size
        sections[name] = sections.get(name, 0) + size
    return {
        "sha256": digest, "bytes": len(data), "sectionBytes": sections,
        "outsideSectionsBytes": len(data) - sum(sections.values()),
    }


def compare(directories):
    report = {"builds": []}
    for directory in directories:
        meta = json.loads((directory / "results.json").read_text(encoding="utf8"))
        for key in ("platform", "sources", "lockSha256", "versions"):
            if report.setdefault(key, meta[key]) != meta[key]:
                raise ValueError(f"Cannot compare different {key} in {directory}")
        report["builds"].append({
            "measuredAt": meta["measuredAt"], "compilerSha256": meta["compilerSha256"],
            "generatedRustBytes": (directory / "rust.rs").stat().st_size,
            "outputs": {
                name: inspect_exe(directory / (name + ".exe"), meta["outputs"][name])
                for name in ("node", "bun", "rust")
            },
        })
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directories", type=Path, nargs="+")
    print(json.dumps(compare(parser.parse_args().directories), indent=2))
