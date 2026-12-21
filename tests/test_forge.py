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
            p = Path(tmp).resolve() / media.ARCHIVE
            p.write_bytes(b"not the reviewed archive")
            with media.cache_directory(p.parent) as directory:
                with self.assertRaises(ValueError):
                    media.read_archive(directory)
                target = p.rename(p.with_suffix(".data"))
                p.symlink_to(target)
                with self.assertRaises(ValueError):
                    media.read_archive(directory)

    def test_cache_miss_is_offline_and_publication_cannot_replace_an_archive(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            cache = root / "gmp"
            cache.mkdir()
            archive = cache / "gmp-6.3.0.tar.xz"
            with self.assertRaisesRegex(ValueError, "not cached"):
                media.acquire(root)
            self.assertFalse(archive.exists())
            with media.cache_directory(cache) as directory, self.assertRaises(ValueError):
                media.publish(directory, b"incomplete")
            self.assertEqual(list(cache.iterdir()), [])
            archive.write_bytes(b"existing")
            with self.assertRaises(ValueError):
                media.acquire(root, allow_download=True)
            self.assertEqual(archive.read_bytes(), b"existing")
            other = root / "other"
            other.mkdir()
            (other / "gmp").symlink_to(cache)
            with self.assertRaises(ValueError):
                media.acquire(other)

    def test_reviewed_endpoint_is_the_only_accepted_download(self):
        for url in ("http://ftp.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz",
                    "https://ftp.gnu.org@localhost/gnu/gmp/gmp-6.3.0.tar.xz",
                    "https://ftp.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz?query",
                    "file:///tmp/gmp"):
            with self.assertRaises(ValueError):
                media.fetch(url)

    def test_cache_directory_and_file_must_be_physical_and_regular(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            cache = root / "gmp"
            cache.write_bytes(b"not a directory")
            with self.assertRaisesRegex(ValueError, "cache directory"):
                media.acquire(root)
            cache.unlink()
            cache.mkdir()
            archive = cache / media.ARCHIVE
            for create in (lambda: archive.symlink_to("absent"), lambda: os.mkfifo(archive)):
                create()
                with self.assertRaisesRegex(ValueError, "archive"):
                    media.acquire(root, allow_download=True)
                archive.unlink()

    def test_bad_or_partial_http_response_is_never_a_download(self):
        # Exercise the real HTTP parser without a network connection.
        size = str(media.PIN["archive_bytes"])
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
                        media.read_response(response, time.monotonic() + budget)

    def test_owner_opt_in_is_scoped_to_core_acquisition(self):
        for args in (["build", "--allow-download"], ["sdk", "--allow-download"],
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
        result = media.approval()
        self.assertEqual(result["dependencies"], [media.PIN["source"]])
        self.assertEqual(result["capabilities"], ["math.binomial"])
        self.assertEqual(result["kind"], "tool")
        self.assertEqual(len(result["files"]), 1)
        self.assertEqual(result["files"][0]["sha256"], media.PIN["binary_sha256"])
        self.assertEqual(result["files"][0]["path"], "bin/gmp-binomial")
        self.assertEqual(result["abi"], "x86_64-linux-gnu")
