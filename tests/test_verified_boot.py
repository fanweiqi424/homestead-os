"""Host tests for the offline boot manifest and immutable VM arguments."""
import hashlib
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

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
        for changed in (dict(passed=False), dict(checks={"signature":True}), dict(generation=1)):
            with self.assertRaises(ValueError):
                boot.validated_report(root,prepared,{**report,**changed})
        with self.assertRaises(ValueError):
            boot.validated_report(root,{**prepared,"revision":"0"*64},report)
        destination = root / "copy"
        destination.mkdir()
        for name in prepared["images"]:
            (destination / name).write_bytes((root/name).read_bytes())
        boot.stage(root,destination,prepared,report)
        self.assertEqual(boot.verify(destination,pin,4),payload)
        with self.assertRaises(FileExistsError):
            boot.stage(root,destination,prepared,report)
        self.assertTrue(boot.must_reject(boot.authenticate,
                json.dumps(payload, indent=2).encode(), (root/"boot.sig").read_bytes(),
                (root/"boot.pub").read_bytes(),pin,4))

if __name__ == "__main__":
    unittest.main()
