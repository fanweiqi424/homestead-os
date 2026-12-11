#!/usr/bin/env python3
"""Reproducible Homestead development entry point; Python standard library only."""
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


def inputs(root=ROOT):
    files = [root / "homestead_defconfig", root / "build/recipe.json",
             root / "scripts/builder.py", root / "scripts/guest_smoke.py"]
    for directory in ("homestead-kernel", "homestead-overlay"):
        files.extend(p for p in (root / directory).rglob("*") if not p.is_dir())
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


def remote(args, action, revision=None, payload=None):
    command = docker_command(args) + ["exec", "-i", "-u", "builder", args.container,
               "python3", "-c", (ROOT / "scripts/builder.py").read_text(),
               action, "--workspace", args.workspace, "--recipe", (ROOT / "build/recipe.json").read_text()]
    if revision:
        command += ["--revision", revision]
    result = subprocess.run(command, input=payload, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if result.returncode:
        # Builder diagnostics contain no configuration or raw build output.
        sys.stderr.buffer.write(result.stderr)
        raise RuntimeError(f"Builder {action} failed")
    return json.loads(result.stdout)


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
    if returncode != 0 or len(reports) != 1 or not reports[0].get("passed") or "Power down" not in output:
        failed = [k for r in reports for k, v in r.get("checks", {}).items() if v is False]
        raise RuntimeError(f"VM smoke failed: exit={returncode}, reports={len(reports)}, failed_checks={failed}, power_down={'Power down' in output}")
    return reports[0]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("action", choices=["doctor", "bootstrap", "sync", "build", "smoke", "test"])
    p.add_argument("--container", default="homestead-builder")
    p.add_argument("--docker-context", help="Select a Docker context without changing the host default")
    p.add_argument("--workspace", default="/workspace")
    p.add_argument("--accel", choices=["hvf", "kvm", "tcg"], default="hvf" if platform.system() == "Darwin" else "kvm")
    p.add_argument("--timeout", type=int, default=240)
    p.add_argument("--revision", help="Smoke-test an already built input revision")
    args = p.parse_args()
    if args.revision and (args.action != "smoke" or not re.fullmatch("[a-f0-9]{64}", args.revision)):
        p.error("--revision requires smoke and a complete input digest")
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
    prepared = remote(args, "test-image", revision)
    print("Disposable test image prepared; exporting compressed images", flush=True)
    directory = ROOT / ".artifacts" / ("vm-" + str(time.time_ns()))
    directory.mkdir(parents=True)
    for name, checksum in prepared["images"].items():
        with subprocess.Popen(docker_command(args) + ["exec", "-u", "builder", args.container,
                               "gzip", "-1", "-c", prepared["directory"] + "/" + name], stdout=subprocess.PIPE) as transfer:
            with gzip.GzipFile(fileobj=transfer.stdout) as reader:
                actual = sparse_export(reader, directory / name)
            if transfer.wait() != 0 or actual != checksum:
                raise RuntimeError("Exported image checksum mismatch or transport failure")
        print(f"Verified {name}", flush=True)
    print(f"Booting disposable VM with {args.accel}; timeout {args.timeout}s", flush=True)
    started = time.monotonic()
    try:
        result = subprocess.run(qemu_command(directory, args.accel), stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=args.timeout)
    except subprocess.TimeoutExpired:
        raise RuntimeError("VM timeout; disposable QEMU process stopped, test failed") from None
    report = parse_smoke(result.stdout.decode(errors="replace"), result.returncode)
    report.update(revision=revision, acceleration=args.accel, elapsed_seconds=round(time.monotonic() - started, 2))
    (directory / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"Homestead: {error}", file=sys.stderr)
        sys.exit(1)
