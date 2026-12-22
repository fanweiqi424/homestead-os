"""Run inside the non-root builder in a private, temporary source tree."""
import io
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile


def main():
    if os.getuid() == 0:
        raise ValueError("Use the builder account")
    output = Path(sys.argv[1]) / "output"
    host = output / "host"
    os.environ.update(PATH=f"{host}/bin:" + os.environ["PATH"], HOMESTEAD_NATIVE_REQUIRED="1")
    if sys.argv[2] == "fmt":
        formatter = output / "build/host-rust-bin-1.82.0/rustfmt-preview/bin/rustfmt"
        subprocess.run([formatter, "--edition", "2021", "--config", "skip_children=true"],
                       env=dict(os.environ, LD_LIBRARY_PATH=str(host / "lib")), check=True)
        return
    with tempfile.TemporaryDirectory() as tmp:
        os.chdir(tmp)
        with tarfile.open(fileobj=io.BytesIO(sys.stdin.buffer.read()), mode="r:") as archive:
            if not all(m.isfile() for m in archive):
                raise ValueError("Only regular test sources allowed")
            archive.extractall(filter="data")
        core = Path("native/package/homestead-core/src")
        if sys.argv[2] == "forge-compare":
            sys.path[:0] = [str(core.parent), "scripts"]
            from forge_compare import compile_probe
            sys.stdout.buffer.write(compile_probe(output, core.parent))
            return
        if sys.argv[2] == "forge-test":
            sys.path.insert(0, str(core.parent))
            from forge_media import check_reference
            check_reference(output.parents[1] / "downloads", output.parent, Path(tmp))
            return
        if sys.argv[2] == "sdk-test":
            subprocess.run(["python3", core.parent / "sdk.py", host, output / "target"], check=True)
            return
        if core.is_dir():
            subprocess.run(["python3", core.parent / "vendor.py", output.parents[1] / "downloads", core], check=True)
            os.environ["CARGO_HOME"] = str(Path(tmp) / "cargo")
            if sys.argv[2] == "lock":
                subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=core, check=True)
                sys.stdout.buffer.write((core / "Cargo.lock").read_bytes())
                return
            subprocess.run(["cargo", "test", "--offline", "--locked", "--quiet", "-j8"], cwd=core,
                           check=True, stdout=sys.stderr)
            subprocess.run(["cargo", "build", "--features", "fixture", "--offline", "--locked", "--quiet", "-j8"], cwd=core, check=True)
            os.environ["HOMESTEAD_CORE_BINARY"] = str((core / "target/debug/homestead-core").resolve())
            os.environ["HOMESTEAD_TEST_BUILDROOT"] = str(output.parent)
        src = Path("native/package/homestead-hardware/src")
        subprocess.run(["c++", "-std=c++17", "-fsanitize=undefined,address", "-fno-sanitize-recover=all",
                        "-I", src, src / "smbios.cpp", "tests/smbios_test.cpp", "-o", "./smbios-test"], check=True)
        subprocess.run(["./smbios-test"], check=True)
        os.environ["HOMESTEAD_SCHEMA_SAMPLE"] = str(Path(tmp) / "sample.json")
        # The toolchain PATH provides rustc, but its minimal Python omits
        # lzma and TLS. Use the original builder interpreter for host checks.
        subprocess.run([sys.executable, "-m", "unittest", "discover", "-s", "tests"], check=True, stdout=sys.stderr)
        subprocess.run([sys.executable, "reference/test_hardware-v1.py"], check=True, stdout=sys.stderr)
        sys.stdout.buffer.write(Path("sample.json").read_bytes())


if __name__ == "__main__":
    main()
