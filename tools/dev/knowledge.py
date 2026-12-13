"""Offline consistency check. Never fetch or execute upstream files."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[2]
KB = ROOT / "docs/knowledge"
SKILL = ROOT / ".agents/skills/homestead-development/SKILL.md"
SOURCES = {
    "gstack": "https://github.com/garrytan/gstack",
    "pstack": "https://github.com/cursor/plugins",
    "skills": "https://github.com/mattpocock/skills",
    "wiki": "https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f",
    "rtk": "https://github.com/rtk-ai/rtk",
    "caveman": "https://github.com/JuliusBrussee/caveman",
}
HISTORY = "https://github.com/fanweiqi424/homestead-os/commit/"


def source(name, entry, cache=None):
    if (name not in SOURCES or set(entry) != {"url","revision","files"} or entry["url"] != SOURCES[name]
            or not re.fullmatch("[0-9a-f]{40}",entry["revision"]) or not entry["files"]):
        raise ValueError(f"Unpinned source {name}")
    for file, expected in entry["files"].items():
        if (not re.fullmatch(r"[a-zA-Z0-9_@./-]+",file) or ".." in file or Path(file).is_absolute()
                or Path(file).as_posix() != file or not re.fullmatch("[0-9a-f]{64}",expected)):
            raise ValueError(f"Invalid review record {name}")
        if cache is not None:
            path = cache / (name + "-" + file.replace("/","~") + ".blob")
            if (path.is_symlink() or not path.is_file() or path.stat().st_size > 400000
                    or hashlib.sha256(path.read_bytes()).hexdigest() != expected):
                raise ValueError(f"Missing or changed review input {name}/{file}")


def link(root, page, target):
    if target.startswith(HISTORY):
        revision = target[len(HISTORY):]
        if not re.fullmatch("[a-f0-9]{40}",revision):
            raise ValueError("History links require full commits")
        subprocess.run(["git","cat-file","-e",revision + "^{commit}"],cwd=root,check=True)
    elif not target.startswith("https://"):
        path = (page.parent / target).resolve()
        if Path(target).is_absolute() or not path.is_relative_to(root.resolve()) or not path.is_file():
            raise ValueError(f"Broken local link in {page.name} to {target}")


def check(cache=None):
    records = json.loads((KB / "upstream.lock.json").read_text())
    if set(records) != set(SOURCES):
        raise ValueError("Unexpected set of upstreams")
    citations = set(re.findall(r"\]\((https://[^)]+)\)",(KB / "sources.md").read_text()))
    for name, record in records.items():
        source(name,record,cache)
        url, revision = record["url"], record["revision"]
        allowed = ({f"{url}/{revision}"} if name == "wiki" else
                   {f"{url}/blob/{revision}/{path}" for path in record["files"]})
        if not citations.intersection(allowed):
            raise ValueError(f"Missing pinned citation for {name}")
        citations -= allowed
    if citations:
        raise ValueError("Unexpected unreviewed citation")
    pages = sorted(KB.glob("*.md"))
    index = (KB / "index.md").read_text()
    for page in [*pages, SKILL]:
        if page.parent == KB and page.name != "index.md" and f"]({page.name})" not in index:
            raise ValueError(f"Unindexed knowledge page {page.name}")
        for target in re.findall(r"\]\(([^)]+)\)",page.read_text()):
            link(ROOT,page,target)
    return len(records), sum(len(v["files"]) for v in records.values()), len(pages)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache",type=Path,help="Optionally rehash an existing review cache")
    args = parser.parse_args()
    n, files, pages = check(args.cache)
    print(f"{pages} pages and skill linked, {n} upstreams and {files} files pinned"
          + (", cached hashes verified" if args.cache else ""))
