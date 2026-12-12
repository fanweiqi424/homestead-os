"""Injected ONLY into disposable VM images. No login credentials or network needed."""
import importlib
import json
from pathlib import Path
import subprocess
import time


def command(args, timeout=30):
    return subprocess.run(args, capture_output=True, text=True, timeout=timeout)


def inventory_shape(value):
    states = {"ok", "absent", "unsupported", "permission_denied", "unknown", "error"}
    if isinstance(value, dict):
        if "status" in value and (value["status"] not in states or not {"data", "source"} <= value.keys()
                                  or (value["status"] == "ok" and value["data"] is None)):
            return False
        if any(k.lower() in {"serial", "serial number", "uuid", "wwn", "mac", "hostname", "mountpoint"} for k in value):
            return False
        return all(inventory_shape(v) for v in value.values())
    if isinstance(value, list):
        return all(inventory_shape(v) for v in value)
    return True


def hardware_checks(checks):
    checks["hardware_native_elf"] = Path("/usr/bin/homestead-hardware").open("rb").read(4) == b"\x7fELF"
    legacy = Path("/usr/lib/homestead")
    checks["hardware_no_legacy_python"] = (not (legacy / "hardware.py").exists()
                                            and not list(legacy.glob("__pycache__/hardware.*.pyc")))
    started = time.monotonic()
    root = command(["homestead-hardware", "--compact"], timeout=90)
    elapsed = time.monotonic() - started
    checks["hardware_root_exit"] = root.returncode == 0
    if root.returncode:
        return {"root_returncode": root.returncode}
    inventory = json.loads(root.stdout)
    print("HOMESTEAD_INVENTORY " + root.stdout.strip(), flush=True)
    checks["hardware_schema"] = inventory.get("schema_version") == "1.1" and inventory_shape(inventory)
    checks["hardware_cpu_count"] = inventory["cpu"]["data"]["logical_cpus"] == 4
    checks["hardware_memory_capacity"] = 3 * 2**30 < inventory["memory"]["data"]["usable_bytes"] <= 4 * 2**30
    checks["hardware_pci"] = inventory["pci"]["status"] == "ok" and bool(inventory["pci"]["data"])
    checks["hardware_storage"] = any(row.get("name") == "vda" and row.get("size_bytes", {}).get("status") == "ok" and row["size_bytes"]["data"] == 4 * 2**30 for row in inventory["storage"]["data"])
    # Linux may expose software tunnel devices even with QEMU '-nic none'.
    checks["hardware_offline_network"] = (
        not any((row["class"]["data"] or "").startswith("0x02") for row in inventory["pci"]["data"])
        and all(row["driver"]["status"] == "absent" for row in inventory["network"]["data"]))
    checks["hardware_virtual_machine"] = inventory["virtualization"]["status"] == "ok"
    checks["hardware_tool_availability"] = all(inventory["tools"][name]["status"] == "ok" and inventory["tools"][name]["data"]["probe"] == "availability_only" for name in
                                           ("lscpu", "lsblk", "findmnt", "lspci", "numactl", "lstopo-no-graphics", "ip"))
    diagnostics = command(["homestead-hardware", "--compact", "--diagnostics"], timeout=90)
    detail = json.loads(diagnostics.stdout)
    print("HOMESTEAD_INVENTORY " + diagnostics.stdout.strip(), flush=True)
    checks["hardware_diagnostics"] = (
        diagnostics.returncode == 0 and inventory_shape(detail)
        and all(detail["tools"][name]["status"] == "ok" and
                detail["tools"][name]["data"]["probe"] == "read_only_query"
                for name in ("lscpu", "lsblk", "findmnt", "lspci", "numactl", "lstopo-no-graphics", "ip")))
    checks["hardware_storage_metadata"] = any(
        row["name"] == "vda" and row.get("type") == "disk" and row.get("fstype") == "ext4"
        and row["size"] == 4 * 2**30 and row.get("ro") is False for row in detail["storage"]["data"])
    checks["hardware_vm_diagnostic"] = (detail["virtualization"]["source"] == "systemd-detect-virt --vm"
                                        and detail["virtualization"]["data"] in {"qemu", "kvm"})
    started = time.monotonic()
    unprivileged = command(["su", "-s", "/bin/sh", "nobody", "-c", "homestead-hardware --compact"], timeout=90)
    unprivileged_seconds = time.monotonic() - started
    checks["hardware_unprivileged_exit"] = unprivileged.returncode == 0
    if unprivileged.returncode == 0:
        user = json.loads(unprivileged.stdout)
        print("HOMESTEAD_INVENTORY " + unprivileged.stdout.strip(), flush=True)
        checks["hardware_unprivileged_shape"] = inventory_shape(user) and user.get("schema_version") == "1.1"
        checks["hardware_unprivileged_cpu"] = user["cpu"]["data"]["logical_cpus"] == 4
        checks["hardware_unprivileged_memory"] = user["memory"]["data"]["usable_bytes"] == inventory["memory"]["data"]["usable_bytes"]
        denied = sorted(name for name, value in user["tools"].items() if value["status"] == "permission_denied")
    else:
        denied = []
    return {"schema_version": inventory["schema_version"], "root_seconds": round(elapsed, 3),
            "unprivileged_seconds": round(unprivileged_seconds, 3),
            "logical_cpus": inventory["cpu"]["data"]["logical_cpus"],
            "usable_memory_bytes": inventory["memory"]["data"]["usable_bytes"],
            "pci_devices": len(inventory["pci"]["data"]),
            "network_interfaces": [{"name": row["name"], "type": row["type"]["data"]} for row in inventory["network"]["data"]],
            "vm_type": inventory["virtualization"]["data"],
            "unprivileged_denied_tools": denied, "tools": detail["tools"]}


def main():
    checks = {}
    checks["offline_profile"] = "homestead.profile=offline-vm" in Path("/proc/cmdline").read_text()
    checks["test_profile"] = "homestead.test=1" in Path("/proc/cmdline").read_text()
    checks["multi_user"] = command(["systemctl", "is-active", "multi-user.target"]).returncode == 0
    failed = command(["systemctl", "--failed", "--no-legend", "--plain"])
    checks["zero_failed_services"] = failed.returncode == 0 and not failed.stdout.strip()
    checks["postgresql"] = command(["su", "-s", "/bin/sh", "postgres", "-c", "psql -Atqc 'SELECT 1'"]).stdout.strip() == "1"
    for module in ("numpy", "scipy", "sympy", "fastapi", "pydantic", "cryptography", "psutil", "argon2"):
        try:
            importlib.import_module(module)
            checks["import_" + module] = True
        except Exception:
            checks["import_" + module] = False
    import numpy as np
    from scipy.linalg import solve
    checks["numerical_solve"] = bool(np.allclose(solve([[3., 1.], [1., 2.]], [9., 8.]), [2., 3.], rtol=1e-12, atol=1e-12))
    checks["cgroup_v2"] = Path("/sys/fs/cgroup/cgroup.controllers").is_file()
    checks["unprivileged_bpf_disabled"] = Path("/proc/sys/kernel/unprivileged_bpf_disabled").read_text().strip() in {"1", "2"}
    hardware = hardware_checks(checks)
    core = command(["/usr/lib/homestead-check"], timeout=120)
    detail = json.loads(core.stdout)
    checks.update(detail["checks"])
    diagnostic = [l for l in core.stderr.splitlines() if l.startswith("CORE_ERROR ")]
    return {"schema_version": 1, "passed": all(checks.values()) and core.returncode == 0,
            "checks": checks, "hardware": hardware, "core_error": detail["error"],
            "core_code": diagnostic[0].split(" ")[1] if diagnostic else None}


if __name__ == "__main__":
    try:
        report = main()
    except Exception as error:
        report = {"schema_version": 1, "passed": False, "error_type": type(error).__name__}
    print("HOMESTEAD_SMOKE " + json.dumps(report, sort_keys=True), flush=True)
    subprocess.run(["sync"], check=False)
    time.sleep(1)
    subprocess.run(["systemctl", "poweroff"], check=False)
