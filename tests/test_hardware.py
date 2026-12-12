"""Native runtime fixture tests. Python is host-side test tooling only."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "native/package/homestead-hardware/src"

class SmbiosTests(unittest.TestCase):
    def test_cpp_parser(self):
        cxx = shutil.which("c++")
        if not cxx:
            self.skipTest("C++ compiler unavailable")
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / "smbios-test"
            subprocess.run([cxx, "-std=c++17", "-Wall", "-Wextra", "-Werror", "-I", str(SRC), str(SRC/"smbios.cpp"), str(ROOT/"tests/smbios_test.cpp"), "-o", str(exe)], check=True)
            subprocess.run([str(exe)], check=True, timeout=15)

class InventoryTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        supplied = os.environ.get("HOMESTEAD_NATIVE_BINARY")
        if supplied:
            cls.binary = Path(supplied).resolve()
            if not cls.binary.is_file():
                raise RuntimeError("HOMESTEAD_NATIVE_BINARY missing")
            return
        rust, cxx, ar = (shutil.which(x) for x in ("rustc", "c++", "ar"))
        if not all((rust,cxx,ar)):
            if os.environ.get("HOMESTEAD_NATIVE_REQUIRED") == "1":
                raise RuntimeError("Rust/C++ toolchain required for native migration acceptance")
            raise unittest.SkipTest("Rust/C++ toolchain unavailable; native collector not validated")
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        d = Path(tmp.name)
        subprocess.run([cxx,"-std=c++17","-O2","-fno-exceptions","-fno-rtti","-c",str(SRC/"smbios.cpp"),"-o",str(d/"smbios.o")],check=True)
        subprocess.run([ar,"rcs",str(d/"libhs_smbios.a"),str(d/"smbios.o")],check=True)
        cls.binary = d/"homestead-hardware"
        build = [rust, "--edition=2021", "-Dwarnings", "-L", f"native={d}", "-l",
                 "static=hs_smbios", str(SRC / "main.rs")]
        subprocess.run(build + ["--test", "-o", str(d / "unit")], check=True)
        subprocess.run([str(d / "unit")], check=True, timeout=15)
        subprocess.run(build + ["-C", "opt-level=s", "-o", str(cls.binary)], check=True)

    def collect(self):
        return json.loads(subprocess.check_output([str(self.binary), "--root", str(self.root), "--compact"], timeout=15))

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
        data = self.collect()
        self.assertEqual(data["schema_version"], "1.1")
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
        data = self.collect()
        self.assertEqual(data["cpu"]["status"], "absent")
        self.assertTrue(all(x["status"]=="unsupported" for x in data["tools"].values()))
        result = subprocess.check_output([self.binary, "--root", self.root, "--diagnostics"], timeout=5)
        self.assertEqual(data, json.loads(result))

    def test_partial_topology(self):
        self.fixture()
        (self.root / "sys/devices/system/cpu/cpu1/topology/core_id").unlink()
        self.assertIsNone(self.collect()["cpu"]["data"]["core_count"])

    def test_malformed_and_overflow(self):
        self.put("proc/meminfo", "MemTotal: 9999999999999999999 kB")
        self.put("sys/class/block/vda/size", "9223372036854775807")
        data=self.collect()
        self.assertEqual(data["memory"]["status"],"unknown")
        self.assertEqual(data["storage"]["data"][0]["size_bytes"]["status"],"unknown")

    def test_fixture_escape(self):
        (self.root/"proc").mkdir()
        (self.root/"proc/cpuinfo").symlink_to("/etc/passwd")
        self.assertEqual(self.collect()["cpu"]["status"],"permission_denied")

    def test_deterministic_read_only(self):
        self.fixture()
        def snapshot():
            return {str(p.relative_to(self.root)): p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        before=snapshot()
        self.assertEqual(self.collect(), self.collect())
        self.assertEqual(before,snapshot())

    def test_mac_redaction_and_negative_speed(self):
        self.put("sys/class/net/enxaabbccddeeff/ifindex","2")
        self.put("sys/class/net/enxaabbccddeeff/speed","-1")
        data=self.collect()["network"]
        self.assertNotIn("aabbccddeeff",json.dumps(data))
        self.assertEqual(data["data"][0]["name"],"interface-2")
        self.assertEqual(data["data"][0]["speed_mbps"]["status"],"unknown")

    def test_missing_denied_unsupported_and_invalid_are_distinct(self):
        self.put("proc/meminfo", "MemTotal: NaN kB")
        (self.root / "proc/modules").mkdir()
        (self.root / "proc/cpuinfo").symlink_to("/etc/passwd")
        data = self.collect()
        self.assertEqual(data["cpu"]["status"], "permission_denied")
        self.assertEqual(data["numa"]["status"], "absent")
        self.assertEqual(data["memory"]["status"], "unknown")
        self.assertEqual(data["modules"]["status"], "unsupported")
        self.put("proc/cmdline", "ignored")
        self.put("proc/meminfo", "X" * (1024 * 1024 + 1))
        self.assertEqual(self.collect()["memory"]["reason"], "output_limit")

    def test_unreadable_numa_and_thermal_keep_permission_state(self):
        nodes = self.root / "sys/devices/system/node/node0"
        nodes.mkdir(parents=True)
        (nodes / "meminfo").symlink_to("/etc/passwd")
        hwmon = self.root / "sys/class/hwmon"
        hwmon.mkdir(parents=True)
        (hwmon / "hwmon0").symlink_to("/etc")
        data = self.collect()
        self.assertEqual(data["numa"]["data"][0]["memory_bytes"]["status"], "permission_denied")
        self.assertEqual(data["thermal"]["status"], "permission_denied")

    def test_secure_boot_validates_variable_and_never_emits_payload(self):
        efivars = self.root / "sys/firmware/efi/efivars"
        efivars.mkdir(parents=True)
        var = efivars / "SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c"
        for value in [True, False]:
            var.write_bytes(b"\x06\0\0\0" + bytes([value]))
            record = self.collect()["security"]["data"]["secure_boot"]
            self.assertIs(record["data"], value)
        var.write_bytes(b"PRIVATE_PAYLOAD")
        data = self.collect()
        self.assertEqual(data["security"]["data"]["secure_boot"]["status"], "unknown")
        self.assertNotIn("PRIVATE_PAYLOAD", json.dumps(data))

    def test_vm_classification_requires_specific_evidence(self):
        self.put("proc/cpuinfo", "processor: 0\nflags: sse2 hypervisor\n")
        self.assertEqual(self.collect()["virtualization"]["status"], "unknown")
        self.put("sys/class/dmi/id/sys_vendor", "QEMU")
        self.assertEqual(self.collect()["virtualization"]["data"], "qemu")

    def test_unknown_or_mixed_ecc_arrays_retain_evidence(self):
        self.fixture()
        table = self.root / "sys/firmware/dmi/tables/DMI"
        table.parent.mkdir(parents=True)
        a = bytes([16, 7, 0, 0, 0, 0, 6, 0, 0])
        b = bytes([16, 7, 0, 0, 0, 0, 2, 0, 0])
        table.write_bytes(a + b + bytes([127, 4, 0, 0, 0, 0]))
        ecc = self.collect()["memory"]["data"]["ecc_reported"]
        self.assertEqual(ecc["status"], "unknown")
        self.assertEqual(ecc["data"], ["Multi-bit ECC", "Unknown"])

    def test_no_tools_takes_precedence_over_diagnostics(self):
        self.fixture()
        result = subprocess.check_output([self.binary, "--root", self.root, "--diagnostics", "--no-tools"])
        self.assertEqual(json.loads(result), self.collect())

    def test_cli_errors_fail_without_inventory(self):
        for args in [["--root"], ["--root", str(self.root / "missing")], ["--bogus"]]:
            result = subprocess.run([self.binary] + args, capture_output=True, timeout=5)
            self.assertEqual(result.returncode, 2)
            self.assertFalse(result.stdout)

    def test_smbios_binary_fixture(self):
        self.fixture()
        a=bytearray(0x17);a[0]=16;a[1]=len(a);a[6]=6
        b=bytearray(0x22);b[0]=17;b[1]=len(b);b[8]=72;b[10]=64;b[12:14]=(32768-1).to_bytes(2,"little");b[0x1c:0x20]=(32768).to_bytes(4,"little");b[0x12]=0x1a
        end=bytes([127,4,0,0,0,0])
        p=self.root/"sys/firmware/dmi/tables/DMI";p.parent.mkdir(parents=True)
        p.write_bytes(a+b"\0\0"+b+b"PRIVATE_SERIAL\0\0"+end)
        data=self.collect()["memory"]["data"]
        self.assertEqual(data["ecc_reported"]["data"],["Multi-bit ECC"])
        self.assertEqual(data["dimms"]["data"][0]["Size"],"32768 MiB")
        self.assertNotIn("PRIVATE_SERIAL",json.dumps(data))
        p.write_bytes(a+b"\0\0")
        self.assertEqual(self.collect()["memory"]["data"]["ecc_reported"]["status"],"unknown")

    def test_inventory_schema(self):
        self.fixture()
        data=self.collect()
        schema=json.loads((ROOT/"schemas/hardware-inventory-v1.1.json").read_text())
        self.assertEqual(set(schema["required"]),set(data))
        if path := os.getenv("HOMESTEAD_SCHEMA_SAMPLE"):
            Path(path).write_text(json.dumps(data))
        try:
            from jsonschema import Draft202012Validator
        except ImportError:
            return # Optional host dependency; envelope still checked.
        validator=Draft202012Validator(schema)
        validator.validate(data)
        data["cpu"]["data"]=None
        self.assertFalse(validator.is_valid(data))

if __name__ == "__main__":
    unittest.main()
