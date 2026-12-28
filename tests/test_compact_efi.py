"""Packed-media checks require no block devices, privileges or live images."""
import hashlib
import io
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT / name) for name in ("scripts", "efi")]
import efi
import image

UNIT = 256 * 1024


class Packed(unittest.TestCase):
    def test_lossless_and_tamper(self):
        source = b"a" * UNIT + bytes(UNIT * 3) + b"b" * UNIT + b"c" * UNIT
        with tempfile.TemporaryDirectory() as tmp:
            original, packed = Path(tmp)/"original", Path(tmp)/"data"
            original.write_bytes(source)
            layout = image.pack_root(original, packed, hashlib.sha256(source).hexdigest())
            self.assertEqual(layout["runs_256k"], [1,-3,2])
            self.assertEqual(packed.stat().st_size, 3 * UNIT)
            with packed.open("rb") as stream:
                efi.check_expansion(stream, layout)
            for data in (packed.read_bytes()[:-1], b"x" + packed.read_bytes()[1:]):
                with self.assertRaises(ValueError):
                    efi.check_expansion(io.BytesIO(data), layout)
            with self.assertRaises(ValueError):
                image.pack_root(original, Path(tmp)/"bad", "0"*64)

    def test_geometry_and_init(self):
        layout = {"runs_256k":[1,-16381,2],"bytes":3*UNIT}
        manifest = {"packed_core":layout, "verity":{"data_blocks":1048576}}
        self.assertEqual(efi.root_bytes(manifest), 3*UNIT)
        self.assertEqual(efi.root_bytes({}), 4096*efi.MIB)
        table = image.root_table(layout)
        self.assertEqual(table.splitlines(), ["0 512 linear $data 0","512 8387072 zero",
                                              "8387584 1024 linear $data 512"])
        shell = image.render("init", {"ROOT_TABLE":table, "PACKED_SECTORS":1536})
        subprocess.run(["sh","-n"],input=shell,text=True,check=True)
        self.assertIn('map hs-packed "'+table+'"',shell)
        self.assertIn('map hs-verified 0 SECTOR_COUNT verity 1 "$mapped"',shell)
        for runs in ([1,-16380,2], [1,-16381,1,1], [1,0,-16381,2], [-16381,3],
                     [True,-16381,2], [1,-16380,3]):
            layout["runs_256k"] = runs
            with self.assertRaises(ValueError):
                efi.root_bytes(manifest)

    def test_strict_boot_gate(self):
        import efi_vm
        import contextlib
        self.assertEqual(len(list(efi_vm.trials(True))), 15)
        sample = dict(profile="lupercal", bus="usb", mode="normal", fault=None, multi_user_us=999999)
        with contextlib.redirect_stdout(io.StringIO()):
            efi_vm.check_budget([sample]*3, ["lupercal"])
            for bad in ([sample]*2, [sample, sample, dict(sample, multi_user_us=1000000)],
                        [sample, sample, dict(sample, fault="DATA")]):
                with self.assertRaises(ValueError):
                    efi_vm.check_budget(bad, ["lupercal"])
