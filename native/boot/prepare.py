"""Offline builder. Only read the recorded Core image and the matching target binaries."""
import gzip
import hashlib
import os
from pathlib import Path
import re
import subprocess
import tempfile


BLOCK = 4096
PROGRAMS = {"busybox": "usr/bin/busybox", "dmsetup": "usr/sbin/dmsetup"}
APPLETS = "sh mount sync cp ln poweroff dd mkdir sleep cat grep switch_root"
LOADER = "ld-linux-x86-64.so.2"


def library_path(name):
    if name not in {LOADER, "libresolv.so.2", "libdevmapper.so.1.02", "libc.so.6", "libm.so.6"}:
        raise ValueError("Unexpected boot dependency")
    return "usr/lib/" + name


def sha256(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def regular(target, path):
    resolved = (target / path).resolve(strict=True)
    if not resolved.is_relative_to(target.resolve()) or not resolved.is_file():
        raise ValueError("Boot program must be inside the built target")
    return resolved


def populate(target, tree, code, digest, salt, blocks):
    for name in ("bin", "lib64", "dev", "run", "sys", "proc", "changes", "lower", "newroot"):
        (tree / name).mkdir(mode=0o755)
    (tree / "lib").symlink_to("lib64")

    def put(name, data, mode=0o755):
        file = tree / name
        file.write_bytes(data)
        file.chmod(mode)

    for name in APPLETS.split():
        (tree / "bin" / name).symlink_to("busybox")
    needed = dict(PROGRAMS)
    needed[LOADER] = library_path(LOADER)
    while needed:
        name, source = needed.popitem()
        dest = ("bin/" if name in PROGRAMS else "lib64/") + name
        if (tree / dest).is_file():
            continue
        src = regular(target, source)
        put(dest, src.read_bytes())
        flags = subprocess.check_output(["readelf", "-d", src], text=True, env={"LC_ALL":"C"})
        for library in re.findall(r"\(NEEDED\).*?\[([^\]]+)\]", flags):
            needed[library] = library_path(library)
    init = (code / "init").read_text()
    for tag, value in (("ROOT_DIGEST", digest), ("SALT_DIGEST", salt),
                       ("BLOCK_COUNT", str(blocks)), ("SECTOR_COUNT", str(blocks * (BLOCK // 512)))):
        if tag not in init:
            raise ValueError("Invalid initramfs template")
        init = init.replace(tag, value)
    put("init", init.encode())
    put("qa", (code / "qa").read_bytes())
    put("qa.service", (code / "qa.service").read_bytes(), 0o644)
    # cpio records permissions and file times. Fix them independently of the private builder umask.
    entries = sorted(p.relative_to(tree) for p in tree.rglob("*"))
    for p in entries:
        if (tree / p).is_dir() and not (tree / p).is_symlink():
            (tree / p).chmod(0o755)
        os.utime(tree / p, (0, 0), follow_symlinks=False)
    archive = subprocess.run(["cpio", "--quiet", "--create", "--format=newc", "--reproducible",
                              "--owner=0:0", "--null"], cwd=tree, check=True,
                             input=b"".join(os.fsencode(p) + b"\0" for p in entries), stdout=subprocess.PIPE)
    return gzip.compress(archive.stdout, compresslevel=6, mtime=0)


def prepare(output, run, code, images):
    if os.getuid() == 0:
        raise ValueError("Run as the normal builder only")
    target = output / "target"
    for name in ("bzImage", "rootfs.ext2"):
        source = output / "images" / name
        if source.is_symlink() or not source.is_file():
            raise ValueError("Unexpected boot image")
        subprocess.run(["cp", "--sparse=always", source, run / name], check=True)
        if sha256(run / name) != images[name]:
            raise ValueError("Unexpected change in boot inputs")
    size = (run / "rootfs.ext2").stat().st_size
    if size != 4 * 2**30:
        raise ValueError("Unexpected Core root size")
    blocks = size // BLOCK
    salt = hashlib.sha256(b"homestead/verified-root/v1\0" + bytes.fromhex(images["rootfs.ext2"])).hexdigest()
    # Use the target's own pinned cryptsetup with its matching dynamic loader.
    # Both paths are private regular files. No loop or device is needed.
    loader = regular(target, library_path(LOADER))
    program = regular(target, "usr/sbin/veritysetup")
    tree = run / "verity.raw"
    tree.touch(exist_ok=False)
    options = ["--format=1", "--no-superblock", "--hash=sha256", "--salt=" + salt,
               "--data-block-size=4096", "--hash-block-size=4096", f"--data-blocks={blocks}"]

    def verity(operation, parameters):
        subprocess.run([loader, "--library-path", target / "usr/lib", program, operation, *options,
                       run / "rootfs.ext2", tree, *parameters], check=True, stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL, env={"LC_ALL":"C","PATH":"/usr/bin:/bin"})

    with tempfile.TemporaryDirectory(dir=run) as tmp:
        root = Path(tmp) / "digest"
        verity("format", ["--root-hash-file=" + str(root)])
        digest = root.read_text().strip()
        if not re.fullmatch("[0-9a-f]{64}", digest):
            raise ValueError("Unexpected verity hash")
        verity("verify", [digest])
        fs = Path(tmp) / "root"
        fs.mkdir()
        data = populate(target, fs, code, digest, salt, blocks)
        (run / "initramfs.gz").write_bytes(data)
    hashes = {**images, "verity.raw":sha256(tree), "initramfs.gz":sha256(run / "initramfs.gz")}
    return {"directory":str(run), "images":hashes, "build_images":images,
            "verity":{"format":1, "hash":"sha256", "root":digest, "salt":salt,
                      "data_blocks":blocks, "block_size":BLOCK}}
