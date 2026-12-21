"""Sign a base catalogue during the offline build. Keep integration payloads out of target."""
from pathlib import Path
import os
import shutil
import sys
import tempfile

from bundle import package
from forge_media import install_metadata
import trust


def assemble(target, build, release, trust_dir):
    base = target / "usr/share/homestead"
    base.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=build) as scratch:
        key, keys = trust.load(trust_dir)
        (base / "release.pub").write_bytes(keys[key.stem])
        (base / "release-history.pub").write_bytes(b"".join(keys[k] for k in sorted(keys) if k != key.stem))
        catalogue = base / "catalogue"
        for generated in (catalogue, base / "forge"):
            if generated.exists():
                # Only project-generated build outputs, never owner state.
                if generated.is_symlink() or not (base / ".generated").is_file():
                    raise ValueError("Unrecognized installed catalogue")
                shutil.rmtree(generated)
        (base / ".generated").write_text("homestead-core-v1\n")
        install_metadata(base / "forge", key)
        pci = ["1af4:1001", "1af4:1042"]
        package(catalogue, key, dict(name="virtio-storage", kind="driver", pci_ids=pci,
                kernel="6.12.27-homestead", modules=["virtio_pci", "virtio_blk"],
                capabilities=["storage.virtio"]), [])
        package(catalogue, key, dict(name="virtio-guest", kind="profile", pci_ids=pci,
                dependencies=["virtio-storage@1.0.0"], capabilities=["profile.virtio"]), [])
        # The following synthetic components exist solely in disposable QA images.
        qa = build / "qa"
        if qa.exists():
            shutil.rmtree(qa)
        package(qa, key, dict(name="fixture-library", kind="library", capabilities=["test.library"]), [])
        for version in ("1.0.0", "2.0.0"):
            payload = Path(scratch) / "version"
            payload.write_text(version)
            package(qa, key, dict(name="fixture-data", version=version, capabilities=["test.data"],
                    dependencies=["fixture-library@1.0.0"]), [("share/version", payload, False)])
        package(qa, key, dict(name="fixture-service", kind="service", capabilities=["test.service"],
                settings={"mode": ["manual", "verify"]}, dependencies=["fixture-library@1.0.0"]),
                [("services/fixture-service", release / "homestead-check", True)])
        # Type=exec must report a real activation failure after the first
        # managed unit started. The interpreter deliberately does not exist.
        failing = Path(scratch) / "invalid-interpreter"
        failing.write_bytes(b"#!/nonexistent/homestead-qa-interpreter\n")
        package(qa, key, dict(name="fixture-zfail", kind="service", capabilities=["test.failure"]),
                [("services/fixture-zfail", failing, True)])


if __name__ == "__main__":
    os.umask(0o022)
    assemble(*map(Path, sys.argv[1:]))
