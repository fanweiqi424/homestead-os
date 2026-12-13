"""Local, offline measured media checks for the Core VM. No private key is read or serialized."""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time

BASE = "console=ttyS0 homestead.profile=offline-vm"
ENTRIES = {
    "normal": BASE,
    "recovery": BASE + " homestead.recovery=safe",
    "check": BASE + " homestead.verify=qa",
    "check-recovery": BASE + " homestead.recovery=safe homestead.verify=qa",
}
MEDIA = ("bzImage", "rootfs.ext2", "initramfs.gz", "verity.raw")
METADATA = ("boot.json", "boot.sig", "boot.pub")
DOMAIN = b"homestead/boot-manifest/ed25519/v1\0"
CHECKS = {"signature", "wrong_anchor", "rollback_floor", "forged_entry", "changed_kernel",
          "changed_initramfs", "normal_boot", "damaged_data", "damaged_tree", "safe_recovery"}


def fingerprint(data):
    return hashlib.sha256(data).hexdigest()


def digest(value):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{64}", value) is not None


def canonical(manifest):
    return (json.dumps(manifest, sort_keys=True, separators=(",", ":"), allow_nan=False) + "\n").encode()


def plain(path, limit):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > limit:
        raise ValueError("Invalid boot input")
    return path.read_bytes()


def shape(manifest, minimum):
    if (not isinstance(manifest, dict) or set(manifest) != {"schema", "profile", "generation",
            "revision", "images", "entries", "verity", "trust"} or manifest["schema"] != "homestead-boot-v1"
            or manifest["trust"] != "ephemeral-offline-validation" or manifest["entries"] != ENTRIES
            or manifest["profile"] != "core" or not digest(manifest["revision"])
            or type(manifest["generation"]) is not int or type(minimum) is not int
            or not 1 <= minimum <= manifest["generation"] < 2**63):
        raise ValueError("Invalid boot manifest, entry, or generation")
    images = manifest["images"]
    v = manifest["verity"]
    if (not isinstance(images, dict) or set(images) != set(MEDIA) or not all(map(digest, images.values()))
            or not isinstance(v, dict) or set(v) != {"format", "hash", "root", "salt", "data_blocks", "block_size"}
            or not digest(v["root"]) or not digest(v["salt"]) or v["hash"] != "sha256"
            or any(type(v[name]) is not int or v[name] != expected for name, expected in
                   (("format", 1), ("block_size", 4096), ("data_blocks", 1048576)))):
        raise ValueError("Unexpected verified-root layout")


def sign(directory, prepared, revision, generation):
    # Use a fresh in-memory test identity. Pin the public fingerprint independently.
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat
    manifest = dict(schema="homestead-boot-v1", profile="core", generation=generation,
                    revision=revision, images=prepared["images"], entries=ENTRIES,
                    verity=prepared["verity"], trust="ephemeral-offline-validation")
    shape(manifest, generation)
    raw = canonical(manifest)
    private = Ed25519PrivateKey.generate()
    public = private.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)
    signature = private.sign(DOMAIN + raw)
    del private
    for name, data in zip(METADATA, (raw, signature, public)):
        with (directory / name).open("xb") as f:
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
    return fingerprint(public)


def authenticate(raw, signature, public, anchor, minimum):
    from cryptography.exceptions import InvalidSignature
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
    if not digest(anchor) or len(public) != 32 or fingerprint(public) != anchor or len(signature) != 64:
        raise ValueError("Untrusted boot identity")
    try:
        Ed25519PublicKey.from_public_bytes(public).verify(signature, DOMAIN + raw)
    except InvalidSignature:
        raise ValueError("Invalid signature") from None
    value = json.loads(raw)
    shape(value, minimum)
    if canonical(value) != raw:
        raise ValueError("Manifest must have one canonical encoding")
    return value


def bundle(directory, anchor, minimum):
    if directory.is_symlink() or not directory.is_dir():
        raise ValueError("Expected a regular boot directory")
    return authenticate(*(plain(directory / name, size) for name, size in
                          zip(METADATA, (8192, 64, 32))), anchor, minimum)


def verify_file(directory, manifest, name):
    path = directory / name
    if name not in MEDIA or path.is_symlink() or not path.is_file():
        raise ValueError("Invalid boot media")
    with path.open("rb") as f:
        if hashlib.file_digest(f, "sha256").hexdigest() != manifest["images"][name]:
            raise ValueError("Boot media digest mismatch")


def verify(directory, anchor, minimum):
    manifest = bundle(directory, anchor, minimum)
    for name in MEDIA:
        verify_file(directory, manifest, name)
    return manifest


def command(directory, manifest, entry, accel, damaged=None):
    if entry not in ENTRIES or manifest["entries"] != ENTRIES or accel not in ("hvf", "kvm", "tcg"):
        raise ValueError("Unknown boot mode")
    if damaged not in (None, "rootfs.ext2", "verity.raw") or (damaged and entry != "check"):
        raise ValueError("Invalid test disk")
    if "," in str(directory):
        raise ValueError("Ambiguous QEMU path")
    cmd = ["qemu-system-x86_64", "-M", "pc", "-accel", accel,
           "-cpu", "host" if accel in {"hvf", "kvm"} else "max", "-smp", "4", "-m", "4096",
           "-kernel", str(directory / "bzImage"), "-initrd", str(directory / "initramfs.gz"),
           "-append", manifest["entries"][entry], "-nic", "none", "-nographic", "-monitor", "none", "-no-reboot"]
    for name in ("rootfs.ext2", "verity.raw"):
        disk, fmt = (directory / "fault.qcow2", "qcow2") if name == damaged else (directory / name, "raw")
        cmd.extend(["-drive", f"file={disk},if=virtio,format={fmt},readonly=on"])
    return cmd


def boot(args, directory, anchor, minimum, entry, damaged=None):
    # The normal loader checks every byte first. The two deliberate fault tests
    # add a throwaway, read-only overlay *after* host checks to exercise the kernel.
    manifest = verify(directory, anchor, minimum)
    problem = directory / "fault.qcow2"
    if damaged:
        if problem.exists() or problem.is_symlink():
            raise ValueError("Fault overlay already exists")
        subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-F", "raw", "-b",
                        str((directory / damaged).resolve()), str(problem)], check=True)
        subprocess.run(["qemu-io", "-f", "qcow2", "-c", "write -P 0x35 0 4096", str(problem)],
                       check=True, stdout=subprocess.DEVNULL)
    result = subprocess.run(command(directory, manifest, entry, args.accel, damaged),
                            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, timeout=args.timeout)
    output = result.stdout.decode(errors="replace")
    codes = re.findall(r"HOMESTEAD_VERITY ([a-z-]{1,32})\b", output)
    expect = ["reject-corrupt"] if damaged else ["mapped", "recovered" if entry == "check-recovery" else "healthy"]
    if result.returncode or codes != expect or "Power down" not in output.split("HOMESTEAD_VERITY ")[-1]:
        raise RuntimeError(f"Verified boot failed on {damaged or entry}, exit={result.returncode}, codes={codes}")
    if damaged:
        problem.unlink()
    print("Passed verified boot", damaged or entry, flush=True)


def must_reject(function, *args):
    try:
        function(*args)
    except ValueError:
        return True
    raise RuntimeError("A modified or stale boot input was accepted")


def evaluate(args, directory, prepared, revision):
    started = time.monotonic()
    generation = args.generation
    anchor = sign(directory, prepared, revision, generation)
    manifest = verify(directory, anchor, generation)
    checks = {"signature": True}
    checks["wrong_anchor"] = must_reject(bundle, directory, fingerprint(b"untrusted"), generation)
    checks["rollback_floor"] = must_reject(bundle, directory, anchor, generation + 1)
    sig, pub = (directory / "boot.sig").read_bytes(), (directory / "boot.pub").read_bytes()
    raw = canonical(manifest).replace(b"console=ttyS0", b"init=/bin/sh")
    checks["forged_entry"] = must_reject(authenticate, raw, sig, pub, anchor, generation)
    with tempfile.TemporaryDirectory(dir=directory) as tmp:
        for name, key in (("bzImage", "changed_kernel"), ("initramfs.gz", "changed_initramfs")):
            (Path(tmp) / name).write_bytes(b"modified")
            checks[key] = must_reject(verify_file, Path(tmp), manifest, name)
    for entry, bad, key in (("check", None, "normal_boot"), ("check", "rootfs.ext2", "damaged_data"),
                            ("check", "verity.raw", "damaged_tree"), ("check-recovery", None, "safe_recovery")):
        boot(args, directory, anchor, generation, entry, bad)
        checks[key] = True
    return dict(suite="verified-boot", profile="core", revision=revision, generation=generation,
                checks=checks, anchor=anchor, passed=True, acceleration=args.accel,
                elapsed_seconds=round(time.monotonic() - started, 2))


def validated_report(directory, prepared, report, anchor, minimum):
    if (report.get("suite") != "verified-boot" or report.get("passed") is not True
            or not isinstance(report.get("checks"), dict) or set(report["checks"]) != CHECKS
            or any(v is not True for v in report["checks"].values())):
        raise ValueError("Incomplete boot verification")
    if (report.get("anchor") != anchor or type(report.get("generation")) is not int
            or not digest(anchor) or type(minimum) is not int):
        raise ValueError("Missing or mismatched external boot trust")
    manifest = bundle(directory, anchor, minimum)
    if (manifest["revision"] != prepared["revision"] or manifest["generation"] != report["generation"]
            or {n: manifest["images"][n] for n in ("bzImage", "rootfs.ext2")} != prepared["images"]):
        raise ValueError("Verified media mismatch")
    for name in ("verity.raw", "initramfs.gz"):
        verify_file(directory, manifest, name)
    return manifest


def stage(source, destination, prepared, report, anchor, minimum):
    manifest = validated_report(source, prepared, report, anchor, minimum)
    for name in (*METADATA, "initramfs.gz", "verity.raw"):
        with (source / name).open("rb") as src, (destination / name).open("xb") as dst:
            shutil.copyfileobj(src, dst)
            dst.flush()
            os.fsync(dst.fileno())
    if verify(destination, anchor, minimum) != manifest:
        raise ValueError("Verified boot manifest changed during transfer")
    return manifest
