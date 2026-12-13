import errno
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("hardware", ROOT / "reference/hardware-v1.py")
hw = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(hw)


class InventoryTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def put(self, name, text):
        p = self.root / name.lstrip("/")
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)

    def fixture(self):
        self.put("proc/cpuinfo", "processor : 0\nmodel name : Fixture CPU\nflags : sse2 avx aes\nSerial : PRIVATE_CPU_SERIAL\n\nprocessor : 1\nmodel name : Fixture CPU\nflags : sse2 aes\n")
        self.put("proc/meminfo", "MemTotal: 1048576 kB\n")
        self.put("proc/modules", "virtio 123 0 - Live 0xPRIVATE_ADDRESS\n")
        self.put("proc/mounts", "/dev/disk/by-uuid/PRIVATE_UUID /home/PRIVATE_USER ext4 rw 0 0\n")
        for cpu in range(2):
            base = f"sys/devices/system/cpu/cpu{cpu}/topology/"
            self.put(base + "physical_package_id", "0")
            self.put(base + "core_id", "0")
            self.put(base + "thread_siblings_list", "0-1")
        self.put("sys/devices/system/cpu/online", "0-1")
        self.put("sys/devices/system/node/node0/cpulist", "0-1")
        self.put("sys/devices/system/node/node0/distance", "10")
        self.put("sys/devices/system/node/node0/meminfo", "Node 0 MemTotal: 1048576 kB")
        for field, value in {"class": "0x030000", "vendor": "0x1234", "device": "0x1111", "numa_node": "0"}.items():
            self.put("sys/bus/pci/devices/0000:00:02.0/" + field, value)
        self.put("sys/class/block/vda/size", "2048")
        self.put("sys/class/block/vda/ro", "0")
        self.put("sys/class/block/vda/queue/rotational", "0")
        self.put("sys/class/block/vda/device/serial", "PRIVATE_DISK_SERIAL")
        self.put("sys/class/net/eth0/mtu", "1500")
        self.put("sys/class/net/eth0/operstate", "up")
        self.put("sys/class/net/eth0/speed", "1000")
        self.put("sys/class/net/eth0/address", "aa:bb:cc:dd:ee:ff")
        self.put("sys/class/dmi/id/board_name", "Fixture board")
        self.put("sys/class/dmi/id/product_uuid", "PRIVATE_PRODUCT_UUID")
        self.put("sys/class/hwmon/hwmon0/name", "k10temp")
        self.put("sys/class/hwmon/hwmon0/temp1_input", "42000")
        self.put("proc/sys/kernel/unprivileged_bpf_disabled", "2")

    def test_fixture_topology_units_and_redaction(self):
        self.fixture()
        data = hw.Inventory(self.root).collect()
        self.assertEqual(data["schema_version"], "1.0")
        cpu = data["cpu"]["data"]
        self.assertEqual((cpu["logical_cpus"], cpu["socket_count"], cpu["core_count"]), (2, 1, 1))
        self.assertEqual(cpu["flags_common"], ["aes", "sse2"])
        self.assertIn("avx", cpu["flags_any"])
        self.assertEqual(data["memory"]["data"]["usable_bytes"], 2**30)
        self.assertEqual(data["memory"]["data"]["ecc_reported"]["status"], "unknown")
        self.assertEqual(data["numa"]["data"][0]["memory_bytes"]["data"], 2**30)
        self.assertEqual(data["storage"]["data"][0]["size_bytes"]["data"], 2**20)
        self.assertEqual(len(data["accelerators"]["data"]), 1)
        self.assertEqual(data["thermal"]["data"][0]["millidegrees_celsius"]["data"], 42000)
        serialized = json.dumps(data)
        self.assertNotIn("PRIVATE_", serialized)
        self.assertNotIn("aa:bb:cc:dd:ee:ff", serialized)

    def test_empty_fixture_never_runs_host_tools(self):
        def forbidden(name):
            self.fail("Fixture used a host tool")
        data = hw.Inventory(self.root, runner=forbidden).collect()
        self.assertEqual(data["cpu"]["status"], "absent")
        self.assertEqual(data["tools"]["lscpu"]["reason"], "disabled")

    def test_partial_topology_does_not_claim_complete_counts(self):
        self.fixture()
        (self.root / "sys/devices/system/cpu/cpu1/topology/core_id").unlink()
        data = hw.Inventory(self.root).collect()
        self.assertIsNone(data["cpu"]["data"]["core_count"])

    def test_missing_malformed_permission_and_unsupported_are_distinct(self):
        inv = hw.Inventory(self.root)
        self.assertEqual(inv.read("/missing")["status"], "absent")
        self.put("bad", "not-an-integer")
        self.assertEqual(inv.read("/bad", True)["status"], "unknown")
        with patch.object(Path, "open", side_effect=PermissionError(errno.EACCES, "private detail")):
            self.assertEqual(inv.read("/denied")["status"], "permission_denied")
        self.assertEqual(hw.io_status(OSError(errno.ENOTSUP, "")), "unsupported")

    def test_fixture_symlink_cannot_read_host(self):
        (self.root / "escape").symlink_to("/etc/passwd")
        self.assertEqual(hw.Inventory(self.root).read("/escape")["status"], "permission_denied")

    def test_structured_tool_outputs_project_only_allowed_fields(self):
        inv = hw.Inventory(self.root)
        inv.tool_results["lsblk"] = hw.result("ok")
        inv.output["lsblk"] = json.dumps({"blockdevices": [{"name": "vda", "size": 4096,
                  "serial": "PRIVATE_SERIAL", "uuid": "PRIVATE_UUID", "mountpoint": "/home/PRIVATE",
                  "children": [{"name": "vda1", "wwn": "PRIVATE_WWN"}]}]})
        self.assertNotIn("PRIVATE", json.dumps(inv.storage()))
        inv.output["lsblk"] = "not JSON"
        self.assertEqual(inv.storage()["status"], "absent")
        self.assertEqual(inv.tool_results["lsblk"]["reason"], "malformed_output")

    def test_smbios_ecc_is_reported_not_inferred_from_capacity(self):
        self.fixture()
        inv = hw.Inventory(self.root)
        inv.tool_results["dmidecode"] = hw.result("ok")
        inv.output["dmidecode"] = "Physical Memory Array\n\tError Correction Type: Multi-bit ECC\n\tSerial Number: PRIVATE\n\nMemory Device\n\tSize: 32 GB\n\tType: DDR4\n\tSerial Number: PRIVATE\n"
        mem = inv.memory()
        self.assertEqual(mem["data"]["ecc_reported"]["data"], ["Multi-bit ECC"])
        self.assertEqual(mem["data"]["dimms"]["data"][0]["Size"], "32 GB")
        self.assertNotIn("PRIVATE", json.dumps(mem))

    def test_schema_envelope_and_nested_observation_states(self):
        self.fixture()
        data = hw.Inventory(self.root).collect()
        schema = json.loads((ROOT / "schemas/hardware-inventory-v1.json").read_text())
        self.assertEqual(set(schema["required"]), set(data))
        def walk(value):
            if isinstance(value, dict):
                if "status" in value:
                    self.assertIn(value["status"], hw.STATUSES)
                    self.assertIn("data", value)
                    self.assertIn("source", value)
                for child in value.values():
                    walk(child)
            elif isinstance(value, list):
                for child in value:
                    walk(child)
        walk(data)

    def test_tool_timeout_output_bound_and_permission(self):
        cases = [("import time; time.sleep(5)", "error", "timeout"),
                 ("print('x'*10000)", "error", "output_limit"),
                 ("import sys; sys.stderr.write('Permission denied PRIVATE'); sys.exit(1)", "permission_denied", None)]
        for code, status, reason in cases:
            with self.subTest(status=status, reason=reason), patch.dict(hw.COMMANDS, {"fixture": ["fixture", "-c", code]}), patch.object(hw.shutil, "which", return_value=sys.executable):
                # Only the deliberate sleep exercises a short deadline. Under
                # builder load interpreter startup can itself exceed 200 ms.
                report, out = hw.run_tool("fixture", timeout=0.2 if reason == "timeout" else 4, limit=1024)
                self.assertEqual(report["status"], status)
                self.assertEqual(report.get("reason"), reason)
                self.assertEqual(out, "")
                self.assertNotIn("PRIVATE", json.dumps(report))

    def test_missing_tool_is_absent(self):
        with patch.object(hw.shutil, "which", return_value=None):
            report, out = hw.run_tool("lscpu")
        self.assertEqual(report["status"], "absent")
        self.assertEqual(out, "")

    def test_inventory_is_deterministic_and_does_not_write_fixture(self):
        self.fixture()
        def snapshot():
            return {str(p.relative_to(self.root)): p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        before = snapshot()
        first = hw.Inventory(self.root).collect()
        second = hw.Inventory(self.root).collect()
        self.assertEqual(first, second)
        self.assertEqual(before, snapshot())

    def test_multiple_ecc_arrays_preserve_mixed_evidence(self):
        self.fixture()
        inv = hw.Inventory(self.root)
        inv.tool_results["dmidecode"] = hw.result("ok")
        inv.output["dmidecode"] = "Physical Memory Array\n\tError Correction Type: Multi-bit ECC\n\nPhysical Memory Array\n\tError Correction Type: Unknown\n"
        ecc = inv.memory()["data"]["ecc_reported"]
        self.assertEqual(ecc["status"], "unknown")
        self.assertEqual(ecc["data"], ["Multi-bit ECC", "Unknown"])

    def test_mac_derived_interface_names_are_redacted(self):
        self.put("sys/class/net/enxaabbccddeeff/ifindex", "2")
        serialized = json.dumps(hw.Inventory(self.root).network())
        self.assertNotIn("aabbccddeeff", serialized)
        self.assertIn("interface-2", serialized)

    def test_unreadable_numa_and_thermal_are_not_reported_absent(self):
        self.fixture()
        inv = hw.Inventory(self.root)
        read = inv.read
        with patch.object(inv, "read", side_effect=lambda path, number=False: hw.result("permission_denied", source=path) if path.endswith("/meminfo") else read(path, number)):
            self.assertEqual(inv.numa()["data"][0]["memory_bytes"]["status"], "permission_denied")
        entries = inv.entries
        with patch.object(inv, "entries", side_effect=lambda path, pattern="*": hw.result("permission_denied", source=path) if path.endswith("hwmon0") else entries(path, pattern)):
            self.assertEqual(inv.thermals()["status"], "permission_denied")

    def test_negative_nic_speed_is_unknown(self):
        self.put("sys/class/net/eth0/speed", "-1")
        self.assertEqual(hw.Inventory(self.root).network()["data"][0]["speed_mbps"]["status"], "unknown")


if __name__ == "__main__":
    unittest.main()
