"""Build gates for portable, preselected hardware editions."""
import json
from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT / name) for name in ("scripts", "efi")]
import efi
import image
import sources


class Editions(unittest.TestCase):
    def test_serial_login_cannot_hang_up_qa_at_start(self):
        unit = (sources.HERE / "qa.service").read_text()
        guest = (sources.HERE / "qa").read_text()
        self.assertNotIn("StandardOutput=tty", unit)
        self.assertLess(guest.index("sleep 5"), guest.index("exec >/dev/ttyS0"))
        self.assertIn("serial-getty@ttyS0.service", guest)
        self.assertIn("FailureAction=poweroff", unit)

    def test_profile_inputs_and_kernel(self):
        self.assertEqual(efi.PROFILES, ("generic", "apple-t2-compat", "lupercal"))
        generic = efi.inputs(False)
        self.assertFalse(any("apple-t2-compat/" in f or "lupercal" in f for f in generic))
        self.assertEqual(set(efi.inputs(False, True)) - set(generic), {"lupercal.json"})
        self.assertEqual(image.kernel_profile("lupercal"), "generic")
        self.assertEqual(image.kernel_profile("apple-t2-compat"), "apple-t2-compat")
        self.assertIn("1.1.0", efi.PACKAGE)
        self.assertEqual(efi.PACKAGE, "apple-t2-compat-" + (sources.APPLE / "version").read_text().strip() + ".tar")

    def test_hardware_contract_rejects_missing_features(self):
        for profile, source in (("lupercal", sources.HERE / "lupercal.json"),
                                ("apple-t2-compat", sources.APPLE / "hardware.json")):
            requirements = json.loads(source.read_bytes())
            with tempfile.TemporaryDirectory() as name:
                cfg = Path(name) / ".config"
                flags = "".join("CONFIG_" + f + "=y\n" for f in requirements["requires"])
                cfg.write_text(flags + "CONFIG_NR_CPUS=256\n")
                self.assertEqual(image.hardware_contract(profile, cfg), requirements)
                for data in (flags + "CONFIG_NR_CPUS=8\n", flags.split("\n", 1)[1] + "CONFIG_NR_CPUS=256\n"):
                    cfg.write_text(data)
                    with self.assertRaisesRegex(ValueError, "hardware contract"):
                        image.hardware_contract(profile, cfg)
        self.assertEqual(requirements["platform"], "MacBookPro16,1")

    def test_boot_guards(self):
        self.assertNotIn("march=native", (ROOT / "efi/kernel.sh").read_text())
        self.assertEqual(len(sources.pins("services")), 5)
        self.assertFalse(any("brcm" in path for path in sources.pins("firmware")))

    def test_vm_isolation(self):
        from efi_vm import command
        def args(name, mode):
            return command(Path("/fw"), Path("/tmp/vm"), "hvf", "usb", Path("/disk.img"), "raw", name, mode)
        mac = args("apple-t2-compat", "diagnostic")
        self.assertIn("restrict=on", mac[mac.index("-nic")+1])
        self.assertIn("name=opt/homestead/lan,string=isolated", mac)
        for profile in efi.PROFILES:
            for mode in ("normal", "recovery", "vm"):
                cmd = args(profile, mode)
                self.assertEqual(cmd[cmd.index("-nic")+1], "none")
                self.assertEqual(cmd.count("-numa"), 2 if profile == "lupercal" else 0)
        self.assertIn("LOCK_NETWORK homestead.profile=offline-vm", (sources.HERE / "grub.cfg").read_text())
        self.assertIn("LOCK_NETWORK homestead.profile=efi homestead.recovery", (sources.HERE / "grub.cfg").read_text())

    def test_edition_evidence_cannot_be_downgraded(self):
        from efi_vm import validate
        sample = (b"HOMESTEAD_EFI mapped apple-t2-compat sdb\n"
                  b"HOMESTEAD_METRICS 10 20 3\nHOMESTEAD_SETTINGS preview-import-timezone-rollback\n"
                  b"HOMESTEAD_LINK e1000e-dhcp-offline\n"
                  b"HOMESTEAD_MODULES bce-hid-trackpad-amd-intel-wifi-bluetooth\n"
                  b"HOMESTEAD_SERVICES bluez-dbus-supplicant-alsa\n"
                  b"HOMESTEAD_TARGET multi-user-zero-failed\nHOMESTEAD_EFI passed-diagnostic\n"
                  b"HOMESTEAD_DETACHED verity\nPower down")
        args = ("apple-t2-compat", "sata", "diagnostic", None)
        self.assertEqual(validate(sample, *args)["idle_used_kib"], 20)
        for event in (b"SETTINGS", b"LINK", b"MODULES", b"SERVICES"):
            with self.assertRaises(ValueError):
                validate(sample.replace(event, b"skipped"), *args)
        with self.assertRaises(ValueError):
            validate(sample.replace(b"apple-t2-compat", b"lupercal"), "lupercal", *args[1:])
        # The VM-only login and vault complete before the final topology check.
        vm = (sample.split(b"HOMESTEAD_LINK")[0].replace(b"apple-t2-compat sdb", b"lupercal nvme0n1")
              + b"HOMESTEAD_LOGIN denied-then-accepted\n"
              b"HOMESTEAD_VAULT provision-broker-forge-lock-unlock-lock\n"
              b"HOMESTEAD_NUMA two-sockets-two-nodes\nHOMESTEAD_TARGET"
              + sample.split(b"HOMESTEAD_TARGET")[1].replace(b"diagnostic", b"vm"))
        self.assertEqual(validate(vm, "lupercal", "nvme", "vm", None)["multi_user_us"], 10)
