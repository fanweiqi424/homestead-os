"""Build-side release trust tests use only temporary keys and synthetic files."""
import hashlib
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

PACKAGE = Path(__file__).resolve().parent.parent / "native/package/homestead-core"
sys.path.insert(0, str(PACKAGE))
import assemble
import trust


@unittest.skipUnless(shutil.which("openssl"), "OpenSSL is available in the builder")
class BuildReleaseTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.keys = self.root / "trust"
        self.release = self.root / "bin"
        self.release.mkdir()
        (self.release / "homestead-check").write_bytes(b"disposable acceptance payload")
        trust.initialize(self.keys)

    def assemble(self, name):
        target = self.root / name
        build = self.root / ("build-" + name)
        build.mkdir()
        # A minimal image must have no build-time dependency on the SDK tools.
        with patch.dict(sys.modules, {"sdk":None, "cmake_local":None}):
            assemble.assemble(target, build, self.release, self.keys)
        base = target / "usr/share/homestead"
        self.assertFalse(list(target.rglob("*.key")))
        self.assertFalse(list(target.rglob("*fixture*")))
        self.assertFalse(list(build.rglob("*.ext2")))
        self.assertFalse(list(target.rglob("mini-gmp.c")))
        self.assertFalse(list(target.rglob("gmp-binomial")))
        self.assertTrue((base / "forge/manifests/gmp-binomial@6.3.0.sig").is_file())
        self.assertFalse((base / "catalogue/manifests/gmp-binomial@6.3.0.sig").exists())
        return base

    @staticmethod
    def catalogue(base):
        folder = base / "catalogue"
        return {p.relative_to(folder):hashlib.sha256(p.read_bytes()).digest()
                for p in folder.rglob("*") if p.is_file()}

    def test_repeat_build_preserves_signed_catalogue_and_rollover_verifies_old_release(self):
        first = self.assemble("first")
        again = self.assemble("again")
        self.assertEqual(self.catalogue(first), self.catalogue(again))
        old = (first / "release.pub").read_bytes()
        self.assertEqual((again / "release.pub").read_bytes(), old)
        current = trust.summary(self.keys)
        self.assertEqual(current["active"], trust.identity(old))
        self.assertEqual(current["accepted"], [current["active"]])
        trust.rollover(self.keys, current["active"])
        rotated = self.assemble("rotated")
        self.assertNotEqual((rotated / "release.pub").read_bytes(), old)
        self.assertEqual((rotated / "release-history.pub").read_bytes(), old)
        verifier = self.root / "verifier.der"
        verifier.write_bytes(bytes.fromhex("302a300506032b6570032100") +
                             (rotated / "release-history.pub").read_bytes())
        for manifest in (first / "catalogue/manifests").glob("*.json"):
            subprocess.run(["openssl","pkeyutl","-verify","-rawin","-pubin","-keyform","DER",
                            "-inkey",verifier,"-sigfile",manifest.with_suffix(".sig"),"-in",manifest],
                           check=True,capture_output=True)
        with self.assertRaises(ValueError):
            trust.initialize(self.keys)

    def test_missing_key_prevents_new_image_and_preserves_prior_catalogue(self):
        first = self.assemble("first")
        prior = self.catalogue(first)
        key, _ = trust.load(self.keys)
        key.unlink()
        with self.assertRaises(FileNotFoundError):
            self.assemble("missing")
        self.assertEqual(self.catalogue(first), prior)
        self.assertFalse(key.exists())
