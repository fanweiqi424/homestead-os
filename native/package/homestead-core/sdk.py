"""Produce an optional same-ISA development component from pinned builder outputs."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from bundle import package
from cmake_local import entries as cmake_entries

TRIPLE = "x86_64-homestead-linux-gnu"
GCC = "13.4.0"
DEVELOPMENT_MANIFEST_SHA256 = "81260cdb370f686ce89d678df6077d3d1b7d196dbe1bda9ea6818254ff75cbcd"
# Keep the earlier 3.28.3 media immutable. Encode upstream patch * 1000
# plus packaging revision within the three numeric component fields.
CMAKE_COMPONENT = "3.28.3001"
RUST = "x86_64-unknown-linux-gnu"
SYSTEM_HEADERS = set(("arpa asm asm-generic bits drm gnu linux misc mtd net netash netatalk netax25 "
                      "neteconet netinet netipx netiucv netpacket netrom netrose nfs protocols rdma "
                      "regulator rpc scsi sound sys video xen openssl").split())


def sdk_files(host, target):
    """Explicit allowlist only. Never traverse user caches, credentials or project data."""
    host, target = host.resolve(), target.resolve()
    entries = {}

    def add(dest, src, executable=False):
        src = src.resolve(strict=True)
        if not (src.is_relative_to(host) or src.is_relative_to(target)) or not src.is_file():
            raise ValueError("Unexpected SDK input")
        if dest in entries:
            raise ValueError("Duplicate SDK path")
        entries[dest] = (src, executable)

    def tree(sub, accept=lambda p: True):
        for p in sorted((host / sub).rglob("*")):
            if p.is_file() and accept(p):
                add(p.relative_to(host).as_posix(), p)

    for cmd, binary in [("gcc", "gcc"), ("cc", "gcc"), ("g++", "g++"), ("c++", "g++")]:
        add("bin/" + cmd, host / f"bin/{TRIPLE}-{binary}.br_real", True)
    for cmd in ("as", "ld", "ar", "nm", "ranlib", "objcopy", "objdump", "readelf", "strip"):
        add("bin/" + cmd, host / f"bin/{TRIPLE}-{cmd}", True)
        if cmd in {"as", "ld"}:
            add(f"{TRIPLE}/bin/{cmd}", host / f"bin/{TRIPLE}-{cmd}", True)
    for cmd in ("ninja", "rustc", "cargo"):
        add("bin/" + cmd, host / "bin" / cmd, True)
    add("bin/make", target / "usr/bin/make", True)
    for name in ("cc1", "cc1plus", "collect2", "lto-wrapper", "lto1", "liblto_plugin.so"):
        path = f"libexec/gcc/{TRIPLE}/{GCC}/{name}"
        add(path, host / path, True)
    for name in ("libmpc.so.3", "libmpfr.so.6", "libgmp.so.10", "libz.so.1", "libzstd.so.1"):
        add("lib/" + name, host / "lib" / name)
    for pattern in ("librustc_driver-*.so", "libLLVM.so.*-rust-1.82.0-stable"):
        (library,) = list((host / "lib").glob(pattern))
        add("lib/" + library.name, library)
    tree(f"lib/rustlib/{RUST}/lib")
    tree(f"lib/gcc/{TRIPLE}/{GCC}", lambda p: p.suffix in {".o", ".a", ".h"} and "plugin" not in p.parts)
    tree(f"{TRIPLE}/include/c++")
    for name in ("libstdc++.so", "libstdc++.a", "libsupc++.a"):
        add(f"{TRIPLE}/lib/{name}", host / TRIPLE / "lib64" / name)
    inc = host / TRIPLE / "sysroot/usr/include"
    tree(inc.relative_to(host), lambda p: (p.parent == inc and p.suffix == ".h") or
         p.relative_to(inc).parts[0] in SYSTEM_HEADERS)
    lib = host / TRIPLE / "sysroot/usr/lib"
    for pattern in ("*crt*.o", "libc.so", "libm.so", "libc_nonshared.a", "libgcc_s.so*",
                    "libdl.a", "libpthread.a", "libutil.a", "librt.a", "libresolv.so", "libcrypto.so",
                    "libssl.so", "libz.so", "libz.so.1"):
        for p in sorted(lib.glob(pattern)):
            if p.is_file():
                add(p.relative_to(host).as_posix(), p)
    for name in ("libc.so.6", "libm.so.6", "libmvec.so.1", "ld-linux-x86-64.so.2"):
        add(f"{TRIPLE}/sysroot/lib64/{name}", lib / name)
    add(f"{TRIPLE}/sysroot/usr/lib64/libc_nonshared.a", lib / "libc_nonshared.a")
    return [("sdk/" + dest, src, mode) for dest, (src, mode) in sorted(entries.items())]


def notices(host):
    licenses = {
        "host-gcc-final-*": "COPYING COPYING3 COPYING.LIB COPYING3.LIB COPYING.RUNTIME",
        "host-binutils-*": "COPYING COPYING3 COPYING.LIB",
        "glibc-*": "COPYING COPYING.LIB LICENSES",
        "host-gmp-*": "COPYING.LESSERv3 COPYINGv2",
        "host-mpfr-*": "COPYING.LESSER", "host-mpc-*": "COPYING.LESSER",
        "host-rust-bin-*": "LICENSE-APACHE LICENSE-MIT COPYRIGHT",
        "host-ninja-*": "COPYING", "make-*": "COPYING",
        "libopenssl-*": "LICENSE.txt", "host-zstd-*": "LICENSE COPYING",
        "host-libzlib-*": "LICENSE", "linux-6.*": "COPYING LICENSES/exceptions/Linux-syscall-note",
    }
    entries = []
    for pattern, files in licenses.items():
        (folder,) = [p for p in (host.parent / "build").glob(pattern) if p.is_dir()]
        for filename in files.split():
            path = folder / filename
            if not path.is_file() or path.is_symlink():
                raise ValueError(f"Missing SDK notice for {folder.name}")
            entries.append((f"sdk/share/licenses/{folder.name}/{path.name}", path, False))
    return entries


def assemble_sdk(host, target, output, key):
    entries = sdk_files(host, target) + notices(host)
    installed = package(output, key, dict(name="native-development", kind="toolchain",
            capabilities=["build.gcc", "build.gxx", "build.rustc", "build.cargo", "build.make", "build.ninja",
                          "build.binutils"], cpu_flags=["sse2"]), entries)
    if hashlib.sha256(installed.read_bytes()).hexdigest() != DEVELOPMENT_MANIFEST_SHA256:
        raise ValueError("SDK inputs changed. Review them and assign a new component version")


def check_relocation(host, target):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        entries = sdk_files(host, target) + notices(host)
        entries += cmake_entries(host, root)
        for path, src, executable in entries:
            dest = root / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(src, dest)
            dest.chmod(0o555 if executable else 0o444)
        env = dict(PATH=f"{root}/sdk/bin:/usr/bin:/bin", HOME=tmp, LC_ALL="C", CARGO_NET_OFFLINE="true")
        for name, ext, text in [("gcc", "c", "#include <stdio.h>\nint main(){puts(\"C\");}"),
                                ("g++", "cc", "#include <iostream>\nint main(){std::cout<<\"C++\";}"),
                                ("rustc", "rs", 'fn main(){println!("Rust");}')]:
            (root / f"main.{ext}").write_text(text)
            subprocess.run([name, f"main.{ext}", "-o", "check"], cwd=tmp, env=env, check=True)
            print(subprocess.check_output(["./check"], cwd=tmp, env=env, text=True).strip())
        (root / "CMakeLists.txt").write_text("cmake_minimum_required(VERSION 3.20)\nproject(smoke CXX)\n"
                                           "enable_testing()\nadd_executable(cxx main.cc)\nadd_test(NAME run COMMAND cxx)\n")
        for cmd in [["cmake", "-G", "Ninja", "-S", ".", "-B", "b"], ["cmake", "--build", "b"],
                    ["ctest", "--test-dir", "b", "--no-tests=error"]]:
            subprocess.run(cmd, cwd=tmp, env=env, check=True, stdout=subprocess.DEVNULL)
        print("CMake, Ninja and CTest passed")
        print(len(entries), "SDK files,", sum(p.stat().st_size for _, p, _ in entries), "bytes")


if __name__ == "__main__":
    check_relocation(*map(Path, sys.argv[1:]))


def make_media(host, target, build, key, scratch, hardware, addon=None):
    """Separate read-only SDK media and the sources used for guest self-build tests."""
    output = scratch / "sdk-media"
    output.mkdir()
    assemble_sdk(host, target, output, key)
    if addon is not None:
        addon(output / "forge")
    with tempfile.TemporaryDirectory(dir=scratch) as tmp:
        package(output, key, dict(name="native-cmake", version=CMAKE_COMPONENT, kind="toolchain",
                capabilities=["build.cmake", "build.ctest"], dependencies=["native-development@1.0.0"]),
                cmake_entries(host, Path(tmp)))
    sources = output / "sources"
    core = sources / "core"
    core.mkdir(parents=True)
    for item in ["Cargo.lock", "Cargo.toml"]:
        shutil.copyfile(build / item, core / item)
    for name in ["src", ".cargo", "vendor"]:
        shutil.copytree(build / name, core / name)
    shutil.copytree(hardware, sources / "hardware")
    # Files originate from private build staging. Guest compiler runs as nobody.
    output.chmod(0o755)
    for path in output.rglob("*"):
        if path.is_symlink():
            raise ValueError("Unexpected SDK media link")
        path.chmod(0o755 if path.is_dir() else 0o444)
    image = scratch / "native-sdk.ext2"
    if image.is_symlink():
        raise ValueError("Unexpected SDK image link")
    subprocess.run(["mke2fs", "-q", "-t", "ext4", "-L", "homestead-sdk", "-m", "0",
                    "-d", output, "-F", image, "1G"], check=True, stdout=subprocess.DEVNULL)
    shutil.rmtree(output)
