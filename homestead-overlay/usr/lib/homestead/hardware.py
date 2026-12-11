#!/usr/bin/env python3
"""Read-only Linux hardware inventory. No third-party Python dependencies."""
import argparse
import errno
import fnmatch
import json
import os
from pathlib import Path
import re
import selectors
import shutil
import signal
import subprocess
import time

SCHEMA_VERSION = "1.0"
STATUSES = {"ok", "absent", "unsupported", "permission_denied", "unknown", "error"}
# Fixed commands, fixed PATH, no shell, no probing writes or automatic escalation.
COMMANDS = {
    "lscpu": ["lscpu", "--json"],
    "lsblk": ["lsblk", "--json", "--bytes", "--output", "NAME,TYPE,SIZE,ROTA,RO,TRAN,FSTYPE"],
    "findmnt": ["findmnt", "--json", "--output", "FSTYPE"],
    "lspci": ["lspci", "-n"],
    "lsusb": ["lsusb"],
    "dmidecode": ["dmidecode", "--type", "16,17"],
    "numactl": ["numactl", "--hardware"],
    "lstopo-no-graphics": ["lstopo-no-graphics", "--of", "console"],
    "sensors": ["sensors", "-j"],
    "ip": ["ip", "-j", "link", "show"],
    "systemd-detect-virt": ["systemd-detect-virt", "--vm"],
    # Version checks only: do not wake disks or scan SMBus/devices for these tools.
    "smartctl": ["smartctl", "--version"],
    "nvme": ["nvme", "version"],
    "udevadm": ["udevadm", "--version"],
    "lshw": ["lshw", "-version"],
}
VERSION_ONLY = {"smartctl", "nvme", "udevadm", "lshw"}


def result(status, data=None, source=None, reason=None):
    record = {"status": status, "data": data, "source": source}
    if reason:
        record["reason"] = reason
    return record


def io_status(error):
    if error.errno in (errno.EACCES, errno.EPERM):
        return "permission_denied"
    if error.errno in (errno.ENOENT, errno.ENODEV):
        return "absent"
    if error.errno in (errno.ENOSYS, errno.ENOTSUP):
        return "unsupported"
    return "error"


def run_tool(name, timeout=4, limit=1024 * 1024):
    path = shutil.which(name, path="/usr/sbin:/usr/bin:/sbin:/bin")
    if not path:
        return result("absent", source="executable", reason="not_installed"), ""
    meta = {"path": path, "probe": "version" if name in VERSION_ONLY else "read_only_query"}
    try:
        proc = subprocess.Popen([path, *COMMANDS[name][1:]], stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, stdin=subprocess.DEVNULL,
                                env={"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "LC_ALL": "C"},
                                start_new_session=True)
    except OSError as error:
        return result(io_status(error), meta, "executable"), ""
    buffers = {"out": bytearray(), "err": bytearray()}
    reason = None
    with selectors.DefaultSelector() as selector:
        selector.register(proc.stdout, selectors.EVENT_READ, "out")
        selector.register(proc.stderr, selectors.EVENT_READ, "err")
        deadline = time.monotonic() + timeout
        try:
            while selector.get_map():
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    reason = "timeout"
                    break
                for key, _ in selector.select(min(remaining, 0.1)):
                    chunk = os.read(key.fileobj.fileno(), 8192)
                    if not chunk:
                        selector.unregister(key.fileobj)
                        continue
                    buffers[key.data].extend(chunk)
                    if sum(map(len, buffers.values())) > limit:
                        reason = "output_limit"
                        break
                if reason:
                    break
            if not reason:
                try:
                    proc.wait(timeout=max(0.01, deadline - time.monotonic()))
                except subprocess.TimeoutExpired:
                    reason = "timeout"
        finally:
            if proc.poll() is None or reason:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            proc.wait()
            proc.stdout.close()
            proc.stderr.close()
    meta["returncode"] = proc.returncode
    if reason:
        return result("error", meta, "executable", reason), ""
    out = buffers["out"].decode(errors="replace")
    err = buffers["err"].decode(errors="replace").lower()
    status = "ok" if proc.returncode == 0 else "unknown"
    if "permission denied" in err or "operation not permitted" in err:
        status = "permission_denied"
    elif "not supported" in err or "unrecognized option" in err:
        status = "unsupported"
    elif name == "systemd-detect-virt" and proc.returncode == 1 and out.strip() == "none":
        status = "absent"
    return result(status, meta, "executable"), out if status in {"ok", "absent"} else ""


class Inventory:
    def __init__(self, root="/", tools=True, runner=run_tool):
        self.root = Path(root).resolve()
        # A fixture root can never accidentally collect host tools or host identifiers.
        self.use_tools = tools and self.root == Path("/")
        self.runner = runner
        self.tool_results = {}
        self.output = {}

    def path(self, path):
        return self.root / path.lstrip("/")

    def read(self, path, number=False):
        try:
            p = self.path(path)
            # Permit normal Linux sysfs symlinks, but contain fixture reads.
            if self.root != Path("/") and not p.resolve().is_relative_to(self.root):
                return result("permission_denied", source=path, reason="outside_fixture")
            with p.open() as f:
                value = f.read(1024 * 1024 + 1).strip()
            if len(value) > 1024 * 1024:
                return result("error", source=path, reason="output_limit")
            if number:
                value = int(value)
            return result("ok", value, path)
        except OSError as error:
            return result(io_status(error), source=path)
        except (ValueError, UnicodeError):
            return result("unknown", source=path, reason="malformed")

    def entries(self, path, pattern="*"):
        try:
            p = self.path(path)
            if self.root != Path("/") and not p.resolve().is_relative_to(self.root):
                return result("permission_denied", source=path)
            names = sorted(x.name for x in p.iterdir() if fnmatch.fnmatch(x.name, pattern))
            return result("ok" if names else "absent", names, path)
        except OSError as error:
            return result(io_status(error), source=path)

    def link_name(self, path):
        try:
            return result("ok", Path(os.readlink(self.path(path))).name, path)
        except OSError as error:
            return result(io_status(error), source=path)

    def tool_json(self, name, key):
        if self.tool_results[name]["status"] != "ok":
            return None
        try:
            value = json.loads(self.output[name])[key]
            if not isinstance(value, list):
                raise ValueError()
            return value
        except (KeyError, ValueError, TypeError):
            self.tool_results[name]["status"] = "unknown"
            self.tool_results[name]["reason"] = "malformed_output"
            return None

    def cpu(self):
        raw = self.read("/proc/cpuinfo")
        if raw["status"] != "ok":
            return raw
        cpus = []
        for block in raw["data"].split("\n\n"):
            values = dict(line.split(":", 1) for line in block.splitlines() if ":" in line)
            values = {k.strip(): v.strip() for k, v in values.items()}
            if "processor" in values:
                cpus.append(values)
        if not cpus:
            return result("unknown", source="/proc/cpuinfo", reason="malformed")
        flag_sets = [set(c.get("flags", c.get("Features", "")).split()) for c in cpus]
        topology = []
        for cpu in cpus:
            if not cpu["processor"].isdigit():
                continue
            base = f"/sys/devices/system/cpu/cpu{cpu['processor']}/topology"
            topology.append({"logical_cpu": int(cpu["processor"]),
                             "socket": self.read(base + "/physical_package_id", True),
                             "core": self.read(base + "/core_id", True),
                             "thread_siblings": self.read(base + "/thread_siblings_list")})
        sockets = {t["socket"]["data"] for t in topology if t["socket"]["status"] == "ok" and t["socket"]["data"] >= 0}
        cores = {(t["socket"]["data"], t["core"]["data"]) for t in topology
                 if t["socket"]["status"] == t["core"]["status"] == "ok"
                 and t["socket"]["data"] >= 0 and t["core"]["data"] >= 0}
        complete = len(topology) == len(cpus) and all(t["socket"]["status"] == t["core"]["status"] == "ok"
                   and t["socket"]["data"] >= 0 and t["core"]["data"] >= 0 for t in topology)
        data = {"logical_cpus": len(cpus), "online": self.read("/sys/devices/system/cpu/online"),
                "socket_count": len(sockets) if complete else None, "core_count": len(cores) if complete else None,
                "topology": topology, "models": sorted({c.get("model name", c.get("Processor", "unknown")) for c in cpus}),
                "flags_status": "ok" if all(flag_sets) else "unknown",
                "flags_common": sorted(set.intersection(*flag_sets)),
                "flags_any": sorted(set.union(*flag_sets))}
        # Explicit allowlist: lscpu also returns potentially sensitive free text.
        parsed = self.tool_json("lscpu", "lscpu")
        selected = {}
        for item in parsed or []:
            if isinstance(item, dict) and item.get("field") in {"Architecture:", "Byte Order:", "Vendor ID:"}:
                selected[item["field"].rstrip(":")] = item.get("data")
        data["isa"] = result("ok", selected, "lscpu") if selected else result("unknown", source="lscpu")
        return result("ok", data, "/proc/cpuinfo; /sys/devices/system/cpu")

    def numa(self):
        nodes = self.entries("/sys/devices/system/node", "node[0-9]*")
        if nodes["status"] != "ok":
            return nodes
        data = []
        for name in nodes["data"]:
            if not re.fullmatch(r"node\d+", name):
                continue
            base = "/sys/devices/system/node/" + name
            mem = self.read(base + "/meminfo")
            match = re.search(r"MemTotal:\s+(\d+) kB", mem["data"] or "")
            data.append({"node": int(name[4:]), "cpus": self.read(base + "/cpulist"),
                         "distance": self.read(base + "/distance"),
                         "memory_bytes": result("ok", int(match[1]) * 1024, base + "/meminfo") if match else result(mem["status"] if mem["status"] != "ok" else "unknown", source=base + "/meminfo")})
        return result("ok", data, nodes["source"])

    def memory(self):
        mem = self.read("/proc/meminfo")
        if mem["status"] != "ok":
            return mem
        match = re.search(r"^MemTotal:\s+(\d+) kB", mem["data"], re.M)
        if not match:
            return result("unknown", source=mem["source"], reason="malformed")
        ecc = result("unknown", source="dmidecode", reason="not_reported")
        ecc_types = set()
        dimms = []
        if self.tool_results["dmidecode"]["status"] == "ok":
            for block in self.output["dmidecode"].split("\n\n"):
                fields = {}
                for line in block.splitlines():
                    if ":" in line:
                        k, v = line.strip().split(":", 1)
                        if k in {"Size", "Type", "Speed", "Configured Memory Speed", "Total Width", "Data Width"}:
                            fields[k] = v.strip()
                        elif k == "Error Correction Type":
                            value = v.strip()
                            ecc_types.add(value)
                if "Memory Device\n" in block and fields:
                    dimms.append(fields)
            if ecc_types:
                ecc = result("unknown" if ecc_types & {"Unknown", "Other"} else "ok", sorted(ecc_types), "SMBIOS type 16")
        else:
            ecc = result(self.tool_results["dmidecode"]["status"] if self.tool_results["dmidecode"]["status"] == "permission_denied" else "unknown", source="dmidecode", reason="not_observed")
        return result("ok", {"usable_bytes": int(match[1]) * 1024, "ecc_reported": ecc,
                             "dimms": result("ok", dimms, "SMBIOS type 17") if dimms else result("unknown", source="SMBIOS type 17"),
                             "edac_controllers": self.entries("/sys/devices/system/edac/mc", "mc[0-9]*")}, mem["source"])

    def pci(self):
        devices = self.entries("/sys/bus/pci/devices")
        if devices["status"] != "ok":
            return devices
        data = []
        for name in devices["data"]:
            base = "/sys/bus/pci/devices/" + name
            item = {"address": name, "driver": self.link_name(base + "/driver")}
            for field in ("vendor", "device", "class", "revision", "numa_node", "current_link_speed", "current_link_width", "max_link_speed", "max_link_width"):
                item[field] = self.read(base + "/" + field)
            data.append(item)
        return result("ok", data, devices["source"])

    def storage(self):
        rows = self.tool_json("lsblk", "blockdevices")
        if rows is not None:
            def project(items):
                output = []
                for item in items:
                    if not isinstance(item, dict):
                        raise ValueError()
                    clean = {k: item[k] for k in ("name", "type", "size", "rota", "ro", "tran", "fstype") if k in item}
                    if "children" in item:
                        clean["children"] = project(item["children"])
                    output.append(clean)
                return output
            try:
                return result("ok" if rows else "absent", project(rows), "lsblk")
            except (TypeError, ValueError):
                self.tool_results["lsblk"]["status"] = "unknown"
                self.tool_results["lsblk"]["reason"] = "malformed_output"
        devices = self.entries("/sys/class/block")
        if devices["status"] != "ok":
            return devices
        data = []
        for name in devices["data"]:
            base = "/sys/class/block/" + name
            size = self.read(base + "/size", True)
            if size["status"] == "ok":
                size["data"] *= 512  # sysfs block size is always in 512-byte sectors.
            data.append({"name": name, "size_bytes": size, "read_only": self.read(base + "/ro", True),
                         "rotational": self.read(base + "/queue/rotational", True)})
        return result("ok", data, devices["source"])

    def filesystems(self):
        mounts = self.read("/proc/mounts")
        if mounts["status"] != "ok":
            return mounts
        # Mount source, target and options may contain usernames, UUIDs or secrets.
        types = sorted({line.split()[2] for line in mounts["data"].splitlines() if len(line.split()) >= 4})
        return result("ok", {"mounted_types": types}, "/proc/mounts")

    def network(self):
        devices = self.entries("/sys/class/net")
        if devices["status"] != "ok":
            return devices
        data = []
        for name in devices["data"]:
            base = "/sys/class/net/" + name
            item = {"name": name, "ifindex": self.read(base + "/ifindex", True),
                    "driver": self.link_name(base + "/device/driver"),
                    "operstate": self.read(base + "/operstate"), "mtu": self.read(base + "/mtu", True),
                    "speed_mbps": self.read(base + "/speed", True), "type": self.read(base + "/type", True)}
            if item["speed_mbps"]["status"] == "ok" and item["speed_mbps"]["data"] < 0:
                item["speed_mbps"] = result("unknown", source=base + "/speed", reason="not_reported")
            # Predictable USB NIC names can embed the complete MAC address.
            if re.fullmatch(r"(?:enx|wlx)[0-9a-fA-F]{12}", name):
                item["name"] = "interface-" + str(item["ifindex"]["data"])
                for value in item.values():
                    if isinstance(value, dict) and value.get("source"):
                        value["source"] = value["source"].replace(base, "/sys/class/net/<interface>")
            data.append(item)
        return result("ok", data, devices["source"])

    def thermals(self):
        devices = self.entries("/sys/class/hwmon", "hwmon*")
        if devices["status"] != "ok":
            return devices
        sensors = []
        unreadable = []
        for name in devices["data"]:
            base = "/sys/class/hwmon/" + name
            temps = self.entries(base, "temp*_input")
            if temps["status"] not in {"ok", "absent"}:
                unreadable.append(temps["status"])
            for temp in temps["data"] or []:
                sensors.append({"sensor": name + "/" + temp, "driver": self.read(base + "/name"),
                                "millidegrees_celsius": self.read(base + "/" + temp, True)})
        if unreadable:
            return result(unreadable[0] if not sensors else "unknown", sensors, devices["source"], "partly_unreadable")
        return result("ok" if sensors else "absent", sensors, devices["source"])

    def security(self):
        vulns = self.entries("/sys/devices/system/cpu/vulnerabilities")
        vulnerabilities = {name: self.read("/sys/devices/system/cpu/vulnerabilities/" + name) for name in vulns["data"] or []}
        secure_boot = result("unknown", source="EFI SecureBoot", reason="not_exposed")
        entries = self.entries("/sys/firmware/efi/efivars", "SecureBoot-*")
        if entries["status"] == "permission_denied":
            secure_boot = result("permission_denied", source="EFI SecureBoot")
        for name in entries["data"] or []:
            try:
                p = self.path("/sys/firmware/efi/efivars/" + name)
                if self.root != Path("/") and not p.resolve().is_relative_to(self.root):
                    continue
                with p.open("rb") as f:
                    value = f.read(6)
                if len(value) == 5 and value[4] in (0, 1):
                    secure_boot = result("ok", bool(value[4]), "EFI SecureBoot")
            except OSError as error:
                secure_boot = result(io_status(error), source="EFI SecureBoot")
        return result("ok", {"unprivileged_bpf_disabled": self.read("/proc/sys/kernel/unprivileged_bpf_disabled", True),
                             "lockdown": self.read("/sys/kernel/security/lockdown"),
                             "iommu_groups": self.entries("/sys/kernel/iommu_groups", "[0-9]*"),
                             "tpm_devices": self.entries("/sys/class/tpm", "tpm[0-9]*"),
                             "secure_boot": secure_boot,
                             "cpu_vulnerabilities": result(vulns["status"], vulnerabilities, vulns["source"])}, "Linux interfaces")

    def collect(self):
        for name in COMMANDS:
            if self.use_tools:
                self.tool_results[name], self.output[name] = self.runner(name)
            else:
                self.tool_results[name] = result("unsupported", source="executable", reason="disabled")
                self.output[name] = ""
        pci = self.pci()
        accelerators = []
        for device in pci["data"] or []:
            code = device["class"]["data"] or ""
            if code.startswith(("0x03", "0x12", "0x0b40")):
                accelerators.append(device)
        modules = self.read("/proc/modules")
        if modules["status"] == "ok":
            modules["data"] = sorted(line.split()[0] for line in modules["data"].splitlines() if line.split())
        virt = self.tool_results["systemd-detect-virt"]
        virtualization = result(virt["status"], self.output["systemd-detect-virt"].strip() or None, "systemd-detect-virt --vm")
        return {"schema_version": SCHEMA_VERSION, "collector": "homestead-hardware",
                "privacy": {"persistent_identifiers": "excluded", "raw_tool_output": "excluded"},
                "cpu": self.cpu(), "numa": self.numa(), "memory": self.memory(), "pci": pci,
                "accelerators": result("ok" if accelerators else "absent" if pci["status"] in {"ok", "absent"} else pci["status"], accelerators, "PCI classes 03, 12, 0b40"),
                "storage": self.storage(), "filesystems": self.filesystems(), "network": self.network(),
                "board": result("ok", {name: self.read("/sys/class/dmi/id/" + name) for name in
                                       ("sys_vendor", "product_name", "board_vendor", "board_name", "bios_vendor", "bios_version")}, "DMI sysfs"),
                "thermal": self.thermals(), "modules": modules,
                "firmware": result("unknown", source="Linux", reason="loaded_firmware_not_generally_exposed"),
                "virtualization": virtualization, "security": self.security(), "tools": self.tool_results}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", default="/", help="Fixture root; disables external tools")
    parser.add_argument("--no-tools", action="store_true", help="Read Linux interfaces only")
    parser.add_argument("--compact", action="store_true")
    args = parser.parse_args()
    print(json.dumps(Inventory(args.root, not args.no_tools).collect(), sort_keys=True,
                     indent=None if args.compact else 2, allow_nan=False))


if __name__ == "__main__":
    main()
