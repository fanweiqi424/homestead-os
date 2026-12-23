"""Local EFI trust, transport and evidence checks. No real disks or network."""
from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import efi
import efi_vm


class Media(unittest.TestCase):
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
        valid = b"HOMESTEAD_EFI mapped generic sdb\nHOMESTEAD_EFI passed-recovery\nPower down"
        efi_vm.validate(valid, "generic", "sata", "recovery", None)
        for bad in (valid + valid, valid.replace(b"sdb", b"sda"), valid.replace(b"generic", b"apple-t2-compat"),
                    valid.replace(b"recovery", b"normal"), valid + b"\nHOMESTEAD_EFI reject-corrupt",
                    valid.replace(b"Power down", b"Kernel panic")):
            with self.assertRaises(ValueError):
                efi_vm.validate(bad, "generic", "sata", "recovery", None)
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


if __name__ == "__main__":
    unittest.main()
