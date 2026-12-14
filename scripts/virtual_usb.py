"""Synthetic read-only USB device and isolated QMP removal for Pilot QA.

The fixture contains public data only. Never select a host device or USB bus.
"""
import hashlib
import json
import os
from pathlib import Path
import selectors
import socket
import subprocess
import tempfile
import time

CUT = b"HOMESTEAD_QA_UNPLUG_USB"
DEVICE = "hs-usb-fixture"


def fixture(directory):
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

    manifest = json.dumps(dict(domain="homestead.covenant.media.v1", generation=4,
                               identity=hashlib.sha256(b"public-virtual-qa").hexdigest()),
                          sort_keys=True, separators=(",", ":")).encode()
    key = Ed25519PrivateKey.generate()
    signature = key.sign(manifest)
    public = key.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)
    del key
    for name, data in (("COVENANT.MAN", manifest), ("COVENANT.SIG", signature)):
        with (directory/name).open("xb") as target:
            target.write(data)
    # The injected test receives its trust pins independently of the USB disk.
    return f"homestead.qa-signer={public.hex()} homestead.qa-media={hashlib.sha256(manifest).hexdigest()}"


def attach(command, directory, fd, pins):
    if ("," in str(directory) or command[command.index("-nic")+1] != "none"
            or "homestead.suite=pilot" not in command[command.index("-append")+1].split()):
        raise ValueError("Virtual USB requires the offline Pilot guest")
    args = list(command)
    args[args.index("-append")+1] += " " + pins
    args.extend(["-device", "virtio-gpu-pci,id=qa-render0",
                 "-device", "virtio-gpu-pci,id=qa-render1",
                 "-device", "qemu-xhci,id=qa-xhci",
                 "-drive", f"file=fat:{directory},format=raw,if=none,id=qa-media,readonly=on",
                 "-device", f"usb-storage,id={DEVICE},bus=qa-xhci.0,drive=qa-media,removable=on",
                 "-chardev", f"socket,id=qa-qmp,fd={fd}", "-object", "monitor-qmp,id=qa-control,chardev=qa-qmp"])
    return args


def unplug(sock):
    # A private socketpair belongs only to this VM. No TCP port or listener.
    sock.settimeout(2)
    with sock.makefile("rb") as reader:
        def packet():
            data = reader.readline(65537)
            if not data or len(data) > 65536:
                raise RuntimeError("Invalid virtual-device control response")
            return json.loads(data)

        if "QMP" not in packet():
            raise RuntimeError("Missing QMP greeting")
        for request in (dict(execute="qmp_capabilities"),
                        dict(execute="device_del", arguments=dict(id=DEVICE))):
            sock.sendall(json.dumps(request).encode() + b"\r\n")
            for _ in range(32):
                response = packet()
                if "event" in response:
                    continue
                if response.get("return") != {}:
                    raise RuntimeError("Virtual USB change rejected")
                break
            else:
                raise RuntimeError("Missing QMP response")


def run(command, directory, timeout):
    with tempfile.TemporaryDirectory(dir=directory, prefix="public-qa-") as tmp, \
            selectors.DefaultSelector() as selector:
        host, guest = socket.socketpair()
        with host, guest:
            args = attach(command, Path(tmp), guest.fileno(), fixture(Path(tmp)))
            with subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, pass_fds=(guest.fileno(),)) as vm:
                guest.close()
                end = time.monotonic() + timeout
                data = bytearray()
                removed = False
                selector.register(vm.stdout, selectors.EVENT_READ)
                try:
                    while True:
                        if not selector.select(max(0, end-time.monotonic())):
                            raise subprocess.TimeoutExpired("offline Pilot", timeout)
                        chunk = os.read(vm.stdout.fileno(), 65536)
                        if not chunk:
                            break
                        start = max(0, len(data)-len(CUT))
                        data.extend(chunk)
                        if len(data) > 16 * 2**20:
                            raise RuntimeError("Excessive guest output")
                        if not removed and CUT in data[start:]:
                            unplug(host)
                            removed = True
                    status = vm.wait(timeout=max(0, end-time.monotonic()))
                finally:
                    if vm.poll() is None:
                        vm.kill()
                        vm.wait()
                if b"HOMESTEAD_QA " in data and b'"passed":true' in data and not removed:
                    raise RuntimeError("Virtual removal was not exercised")
                return subprocess.CompletedProcess(command, status, bytes(data))
