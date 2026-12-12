"""Optional offline CMake component from the pinned Ubuntu 24.04 builder.

Only the installed CMake programs, modules and their private dependency closure
are selected. Check installed package records and a versioned SHA-256 over the
ordered inputs before applying a relative library search path to private copies.
"""
import hashlib
from pathlib import Path
import shutil
import subprocess
import sys

CMAKE_VERSION = "3.28.3-1build7"
CMAKE_SHA256 = "5ca3ba0d82781ad4f9f9cb6ebb4336442b01fb25df67cd5303f0bd4eaacb9c60"
# Ubuntu's libcurl requires ENGINE_init, absent from the target OpenSSL.
# Keep its matching libssl and libcrypto in CMake's private RPATH only.
PLATFORM = {"libc.so.6", "libm.so.6", "libresolv.so.2", "libgcc_s.so.1", "libstdc++.so.6",
            "libz.so.1"}


def records():
    result = {}
    for index in Path("/var/lib/dpkg/info").glob("*.md5sums"):
        for line in index.read_text(errors="replace").splitlines():
            digest, _, path = line.partition("  ")
            if path.startswith(("usr/bin/", "usr/share/cmake-3.28/Modules/", "usr/lib/x86_64-linux-gnu/",
                                "lib/x86_64-linux-gnu/")):
                result["/" + path.removeprefix("usr/")] = (index.name[:-8], digest)
    return result


def collect():
    version = subprocess.check_output(["dpkg-query", "-W", "-f=" + chr(36) + "{Version}", "cmake"], text=True)
    if version != CMAKE_VERSION:
        raise ValueError("CMake package version mismatch")
    checked = records()
    files = {}
    packages = set()

    def add(dest, path):
        path = path.resolve(strict=True)
        key = "/" + str(path).removeprefix("/usr/")
        name, expected = checked[key]
        if hashlib.md5(path.read_bytes(), usedforsecurity=False).hexdigest() != expected:
            raise ValueError("CMake package input changed")
        packages.add(name)
        files[dest] = path

    for program in ("cmake", "ctest"):
        source = Path("/usr/bin") / program
        add("sdk/bin/" + program, source)
        # Inspect only the two known and checked tools from the builder OS.
        for line in subprocess.check_output(["ldd", source], text=True).splitlines():
            parts = line.split()
            if len(parts) >= 3 and parts[1] == "=>" and parts[0] not in PLATFORM:
                src = Path(parts[2]).resolve(strict=True)
                if src.parent != Path("/usr/lib/x86_64-linux-gnu"):
                    raise ValueError("Unexpected library source")
                add("sdk/lib/cmake/" + parts[0], src)
    for p in sorted(Path("/usr/share/cmake-3.28/Modules").rglob("*")):
        if p.is_file():
            add("sdk/" + str(p.relative_to("/usr")), p)
    for package in sorted(packages):
        name = package.split(":")[0]
        path = Path("/usr/share/doc") / name / "copyright"
        if not path.resolve(strict=True).is_relative_to("/usr/share/doc"):
            raise ValueError("Invalid copyright file")
        files["sdk/share/licenses/cmake/" + name] = path.resolve()
    digest = hashlib.sha256()
    for key, source in sorted(files.items()):
        digest.update(key.encode() + b"\0" + hashlib.sha256(source.read_bytes()).digest())
    return files, digest.hexdigest(), packages


def entries(host, staging):
    files, digest, _ = collect()
    if digest != CMAKE_SHA256:
        raise ValueError("CMake files changed. Recheck provenance and licenses before updating the pin")
    result = []
    for name, file in sorted(files.items()):
        exe = name.startswith("sdk/bin/")
        if exe:
            file = Path(shutil.copyfile(file, staging / file.name))
            subprocess.run([host / "bin/patchelf", "--force-rpath", "--set-rpath",
                            "$ORIGIN/../lib/cmake", file], check=True)
        result.append((name, file, exe))
    return result


if __name__ == "__main__":
    files, digest, packages = collect()
    print(len(files), len(packages), digest)
    if len(sys.argv) == 2:
        print(sorted(packages))
