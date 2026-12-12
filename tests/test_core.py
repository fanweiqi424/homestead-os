"""Exercise the signed catalogue and store in a non-root Linux fixture."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "native/package/homestead-core"))
import bundle


class CoreFixture(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.binary = os.environ.get("HOMESTEAD_CORE_BINARY")
        if not cls.binary:
            if os.environ.get("HOMESTEAD_NATIVE_REQUIRED") == "1":
                raise RuntimeError("Core fixture build required")
            raise unittest.SkipTest("Use scripts/homestead.py native-test to build the fixture binary")
        cls.private = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.private.cleanup)
        cls.key = Path(cls.private.name) / "temporary.key"
        bundle.generate_key(cls.key)
        cls.public = bundle.public_key(cls.key)

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.base = self.root / "usr/share/homestead"
        self.cat = self.base / "catalogue"
        self.state = self.root / "var/lib/homestead"
        (self.cat / "manifests").mkdir(parents=True)
        (self.base / "release.pub").write_bytes(self.public)
        self.hardware()

    def hardware(self, flags=("sse2",), devices=("1af4:1001",)):
        pci = [{name: dict(status="ok", data="0x" + value)
                for name, value in zip(["vendor", "device"], device.split(":"))} for device in devices]
        info = dict(collector="homestead-hardware", schema_version="1.1",
                    cpu=dict(status="ok", data=dict(flags_status="ok", flags_common=flags)),
                    pci=dict(status="ok", data=pci))
        (self.root / "hardware.json").write_text(json.dumps(info))

    def call(self, *args, error=None):
        result = subprocess.run([self.binary, "--fixture", str(self.root), *args],
                                capture_output=True, text=True, timeout=30)
        self.assertEqual(result.stderr, "")
        report = json.loads(result.stdout)
        self.assertEqual(report["schema"], 1)
        self.assertIs(report["ok"], error is None, (args, report))
        self.assertEqual(result.returncode, int(error is not None))
        if error is not None:
            self.assertEqual(report["error"], error)
            return
        return report["data"]

    def add(self, name, version="1.0.0", payload=None, directory=None, **fields):
        metadata = dict(name=name, version=version, capabilities=["cap." + name])
        metadata.update(fields)
        entries = []
        for i, (dest, data) in enumerate((payload or {}).items()):
            src = self.root / f"payload-{i}"
            src.write_bytes(data)
            entries.append((dest, src, dest.startswith(("bin/", "services/"))))
        return bundle.package(directory or self.cat, self.key, metadata, entries)


class CatalogueTests(CoreFixture):
    def test_signed_diamond_is_deduplicated_and_deterministic(self):
        self.add("math", payload={"lib/math.so": b"lib"})
        for name in ["a", "b"]:
            self.add(name, dependencies=["math@1.0.0"])
        self.add("solver", dependencies=["b@1.0.0", "a@1.0.0"])
        plan = self.call("plan", "solver")
        self.assertEqual(plan["order"], ["math@1.0.0", "a@1.0.0", "b@1.0.0", "solver@1.0.0"])
        self.assertEqual(plan["bytes"], 3)
        self.assertEqual(plan["capabilities"]["cap.math"], "math@1.0.0")
        self.assertEqual(self.call("plan", "solver@1.0.0"), plan)
        self.assertFalse(self.state.exists())

    def test_tampered_manifest_or_signature_is_rejected_before_use(self):
        path = self.add("tool")
        original = path.read_bytes()
        path.write_bytes(b"invalid")
        self.call("catalogue", error="invalid_signature")
        path.write_bytes(original)
        path.with_suffix(".sig").write_bytes(bytes(64))
        self.call("plan", "tool", error="invalid_signature")

    def test_substituted_public_key(self):
        self.add("tool")
        (self.base / "release.pub").write_bytes(bytes(32))
        self.call("providers", error="invalid_signature")

    def test_versions_and_hardware_are_resolved_numerically(self):
        self.add("tool", "1.2.0")
        self.add("tool", "1.10.0", cpu_flags=["sse2"], pci_ids=["1af4:1001"])
        self.add("tool", "2.0.0", cpu_flags=["avx512f"])
        self.assertEqual(self.call("plan", "tool")["order"], ["tool@1.10.0"])
        self.assertEqual(self.call("providers")["providers"]["cap.tool"], ["tool@1.10.0", "tool@1.2.0"])
        self.hardware(devices=[])
        self.assertEqual(self.call("plan", "tool")["order"], ["tool@1.2.0"])
        self.call("plan", "tool@1.10.0", error="incompatible_hardware")
        self.call("plan", "tool@01.2.0", error="invalid_version")

    def test_cycle_and_missing_dependency(self):
        self.add("a", dependencies=["b@1.0.0"])
        self.call("plan", "a", error="missing_dependency")
        self.add("b", dependencies=["a@1.0.0"])
        self.call("plan", "a", error="dependency_cycle")

    def test_conflicting_versions_paths_and_providers(self):
        self.add("a", payload={"lib/shared": b"same"})
        self.add("a", "1.1.0")
        self.add("b", payload={"lib/shared": b"other"})
        self.add("c", capabilities=["cap.b"])
        self.call("plan", "a@1.0.0", "a@1.1.0", error="version_conflict")
        self.call("plan", "a@1.0.0", "b", error="path_conflict")
        self.call("plan", "b", "c", error="capability_conflict")

    def test_signed_paths_must_remain_scoped(self):
        for path in ["/etc/shadow", "share/../../passwd", "share/./etc", "bin/a/b", "etc/other/value"]:
            with self.subTest(path=path):
                p = self.add("test", payload={path: b"unsafe"})
                self.call("plan", "test", error="invalid_payload")
                p.unlink()
                p.with_suffix(".sig").unlink()

    def test_unknown_fields_and_other_abi_rejected(self):
        for invalid in [dict(abi="aarch64-linux-gnu"), dict(post_install="command"), dict(schema=2)]:
            p = self.add("test", **invalid)
            self.call("catalogue", error="invalid_manifest")
            p.unlink()
            p.with_suffix(".sig").unlink()

    def test_links_never_replace_signed_metadata(self):
        p = self.add("test")
        moved = p.rename(self.root / "other")
        p.symlink_to(moved)
        self.call("catalogue", error="io_filesystemloop")

    def test_exact_pci_binding_and_kernel_required_for_driver(self):
        self.add("virtio", kind="driver", cpu_flags=["sse2"], kernel="6.12.27-homestead",
                 modules=["virtio_pci"], pci_ids=["1af4:1001"])
        self.assertEqual(self.call("plan", "virtio")["order"], ["virtio@1.0.0"])
        self.add("invalid", kind="driver", pci_ids=["1af4:1001"])
        self.call("catalogue", error="invalid_driver_binding")
