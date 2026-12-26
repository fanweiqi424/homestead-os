"""Install just the approved executables, new ELF dependencies and data."""
import hashlib
from pathlib import Path
import re
import shutil
import subprocess

from sources import APPLE, pins

PROGRAMS = ("wpa_supplicant", "wpa_cli", "bluetoothd", "bluetoothctl", "amixer", "aplay")
NOTICES = {"bluez5_utils-5.79": ("COPYING", "COPYING.LIB"), "wpa_supplicant-2.12": ("README",),
           "alsa-lib-1.2.13": ("COPYING",), "alsa-utils-1.2.13": ("COPYING",),
           "wireless-regdb-2026.09.03": ("LICENSE",), "libnl-3.11.0": ("COPYING",),
           "libglib2-2.82.5": ("COPYING",), "readline-8.2": ("COPYING",),
           "ncurses-6.4-20230603": ("COPYING",), "pcre2-10.49": ("LICENCE.md",)}


def bundle(tree, core, output):
    target = output / "target"
    kit = tree / "services"
    strip = core / "host/bin/x86_64-homestead-linux-gnu-strip"
    files, shared = {}, set()

    def put(source, dest, elf=False):
        path = tree / dest
        path.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(source, path)
        if elf:
            subprocess.run([core / "host/bin/patchelf", "--remove-rpath", path], check=True)
            subprocess.run([strip, "--strip-unneeded", path], check=True)
        files[str(dest)] = hashlib.sha256(path.read_bytes()).hexdigest()
        return path

    def unique(name):
        candidates = [p for p in target.rglob(name) if p.is_file() and not p.is_symlink()]
        if len(candidates) != 1:
            raise ValueError(f"Expected a single {name} in the services build")
        return candidates[0]

    queue = [(unique(name), Path("services/bin") / name) for name in PROGRAMS]
    while queue:
        source, dest = queue.pop()
        if str(dest) in files:
            continue
        path = put(source, dest, True)
        info = subprocess.check_output(["readelf", "-d", path], text=True)
        if re.search(r"\((RUNPATH|RPATH)\)", info):
            raise ValueError("Unexpected ELF search path")
        for name in re.findall(r"\(NEEDED\).*?\[([^\]]+)\]", info):
            if not re.fullmatch(r"[\w.+-]+", name):
                raise ValueError("Unsafe library name")
            if (core / "target/usr/lib" / name).is_file():
                shared.add(name)
                continue
            library = (target / "usr/lib" / name).resolve(strict=True)
            if not library.is_relative_to(target):
                raise ValueError("External service dependency")
            queue.append((library, Path("services/lib") / name))

    for name in ("regulatory.db", "regulatory.db.p7s"):
        put(unique(name), Path("lib/firmware") / name)
    put(unique("bluetooth.conf"), "services/bluetooth.conf")
    alsa = target / "usr/share/alsa"
    for src in sorted(alsa.rglob("*.conf")):
        if not src.is_symlink():
            put(src, Path("services/alsa") / src.relative_to(alsa))
    if not (kit / "alsa/alsa.conf").is_file():
        raise ValueError("Missing ALSA configuration")
    for package, notices in NOTICES.items():
        for name in notices:
            put(output / "build" / package / name, Path("services/licenses") / package / name)
    for name in ("homestead-bluetooth.service", "homestead-wifi@.service", "homestead-link"):
        put(APPLE / name, Path("services/bin" if name == "homestead-link" else "services") / name)
    return dict(sources=pins("services"), files=files, core_libraries=sorted(shared))
