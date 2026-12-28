#!/usr/bin/env python3
"""Build or authenticate local Homestead EFI media. Operates on new regular files only."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tarfile
import time
import uuid
import zlib

import homestead
from verified_boot import canonical, digest, fingerprint, plain, validated_report

ROOT = homestead.ROOT
ARTIFACTS = ROOT / ".artifacts"
WORK = "/workspace/homestead-dev/efi"
CORE = "9b5fcb1b190b23268a3dd8fe4f4068ebfbee75bbd4cd042b755b6022929a07ae"
ANCHOR = "d9f6c6504083f6eaee0aa172efdf7bfcca5bf7ba99ba83c92e5b6725f4b0a6d9"
GENERATION = 6
DOMAIN = b"homestead/efi-media/ed25519/v1\0"
PROFILES = ("generic", "apple-t2-compat", "lupercal")
RECIPE = ("boot_defconfig", "generic.config", "tools.sh", "kernel.sh", "image.py", "sources.py",
          "firewall.conf", "offline.nft", "init", "qa", "qa.service", "loader.cfg", "grub.cfg",
          "genimage.cfg", "shutdown", "settings.sh", "settings.rs", "check-settings")
T2 = ("kernel.config", "patches.sha256", "firmware.sha256", "version", "hardware.json",
      "services.config", "services.sh", "services.sha256", "services.py", "install",
      "homestead-link", "homestead-bluetooth.service", "homestead-wifi@.service", "check")
PACKAGE = "apple-t2-compat-1.1.0.tar"
FILES = {"homestead.img", "manifest.json", "manifest.json.sig", "grub.pub"}
RECEIPT = ("media.json", "media.sig", "media.pub")
MIB = 2**20


def inputs(apple, lupercal=False):
    files = {name:ROOT / "efi" / name for name in RECIPE}
    if lupercal:
        files["lupercal.json"] = ROOT / "efi/lupercal.json"
    if apple:
        files.update({"apple-t2-compat/" + name:ROOT / "efi/apple-t2-compat" / name for name in T2})
    files["settings-v1.json"] = ROOT / "schemas/settings-v1.json"
    files["prepare.py"] = ROOT / "native/boot/prepare.py"
    files["builder.py"] = ROOT / "scripts/builder.py"
    files["recipe.json"] = ROOT / "build/recipe.json"
    return {name:plain(path, MIB) for name, path in files.items()}


def recipe(data):
    return fingerprint(canonical({name:fingerprint(content) for name, content in data.items()}))


def stage(args, directory, data):
    revision, _ = homestead.inputs()
    if revision != CORE:
        raise ValueError("Core inputs differ from the verified Phase 5 revision")
    prepared, reports = homestead.checked_build(args, revision)
    path = ARTIFACTS / reports["verified-boot"]["report"]
    source = validated_report(path, prepared, homestead.read_report(path / "report.json"), ANCHOR, GENERATION)
    if source["generation"] != GENERATION:
        raise ValueError("Unexpected Core generation")
    boot = plain(path / "boot.json", 8192)
    tree = plain(path / "verity.raw", 64 * MIB)
    if canonical(source) != boot or fingerprint(tree) != source["images"]["verity.raw"]:
        raise ValueError("Core changed during staging")
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w") as tar:
        for name, content in {**data, "boot.json":boot, "verity.raw":tree}.items():
            info = tarfile.TarInfo(name)
            info.size = len(content)
            tar.addfile(info, io.BytesIO(content))
    subprocess.run([*args.docker, "sh", "-ec",
                    'umask 077; mkdir -p "$1"; mkdir "$2"; mkdir "$2/code"; tar -xf - -C "$2/code"',
                    "efi", WORK + "/runs", directory], input=buf.getvalue(), check=True)
    return fingerprint(boot)


def sums(root, media):
    hashes = {name:fingerprint((root / name).read_bytes()) for name in RECEIPT}
    for profile, bundle in media["profiles"].items():
        hashes.update({profile + "/" + name:sha for name, sha in bundle["images"].items()})
    return "".join(f"{sha}  {name}\n" for name, sha in sorted(hashes.items())).encode()


def sign(root, media):
    # Independent offline measurement identity. Never load or serialize a release secret.
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat
    key = Ed25519PrivateKey.generate()
    pub = key.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)
    raw = canonical(media)
    sig = key.sign(DOMAIN + raw)
    del key
    for name, data in zip(RECEIPT, (raw, sig, pub)):
        with (root / name).open("xb") as f:
            f.write(data)
    (root / "SHA256SUMS").write_bytes(sums(root, media))
    return fingerprint(pub)


def authenticate(root, anchor):
    from cryptography.exceptions import InvalidSignature
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
    raw, sig, pub = (plain(root / name, limit) for name, limit in zip(RECEIPT, (65536, 64, 32)))
    if not digest(anchor) or fingerprint(pub) != anchor or len(pub) != 32:
        raise ValueError("Untrusted EFI identity")
    try:
        Ed25519PublicKey.from_public_bytes(pub).verify(sig, DOMAIN + raw)
    except InvalidSignature:
        raise ValueError("Invalid EFI signature") from None
    media = json.loads(raw)
    if (canonical(media) != raw or media["schema"] != "homestead-efi-media-v1"
            or media["core"] != CORE or media["generation"] != GENERATION
            or media["anchor"] != ANCHOR or not digest(media["core_manifest"])
            or not set(media["profiles"]) or not set(media["profiles"]) <= set(PROFILES)):
        raise ValueError("Unexpected EFI receipt or Core generation")
    return media


def root_bytes(manifest):
    if "packed_core" not in manifest:
        return 4096 * MIB  # archived generation 6 media
    layout = manifest["packed_core"]
    runs = layout["runs_256k"]
    if (not isinstance(runs, list) or not 1 <= len(runs) <= 1024
            or any(type(n) is not int or not n for n in runs)
            or runs[0] < 0 or any(a*b > 0 for a,b in zip(runs, runs[1:]))
            or sum(map(abs, runs)) != 16384
            or sum(max(n, 0) for n in runs) * (MIB // 4) != layout["bytes"]
            or manifest["verity"]["data_blocks"] != 1048576):
        raise ValueError("Invalid packed Core geometry")
    return layout["bytes"]


def check_expansion(stream, layout):
    """Hash exactly the bytes the guest exposes to the original verity tree."""
    digest = hashlib.sha256()
    zero = bytes(MIB // 4)
    for n in layout["runs_256k"]:
        for _ in range(abs(n)):
            data = stream.read(len(zero)) if n > 0 else zero
            if len(data) != len(zero):
                raise ValueError("Truncated packed Core")
            digest.update(data)
    if digest.hexdigest() != layout["original_sha256"]:
        raise ValueError("Packed Core reconstruction mismatch")


def gpt(stream, pins, data_bytes=4096 * MIB):
    """Cross-check both GPT copies and return byte ranges from the signed GUIDs."""
    length = stream.seek(0, os.SEEK_END)
    last = length // 512 - 1
    stream.seek(0)
    mbr = stream.read(512)
    if length % 512 or mbr[450] != 0xee or mbr[510:] != b"\x55\xaa":
        raise ValueError("Missing protective MBR")
    primary = None
    for here, other in ((1, last), (last, 1)):
        stream.seek(here * 512)
        h = bytearray(stream.read(92))
        crc = struct.unpack_from("<I", h, 16)[0]
        h[16:20] = bytes(4)
        lba, count, size, cksum = struct.unpack_from("<QIII", h, 72)
        if (h[:8] != b"EFI PART" or struct.unpack_from("<I", h, 12)[0] != 92
                or zlib.crc32(h) != crc or struct.unpack_from("<QQ", h, 24) != (here, other)
                or str(uuid.UUID(bytes_le=bytes(h[56:72]))) != pins["DISK_GUID"]
                or (count, size) != (128, 128) or lba != (2 if here == 1 else last - 32)):
            raise ValueError("Invalid GPT header")
        stream.seek(lba * 512)
        entries = stream.read(count * size)
        if zlib.crc32(entries) != cksum or (primary is not None and primary != entries):
            raise ValueError("Invalid GPT partition array")
        primary = entries
    table = {}
    end = 34
    for i, part in enumerate(("ESP", "DATA", "HASH", "KIT")):
        entry = entries[i*128:(i+1)*128]
        first, final = struct.unpack_from("<QQ", entry, 32)
        expected = ("c12a7328-f81f-11d2-ba4b-00a0c93ec93b" if i == 0 else
                    "0fc63daf-8483-4772-8e79-3d69d8477de4")
        if (str(uuid.UUID(bytes_le=entry[:16])) != expected
                or str(uuid.UUID(bytes_le=entry[16:32])) != pins[part + "_GUID"]
                or struct.unpack_from("<Q", entry, 48)[0] != (1 << 60 | 1 << 63)
                or not end <= first <= final < last - 32):
            raise ValueError("Unexpected GPT partition")
        end = final + 1
        table[part] = (first * 512, (end - first) * 512)
    stream.seek(table["ESP"][0])
    fat = stream.read(512)
    if (any(entries[512:]) or table["ESP"] != (MIB, 64 * MIB) or fat[82:90] != b"FAT32   "
            or fat[510:] != b"\x55\xaa" or table["DATA"][1] != data_bytes):
        raise ValueError("Wrong ESP or root layout")
    return table


def inspect_disk(path, manifest):
    total = hashlib.sha256()
    with path.open("rb") as stream:
        table = gpt(stream, manifest["gpt"], root_bytes(manifest))
        if "packed_core" in manifest:
            stream.seek(table["DATA"][0])
            check_expansion(stream, manifest["packed_core"])
        stream.seek(table["ESP"][0] + 67)
        if stream.read(4)[::-1].hex().upper() != manifest["fat"]:
            raise ValueError("Wrong boot filesystem ID")
        stream.seek(0)
        for key, name in zip(("DATA", "HASH", "KIT"), ("rootfs.ext2", "verity.raw", "hardware.raw")):
            start, size = table[key]
            total.update(stream.read(start - stream.tell()))
            result = hashlib.sha256()
            while size:
                data = stream.read(min(size, 4 * MIB))
                if not data:
                    raise ValueError("Truncated partition")
                total.update(data)
                result.update(data)
                size -= len(data)
            if result.hexdigest() != manifest["components"][name]:
                raise ValueError("Changed EFI partition " + key)
        total.update(stream.read())
    return total.hexdigest()


def verify(root, anchor, current=False, selection=None):
    if root.is_symlink() or not root.is_dir():
        raise ValueError("Expected a regular media directory")
    media = authenticate(root, anchor)
    profiles = media["profiles"]
    if current and media["recipe"] != recipe(inputs(PROFILES[1] in profiles, PROFILES[2] in profiles)):
        raise ValueError("Rebuild after a change to the EFI recipe")
    if plain(root / "SHA256SUMS", 4096) != sums(root, media):
        raise ValueError("Changed EFI checksum list")
    if selection is not None:
        if selection not in media["profiles"]:
            raise ValueError("Requested profile is absent from the signed EFI receipt")
        media = {**media, "profiles":{selection:media["profiles"][selection]}}
    for name, profile in media["profiles"].items():
        directory = root / name
        package = PACKAGE
        if not current and "apple-t2-compat-1.0.0.tar" in profile["images"]:
            package = "apple-t2-compat-1.0.0.tar"  # archived first acceptance
        expected = FILES | ({package} if name == PROFILES[1] else set())
        if directory.is_symlink() or set(profile["images"]) != expected:
            raise ValueError("Incomplete EFI export")
        manifest = json.loads(plain(directory / "manifest.json", 65536))
        if (manifest["schema"] != "homestead-efi-v1" or manifest["profile"] != name
                or manifest["hardware"]["name"] != name or manifest["core_revision"] != CORE
                or manifest["core_generation"] != GENERATION
                or manifest["core_manifest_sha256"] != media["core_manifest"]):
            raise ValueError("Mixed or stale EFI manifest")
        if current and "packed_core" not in manifest:
            raise ValueError("Missing packed Core")
        if "packed_core" in manifest and sum((directory / f).stat().st_size for f in expected) >= 1_000_000_000:
            raise ValueError("Edition export must be below 1 GB")
        for filename in expected:
            path = directory / filename
            if path.is_symlink() or not path.is_file():
                raise ValueError("Expected a regular EFI file")
            if filename == "homestead.img":
                actual = inspect_disk(path, manifest)
            else:
                with path.open("rb") as f:
                    actual = hashlib.file_digest(f, "sha256").hexdigest()
            if actual != profile["images"][filename]:
                raise ValueError("Changed EFI output " + filename)
    return media


def build(args):
    selected = {"both":PROFILES[:2], "machines":PROFILES[1:], "all":PROFILES}.get(args.profile, (args.profile,))
    data = inputs(PROFILES[1] in selected, PROFILES[2] in selected)
    args.profile = "core"
    args.anchor, args.generation = ANCHOR, GENERATION
    args.workspace, args.container, args.key_id = "/workspace", "homestead-builder", None
    args.docker = [*homestead.docker_command(args), "exec", "-i", "-u", "builder", args.container]
    if ARTIFACTS.is_symlink():
        raise ValueError("Unexpected linked artifact directory")
    root = ARTIFACTS / f"efi-{time.time_ns()}"
    root.mkdir(mode=0o700)
    directory = WORK + "/runs/" + root.name
    print("Private EFI run", root.relative_to(ROOT), flush=True)
    core_manifest = stage(args, directory, data)
    media = dict(schema="homestead-efi-media-v1", core=CORE, core_manifest=core_manifest,
                 anchor=ANCHOR, generation=GENERATION, recipe=recipe(data), profiles={})
    for name in selected:
        path = root / name
        path.mkdir()
        command = [*args.docker, "sh", "-ec",
                   'cd "$1/code"; shift; umask 022; exec /usr/bin/python3 -B image.py "$@"',
                   "efi", directory, name]
        if args.fetch:
            command.append("--fetch")
        with (path / "builder.log").open("xb") as log:
            result = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT)
        if result.returncode:
            raise RuntimeError(f"See {path}/builder.log and {directory}/{name}/build.log in the builder")
        info = json.loads(subprocess.check_output([*args.docker, "cat", directory + "/" + name + "/result.json"]))
        if info["directory"] != directory + "/" + name + "/export":
            raise ValueError("Unexpected EFI output location")
        homestead.transfer_images(args, info, path, FILES | ({PACKAGE} if name == PROFILES[1] else set()))
        del info["directory"]
        media["profiles"][name] = info
    anchor = sign(root, media)
    verified = verify(root, anchor, current=True)
    print(json.dumps({"directory":str(root.relative_to(ROOT)), "anchor":anchor, "profiles":selected}), flush=True)
    if args.accept:
        import efi_vm
        args.directory, args.anchor = root, anchor
        efi_vm.test(args, verified)


def main():
    os.umask(0o077)
    cli = argparse.ArgumentParser(description=__doc__)
    sub = cli.add_subparsers(dest="action", required=True)
    p = sub.add_parser("build")
    p.add_argument("--docker-context", default="desktop-linux")
    p.add_argument("--profile", choices=(*PROFILES, "both", "machines", "all"), default="both")
    p.add_argument("--fetch", action="store_true", help="allow small pinned HTTPS downloads on cache miss")
    p.add_argument("--accept", action="store_true", help="test fresh exports with firmware and enforce the boot budget")
    build_parser = p
    for action in ("verify", "test"):
        p = sub.add_parser(action)
        if action == "verify":
            p.add_argument("--evidence", type=Path, help="check an existing firmware report and its logs")
            p.add_argument("--evidence-sha256")
        p.add_argument("directory", type=Path)
        p.add_argument("--profile", choices=PROFILES, help="verify only this signed profile")
        p.add_argument("--anchor", required=True, help="independently recorded build fingerprint")
    for parser in (build_parser, p):
        parser.add_argument("--firmware", type=Path, default=Path("/opt/local/share/qemu"))
        parser.add_argument("--accel", choices=("hvf", "kvm", "tcg"),
                       default="hvf" if sys.platform == "darwin" else "kvm")
    args = cli.parse_args()
    if args.action == "build":
        build(args)
    else:
        media = verify(args.directory, args.anchor, current=args.action == "test", selection=args.profile)
        if args.action == "test":
            import efi_vm
            efi_vm.test(args, media)
        elif args.evidence or args.evidence_sha256:
            if not (args.evidence and args.evidence_sha256):
                cli.error("Supply both --evidence and --evidence-sha256")
            import efi_vm
            efi_vm.recheck(args.evidence, args.evidence_sha256, media, args.anchor)
        print(json.dumps({"verified":list(media["profiles"]), "core":media["core"]}))


if __name__ == "__main__":
    main()
