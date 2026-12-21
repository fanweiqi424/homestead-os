"""Package the reviewed offline input. Never execute or extract an upstream installer."""
from contextlib import contextmanager
import hashlib
import io
import json
import os
from pathlib import Path
import secrets
import stat
import tarfile
import tempfile
import time

from bundle import ABI, package, sign

HERE = Path(__file__).resolve().parent
RECIPE = HERE / "src/src/forge/recipe.json"
PIN = json.loads(RECIPE.read_bytes())
ARCHIVE = "gmp-6.3.0.tar.xz"


def verify(data, expected):
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError("Forge input checksum mismatch")
    return data


def index():
    """Only search hints. No source or installation authority comes from this list."""
    source = HERE.parents[2] / "docs/knowledge/upstream-catalogue.json"
    entries = json.loads(source.read_bytes())
    if entries["schema_version"] != 1 or len(entries["entries"]) > 1024:
        raise ValueError("Invalid upstream catalogue")
    rows = [[e[k] for k in ("name", "url", "purpose", "priority")] for e in entries["entries"]]
    if not any(row[:2] == [PIN["project"], PIN["homepage"]] for row in rows):
        raise ValueError("Reviewed upstream missing")
    raw = json.dumps(rows, ensure_ascii=False, separators=(",", ":")).encode()
    return verify(raw, PIN["index_sha256"])


def approval():
    name, version = PIN["component"].split("@")
    return dict(schema=1, abi=ABI, name=name, version=version, kind="tool",
                capabilities=[PIN["capability"]], dependencies=[PIN["source"]], cpu_flags=["sse2"],
                files=[dict(path="bin/" + name, executable=True, size=PIN["binary_bytes"],
                            sha256=PIN["binary_sha256"])])


def install_metadata(directory, key):
    """A signed expected result, separate from the installable catalogue."""
    directory.mkdir()
    (directory / "upstreams.json").write_bytes(index())
    sign(directory, key, approval())


def members(data, prefix, pins):
    """Read only exact, bounded regular members, never materialize archive paths."""
    wanted = {prefix + "/" + member: member for member in pins}
    results = {}
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:*") as archive:
        for m in archive:
            if m.name not in wanted:
                continue
            name = wanted[m.name]
            if not m.isfile() or m.size > 131072 or name in results:
                raise ValueError("Invalid Forge source member")
            results[name] = verify(archive.extractfile(m).read(), pins[name])
    if results.keys() != pins.keys():
        raise ValueError("Missing Forge source or license")
    return results


@contextmanager
def cache_directory(path, create=False):
    """Open each directory once without following links, including cache ancestors."""
    if not path.is_absolute() or ".." in path.parts:
        raise ValueError("Invalid Forge cache directory")
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    fd = os.open("/", flags)
    try:
        for i, part in enumerate(path.parts[1:], 1):
            try:
                child = os.open(part, flags, dir_fd=fd)
            except FileNotFoundError:
                if not create or i != len(path.parts) - 1:
                    raise ValueError("Reviewed source not cached. Owner acquisition required") from None
                os.mkdir(part, mode=0o700, dir_fd=fd)
                child = os.open(part, flags, dir_fd=fd)
            except OSError:
                raise ValueError("Invalid Forge cache directory") from None
            os.close(fd)
            fd = child
        yield fd
    finally:
        os.close(fd)


def read_archive(directory):
    try:
        before = os.stat(ARCHIVE, dir_fd=directory, follow_symlinks=False)
        if not stat.S_ISREG(before.st_mode):
            raise ValueError("Invalid Forge archive type")
        fd = os.open(ARCHIVE, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory)
    except FileNotFoundError:
        raise
    except OSError:
        raise ValueError("Invalid Forge archive") from None
    with os.fdopen(fd, "rb") as source:
        info = os.fstat(fd)
        if not os.path.samestat(before, info) or info.st_size != PIN["archive_bytes"]:
            raise ValueError("Invalid Forge archive size or type")
        data = source.read(info.st_size + 1)
        if len(data) != info.st_size:
            raise ValueError("Forge archive changed while reading")
        return verify(data, PIN["archive_sha256"])


def verify_package(buildroot):
    hashes = (buildroot / "package/gmp/gmp.hash").read_text().splitlines()
    required = {ARCHIVE: PIN["archive_sha256"], **{
        f: PIN["members"][f] for f in ("COPYING.LESSERv3", "COPYINGv2")}}
    if any(["sha256", digest, name] not in [line.split() for line in hashes]
           for name, digest in required.items()):
        raise ValueError("GMP pin disagrees with the checked Buildroot package")


def read_response(response, deadline):
    size = PIN["archive_bytes"]
    if (response.status != 200 or response.getheader("Content-Encoding", "identity") != "identity"
            or response.getheader("Content-Length") != str(size)
            or response.getheader("Transfer-Encoding") is not None):
        raise ValueError("Unexpected source response")
    data = bytearray()
    while len(data) < size:
        chunk = response.read1(min(65536, size - len(data)))
        if not chunk or time.monotonic() > deadline:
            raise ValueError("Incomplete source download")
        data.extend(chunk)
    return bytes(data)


def fetch(url):
    """Explicit owner operation only. Fixed origin, no redirects, credentials or proxies."""
    path = "/gnu/gmp/" + ARCHIVE
    if url != "https://ftp.gnu.org" + path:
        raise ValueError("Unreviewed source endpoint")
    try:
        import http.client
        import ssl
        conn = http.client.HTTPSConnection("ftp.gnu.org", timeout=15, context=ssl.create_default_context())
    except (ImportError, OSError):
        raise ValueError("Forge requires verified HTTPS support") from None
    deadline = time.monotonic() + 60
    try:
        conn.request("GET", path, headers={"Accept-Encoding": "identity"})
        with conn.getresponse() as response:
            return read_response(response, deadline)
    except (http.client.HTTPException, OSError):
        raise ValueError("Forge source transfer failed") from None
    finally:
        conn.close()


def publish(directory, data):
    """Refuse even a racing or corrupt prior entry. Verify before writing anything."""
    if len(data) != PIN["archive_bytes"]:
        raise ValueError("Unexpected source size")
    verify(data, PIN["archive_sha256"])
    members(data, "gmp-6.3.0", PIN["members"])
    tmp = ".forge-" + secrets.token_hex(16)
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=directory)
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
            f.flush()
            os.fsync(fd)
            os.link(tmp, ARCHIVE, src_dir_fd=directory, dst_dir_fd=directory, follow_symlinks=False)
    finally:
        os.unlink(tmp, dir_fd=directory)
    os.fsync(directory)


def acquire(downloads, allow_download=False):
    with cache_directory(downloads / "gmp", create=allow_download) as directory:
        try:
            data = read_archive(directory)
            cached = True
        except FileNotFoundError:
            if not allow_download:
                raise ValueError("Reviewed source not cached. Owner acquisition required") from None
            publish(directory, fetch(PIN["archive_url"]))
            data = read_archive(directory)
            cached = False
    return members(data, "gmp-6.3.0", PIN["members"]), cached


def source_bundle(downloads, buildroot, output, key):
    verify_package(buildroot)
    files, _ = acquire(downloads)
    files["mini-gmp/binomial.c"] = verify((HERE / "binomial.c").read_bytes(), PIN["adapter_sha256"])
    files["recipe.json"] = RECIPE.read_bytes()
    name, version = PIN["source"].split("@")
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        paths = []
        for i, (member, data) in enumerate(sorted(files.items())):
            file = Path(tmp) / str(i)
            file.write_bytes(data)
            paths.append(("share/forge/gmp/" + member, file, False))
        package(output, key, dict(name=name, version=version, kind="library",
                                  capabilities=["source.mini-gmp"]), paths)


def check_reference(downloads, buildroot, scratch):
    """Verify the independent builder pin without executing the output or touching trust."""
    import resource
    import subprocess
    from bundle import generate_key
    key = scratch / "temporary.key"
    generate_key(key)
    bundle = scratch / "bundle"
    source_bundle(downloads, buildroot, bundle, key)
    # Rehearse the exclusive handoff on real verified bytes in scratch only.
    with cache_directory(downloads / "gmp") as source:
        original = read_archive(source)
    with cache_directory(scratch / "gmp", create=True) as target:
        publish(target, original)
        try:
            publish(target, original)
        except FileExistsError:
            pass
        else:
            raise ValueError("Forge allowed a cache replacement")
        if os.listdir(target) != [ARCHIVE]:
            raise ValueError("Leftover temporary cache entry")
    acquire(scratch)
    with (scratch / "gmp" / ARCHIVE).open("r+b") as bad:
        bad.write(bytes([original[0] ^ 1]))
    try:
        acquire(scratch)
    except ValueError as error:
        if "checksum mismatch" not in str(error):
            raise
    else:
        raise ValueError("Forge accepted damaged source bytes")
    manifest = json.loads((bundle / "manifests" / (PIN["source"] + ".json")).read_bytes())
    compiler = buildroot / "output/host/bin"
    for item in manifest["files"]:
        data = verify((bundle / "objects" / item["sha256"]).read_bytes(), item["sha256"])
        if item["path"].endswith((".c", ".h")):
            (scratch / Path(item["path"]).name).write_bytes(data)
    resource.setrlimit(resource.RLIMIT_CPU, (30, 30))
    resource.setrlimit(resource.RLIMIT_FSIZE, (4 << 20, 4 << 20))
    resource.setrlimit(resource.RLIMIT_AS, (512 << 20, 512 << 20))
    binary = scratch / "program"
    for _ in range(2):
        subprocess.run([compiler / "x86_64-homestead-linux-gnu-gcc.br_real", *PIN["flags"],
                        "mini-gmp.c", "binomial.c", "-o", binary], check=True, cwd=scratch,
                       env=dict(PATH=f"{compiler}:/usr/bin:/bin", LANG="C", TMPDIR=str(scratch)),
                       timeout=40)
        actual = hashlib.sha256(binary.read_bytes()).hexdigest()
        size = binary.stat().st_size
        if actual != PIN["binary_sha256"] or size != PIN["binary_bytes"]:
            raise ValueError(f"Unapproved Forge output: {size} bytes, sha256 {actual}")
    elf = subprocess.check_output(["readelf", "-d", binary], text=True)
    needed = [line.split("[")[-1].split("]")[0] for line in elf.splitlines() if "(NEEDED)" in line]
    if needed != ["libc.so.6"] or "BIND_NOW" not in elf or "RPATH" in elf or "RUNPATH" in elf:
        raise ValueError("Unexpected Forge reference linkage")
    print(json.dumps(dict(reference_builds=2, bytes=PIN["binary_bytes"], sha256=PIN["binary_sha256"],
                          libraries=needed, source_files=len(manifest["files"]))))
