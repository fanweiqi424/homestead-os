"""Offline source and target receipt checks. Temporary directories only."""
import hashlib
import io
import json
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "native/package/homestead-core"
sys.path.insert(0, str(PACKAGE))
import forge_media as media


class ForgeMediaTests(unittest.TestCase):
    def test_index_is_a_pinned_projection_of_the_existing_catalogue(self):
        data = media.index()
        self.assertEqual(hashlib.sha256(data).hexdigest(), media.PIN["index_sha256"])
        original = json.loads((ROOT / "docs/knowledge/upstream-catalogue.json").read_bytes())
        rows = json.loads(data)
        self.assertEqual(len(rows), 253)
        self.assertEqual([(r[0], r[1]) for r in rows],
                         [(r["name"], r["url"]) for r in original["entries"]])
        self.assertIn((media.PIN["project"], media.PIN["homepage"]), [(r[0], r[1]) for r in rows])
        self.assertEqual(hashlib.sha256((PACKAGE / "binomial.c").read_bytes()).hexdigest(),
                         media.PIN["adapter_sha256"])

    def test_changed_archive_or_link_refused_before_open(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "gmp.tar.xz"
            p.write_bytes(b"not the reviewed archive")
            link = p.with_suffix(".link")
            link.symlink_to(p)
            for f in p, link:
                with self.assertRaises(ValueError):
                    media.read_archive(f)

    def test_required_members_are_unique_regular_and_pinned(self):
        content = b"reviewed license"
        pins = {"COPYING": hashlib.sha256(content).hexdigest()}
        def check(members):
            data = io.BytesIO()
            with tarfile.open(fileobj=data, mode="w") as tar:
                for name, kind, raw in members:
                    entry = tarfile.TarInfo(name)
                    entry.type = kind
                    entry.size = len(raw)
                    tar.addfile(entry, io.BytesIO(raw))
            return media.members(data.getvalue(), "gmp", pins)
        good = ("gmp/COPYING", tarfile.REGTYPE, content)
        self.assertEqual(check([good]), {"COPYING":content})
        for bad in ([], [good,good], [("gmp/COPYING",tarfile.REGTYPE,b"modified")],
                    [("gmp/COPYING", tarfile.SYMTYPE,b"")],
                    [("gmp/../COPYING",tarfile.REGTYPE,content)]):
            with self.assertRaises(ValueError):
                check(bad)

    def test_output_approval_is_minimal(self):
        result = media.approval()
        self.assertEqual(result["dependencies"], [media.PIN["source"]])
        self.assertEqual(result["capabilities"], ["math.binomial"])
        self.assertEqual(result["kind"], "tool")
        self.assertEqual(len(result["files"]), 1)
        self.assertEqual(result["files"][0]["sha256"], media.PIN["binary_sha256"])
        self.assertEqual(result["files"][0]["path"], "bin/gmp-binomial")
        self.assertEqual(result["abi"], "x86_64-linux-gnu")
