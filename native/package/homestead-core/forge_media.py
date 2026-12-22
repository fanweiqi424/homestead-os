"""Package the reviewed offline input. Never execute or extract an upstream installer."""
from contextlib import contextmanager
import hashlib
import io
import json
import math
import os
from pathlib import Path
import re
import secrets
import stat
import tarfile
import tempfile
import time

from bundle import ABI, package, sign

HERE = Path(__file__).resolve().parent
RECIPE = HERE / "src/src/forge/recipe.json"


def recipe_bytes(pin):
    """One canonical, fully resolved recipe per source, independent of other entries."""
    return json.dumps(pin, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


def reference(tool, item):
    """Independent host oracle for every pinned qualification vector."""
    if tool == "forge_binomial" and set(item) == {"n", "k"}:
        n, k = item["n"], item["k"]
        if type(n) is int and type(k) is int and 0 <= k <= n <= 4096:
            return str(math.comb(n, k))
    if tool == "forge_dot" and set(item) == {"x", "y"}:
        x, y = item["x"], item["y"]
        if (isinstance(x, list) and isinstance(y, list) and 1 <= len(x) == len(y) <= 256
                and all(type(v) is int and -32768 <= v <= 32767 for v in x + y)):
            return str(sum(a*b for a,b in zip(x, y, strict=True)))
    raise ValueError("Invalid Forge qualification input")


def validate(pins):
    """Validate even unused recipes before accessing a cache or signing media."""
    if not 1 <= len(pins) <= 32:
        raise ValueError("Invalid recipe count")
    for key in ("component", "source", "package", "source_capability"):
        if len({p[key] for p in pins}) != len(pins):
            raise ValueError("Ambiguous Forge recipe")
    for p in pins:
        def safe(name):
            return all(re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9+_.-]{0,199}", part)
                       for part in name.split("/"))
        members = p["members"]
        work = p["directory"] + "/"
        local = {work + name for name in p["adapters"]}
        files = set(members) | local
        hashes = [p[k] for k in ("binary_sha256","index_sha256","sdk_sha256","archive_sha256")]
        if (p["schema"] != 1 or not 0 < p["binary_bytes"] <= 131064
                or not 0 < p["archive_bytes"] <= 64 * 2**20
                or not re.fullmatch(r"[a-z][a-z0-9_-]{0,63}", p["package"])
                or not all(safe(p[k]) and "/" not in p[k] for k in ("archive", "archive_prefix"))
                or not all(safe(name) for name in files) or local.intersection(members)
                or not p["license_files"] or not set(p["license_files"]) <= members.keys()
                or not p["adapters"] or any("/" in name for name in p["adapters"])
                or not p["units"] or any("/" in unit or not unit.endswith(".c") or work + unit not in files
                                         for unit in p["units"])
                or not all(re.fullmatch("[a-f0-9]{64}", h)
                           for h in hashes + list(members.values()) + list(p["adapters"].values()))
                or not 1 <= len(p["cases"]) <= 16 or not 0 <= p["benchmark"] < len(p["cases"])
                or any(reference(p["tool"], c["input"]) != c["expected"] for c in p["cases"])):
            raise ValueError("Invalid Forge recipe")


def load():
    book = json.loads(RECIPE.read_bytes())
    if set(book) != {"common", "recipes"} or any(book["common"].keys() & r.keys() for r in book["recipes"]):
        raise ValueError("Unexpected Forge recipe overrides")
    pins = [book["common"] | r for r in book["recipes"]]
    validate(pins)
    return pins


RECIPES = load()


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
    if any([p["project"], p["homepage"]] not in [row[:2] for row in rows] for p in RECIPES):
        raise ValueError("Reviewed upstream missing")
    raw = json.dumps(rows, ensure_ascii=False, separators=(",", ":")).encode()
    return verify(raw, RECIPES[0]["index_sha256"])


def approval(pin):
    name, version = pin["component"].split("@")
    return dict(schema=1, abi=ABI, name=name, version=version, kind="tool",
                capabilities=[pin["capability"]], dependencies=[pin["source"]], cpu_flags=["sse2"],
                files=[dict(path="bin/" + name, executable=True, size=pin["binary_bytes"],
                            sha256=pin["binary_sha256"])])


def install_metadata(directory, key):
    """A signed expected result, separate from the installable catalogue."""
    directory.mkdir()
    (directory / "upstreams.json").write_bytes(index())
    for pin in RECIPES:
        sign(directory, key, approval(pin))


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


def read_archive(directory, pin):
    try:
        before = os.stat(pin["archive"], dir_fd=directory, follow_symlinks=False)
        if not stat.S_ISREG(before.st_mode):
            raise ValueError("Invalid Forge archive type")
        fd = os.open(pin["archive"], os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory)
    except FileNotFoundError:
        raise
    except OSError:
        raise ValueError("Invalid Forge archive") from None
    with os.fdopen(fd, "rb") as source:
        info = os.fstat(fd)
        if not os.path.samestat(before, info) or info.st_size != pin["archive_bytes"]:
            raise ValueError("Invalid Forge archive size or type")
        data = source.read(info.st_size + 1)
        if len(data) != info.st_size:
            raise ValueError("Forge archive changed while reading")
        return verify(data, pin["archive_sha256"])


def verify_package(buildroot, pin):
    name = pin["package"]
    rows = (buildroot / "package" / name / (name + ".hash")).read_text().splitlines()
    hashes = [row.split() for row in rows]
    required = {pin["archive"]: pin["archive_sha256"]}
    required.update((file, pin["members"][file]) for file in pin["license_files"])
    if any(["sha256", digest, file] not in hashes for file, digest in required.items()):
        raise ValueError(f"{name} pin disagrees with the checked Buildroot package")


def read_response(response, deadline, size):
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


def fetch(pin):
    """Explicit owner operation only. Fixed origin, no redirects, credentials or proxies."""
    from urllib.parse import urlsplit
    url = pin["download_url"]
    if pin not in RECIPES or url not in (
            f"https://ftp.gnu.org/gnu/{pin['package']}/{pin['archive']}",
            f"https://sources.buildroot.net/{pin['package']}/{pin['archive']}"):
        raise ValueError("Unreviewed source endpoint")
    endpoint = urlsplit(url)
    try:
        import http.client
        import ssl
        conn = http.client.HTTPSConnection(endpoint.hostname, timeout=15, context=ssl.create_default_context())
    except (ImportError, OSError):
        raise ValueError("Forge requires verified HTTPS support") from None
    deadline = time.monotonic() + 60
    try:
        conn.request("GET", endpoint.path, headers={"Accept-Encoding": "identity"})
        with conn.getresponse() as response:
            return read_response(response, deadline, pin["archive_bytes"])
    except (http.client.HTTPException, OSError):
        raise ValueError("Forge source transfer failed") from None
    finally:
        conn.close()


def publish(directory, pin, data):
    """Refuse even a racing or corrupt prior entry. Verify before writing anything."""
    if len(data) != pin["archive_bytes"]:
        raise ValueError("Unexpected source size")
    verify(data, pin["archive_sha256"])
    members(data, pin["archive_prefix"], pin["members"])
    tmp = ".forge-" + secrets.token_hex(16)
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=directory)
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
            f.flush()
            os.fsync(fd)
            os.link(tmp, pin["archive"], src_dir_fd=directory, dst_dir_fd=directory, follow_symlinks=False)
    finally:
        os.unlink(tmp, dir_fd=directory)
    os.fsync(directory)


def acquire(downloads, pin, allow_download=False):
    with cache_directory(downloads / pin["package"], create=allow_download) as directory:
        try:
            data = read_archive(directory, pin)
            cached = True
        except FileNotFoundError:
            if not allow_download:
                raise ValueError("Reviewed source not cached. Owner acquisition required") from None
            publish(directory, pin, fetch(pin))
            data = read_archive(directory, pin)
            cached = False
    return members(data, pin["archive_prefix"], pin["members"]), cached


def source_bundle(downloads, buildroot, output, key):
    for pin in RECIPES:
        verify_package(buildroot, pin)
        files, _ = acquire(downloads, pin)
        package_dir = pin["package"]
        for filename, digest in pin["adapters"].items():
            path = HERE / "adapters" / package_dir / filename
            files[pin["directory"] + "/" + filename] = verify(path.read_bytes(), digest)
        files["recipe.json"] = recipe_bytes(pin)
        name, version = pin["source"].split("@")
        with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
            paths = []
            for i, (member, data) in enumerate(sorted(files.items())):
                file = Path(tmp) / str(i)
                file.write_bytes(data)
                paths.append((f"share/forge/{package_dir}/{member}", file, False))
            package(output / package_dir, key, dict(name=name, version=version, kind="library",
                    capabilities=[pin["source_capability"]]), paths)


def check_reference(downloads, buildroot, scratch):
    """Verify all independent builder pins without executing the outputs or touching trust."""
    import resource
    from bundle import generate_key
    key = scratch / "temporary.key"
    generate_key(key)
    bundle = scratch / "bundle"
    source_bundle(downloads, buildroot, bundle, key)
    for pin in RECIPES:
        check_cache(downloads, scratch, pin)
    # Apply compiler limits only after the archive-sized scratch check.
    resource.setrlimit(resource.RLIMIT_CPU, (30, 30))
    resource.setrlimit(resource.RLIMIT_FSIZE, (4 << 20, 4 << 20))
    resource.setrlimit(resource.RLIMIT_AS, (512 << 20, 512 << 20))
    for pin in RECIPES:
        with tempfile.TemporaryDirectory(dir=scratch) as tmp:
            check_one(downloads, buildroot, Path(tmp), bundle / pin["package"], pin)


def check_cache(downloads, scratch, pin):
    # Rehearse the exclusive handoff on real verified bytes in scratch only.
    with cache_directory(downloads / pin["package"]) as source:
        original = read_archive(source, pin)
    with cache_directory(scratch / pin["package"], create=True) as target:
        publish(target, pin, original)
        try:
            publish(target, pin, original)
        except FileExistsError:
            pass
        else:
            raise ValueError("Forge allowed a cache replacement")
        if os.listdir(target) != [pin["archive"]]:
            raise ValueError("Leftover temporary cache entry")
    acquire(scratch, pin)
    with (scratch / pin["package"] / pin["archive"]).open("r+b") as bad:
        bad.write(bytes([original[0] ^ 1]))
    try:
        acquire(scratch, pin)
    except ValueError as error:
        if "checksum mismatch" not in str(error):
            raise
    else:
        raise ValueError("Forge accepted damaged source bytes")


def check_one(downloads, buildroot, scratch, bundle, pin):
    import subprocess
    manifest = json.loads((bundle / "manifests" / (pin["source"] + ".json")).read_bytes())
    compiler = buildroot / "output/host/bin"
    for item in manifest["files"]:
        data = verify((bundle / "objects" / item["sha256"]).read_bytes(), item["sha256"])
        prefix = f"share/forge/{pin['package']}/{pin['directory']}/"
        if item["path"].startswith(prefix):
            relative = item["path"][len(prefix):]
            (scratch / relative).parent.mkdir(exist_ok=True, parents=True)
            (scratch / relative).write_bytes(data)
    binary = scratch / "program"
    for _ in range(2):
        subprocess.run([compiler / "x86_64-homestead-linux-gnu-gcc.br_real", *pin["flags"],
                        *pin["units"], "-o", binary], check=True, cwd=scratch,
                       env=dict(PATH=f"{compiler}:/usr/bin:/bin", LANG="C", TMPDIR=str(scratch)),
                       timeout=40)
        actual = hashlib.sha256(binary.read_bytes()).hexdigest()
        size = binary.stat().st_size
        if actual != pin["binary_sha256"] or size != pin["binary_bytes"]:
            raise ValueError(f"Unapproved Forge output: {size} bytes, sha256 {actual}")
    elf = subprocess.check_output(["readelf", "-d", binary], text=True)
    needed = [line.split("[")[-1].split("]")[0] for line in elf.splitlines() if "(NEEDED)" in line]
    if needed != ["libc.so.6"] or "BIND_NOW" not in elf or "RPATH" in elf or "RUNPATH" in elf:
        raise ValueError("Unexpected Forge reference linkage")
    print(json.dumps(dict(component=pin["component"], reference_builds=2, bytes=pin["binary_bytes"], sha256=pin["binary_sha256"],
                          libraries=needed, source_files=len(manifest["files"]))))
