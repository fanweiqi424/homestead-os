"""Injected ONLY into disposable VM images. No login credentials or network needed."""
import importlib
import json
from pathlib import Path
import subprocess
import time


def command(args):
    return subprocess.run(args, capture_output=True, text=True, timeout=30)


def main():
    checks = {}
    checks["offline_profile"] = "homestead.profile=offline-vm" in Path("/proc/cmdline").read_text()
    checks["test_profile"] = "homestead.test=1" in Path("/proc/cmdline").read_text()
    checks["multi_user"] = command(["systemctl", "is-active", "multi-user.target"]).returncode == 0
    failed = command(["systemctl", "--failed", "--no-legend", "--plain"])
    checks["zero_failed_services"] = failed.returncode == 0 and not failed.stdout.strip()
    checks["postgresql"] = command(["su", "-s", "/bin/sh", "postgres", "-c", "psql -Atqc 'SELECT 1'"]).stdout.strip() == "1"
    for module in ("numpy", "scipy", "sympy", "fastapi", "pydantic", "cryptography", "psutil", "argon2"):
        try:
            importlib.import_module(module)
            checks["import_" + module] = True
        except Exception:
            checks["import_" + module] = False
    import numpy as np
    from scipy.linalg import solve
    checks["numerical_solve"] = bool(np.allclose(solve([[3., 1.], [1., 2.]], [9., 8.]), [2., 3.], rtol=1e-12, atol=1e-12))
    checks["cgroup_v2"] = Path("/sys/fs/cgroup/cgroup.controllers").is_file()
    checks["unprivileged_bpf_disabled"] = Path("/proc/sys/kernel/unprivileged_bpf_disabled").read_text().strip() in {"1", "2"}
    return {"schema_version": 1, "passed": all(checks.values()), "checks": checks}


if __name__ == "__main__":
    try:
        report = main()
    except Exception as error:
        report = {"schema_version": 1, "passed": False, "error_type": type(error).__name__}
    print("HOMESTEAD_SMOKE " + json.dumps(report, sort_keys=True), flush=True)
    subprocess.run(["sync"], check=False)
    time.sleep(1)
    subprocess.run(["systemctl", "poweroff"], check=False)
