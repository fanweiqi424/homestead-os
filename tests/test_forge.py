"""Offline source and target receipt checks. Temporary directories only."""
import hashlib
import http.client
import io
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "native/package/homestead-core"
sys.path.insert(0, str(PACKAGE))
import forge_media as media

GMP = next(p for p in media.RECIPES if p["tool"] == "forge_binomial")


class ForgeMediaTests(unittest.TestCase):
    def test_review_order_cannot_rebind_an_independent_source(self):
        book = json.loads(media.RECIPE.read_bytes())
        known = {p["component"]: media.recipe_bytes(p) for p in media.RECIPES}
        with tempfile.TemporaryDirectory() as tmp, patch.object(media, "RECIPE", Path(tmp) / "book.json"):
            book["recipes"].reverse()
            media.RECIPE.write_text(json.dumps(book))
            self.assertEqual({p["component"]: media.recipe_bytes(p) for p in media.load()}, known)
            for row in book["recipes"]:
                media.RECIPE.write_text(json.dumps(dict(common=book["common"], recipes=[row])))
                self.assertEqual(media.recipe_bytes(media.load()[0]), known[row["component"]])
                row["flags"] = []
                media.RECIPE.write_text(json.dumps(dict(common=book["common"], recipes=[row])))
                with self.assertRaisesRegex(ValueError, "overrides"):
                    media.load()

    def test_exact_dot_oracle_and_domain_are_independent_of_reviewed_answers(self):
        def dot(x, y):
            return media.reference("forge_dot", dict(x=x, y=y))

        self.assertEqual(dot([-32768]*256, [-32768]*256), str(1 << 38))
        self.assertEqual(dot([-32768]*256, [32767]*256), str(-256 * 32768 * 32767))
        self.assertEqual(dot([32767, -32767]*127 + [-1], [32767]*255), "-32767")
        self.assertEqual(dot([-32768]*2, [-1, 1]), "0")
        for x, y in [([], []), ([1], []), ([1]*257, [1]*257), ([False], [1]),
                     ([1], [1.0]), ([-32769], [1]), ([1], [32768])]:
            with self.assertRaises(ValueError):
                dot(x, y)
        for pin in media.RECIPES:
            for i, case in enumerate(pin["cases"]):
                altered = pin["cases"].copy()
                altered[i] = case | {"expected": case["expected"] + "0"}
                with self.subTest(component=pin["component"], case=i), self.assertRaises(ValueError):
                    media.validate([pin | {"cases": altered}])

    def test_independent_reviews_have_isolated_sources_and_approvals(self):
        pins = {p["component"]:p for p in media.RECIPES}
        self.assertIn("gmp-binomial@6.3.0", pins)
        self.assertIn("openblas-dot@0.3.30", pins)
        self.assertEqual(len(pins), len(media.RECIPES))
        for key in ("package", "source", "source_capability", "binary_sha256"):
            self.assertEqual(len({p[key] for p in pins.values()}),len(pins))
        for component, pin in pins.items():
            manifest = media.approval(pin)
            self.assertEqual(manifest["name"]+"@"+manifest["version"], component)
            self.assertEqual(manifest["dependencies"], [pin["source"]])
            self.assertEqual(manifest["capabilities"], [pin["capability"]])
            self.assertEqual(manifest["files"][0]["sha256"],pin["binary_sha256"])
            self.assertEqual(json.loads(media.recipe_bytes(pin)),pin)

    def test_rejects_ambiguous_recipes_unsafe_builds_and_wrong_numerics(self):
        pin = media.RECIPES[0]
        with self.assertRaises(ValueError):
            media.validate([pin,pin])
        for change in (dict(package="../escape"),dict(directory="/tmp"),dict(units=["-fplugin=bad"]),
                       dict(units=["missing.c"]),dict(license_files=["other"]),
                       dict(adapters={"../adapter.c":"1"*64}),dict(benchmark=99),
                       dict(cases=[pin["cases"][0] | {"expected":"-1"}]*6)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                media.validate([pin | change])

    def test_index_is_a_pinned_projection_of_the_existing_catalogue(self):
        data = media.index()
        self.assertEqual(hashlib.sha256(data).hexdigest(), GMP["index_sha256"])
        original = json.loads((ROOT / "docs/knowledge/upstream-catalogue.json").read_bytes())
        rows = json.loads(data)
        self.assertEqual(len(rows), 253)
        self.assertEqual([(r[0], r[1]) for r in rows],
                         [(r["name"], r["url"]) for r in original["entries"]])
        self.assertIn((GMP["project"], GMP["homepage"]), [(r[0], r[1]) for r in rows])
        for pin in media.RECIPES:
            for name, digest in pin["adapters"].items():
                path = PACKAGE / "adapters" / pin["package"] / name
                self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(),digest)

    def test_changed_archive_or_link_refused_before_open(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp).resolve() / GMP["archive"]
            p.write_bytes(b"not the reviewed archive")
            with media.cache_directory(p.parent) as directory:
                with self.assertRaises(ValueError):
                    media.read_archive(directory, GMP)
                target = p.rename(p.with_suffix(".data"))
                p.symlink_to(target)
                with self.assertRaises(ValueError):
                    media.read_archive(directory, GMP)

    def test_cache_miss_is_offline_and_publication_cannot_replace_an_archive(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            cache = root / "gmp"
            cache.mkdir()
            archive = cache / "gmp-6.3.0.tar.xz"
            with self.assertRaisesRegex(ValueError, "not cached"):
                media.acquire(root, GMP)
            self.assertFalse(archive.exists())
            with media.cache_directory(cache) as directory, self.assertRaises(ValueError):
                media.publish(directory, GMP, b"incomplete")
            self.assertEqual(list(cache.iterdir()), [])
            archive.write_bytes(b"existing")
            with self.assertRaises(ValueError):
                media.acquire(root, GMP, allow_download=True)
            self.assertEqual(archive.read_bytes(), b"existing")
            other = root / "other"
            other.mkdir()
            (other / "gmp").symlink_to(cache)
            with self.assertRaises(ValueError):
                media.acquire(other, GMP)

    def test_reviewed_endpoint_is_the_only_accepted_download(self):
        for url in ("http://ftp.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz",
                    "https://ftp.gnu.org@localhost/gnu/gmp/gmp-6.3.0.tar.xz",
                    "https://ftp.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz?query",
                    "file:///tmp/gmp"):
            with self.assertRaises(ValueError):
                media.fetch(GMP | {"download_url":url})

    def test_cache_directory_and_file_must_be_physical_and_regular(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            cache = root / "gmp"
            cache.write_bytes(b"not a directory")
            with self.assertRaisesRegex(ValueError, "cache directory"):
                media.acquire(root, GMP)
            cache.unlink()
            cache.mkdir()
            archive = cache / GMP["archive"]
            for create in (lambda: archive.symlink_to("absent"), lambda: os.mkfifo(archive)):
                create()
                with self.assertRaisesRegex(ValueError, "archive"):
                    media.acquire(root, GMP, allow_download=True)
                archive.unlink()

    def test_bad_or_partial_http_response_is_never_a_download(self):
        # Exercise the real HTTP parser without a network connection.
        size = str(GMP["archive_bytes"])
        for status, headers, budget in [
            (302, ["Location: https://example.invalid/"], 60),
            (200, [], 60), (200, ["Content-Length: 1"], 60),
            (200, ["Content-Length: " + size] * 2, 60),
            (200, ["Content-Length: " + size, "Content-Encoding: gzip"], 60),
            (200, ["Content-Length: " + size, "Transfer-Encoding: chunked"], 60),
            (200, ["Content-Length: " + size], 60),
            (200, ["Content-Length: " + size], -1),
        ]:
            reader, writer = socket.socketpair()
            with self.subTest(status=status, headers=headers), reader, writer:
                lines = [f"HTTP/1.1 {status} result", *headers, "", "truncated"]
                writer.sendall("\r\n".join(lines).encode())
                writer.shutdown(socket.SHUT_WR)
                with http.client.HTTPResponse(reader) as response:
                    response.begin()
                    with self.assertRaises(ValueError):
                        media.read_response(response, time.monotonic() + budget, int(size))

    def test_owner_opt_in_is_scoped_to_core_acquisition(self):
        for args in (["build", "--allow-download"], ["sdk", "--allow-download"],
                     ["forge-source", "--allow-download"], ["forge-source", "--component", "unknown@1.0.0"],
                     ["build", "--component", GMP["component"]],
                     ["forge-source", "--profile", "engineering", "--allow-download"]):
            result = subprocess.run([sys.executable, ROOT / "scripts/homestead.py", *args],
                                    capture_output=True, timeout=5)
            self.assertEqual(result.returncode, 2)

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
        result = media.approval(GMP)
        self.assertEqual(result["dependencies"], [GMP["source"]])
        self.assertEqual(result["capabilities"], ["math.binomial"])
        self.assertEqual(result["kind"], "tool")
        self.assertEqual(len(result["files"]), 1)
        self.assertEqual(result["files"][0]["sha256"], GMP["binary_sha256"])
        self.assertEqual(result["files"][0]["path"], "bin/gmp-binomial")
        self.assertEqual(result["abi"], "x86_64-linux-gnu")
