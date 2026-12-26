#!/usr/bin/env python3
"""Homestead development entry point. Native validation also uses host jsonschema."""
import argparse
import ctypes
import gzip
import hashlib
import io
import json
import math
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
PILOT_QA = json.loads((ROOT / "build/recipe.json").read_bytes())["pilot_qa"]
FORGE_RECIPES = json.loads((ROOT / "native/package/homestead-core/src/src/forge/recipe.json").read_bytes())["recipes"]
FORGE_QA = next(p for p in FORGE_RECIPES if p["tool"] == "forge_binomial")
DOT_QA = next(p for p in FORGE_RECIPES if p["tool"] == "forge_dot")
# Historical guest reports can be summarized, never admitted by parse_qa or export.
FIRST_GMP = "f4473ba95c66b4ccd93c124edf826933a7c1c9c629fcf737f0a4b0862a3825fa"


def unique_fields(items):
    fields = dict(items)
    if len(fields) != len(items):
        raise ValueError("Duplicate field in VM evidence")
    return fields


REPORT_JSON = json.JSONDecoder(object_pairs_hook=unique_fields)


def inputs(root=ROOT, tests=False, profile="core"):
    if profile not in ("core", "engineering"):
        raise ValueError("Unknown build profile")
    config = root / ("build/core_defconfig" if profile == "core" else "homestead_defconfig")
    files = [config, root / "build/recipe.json", root / "docs/knowledge/upstream-catalogue.json",
             root / "scripts/builder.py"]
    if tests or profile == "engineering":
        files.append(root / "scripts/guest_smoke.py")
    for directory in ("homestead-kernel", "homestead-overlay", "native"):
        files.extend(p for p in (root / directory).rglob("*") if not p.is_dir())
    if tests:
        files.extend([root / "homestead_defconfig", root / "build/core_defconfig"])
        files.extend(p for p in (root / "efi").rglob("*") if not p.is_dir())
        for pattern in ("tests/*.py", "tests/*.c", "tests/*.cpp", "scripts/*.py", "scripts/*.rs", "schemas/*.json", "reference/*.py"):
            files.extend(f for f in root.glob(pattern) if f not in files)
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        info = tarfile.TarInfo("build/profile")
        info.size = len(profile)
        tar.addfile(info, io.BytesIO(profile.encode()))
        for p in sorted(set(files)):
            if p.is_symlink() or not p.is_file():
                raise ValueError("Build inputs must be regular files")
            if (set(p.parts) & {"__pycache__", "vendor", "target", ".cargo"} or p.suffix == ".pyc"
                    or p.name == ".DS_Store"):
                continue
            local = p.relative_to(root)
            if (set(local.parts) & {"shadow", "gshadow", "passwd", "machine-id", ".config", "secrets",
                                    "credentials", ".git", ".ssh", ".aws", "trust.json"}
                    or p.suffix.lower() in {".key", ".pem", ".token", ".pfx", ".p12"} or p.name.startswith(".env")):
                raise ValueError("Private files cannot be staged")
            name = local.as_posix()
            if not tests:
                if p == config:
                    name = "homestead_defconfig"
                if profile == "core" and set(p.parts) & {"postgresql.service.d", "bmc-watchdog.service.d", "ipmidetectd.service.d"}:
                    continue
                if p.name in {"sdk.py", "cmake_local.py"}:
                    continue
            payload = p.read_bytes()
            info = tarfile.TarInfo(name)
            info.size = len(payload)
            info.mode = 0o755 if "/usr/bin/" in name else 0o644
            info.mtime = 0
            tar.addfile(info, io.BytesIO(payload))
    payload = data.getvalue()
    return hashlib.sha256(payload).hexdigest(), payload


def docker_command(args):
    return ["docker", "--context", args.docker_context] if args.docker_context else ["docker"]


def remote(args, action, revision=None, payload=None, run=None):
    command = docker_command(args) + ["exec", "-i", "-u", "builder", args.container,
               "python3", "-c", (ROOT / "scripts/builder.py").read_text(),
               action, "--workspace", args.workspace, "--profile", args.profile, "--recipe", (ROOT / "build/recipe.json").read_text()]
    if revision:
        command += ["--revision", revision]
    if action == "forge-source" and args.component:
        command += ["--component", args.component]
        if args.allow_download:
            command.append("--allow-download")
    if action == "sdk":
        command += ["--media-revision", hashlib.sha256(payload).hexdigest()]
        if args.with_forge:
            command.append("--with-forge")
    if args.key_id and action.startswith("trust-"):
        command += ["--key-id", args.key_id]
    if run:
        command += ["--run", run]
    result = subprocess.run(command, input=payload, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if result.returncode:
        # Builder diagnostics contain no configuration or raw build output.
        sys.stderr.buffer.write(result.stderr)
        raise RuntimeError(f"Builder {action} failed")
    return json.loads(result.stdout)


def validate_inventory(inventory):
    from jsonschema import Draft202012Validator
    schema = json.loads((ROOT / "schemas/hardware-inventory-v1.1.json").read_text())
    Draft202012Validator.check_schema(schema)
    error = next(Draft202012Validator(schema).iter_errors(inventory), None)
    if error:
        raise RuntimeError(f"Inventory schema mismatch at {error.json_path}")


def native_test(args):
    version = json.loads((ROOT / "build/recipe.json").read_text())["buildroot_version"]
    cmd = docker_command(args) + ["exec", "-i", "-u", "builder", args.container, "python3", "-c",
                                  (ROOT / "scripts/native_test.py").read_text(),
                                  f"{args.workspace}/buildroot-{version}", args.action]
    if args.action == "fmt":
        for directory in ["native", "scripts", "tests"]:
            for path in sorted((ROOT / directory).rglob("*.rs")):
                if set(path.parts) & {"target", "vendor"}:
                    continue
                if path.is_symlink():
                    raise ValueError("Unexpected linked Rust input")
                formatted = subprocess.check_output(cmd, input=path.read_bytes())
                if not formatted.strip():
                    raise RuntimeError("Empty rustfmt output")
                if formatted != path.read_bytes():
                    path.write_bytes(formatted)
                    print("Formatted", path.relative_to(ROOT))
        return
    run = subprocess.run(cmd, input=inputs(tests=True)[1], stdout=subprocess.PIPE)
    if run.returncode:
        raise RuntimeError(f"Native {args.action} failed ({run.returncode})")
    sample = run.stdout
    if args.action == "forge-compare":
        return sample
    if args.action in {"sdk-test", "forge-test"}:
        print(sample.decode().strip())
        return
    if args.action == "lock":
        if not sample.startswith(b"# This file is automatically @generated by Cargo."):
            raise RuntimeError("Invalid Cargo lock output")
        (ROOT / "native/package/homestead-core/src/Cargo.lock").write_bytes(sample)
        return
    validate_inventory(json.loads(sample))
    print("Native tests, C++ ASan/UBSan and fixture schema validation passed")


def qemu_command(directory, accel, sdk=False, cycle=0, suite=None, encrypted=False):
    if encrypted and not cycle:
        raise ValueError("Workspace recovery requires the disposable boot cycle")
    cmd = ["qemu-system-x86_64", "-M", "pc", "-accel", accel,
            "-cpu", "host" if accel in {"hvf", "kvm"} else "max", "-smp", "4", "-m", "4096",
            "-kernel", str(directory / "bzImage"),
            "-drive", f"file={directory / 'rootfs.ext2'},if=virtio,format=raw,snapshot=on",
            "-append", "rootwait root=/dev/vda console=ttyS0 homestead.profile=offline-vm homestead.test=1",
            "-nic", "none", "-nographic", "-monitor", "none", "-no-reboot"]
    if suite:
        if suite not in QA_CHECKS or cycle or sdk:
            raise ValueError("Invalid isolated test suite")
        cmd[cmd.index("-append") + 1] += " homestead.suite=" + suite
    if cycle:
        if cycle not in (1, 2, 3) or sdk:
            raise ValueError("Invalid recovery cycle")
        cmd[cmd.index("-drive") + 1] = f"file={directory / 'cycle.qcow2'},if=virtio,format=qcow2"
        cmd[cmd.index("-append") + 1] += f" homestead.cycle={cycle}"
        if encrypted:
            cmd[cmd.index("-append") + 1] += " homestead.encrypted-cycle=1"
        if cycle == 3:
            cmd[cmd.index("-append") + 1] += " homestead.recovery=safe"
    if sdk or suite == "forge":
        if sdk:
            cmd[cmd.index("-append") + 1] += " homestead.sdk=1"
        cmd.extend(["-drive", f"file={directory / 'native-sdk.ext2'},if=virtio,format=raw,readonly=on"])
    return cmd


def sparse_export(reader, destination):
    checksum = hashlib.sha256()
    zero = bytes(1024 * 1024)
    size = 0
    with open(destination, "xb") as output:
        while chunk := reader.read(len(zero)):
            checksum.update(chunk)
            size += len(chunk)
            if chunk == zero[:len(chunk)]:
                output.seek(len(chunk), 1)
            else:
                output.write(chunk)
        output.truncate(size)
    return checksum.hexdigest()


EXPECTED_SMOKE_CHECKS = frozenset(['offline_profile', 'test_profile', 'multi_user', 'zero_failed_services', 'postgresql', 'import_numpy', 'import_scipy', 'import_sympy', 'import_fastapi', 'import_pydantic', 'import_cryptography', 'import_psutil', 'import_argon2', 'numerical_solve', 'cgroup_v2', 'unprivileged_bpf_disabled', 'hardware_root_exit', 'hardware_schema', 'hardware_cpu_count', 'hardware_memory_capacity', 'hardware_pci', 'hardware_storage', 'hardware_offline_network', 'hardware_virtual_machine', 'hardware_tool_availability', 'hardware_unprivileged_exit', 'hardware_unprivileged_shape', 'hardware_unprivileged_cpu', 'hardware_unprivileged_memory', 'hardware_native_elf', 'hardware_no_legacy_python'])

CORE_CHECKS = {"core_first_boot", "core_driver", "core_unprivileged", "core_install",
               "core_service", "core_config", "core_update", "core_rollback", "core_remove", "core_recovery",
               "core_partial_activation", "core_interrupted_activation", "core_live_safe", "core_live_restore"}
EXPECTED_SMOKE_CHECKS |= CORE_CHECKS
EXPECTED_SMOKE_CHECKS |= {"hardware_diagnostics", "hardware_storage_metadata", "hardware_vm_diagnostic"}


SDK_CHECKS = {"sdk_install", "sdk_import", "sdk_rebuild", "sdk_detached", "sdk_shared_payload", "sdk_restored"}

QA_CHECKS = {
    "forge": {"offline_core", "catalogue_ranking", "owner_required", "locked_broker", "license_pin",
              "provenance_pin", "source_integrity", "blocked_source", "signed_acquisition",
              "compiler_graph", "stale_plan", "limit_refusal", "compiler_isolated", "cancelled",
              "cancel_cleanup", "measured_build", "signed_activation", "sdk_detached", "broker_discovery",
              "generation_binding", "exact_arithmetic", "blocked_provider", "stale_rollback", "rollback",
              "artifact_reuse", "damaged_artifact", "journal", "healthy", "ordered_results",
              "batch_limit", "full_batch", "equal_work", "recipe_binding", "adapter_block",
              "dot_acquisition", "cross_recipe_plan", "dot_activation", "dot_length_guard",
              "integer_oracle", "dot_boundary", "dot_rollback", "coexisting_providers",
              "scoped_rollback", "restored_selection"},
    "security": {"firewall_active", "firewall_enforcement", "firewall_repair",
                 "owner_only", "locked_default", "encrypted", "no_overwrite", "project_limit", "account_limit",
                 "human_access", "reserve_protected", "approved_resize", "used_space",
                 "stale_resize", "workspace_busy", "isolation", "locked", "wrong_key",
                 "reopened", "checkpoint", "restore_auth", "rollback", "tamper_rejected",
                 "security_audit", "security_healthy", "content_enforcement",
                 "advisor_disabled", "advisor_isolation", "advisor_floor", "advisor_untrusted",
                 "audit_lock", "policy_rollback", "undo_restore", "restore_preflight",
                 "audit_rotation", "archive_integrity", "checkpoint_reuse", "retention",
                 "quota_policy", "restore_interruption", "checkpoint_repair", "repair_source_pin",
                 "checkpoint_gc_integrity"},
    "pilot": {"pilot_inert", "pilot_owner", "pilot_ask", "pilot_autonomous", "pilot_shared_tools",
              "pilot_deny", "pilot_forgery", "pilot_manual", "pilot_blocked", "pilot_cancel",
              "pilot_removal", "pilot_interruption", "pilot_resume", "pilot_api_consent",
              "pilot_api", "pilot_unplug", "pilot_audit", "pilot_healthy",
              "usb_signed_media", "usb_owner_grant", "usb_replay", "usb_removal", "usb_trust_change",
              "resident_limits","resident_reuse","resident_framing","resident_cancel",
              "llama_protocol","llama_model_pin","llama_server_pin","llama_cancel",
              "llama_inference","llama_isolation","llama_cleanup",
              "llama_no_fallback","usb_engine_revoked",
              "accelerator_denial","virtual_drm_scope"},
}


def forge_measurements(data, *, historical=False):
    """Verify actual results, matched pins and nested intervals on import and export."""
    def positive(value, limit):
        return type(value) is int and 0 < value <= limit

    def samples(values, count, limit):
        return isinstance(values, list) and len(values) == count and all(positive(v, limit) for v in values)

    def timing(row, count):
        stages = ["direct_ns", "total_ns"] if historical else ["direct_ns", "worker_ns", "service_ns", "total_ns"]
        if count is None:
            if any(not samples(row[k], 11, 30_000_000_000) for k in stages):
                return False
            observations = zip(*(row[k] for k in stages))
        else:
            if (not isinstance(row, dict) or set(row) != set(stages) | {"count", "peak_bytes"}
                    or type(row["count"]) is not int or row["count"] != count
                    or not positive(row["peak_bytes"], 128 * 2**20)
                    or any(not positive(row[k], 30_000_000_000) for k in stages)):
                return False
            observations = [[row[k] for k in stages]]
        return all(times[0] <= 15_000_000_000 and all(a < b for a,b in zip(times,times[1:]))
                   for times in observations)

    common = {"build", "benchmark", "binary_bytes", "binary_sha256", "archive_sha256", "added_bytes"}

    def qualified(report, pin):
        case = pin["cases"][pin["benchmark"]]["input"]
        shape = {"length": len(case["x"])} if pin["tool"] == "forge_dot" else case
        build, trial = report["build"], report["benchmark"]
        fixed = {"cases":len(pin["cases"]), "errors":0, "iterations":256, **shape}
        return (all(report[k] == pin[k] for k in ("binary_sha256", "archive_sha256", "binary_bytes"))
                and type(report["binary_bytes"]) is int and positive(report["added_bytes"], 2**20)
                and report["added_bytes"] > report["binary_bytes"]
                and isinstance(build, dict) and set(build) == {"peak_bytes","elapsed_us","staged_bytes"}
                and positive(build["peak_bytes"], 256 * 2**20)
                and positive(build["elapsed_us"], 90_000_000) and positive(build["staged_bytes"], 2**30)
                and isinstance(trial, dict) and set(trial) == set(fixed) | {"samples_ns", "peak_bytes"}
                and all(type(trial[k]) is int and trial[k] == v for k, v in fixed.items())
                and positive(trial["peak_bytes"], 256 * 2**20)
                and samples(trial["samples_ns"], 7, 90_000_000_000)
                and sum(trial["samples_ns"]) <= 90_000_000_000)

    fields = common | {"result", "cancel_us", "store_bytes", "direct_ns", "total_ns", "peaks"}
    if not historical:
        fields.update(("worker_ns", "service_ns", "grouped", "dot"))
    elif isinstance(data, dict) and "grouped" in data:
        fields.add("grouped")
    if not isinstance(data, dict) or set(data) != fields:
        raise RuntimeError("Missing or unexpected Forge measurements")
    pin = FORGE_QA
    if historical and data["binary_sha256"] == FIRST_GMP:
        pin = pin | {"binary_sha256": FIRST_GMP}
    store = data["store_bytes"]
    pair = pin["cases"][pin["benchmark"]]["input"]
    if (not qualified(data, pin) or data["result"] != str(math.comb(pair["n"], pair["k"]))
            or not positive(data["cancel_us"], 4_999_999)
            or not samples(store, 3, 2560 * 2**20) or not store[0] < store[1] < store[2]
            or not samples(data["peaks"], 11, 128 * 2**20) or not timing(data, None)
            or "grouped" in data and not timing(data["grouped"], 11)):
        raise RuntimeError("Invalid Forge measurements or incorrect numerical result")

    if not historical:
        dot = data["dot"]
        cases = [c["input"] for c in DOT_QA["cases"]]
        results = [dict(length=len(v["x"]), decimal=str(sum(x * y for x, y in zip(v["x"], v["y"], strict=True))))
                   for v in cases]
        if (not isinstance(dot, dict) or set(dot) != common | {"grouped", "results"}
                or not qualified(dot, DOT_QA)
                or not timing(dot["grouped"], len(cases)) or dot["results"] != results
                or any(type(r["length"]) is not int for r in dot["results"])):
            raise RuntimeError("Invalid dot product qualification or incorrect integer result")
    return data


def qa_passed(result, suite):
    checks = result.get("checks") if isinstance(result, dict) else None
    return (isinstance(checks, dict) and result.get("suite") == suite and result.get("passed") is True
            and result.get("error") is None and set(checks) == QA_CHECKS[suite]
            and all(v is True for v in checks.values()))


def parse_qa(output, returncode, suite):
    parts = output.split("HOMESTEAD_QA ")
    if len(parts) != 2 or returncode or "Power down" not in parts[1]:
        raise RuntimeError(f"Incomplete {suite} test, exit={returncode}, reports={len(parts)-1}")
    result, _ = REPORT_JSON.raw_decode(parts[1])
    checks = result.get("checks") if isinstance(result, dict) else None
    if not qa_passed(result, suite):
        codes = re.findall(r"CORE_ERROR ([a-z_]{1,64})\b", output)
        if isinstance(result, dict) and re.fullmatch(r"[a-z_]{1,64}", str(result.get("error"))):
            codes.append(result["error"])
        completed = sorted(k for k in QA_CHECKS[suite] if isinstance(checks, dict) and checks.get(k) is True)
        raise RuntimeError(f"{suite} test failed, codes={codes}, completed={completed}")
    report = dict(suite=suite, checks=checks, passed=True)
    if suite == "forge":
        report["measurements"] = forge_measurements(result.get("measurements"))
    if suite == "pilot":
        ms = re.findall(r"HOMESTEAD_REVOKE_MS ([0-9]{1,5})\b", output)
        if len(ms) != 1 or int(ms[0]) >= 3000:
            raise RuntimeError("Missing or excessive removal latency")
        report["removal_ms"] = int(ms[0])
        usb = re.findall(r"HOMESTEAD_USB_REVOKE_MS ([0-9]{1,5})\b", output)
        if len(usb) != 1 or int(usb[0]) >= 3000:
            raise RuntimeError("Missing or excessive virtual USB removal latency")
        report["virtual_usb_ms"] = int(usb[0])
        inference = re.findall(r"HOMESTEAD_INFERENCE ([a-f0-9]{64}) ([a-f0-9]{64}) ([0-9]{1,5}) ([0-9]{1,5})\r?\n", output)
        if len(inference) != 1 or output.count("HOMESTEAD_INFERENCE ") != 1:
            raise RuntimeError("Missing or duplicate engine measurement")
        server, vector, first, resume = inference[0]
        if (server != PILOT_QA["server_sha256"] or vector != PILOT_QA["fixture_sha256"]
                or not 0 < int(first) < 90000 or not 0 < int(resume) < 90000):
            raise RuntimeError("Unexpected engine, model or timing")
        report["inference"] = dict(PILOT_QA, first_ms=int(first), resume_ms=int(resume))
        report["disabled_tunnel"] = "HOMESTEAD_QA_TUNNEL 1" in output
    elif suite == "security":
        sizes = re.findall(r"HOMESTEAD_CIPHERTEXT ([0-9]{1,10}) ([0-9]{1,10})\b", output)
        if len(sizes) != 1:
            raise RuntimeError("Missing checkpoint measurements")
        first, total = map(int, sizes[0])
        if not 0 < first <= 256 * 2**20 or not first < total < 2 * first or (first | total) % (2**20):
            raise RuntimeError("Invalid ciphertext block counts")
        report.update(first_bytes=first, two_bytes=total)
    return report


MINIMAL_CHECKS = (frozenset(k for k in EXPECTED_SMOKE_CHECKS
                            if not k.startswith("import_") and k not in {"postgresql", "numerical_solve"})
                  | {"core_no_python", "core_no_engineering"})


def parse_smoke(output, returncode, sdk=False, minimal=False):
    required = (MINIMAL_CHECKS if minimal else EXPECTED_SMOKE_CHECKS) | (SDK_CHECKS if sdk else set())
    prefix = "HOMESTEAD_SMOKE "
    # systemd/TTY control sequences may precede the marker on the same line.
    reports = []
    for suffix in output.split(prefix)[1:]:
        try:
            report, _ = REPORT_JSON.raw_decode(suffix)
            if not isinstance(report, dict):
                raise ValueError()
            reports.append(report)
        except ValueError:
            raise RuntimeError("Malformed VM smoke result") from None
    checks = reports[0].get("checks") if len(reports) == 1 else None
    valid = (len(reports) == 1 and type(reports[0].get("schema_version")) is int
             and reports[0]["schema_version"] == 1
             and reports[0].get("passed") is True and isinstance(checks, dict)
             and set(checks) == required and all(v is True for v in checks.values()))
    if returncode != 0 or not valid or "Power down" not in output.split(prefix)[-1]:
        failed = sorted(k for k in required if checks.get(k) is not True) if isinstance(checks, dict) else []
        details = reports[0].get("hardware", {}).get("tools", {}) if reports else {}
        probes = [k for k in ("lscpu", "lsblk", "findmnt", "lspci", "numactl", "lstopo-no-graphics",
                              "ip", "systemd-detect-virt") if k in details and details[k].get("status") != "ok"]
        codes = [v for k in ("core_error", "core_code", "error_type") if reports and
                 isinstance(v := reports[0].get(k), str) and re.fullmatch(r"[a-zA-Z_]{1,64}", v)]
        codes.extend(re.findall(r"CORE_ERROR ([a-z_]{1,64})\b", output))
        raise RuntimeError(f"VM smoke failed: diagnostics={codes}, exit={returncode}, reports={len(reports)}, failed_checks={failed}, failed_probes={probes}, power_down={'Power down' in output}")
    return reports[0]


def parse_dot_comparison(output, returncode):
    import forge_compare
    parts = output.split("DOT_RESULT ")
    if (returncode or len(parts) != 2 or "DOT_FAILED" in output or output.count("DOT_OK") != 1
            or not re.search(r"^DOT_OK\r*$.*Power down", parts[1], re.M | re.S)):
        code = re.findall(r"DOT_FAILED (-?\d{1,3})\b", output)
        raise RuntimeError(f"Incomplete dot comparison, guest exit={returncode}, probe={code}")
    return forge_compare.validate(REPORT_JSON.raw_decode(parts[1])[0])


def parse_benchmark(output, returncode, *, core=False):
    parts = output.split("HOMESTEAD_BENCH ")
    if len(parts) != 2 or returncode or "Power down" not in parts[1]:
        raise RuntimeError(f"VM benchmark failed: exit={returncode}, reports={len(parts)-1}")
    report, _ = REPORT_JSON.raw_decode(parts[1])
    if (not isinstance(report, dict) or type(report.get("native")) is not bool or
            not all(type(report.get(k)) is int and report[k] > 0 for k in
                    ("collector_bytes", "multi_user_us", "idle_used_kib", "root_used_kib")) or
            type(report.get("idle_busy_pct")) not in {int, float} or
            not 0 <= report["idle_busy_pct"] <= 100 or
            not all(isinstance(report.get(k), list) and len(report[k]) == 11
                    and all(type(x) is int and x > 0 for x in report[k])
                    for k in ("default_us", "no_tools_us", "diagnostics_us"))):
        raise RuntimeError("Invalid VM benchmark measurements")
    if "sample_ticks" in report or "busy_ticks" in report:
        total, busy = report.get("sample_ticks"), report.get("busy_ticks")
        if (type(total) is not int or type(busy) is not int or total <= 0 or not 0 <= busy <= total
                or abs(100 * busy / total - report["idle_busy_pct"]) > 0.0001):
            raise RuntimeError("Inconsistent CPU ticks in VM measurements")
    if "core_main_pid" in report and (type(report["core_main_pid"]) is not int or report["core_main_pid"] != 0):
        raise RuntimeError("Unexpected persistent Core process")
    if core and (report["native"] is not True
                 or not {"sample_ticks", "busy_ticks", "core_main_pid", "capabilities_us", "homestead_bytes"} <= report.keys()
                 or any(type(report.get(k)) is not int or report[k] <= 0 for k in ("manager_bytes", "running_services"))):
        raise RuntimeError("Incomplete Core benchmark measurements")
    if "capabilities_us" in report or "homestead_bytes" in report:
        samples = report.get("capabilities_us")
        if (type(report.get("homestead_bytes")) is not int or report["homestead_bytes"] <= 0
                or not isinstance(samples, list) or len(samples) != 11
                or not all(type(x) is int and x > 0 for x in samples)):
            raise RuntimeError("Invalid Core measurements")
    return report


WORKSPACE_PHASES = {1:"sealed", 2:"reopened_interrupted", 3:"repaired_damaged_restored"}


def parse_cycle(output, code, phase, encrypted=False):
    parts = output.split("HOMESTEAD_CYCLE ")
    codes = re.findall(r"CORE_ERROR ([a-z_]{1,64})\b", output)
    if code or len(parts) != 2 or "Power down" not in parts[1]:
        raise RuntimeError(f"Recovery boot {phase} failed or did not power down, codes={codes}")
    value, _ = REPORT_JSON.raw_decode(parts[1])
    expected = {"phase":str(phase), "passed":True, "error":None}
    if encrypted:
        expected["workspace"] = WORKSPACE_PHASES[phase]
    if value != expected or value["passed"] is not True:
        if isinstance(value,dict) and re.fullmatch(r"[a-z_]{1,64}", str(value.get("error"))):
            codes.append(value["error"])
        raise RuntimeError(f"Recovery boot {phase} did not pass, codes={codes}")
    return value


def transfer_images(args, prepared, directory, expected_media):
    if set(prepared["images"]) != expected_media:
        raise RuntimeError("Unexpected image names")
    for name, checksum in prepared["images"].items():
        with subprocess.Popen(docker_command(args) + ["exec", "-u", "builder", args.container,
                               "gzip", "-1", "-c", prepared["directory"] + "/" + name], stdout=subprocess.PIPE) as transfer:
            with gzip.GzipFile(fileobj=transfer.stdout) as reader:
                actual = sparse_export(reader, directory / name)
            if transfer.wait() != 0 or actual != checksum:
                raise RuntimeError("Exported image checksum mismatch or transport failure")
        print(f"Verified {name}", flush=True)


def read_report(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 2**20:
        raise ValueError("Expected a bounded regular report")
    data = REPORT_JSON.decode(path.read_text(encoding="utf-8"))
    if not isinstance(data, dict):
        raise ValueError("Expected a structured report")
    return data


def completed_reports(directory, run):
    """Read exactly the numbered boots declared by one same-image run."""
    count = run.get("runs")
    images = run.get("images")
    if (directory.is_symlink() or type(count) is not int or not 1 <= count <= 10
            or run.get("profile") not in ("core", "engineering")
            or not isinstance(images, dict) or set(images) != {"bzImage", "rootfs.ext2"}
            or not all(isinstance(v, str) and re.fullmatch("[a-f0-9]{64}", v)
                       for v in (run.get("revision"), *images.values()))):
        raise ValueError("Invalid VM run marker")
    names = ["report.json", *(f"report-{i}.json" for i in range(2, count + 1))]
    if {p.name for p in directory.glob("report*.json")} != set(names):
        raise ValueError("Incomplete or unexpected reports for this VM run")
    rows = [read_report(directory / name) for name in names]
    if any(row.get(k) != run[k] for row in rows for k in ("profile", "revision")):
        raise ValueError("VM report mismatch")
    return rows


def evidence(artifacts, prepared, anchor=None, minimum=None):
    """Recheck completed reports for this exact pair of pristine images."""
    passed = {}
    if artifacts.is_symlink():
        raise ValueError("Unexpected linked report directory")
    for marker in sorted(artifacts.glob("vm-*/verified.json")):
        if marker.parent.is_symlink():
            continue
        try:
            run = read_report(marker)
            if any(run.get(k) != prepared[k] for k in ("profile", "revision", "images")):
                continue
            suite, count = run.get("suite"), run.get("runs")
            if (suite not in ("smoke", "benchmark", "cycle", "sdk", "verified-boot", *QA_CHECKS)
                    or (suite == "cycle" and count != 3)
                    or (suite == "verified-boot" and count != 1)
                    or (suite == "benchmark" and count < 3)):
                continue
            for index, report in enumerate(completed_reports(marker.parent, run), 1):
                if suite in QA_CHECKS:
                    serial = "HOMESTEAD_QA " + json.dumps(report) + "\n"
                    if suite == "pilot":
                        if any(type(report.get(k)) is not int for k in ("removal_ms","virtual_usb_ms")):
                            raise ValueError("Missing removal result")
                        serial += f"HOMESTEAD_REVOKE_MS {report['removal_ms']}\n"
                        serial += f"HOMESTEAD_USB_REVOKE_MS {report['virtual_usb_ms']}\n"
                        info = report["inference"]
                        if (not isinstance(info, dict) or info.get("engine") != PILOT_QA["engine"]
                                or any(type(info.get(k)) is not int for k in ("first_ms", "resume_ms"))):
                            raise ValueError("Missing engine result")
                        serial += (f"HOMESTEAD_INFERENCE {info['server_sha256']} {info['fixture_sha256']} "
                                   f"{info['first_ms']} {info['resume_ms']}\n")
                    elif suite == "security":
                        if any(type(report.get(k)) is not int for k in ("first_bytes", "two_bytes")):
                            raise ValueError("Missing checkpoint sizes")
                        serial += f"HOMESTEAD_CIPHERTEXT {report['first_bytes']} {report['two_bytes']}\n"
                    parse_qa(serial + "Power down", 0, suite)
                elif suite == "verified-boot":
                    import verified_boot
                    verified_boot.validated_report(marker.parent, prepared, report, anchor, minimum)
                elif suite == "cycle":
                    if (report.get("phase") != str(index) or report.get("passed") is not True
                            or report["error"] is not None or (prepared["profile"] == "core"
                            and report.get("workspace") != WORKSPACE_PHASES[index])):
                        raise ValueError("Invalid recovery report")
                elif suite == "benchmark":
                    parse_benchmark("HOMESTEAD_BENCH " + json.dumps(report) + "\nPower down", 0,
                                    core=prepared["profile"] == "core")
                    if report["native"] is not True:
                        raise ValueError("Native benchmark required")
                else:
                    required = MINIMAL_CHECKS if prepared["profile"] == "core" else EXPECTED_SMOKE_CHECKS
                    if suite == "sdk":
                        required = required | SDK_CHECKS
                    checks = report.get("checks")
                    if (report.get("passed") is not True or report.get("validated_inventories") != 3
                            or not isinstance(checks, dict) or set(checks) != required
                            or not all(value is True for value in checks.values())):
                        raise ValueError("Invalid smoke report")
        except (OSError, ValueError, KeyError, RuntimeError, TypeError):
            # Failed or incomplete prior runs never satisfy an acceptance gate.
            continue
        passed[suite] = {"report": marker.parent.name, "runs": count}
    if not {"smoke", "cycle", "benchmark"} <= passed.keys():
        raise ValueError("Run smoke, cycle and three benchmark boots on this build before export")
    if prepared["profile"] == "core" and not {"sdk", "verified-boot", *QA_CHECKS} <= passed.keys():
        raise ValueError("Core export also requires SDK, Pilot, security, Forge and verified boot acceptance")
    return passed


def publish_directory(stage, destination):
    """Atomically refuse collisions, including empty directories and dangling links."""
    libc = ctypes.CDLL(None, use_errno=True)
    src, dst = os.fsencode(stage), os.fsencode(destination)
    if sys.platform == "darwin":
        rc = libc.renamex_np(src, dst, 0x4)  # RENAME_EXCL
    elif sys.platform.startswith("linux") and hasattr(libc, "renameat2"):
        rc = libc.renameat2(-100, src, -100, dst, 1)  # AT_FDCWD, RENAME_NOREPLACE
    else:
        raise RuntimeError("No exclusive directory rename available")
    if rc != 0:
        raise OSError(ctypes.get_errno(), "Cannot publish installation exclusively")


def checked_build(args, revision):
    """The builder's export lookup hashes the two pristine files without copying them."""
    prepared = remote(args, "export", revision)
    if prepared["revision"] != revision or prepared["profile"] != args.profile:
        raise ValueError("Unexpected profile or revision")
    reports = evidence(ROOT / ".artifacts", prepared, getattr(args, "anchor", None), getattr(args, "generation", None))
    return prepared, reports


def export_installation(args, revision):
    prepared, reports = checked_build(args, revision)
    destination = ROOT.parent / ("boot-" + args.boot_id)
    if destination.exists() or destination.is_symlink():
        raise ValueError("Refusing to replace a boot directory")
    with tempfile.TemporaryDirectory(prefix=".homestead-new-", dir=ROOT.parent) as tmp:
        stage = Path(tmp)
        transfer_images(args, prepared, stage, {"rootfs.ext2", "bzImage"})
        sums = []
        for name, expected in prepared["images"].items():
            with (stage / name).open("r+b") as f:
                os.fsync(f.fileno())
                if hashlib.file_digest(f, "sha256").hexdigest() != expected:
                    raise RuntimeError("Installation read-back mismatch")
            sums.append(f"{expected}  {name}")
        (stage / "SHA256SUMS").write_text("\n".join(sums) + "\n")
        metadata = {k: prepared[k] for k in ("profile", "revision", "images")}
        if "verified-boot" in reports:
            import verified_boot
            source = ROOT / ".artifacts" / reports["verified-boot"]["report"]
            report = read_report(source / "report.json")
            manifest = verified_boot.stage(source, stage, prepared, report, args.anchor, args.generation)
            metadata["verified_boot"] = {"anchor": args.anchor, "generation": manifest["generation"]}
            for name in ("initramfs.gz", "verity.raw", *verified_boot.METADATA):
                with (stage / name).open("rb") as f:
                    sums.append(f"{hashlib.file_digest(f, 'sha256').hexdigest()}  {name}")
            (stage / "SHA256SUMS").write_text("\n".join(sums) + "\n")
        (stage / "installation.json").write_text(json.dumps(dict(metadata, tests=reports), indent=2) + "\n")
        for name in ("installation.json", "SHA256SUMS"):
            with (stage / name).open("r+b") as f:
                os.fsync(f.fileno())
        publish_directory(stage, destination)
    print(f"Verified pristine installation in {destination.name}")


def verified_test(args, revision):
    import verified_boot
    prepared = remote(args, "verity-image", revision)
    directory = ROOT / ".artifacts" / ("vm-" + str(time.time_ns()))
    directory.mkdir(parents=True)
    transfer_images(args, prepared, directory, set(verified_boot.MEDIA))
    report = verified_boot.evaluate(args, directory, prepared, revision)
    (directory / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    remote(args, "release-image", revision, run=Path(prepared["directory"]).name)
    for name in ("rootfs.ext2", "bzImage"):
        (directory / name).unlink()
    (directory / "verified.json").write_text(json.dumps(dict(
        profile="core", revision=revision, images=prepared["build_images"], suite="verified-boot", runs=1)) + "\n")
    print(json.dumps(report))
    print("Verified boot evidence in", directory.name)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("action", choices=["doctor", "bootstrap", "sync", "build", "sdk", "forge-source", "inference", "export", "trust", "trust-init", "trust-rollover", "trust-retire", "smoke", "benchmark", "cycle", "test", "native-test", "fmt", "lock", "sdk-test", "forge-test", "forge-compare", "verified-boot", "verify-media", "verify-evidence", *QA_CHECKS])
    p.add_argument("--container", default="homestead-builder")
    p.add_argument("--docker-context", help="Select a Docker context without changing the host default")
    p.add_argument("--workspace", default="/workspace")
    p.add_argument("--profile", choices=("core", "engineering"), default="core")
    p.add_argument("--accel", choices=["hvf", "kvm", "tcg"], default="hvf" if platform.system() == "Darwin" else "kvm")
    p.add_argument("--timeout", type=int, default=240)
    p.add_argument("--revision", help="Smoke-test an already built input revision")
    p.add_argument("--boot-id", help="New three-digit local boot directory for validated export")
    p.add_argument("--anchor", help="Independent SHA-256 pin of the offline verification public key")
    p.add_argument("--generation", type=int, help="Build generation or owner minimum for verify-media")
    p.add_argument("--key-id", help="SHA-256 of a release public key for explicit trust management")
    p.add_argument("--sdk", action="store_true", help="Attach optional read-only development media for smoke")
    p.add_argument("--with-forge", action="store_true", help="Include reviewed offline sources on SDK media")
    p.add_argument("--allow-download", action="store_true", help="Allow forge-source to fetch the pinned archive on cache miss")
    p.add_argument("--component", choices=[r["component"] for r in FORGE_RECIPES],
                   help="Verify one reviewed source. Required for an owner-approved download.")
    p.add_argument("--runs", type=int, choices=range(1, 11), default=1)
    args = p.parse_args()
    if args.component and args.action != "forge-source":
        p.error("--component applies only to forge-source")
    if args.allow_download and (args.action != "forge-source" or not args.component):
        p.error("--allow-download requires forge-source and an explicit --component")
    if args.action in {*QA_CHECKS, "verified-boot", "verify-media", "inference", "forge-source", "forge-compare"} and args.profile != "core":
        p.error("Isolated QA requires Core")
    if ((args.action in {"export", "verify-media"} and not re.fullmatch("[0-9]{3}", args.boot_id or "")) or
            (args.action not in {"export", "verify-media"} and args.boot_id is not None)):
        p.error("export and verify-media require --boot-id NNN")
    core_export = args.action in {"export", "verify-evidence"} and args.profile == "core"
    if args.action in {"verified-boot", "verify-media"} or core_export:
        if args.runs != 1 or not 1 <= (args.generation or 0) < 2**63:
            p.error("Specify one verified boot cycle and an explicit positive --generation")
    elif args.generation is not None:
        p.error("Use --generation with verified-boot, verify-media, Core verify-evidence or export")
    if args.action == "verify-media" or core_export:
        if not re.fullmatch("[a-f0-9]{64}", args.anchor or ""):
            p.error("Core media requires an independent --anchor SHA256")
    elif args.anchor is not None:
        p.error("Use --anchor with verify-media, Core verify-evidence or export")
    if args.key_id and (args.action not in {"trust-init", "trust-rollover", "trust-retire"} or not re.fullmatch("[0-9a-f]{64}", args.key_id)):
        p.error("--key-id requires an explicit trust operation and the complete public key fingerprint")
    if args.action == "cycle" and args.runs != 1:
        p.error("cycle automatically performs three boots")
    if args.sdk and args.action != "smoke":
        p.error("--sdk requires smoke")
    if args.with_forge and (args.action != "sdk" or args.profile != "core"):
        p.error("--with-forge requires sdk on Core")
    if args.revision and (args.action not in {"smoke", "benchmark", "cycle", "sdk", "export", "verified-boot", *QA_CHECKS} or not re.fullmatch("[a-f0-9]{64}", args.revision)):
        p.error("--revision requires smoke, benchmark, cycle, export or sdk and a complete input digest")
    if args.action == "verify-evidence":
        revision, _ = inputs(profile=args.profile)
        prepared, reports = checked_build(args, revision)
        print(json.dumps(dict(profile=args.profile, revision=revision, images=prepared["images"], tests=reports)))
        return
    if args.action == "verify-media":
        import verified_boot
        manifest = verified_boot.verify(ROOT.parent / ("boot-" + args.boot_id), args.anchor, args.generation)
        print(json.dumps(dict(verified=True, revision=manifest["revision"], generation=manifest["generation"])))
        return
    if args.action in {"native-test", "fmt", "lock", "sdk-test", "forge-test"}:
        return native_test(args)
    if args.action == "test":
        subprocess.run([sys.executable, "-m", "unittest", "discover", "-s", "tests", "-v"], cwd=ROOT, check=True)
        subprocess.run([sys.executable, "reference/test_hardware-v1.py"], cwd=ROOT, check=True)
        return
    if args.action in {"doctor", "bootstrap"}:
        print(json.dumps(remote(args, args.action), indent=2))
        return
    compare = args.action == "forge-compare"
    if compare:
        revision, _ = inputs()
    elif args.revision:
        revision = args.revision
    else:
        revision, payload = inputs(profile=args.profile)
        print(json.dumps(remote(args, "sync", revision, payload)), flush=True)
    if args.action == "sync":
        return
    if args.action == "sdk":
        tools = ROOT / "native/package/homestead-core"
        data = {name: (tools / name).read_text() for name in ("sdk.py", "cmake_local.py")}
        payload = json.dumps(data, sort_keys=True).encode()
        print(json.dumps(remote(args, "sdk", revision, payload), indent=2))
        return
    if args.action in {"build", "inference", "forge-source"} or args.action.startswith("trust"):
        print(json.dumps(remote(args, args.action, revision), indent=2))
        return
    if shutil.disk_usage(ROOT).free < 12 * 2**30:
        raise RuntimeError("At least 12 GiB free host space required for disposable VM artifacts")
    os.umask(0o077)
    if args.action == "export":
        return export_installation(args, revision)
    if args.action == "verified-boot":
        return verified_test(args, revision)
    bench = args.action == "benchmark"
    cycle = args.action == "cycle"
    parser = parse_benchmark if bench else parse_smoke
    if compare:
        import forge_compare
        program = native_test(args)
        prepared = remote(args, "bench-image", revision, forge_compare.guest(program))
        parser = parse_dot_comparison
    elif bench:
        prepared = remote(args, "bench-image", revision, (ROOT / "scripts/guest_benchmark.rs").read_bytes())
    else:
        image = "cycle-image" if cycle else "sdk-image" if args.sdk else {
            "forge": "forge-image", "pilot": "pilot-image"
        }.get(args.action, "test-image")
        prepared = remote(args, image, revision)
    print("Disposable test image prepared; exporting compressed images", flush=True)
    directory = ROOT / ".artifacts" / (("compare-" if compare else "vm-") + str(time.time_ns()))
    directory.mkdir(parents=True)
    expected_media = {"rootfs.ext2", "bzImage"}
    if args.sdk or args.action == "forge":
        expected_media.add("native-sdk.ext2")
    transfer_images(args, prepared, directory, expected_media)
    if cycle:
        subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-F", "raw", "-b",
                        str(directory / "rootfs.ext2"), str(directory / "cycle.qcow2")], check=True)
        expected_media.add("cycle.qcow2")
    for index in range(3 if cycle else args.runs):
        phase = index + 1 if cycle else 0
        report = boot(args, directory, revision, parser, phase)
        if compare:
            report["probe_sha256"] = hashlib.sha256(program).hexdigest()
        filename = "report.json" if not index else f"report-{index + 1}.json"
        (directory / filename).write_text(json.dumps(report, indent=2) + "\n")
        if compare:
            print(f"Verified 256 prefixes and 16 timed pairs in {report['elapsed_seconds']}s", flush=True)
        elif bench or cycle or args.action in QA_CHECKS:
            print(json.dumps(report), flush=True)
        else:
            print(f"Passed {len(report['checks'])} checks and {report['validated_inventories']} inventories "
                  f"in {report['elapsed_seconds']}s", flush=True)
    remote(args, "release-image", revision, run=Path(prepared["directory"]).name)
    for name in expected_media:
        (directory / name).unlink()
    (directory / "verified.json").write_text(json.dumps(dict(
        profile=args.profile, revision=revision, images=prepared["build_images"],
        suite="sdk" if args.sdk else args.action, runs=3 if cycle else args.runs)) + "\n")
    print(f"Released disposable images. Reports in {directory.name}", flush=True)


def boot(args, directory, revision, parse, phase=0):
    print(f"Booting disposable VM with {args.accel}, timeout {args.timeout}s", flush=True)
    started = time.monotonic()
    try:
        suite = args.action if args.action in QA_CHECKS else None
        encrypted = bool(phase) and args.profile == "core"
        command = qemu_command(directory, args.accel, args.sdk, phase, suite, encrypted)
        if suite == "pilot":
            import virtual_usb
            result = virtual_usb.run(command, directory, args.timeout)
        else:
            result = subprocess.run(command, stdin=subprocess.DEVNULL,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=args.timeout)
    except subprocess.TimeoutExpired:
        raise RuntimeError("VM timeout; disposable QEMU process stopped, test failed") from None
    output = result.stdout.decode(errors="replace")
    if suite:
        report = parse_qa(output, result.returncode, suite)
    elif phase:
        report = parse_cycle(output, result.returncode, phase, encrypted)
    elif parse is parse_smoke:
        report = parse_smoke(output, result.returncode, args.sdk, args.profile == "core")
    elif parse is parse_benchmark:
        report = parse_benchmark(output, result.returncode, core=args.profile == "core")
    else:
        report = parse(output, result.returncode)
    if not phase and not suite and parse is parse_smoke:
        inventories = output.split("HOMESTEAD_INVENTORY ")[1:]
        if len(inventories) != 3:
            raise RuntimeError("Expected root, diagnostic and unprivileged inventories")
        for item in inventories:
            inventory, _ = REPORT_JSON.raw_decode(item)
            validate_inventory(inventory)
        report["validated_inventories"] = len(inventories)
    report.update(revision=revision, profile=args.profile, acceleration=args.accel, elapsed_seconds=round(time.monotonic() - started, 2))
    return report


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"Homestead: {error}", file=sys.stderr)
        sys.exit(1)
