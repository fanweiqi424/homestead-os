"""Local EFI trust, transport and evidence checks. No real disks or network."""
from pathlib import Path
import importlib.util
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import efi
import efi_vm


class Media(unittest.TestCase):
    @unittest.skipUnless(importlib.util.find_spec("cryptography"), "host-only Ed25519 verification")
    def test_identity_scope_rollback_and_changed_recipe(self):
        base = dict(schema="homestead-efi-media-v1", core=efi.CORE, generation=6,
                    anchor=efi.ANCHOR, core_manifest="1"*64, recipe=efi.recipe(efi.inputs(False)),
                    profiles={"generic":{"images":{}}})
        with tempfile.TemporaryDirectory() as name:
            directory = Path(name)
            pin = efi.sign(directory, base)
            self.assertEqual(efi.authenticate(directory, pin), base)
            with self.assertRaises(ValueError):
                efi.authenticate(directory, "0"*64)
            (directory / "media.json").write_bytes(efi.canonical({**base, "recipe":"0"*64}))
            with self.assertRaises(ValueError):
                efi.authenticate(directory, pin)
        for field in ({"generation":5}, {"anchor":"0"*64}, {"profiles":{"unknown":{"images":{}}}}):
            with tempfile.TemporaryDirectory() as name:
                directory = Path(name)
                pin = efi.sign(directory, {**base, **field})
                with self.assertRaises(ValueError):
                    efi.authenticate(directory, pin)

    def test_generic_does_not_stage_apple_package(self):
        generic, both = efi.inputs(False), efi.inputs(True)
        self.assertEqual(set(both)-set(generic), {"apple-t2-compat/" + name for name in efi.T2})
        self.assertTrue(all(generic[name] == both[name] for name in generic))
        self.assertNotIn(b"CONFIG_APPLE_BCE", generic["generic.config"])
        self.assertIn(b"CONFIG_APPLE_BCE=m", both["apple-t2-compat/kernel.config"])
        self.assertNotEqual(efi.recipe(generic), efi.recipe(both))

    @unittest.skipUnless(importlib.util.find_spec("cryptography"), "host-only Ed25519 verification")
    def test_profile_selection_uses_the_original_signed_inventory(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            profiles = {"generic":{"images":dict.fromkeys(efi.FILES, "1"*64)}}
            base = dict(schema="homestead-efi-media-v1", core=efi.CORE, generation=6,
                        anchor=efi.ANCHOR, core_manifest="1"*64, profiles=profiles)
            pin = efi.sign(root, base)
            with self.assertRaisesRegex(ValueError, "absent"):
                efi.verify(root, pin, selection="apple-t2-compat")
            with self.assertRaisesRegex(ValueError, "Invalid boot input"):
                efi.verify(root, pin, selection="generic")
            (root / "SHA256SUMS").write_bytes(b"")
            with self.assertRaisesRegex(ValueError, "checksum list"):
                efi.verify(root, pin, selection="generic")

    def test_native_test_staging_contains_recipe_without_changing_core_inputs(self):
        import io
        import tarfile
        self.assertEqual(efi.homestead.inputs()[0], efi.CORE)
        _, tar = efi.homestead.inputs(tests=True)
        with tarfile.open(fileobj=io.BytesIO(tar)) as files:
            self.assertTrue(all("efi/" + name in files.getnames() for name in efi.RECIPE))
            self.assertNotIn("AGENTS.md", files.getnames())

    def test_no_host_login_or_release_material(self):
        files = efi.inputs(True)
        self.assertFalse(any("AGENTS" in p or "trust.json" in p for p in files))
        for path in ("init", "grub.cfg", "loader.cfg"):
            data = files[path]
            for forbidden in (b"/dev/vda", b"/dev/sda", b"/dev/nvme", b"homestead.test=1",
                              b"init=/bin", b"efibootmgr", b"autologin"):
                self.assertNotIn(forbidden, data)
        self.assertIn(b"check_signatures=enforce", files["loader.cfg"])

    def test_firmware_only_and_read_only_backing(self):
        fw, private = Path("/firmware"), Path("/private")
        for bus in ("usb", "nvme", "sata"):
            image = private / "copy.qcow2" if bus == "sata" else Path("/media.img")
            cmd = efi_vm.command(fw, private, "hvf", bus, image, "qcow2" if bus == "sata" else "raw")
            self.assertFalse({"-kernel", "-initrd", "-append", "-net", "-bios"} & set(cmd))
            self.assertEqual(cmd[cmd.index("-nic")+1], "none")
            self.assertIn("if=pflash,unit=0,format=raw,readonly=on,file=/firmware/" + efi_vm.CODE, cmd)
            self.assertIn("if=pflash,unit=1,format=raw,file=/private/vars.fd", cmd)
            disk = next(arg for arg in cmd if arg.startswith("if=none,id=media,"))
            if bus != "sata":
                self.assertIn("readonly=on", disk)
            else:
                self.assertIn("format=qcow2", disk)
                self.assertIn("ide-hd,bus=ide.0,drive=empty", cmd)
        with self.assertRaises(ValueError):
            efi_vm.command(fw, private, "hvf", "sata", Path("/media.img"), "raw")

    def test_no_conflicting_success_or_wrong_boot(self):
        valid = (b"HOMESTEAD_EFI mapped generic sdb\nHOMESTEAD_METRICS 1234 256000 7\n"
                 b"HOMESTEAD_SETTINGS preview-import-timezone-rollback\n"
                 b"HOMESTEAD_TARGET multi-user-zero-failed\nHOMESTEAD_EFI passed-recovery\n"
                 b"HOMESTEAD_DETACHED verity\nPower down")
        measured = efi_vm.validate(valid, "generic", "sata", "recovery", None)
        self.assertEqual(measured, dict(multi_user_us=1234, idle_used_kib=256000, running_services=7))
        for bad in (valid + valid, valid.replace(b"sdb", b"sda"), valid.replace(b"generic", b"apple-t2-compat"),
                    valid.replace(b"recovery", b"normal"), valid + b"\nHOMESTEAD_EFI reject-corrupt",
                    valid.replace(b"Power down", b"Kernel panic"), valid + b"\nKERNEL PANIC",
                    valid + b"\n[\x1b[0;31mFAILED\x1b[0m] Failed to start something.",
                    valid.replace(b"TARGET", b"OTHER"), valid.replace(b"1234", b"0"),
                    valid.replace(b"Power down", b"Restarting system"), valid + b"\nPower down",
                    valid.replace(b"HOMESTEAD_DETACHED", b"NO_DETACH"),
                    valid + b"\nCould not detach DM /dev/dm-0: Device or resource busy",
                    valid + b"\nUnknown command 'if'"):
            with self.assertRaises(ValueError):
                efi_vm.validate(bad, "generic", "sata", "recovery", None)
        busy = b"Could not detach DM /dev/dm-0: Device or resource busy\n"
        pivot = valid.replace(b"HOMESTEAD_DETACHED", busy + b"Returning to initrd...\nHOMESTEAD_DETACHED")
        self.assertEqual(efi_vm.validate(pivot, "generic", "sata", "recovery", None), measured)
        with self.assertRaises(ValueError):
            efi_vm.validate(pivot.replace(b"busy", b"missing"), "generic", "sata", "recovery", None)
        vm = valid.replace(b"recovery", b"vm")
        with self.assertRaises(ValueError):
            efi_vm.validate(vm, "generic", "sata", "vm", None)
        vm = vm.replace(b"HOMESTEAD_TARGET", b"HOMESTEAD_LOGIN denied-then-accepted\n"
                        b"HOMESTEAD_VAULT provision-broker-forge-lock-unlock-lock\nHOMESTEAD_TARGET")
        self.assertEqual(efi_vm.validate(vm, "generic", "sata", "vm", None), measured)
        for fault, reason in efi_vm.FAILURES.items():
            out = b"HOMESTEAD_EFI reject-" + reason.encode() + b"\nPower down"
            efi_vm.validate(out, "generic", "usb", "normal", fault)
            with self.assertRaises(ValueError):
                efi_vm.validate(valid + out, "generic", "usb", "normal", fault)

    def test_gpt_rejects_a_plain_root_disk(self):
        with tempfile.TemporaryFile() as f:
            f.write(bytes(512))
            with self.assertRaises(ValueError):
                efi.gpt(f, {})

    def test_console_receipt_requires_complete_unchanged_firmware_run(self):
        media = {"profiles":{"generic":{"images":{"homestead.img":"0"*64}}}}
        with tempfile.TemporaryDirectory() as name:
            run = Path(name)
            report = run / "evidence.json"
            report.write_bytes(efi.canonical(dict(schema="homestead-efi-acceptance-v1",
                anchor="1"*64, images={"generic":"0"*64}, checks=[])))
            with self.assertRaisesRegex(ValueError, "digest"):
                efi_vm.recheck(report, "2"*64, media, "1"*64)
            pin = efi.fingerprint(report.read_bytes())
            with self.assertRaisesRegex(ValueError, "incomplete"):
                efi_vm.recheck(report, pin, media, "1"*64)
            with self.assertRaisesRegex(ValueError, "mismatch"):
                efi_vm.recheck(report, pin, media, "3"*64)

    def test_fat_accounting(self):
        sys.path.insert(0, str(ROOT / "efi"))
        try:
            spec = importlib.util.spec_from_file_location("efi_image", ROOT / "efi/image.py")
            image = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(image)
        finally:
            sys.path.pop(0)
        for amount in ("51 200", "51,200", "51200"):
            self.assertEqual(image.esp_usage(65536, "  " + amount + " bytes free\n"), 14336)
        for text in ("", "100000 bytes free", "1 file 1000 bytes"):
            with self.assertRaises(ValueError):
                image.esp_usage(65536, text)


if __name__ == "__main__":
    unittest.main()
