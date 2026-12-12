#!/usr/bin/env python3
"""Homestead development entry point. Native validation also uses host jsonschema."""
import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import time

ROOT = Path(__file__).resolve().parent.parent


def inputs(root=ROOT, tests=False):
    files = [root / "homestead_defconfig", root / "build/recipe.json",
             root / "scripts/builder.py", root / "scripts/guest_smoke.py"]
    for directory in ("homestead-kernel", "homestead-overlay", "native"):
        files.extend(p for p in (root / directory).rglob("*") if not p.is_dir())
    if tests:
        for pattern in ("tests/*.py", "tests/*.cpp", "scripts/*.py", "scripts/*.rs", "schemas/*.json"):
            files.extend(f for f in root.glob(pattern) if f not in files)
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        for p in sorted(files):
            if p.is_symlink() or not p.is_file():
                raise ValueError("Build inputs must be regular files")
            if "__pycache__" in p.parts or p.suffix == ".pyc":
                continue
            name = p.relative_to(root).as_posix()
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
               action, "--workspace", args.workspace, "--recipe", (ROOT / "build/recipe.json").read_text()]
    if revision:
        command += ["--revision", revision]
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
                if path.is_symlink():
                    raise ValueError("Unexpected linked Rust input")
                formatted = subprocess.check_output(cmd, input=path.read_bytes())
                if not formatted.strip():
                    raise RuntimeError("Empty rustfmt output")
                if formatted != path.read_bytes():
                    path.write_bytes(formatted)
                    print("Formatted", path.relative_to(ROOT))
        return
    sample = subprocess.check_output(cmd, input=inputs(tests=True)[1])
    validate_inventory(json.loads(sample))
    print("Native tests, C++ ASan/UBSan and fixture schema validation passed")


def qemu_command(directory, accel):
    return ["qemu-system-x86_64", "-M", "pc", "-accel", accel,
            "-cpu", "host" if accel in {"hvf", "kvm"} else "max", "-smp", "4", "-m", "4096",
            "-kernel", str(directory / "bzImage"),
            "-drive", f"file={directory / 'rootfs.ext2'},if=virtio,format=raw,snapshot=on",
            "-append", "rootwait root=/dev/vda console=ttyS0 homestead.profile=offline-vm homestead.test=1",
            "-nic", "none", "-nographic", "-monitor", "none", "-no-reboot"]


def sparse_export(reader, destination):
    checksum = hashlib.sha256()
    zero = bytes(1024 * 1024)
    size = 0
    with open(destination, "wb") as output:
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

EXPECTED_SMOKE_CHECKS |= {"hardware_diagnostics", "hardware_storage_metadata", "hardware_vm_diagnostic"}


def parse_smoke(output, returncode):
    prefix = "HOMESTEAD_SMOKE "
    # systemd/TTY control sequences may precede the marker on the same line.
    reports = []
    for suffix in output.split(prefix)[1:]:
        try:
            report, _ = json.JSONDecoder().raw_decode(suffix)
            if not isinstance(report, dict):
                raise ValueError()
            reports.append(report)
        except ValueError:
            raise RuntimeError("Malformed VM smoke result") from None
    checks = reports[0].get("checks") if len(reports) == 1 else None
    valid = (len(reports) == 1 and type(reports[0].get("schema_version")) is int
             and reports[0]["schema_version"] == 1
             and reports[0].get("passed") is True and isinstance(checks, dict)
             and set(checks) == EXPECTED_SMOKE_CHECKS and all(v is True for v in checks.values()))
    if returncode != 0 or not valid or "Power down" not in output.split(prefix)[-1]:
        failed = sorted(k for k in EXPECTED_SMOKE_CHECKS if checks.get(k) is not True) if isinstance(checks, dict) else []
        details = reports[0].get("hardware", {}).get("tools", {}) if reports else {}
        probes = [k for k in ("lscpu", "lsblk", "findmnt", "lspci", "numactl", "lstopo-no-graphics",
                              "ip", "systemd-detect-virt") if k in details and details[k].get("status") != "ok"]
        raise RuntimeError(f"VM smoke failed: exit={returncode}, reports={len(reports)}, failed_checks={failed}, failed_probes={probes}, power_down={'Power down' in output}")
    return reports[0]


def parse_benchmark(output, returncode):
    parts = output.split("HOMESTEAD_BENCH ")
    if len(parts) != 2 or returncode or "Power down" not in parts[1]:
        raise RuntimeError(f"VM benchmark failed: exit={returncode}, reports={len(parts)-1}")
    report, _ = json.JSONDecoder().raw_decode(parts[1])
    if (not isinstance(report, dict) or type(report.get("native")) is not bool or
            not all(type(report.get(k)) is int and report[k] > 0 for k in
                    ("collector_bytes", "multi_user_us", "idle_used_kib", "root_used_kib")) or
            type(report.get("idle_busy_pct")) not in {int, float} or
            not 0 <= report["idle_busy_pct"] <= 100 or
            not all(isinstance(report.get(k), list) and len(report[k]) == 11
                    and all(type(x) is int and x > 0 for x in report[k])
                    for k in ("default_us", "no_tools_us", "diagnostics_us"))):
        raise RuntimeError("Invalid VM benchmark measurements")
    return report


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("action", choices=["doctor", "bootstrap", "sync", "build", "smoke", "benchmark", "test", "native-test", "fmt"])
    p.add_argument("--container", default="homestead-builder")
    p.add_argument("--docker-context", help="Select a Docker context without changing the host default")
    p.add_argument("--workspace", default="/workspace")
    p.add_argument("--accel", choices=["hvf", "kvm", "tcg"], default="hvf" if platform.system() == "Darwin" else "kvm")
    p.add_argument("--timeout", type=int, default=240)
    p.add_argument("--revision", help="Smoke-test an already built input revision")
    p.add_argument("--runs", type=int, choices=range(1, 11), default=1)
    args = p.parse_args()
    if args.revision and (args.action not in {"smoke", "benchmark"} or not re.fullmatch("[a-f0-9]{64}", args.revision)):
        p.error("--revision requires smoke or benchmark and a complete input digest")
    if args.action in {"native-test", "fmt"}:
        return native_test(args)
    if args.action == "test":
        subprocess.run([sys.executable, "-m", "unittest", "discover", "-s", "tests", "-v"], cwd=ROOT, check=True)
        return
    if args.action in {"doctor", "bootstrap"}:
        print(json.dumps(remote(args, args.action), indent=2))
        return
    if args.revision:
        revision = args.revision
    else:
        revision, payload = inputs()
        print(json.dumps(remote(args, "sync", revision, payload)), flush=True)
    if args.action == "sync":
        return
    if args.action == "build":
        print(json.dumps(remote(args, "build", revision), indent=2))
        return
    if shutil.disk_usage(ROOT).free < 12 * 2**30:
        raise RuntimeError("At least 12 GiB free host space required for disposable VM artifacts")
    os.umask(0o077)
    bench = args.action == "benchmark"
    prepared = (remote(args, "bench-image", revision, (ROOT / "scripts/guest_benchmark.rs").read_bytes())
                if bench else remote(args, "test-image", revision))
    print("Disposable test image prepared; exporting compressed images", flush=True)
    directory = ROOT / ".artifacts" / ("vm-" + str(time.time_ns()))
    directory.mkdir(parents=True)
    if set(prepared["images"]) != {"rootfs.ext2", "bzImage"}:
        raise RuntimeError("Unexpected image names")
    for name, checksum in prepared["images"].items():
        with subprocess.Popen(docker_command(args) + ["exec", "-u", "builder", args.container,
                               "gzip", "-1", "-c", prepared["directory"] + "/" + name], stdout=subprocess.PIPE) as transfer:
            with gzip.GzipFile(fileobj=transfer.stdout) as reader:
                actual = sparse_export(reader, directory / name)
            if transfer.wait() != 0 or actual != checksum:
                raise RuntimeError("Exported image checksum mismatch or transport failure")
        print(f"Verified {name}", flush=True)
    for index in range(args.runs):
        report = boot(args, directory, revision, parse_benchmark if bench else parse_smoke)
        filename = "report.json" if not index else f"report-{index + 1}.json"
        (directory / filename).write_text(json.dumps(report, indent=2) + "\n")
        print(json.dumps(report), flush=True)
    remote(args, "release-image", revision, run=Path(prepared["directory"]).name)
    for name in ("bzImage", "rootfs.ext2"):
        (directory / name).unlink()
    print(f"Released disposable images. Reports in {directory.name}", flush=True)


def boot(args, directory, revision, parse):
    print(f"Booting disposable VM with {args.accel}, timeout {args.timeout}s", flush=True)
    started = time.monotonic()
    try:
        result = subprocess.run(qemu_command(directory, args.accel), stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=args.timeout)
    except subprocess.TimeoutExpired:
        raise RuntimeError("VM timeout; disposable QEMU process stopped, test failed") from None
    output = result.stdout.decode(errors="replace")
    report = parse(output, result.returncode)
    if parse is parse_smoke:
        inventories = output.split("HOMESTEAD_INVENTORY ")[1:]
        if len(inventories) != 3:
            raise RuntimeError("Expected root, diagnostic and unprivileged inventories")
        for item in inventories:
            inventory, _ = json.JSONDecoder().raw_decode(item)
            validate_inventory(inventory)
        report["validated_inventories"] = len(inventories)
    report.update(revision=revision, acceleration=args.accel, elapsed_seconds=round(time.monotonic() - started, 2))
    return report


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"Homestead: {error}", file=sys.stderr)
        sys.exit(1)
