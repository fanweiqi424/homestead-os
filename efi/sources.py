"""Small, individually pinned development downloads. No driver or firmware installers."""
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

CACHE = Path("/workspace/homestead-dev/efi/downloads")
HERE = Path(__file__).resolve().parent
APPLE = HERE / "apple-t2-compat"
T2 = "7a48a744e190400606a032d4d2b8704ee908fb2c"
FIRMWARE = "5bc5868b7ee5a243abdd73cfcd3bbf7166f4f42f"  # linux-firmware 20250211
# SHA-256 from the verified Buildroot 2025.02.20 package hash files.
TOOLS = {
    "grub2/grub-2.12.tar.xz": "f3c97391f7c4eaa677a78e090c7e97e6dc47b16f655f04683ebd37bef7fe0faa",
    "genimage/genimage-18.tar.xz": "ebc3f886c4d80064dd6c6d5e3c2e98e5a670078264108ce2f89ada8a2e13fedd",
    "libconfuse/confuse-3.3.tar.xz": "1dd50a0320e135a55025b23fcdbb3f0a81913b6d0b0a9df8cc2fdf3b3dc67010",
    "mtools/mtools-4.0.48.tar.lz": "7d57f14a2482dc4658e4b386180793ef50f0de89ee3a9a28f0a371630baac7c4",
    "gettext-tiny/gettext-tiny-0.3.2.tar.gz": "29cc165e27e83d2bb3760118c2368eadab550830d962d758e51bd36eb860f383",
}


def pins(kind):
    items = {}
    for line in (APPLE / (kind + ".sha256")).read_text().splitlines():
        digest, name = line.split()
        if Path(name).is_absolute() or ".." in Path(name).parts or name in items:
            raise ValueError("Invalid package path")
        items[name] = digest
    return items


def files(apple):
    for item, digest in TOOLS.items():
        yield Path(item).name, digest, "https://sources.buildroot.net/" + item
    if apple:
        for name, digest in pins("patches").items():
            yield name, digest, f"https://raw.githubusercontent.com/t2linux/linux-t2-patches/{T2}/{name}"
        for name, digest in pins("firmware").items():
            yield name, digest, ("https://git.kernel.org/pub/scm/linux/kernel/git/firmware/"
                                 f"linux-firmware.git/plain/{name}?id={FIRMWARE}")


def check(apple, fetch=False):
    inventory = [(CACHE / name, digest, url) for name, digest, url in files(apple)]
    if apple:
        inventory += [(CACHE.parent / "dl" / path, digest, "https://sources.buildroot.net/" + path)
                      for path, digest in pins("services").items()]
    for dest, digest, url in inventory:
        name = dest.name
        if not dest.exists() and fetch:
            dest.parent.mkdir(parents=True, exist_ok=True)
            with tempfile.NamedTemporaryFile(dir=dest.parent) as tmp:
                subprocess.run(["curl", "-q", "-fsSL", "--proto", "=https", "--max-time", "180",
                                "--max-filesize", "8000000", url], stdout=tmp, check=True)
                if hashlib.sha256(Path(tmp.name).read_bytes()).hexdigest() != digest:
                    raise ValueError(f"Unexpected download for {name}")
                dest.hardlink_to(tmp.name)
        if dest.is_symlink() or not dest.is_file() or hashlib.sha256(dest.read_bytes()).hexdigest() != digest:
            raise ValueError(f"Missing or changed EFI input {name}")


def stage_tools():
    import builder
    recipe = json.loads((HERE / "recipe.json").read_text())
    source = CACHE.parent / ("buildroot-" + recipe["buildroot_version"])
    archive = Path("/workspace") / (source.name + ".tar.xz")
    if not source.exists():
        if builder.digest(archive) != recipe["archive_sha256"]:
            raise ValueError("Wrong Buildroot archive")
        builder.extract_source(archive, CACHE.parent, source.name)
    builder.verify_source(source, archive, recipe)
    check(False)
    for name in (*TOOLS, "gettext-tiny/gettext-0.22.4.tar.xz"):
        archive = Path(name).name
        source = (CACHE if name in TOOLS else Path("/workspace/downloads/gettext-gnu")) / archive
        dest = CACHE.parent / "dl" / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        if not dest.exists():
            shutil.copyfile(source, dest)
