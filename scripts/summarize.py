#!/usr/bin/env python3
"""Summarize sanitized same-image QEMU benchmark reports without exposing inventories."""
import argparse
import json
from pathlib import Path
from statistics import median

from homestead import parse_benchmark


def summary(directory):
    rows = [json.loads(p.read_text()) for p in sorted(directory.glob("report*.json"))]
    if not rows or len({(r["revision"], r["acceleration"], r["native"]) for r in rows}) != 1:
        raise ValueError("Supply one directory with reports for one build and accelerator")
    for row in rows:
        if not row["native"]:
            row["diagnostics_us"] = row["default_us"]
        parse_benchmark("HOMESTEAD_BENCH " + json.dumps(row) + "\nPower down", 0)
    result = {"revision": rows[0]["revision"], "acceleration": rows[0]["acceleration"],
              "native": rows[0]["native"], "boots": len(rows)}
    optional = ("manager_bytes", "first_boot_cpu_ns", "first_boot_peak_bytes", "running_services")
    if all("sample_ticks" in r for r in rows):
        result["sample_ticks"] = sum(r["sample_ticks"] for r in rows)
        result["busy_ticks"] = sum(r["busy_ticks"] for r in rows)
    for key in ("collector_bytes", "multi_user_us", "idle_used_kib", "idle_busy_pct",
                "root_used_kib", "default_us", "no_tools_us", "diagnostics_us", *optional):
        if key in optional and not all(type(row.get(key)) is int and row[key] > 0 for row in rows):
            continue
        values = [sample for row in rows for sample in (row[key] if isinstance(row[key], list) else [row[key]])]
        result[key] = dict(n=len(values), median=median(values), minimum=min(values), maximum=max(values))
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, nargs="+")
    args = parser.parse_args()
    for directory in args.directory:
        print(json.dumps(summary(directory)))
