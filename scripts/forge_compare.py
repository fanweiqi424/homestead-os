"""Supplemental OpenBLAS comparison. Never supplies Forge acceptance evidence."""
from pathlib import Path
import re


def compile_probe(output, package):
    """Non-root builder only. Compile in the native-test scratch tree, never run here."""
    import os
    import resource
    import subprocess
    import forge_media

    pin, = (p for p in forge_media.RECIPES if p["package"] == "openblas" and p["tool"] == "forge_dot")
    forge_media.verify_package(output.parent, pin)
    files, _ = forge_media.acquire(output.parents[1] / "downloads", pin)
    Path("ddot.c").write_bytes(files[pin["directory"] + "/ddot.c"])
    header = package / "adapters" / pin["package"] / "common.h"
    Path("common.h").write_bytes(forge_media.verify(header.read_bytes(), pin["adapters"]["common.h"]))
    resource.setrlimit(resource.RLIMIT_CPU, (30, 30))
    resource.setrlimit(resource.RLIMIT_AS, (512 << 20, 512 << 20))
    resource.setrlimit(resource.RLIMIT_FSIZE, (4 << 20, 4 << 20))
    tools = output / "host/bin"
    subprocess.run([tools / "x86_64-homestead-linux-gnu-gcc.br_real", *pin["flags"], "-I.",
                    "ddot.c", "tests/forge_compare.c", "-o", "dot-probe"], check=True, timeout=40,
                   env=dict(PATH=f"{tools}:/usr/bin:/bin", LANG="C", TMPDIR=os.getcwd()))
    return Path("dot-probe").read_bytes()


def guest(binary):
    # The benchmark transport takes Rust source. Only decimal byte literals are inserted.
    if not binary.startswith(b"\x7fELF") or len(binary) > 131072:
        raise ValueError("Unexpected comparison executable")
    template = Path(__file__).with_name("guest_dot.rs").read_bytes()
    return template.replace(b"/*probe*/", ",".join(map(str, binary)).encode())


def answers():
    # Independent arbitrary-precision prefix sums, checked for every length.
    from itertools import accumulate
    x = [(40503 * i & 65535) - 32768 for i in range(256)]
    y = [((193 * i**2 + 7919 * i - 1) & 65535) - 32768 for i in range(256)]
    return list(accumulate(a * b for a, b in zip(x, y, strict=True)))


def validate(trial):
    if (not isinstance(trial, dict) or set(trial) != {"iterations", "answers", "series"}
            or type(trial["iterations"]) is not int or trial["iterations"] != 65536
            or trial["answers"] != answers() or any(type(v) is not int for v in trial["answers"])
            or not isinstance(trial["series"], dict) or set(trial["series"]) != {"64", "256"}):
        raise RuntimeError("Incorrect dot comparison results")
    total = 0
    for pairs in trial["series"].values():
        if (not isinstance(pairs, list) or len(pairs) != 8
                or any(not isinstance(p, list) or len(p) != 2 or any(type(t) is not int or t <= 0 for t in p)
                       for p in pairs)):
            raise RuntimeError("Incomplete dot comparison timings")
        total += sum(a + b for a, b in pairs)
    if total > 30_000_000_000:
        raise RuntimeError("Invalid dot comparison duration")
    return trial


def summary(rows, describe):
    if not rows or any(not isinstance(r.get("probe_sha256"), str)
                       or not re.fullmatch("[0-9a-f]{64}", r["probe_sha256"]) for r in rows):
        raise ValueError("Missing comparison executable digest")
    if len({(r["revision"], r["acceleration"], r["probe_sha256"]) for r in rows}) != 1:
        raise ValueError("Mixed dot comparison workloads")
    for row in rows:
        validate({k: row[k] for k in ("iterations", "answers", "series")})
    result = {k: rows[0][k] for k in ("revision", "acceleration", "probe_sha256")}
    result["boots"] = len(rows)
    calls = rows[0]["iterations"]
    for n in ("64", "256"):
        pairs = [p for row in rows for p in row["series"][n]]
        result[n] = dict(calls_per_implementation=calls * len(pairs),
                         scalar_ns=describe([a / calls for a, _ in pairs]),
                         openblas_ns=describe([b / calls for _, b in pairs]),
                         paired_ratio=describe([a / b for a, b in pairs]))
    return result
