"""No network or third-party code is needed to check project knowledge."""
import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import knowledge


class KnowledgeTests(unittest.TestCase):
    def test_immutable_versions_and_offline_hash_recheck(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "skills-doc.blob"
            path.write_bytes(b"data")
            entry = {"url":"https://github.com/mattpocock/skills","revision":"1"*40,
                     "files":{"doc":hashlib.sha256(b"data").hexdigest()}}
            knowledge.source("skills", entry, root)
            for bad in (dict(revision="main"),dict(url="https://example.com/mattpocock/skills"),
                        dict(files={"../doc":"a"*64}),dict(files={}),dict(files={"doc":"0"*64})):
                with self.assertRaises(ValueError):
                    knowledge.source("skills", {**entry, **bad}, root)
            path.unlink()
            path.symlink_to("not-here")
            with self.assertRaises(ValueError):
                knowledge.source("skills",entry,root)

    def test_local_reference_must_resolve_inside_project(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            folder = root / "kb"
            folder.mkdir()
            index = folder / "index.md"
            index.write_text("test")
            (root / "code.rs").touch()
            knowledge.link(root,index,"../code.rs")
            for ref in ("missing.md","../../outside","file:///tmp/test","/etc/passwd"):
                with self.assertRaises(ValueError):
                    knowledge.link(root,index,ref)

    def test_knowledge_and_skill_resolve_in_current_checkout(self):
        knowledge.check()

    def test_revision_alone_cannot_authorize_a_different_link(self):
        original = Path.read_text
        for old, new in [("https://github.com/garrytan/gstack/", "https://example.invalid/"),
                         ("/review/checklist.md)", "/unreviewed.md)"),
                         ("gist.github.com/karpathy/", "gist.github.com/another/")]:
            def edit(path):
                data = original(path)
                return data.replace(old,new) if path.name == "sources.md" else data
            with patch.object(Path,"read_text",edit),self.assertRaises(ValueError):
                knowledge.check()

if __name__ == "__main__":
    unittest.main()
