"""Offline build-side packaging. No private material is placed in a bundle."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ABI = "x86_64-linux-gnu"


def run(*args):
    return subprocess.check_output(["openssl", *args], stderr=subprocess.DEVNULL)


def public_key(key):
    der = run("pkey", "-in", key, "-pubout", "-outform", "DER")
    if len(der) != 44 or not der.startswith(bytes.fromhex("302a300506032b6570032100")):
        raise ValueError("Expected an Ed25519 key")
    return der[-32:]


def generate_key(path):
    if path.exists():
        raise ValueError("Refusing to replace a key")
    run("genpkey", "-algorithm", "ED25519", "-out", path)
    path.chmod(0o600)


def sign(directory, key, manifest):
    name, version = manifest["name"], manifest["version"]
    if not re.fullmatch(r"[a-z][a-z0-9_.-]{0,63}", name) or not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise ValueError("Invalid component identity")
    manifests = directory / "manifests"
    manifests.mkdir(mode=0o755, parents=True, exist_ok=True)
    dest = manifests / f"{name}@{version}.json"
    if dest.exists() or dest.with_suffix(".sig").exists():
        raise ValueError("Manifest version already exists")
    payload = (json.dumps(manifest, sort_keys=True, separators=(",", ":"), allow_nan=False) + "\n").encode()
    with tempfile.NamedTemporaryFile() as message:
        message.write(payload)
        message.flush()
        signature = run("pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", message.name)
    with dest.with_suffix(".sig").open("xb") as sig:
        sig.write(signature)
    with dest.open("xb") as out:
        out.write(payload)
    return dest


def package(directory, key, metadata, entries):
    objects = directory / "objects"
    objects.mkdir(parents=True, exist_ok=True)
    files = []
    for path, source, executable in sorted(entries):
        if not source.is_file() or source.is_symlink():
            raise ValueError("Payloads must be regular files")
        with source.open("rb") as f:
            digest = hashlib.file_digest(f, "sha256").hexdigest()
            f.seek(0, os.SEEK_END)
            size = f.tell()
            dest = objects / digest
            if not dest.exists():
                f.seek(0)
                with dest.open("xb") as out:
                    shutil.copyfileobj(f, out)
                dest.chmod(0o444)
        files.append(dict(path=path, sha256=digest, size=size, executable=executable))
    manifest = dict(schema=1, abi=ABI, dependencies=[], version="1.0.0", kind="tool")
    manifest.update(metadata)
    manifest["files"] = files
    return sign(directory, key, manifest)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("metadata", type=Path)
    cli.add_argument("tree", type=Path)
    cli.add_argument("output", type=Path)
    cli.add_argument("--signing-key", type=Path, required=True)
    args = cli.parse_args()
    root = args.tree.resolve(strict=True)
    if any(p.resolve().is_relative_to(root) for p in [args.signing_key, args.output, args.metadata]):
        cli.error("Keep keys, metadata and output outside the payload tree")
    entries = []
    for p in sorted(root.rglob("*")):
        if p.is_symlink():
            cli.error("Symlinks are not supported in payloads")
        if p.is_file():
            entries.append((p.relative_to(root).as_posix(), p, bool(p.stat().st_mode & 0o111)))
    package(args.output, args.signing_key, json.loads(args.metadata.read_text()), entries)
