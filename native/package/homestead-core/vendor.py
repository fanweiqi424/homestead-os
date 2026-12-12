"""Extract only locked Rust library sources from the pinned offline Buildroot cache."""
import hashlib
from pathlib import Path, PurePosixPath
import sys
import tarfile
import tempfile

ARCHIVE = "ripgrep-14.1.1-cargo2.tar.gz"
SHA256 = "64e79c29ca21c9faf699f7241919f05bba89e5732ca5ec6d506fb4ddd1245d9e"
LIBRARIES = set("serde_json serde serde_derive quote unicode-ident proc-macro2 itoa ryu memchr libc syn".split())


def vendor(cache, project):
    with (cache / "ripgrep" / ARCHIVE).open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != SHA256:
            raise ValueError("Offline library source archive does not match Buildroot pin")
        source.seek(0)
        with tempfile.TemporaryDirectory(dir=project) as tmp, tarfile.open(fileobj=source) as archive:
            for item in archive:
                path = PurePosixPath(item.name)
                parts = path.parts
                if len(parts) < 4 or parts[:2] != ("ripgrep-14.1.1", "VENDOR") or parts[2] not in LIBRARIES:
                    continue
                if item.isdir():
                    continue
                if ".." in parts or not item.isfile():
                    raise ValueError("Invalid vendored library file")
                target = Path(tmp).joinpath(*parts[2:])
                target.parent.mkdir(parents=True, exist_ok=True)
                with target.open("xb") as output:
                    output.write(archive.extractfile(item).read())
            if not all((Path(tmp) / lib / ".cargo-checksum.json").is_file() for lib in LIBRARIES):
                raise ValueError("Incomplete vendored libraries")
            (project / "vendor").mkdir(exist_ok=True)
            if not any((project / "vendor").iterdir()):
                Path(tmp).replace(project / "vendor")
    config = project / ".cargo"
    config.mkdir(exist_ok=True)
    (config / "config.toml").write_text(
        '[net]\noffline = true\n[source.crates-io]\nreplace-with = "locked"\n'
        '[source.locked]\ndirectory = "vendor"\n')


if __name__ == "__main__":
    vendor(Path(sys.argv[1]), Path(sys.argv[2]))
