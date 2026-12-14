"""Offline, optional llama.cpp cross-build. Called under the shared builder lock."""
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import tarfile
import tempfile


TAG = "b10702"
COMMIT = "e42214804794fca6abb61b1a5f9adae2a845f0be"
# Buildroot package/llama-cpp/llama-cpp.hash, recorded in phase4-sources.md.
ARCHIVE = "ff9ba2d1d7435f44c259361fbde6ea7bcb74e2d2581ad89e9fa4d7625f703cd7"
LICENSE = "94f29bbed6a22c35b992c5c6ebf0e7c92f13b836b90f36f461c9cf2f0f1d010d"
OFF = (
    "BUILD_SHARED_LIBS", "LLAMA_BUILD_TESTS", "LLAMA_BUILD_EXAMPLES", "LLAMA_BUILD_APP",
    "LLAMA_BUILD_UI", "LLAMA_USE_PREBUILT_UI", "LLAMA_OPENSSL", "LLAMA_SUBPROCESS",
    "LLAMA_LLGUIDANCE", "GGML_NATIVE", "GGML_BACKEND_DL", "GGML_RPC", "GGML_VULKAN",
    "GGML_CUDA", "GGML_BLAS", "GGML_OPENMP", "GGML_CCACHE", "GGML_LLAMAFILE",
    "GGML_SSE42", "GGML_AVX", "GGML_AVX2", "GGML_FMA", "GGML_F16C", "GGML_BMI2",
)


def digest(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError("Missing or linked inference input")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def sources(root):
    archive = root / (TAG + ".tar.gz")
    if digest(archive) != ARCHIVE:
        raise ValueError("Unexpected llama.cpp source digest")
    source = root / ("llama.cpp-" + TAG)
    with tarfile.open(archive) as tar:
        names = set()
        for item in tar:
            path = PurePosixPath(item.name)
            if (not path.parts or path.parts[0] != source.name or ".." in path.parts
                    or not (item.isfile() or item.isdir()) or path in names):
                raise ValueError("Invalid inference source archive")
            names.add(path)
        if not source.exists() and not source.is_symlink():
            with tempfile.TemporaryDirectory(dir=root) as tmp:
                tar.extractall(tmp, filter="data")
                (Path(tmp) / source.name).rename(source)
        if (source.is_symlink() or digest(source / "LICENSE") != LICENSE
                or {p.relative_to(root) for p in source.rglob("*")} != names - {PurePosixPath(source.name)}):
            raise ValueError("Unexpected inference source tree or license")
        for item in tar.getmembers():
            p = root / item.name
            if p.is_symlink() or (item.isfile() and
                    digest(p) != hashlib.file_digest(tar.extractfile(item), "sha256").hexdigest()):
                raise ValueError("Changed inference source file")
    return source


def paths(root, host):
    toolchain = host / "share/buildroot/toolchainfile.cmake"
    key = hashlib.sha256((digest(Path(__file__)) + digest(toolchain)).encode()).hexdigest()
    return toolchain, root / ("cpu-" + key)


def verify(root, host):
    _, build = paths(root, host)
    server = build / "homestead-llama-server"
    record = json.loads((build / "server.json").read_text())
    if (build.is_symlink() or record != dict(tag=TAG, archive=ARCHIVE, commit=COMMIT,
            sha256=digest(server), size=server.stat().st_size)):
        raise ValueError("Changed inference binary or provenance")
    return server, record


def build_server(root, host, recipe, run_logged):
    if root.is_symlink() or os.getuid() == 0:
        raise ValueError("Private inference cache and non-root builder required")
    src = sources(root)
    toolchain, build = paths(root, host)
    if build.is_symlink():
        raise ValueError("Linked inference output")
    if (build / "server.json").exists():
        return verify(root, host)[1]
    build.mkdir(exist_ok=True, mode=0o700)
    env = dict(PATH="/usr/bin:/bin", LC_ALL="C", TZ="UTC", HOME=str(build),
               SOURCE_DATE_EPOCH=str(recipe["source_date_epoch"]))
    log = build / "compile.log"
    run_logged(["cmake", "-S", src, "-B", build, "-G", "Ninja",
                f"-DCMAKE_TOOLCHAIN_FILE={toolchain}", "-DCMAKE_BUILD_TYPE=Release",
                "-DCMAKE_EXE_LINKER_FLAGS=-Wl,-z,relro,-z,now -latomic",
                "-DFETCHCONTENT_FULLY_DISCONNECTED=ON", "-DLLAMA_BUILD_TOOLS=ON",
                "-DLLAMA_BUILD_SERVER=ON", f"-DLLAMA_BUILD_NUMBER={TAG[1:]}",
                f"-DLLAMA_BUILD_COMMIT={COMMIT[:12]}", *[f"-D{x}=OFF" for x in OFF]], build, log, env)
    cache = (build / "CMakeCache.txt").read_text().splitlines()
    if not all(f"{option}:BOOL=OFF" in cache for option in OFF):
        raise ValueError("Unconfirmed inference build options")
    run_logged(["cmake", "--build", build, "--target", "llama-server",
                "--parallel", str(recipe["jobs"])], build, log, env)
    server = build / "homestead-llama-server"
    run_logged([host / "bin/x86_64-homestead-linux-gnu-strip", "-o", server,
                build / "bin/llama-server"], build, log, env)
    elf = subprocess.check_output(["readelf", "-hd", server], text=True, env=env)
    needed = set(re.findall(r"\(NEEDED\).*?\[([^\]]+)\]", elf))
    if ("X86-64" not in elf or "BIND_NOW" not in elf or "libc.so.6" not in needed
            or needed - {"libc.so.6", "libm.so.6", "libstdc++.so.6", "libgcc_s.so.1",
                         "libatomic.so.1", "ld-linux-x86-64.so.2"}):
        raise ValueError("Unexpected optional engine ABI")
    record = dict(tag=TAG, archive=ARCHIVE, commit=COMMIT, sha256=digest(server),
                  size=server.stat().st_size)
    with (build / "server.json").open("x") as output:
        json.dump(record, output, sort_keys=True)
    return verify(root, host)[1]
