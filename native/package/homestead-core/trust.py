"""Offline builder release signing. Call under the shared builder lock."""
import hashlib
import json
import os
from pathlib import Path
import stat
import tempfile

from bundle import generate_key, public_key

MAX_KEYS = 16


def identity(public):
    if len(public) != 32:
        raise ValueError("Invalid release public key")
    return hashlib.sha256(public).hexdigest()


def check_private(path, directory=False):
    meta = path.lstat()
    kind = stat.S_ISDIR if directory else stat.S_ISREG
    if (not kind(meta.st_mode) or meta.st_uid != os.getuid() or meta.st_mode & 0o077
            or (not directory and meta.st_nlink != 1)):
        raise ValueError("Unsafe release trust permissions")


def sync(path):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def load(root):
    check_private(root, directory=True)
    index = root / "trust.json"
    check_private(index)
    data = json.loads(index.read_bytes())
    if data.get("version") != 1 or not 1 <= len(data["keys"]) <= MAX_KEYS:
        raise ValueError("Invalid release trust record")
    keys = {k: bytes.fromhex(v) for k, v in data["keys"].items()}
    if any(identity(v) != k for k, v in keys.items()) or data["active"] not in keys:
        raise ValueError("Invalid release identity")
    key = root / (data["active"] + ".key")
    check_private(key)
    if public_key(key) != keys[data["active"]]:
        raise ValueError("Active release signing key mismatch")
    return key, keys


def save(root, active, keys):
    data = dict(version=1, active=active, keys={k: v.hex() for k, v in keys.items()})
    with tempfile.NamedTemporaryFile(dir=root, delete=False) as tmp:
        tmp.write(json.dumps(data, sort_keys=True).encode() + b"\n")
        tmp.flush()
        os.fsync(tmp.fileno())
    os.replace(tmp.name, root / "trust.json")
    sync(root)


def issue(root, keys):
    if len(keys) >= MAX_KEYS:
        raise ValueError("Retire a reviewed release key before rollover")
    with tempfile.TemporaryDirectory(dir=root) as scratch:
        path = Path(scratch) / "signing.key"
        generate_key(path)
        public = public_key(path)
        active = identity(public)
        sync(path)
        # Link without replacing any pre-existing signing key. The new index
        # is the only commit point. An interrupted rollover leaves the old one.
        os.link(path, root / (active + ".key"))
    sync(root)
    save(root, active, {**keys, active: public})


def initialize(root, previous=None, expected=None):
    if root.exists() or root.is_symlink():
        raise ValueError("Trust already initialized")
    keys = {}
    if previous is not None or expected is not None:
        if previous is None or previous.is_symlink() or not previous.is_file():
            raise ValueError("Missing public key for migration")
        public = previous.read_bytes()
        if identity(public) != expected:
            raise ValueError("Pin the previous image public key before migration")
        keys[expected] = public
    with tempfile.TemporaryDirectory(dir=root.parent) as scratch:
        staging = Path(scratch) / "trust"
        staging.mkdir(mode=0o700)
        issue(staging, keys)
        if root.exists() or root.is_symlink():
            raise ValueError("Trust already initialized")
        staging.rename(root)
        sync(root.parent)


def rollover(root, expected):
    key, keys = load(root)
    if key.stem != expected:
        raise ValueError("Pin the current public key before rollover")
    issue(root, keys)


def retire(root, expected):
    key, keys = load(root)
    if expected == key.stem or expected not in keys:
        raise ValueError("Only an accepted inactive key can be retired")
    del keys[expected]
    save(root, key.stem, keys)


def summary(root):
    key, keys = load(root)
    return {"active": key.stem, "accepted": sorted(keys)}
