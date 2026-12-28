"""Disposable firmware-only acceptance boots. No host disks, guest network or owner keys."""
import hashlib
import json
import os
from pathlib import Path
import re
import select
import shutil
import subprocess
import tempfile
import time

from verified_boot import canonical, plain

CODE = "edk2-x86_64-code.fd"
VARS = "edk2-i386-vars.fd"
MODES = {"normal":None, "diagnostic":b"d", "recovery":b"r", "vm":b"q"}
FAILURES = {"manifest.json":"loader", "grub.cfg":"loader", "vmlinuz":"payload",
            "initramfs.gz":"payload", "vmlinuz.sig":"payload", "DATA":"corrupt",
            "HASH":"corrupt", "KIT":"corrupt"}


def command(firmware, folder, accel, bus, disk, fmt, profile='generic', mode='normal'):
    # The SATA front end requires a writable node. Only a fresh private COW
    # layer can be attached that way. Verify it stayed empty after shutdown.
    if bus == "sata" and (fmt != "qcow2" or disk.parent != folder):
        raise ValueError("SATA requires a disposable overlay")
    args = ["qemu-system-x86_64", "-machine", "q35", "-accel", accel, "-cpu",
            "max" if accel == "tcg" else "host", "-smp", "4", "-m", "4096",
            "-nic", "none", "-display", "none", "-monitor", "none", "-serial", "stdio",
            "-no-reboot", "-fw_cfg", f"name=opt/homestead/qa,file={folder / 'qa'}",
            "-drive", f"if=pflash,unit=0,format=raw,readonly=on,file={firmware / CODE}",
            "-drive", f"if=pflash,unit=1,format=raw,file={folder / 'vars.fd'}"]
    if profile == "apple-t2-compat" and mode == "diagnostic":
        args[args.index("-nic")+1] = "user,model=e1000e,restrict=on,ipv6=off,net=192.0.2.0/24"
        args.extend(["-fw_cfg", "name=opt/homestead/lan,string=isolated"])
    if profile == "lupercal":
        args[args.index("-smp")+1] = "4,sockets=2,cores=2,threads=1"
        for node in range(2):
            args.extend(["-object", f"memory-backend-ram,id=m{node},size=2G",
                         "-numa", f"node,nodeid={node},cpus={node*2}-{node*2+1},memdev=m{node}"])
    options = f"if=none,id=media,file={disk},format={fmt}"
    if bus == "sata":
        args.extend(["-drive", f"if=none,id=empty,file={folder / 'empty.raw'},format=raw",
                     "-device", "ide-hd,bus=ide.0,drive=empty"])
        device = "ide-hd,bus=ide.2,drive=media"
    else:
        options += ",readonly=on"
        if bus == "usb":
            args.extend(["-device", "qemu-xhci,id=xhci"])
            device = "usb-storage,bus=xhci.0,drive=media,removable=on"
        elif bus == "nvme":
            device = "nvme,drive=media,serial=HomesteadTest"
        else:
            raise ValueError("Unknown transport")
    return [*args, "-drive", options, "-device", device]


def console(cmd, mode, log, timeout):
    key = MODES[mode]
    output = bytearray()
    deadline = time.monotonic() + timeout
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT) as vm, log.open("xb", buffering=0) as f:
        try:
            while True:
                left = deadline - time.monotonic()
                if left <= 0 or not select.select([vm.stdout], [], [], left)[0]:
                    raise TimeoutError(f"UEFI boot timed out, see {log}")
                data = os.read(vm.stdout.fileno(), 65536)
                if not data:
                    break
                output.extend(data)
                f.write(data)
                if len(output) > 4 * 1024 * 1024:
                    raise RuntimeError("Excessive console output")
                if key and b"offline VM check" in output:
                    vm.stdin.write(key)
                    vm.stdin.flush()
                    key = None
            if vm.wait(timeout=10) or key:
                raise RuntimeError(f"UEFI menu or guest failed, see {log}")
        finally:
            if vm.poll() is None:
                vm.kill()
                vm.wait()
    return bytes(output)


def validate(output, profile, bus, mode, fault, legacy=False):
    output = re.sub(rb"\x1b\[[0-9;?]*[A-Za-z]", b"", output).replace(b"\r", b"")
    result = re.findall(rb"HOMESTEAD_EFI ([-a-z]+)", output)
    if re.search(rb"kernel panic|\[\s*FAILED\s*\]|failed to start |restarting system|"
                 rb"Unknown command |Unable to finalize remaining|"
                 rb"reboot: (?:system halted|restarting)|watchdog: BUG:", output, re.I):
        raise ValueError("Boot, service or shutdown failure")
    if fault:
        wanted = [("reject-" + FAILURES[fault]).encode()]
    else:
        device = {"usb":"sda", "sata":"sdb", "nvme":"nvme0n1"}[bus]
        marker = f"HOMESTEAD_EFI mapped {profile} {device}".encode()
        if marker + b"\n" not in output:
            raise ValueError("Missing verified device selection")
        wanted = [b"mapped", ("passed-" + mode).encode()]
    if result != wanted:
        raise ValueError("Unexpected UEFI outcome")
    if wanted[-1] not in (b"reject-loader", b"reject-payload"):
        if output.count(b"Power down") != 1 or b"Power down" not in output.rsplit(wanted[-1], 1)[1]:
            raise ValueError("Missing clean Linux shutdown")
    if fault:
        if b"Could not detach DM" in output:
            raise ValueError("Unexpected device-mapper failure")
        return {}
    samples = re.findall(rb"^HOMESTEAD_METRICS ([0-9]+) ([0-9]+) ([0-9]+)$", output, re.M)
    if len(samples) != 1 or not all(0 < int(n) < 2**63 for n in samples[0]):
        raise ValueError("Missing or invalid live measurements")
    events = [marker, b"HOMESTEAD_METRICS "]
    if not legacy:
        events.append(b"HOMESTEAD_SETTINGS preview-import-timezone-rollback")
    if profile == "apple-t2-compat" and mode == "diagnostic" and not legacy:
        events.extend([b"HOMESTEAD_LINK e1000e-dhcp-offline",
                       b"HOMESTEAD_MODULES bce-hid-trackpad-amd-intel-wifi-bluetooth",
                       b"HOMESTEAD_SERVICES bluez-dbus-supplicant-alsa"])
    if mode == "vm":
        events.extend([b"HOMESTEAD_LOGIN denied-then-accepted",
                       b"HOMESTEAD_VAULT provision-broker-forge-lock-unlock-lock"])
    if profile == "lupercal":
        events.append(b"HOMESTEAD_NUMA two-sockets-two-nodes")
    events.extend([b"HOMESTEAD_TARGET multi-user-zero-failed", b"HOMESTEAD_EFI " + wanted[-1],
                   b"HOMESTEAD_DETACHED verity", b"Power down"])
    last = -1
    for event in events:
        if output.count(event) != 1 or output.index(event) <= last:
            raise ValueError("Incomplete or conflicting guest evidence")
        last = output.index(event)
    # systemd attempts to detach the still-mounted root before pivoting to
    # /run/initramfs. Only the shutdown helper can release the last reference.
    for match in re.finditer(rb"Could not detach DM[^\n]*", output, re.I):
        pivot = output.find(b"Returning to initrd...")
        if not (output.index(wanted[-1]) < match.start() < pivot < output.index(events[-2])
                and re.fullmatch(rb"Could not detach DM /dev/dm-\d+: Device or resource busy", match[0])):
            raise ValueError("Unresolved device-mapper error")
    return dict(zip(("multi_user_us", "idle_used_kib", "running_services"), map(int, samples[0])))


def boot(args, run, profile, bus, mode, fault, offset=None, suffix=""):
    image = (args.directory / profile / "homestead.img").absolute()
    label = "-".join((profile, bus, mode, fault or "intact")) + suffix
    started = time.monotonic()
    with tempfile.TemporaryDirectory(dir=run) as scratch:
        folder = Path(scratch).absolute()
        shutil.copyfile(args.firmware / VARS, folder / "vars.fd")
        (folder / "qa").write_bytes(b"verify")
        disk, fmt = image, "raw"
        if fault or bus == "sata":
            disk, fmt = folder / "test.qcow2", "qcow2"
            subprocess.run(["qemu-img", "create", "-q", "-f", fmt, "-F", "raw", "-b", image, disk],
                           check=True)
            if fault:
                with image.open("rb") as f:
                    f.seek(offset)
                    byte = f.read(1)[0] ^ 1
                subprocess.run(["qemu-io", "-f", fmt, "-c", f"write -P {byte} {offset} 1", disk],
                               check=True, stdout=subprocess.DEVNULL)
            if bus == "sata":
                with (folder / "empty.raw").open("xb") as empty:
                    empty.truncate(8 * 1024 * 1024)
        cmd = command(args.firmware, folder, args.accel, bus, disk, fmt, profile, mode)
        log = run / (label + ".log")
        output = console(cmd, mode, log, 480 if args.accel == "tcg" else 150)
        try:
            metrics = validate(output, profile, bus, mode, fault)
        except ValueError as exc:
            raise RuntimeError(f"{exc}, see {log}") from None
        if bus == "sata":
            allocation = json.loads(subprocess.check_output(["qemu-img", "map", "--output=json", disk]))
            if any(item["depth"] == 0 and item.get("present", item["data"]) for item in allocation):
                raise ValueError("Unexpected writes to the SATA layer")
    seconds = round(time.monotonic() - started, 2)
    print(f"PASS {label} ({seconds}s)", flush=True)
    return {"profile":profile, "bus":bus, "mode":mode, "fault":fault, "elapsed_s":seconds,
            "exit_status":0, "console_sha256":hashlib.sha256(output).hexdigest(), **metrics}


def cases():
    yield "usb", "normal", None
    yield "sata", "diagnostic", None
    yield "nvme", "recovery", None
    yield "nvme", "vm", None
    for fault in FAILURES:
        yield "usb", "normal", fault
    yield "usb", "recovery", None


def trials(repeated):
    for bus, mode, fault in cases():
        yield bus, mode, fault, ""
    if repeated:
        for index in (2, 3):
            yield "usb", "normal", None, f"-{index}"


def check_budget(results, names):
    failed = []
    for name in names:
        samples = [r["multi_user_us"] for r in results if r["profile"] == name
                   and r["bus"] == "usb" and r["mode"] == "normal" and not r["fault"]]
        print(name, "Linux to multi-user (us)", samples)
        if len(samples) != 3 or not all(0 < t < 1_000_000 for t in samples):
            failed.append(name)
    if failed:
        raise ValueError("Sub-second boot gate missed for " + ", ".join(failed))


def recheck(path, pin, media, anchor):
    raw = plain(path, 128 * 1024)
    if hashlib.sha256(raw).hexdigest() != pin:
        raise ValueError("Unexpected EFI report digest")
    report = json.loads(raw)
    images = {n:p["images"]["homestead.img"] for n,p in media["profiles"].items()}
    legacy = report["schema"] == "homestead-efi-acceptance-v1"
    repeated = report["schema"] == "homestead-efi-acceptance-v3"
    if (not (legacy or repeated or report["schema"] == "homestead-efi-acceptance-v2")
            or report["anchor"] != anchor
            or report["images"] != images):
        raise ValueError("EFI report mismatch")
    expected = [(name, *case) for name in sorted(images, reverse=True) for case in trials(repeated)]
    if len(expected) != len(report["checks"]):
        raise ValueError("EFI report incomplete")
    for (name, bus, mode, fault, suffix), row in zip(expected, report["checks"]):
        case = (name, bus, mode, fault)
        label = "-".join((name, bus, mode, fault or "intact")) + suffix
        output = plain(path.parent / (label + ".log"), 4 * 1024 * 1024)
        metrics = validate(output, *case, legacy=legacy)
        if (case != tuple(row[k] for k in ("profile", "bus", "mode", "fault"))
                or row["exit_status"] != 0 or row["elapsed_s"] <= 0
                or hashlib.sha256(output).hexdigest() != row["console_sha256"]
                or any(row[k] != v for k, v in metrics.items())):
            raise ValueError("Invalid EFI evidence for " + label)
    if repeated:
        check_budget(report["checks"], images)


def test(args, media):
    from efi import ARTIFACTS, gpt, root_bytes
    if ARTIFACTS.is_symlink() or any("," in str(p) for p in (ARTIFACTS, args.directory, args.firmware)):
        raise ValueError("Use local paths safe for QEMU options")
    run = ARTIFACTS / f"uefi-{time.time_ns()}"
    run.mkdir(mode=0o700)
    print("Private UEFI evidence", run.name, flush=True)
    results = []
    firmware = {name:hashlib.sha256(plain(args.firmware / name, 16 * 2**20)).hexdigest()
                for name in (CODE, VARS)}
    for name, profile in sorted(media["profiles"].items(), reverse=True):
        base = args.directory / name
        manifest = json.loads((base / "manifest.json").read_bytes())
        with (base / "homestead.img").open("rb") as stream:
            parts = gpt(stream, manifest["gpt"], root_bytes(manifest))
        offsets = {**profile["offsets"], **{key:parts[key][0] for key in ("DATA", "HASH", "KIT")}}
        for bus, mode, fault, suffix in trials(True):
            results.append(boot(args, run, name, bus, mode, fault, offsets.get(fault), suffix))
        with (base / "homestead.img").open("rb") as f:
            if hashlib.file_digest(f, "sha256").hexdigest() != profile["images"]["homestead.img"]:
                raise ValueError("Media changed across acceptance")
    version = subprocess.check_output(["qemu-system-x86_64", "--version"], text=True).splitlines()[0]
    sizes = {}
    for name, profile in media["profiles"].items():
        st = (args.directory / name / "homestead.img").stat()
        exported = sum((args.directory / name / f).stat().st_size for f in profile["images"])
        sizes[name] = dict(profile["sizes"], logical_bytes=st.st_size, allocated_bytes=st.st_blocks * 512,
                           export_bytes=exported)
        print(name, "disk bytes", st.st_size, "edition bytes", exported)
    evidence = dict(schema="homestead-efi-acceptance-v3", anchor=args.anchor, firmware=firmware, sizes=sizes,
                    accel=args.accel, qemu=version, images={name:profile["images"]["homestead.img"]
                    for name, profile in media["profiles"].items()}, checks=results)
    data = canonical(evidence)
    (run / "evidence.json").write_bytes(data)
    print("Evidence SHA256", hashlib.sha256(data).hexdigest())
    recheck(run / "evidence.json", hashlib.sha256(data).hexdigest(), media, args.anchor)
