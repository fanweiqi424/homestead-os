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


def inputs(root=ROOT, tests=False, profile="core"):
    if profile not in ("core", "engineering"):
        raise ValueError("Unknown build profile")
    config = root / ("build/core_defconfig" if profile == "core" else "homestead_defconfig")
    files = [config, root / "build/recipe.json",
             root / "scripts/builder.py", root / "scripts/guest_smoke.py"]
    for directory in ("homestead-kernel", "homestead-overlay", "native"):
        files.extend(p for p in (root / directory).rglob("*") if not p.is_dir())
    if tests:
        files.extend([root / "homestead_defconfig", root / "build/core_defconfig"])
        for pattern in ("tests/*.py", "tests/*.cpp", "scripts/*.py", "scripts/*.rs", "schemas/*.json"):
            files.extend(f for f in root.glob(pattern) if f not in files)
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        info = tarfile.TarInfo("build/profile")
        info.size = len(profile)
        tar.addfile(info, io.BytesIO(profile.encode()))
        for p in sorted(set(files)):
            if p.is_symlink() or not p.is_file():
                raise ValueError("Build inputs must be regular files")
            if set(p.parts) & {"__pycache__", "vendor", "target", ".cargo"} or p.suffix == ".pyc":
                continue
            name = p.relative_to(root).as_posix()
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
    if action == "sdk":
        command += ["--media-revision", hashlib.sha256(payload).hexdigest()]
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
    if args.action == "sdk-test":
        print(sample.decode().strip())
        return
    if args.action == "lock":
        if not sample.startswith(b"# This file is automatically @generated by Cargo."):
            raise RuntimeError("Invalid Cargo lock output")
        (ROOT / "native/package/homestead-core/src/Cargo.lock").write_bytes(sample)
        return
    validate_inventory(json.loads(sample))
    print("Native tests, C++ ASan/UBSan and fixture schema validation passed")


def qemu_command(directory, accel, sdk=False, cycle=0):
    cmd = ["qemu-system-x86_64", "-M", "pc", "-accel", accel,
            "-cpu", "host" if accel in {"hvf", "kvm"} else "max", "-smp", "4", "-m", "4096",
            "-kernel", str(directory / "bzImage"),
            "-drive", f"file={directory / 'rootfs.ext2'},if=virtio,format=raw,snapshot=on",
            "-append", "rootwait root=/dev/vda console=ttyS0 homestead.profile=offline-vm homestead.test=1",
            "-nic", "none", "-nographic", "-monitor", "none", "-no-reboot"]
    if cycle:
        if cycle not in (1, 2, 3) or sdk:
            raise ValueError("Invalid recovery cycle")
        cmd[cmd.index("-drive") + 1] = f"file={directory / 'cycle.qcow2'},if=virtio,format=qcow2"
        cmd[cmd.index("-append") + 1] += f" homestead.cycle={cycle}"
        if cycle == 3:
            cmd[cmd.index("-append") + 1] += " homestead.recovery=safe"
    if sdk:
        cmd[cmd.index("-append") + 1] += " homestead.sdk=1"
        cmd.extend(["-drive", f"file={directory / 'native-sdk.ext2'},if=virtio,format=raw,readonly=on"])
    return cmd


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

CORE_CHECKS = {"core_first_boot", "core_driver", "core_unprivileged", "core_install",
               "core_service", "core_config", "core_update", "core_rollback", "core_remove", "core_recovery"}
EXPECTED_SMOKE_CHECKS |= CORE_CHECKS
EXPECTED_SMOKE_CHECKS |= {"hardware_diagnostics", "hardware_storage_metadata", "hardware_vm_diagnostic"}


SDK_CHECKS = {"sdk_install", "sdk_import", "sdk_rebuild", "sdk_detached"}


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
             and set(checks) == required and all(v is True for v in checks.values()))
    if returncode != 0 or not valid or "Power down" not in output.split(prefix)[-1]:
        failed = sorted(k for k in required if checks.get(k) is not True) if isinstance(checks, dict) else []
        details = reports[0].get("hardware", {}).get("tools", {}) if reports else {}
        probes = [k for k in ("lscpu", "lsblk", "findmnt", "lspci", "numactl", "lstopo-no-graphics",
                              "ip", "systemd-detect-virt") if k in details and details[k].get("status") != "ok"]
        codes = [v for k in ("core_error", "core_code", "error_type") if reports and
                 isinstance(v := reports[0].get(k), str) and re.fullmatch(r"[a-zA-Z_]{1,64}", v)]
        codes.extend(re.findall(r"CORE_ERROR ([a-z_]{1,64})\b", output)[:2])
        raise RuntimeError(f"VM smoke failed: diagnostics={codes}, exit={returncode}, reports={len(reports)}, failed_checks={failed}, failed_probes={probes}, power_down={'Power down' in output}")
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


def parse_cycle(output, code, phase):
    parts = output.split("HOMESTEAD_CYCLE ")
    if code or len(parts) != 2 or "Power down" not in parts[1]:
        raise RuntimeError(f"Recovery boot {phase} failed or did not power down")
    value, _ = json.JSONDecoder().raw_decode(parts[1])
    if value != {"phase": str(phase), "passed": True, "error": None} or value["passed"] is not True:
        raise RuntimeError(f"Recovery boot {phase} did not pass")
    return value


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("action", choices=["doctor", "bootstrap", "sync", "build", "sdk", "trust", "trust-init", "trust-rollover", "trust-retire", "smoke", "benchmark", "cycle", "test", "native-test", "fmt", "lock", "sdk-test"])
    p.add_argument("--container", default="homestead-builder")
    p.add_argument("--docker-context", help="Select a Docker context without changing the host default")
    p.add_argument("--workspace", default="/workspace")
    p.add_argument("--profile", choices=("core", "engineering"), default="core")
    p.add_argument("--accel", choices=["hvf", "kvm", "tcg"], default="hvf" if platform.system() == "Darwin" else "kvm")
    p.add_argument("--timeout", type=int, default=240)
    p.add_argument("--revision", help="Smoke-test an already built input revision")
    p.add_argument("--key-id", help="SHA-256 of a release public key for explicit trust management")
    p.add_argument("--sdk", action="store_true", help="Attach optional read-only development media for smoke")
    p.add_argument("--runs", type=int, choices=range(1, 11), default=1)
    args = p.parse_args()
    if args.key_id and (args.action not in {"trust-init", "trust-rollover", "trust-retire"} or not re.fullmatch("[0-9a-f]{64}", args.key_id)):
        p.error("--key-id requires an explicit trust operation and the complete public key fingerprint")
    if args.action == "cycle" and args.runs != 1:
        p.error("cycle automatically performs three boots")
    if args.sdk and args.action != "smoke":
        p.error("--sdk requires smoke")
    if args.revision and (args.action not in {"smoke", "benchmark", "cycle", "sdk"} or not re.fullmatch("[a-f0-9]{64}", args.revision)):
        p.error("--revision requires smoke, benchmark, cycle or sdk and a complete input digest")
    if args.action in {"native-test", "fmt", "lock", "sdk-test"}:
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
    if args.action == "build" or args.action.startswith("trust"):
        print(json.dumps(remote(args, args.action, revision), indent=2))
        return
    if shutil.disk_usage(ROOT).free < 12 * 2**30:
        raise RuntimeError("At least 12 GiB free host space required for disposable VM artifacts")
    os.umask(0o077)
    bench = args.action == "benchmark"
    cycle = args.action == "cycle"
    prepared = (remote(args, "bench-image", revision, (ROOT / "scripts/guest_benchmark.rs").read_bytes())
                if bench else remote(args, "cycle-image" if cycle else "sdk-image" if args.sdk else "test-image", revision))
    print("Disposable test image prepared; exporting compressed images", flush=True)
    directory = ROOT / ".artifacts" / ("vm-" + str(time.time_ns()))
    directory.mkdir(parents=True)
    expected_media = {"rootfs.ext2", "bzImage"}
    if args.sdk:
        expected_media.add("native-sdk.ext2")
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
    if cycle:
        subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-F", "raw", "-b",
                        str(directory / "rootfs.ext2"), str(directory / "cycle.qcow2")], check=True)
        expected_media.add("cycle.qcow2")
    for index in range(3 if cycle else args.runs):
        phase = index + 1 if cycle else 0
        report = boot(args, directory, revision, parse_benchmark if bench else parse_smoke, phase)
        filename = "report.json" if not index else f"report-{index + 1}.json"
        (directory / filename).write_text(json.dumps(report, indent=2) + "\n")
        if bench or cycle:
            print(json.dumps(report), flush=True)
        else:
            print(f"Passed {len(report['checks'])} checks and {report['validated_inventories']} inventories "
                  f"in {report['elapsed_seconds']}s", flush=True)
    remote(args, "release-image", revision, run=Path(prepared["directory"]).name)
    for name in expected_media:
        (directory / name).unlink()
    print(f"Released disposable images. Reports in {directory.name}", flush=True)


def boot(args, directory, revision, parse, phase=0):
    print(f"Booting disposable VM with {args.accel}, timeout {args.timeout}s", flush=True)
    started = time.monotonic()
    try:
        result = subprocess.run(qemu_command(directory, args.accel, args.sdk, phase), stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=args.timeout)
    except subprocess.TimeoutExpired:
        raise RuntimeError("VM timeout; disposable QEMU process stopped, test failed") from None
    output = result.stdout.decode(errors="replace")
    report = (parse_cycle(output, result.returncode, phase) if phase else parse_smoke(output, result.returncode, args.sdk, args.profile == "core")
              if parse is parse_smoke else parse(output, result.returncode))
    if not phase and parse is parse_smoke:
        inventories = output.split("HOMESTEAD_INVENTORY ")[1:]
        if len(inventories) != 3:
            raise RuntimeError("Expected root, diagnostic and unprivileged inventories")
        for item in inventories:
            inventory, _ = json.JSONDecoder().raw_decode(item)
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
