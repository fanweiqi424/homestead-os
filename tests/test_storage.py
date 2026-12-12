"""Linux fixture tests for bounded space, shared content and generation retention."""
from test_core import CoreFixture

MIB = 1 << 20


class StorageTests(CoreFixture):
    def setUp(self):
        super().setUp()
        self.boot = self.call("first-boot")["generation"]
        self.current = self.state / "current"
        self.previous = self.state / "previous"
        self.generations = self.state / "generations"

    def test_reuses_verified_payloads_without_sharing_modes_or_external_files(self):
        data = b"A" * (4*MIB)
        media = self.root / "usb"
        self.add("large", payload={"share/one":data, "lib/one":data, "bin/one":data}, directory=media,
                 settings={"level":["one","two"]})
        source = next((media / "objects").iterdir())
        imported = self.call("import", str(media))
        cache = self.state / "catalogue" / imported["catalogue"] / "objects" / source.name
        self.call("install", "large")
        first = self.current / "tree/share/one"
        mode = self.current / "tree/bin/one"
        first_inode = first.stat().st_ino
        self.assertTrue(first.samefile(self.current / "tree/lib/one"))
        self.assertFalse(first.samefile(mode))
        self.assertEqual(mode.stat().st_mode & 0o777, 0o555)
        self.assertEqual(first.stat().st_mode & 0o777, 0o444)
        self.assertFalse(cache.samefile(source))
        self.assertFalse(cache.samefile(first))
        before = self.call("history")["storage"]["bytes"]
        # Enough room for generation metadata only, not another 4 MiB file.
        (self.root / "available-bytes").write_text(str(65*MIB))
        self.call("config", "large", "level", "two")
        self.assertEqual(first.stat().st_ino, first_inode)
        self.assertTrue(first.samefile(self.previous / "tree/share/one"))
        self.assertTrue(mode.samefile(self.previous / "tree/bin/one"))
        self.assertLess(self.call("history")["storage"]["bytes"] - before, MIB)
        self.call("rollback")
        self.assertEqual(self.call("config","large")["configuration"]["level"], "one")

    def test_shared_imports_are_pinned_and_revalidated(self):
        sources = []
        for name in ["alpha", "beta"]:
            media = self.root / name
            self.add(name, payload={"share/" + name:b"common"}, directory=media)
            result = self.call("import", str(media))
            sources.append(next((self.state / "catalogue" / result["catalogue"] / "objects").iterdir()))
        self.assertTrue(sources[0].samefile(sources[1]))
        source = next((media / "objects").iterdir())
        source.chmod(0o644)
        source.write_bytes(b"edited")
        self.call("import",str(media),error="payload_hash")
        self.call("install","alpha","beta")
        self.assertTrue((self.current/"tree/share/alpha").samefile(self.current/"tree/share/beta"))
        self.assertEqual(self.call("verify")["packages"],2)

    def test_corrupt_anchor_or_mode_is_rejected_before_publication(self):
        self.add("foo", payload={"lib/data":b"content"})
        self.call("install","foo")
        self.call("remove","foo")
        prior = self.current.readlink()
        anchor = next((self.state / "objects").glob("*.data"))
        anchor.chmod(0o666)
        self.call("install","foo",error="payload_metadata")
        anchor.write_bytes(b"changed")
        anchor.chmod(0o444)
        self.call("install","foo",error="payload_hash")
        self.assertEqual(self.current.readlink(),prior)
        self.assertFalse((self.generations / ".preparing").exists())

    def test_shared_damage_uses_independent_cache_and_pinned_previous_config(self):
        source = self.root / "offline"
        self.add("shared", payload={"lib/data":b"correct"}, settings={"mode":["one","two"]}, directory=source)
        self.call("import", str(source))
        self.call("install","shared")
        self.call("config","shared","mode","two")
        file = self.current / "tree/lib/data"
        self.assertTrue(file.samefile(self.previous / "tree/lib/data"))
        file.chmod(0o644)
        file.write_bytes(b"damaged")
        file.chmod(0o444)
        self.call("verify",error="payload_hash")
        self.assertEqual(self.call("first-boot")["recovered"],"verified_cache")
        self.assertEqual(file.read_bytes(),b"correct")
        self.assertEqual(self.call("config","shared")["configuration"]["mode"],"one")
        self.call("verify")

    def test_damaged_cache_never_repairs_a_corrupt_inode_with_unverified_bytes(self):
        self.add("shared",payload={"lib/data":b"valid"},settings={"mode":["one","two"]})
        self.call("install","shared")
        self.call("config","shared","mode","two")
        for file in (self.current/"tree/lib/data",next((self.cat/"objects").iterdir())):
            file.chmod(0o644)
            file.write_bytes(b"edited")
            file.chmod(0o444)
        self.call("first-boot")
        self.assertEqual(self.call("verify")["plan"]["order"],[])

    def test_low_bytes_low_inodes_and_sparse_over_quota_do_not_change_pointers(self):
        self.add("base")
        self.call("install","base")
        pair = (self.current.readlink(), self.previous.readlink())
        self.add("tool", payload={"bin/tool":b"X" * (2*MIB)})
        self.add("more", payload={"share/test":b"X" * (2*MIB)}, directory=self.root/"media")
        for key, value, code in [("available-bytes",65*MIB,"insufficient_space"),
                                 ("available-inodes",1025,"insufficient_inodes")]:
            marker = self.root / key
            marker.write_text(str(value))
            self.call("install","tool",error=code)
            self.call("import",str(self.root/"media"),error=code)
            self.assertFalse((self.generations / ".preparing").exists())
            self.assertFalse((self.state / "catalogue/.preparing").exists())
            marker.unlink()
        scratch=self.state/"unrelated"
        with scratch.open("wb") as f:
            f.truncate(2560*MIB)
        self.call("install","tool",error="store_limit")
        self.assertTrue(scratch.exists())
        self.assertEqual((self.current.readlink(), self.previous.readlink()),pair)
        # Emergency recovery can use the reserve.
        (self.root/"available-bytes").write_text(str(MIB))
        self.call("recover","safe")
        self.assertFalse(self.call("verify")["plan"]["order"])

    def test_retention_protects_previous_after_selecting_old_generation(self):
        self.add("policy", settings={"mode":["auto","manual"]}, payload={"share/p":b"keep"})
        first=self.call("install","policy")["generation"]
        for i in range(5):
            self.call("config","policy","mode","manual" if not i%2 else "auto")
        self.call("recover",first)
        self.call("config","policy","mode","manual")
        self.assertEqual(self.previous.readlink().name,first)
        self.assertEqual(self.call("rollback")["generation"],first)
        protected = self.state / "unmanaged"
        protected.mkdir()
        (protected/"keep").write_text("keep")
        symlink = self.generations / "1111111111111111111"
        symlink.symlink_to(protected)
        for i in range(20):
            self.call("config","policy","mode","manual" if not i%2 else "auto")
        history = self.call("history")
        self.assertIn(self.boot,history["generations"])
        self.assertIn(history["current"],history["generations"])
        self.assertIn(history["previous"],history["generations"])
        self.assertLessEqual(len([p for p in self.generations.iterdir() if not p.is_symlink()]),
                             history["storage"]["generation_limit"])
        self.assertEqual((protected/"keep").read_text(),"keep")
        self.assertTrue(symlink.is_symlink())
        self.call("rollback")
        self.call("verify")

    def test_unreferenced_anchors_and_stale_data_are_collected(self):
        self.add("temporary",payload={"share/drop":b"drop"})
        self.add("policy",settings={"mode":["a","b"]})
        self.call("install","temporary","policy")
        self.call("remove","temporary")
        self.assertTrue(list((self.state/"objects").glob("*.data")))
        for i in range(10):
            self.call("config","policy","mode","a" if i%2 else "b")
        self.assertFalse(list((self.state/"objects").glob("*.data")))
        self.call("verify")

    def test_audit_rotation_stays_bounded(self):
        journal=self.state/"audit.jsonl"
        for i in range(2):
            with journal.open("ab") as file:
                file.truncate(MIB)
            self.call("recover","safe")
            self.assertLess(journal.stat().st_size,4096)
            self.assertEqual((self.state/"audit.jsonl.1").stat().st_size,MIB)
        self.assertEqual(len(list(self.state.glob("audit.jsonl*"))),2)
