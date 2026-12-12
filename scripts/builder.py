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
FORBIDDEN = {"shadow", "gshadow", "passwd", "machine-id", ".env", ".config"}


def digest(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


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
            allowed = (m.name == "homestead_defconfig" or
                       p.parts[0] in {"homestead-overlay", "homestead-kernel", "build", "scripts", "native"})
            if (not m.isfile() or p.is_absolute() or ".." in p.parts or
                    any(x in FORBIDDEN for x in p.parts) or not allowed or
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
    names = ("rootfs.ext2", "bzImage", "guest.rs", "benchmark", "homestead-smoke.service",
             "homestead-smoke.timer", "debugfs.commands", "prepare.log", "revision")
    if any(p.name not in names or p.is_symlink() or not p.is_file() for p in run.iterdir()):
        raise ValueError("Unexpected files in disposable run")
    for name in names:
        (run / name).unlink(missing_ok=True)
    run.rmdir()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=["doctor", "bootstrap", "sync", "build", "test-image", "bench-image", "release-image"])
    parser.add_argument("--workspace", default="/workspace")
    parser.add_argument("--revision")
    parser.add_argument("--run")
    parser.add_argument("--recipe", required=True)
    args = parser.parse_args()
    if os.getuid() == 0:
        raise ValueError("Build operations must run as builder, never root")
    recipe = json.loads(args.recipe)
    workspace = Path(args.workspace)
    if not re.fullmatch(r"/[A-Za-z0-9_./-]+", str(workspace)) or ".." in workspace.parts:
        raise ValueError("Workspace must be an absolute path without shell metacharacters")
    source = workspace / ("buildroot-" + recipe["buildroot_version"])
    state = workspace / "homestead-dev"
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
                extract_source(archive, workspace, source.name)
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
        if args.action == "build":
            verify_source(source, workspace / (source.name + ".tar.xz"), recipe)
            config = source / ".config"
            original = config.read_text() if config.exists() else ""
            backup = state / "config-before-phase2"
            if original and not backup.exists():
                backup.write_text(original)
            local = state / "local_defconfig"
            local.write_text(render_config((stage / "homestead_defconfig").read_text(), stage, workspace, original))
            log = state / f"build-{time.time_ns()}.log"
            env = dict(os.environ, SOURCE_DATE_EPOCH=str(recipe["source_date_epoch"]), TZ="UTC", LC_ALL="C")
            try:
                external = f"BR2_EXTERNAL={stage}/native"
                run_logged(["make", external, f"BR2_DEFCONFIG={local}", "defconfig"], source, log, env)
                configured = config_values(config.read_text())
                if configured.get("BR2_PACKAGE_HOMESTEAD_HARDWARE") != "y":
                    raise RuntimeError("Native hardware package not selected; check Rust and toolchain support")
                if configured.get("BR2_PACKAGE_HOMESTEAD_CORE") != "y":
                    raise RuntimeError("Native Core package not selected")
                previous = config_values(original)
                for key in AUTH_KEYS:
                    if key in previous and configured.get(key, "n") != previous[key]:
                        raise RuntimeError("Authentication preservation check failed")
            except Exception:
                if original:
                    config.write_text(original)
                raise
            # Cached dependencies only. Missing source archives must fail, not download.
            no_download = [f"BR2_{x}=/bin/false" for x in ("WGET", "GIT", "SVN", "HG", "BZR", "CVS", "SCP")]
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
            (state / "last-build.json").write_text(json.dumps(result, indent=2) + "\n")
            print(json.dumps(result))
            return
        if args.action in {"test-image", "bench-image"}:
            record = json.loads((state / "last-build.json").read_text())
            if record["revision"] != args.revision:
                raise ValueError("Build the current inputs before testing")
            images = source / "output/images"
            if any(digest(images / n) != h for n, h in record["images"].items()):
                raise ValueError("Built images changed since recorded build")
            run = state / "test-images" / str(time.time_ns())
            run.mkdir(parents=True)
            (run / "revision").write_text(args.revision)
            guest = stage / "scripts/guest_smoke.py"
            destination = "/usr/lib/homestead-smoke.py"
            execute = "/usr/bin/python3 " + destination
            if args.action == "bench-image":
                code = run / "guest.rs"
                code.write_bytes(sys.stdin.buffer.read(2**20))
                guest = run / "benchmark"
                tools = source / "output/host/bin"
                run_logged([tools / "rustc", "--edition=2021", "-O", "-C", "strip=symbols",
                            "-C", f"linker={tools}/x86_64-homestead-linux-gnu-gcc", code, "-o", guest],
                           source, run / "prepare.log")
                destination = execute = "/usr/lib/homestead-benchmark"
            for name in ("bzImage", "rootfs.ext2"):
                subprocess.run(["cp", "--sparse=always", str(images / name), str(run / name)], check=True)
            service = run / "homestead-smoke.service"
            service.write_text(f"[Unit]\nDescription=Disposable Homestead test\nAfter=multi-user.target\nConditionKernelCommandLine=homestead.test=1\n[Service]\nType=oneshot\nExecStart={execute}\nStandardOutput=tty\nStandardError=tty\nTTYPath=/dev/ttyS0\n")
            timer = run / "homestead-smoke.timer"
            timer.write_text("[Unit]\nDescription=Disposable smoke test timer\n[Timer]\nOnBootSec=12s\n[Install]\nWantedBy=timers.target\n")
            commands = [f"write {guest} {destination}",
                        f"write {service} /etc/systemd/system/homestead-smoke.service",
                        f"write {timer} /etc/systemd/system/homestead-smoke.timer",
                        "symlink /etc/systemd/system/timers.target.wants/homestead-smoke.timer ../homestead-smoke.timer"]
            verify = [(destination, guest),
                      ("/etc/systemd/system/homestead-smoke.service", service),
                      ("/etc/systemd/system/homestead-smoke.timer", timer)]
            if args.action == "test-image":
                build = source / "output/build/homestead-core-0.1.0"
                binary = build / "target/x86_64-unknown-linux-gnu/release/homestead-check"
                commands.extend([f"write {binary} /usr/lib/homestead-check", "mkdir /usr/lib/homestead-fixture"])
                verify.append(("/usr/lib/homestead-check", binary))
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
                              "images": {n: digest(run / n) for n in ("bzImage", "rootfs.ext2")}}))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, tarfile.TarError, subprocess.SubprocessError) as error:
        # Never include configuration values or command output in diagnostics.
        print(f"Homestead builder: {error}", file=sys.stderr)
        sys.exit(1)
