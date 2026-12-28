"""Assemble one disposable GPT image from a verified Core pair and one kernel kit."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import uuid

from sources import APPLE, CACHE, FIRMWARE, HERE, T2, check, pins

WORK = CACHE.parent
STATE = WORK.parent
CORE = STATE / "core/buildroot-2025.02.20/output"
TARGET = CORE / "target"
TOOLS = WORK / "tools"
EPOCH = 1794939800
MIB = 1024 * 1024
BOOT = ("grub.cfg", "manifest.json", "vmlinuz", "initramfs.gz")
GRUB = ("normal linux boot fat part_gpt search search_fs_uuid test echo configfile "
        "memdisk tar pgp gcry_rsa gcry_sha256 gzio halt").split()


def run(*args, **kwargs):
    subprocess.run(args, check=True, **kwargs)


def canonical(value):
    return (json.dumps(value, sort_keys=True, separators=(",", ":")) + "\n").encode()


def render(name, values):
    text = (HERE / name).read_text()
    for token, value in values.items():
        text = text.replace(token, str(value))
    return text


def kernel_profile(profile):
    return "generic" if profile == "lupercal" else profile


def hardware_contract(profile, config):
    path = APPLE / "hardware.json" if profile == "apple-t2-compat" else HERE / "lupercal.json"
    contract = json.loads(path.read_bytes())
    features = dict(re.findall(r"^CONFIG_(\w+)=(\w+)$", config.read_text(), re.M))
    missing = [key for key in contract["requires"] if features.get(key) not in ("y", "m")]
    if int(features.get("NR_CPUS", 0)) < contract["logical_cpu_capacity"]:
        missing.append("NR_CPUS")
    if missing:
        raise ValueError("Unmet hardware contract " + ", ".join(missing))
    return contract


def hardware(prepare, kernel, profile, work, identity, services):
    """Build an ext4 module tree with its own appended dm-verity hash area."""
    tree = work / "kit"
    shutil.copytree(kernel / "kit", tree, symlinks=True)
    release = (kernel / "src/include/config/kernel.release").read_text().strip()
    meta = {"name": profile, "kernel": release, "linux": "6.12.27",
            "config_sha256": prepare.sha256(kernel / "src/.config")}
    if profile != "generic":
        meta["contract"] = hardware_contract(profile, kernel / "src/.config")
    if profile == "apple-t2-compat":
        module, output = services
        meta["services"] = module.bundle(tree, CORE, output)
        meta.update(version=(APPLE / "version").read_text().strip(), patches=pins("patches"),
                    firmware=pins("firmware"), t2_commit=T2, firmware_commit=FIRMWARE)
        for name in meta["firmware"]:
            dest = tree / "lib/firmware" / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(CACHE / name, dest)
            dest.chmod(0o644)
    settings = Path(subprocess.check_output(["bash", HERE / "settings.sh"], text=True).strip())
    if settings.parent.parent != WORK or settings.name != "homestead-settings":
        raise ValueError("Unexpected settings executable")
    shutil.copyfile(settings, tree / settings.name)
    meta["settings"] = {"sha256":prepare.sha256(settings), "size":settings.stat().st_size,
                        "schema":prepare.sha256(HERE / "settings-v1.json")}
    meta["modules"] = sorted(p.stem for p in tree.rglob("*.ko"))
    (tree / "hardware.json").write_bytes(canonical(meta))
    size = 0
    for path in tree.rglob("*"):
        if path.is_symlink():
            raise ValueError("Unexpected link in hardware package")
        path.chmod(0o755 if path.is_dir() or path.name == settings.name or path.parent == tree / "services/bin" else 0o644)
        os.utime(path, (EPOCH, EPOCH))
        size += path.stat().st_size
    tree.chmod(0o755)
    os.utime(tree, (EPOCH, EPOCH))
    blocks = ((size + MIB - 1) // MIB + 8) * 256
    kit = work / "hardware.raw"
    fsid = str(uuid.uuid5(identity, "modules"))
    run(CORE / "host/bin/fakeroot", "--", "sh", "-ec",
        'chown -R 0:0 "$1"; shift; exec "$@"', "kit", tree,
        CORE / "host/sbin/mke2fs", "-q", "-t", "ext4", "-F", "-b", "4096", "-m", "0",
        "-U", fsid, "-O", "^has_journal", "-E", "lazy_itable_init=0,hash_seed=" + fsid,
        "-d", tree, kit, str(blocks), env={**os.environ, "E2FSPROGS_FAKE_TIME":str(EPOCH)})
    salt = hashlib.sha256(b"homestead/efi/kit/v1\0" + identity.bytes).hexdigest()
    options = ["--format=1", "--no-superblock", "--hash=sha256", "--salt=" + salt,
               "--data-block-size=4096", "--hash-block-size=4096", f"--data-blocks={blocks}",
               "--hash-offset=" + str(blocks * 4096)]
    tool = [prepare.regular(TARGET, prepare.library_path(prepare.LOADER)), "--library-path",
            TARGET / "usr/lib", prepare.regular(TARGET, "usr/sbin/veritysetup")]
    run(*tool, "format", *options, kit, kit, "--root-hash-file=" + str(work / "root.hash"),
        stdout=subprocess.DEVNULL)
    digest = (work / "root.hash").read_text().strip()
    run(*tool, "verify", *options, kit, kit, digest)
    meta["verity"] = {"root":digest, "salt":salt, "blocks":blocks, "hash_offset":blocks * 4096}
    return meta


def pack_root(root, dest, expected):
    """Keep the original sector numbers above a read-only linear/zero map."""
    unit = 256 * 1024
    zero = bytes(unit)
    digest = hashlib.sha256()
    runs = []
    with root.open("rb") as src, dest.open("xb") as out:
        while chunk := src.read(unit):
            if len(chunk) != unit:
                raise ValueError("Unaligned Core image")
            digest.update(chunk)
            used = chunk != zero
            if used:
                out.write(chunk)
            if not runs or (runs[-1] > 0) != used:
                runs.append(0)
            runs[-1] += 1 if used else -1
    if digest.hexdigest() != expected or not runs or runs[0] < 0 or len(runs) > 1024:
        raise ValueError("Unexpected Core image or excessive fragmentation")
    return {"runs_256k":runs, "original_sha256":expected, "bytes":dest.stat().st_size}


def root_table(layout):
    logical = packed = 0
    lines = []
    for n in layout["runs_256k"]:
        sectors = abs(n) * 512
        target = f'linear $data {packed}' if n > 0 else "zero"
        lines.append(f"{logical} {sectors} {target}")
        logical += sectors
        if n > 0:
            packed += sectors
    if logical != 8388608 or packed * 512 != layout["bytes"]:
        raise ValueError("Incorrect generation 6 sector count")
    return "\n".join(lines)


def initrd(prepare, work, profile, guids, core, kit, layout):
    tree = work / "initrd"
    early = tree / "early"
    early.mkdir(parents=True)
    for name in ("usr/sbin/blkid", "usr/sbin/blockdev", "usr/lib/libblkid.so.1"):
        dest = early / Path(name).name
        shutil.copyfile(prepare.regular(TARGET, name), dest)
        dest.chmod(0o755)
    for name in ("offline.nft", "firewall.conf", "shutdown"):
        shutil.copyfile(HERE / name, early / name)
    (early / "shutdown").chmod(0o755)
    if profile == "apple-t2-compat":
        shutil.copyfile(APPLE / "install", early / "install")
    shutil.copyfile(HERE / "check-settings", early / "check-settings")
    params = {**guids, "PACKED_SECTORS":layout["bytes"] // 512, "ROOT_TABLE":root_table(layout), "HARDWARE_PROFILE":profile,
              "HASH_SECTORS":(work / "verity.raw").stat().st_size // 512,
              "KIT_SECTORS":(work / "hardware.raw").stat().st_size // 512,
              "KIT_BLOCKS":kit["blocks"], "KIT_DATA_SECTORS":kit["blocks"] * 8,
              "KIT_ROOT":kit["root"], "KIT_SALT":kit["salt"]}
    (work / "init").write_text(render("init", params))
    extra = (APPLE / "check").read_text() if profile == "apple-t2-compat" else ""
    (work / "qa").write_text(render("qa", {"# EDITION_CHECKS":extra}))
    shutil.copyfile(HERE / "qa.service", work / "qa.service")
    return prepare.populate(TARGET, tree, work, core["root"], core["salt"], core["data_blocks"])


def sign_loader(directory, volume):
    """Use one short-lived GRUB signing identity per image, in builder tmpfs only."""
    work = directory.parent.parent
    config = work / "boot/grub/grub.cfg"
    config.parent.mkdir(parents=True)
    config.write_text(render("loader.cfg", {"FAT_ID":volume[:4] + "-" + volume[4:]}))
    with tempfile.TemporaryDirectory(dir="/dev/shm") as home:
        env = {**os.environ, "GNUPGHOME":home}
        gpg = ["gpg", "--no-options", "--batch", "--pinentry-mode", "loopback", "--passphrase", ""]
        key = directory / "grub.pub"
        try:
            run(*gpg, "--quick-generate-key", "Homestead disposable EFI validation", "rsa3072",
                "sign", "0", env=env)
            run(*gpg, "--output", key, "--export", env=env)
            for path in [config, *(directory / name for name in BOOT)]:
                run(*gpg, "--digest-algo", "SHA256", "--detach-sign", path, env=env)
                run("gpgv", "--keyring", key, str(path) + ".sig", path, env=env)
        finally:
            run("gpgconf", "--kill", "gpg-agent", env=env)
    # GRUB's -c rescue interpreter lacks conditionals. Run the checks in
    # normal mode from a signed embedded menu before reading the ESP menu.
    run("tar", "--format=ustar", "-cf", work / "loader.tar", "-C", work, "boot")
    run("grub-mkimage", "-O", "x86_64-efi", "-m", work / "loader.tar", "-d",
        TOOLS / "build/grub2-2.12/build-x86_64-efi/grub-core",
        "-k", key, "-o", directory / "BOOTX64.EFI", *GRUB)


def esp_usage(size, listing):
    free = re.search(r"([0-9][0-9 ,]*) bytes free", listing)
    if not free:
        raise ValueError("Missing FAT free-space accounting")
    used = size - int(re.sub(r"[^0-9]", "", free[1]))
    if not 0 < used <= size:
        raise ValueError("Invalid FAT allocation")
    return used


def partition(work, guids, volume):
    esp = work / "esp.fat"
    run("mkfs.fat", "--invariant", "-C", "-F", "32", "-i", volume, "-n", "HOMESTEAD",
        esp, "65536")
    run("mcopy", "-i", esp, "-s", work / "EFI", "::/")
    listing = subprocess.check_output(["mdir", "-i", esp, "::/EFI/BOOT/BOOTX64.EFI"], text=True)
    used = esp_usage(esp.stat().st_size, listing)
    (work / "disk.cfg").write_text(render("genimage.cfg", guids))
    (work / "empty").mkdir()
    run("genimage", "--rootpath", work / "empty", "--tmppath", work / "tmp",
        "--inputpath", work, "--outputpath", work, "--config", work / "disk.cfg")
    # Locate contiguous test inputs once, never guess their FAT cluster numbers.
    data = esp.read_bytes()
    offsets = {}
    for name in ("manifest.json", "grub.cfg", "vmlinuz", "initramfs.gz", "vmlinuz.sig"):
        blob = (work / "EFI/BOOT" / name).read_bytes()
        if data.count(blob) != 1:
            raise ValueError("Unexpected FAT allocation")
        offsets[name] = MIB + data.index(blob) + len(blob) // 2
    return offsets, used


def verify_target(prepare, root):
    # Each initramfs ELF must still match the verified root, even if the
    # builder's staging directory has since been changed.
    inputs = [*prepare.PROGRAMS.values(), "usr/sbin/blkid", "usr/sbin/blockdev",
              "usr/lib/libblkid.so.1", prepare.library_path(prepare.LOADER),
              *(prepare.library_path(s) for s in
                ("libc.so.6", "libm.so.6", "libresolv.so.2", "libdevmapper.so.1.02"))]
    for name in inputs:
        target = prepare.regular(TARGET, name)
        path = "/" + str(target.relative_to(TARGET))
        data = subprocess.check_output([CORE / "host/sbin/debugfs", "-R", "cat " + path, root],
                                       stderr=subprocess.DEVNULL)
        if not data or hashlib.sha256(data).hexdigest() != prepare.sha256(target):
            raise ValueError("Changed Core boot dependency " + path)


def assemble(prepare, work, kernel, profile, source, services):
    sha = prepare.sha256
    root = CORE / "images/rootfs.ext2"
    if (root.is_symlink() or not root.is_file()
            or sha(HERE / "verity.raw") != source["images"]["verity.raw"]):
        raise ValueError("Verified Core media changed")
    layout = pack_root(root, work / "rootfs.ext2", source["images"]["rootfs.ext2"])
    verify_target(prepare, root)
    (work / "verity.raw").symlink_to(HERE / "verity.raw")
    boot = work / "EFI/BOOT"
    boot.mkdir(parents=True)
    shutil.copyfile(kernel / "bzImage", boot / "vmlinuz")
    identity = uuid.uuid5(uuid.NAMESPACE_URL, "homestead/efi/packed-v1/" + profile +
                         "/" + source["revision"] + "/" + sha(boot / "vmlinuz"))
    guids = {name + "_GUID":str(uuid.uuid5(identity, name))
             for name in ("DISK", "ESP", "DATA", "HASH", "KIT")}
    volume = identity.hex[:8].upper()
    kit = hardware(prepare, kernel, profile, work, identity, services)
    ramdisk = initrd(prepare, work, profile, guids, source["verity"], kit["verity"], layout)
    (boot / "initramfs.gz").write_bytes(ramdisk)
    masks = "systemd.mask=systemd-networkd.service systemd.mask=systemd-networkd.socket"
    (boot / "grub.cfg").write_text(render("grub.cfg", {
        "HARDWARE_PROFILE":profile, "LOCK_NETWORK":masks,
        "LINK_POLICY":"" if profile == "apple-t2-compat" else masks}))
    manifest = dict(schema="homestead-efi-v1", profile=profile, hardware=kit,
                    core_revision=source["revision"], core_generation=source["generation"],
                    core_manifest_sha256=sha(HERE / "boot.json"), verity=source["verity"],
                    packed_core=layout, gpt=guids, fat=volume, loader="Buildroot 2025.02.20 GRUB 2.12",
                    components={name:sha(base / name) for base, names in
                        ((boot, ("vmlinuz", "initramfs.gz", "grub.cfg")),
                         (work, ("rootfs.ext2", "verity.raw", "hardware.raw"))) for name in names})
    (boot / "manifest.json").write_bytes(canonical(manifest))
    if (boot / "manifest.json").stat().st_size > 65536:
        raise ValueError("EFI manifest too large")
    sign_loader(boot, volume)
    offsets, esp_used = partition(work, guids, volume)
    out = work / "export"
    out.mkdir()
    (work / "homestead.img").rename(out / "homestead.img")
    for name in ("manifest.json", "manifest.json.sig", "grub.pub"):
        shutil.copyfile(boot / name, out / name)
    if profile == "apple-t2-compat":
        # Standalone, removable kernel and kit with matching signed metadata.
        run("tar", "--owner=0", "--group=0", "--mtime=@" + str(EPOCH), "-cf",
            out / ("apple-t2-compat-" + kit["version"] + ".tar"), "-C", work, "hardware.raw",
            "-C", boot, "vmlinuz", "vmlinuz.sig", "manifest.json", "manifest.json.sig", "grub.pub",
            "-C", work / "kit/lib/firmware", "LICENSE.amdgpu", "LICENSE.i915")
    if sum(p.stat().st_size for p in out.iterdir()) >= 1_000_000_000:
        raise ValueError("Complete edition export exceeds decimal size budget")
    sizes = {"packed_root_bytes":layout["bytes"], "kernel_bytes":(boot / "vmlinuz").stat().st_size,
             "initramfs_bytes":(boot / "initramfs.gz").stat().st_size,
             "kit_bytes":(work / "hardware.raw").stat().st_size,
             "esp_bytes":(work / "esp.fat").stat().st_size, "esp_used_bytes":esp_used}
    payload = {"directory":str(out), "images":{p.name:sha(p) for p in out.iterdir()}, "sizes":sizes,
               "offsets":offsets, "loader":sha(boot / "BOOTX64.EFI")}
    (work / "result.json").write_bytes(canonical(payload))


def main():
    import fcntl
    import prepare
    parser = argparse.ArgumentParser()
    parser.add_argument("profile", choices=["generic", "apple-t2-compat", "lupercal"])
    parser.add_argument("--fetch", action="store_true")
    args = parser.parse_args()
    if os.getuid() == 0 or HERE.parent.parent != WORK / "runs":
        raise ValueError("Expected unprivileged, private EFI staging directory")
    check(args.profile == "apple-t2-compat", args.fetch)
    source = json.loads((HERE / "boot.json").read_bytes())
    work = HERE.parent / args.profile
    work.mkdir(mode=0o700)
    # Buildroot and kernel outputs have their own guarded, incremental caches.
    driver = kernel_profile(args.profile)
    services = None
    with (work / "build.log").open("xb") as log:
        run("bash", HERE / "tools.sh", stdout=log, stderr=subprocess.STDOUT)
        if driver == "apple-t2-compat":
            sys.path.insert(0, str(APPLE))
            import services
            run("bash", APPLE / "services.sh", stdout=log, stderr=subprocess.STDOUT)
            directory = Path((work / "build.log").read_text().splitlines()[-1])
            if directory.parent != WORK or not directory.name.startswith("services-"):
                raise ValueError("Missing services build")
            services = services, directory
        run("bash", HERE / "kernel.sh", driver, stdout=log, stderr=subprocess.STDOUT)
    kernel = Path((work / "build.log").read_text().splitlines()[-1])
    if kernel.parent != WORK or not kernel.name.startswith(driver + "-"):
        raise ValueError("Missing kernel build result")
    with (STATE / "build.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        os.environ.update(PATH=str(TOOLS / "host/bin") + ":" + str(TOOLS / "host/sbin") +
                          ":/usr/bin:/bin", LC_ALL="C", TZ="UTC", SOURCE_DATE_EPOCH=str(EPOCH))
        assemble(prepare, work, kernel, args.profile, source, services)
    print((work / "result.json").read_text().strip())


if __name__ == "__main__":
    main()
