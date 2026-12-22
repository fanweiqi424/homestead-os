"""Host tests for the offline boot manifest and immutable VM arguments."""
import hashlib
import importlib.util
import json
import sys
from forge_report import measurements
from pathlib import Path
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("verified_boot", Path(__file__).resolve().parents[1] / "scripts/verified_boot.py")
boot = importlib.util.module_from_spec(spec)
spec.loader.exec_module(boot)
prepare_spec = importlib.util.spec_from_file_location("prepare", Path(__file__).resolve().parents[1] / "native/boot/prepare.py")
prepare = importlib.util.module_from_spec(prepare_spec)
prepare_spec.loader.exec_module(prepare)


class VerifiedBootTests(unittest.TestCase):
    def test_early_boot_explicit_elf_closure_includes_the_target_loader(self):
        for library in ("ld-linux-x86-64.so.2", "libresolv.so.2", "libdevmapper.so.1.02",
                        "libc.so.6", "libm.so.6"):
            self.assertEqual(prepare.library_path(library), "usr/lib/" + library)
        for other in ("libpython3.so.1", "lib../outside.so", "ld-linux-x86-64.so.1",
                      "/lib/ld-linux-x86-64.so.2", "libnew.so", ""):
            with self.assertRaises(ValueError):
                prepare.library_path(other)

    def setUp(self):
        context = tempfile.TemporaryDirectory()
        self.addCleanup(context.cleanup)
        self.directory = Path(context.name)
        self.hashes = {}
        for i, name in enumerate(boot.MEDIA):
            data = bytes([i]) * 4096
            self.hashes[name] = hashlib.sha256(data).hexdigest()
            (self.directory / name).write_bytes(data)
        self.revision = "a" * 64
        self.data = {"images":self.hashes,
                     "verity":dict(format=1, hash="sha256", root="b"*64, salt="c"*64, block_size=4096,
                                   data_blocks=1048576)}

    def test_offline_two_read_only_disks_exact_entries(self):
        for mode in boot.ENTRIES:
            cmd = boot.command(self.directory, dict(entries=boot.ENTRIES), mode, "hvf")
            self.assertEqual(cmd[cmd.index("-append") + 1], boot.ENTRIES[mode])
            self.assertEqual(cmd[cmd.index("-nic") + 1], "none")
            self.assertEqual(sum("readonly=on" in arg for arg in cmd), 2)
            self.assertNotIn("homestead.test=1", " ".join(cmd))
            self.assertEqual("homestead.recovery=safe" in " ".join(cmd), "recovery" in mode)
        for mode, damage in (("bad",None), ("normal","verity.raw"), ("check","unknown")):
            with self.assertRaises(ValueError):
                boot.command(self.directory, dict(entries=boot.ENTRIES), mode, "hvf", damage)

    def test_shape_accepts_only_known_algorithms_and_entries(self):
        manifest = dict(self.data, schema="homestead-boot-v1", revision=self.revision, generation=4,
                        profile="core", entries=boot.ENTRIES, trust="ephemeral-offline-validation")
        boot.shape(manifest,4)
        for changed in [dict(generation=True),dict(generation=3),dict(profile="other"),dict(entries={}),
                        dict(images={**self.hashes,"extra":"c"*64}),dict(unexpected=1),
                        dict(verity={**self.data["verity"],"format":True}),
                        dict(verity={**self.data["verity"],"hash":"sha1"})]:
            with self.assertRaises(ValueError):
                boot.shape({**manifest, **changed}, 4)

    @unittest.skipUnless(importlib.util.find_spec("cryptography"), "host-only Ed25519 verification")
    def test_core_export_requires_external_pin_across_eight_complete_gates(self):
        host_spec = importlib.util.spec_from_file_location("host", Path(boot.__file__).with_name("homestead.py"))
        host = importlib.util.module_from_spec(host_spec)
        host_spec.loader.exec_module(host)
        root = self.directory / "repo"
        artifacts = root / ".artifacts"
        prepared = dict(revision=self.revision, profile="core", images={
            name:self.hashes[name] for name in ("bzImage", "rootfs.ext2")})
        suites = {"smoke":1,"cycle":3,"benchmark":3,"sdk":1,"pilot":1,"security":1,"forge":1,"verified-boot":1}
        for suite, runs in suites.items():
            folder = artifacts / ("vm-" + suite)
            folder.mkdir(parents=True)
            (folder / "verified.json").write_text(json.dumps(dict(prepared,suite=suite,runs=runs)))
            for i in range(1,runs+1):
                row = dict(profile="core", revision=self.revision, passed=True, error=None)
                if suite in ("smoke", "sdk"):
                    required = host.MINIMAL_CHECKS | (host.SDK_CHECKS if suite == "sdk" else set())
                    row.update(checks=dict.fromkeys(required,True), validated_inventories=3)
                elif suite in host.QA_CHECKS:
                    row.update(suite=suite, checks=dict.fromkeys(host.QA_CHECKS[suite],True))
                    if suite == "pilot":
                        row["removal_ms"] = 50
                        row["virtual_usb_ms"] = 100
                        row["inference"] = dict(json.loads((host.ROOT / "build/recipe.json").read_bytes())["pilot_qa"],
                                                first_ms=300, resume_ms=200)
                    elif suite == "security":
                        row.update(first_bytes=64*2**20, two_bytes=68*2**20)
                    elif suite == "forge":
                        row["measurements"] = measurements(host)
                elif suite == "cycle":
                    row["phase"] = str(i)
                    row["workspace"] = ("sealed","reopened_interrupted","repaired_damaged_restored")[i-1]
                elif suite == "benchmark":
                    row.update(native=True, collector_bytes=1, multi_user_us=1, idle_used_kib=1, root_used_kib=1,
                               idle_busy_pct=0, default_us=[1]*11, diagnostics_us=[1]*11, no_tools_us=[1]*11,
                               capabilities_us=[1]*11, homestead_bytes=1024, core_main_pid=0,
                               sample_ticks=6000, busy_ticks=0, manager_bytes=128, running_services=7)
                else:
                    for name in ("initramfs.gz", "verity.raw"):
                        (folder/name).write_bytes((self.directory/name).read_bytes())
                    pin = boot.sign(folder,self.data,self.revision,4)
                    row.update(suite=suite, anchor=pin,generation=4,checks=dict.fromkeys(boot.CHECKS,True))
                (folder / ("report.json" if i == 1 else f"report-{i}.json")).write_text(json.dumps(row))

        def transfer(_args, _prepared, stage, expected):
            for name in expected:
                (stage/name).write_bytes((self.directory/name).read_bytes())
        destination = self.directory / "boot-004"
        args = SimpleNamespace(boot_id="004",profile="core",generation=4,anchor=pin)
        with patch.dict("sys.modules", {"verified_boot":boot}), patch.object(host, "ROOT", root), \
                patch.object(host, "remote", return_value=prepared), patch("builtins.print"), \
                patch.object(host, "transfer_images", side_effect=transfer) as copies:
            for anchor, minimum in [(None,4),("3"*64,4),(pin,5)]:
                with self.assertRaisesRegex(ValueError,"Core export"):
                    host.export_installation(SimpleNamespace(**{**vars(args),"anchor":anchor,
                                                           "generation":minimum}),self.revision)
                self.assertFalse(destination.exists())
            # A matching image marker alone cannot upgrade older QA results.
            for suite, filename, change in [
                ("pilot", "report.json", lambda r: r["inference"].update(server_sha256="0"*64)),
                ("pilot", "report.json", lambda r: r["checks"].pop("usb_engine_revoked")),
                ("pilot", "report.json", lambda r: r.update(virtual_usb_ms=3000)),
                ("security", "report.json", lambda r: r["checks"].pop("checkpoint_gc_integrity")),
                ("security", "report.json", lambda r: r.update(two_bytes=r["first_bytes"])),
                ("forge", "report.json", lambda r: r["measurements"].update(result="0")),
                ("forge", "report.json", lambda r: r["measurements"]["dot"]["results"][0].update(decimal="1")),
                ("forge", "report.json", lambda r: r["checks"].pop("compiler_isolated")),
                ("forge", "verified.json", lambda r: r.update(images={**r["images"], "rootfs.ext2":"f"*64})),
                ("forge", "verified.json", lambda r: r.update(suite="forge-compare")),
                ("forge", "report.json", lambda r: r["measurements"]["dot"]["benchmark"].update(errors=1)),
                ("benchmark", "report-2.json", lambda r: (r.pop("capabilities_us"), r.pop("homestead_bytes"))),
                ("cycle", "report-3.json", lambda r: r.update(workspace="restored")),
            ]:
                path = artifacts / ("vm-" + suite) / filename
                original = path.read_bytes()
                result = json.loads(original)
                change(result)
                path.write_text(json.dumps(result))
                with self.subTest(suite=suite, file=filename), self.assertRaises(ValueError):
                    host.export_installation(args, self.revision)
                self.assertFalse(destination.exists())
                path.write_bytes(original)
            # Rechecking the original build and the eight reports must not stage or publish images.
            argv = ["homestead.py", "verify-evidence", "--anchor", pin, "--generation", "4"]
            with patch.object(sys, "argv", argv), patch.object(host, "inputs", return_value=(self.revision, b"")), \
                    patch.object(host, "remote", return_value=prepared) as lookup, patch("builtins.print") as output:
                host.main()
                lookup.assert_called_once()
                self.assertEqual(lookup.call_args.args[1:], ("export", self.revision))
                receipt = json.loads(output.call_args.args[0])
                self.assertEqual(set(receipt["tests"]), set(suites))
                self.assertEqual(receipt["images"], prepared["images"])
            self.assertFalse(destination.exists())
            copies.assert_not_called()
            host.export_installation(args,self.revision)
        meta = json.loads((destination/"installation.json").read_text())
        self.assertEqual(set(meta["tests"]),set(suites))
        self.assertEqual(meta["verified_boot"],dict(anchor=pin,generation=4))
        self.assertEqual(boot.verify(destination,pin,4)["revision"],self.revision)

    @unittest.skipUnless(importlib.util.find_spec("cryptography"), "host-only Ed25519 verification")
    def test_pinning_canonical_signature_and_verified_transfer(self):
        root = self.directory
        pin = boot.sign(root, self.data, self.revision, 4)
        payload = boot.verify(root, pin, 4)
        self.assertEqual(payload["revision"],self.revision)
        self.assertEqual(set(p.name for p in root.iterdir()),set((*boot.MEDIA,*boot.METADATA)))
        self.assertEqual((root/"boot.pub").stat().st_size,32)
        for key, floor in (("4"*64, 1), (pin,5), (None,1), (pin,0)):
            with self.assertRaises(ValueError):
                boot.verify(root,key,floor)
        for name in (*boot.MEDIA,*boot.METADATA):
            file = root / name
            data = file.read_bytes()
            file.write_bytes(data[:-1] + bytes([data[-1] ^ 1]))
            with self.assertRaises(ValueError):
                boot.verify(root,pin,4)
            file.write_bytes(data)
            other = root / "other"
            file.rename(other)
            file.symlink_to(other)
            with self.assertRaises(ValueError):
                boot.verify(root,pin,4)
            file.unlink()
            other.rename(file)
        report = dict(suite="verified-boot",passed=True,anchor=pin,generation=4,checks=dict.fromkeys(boot.CHECKS,True))
        prepared = dict(revision=self.revision,images={n:self.hashes[n] for n in ["bzImage","rootfs.ext2"]})
        for changed in (dict(passed=False), dict(checks={"signature":True}), dict(generation=1),
                        dict(generation=True),dict(anchor="3"*64)):
            with self.assertRaises(ValueError):
                boot.validated_report(root,prepared,{**report,**changed},pin,4)
        with self.assertRaises(ValueError):
            boot.validated_report(root,{**prepared,"revision":"0"*64},report,pin,4)
        destination = root / "copy"
        destination.mkdir()
        for name in prepared["images"]:
            (destination / name).write_bytes((root/name).read_bytes())
        for external, floor in [(None,4), (pin,None), ("3"*64,4), (pin,5)]:
            with self.assertRaises(ValueError):
                boot.stage(root,destination,prepared,report,external,floor)
            self.assertEqual({p.name for p in destination.iterdir()},set(prepared["images"]))
        boot.stage(root,destination,prepared,report,pin,4)
        self.assertEqual(boot.verify(destination,pin,4),payload)
        with self.assertRaises(FileExistsError):
            boot.stage(root,destination,prepared,report,pin,4)
        self.assertTrue(boot.must_reject(boot.authenticate,
                json.dumps(payload, indent=2).encode(), (root/"boot.sig").read_bytes(),
                (root/"boot.pub").read_bytes(),pin,4))

if __name__ == "__main__":
    unittest.main()
