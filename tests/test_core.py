"""Exercise the signed catalogue and store in a non-root Linux fixture."""
import hashlib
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
import forge_media
import trust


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


class ForgeTests(CoreFixture):
    def setUp(self):
        super().setUp()
        self.pin = next(p for p in forge_media.RECIPES if p["tool"] == "forge_binomial")
        (self.root / "proc").mkdir()
        (self.root / "proc/cmdline").write_text("homestead.profile=offline-vm")
        forge_media.install_metadata(self.base / "forge", self.key)
        self.add("exact", capabilities=["math.other"])
        self.add("future", capabilities=["math.vector"], cpu_flags=["avx512f"])
        self.add("broken", capabilities=["math.absent"], dependencies=["missing@1.0.0"])
        self.call("first-boot")

    def forge(self, op, error=None, **fields):
        result = subprocess.run([self.binary, "--fixture", str(self.root), "forge"],
                                input=json.dumps(dict(schema=1,action=dict(op=op,**fields))),
                                capture_output=True, text=True, timeout=30)
        value = json.loads(result.stdout)
        self.assertEqual((result.returncode, result.stderr), (int(error is not None), ""))
        self.assertEqual(value.get("error"), error, value)
        return value.get("data")

    def test_discovery_checks_resolution_and_active_registry(self):
        self.call("install", "exact")
        results = self.forge("discover", query="math.")["candidates"]
        self.assertEqual((results[0]["id"],results[0]["status"]), ("exact@1.0.0","active"))
        by_id = {r["id"]: r for r in results}
        self.assertEqual(by_id["future@1.0.0"]["status"], "incompatible_hardware")
        self.assertEqual(by_id["broken@1.0.0"]["status"], "missing_dependency")
        self.assertEqual(by_id[self.pin["component"]]["status"], "source_required")
        self.assertEqual(self.forge("discover", query="FFT")["candidates"][0]["status"], "review_required")
        self.forge("plan", component=self.pin["component"], error="source_required")
        self.forge("discover", query="../", error="invalid_query")
        self.forge("discover", query="gmp", owner=True, error="invalid_forge_request")
        self.forge("plan", component="exact@1.0.0", error="unreviewed_component")

    def test_catalogue_and_approval_cannot_be_swapped(self):
        path = self.base / "forge/upstreams.json"
        path.write_bytes(b"[]")
        self.forge("discover", query="GMP", error="upstream_index")
        path.write_bytes(forge_media.index())
        (self.base / "forge/manifests" / (self.pin["component"] + ".sig")).write_bytes(b"!" * 64)
        self.forge("discover", query="GMP", error="invalid_signature")

    def test_even_signed_unreviewed_input_cannot_be_acquired(self):
        media = self.root / "run/homestead-sdk/forge" / self.pin["package"]
        self.add("mini-gmp-source", "6.3.0", {"share/forge/gmp/COPYINGv2":b"substitute"},
                 directory=media, kind="library", capabilities=["source.mini-gmp"])
        args = {k:self.pin[k] for k in ("component","archive_sha256","license")}
        before = self.call("capabilities")
        for key in ("archive_sha256","license"):
            self.forge("acquire", **(args | {key:"changed"}), error="approval_mismatch")
        self.forge("acquire", **args, error="source_pin")
        self.assertEqual(before, self.call("capabilities"))
        self.assertNotIn("source.mini-gmp", self.call("providers")["providers"])

    def test_reviewed_sources_import_separately_and_recheck_cached_bytes(self):
        source = Path(os.environ["HOMESTEAD_TEST_BUILDROOT"])
        media = self.root / "run/homestead-sdk/forge"
        media.parent.mkdir(parents=True)
        forge_media.source_bundle(source.parent / "downloads", source, media, self.key)
        original = self.call("capabilities")
        cached = []
        for pin in forge_media.RECIPES:
            with self.subTest(component=pin["component"]):
                row = self.forge("discover", query=pin["capability"])["candidates"][0]
                self.assertEqual((row["id"], row["status"]), (pin["component"], "source_required"))
                args = {k: pin[k] for k in ("component", "archive_sha256", "license")}
                for other in forge_media.RECIPES:
                    for key in ("license", "archive_sha256"):
                        if other[key] != pin[key]:
                            self.forge("acquire", **(args | {key: other[key]}), error="approval_mismatch")
                imported = self.forge("acquire", **args)["acquired"]
                self.assertEqual(imported["packages"], 1)
                self.assertEqual(imported["objects"], len(pin["members"]) + len(pin["adapters"]) + 1)
                self.assertTrue(self.forge("acquire", **args)["cached"])
                row = self.forge("discover", query=pin["capability"])["candidates"][0]
                self.assertEqual(row["status"], "build_required")
                objects = self.state / "catalogue" / imported["catalogue"] / "objects"
                recipe = forge_media.recipe_bytes(pin)
                self.assertEqual((objects / hashlib.sha256(recipe).hexdigest()).read_bytes(), recipe)
                cached.append((args, objects / next(iter(pin["adapters"].values()))))

        # Alter only a private fixture copy. A valid signature on the manifest
        # cannot excuse changed bytes, nor invalidate an unrelated component.
        for args, adapter in cached:
            original_bytes = adapter.read_bytes()
            adapter.chmod(0o600)
            adapter.write_bytes(bytes([original_bytes[0] ^ 1]) + original_bytes[1:])
            adapter.chmod(0o444)
            self.forge("acquire", **args, error="source_integrity")
            self.forge("plan", component=args["component"], error="source_integrity")
            for other, _ in cached:
                if other != args:
                    self.assertTrue(self.forge("acquire", **other)["cached"])
            self.assertEqual(self.call("capabilities"), original)
            adapter.chmod(0o600)
            adapter.write_bytes(original_bytes)
            adapter.chmod(0o444)

    def test_forge_control_is_bounded_and_safe_recovery_stays_inert(self):
        limits = dict(cpu_percent=25, memory_mib=256, reserve_mib=512, tasks=16, runtime_seconds=60)
        self.assertEqual(self.forge("status")["phase"], "idle")
        self.forge("cancel", job="../", error="invalid_job")
        self.forge("rollback", generation="0", error="stale_generation")
        for key, value in (("cpu_percent", 51), ("memory_mib", 513), ("runtime_seconds", 121),
                           ("reserve_mib", 255), ("tasks", 33)):
            self.forge("integrate", component=self.pin["component"], plan_sha256="0"*64,
                       job="1"*64, limits=limits | {key:value}, error="forge_limits")
        (self.root / "proc/cmdline").write_text("homestead.recovery=safe")
        self.forge("acquire", component=self.pin["component"], license=self.pin["license"],
                   archive_sha256=self.pin["archive_sha256"], error="safe_recovery")


class ReleaseTrustTests(CoreFixture):
    def expose(self, directory):
        key, keys = trust.load(directory)
        (self.base / "release.pub").write_bytes(keys[key.stem])
        (self.base / "release-history.pub").write_bytes(b"".join(v for k,v in keys.items() if k != key.stem))
        return key

    def test_migration_rebuild_rollover_and_explicit_retirement(self):
        self.add("legacy", payload={"lib/unchanged": b"retained"})
        self.call("first-boot")
        self.call("install", "legacy")
        directory = self.root / "trust"
        previous = self.base / "release.pub"
        old = trust.identity(self.public)
        with self.assertRaises(ValueError):
            trust.initialize(directory, previous, "0"*64)
        self.assertFalse(directory.exists())
        trust.initialize(directory, previous, old)
        key = self.expose(directory)
        self.assertEqual(trust.summary(directory)["active"], key.stem)
        self.assertEqual(self.expose(directory), key)
        self.assertEqual(self.call("verify")["packages"], 1)
        self.assertEqual({p.suffix for p in self.base.glob("*") if p.is_file()}, {".pub"})
        bundle.package(self.cat, key, dict(name="current", capabilities=["app.current"]), [])
        self.call("install","current")
        with self.assertRaises(ValueError):
            trust.rollover(directory, old)
        trust.rollover(directory, key.stem)
        rotated = self.expose(directory)
        self.assertNotEqual(rotated, key)
        self.assertTrue(key.exists())
        self.assertEqual(self.call("verify")["packages"], 2)
        self.call("rollback")
        self.assertEqual(self.call("verify")["packages"], 1)
        with self.assertRaises(ValueError):
            trust.retire(directory, rotated.stem)
        trust.retire(directory, old)
        self.expose(directory)
        self.call("verify", error="invalid_signature")
        self.call("recover","safe")

    def test_lost_substituted_or_readable_key_never_regenerates(self):
        directory=self.root/"keys"
        trust.initialize(directory)
        key, _ = trust.load(directory)
        key.chmod(0o644)
        with self.assertRaises(ValueError):
            trust.load(directory)
        key.chmod(0o600)
        key.unlink()
        with self.assertRaises(FileNotFoundError):
            trust.load(directory)
        with self.assertRaises(ValueError):
            trust.initialize(directory)
        self.assertFalse(key.exists())
        key.symlink_to(self.key)
        with self.assertRaises(ValueError):
            trust.load(directory)
        key.unlink()
        bundle.generate_key(key)
        with self.assertRaises(ValueError):
            trust.load(directory)

    def test_interrupted_rollover_preserves_authorized_signer(self):
        from unittest.mock import patch
        directory=self.root/"trust"
        trust.initialize(directory)
        old=trust.summary(directory)
        with patch.object(trust.os,"replace",side_effect=OSError("interrupted")):
            with self.assertRaises(OSError):
                trust.rollover(directory,old["active"])
        self.assertEqual(trust.summary(directory),old)

    def test_history_is_protected_and_bounded(self):
        history=self.base/"release-history.pub"
        for data in (bytes(33),bytes(16*32)):
            history.write_bytes(data)
            self.call("catalogue",error="invalid_public_key")
        history.write_bytes(self.public)
        history.chmod(0o666)
        self.call("catalogue",error="invalid_public_key")
        history.unlink()
        history.symlink_to(self.base/"release.pub")
        self.call("catalogue",error="invalid_public_key")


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

    def test_writable_key_or_directory_never_authorizes_packages(self):
        self.add("tool")
        key = self.base / "release.pub"
        key.chmod(0o666)
        self.call("catalogue", error="invalid_public_key")
        key.chmod(0o644)
        self.base.chmod(0o777)
        self.call("plan", "tool", error="unsafe_directory")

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


class TransactionTests(CoreFixture):
    def setUp(self):
        super().setUp()
        self.initial = self.call("first-boot")["generation"]
        self.current = self.state / "current"
        self.tree = self.current / "tree"

    def test_install_update_remove_and_rollback(self):
        self.add("lib", payload={"lib/a": b"common"})
        for version in ("1.0.0", "2.0.0"):
            self.add("calc", version, dependencies=["lib@1.0.0"], payload={"bin/calc": version.encode()})
        self.assertFalse(self.call("first-boot")["changed"])
        first = self.call("install", "calc@1.0.0")
        self.assertEqual(first["previous"], self.initial)
        self.assertEqual((self.tree / "bin/calc").stat().st_mode & 0o777, 0o555)
        self.assertEqual((self.tree / "lib/a").read_bytes(), b"common")
        self.assertEqual(self.call("capabilities")["capabilities"]["cap.calc"], "calc@1.0.0")
        self.assertFalse(self.call("install", "calc@1.0.0")["changed"])
        self.call("install", "calc", error="use_update")
        self.call("update", "calc")
        self.assertEqual((self.tree / "bin/calc").read_bytes(), b"2.0.0")
        self.call("update", "calc@1.0.0", error="use_rollback")
        self.assertEqual(self.call("rollback")["generation"], first["generation"])
        self.assertEqual((self.tree / "bin/calc").read_bytes(), b"1.0.0")
        self.call("remove", "calc")
        self.assertEqual(self.call("verify")["plan"]["order"], [])
        self.assertFalse((self.tree / "lib/a").exists())
        self.call("rollback")
        self.assertEqual(self.call("status")["receipt"]["generation"], first["generation"])
        events = [json.loads(r)["event"] for r in (self.state / "audit.jsonl").read_text().splitlines()]
        self.assertEqual(events[1::2], ["first-boot", "install", "update", "rollback", "remove", "rollback"])

    def test_shared_dependency_is_removed_only_with_last_user(self):
        self.add("lib")
        for name in ["a", "b"]:
            self.add(name, dependencies=["lib@1.0.0"])
        self.call("install", "a", "b", "lib")
        self.call("remove", "lib", error="still_required")
        self.call("remove", "b")
        self.assertEqual(self.call("status")["plan"]["order"], ["lib@1.0.0", "a@1.0.0"])
        self.call("remove", "a", "lib")
        self.assertEqual(self.call("status")["plan"]["order"], [])

    def test_tampered_source_cannot_replace_active_generation(self):
        self.add("bad", payload={"bin/bad": b"alpha"})
        obj = next((self.cat / "objects").iterdir())
        obj.chmod(0o644)
        obj.write_bytes(b"omega")
        self.call("install", "bad", error="payload_hash")
        self.assertEqual(self.current.readlink().name, self.initial)
        self.assertFalse((self.state / "generations/.preparing").exists())

    def test_installed_tampering_rejected_and_recovery_independent_of_source(self):
        p = self.add("bad", payload={"lib/a": b"data"})
        self.call("install", "bad")
        file = self.tree / "lib/a"
        file.chmod(0o644)
        file.write_bytes(b"edit")
        file.chmod(0o444)
        self.call("verify", error="payload_hash")
        self.call("capabilities", error="payload_hash")
        p.write_bytes(b"source damaged")
        self.call("rollback")
        self.assertEqual(self.call("verify")["receipt"]["generation"], self.initial)

    def test_failed_rollback_preserves_current(self):
        self.add("app", payload={"share/x": b"first"})
        self.call("install", "app")
        self.call("remove", "app")
        (self.state / "previous/tree/share/x").unlink()
        self.call("rollback", error="missing_payload")
        self.assertEqual(self.call("verify")["plan"]["roots"], [])

    def test_atomic_import_caches_and_rechecks_signed_content(self):
        source = self.root / "import"
        self.add("bundle", payload={"share/one": b"abc", "share/two": b"abc"}, directory=source)
        imported = self.call("import", str(source))
        self.assertEqual(imported["objects"], 1)
        self.assertEqual(self.call("import", str(source)), imported)
        for entry in (source / "objects").iterdir():
            entry.unlink()
        self.call("install", "bundle")
        self.assertEqual((self.tree / "share/one").read_bytes(), b"abc")
        self.assertEqual(self.call("verify")["packages"], 1)
        other = self.root / "other"
        self.add("bundle", payload={"share/one": b"new"}, directory=other)
        self.call("import", str(other), error="conflicting_manifest")
        self.assertEqual((self.tree / "share/one").read_bytes(), b"abc")

    def test_signed_but_broken_import_is_not_published(self):
        source = self.root / "import"
        self.add("bundle", payload={"share/one": b"abc"}, directory=source)
        obj = next((source / "objects").iterdir())
        obj.chmod(0o644)
        obj.write_bytes(b"tamper")
        self.call("import", str(source), error="payload_length")
        self.assertEqual(self.call("catalogue")["packages"], [])

    def test_locking_and_stale_stage_recovery(self):
        import fcntl
        self.add("app")
        with (self.state / "store.lock").open("r+") as locked:
            fcntl.flock(locked.fileno(), fcntl.LOCK_EX)
            self.call("install", "app", error="store_busy")
        interrupted = self.state / "generations/.preparing"
        interrupted.mkdir()
        (interrupted / "partial").write_bytes(b"partial")
        self.call("install", "app")
        self.assertFalse(interrupted.exists())
        self.assertEqual(self.call("verify")["plan"]["order"], ["app@1.0.0"])

    def test_redirected_pointer_and_staging_directory_are_rejected(self):
        self.add("app")
        temp = self.state / "generations/.preparing"
        temp.symlink_to(self.root)
        self.call("install", "app", error="unsafe_directory")
        self.assertTrue((self.root / "hardware.json").exists())
        self.current.unlink()
        self.current.symlink_to("../../anything")
        self.call("status", error="invalid_pointer")


class ManagementTests(CoreFixture):
    def profile_catalogue(self):
        modules = self.root / "usr/lib/modules/6.12.27-homestead"
        modules.mkdir(parents=True)
        (modules / "modules.builtin").write_text("kernel/block/virtio_blk.ko\n")
        (modules / "modules.dep").write_text("kernel/drivers/virtio-pci.ko.xz:\n")
        self.add("fw", kind="firmware", pci_ids=["1af4:1001"], kernel="6.12.27-homestead",
                 payload={"firmware/homestead-test.bin": b"synthetic fixture only"})
        self.add("virtio", kind="driver", kernel="6.12.27-homestead", modules=["virtio_blk", "virtio_pci"],
                 pci_ids=["1af4:1001"], dependencies=["fw@1.0.0"])
        self.add("vm", kind="profile", pci_ids=["1af4:1001"], dependencies=["virtio@1.0.0"])
        return modules

    def test_profiles_load_builtin_and_compatible_modules_only(self):
        self.profile_catalogue()
        boot = self.call("first-boot")
        result = self.call("profile")
        self.assertEqual(result["profile"], "vm@1.0.0")
        self.assertEqual(result["built_in"], ["virtio_blk"])
        self.assertEqual(result["loadable"], ["virtio_pci"])
        self.assertEqual(result["firmware"], ["fw@1.0.0"])
        self.assertFalse(self.call("first-boot")["changed"])
        self.call("profile", "safe")
        self.assertEqual(self.call("profile")["profile"], "safe")
        self.call("install", "virtio", error="use_profile")
        self.call("recover", boot["generation"])
        self.assertEqual(self.call("profile")["profile"], "vm@1.0.0")

    def test_loss_of_hardware_or_missing_driver_falls_back_without_deleting_history(self):
        modules = self.profile_catalogue()
        original = self.call("first-boot")["generation"]
        self.hardware(devices=[])
        self.call("first-boot")
        self.assertEqual(self.call("profile")["profile"], "safe")
        self.assertIn(original, self.call("history")["generations"])
        self.call("recover", original, error="incompatible_hardware")
        self.hardware()
        (modules / "modules.dep").write_text("")
        self.call("profile", "auto", error="driver_unavailable")
        self.assertEqual(self.call("profile")["profile"], "safe")

    def test_ambiguous_first_boot_does_not_guess(self):
        self.profile_catalogue()
        self.add("second", kind="profile", cpu_flags=["sse2"])
        self.call("first-boot")
        self.assertEqual(self.call("profile")["profile"], "safe")
        self.call("profile", "vm")
        self.assertEqual(self.call("profile")["profile"], "vm@1.0.0")

    def test_unknown_or_damaged_catalogue_does_not_block_safe_boot(self):
        path = self.add("bad")
        path.write_bytes(b"broken")
        self.call("first-boot")
        self.assertEqual(self.call("verify")["plan"]["order"], [])

    def test_recover_previous_and_safe_from_invalid_active_pointer(self):
        self.add("a")
        first = self.call("first-boot")["generation"]
        self.call("install", "a")
        current = self.state / "current"
        current.unlink()
        current.symlink_to("/other")
        self.call("first-boot")
        self.assertEqual(self.call("status")["receipt"]["generation"], first)
        self.call("recover", "safe")
        self.assertEqual(self.call("profile")["profile"], "safe")
        self.call("recover", "../../foo", error="invalid_generation")

    def test_forced_recovery_needs_neither_keys_nor_live_inventory(self):
        self.add("app")
        self.call("first-boot")
        self.call("install", "app")
        (self.root / "hardware.json").unlink()
        (self.base / "release.pub").unlink()
        (self.root / "proc").mkdir()
        (self.root / "proc/cmdline").write_text("homestead.recovery=safe")
        safe = self.call("first-boot")
        self.assertEqual(safe["plan"]["roots"], [])
        self.assertEqual(safe["plan"]["capabilities"], {})
        self.call("install", "app", error="no_trusted_public_key")

    def test_configuration_choices_are_signed_and_rollbackable(self):
        self.add("camera", kind="configuration", settings={"policy": ["manual", "auto"]})
        self.call("first-boot")
        self.call("install", "camera")
        self.assertEqual(self.call("config", "camera")["configuration"], {"policy": "manual"})
        self.call("config", "camera", "policy", "$(bad)", error="setting_not_allowed")
        self.call("config", "camera", "unknown", "auto", error="unknown_setting")
        self.call("config", "camera", "policy", "auto")
        env = self.state / "current/config/camera.env"
        self.assertEqual(env.read_text(), "HOMESTEAD_POLICY=auto\n")
        self.call("remove", "camera", error="reset_setting_first")
        self.call("rollback")
        self.assertEqual(env.read_text(), "HOMESTEAD_POLICY=manual\n")
        env.chmod(0o644)
        env.write_text("HOMESTEAD_POLICY=auto\n")
        self.call("verify", error="config_mismatch")

    def test_managed_service_start_failure_restores_prior_generation(self):
        self.add("demo", kind="service", payload={"services/demo": b"fixture"})
        self.call("first-boot")
        before = self.call("install", "demo")["generation"]
        self.call("service", "start", "systemd-networkd", error="unmanaged_service")
        (self.root / "fail-start").touch()
        self.call("service", "enable", "demo", error="service_failed")
        self.assertEqual(self.call("verify")["receipt"]["generation"], before)
        (self.root / "fail-start").unlink()
        self.call("service", "enable", "demo")
        self.assertTrue(self.call("service", "status", "demo")["running"])
        self.call("remove", "demo", error="disable_service_first")
        self.call("service", "stop", "demo")
        self.assertFalse(self.call("service", "status", "demo")["running"])
        self.call("first-boot")
        self.assertTrue(self.call("service", "status", "demo")["running"])
        self.call("service", "disable", "demo")
        self.assertFalse(self.call("service", "status", "demo")["running"])
        self.call("remove", "demo")
