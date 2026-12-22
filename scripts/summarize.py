#!/usr/bin/env python3
"""Summarize sanitized same-image QEMU timing reports without exposing inventories."""
import argparse
import json
from pathlib import Path
from statistics import median

from homestead import completed_reports, forge_measurements, parse_benchmark, qa_passed, read_report


def describe(values):
    return dict(n=len(values), median=median(values), minimum=min(values), maximum=max(values))


def qualification(rows):
    """The adapter repeats one operation per iteration but prints only the last value."""
    batches = [(m["benchmark"]["iterations"], ns) for m in rows for ns in m["benchmark"]["samples_ns"]]
    return dict(batch_calls=sum(count for count, _ in batches),
                batch_ns=describe([ns for _, ns in batches]),
                qualification_results_per_second=describe([count * 1e9 / ns for count, ns in batches]))


def grouped(rows):
    """Intervals for a complete ordered request, with no cross-workload ratios."""
    return dict(grouped_ns=describe([g["total_ns"] for g in rows]),
                grouped_child_ns=describe([g["direct_ns"] for g in rows]),
                grouped_overhead_ns=describe([g["total_ns"] - g["direct_ns"] for g in rows]),
                grouped_ns_per_result=describe([g["total_ns"] / g["count"] for g in rows]),
                grouped_results_per_second=describe([g["count"] * 1e9 / g["total_ns"] for g in rows]),
                grouped_peak_bytes=describe([g["peak_bytes"] for g in rows]))


def forge_summary(rows):
    """Pair each broker wall time with its own child execution interval."""
    if len({(r["revision"], r["acceleration"], r["measurements"].get("binary_sha256"),
             "grouped" in r["measurements"], "dot" in r["measurements"]) for r in rows}) != 1:
        raise ValueError("Forge reports require one build and accelerator")
    historical = "dot" not in rows[0]["measurements"]
    samples = [forge_measurements(r["measurements"], historical=historical) for r in rows]
    total = [t for m in samples for t in m["total_ns"]]
    direct = [t for m in samples for t in m["direct_ns"]]
    result = dict(revision=rows[0]["revision"], acceleration=rows[0]["acceleration"],
                boots=len(rows), calls=len(total), **qualification(samples),
                broker_ns=describe(total), child_ns=describe(direct),
                overhead_ns=describe([a-b for a,b in zip(total,direct)]),
                peak_bytes=describe([v for m in samples for v in m["peaks"]]),
                cancel_us=describe([m["cancel_us"] for m in samples]),
                single_results_per_second=describe([len(m["total_ns"]) * 1e9 / sum(m["total_ns"])
                                                    for m in samples]))
    if "grouped" in samples[0]:
        groups = [m["grouped"] for m in samples]
        result.update(grouped(groups))
        result.update(ungrouped_ns=describe([sum(m["total_ns"]) for m in samples]),
                      wall_ratio=describe([sum(m["total_ns"])/m["grouped"]["total_ns"] for m in samples]))
    if not historical:
        dots = [m["dot"] for m in samples]
        dot_groups = [d["grouped"] for d in dots]
        timing = grouped(dot_groups) | qualification(dots)
        result.update(dot_results=sum(g["count"] for g in dot_groups),
                      dot_results_per_second=timing.pop("grouped_results_per_second"),
                      dot_qualification_per_second=timing.pop("qualification_results_per_second"))
        result.update({"dot_" + k: v for k, v in timing.items()})
        # Differences are paired within a single request, never differences of medians.
        for name, outer, inner in [("broker", "total_ns", "service_ns"),
                                   ("service", "service_ns", "worker_ns"),
                                   ("worker", "worker_ns", "direct_ns")]:
            result[f"single_{name}_overhead_ns"] = describe(
                [a-b for m in samples for a,b in zip(m[outer], m[inner], strict=True)])
            for prefix, paired in [("", groups), ("dot_", dot_groups)]:
                result[f"{prefix}grouped_{name}_overhead_ns"] = describe([g[outer]-g[inner] for g in paired])
    return result


def summary(directory):
    marker = directory / "verified.json"
    if marker.exists() or marker.is_symlink():
        run = read_report(marker)
        rows = completed_reports(directory, run)
    else:
        # Only the original pre-profile inventory measurements predate run markers.
        rows = [read_report(p) for p in sorted(directory.glob("report*.json"))]
        if any("profile" in r or "suite" in r or "homestead_bytes" in r for r in rows):
            raise ValueError("Missing completed VM run marker")
        run = {"suite": "benchmark"}
    if run.get("suite") == "forge-compare":
        import forge_compare
        return dict(forge_compare.summary(rows, describe), images=run["images"])
    if run.get("suite") == "forge":
        for row in rows:
            checks, metrics = row.get("checks"), row.get("measurements")
            if (row.get("profile") != "core" or row.get("suite") != "forge"
                    or row.get("passed") is not True or row.get("error") is not None
                    or not isinstance(checks, dict) or not checks or not all(v is True for v in checks.values())
                    or not isinstance(metrics, dict) or ("dot" in metrics) != ("integer_oracle" in checks)
                    or ("dot" in metrics and not qa_passed(row, "forge"))):
                raise ValueError("Incomplete Forge checks")
        return dict(forge_summary(rows), images=run["images"])
    if run.get("suite") != "benchmark" or any("suite" in r for r in rows):
        raise ValueError("Expected a benchmark or Forge run")
    if not rows or len({(r["revision"], r["acceleration"], r["native"]) for r in rows}) != 1:
        raise ValueError("Supply one directory with reports for one build and accelerator")
    for row in rows:
        if not row["native"]:
            row["diagnostics_us"] = row["default_us"]
        parse_benchmark("HOMESTEAD_BENCH " + json.dumps(row) + "\nPower down", 0)
    result = {"revision": rows[0]["revision"], "acceleration": rows[0]["acceleration"],
              "native": rows[0]["native"], "boots": len(rows)}
    if "images" in run:
        result["images"] = run["images"]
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
