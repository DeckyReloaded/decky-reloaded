#!/usr/bin/env python3
"""Runs the backend and installer tests of this checkout on a Steam Deck over SSH, and removes what it copied.

    python scripts/dev/deck-test.py [user@host]     (default: deck@steamdeck)
"""

import io
import subprocess
import sys
import tarfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
COPIED = ("backend", "dist", "scripts", "tests/backend", "tests/installer", "crates/drl-core/src")
# Tests that use run_unprivileged or drop DRL_SYSROOT leave the sandbox: a Deck has a real password, so not there.
INSTALLER = """import inspect, sys, unittest, test_installer
def flat(suite):
    for test in suite:
        yield from flat(test) if isinstance(test, unittest.TestSuite) else [test]
tests = list(flat(unittest.defaultTestLoader.loadTestsFromModule(test_installer)))
def sandboxed(test):
    source = inspect.getsource(getattr(test, test._testMethodName))
    return "run_unprivileged" not in source and "DRL_SYSROOT" not in source
kept = [test for test in tests if sandboxed(test)]
print("left out, outside the sandbox:", len(tests) - len(kept))
sys.exit(not unittest.TextTestRunner().run(unittest.TestSuite(kept)).wasSuccessful())
"""


def main() -> int:
    host = sys.argv[1] if len(sys.argv) > 1 else "deck@steamdeck"

    def ssh(command: str, data: bytes | None = None) -> subprocess.CompletedProcess[bytes]:
        return subprocess.run(["ssh", "-o", "BatchMode=yes", host, command], input=data or b"")

    def output(command: str) -> str:
        return subprocess.check_output(["ssh", "-o", "BatchMode=yes", host, command], stdin=subprocess.DEVNULL).decode().strip()

    names = subprocess.check_output(["git", "ls-files", "-z", *COPIED], cwd=REPO).decode().split("\0")
    archive = io.BytesIO()
    with tarfile.open(fileobj=archive, mode="w") as tar:
        for name in filter(None, names):
            data = (REPO / name).read_bytes()
            if name.endswith((".sh", ".py", ".service", ".desktop")):
                data = data.replace(b"\r\n", b"\n")
            info = tarfile.TarInfo(name)
            info.size, info.mode = len(data), 0o755
            tar.addfile(info, io.BytesIO(data))
    # the loader's own Python has what the backend imports; without DeckyReloaded there is none to test with
    python = output("ls /opt/decky-reloaded/python-*/bin/python3.14 | tail -1")
    folder = output("mktemp -d /tmp/drl-test.XXXXXX")
    try:
        ssh(f"tar -xf - -C '{folder}'", archive.getvalue()).check_returncode()
        backend = ssh(f"cd '{folder}/tests/backend' && timeout 300 '{python}' -B -W error -m unittest -v").returncode
        installer = ssh(f"cd '{folder}/tests/installer' && timeout 600 python3 -B -", INSTALLER.encode()).returncode
    finally:
        ssh(f"rm -rf '{folder}'")
    return 1 if backend or installer else 0


if __name__ == "__main__":
    sys.exit(main())
