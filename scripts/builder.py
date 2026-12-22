"""Container-side operations. Run through homestead.py as the non-root builder."""
import argparse
import fcntl
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time

AUTH_KEYS = {"BR2_TARGET_ENABLE_ROOT_LOGIN", "BR2_TARGET_GENERIC_ROOT_PASSWD"}
FORBIDDEN = {"shadow", "gshadow", "passwd", "machine-id", ".env", ".config", "secrets",
             "credentials", ".git", ".ssh", ".aws", "trust.json"}


def digest(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def footprint(image):
    """Report ext4 allocations without mounting the root or exposing its identifiers."""
    data = subprocess.check_output(["dumpe2fs", "-h", image], stderr=subprocess.DEVNULL,
                                   text=True, env=dict(os.environ, LC_ALL="C"))
    fields = {name: int(value) for name, value in re.findall(
        r"^(Block count|Free blocks|Overhead clusters|Block size|Cluster size):\s+([0-9]+)\s*$", data, re.M)}
    block = fields["Block size"]
    used = (fields["Block count"] - fields["Free blocks"]) * block
    overhead = fields["Overhead clusters"] * fields.get("Cluster size", block)
    if not 0 < overhead < used <= image.stat().st_size:
        raise ValueError("Invalid ext4 accounting")
    return {"image_bytes": image.stat().st_size, "allocated_bytes": used,
            "filesystem_overhead_bytes": overhead, "installed_bytes": used - overhead}


def validate_minimal(target):
    """Reject interpreter files, Python launchers and ELF dependencies throughout the target."""
    unwanted = {"gcc", "g++", "cmake", "make", "rustc", "cargo", "ninja", "postgres", "psql",
                "homestead-check", "homestead-qa-provider", "homestead-local", "homestead-fixture",
                "homestead-smoke.service", "homestead-smoke.timer", "postgresql.service",
                "provider.token", "provider.crt", "covenant.pub", "pilot.json",
                "homestead-security-local", "advisor.json", "storage.json", "covenant-media.pub",
                "covenant-owner.pub", "covenant.sig", "covenant.man", "homestead-resident",
                "homestead-llama-server", "homestead-models", "homestead-model.gguf",
                "smartd", "smartd.service", "lvm2-monitor.service", "lvm-devices-import.path"}
    elfs = 0
    for path in target.rglob("*"):
        name = path.name.lower()
        if (name in unwanted or name.endswith((".py", ".pyc", ".pyo", ".gguf"))
                or name in {"qa-llama-server", "llama-server"}
                or name.startswith(("libpython", "python3", "python2", "pypy")) or name in {"python", "pip", "pip3", "__pycache__"}):
            raise ValueError("Unexpected interpreter, QA or engineering file in Core")
        if path.is_symlink():
            if any(part.startswith(("python", "libpython", "pypy")) for part in str(path.readlink()).lower().split("/")):
                raise ValueError("Unexpected Python link in Core")
            continue
        if not path.is_file() or name in FORBIDDEN:
            continue
        if not path.is_relative_to(target / "usr") and not path.stat().st_mode & 0o111 and ".so" not in name:
            continue
        with path.open("rb") as f:
            prefix = f.read(256)
        if prefix.startswith(b"#!") and any(x in prefix.splitlines()[0].lower() for x in (b"python", b"pypy")):
            raise ValueError("Unexpected Python launcher in Core")
        if prefix.startswith(b"\x7fELF"):
            elfs += 1
            linkage = subprocess.check_output(["readelf", "-d", path], stderr=subprocess.DEVNULL)
            if b"libpython" in linkage.lower():
                raise ValueError("Unexpected Python runtime dependency in Core")
    if not elfs:
        raise ValueError("No target ELF files found")
    return elfs


def config_values(text):
    values = {}
    for line in text.splitlines():
        if line.startswith("BR2_") and "=" in line:
            key, value = line.split("=", 1)
            values[key] = value
        elif line.startswith("# BR2_") and line.endswith(" is not set"):
            values[line[2:-11]] = "n"
    return values


def render_config(text, stage, workspace, local_config=""):
    """Keep authentication in memory/local output, never in a staged recipe."""
    values = config_values(text)
    if values.get("BR2_TARGET_GENERIC_ROOT_PASSWD", '""') != '""':
        raise ValueError("The versioned defconfig must not contain a password")
    if values.get("BR2_TARGET_ENABLE_ROOT_LOGIN") != "n":
        raise ValueError("The versioned defconfig must disable root login")
    replacements = {
        "BR2_DL_DIR": f'"{workspace}/downloads"',
        "BR2_CCACHE_DIR": f'"{workspace}/ccache"',
        "BR2_ROOTFS_OVERLAY": f'"{stage}/homestead-overlay"',
        "BR2_LINUX_KERNEL_CONFIG_FRAGMENT_FILES": f'"{stage}/homestead-kernel/base.config"',
    }
    local = config_values(local_config)
    replacements.update({k: local[k] for k in AUTH_KEYS if k in local})
    lines = [line for line in text.splitlines()
             if not any(line.startswith(k + "=") or line == f"# {k} is not set"
                        for k in replacements)]
    for key, value in replacements.items():
        lines.append(f"# {key} is not set" if value == "n" else f"{key}={value}")
    return "\n".join(lines) + "\n"


def unpack_inputs(data, destination):
    """Reject traversal, links, credentials and unexpected roots before writing."""
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as archive:
        members = archive.getmembers()
        seen = set()
        for m in members:
            p = PurePosixPath(m.name)
            allowed = (m.name in {"homestead_defconfig", "docs/knowledge/upstream-catalogue.json"} or
                       p.parts[0] in {"homestead-overlay", "homestead-kernel", "build", "scripts", "native"})
            if (not m.isfile() or p.is_absolute() or ".." in p.parts or
                    any(x in FORBIDDEN for x in p.parts) or not allowed or
                    p.suffix.lower() in {".key", ".pem", ".token", ".pfx", ".p12"} or p.name.startswith(".env") or
                    m.name in seen or m.size > 2**20):
                raise ValueError("Unsafe build input archive")
            seen.add(m.name)
        for m in members:
            p = destination / m.name
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(archive.extractfile(m).read())
            p.chmod(0o755 if "/usr/bin/" in m.name else 0o644)


def verify_source(source, archive, recipe):
    if digest(archive) != recipe["archive_sha256"]:
        raise ValueError("Buildroot archive checksum mismatch")
    count = 0
    with tarfile.open(archive) as t:
        for member in t:
            rel = PurePosixPath(member.name)
            if rel.parts[0] != source.name or rel.is_absolute() or ".." in rel.parts:
                raise ValueError("Unexpected Buildroot archive path")
            if member.isfile():
                p = source.joinpath(*rel.parts[1:])
                if p.is_symlink() or not p.is_file():
                    raise ValueError("Missing or linked Buildroot source file")
                if digest(p) != hashlib.sha256(t.extractfile(member).read()).hexdigest():
                    raise ValueError("Buildroot source differs from the pinned archive")
                count += 1
    return count


def extract_source(archive, workspace, source_name):
    """Extract pinned source without ever following an archived symlink.

    Buildroot includes absolute links meant for the target root filesystem.
    These must be preserved as links, but must never be extraction destinations.
    """
    destination = workspace / source_name
    if destination.exists() or destination.is_symlink():
        raise ValueError("Refusing to replace an existing source tree")
    with tarfile.open(archive) as tar:
        members = tar.getmembers()
        paths = {}
        for member in members:
            path = PurePosixPath(member.name)
            # Release archives can repeat directory headers (e.g. generated docs).
            if path in paths and member.isdir() and paths[path].isdir():
                continue
            if (not path.parts or path.parts[0] != source_name or path.is_absolute()
                    or ".." in path.parts or path in paths
                    or not (member.isfile() or member.isdir() or member.issym())):
                raise ValueError("Unsafe source archive member")
            paths[path] = member
        links = {path for path, member in paths.items() if member.issym()}
        if any(any(parent in links for parent in path.parents) for path in paths):
            raise ValueError("Archive would write through a symlink")
        with tempfile.TemporaryDirectory(prefix="source-staging-", dir=workspace) as tmp:
            staging = Path(tmp)
            for path, member in paths.items():
                target = staging / str(path)
                target.parent.mkdir(parents=True, exist_ok=True)
                if member.isdir():
                    target.mkdir(exist_ok=True)
                elif member.isfile():
                    with target.open("xb") as output:
                        shutil.copyfileobj(tar.extractfile(member), output)
                    target.chmod(member.mode & 0o755)
            for path in links:
                (staging / str(path)).symlink_to(paths[path].linkname)
            os.rename(staging / source_name, destination)


def run_logged(args, cwd, log, env=None):
    with open(log, "ab") as f:
        result = subprocess.run(args, cwd=cwd, stdout=f, stderr=subprocess.STDOUT, env=env)
    if result.returncode:
        raise RuntimeError(f"Build step failed ({result.returncode}); inspect the private builder log locally")


def release_image(state, run_id, revision):
    if not re.fullmatch(r"[a-f0-9]{64}", revision or ""):
        raise ValueError("Invalid input revision")
    if (state / "test-images").is_symlink():
        raise ValueError("Unexpected disposable root")
    if not re.fullmatch(r"[0-9]{16,20}", run_id or ""):
        raise ValueError("Invalid disposable run ID")
    run = state / "test-images" / run_id
    if (run.is_symlink() or (run / "revision").is_symlink()
            or (run / "revision").read_text() != revision):
        raise ValueError("Unknown disposable image")
    # Only this workflow's named disposable files, never a build or recovery image.
    names = ("rootfs.ext2", "bzImage", "native-sdk.ext2", "verity.raw", "initramfs.gz",
             "guest.rs", "benchmark", "fixture.gguf", "homestead-smoke.service",
             "homestead-smoke.timer", "debugfs.commands", "prepare.log", "revision")
    if any(p.name not in names or p.is_symlink() or not p.is_file() for p in run.iterdir()):
        raise ValueError("Unexpected files in disposable run")
    for name in names:
        (run / name).unlink(missing_ok=True)
    run.rmdir()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=["doctor", "bootstrap", "sync", "build", "sdk", "forge-source", "inference", "export", "trust", "trust-init", "trust-rollover", "trust-retire", "test-image", "pilot-image", "bench-image", "sdk-image", "forge-image", "cycle-image", "verity-image", "release-image"])
    parser.add_argument("--workspace", default="/workspace")
    parser.add_argument("--profile", choices=("core", "engineering"), default="core")
    parser.add_argument("--revision")
    parser.add_argument("--run")
    parser.add_argument("--key-id")
    parser.add_argument("--media-revision")
    parser.add_argument("--with-forge", action="store_true")
    parser.add_argument("--allow-download", action="store_true")
    parser.add_argument("--component")
    parser.add_argument("--recipe", required=True)
    args = parser.parse_args()
    if args.component and args.action != "forge-source":
        parser.error("--component applies only to forge-source")
    if args.allow_download and (args.action != "forge-source" or not args.component):
        parser.error("--allow-download requires forge-source and an explicit --component")
    if args.action == "forge-source" and args.profile != "core":
        parser.error("Forge acquisition requires Core")
    if os.getuid() == 0:
        raise ValueError("Build operations must run as builder, never root")
    recipe = json.loads(args.recipe)
    workspace = Path(args.workspace)
    if not re.fullmatch(r"/[A-Za-z0-9_./-]+", str(workspace)) or ".." in workspace.parts:
        raise ValueError("Workspace must be an absolute path without shell metacharacters")
    engineering = workspace / ("buildroot-" + recipe["buildroot_version"])
    state = workspace / "homestead-dev"
    minimal = args.profile == "core"
    work = state / "core" if minimal else state
    source = work / engineering.name if minimal else engineering
    if args.action == "doctor":
        print(json.dumps({"uid": os.getuid(), "cpus": os.cpu_count(),
                          "free_gib": round(shutil.disk_usage(workspace).free / 2**30, 1),
                          "source_exists": source.is_dir(),
                          "configured": (source / ".config").exists(),
                          "tools": {x: shutil.which(x) for x in
                                    ("python3", "make", "gcc", "rsync", "debugfs", "e2fsck")}}))
        return
    os.umask(0o077)
    state.mkdir(mode=0o700, exist_ok=True)
    work.mkdir(mode=0o700, exist_ok=True)
    # A complete exported snapshot has no shared build state. A subsequent
    # build can hold build.lock while this VM is finishing its last boot.
    if args.action == "release-image":
        release_image(state, args.run, args.revision)
        print(json.dumps({"released": True}))
        return
    with open(state / "build.lock", "a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise RuntimeError("Another workflow operation holds the builder lock") from None
        # Also refuse legacy/manual builds which do not use our lock.
        for comm in Path("/proc").glob("[0-9]*/comm"):
            try:
                if comm.read_text().strip() in {"make", "gmake", "ninja"}:
                    raise RuntimeError("An existing build process is running")
            except (FileNotFoundError, PermissionError):
                pass
        if shutil.disk_usage(workspace).free < recipe["minimum_free_gib"] * 2**30:
            raise RuntimeError("Insufficient builder reserve space")
        if args.action == "bootstrap":
            archive = workspace / (source.name + ".tar.xz")
            if digest(archive) != recipe["archive_sha256"]:
                raise ValueError("Buildroot archive checksum mismatch")
            if not source.exists():
                # Pinned upstream archive only; never download or replace an existing tree.
                extract_source(archive, source.parent, source.name)
            count = verify_source(source, archive, recipe)
            print(json.dumps({"source_verified_files": count, "archive_sha256": recipe["archive_sha256"]}))
            return
        if not args.revision or not re.fullmatch("[a-f0-9]{64}", args.revision):
            raise ValueError("A complete input revision digest is required")
        stage = state / "revisions" / args.revision
        if args.action == "sync":
            data = sys.stdin.buffer.read(16 * 2**20)
            if hashlib.sha256(data).hexdigest() != args.revision:
                raise ValueError("Input digest mismatch")
            if not stage.exists():
                stage.parent.mkdir(exist_ok=True)
                with tempfile.TemporaryDirectory(dir=stage.parent) as tmp:
                    unpack_inputs(data, Path(tmp))
                    render_config((Path(tmp) / "homestead_defconfig").read_text(), stage, workspace)
                    os.rename(tmp, stage)
            print(json.dumps({"revision": args.revision, "staged": True}))
            return
        if not stage.is_dir():
            raise ValueError("Run sync before building or testing")
        if (stage / "build/profile").read_text().strip() != args.profile:
            raise ValueError("Selected build profile does not match the staged revision")
        trust_dir = state / "trust"
        sys.path.insert(0, str(stage / "native/package/homestead-core"))
        sys.dont_write_bytecode = True
        if args.action == "forge-source":
            import forge_media
            verify_source(source, workspace / (source.name + ".tar.xz"), recipe)
            reports = []
            for pin in forge_media.RECIPES:
                if args.component and args.component != pin["component"]:
                    continue
                forge_media.verify_package(source, pin)
                files, cached = forge_media.acquire(workspace / "downloads", pin, args.allow_download)
                reports.append(dict(component=pin["component"], cached=cached,
                                    archive_sha256=pin["archive_sha256"], members=len(files)))
            if not reports:
                raise ValueError("Unreviewed Forge component")
            print(json.dumps(dict(verified=True, revision=args.revision, sources=reports)))
            return
        if args.action in {"inference", "pilot-image"}:
            if not minimal:
                raise ValueError("Inference qualification requires the Core toolchain")
            import inference
            if args.action == "inference":
                print(json.dumps(inference.build_server(state / "inference", source / "output/host",
                                                        recipe, run_logged)))
                return
            import qa_gguf
            server, info = inference.verify(state / "inference", source / "output/host")
            vector = qa_gguf.fixture()
            if recipe["pilot_qa"] != dict(engine=info["tag"], server_sha256=info["sha256"],
                                          fixture_sha256=hashlib.sha256(vector).hexdigest()):
                raise ValueError("Review and pin the exact server and GGUF before Pilot QA")
        if args.action.startswith("trust") or args.action == "build":
            import trust
            if args.action == "trust-init":
                previous = engineering / "output/target/usr/share/homestead/release.pub"
                trust.initialize(trust_dir, previous if previous.exists() else None, args.key_id)
            elif args.action == "trust-rollover":
                trust.rollover(trust_dir, args.key_id)
            elif args.action == "trust-retire":
                trust.retire(trust_dir, args.key_id)
            if not trust_dir.is_dir():
                raise ValueError("Release trust missing. Explicit trust-init or restore required")
            release = trust.summary(trust_dir)
            if args.action != "build":
                print(json.dumps(release))
                return
        if args.action == "build":
            verify_source(source, workspace / (source.name + ".tar.xz"), recipe)
            config = source / ".config"
            original = config.read_text() if config.exists() else ""
            auth_source = original
            if not original and minimal and (engineering / ".config").is_file():
                auth_source = (engineering / ".config").read_text()
            backup = work / "config-before-phase2"
            if original and not backup.exists():
                backup.write_text(original)
            local = work / "local_defconfig"
            local.write_text(render_config((stage / "homestead_defconfig").read_text(), stage, workspace, auth_source))
            log = work / f"build-{time.time_ns()}.log"
            env = dict(os.environ, HOMESTEAD_TRUST_DIR=str(trust_dir), PYTHONDONTWRITEBYTECODE="1",
                       SOURCE_DATE_EPOCH=str(recipe["source_date_epoch"]), TZ="UTC", LC_ALL="C")
            try:
                external = f"BR2_EXTERNAL={stage}/native"
                run_logged(["make", external, f"BR2_DEFCONFIG={local}", "defconfig"], source, log, env)
                configured = config_values(config.read_text())
                if configured.get("BR2_PACKAGE_HOMESTEAD_HARDWARE") != "y":
                    raise RuntimeError("Native hardware package not selected; check Rust and toolchain support")
                if configured.get("BR2_PACKAGE_HOMESTEAD_CORE") != "y":
                    raise RuntimeError("Native Core package not selected")
                if minimal and any(configured.get("BR2_PACKAGE_" + name) == "y"
                                   for name in ("PYTHON3", "POSTGRESQL", "MAKE", "LVM2_STANDARD_INSTALL")):
                    raise RuntimeError("Unexpected engineering dependency in minimal configuration")
                previous = config_values(auth_source)
                for key in AUTH_KEYS:
                    if key in previous and configured.get(key, "n") != previous[key]:
                        raise RuntimeError("Authentication preservation check failed")
            except Exception:
                if original:
                    config.write_text(original)
                raise
            # Cached dependencies only. Missing source archives must fail, not download.
            no_download = [f"BR2_{x}=/bin/false" for x in ("WGET", "GIT", "SVN", "HG", "BZR", "CVS", "SCP")]
            if minimal:
                # NLS stays off on target. Use the existing hash-pinned host
                # provider without fetching gettext-tiny just to run msgfmt.
                no_download.append("BR2_PACKAGE_PROVIDES_HOST_GETTEXT=host-gettext-gnu")
            # Local package input may change without a version bump. Rebuild only it.
            run_logged(["make", external, "homestead-hardware-dirclean", "homestead-core-dirclean"], source, log, env)
            run_logged(["make", external, f"-j{recipe['jobs']}", *no_download, "homestead-core"], source, log, env)
            target = source / "output/target"
            native = target / "usr/bin/homestead-hardware"
            with native.open("rb") as binary:
                header = binary.read(20)
            if header[:6] != b"\x7fELF\x02\x01" or header[18:20] != b"\x3e\x00":
                raise RuntimeError("Native collector must be a little-endian x86-64 ELF")
            dynamic = subprocess.check_output(["readelf", "-d", native], text=True)
            if "libpython" in dynamic.lower():
                raise RuntimeError("Unexpected Python linkage in native collector")
            core_binary = target / "usr/bin/homestead-core"
            core_dynamic = subprocess.check_output(["readelf", "-d", core_binary], text=True)
            if "libpython" in core_dynamic.lower() or "libcrypto.so.3" not in core_dynamic:
                raise RuntimeError("Unexpected Core linkage")
            # Buildroot overlays do not remove stale files automatically. Remove
            # only the retired, project-owned collector; never touch checkpoints.
            legacy = target / "usr/lib/homestead/hardware.py"
            legacy.unlink(missing_ok=True)
            cache = legacy.parent / "__pycache__"
            if cache.is_dir() and not cache.is_symlink():
                for stale in cache.glob("hardware.*.pyc"):
                    stale.unlink()
            run_logged(["make", external, f"-j{recipe['jobs']}", *no_download], source, log, env)
            images = source / "output/images"
            result = {"revision": args.revision, "build": "passed", "jobs": recipe["jobs"],
                      "authentication_preserved": True,
                      "core_libraries": re.findall(r"\(NEEDED\).*?\[([^\]]+)\]", core_dynamic),
                      "collector_libraries": re.findall(r"\(NEEDED\).*?\[([^\]]+)\]", dynamic),
                      "images": {n: digest(images / n) for n in ("bzImage", "rootfs.ext2")}}
            result["profile"] = args.profile
            result["release"] = release
            result["footprint"] = footprint(images / "rootfs.ext2")
            if minimal:
                kernel = source / "output/build" / ("linux-" + configured["BR2_LINUX_KERNEL_CUSTOM_VERSION_VALUE"].strip('"'))
                options = set((kernel / ".config").read_text().splitlines())
                required = ("USB_STORAGE", "USB_UAS", "USB_XHCI_PCI", "BLK_DEV_SD", "VFAT_FS", "EXFAT_FS",
                            "NLS_CODEPAGE_437", "NLS_ISO8859_1", "NLS_UTF8", "MEMCG", "CFS_BANDWIDTH",
                            "CGROUP_PIDS", "CGROUP_BPF", "SECCOMP_FILTER")
                missing = [name for name in required if f"CONFIG_{name}=y" not in options]
                if missing:
                    raise ValueError("Missing Core kernel capabilities: " + ", ".join(missing))
                result["python_free_elfs"] = validate_minimal(target)
                for program in ("bin/homestead-broker", "bin/homestead-security",
                                "libexec/homestead-pilot", "libexec/homestead-tool"):
                    path = target / "usr" / program
                    if not os.access(path, os.X_OK) or path.is_symlink():
                        raise ValueError("Missing native security or Pilot executable")
                    flags = subprocess.check_output(["readelf", "-d", path])
                    if b"BIND_NOW" not in flags or b"libpython" in flags.lower():
                        raise ValueError("Unexpected native security or Pilot linkage")
            (work / "last-build.json").write_text(json.dumps(result, indent=2) + "\n")
            print(json.dumps(result))
            return
        if args.action == "sdk":
            record = json.loads((work / "last-build.json").read_text())
            if record["revision"] != args.revision or record["profile"] != args.profile:
                raise ValueError("Build the selected profile before generating optional media")
            import trust
            if record["release"] != trust.summary(trust_dir):
                raise ValueError("Rebuild this profile after modifying release trust")
            key, _ = trust.load(trust_dir)
            images = source / "output/images"
            if any(digest(images / n) != h for n, h in record["images"].items()):
                raise ValueError("Built images changed since recorded build")
            data = sys.stdin.buffer.read(2**20)
            if hashlib.sha256(data).hexdigest() != args.media_revision:
                raise ValueError("SDK source digest mismatch")
            tools = json.loads(data)
            if set(tools) != {"sdk.py", "cmake_local.py"}:
                raise ValueError("Unexpected SDK generator")
            with tempfile.TemporaryDirectory(dir=work) as tmp:
                scratch = Path(tmp)
                for name, text in tools.items():
                    (scratch / name).write_text(text)
                sys.path.insert(0, tmp)
                from sdk import make_media
                output = engineering / "output"
                build = source / "output/build/homestead-core-0.1.0"
                hardware = stage / "native/package/homestead-hardware/src"
                os.environ["PATH"] = f"{output}/host/bin:" + os.environ["PATH"]
                addon = None
                if args.with_forge:
                    from forge_media import source_bundle
                    def addon(path):
                        source_bundle(workspace / "downloads", source, path, key)
                make_media(output / "host", output / "target", build, key, scratch, hardware, addon)
                image = scratch / "native-sdk.ext2"
                record.update(sdk_sha256=digest(image), sdk_revision=args.media_revision,
                              sdk_forge=args.with_forge)
                image.replace(images / image.name)
                (scratch / "record").write_text(json.dumps(record, indent=2) + "\n")
                (scratch / "record").replace(work / "last-build.json")
            print(json.dumps({k: record[k] for k in ("revision", "profile", "sdk_revision", "sdk_sha256", "sdk_forge")}))
            return
        if args.action in {"test-image", "pilot-image", "bench-image", "sdk-image", "forge-image", "cycle-image", "verity-image", "export"}:
            record = json.loads((work / "last-build.json").read_text())
            if record["revision"] != args.revision:
                raise ValueError("Build the current inputs before testing")
            images = source / "output/images"
            if any(digest(images / n) != h for n, h in record["images"].items()):
                raise ValueError("Built images changed since recorded build")
            if args.action == "export":
                print(json.dumps({"directory": str(images), "revision": args.revision,
                                  "profile": args.profile, "images": record["images"]}))
                return
            if args.action == "forge-image" and not record.get("sdk_forge"):
                raise ValueError("Prepare the signed sources with sdk --with-forge first")
            run = state / "test-images" / str(time.time_ns())
            run.mkdir(parents=True)
            (run / "revision").write_text(args.revision)
            if args.action == "verity-image":
                code = stage / "native/boot"
                if not minimal or not (code / "prepare.py").is_file():
                    raise ValueError("Build the Core verified boot inputs first")
                sys.path.insert(0, str(code))
                import prepare
                print(json.dumps(prepare.prepare(source / "output", run, code, record["images"])))
                return
            guest = stage / "scripts/guest_smoke.py"
            destination = "/usr/lib/homestead-smoke.py"
            execute = "/usr/bin/python3 " + destination
            build = source / "output/build/homestead-core-0.1.0"
            binary = build / "target/x86_64-unknown-linux-gnu/release/homestead-check"
            if minimal or args.action == "cycle-image":
                guest = binary
                destination = execute = "/usr/lib/homestead-check"
                if args.action != "cycle-image":
                    execute += " --core"
            if args.action == "bench-image":
                code = run / "guest.rs"
                code.write_bytes(sys.stdin.buffer.read(2**20))
                guest = run / "benchmark"
                tools = source / "output/host/bin"
                run_logged([tools / "rustc", "--edition=2021", "-O", "-C", "strip=symbols",
                            "-C", f"linker={tools}/x86_64-homestead-linux-gnu-gcc", code, "-o", guest],
                           source, run / "prepare.log")
                destination = execute = "/usr/lib/homestead-benchmark"
            media = ["bzImage", "rootfs.ext2"]
            if args.action in {"sdk-image", "forge-image"}:
                if not record.get("sdk_sha256") or digest(images / "native-sdk.ext2") != record["sdk_sha256"]:
                    raise ValueError("Missing or modified SDK image")
                media.append("native-sdk.ext2")
            for name in media:
                subprocess.run(["cp", "--sparse=always", str(images / name), str(run / name)], check=True)
            service = run / "homestead-smoke.service"
            service.write_text(f"[Unit]\nDescription=Disposable Homestead test\nAfter=multi-user.target\nConditionKernelCommandLine=homestead.test=1\n[Service]\nType=oneshot\nTimeoutStartSec=900\nExecStart={execute}\nStandardOutput=tty\nStandardError=tty\nTTYPath=/dev/ttyS0\n")
            timer = run / "homestead-smoke.timer"
            timer.write_text("[Unit]\nDescription=Disposable smoke test timer\n[Timer]\nOnBootSec=12s\n[Install]\nWantedBy=timers.target\n")
            commands = [f"write {guest} {destination}",
                        f"write {service} /etc/systemd/system/homestead-smoke.service",
                        f"write {timer} /etc/systemd/system/homestead-smoke.timer",
                        "symlink /etc/systemd/system/timers.target.wants/homestead-smoke.timer ../homestead-smoke.timer"]
            verify = [(destination, guest),
                      ("/etc/systemd/system/homestead-smoke.service", service),
                      ("/etc/systemd/system/homestead-smoke.timer", timer)]
            if args.action == "pilot-image":
                model = run / "fixture.gguf"
                model.write_bytes(vector)
                for path, dest in ((server, "/root/qa-llama-server"), (model, "/root/fixture.gguf")):
                    commands.append(f"write {path} {dest}")
                    verify.append((dest, path))
            if args.action not in {"bench-image", "forge-image"}:
                provider = build / "qa-provider"
                if minimal and provider.is_file():
                    commands.append(f"write {provider} /usr/lib/homestead-qa-provider")
                    verify.append(("/usr/lib/homestead-qa-provider", provider))
                if guest != binary:
                    commands.append(f"write {binary} /usr/lib/homestead-check")
                    verify.append(("/usr/lib/homestead-check", binary))
                commands.append("mkdir /usr/lib/homestead-fixture")
                for sub in ("manifests", "objects"):
                    parent = "/usr/lib/homestead-fixture/" + sub
                    commands.append("mkdir " + parent)
                    for item in sorted((build / "qa" / sub).iterdir()):
                        if not re.fullmatch(r"[a-zA-Z0-9_.@-]+", item.name) or item.is_symlink():
                            raise ValueError("Invalid QA payload")
                        commands.append(f"write {item} {parent}/{item.name}")
                        verify.append((parent + "/" + item.name, item))
            command_file = run / "debugfs.commands"
            command_file.write_text("\n".join(commands) + "\n")
            run_logged(["debugfs", "-w", "-f", str(command_file), str(run / "rootfs.ext2")], source, run / "prepare.log")
            # debugfs may report command errors with exit code zero; verify contents.
            for target, expected in verify:
                r = subprocess.run(["debugfs", "-R", "cat " + target, str(run / "rootfs.ext2")], capture_output=True)
                if r.stdout != expected.read_bytes():
                    raise RuntimeError("Disposable test injection failed")
            print(json.dumps({"directory": str(run), "revision": args.revision,
                              "build_images": record["images"],
                              "images": {n: digest(run / n) for n in media}}))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, tarfile.TarError, subprocess.SubprocessError) as error:
        # Never include configuration values or command output in diagnostics.
        print(f"Homestead builder: {error}", file=sys.stderr)
        sys.exit(1)
