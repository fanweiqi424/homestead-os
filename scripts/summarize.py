#!/usr/bin/env python3
"""Summarize sanitized same-image QEMU timing reports without exposing inventories."""
import argparse
import json
from pathlib import Path
from statistics import median

from homestead import FIRST_GMP, forge_measurements, parse_benchmark


def describe(values):
    return dict(n=len(values), median=median(values), minimum=min(values), maximum=max(values))


def forge_summary(rows):
    """Pair each broker wall time with its own child execution interval."""
    if len({(r["revision"], r["acceleration"], r["measurements"].get("binary_sha256"),
             "grouped" in r["measurements"]) for r in rows}) != 1:
        raise ValueError("Forge reports require one build and accelerator")
    historical = rows[0]["measurements"].get("binary_sha256") == FIRST_GMP
    samples = [forge_measurements(r["measurements"], historical=historical) for r in rows]
    total = [t for m in samples for t in m["total_ns"]]
    direct = [t for m in samples for t in m["direct_ns"]]
    batches = [t for m in samples for t in m["benchmark"]["samples_ns"]]
    result = dict(revision=rows[0]["revision"], acceleration=rows[0]["acceleration"],
                boots=len(rows), calls=len(total), batch_calls=len(batches)*256,
                broker_ns=describe(total), child_ns=describe(direct),
                overhead_ns=describe([a-b for a,b in zip(total,direct)]),
                peak_bytes=describe([v for m in samples for v in m["peaks"]]),
                batch_ns=describe(batches), cancel_us=describe([m["cancel_us"] for m in samples]),
                qualification_results_per_second=describe([256e9 / t for t in batches]),
                single_results_per_second=describe([len(m["total_ns"]) * 1e9 / sum(m["total_ns"])
                                                    for m in samples]))
    if "grouped" in samples[0]:
        groups = [m["grouped"] for m in samples]
        result.update(ungrouped_ns=describe([sum(m["total_ns"]) for m in samples]),
                      grouped_ns=describe([g["total_ns"] for g in groups]),
                      grouped_child_ns=describe([g["direct_ns"] for g in groups]),
                      grouped_overhead_ns=describe([g["total_ns"] - g["direct_ns"] for g in groups]),
                      grouped_ns_per_result=describe([g["total_ns"] / g["count"] for g in groups]),
                      grouped_results_per_second=describe([g["count"] * 1e9 / g["total_ns"] for g in groups]),
                      grouped_peak_bytes=describe([g["peak_bytes"] for g in groups]),
                      wall_ratio=describe([sum(m["total_ns"])/m["grouped"]["total_ns"] for m in samples]))
    return result


def summary(directory):
    rows = [json.loads(p.read_text()) for p in sorted(directory.glob("report*.json"))]
    if rows and all(r.get("suite") == "forge" and r.get("passed") is True for r in rows):
        return forge_summary(rows)
    if not rows or len({(r["revision"], r["acceleration"], r["native"]) for r in rows}) != 1:
        raise ValueError("Supply one directory with reports for one build and accelerator")
    for row in rows:
        if not row["native"]:
            row["diagnostics_us"] = row["default_us"]
        parse_benchmark("HOMESTEAD_BENCH " + json.dumps(row) + "\nPower down", 0)
    result = {"revision": rows[0]["revision"], "acceleration": rows[0]["acceleration"],
              "native": rows[0]["native"], "boots": len(rows)}
    optional = ("manager_bytes", "first_boot_cpu_ns", "first_boot_peak_bytes", "running_services",
                "homestead_bytes", "capabilities_us")
    if all("sample_ticks" in r for r in rows):
        result["sample_ticks"] = sum(r["sample_ticks"] for r in rows)
        result["busy_ticks"] = sum(r["busy_ticks"] for r in rows)
    for key in ("collector_bytes", "multi_user_us", "idle_used_kib", "idle_busy_pct",
                "root_used_kib", "default_us", "no_tools_us", "diagnostics_us", *optional):
        if key in optional and not all(key in row for row in rows):
            continue
        if key in optional and key != "capabilities_us" and not all(type(row[key]) is int and row[key] > 0 for row in rows):
            continue
        values = [sample for row in rows for sample in (row[key] if isinstance(row[key], list) else [row[key]])]
        result[key] = describe(values)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, nargs="+")
    args = parser.parse_args()
    for directory in args.directory:
        print(json.dumps(summary(directory)))
