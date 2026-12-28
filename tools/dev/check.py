#!/usr/bin/env python3
"""Optional host checks. No shell, application hook, runtime dependency, or log files."""
import argparse
from pathlib import Path
import subprocess
import sys

from reporting import load_vocab, render, tokens

ROOT = Path(__file__).resolve().parents[2]
TESTS = {
    "workflow": ("-m", "unittest", "discover", "-s", "tests", "-p", "test_workflow.py", "-v"),
    "boot": ("-m", "unittest", "discover", "-s", "tests", "-p", "test_verified_boot.py", "-v"),
    "efi": ("-m", "unittest", "discover", "-s", "tests", "-p", "test_efi.py", "-v"),
    "compact": ("-m", "unittest", "discover", "-s", "tests", "-p", "test_compact_efi.py", "-v"),
    "editions": ("-m", "unittest", "discover", "-s", "tests", "-p", "test_editions.py", "-v"),
    "settings": ("-m", "unittest", "discover", "-s", "tests", "-p", "test_settings.py", "-v"),
    "reference": ("reference/test_hardware-v1.py", "-v"),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--full", action="store_true", help="Emit every original record")
    parser.add_argument("--count", type=Path, help="Optional local o200k_base.tiktoken data")
    args = parser.parse_args()
    vocab = load_vocab(args.count) if args.count else None
    before = after = status = 0
    for name, command in TESTS.items():
        result = subprocess.run([sys.executable, *command], cwd=ROOT, stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        data = render(name, result.returncode, result.stdout, args.full)
        sys.stdout.buffer.write(data)
        sys.stdout.buffer.flush()
        if result.returncode and not status:
            status = result.returncode if result.returncode > 0 else 128 - result.returncode
        if vocab:
            try:
                before += tokens(result.stdout, vocab)
                after += tokens(data, vocab)
            except ValueError:
                vocab = None
    if args.count and (not vocab or status):
        print("Test output count unavailable for incomplete or unsupported results")
    elif vocab:
        print(f"o200k_base test output  {before} original  {after} displayed")
    return status


if __name__ == "__main__":
    sys.exit(main())
