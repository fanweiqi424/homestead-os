"""Package the reviewed offline input. Never execute or extract an upstream installer."""
import hashlib
import io
import json
from pathlib import Path
import tarfile
import tempfile

from bundle import ABI, package, sign

HERE = Path(__file__).resolve().parent
RECIPE = HERE / "src/src/forge/recipe.json"
PIN = json.loads(RECIPE.read_bytes())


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


def read_archive(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size != PIN["archive_bytes"]:
        raise ValueError("Missing or invalid pinned GMP archive")
    return verify(path.read_bytes(), PIN["archive_sha256"])


def source_bundle(downloads, buildroot, output, key):
    archive = "gmp-6.3.0.tar.xz"
    hashes = (buildroot / "package/gmp/gmp.hash").read_text().splitlines()
    required = {archive: PIN["archive_sha256"], **{
        f: PIN["members"][f] for f in ("COPYING.LESSERv3", "COPYINGv2")}}
    if any(["sha256", digest, name] not in [line.split() for line in hashes]
           for name, digest in required.items()):
        raise ValueError("GMP pin disagrees with the checked Buildroot package")
    data = read_archive(downloads / "gmp" / archive)
    files = members(data, "gmp-6.3.0", PIN["members"])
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
        verify(binary.read_bytes(), PIN["binary_sha256"])
        if binary.stat().st_size != PIN["binary_bytes"]:
            raise ValueError("Unexpected Forge output size")
    elf = subprocess.check_output(["readelf", "-d", binary], text=True)
    needed = [line.split("[")[-1].split("]")[0] for line in elf.splitlines() if "(NEEDED)" in line]
    if needed != ["libc.so.6"] or "BIND_NOW" not in elf or "RPATH" in elf or "RUNPATH" in elf:
        raise ValueError("Unexpected Forge reference linkage")
    print(json.dumps(dict(reference_builds=2, bytes=PIN["binary_bytes"], sha256=PIN["binary_sha256"],
                          libraries=needed, source_files=len(manifest["files"]))))
