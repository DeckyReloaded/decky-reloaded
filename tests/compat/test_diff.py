"""diff.py: its comparison, and a whole run on its fixture (a backend in Python and its port to Rust).

The run needs the fixture's Rust backend (cargo build --release -p compat-rust-backend --target <cpu>-unknown-linux-musl)
and user namespaces; without them it is skipped, unless DRL_REQUIRE_RUST_BACKEND is set (CI and compat.sh).
"""

import json
import os
import platform
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from diff import compare  # noqa: E402

FIXTURE = HERE / "diff-fixture"
BINARY = HERE.parents[1] / "target" / f"{platform.machine()}-unknown-linux-musl" / "release" / "diff_fixture"


def side(**changes):
    base = {"answers": [{"ok": True, "res": 1}], "events": [["e", [1]]], "programs": [["tool", "a"]],
            "files": {"x": {"sha256": "0", "mode": "0o644"}}}
    return {**base, **changes}


class Compare(unittest.TestCase):
    CASE = {"steps": [{"call": "a"}], "ignore": [r"\d+ ms"]}

    def test_each_kind_of_difference_is_named(self):
        self.assertEqual(compare(self.CASE, side(), side()), [])
        for change, where in ((side(answers=[{"ok": False, "res": "no"}]), 'step 1: {"call": "a"}'),
                              (side(events=[]), "events"),
                              (side(programs=[["tool", "b"]]), "programs"),
                              (side(files={"x": {"sha256": "0", "mode": "0o600"}}), "file x"),
                              (side(files={}), "file x")):
            self.assertEqual([d["where"] for d in compare(self.CASE, side(), change)], [where])

    def test_ignored_parts_of_texts(self):
        a, b = side(answers=[{"ok": True, "res": "took 12 ms"}]), side(answers=[{"ok": True, "res": "took 9 ms"}])
        self.assertEqual(compare(self.CASE, a, b), [])

    def test_ignored_keys(self):
        a, b = side(answers=[{"ok": True, "res": {"at": 1.5, "v": 1}}]), side(answers=[{"ok": True, "res": {"at": 2, "v": 1}}])
        self.assertEqual(len(compare(self.CASE, a, b)), 1)
        self.assertEqual(compare({**self.CASE, "ignore_keys": ["at"]}, a, b), [])

    def test_ignored_parts_of_file_names(self):
        a, b = side(files={"x.12 ms": {"sha256": "0"}}), side(files={"x.9 ms": {"sha256": "0"}})
        self.assertEqual(compare(self.CASE, a, b), [])


@unittest.skipUnless(sys.platform == "linux", "Linux only")
class Run(unittest.TestCase):
    def setUp(self):
        required = os.environ.get("DRL_REQUIRE_RUST_BACKEND")
        if os.geteuid() == 0:
            self.skipTest("diff.py runs as a normal user")
        if not BINARY.exists():
            (self.fail if required else self.skipTest)(f"not built: {BINARY}")
        probe = subprocess.run(["unshare", "--user", "--map-root-user", "--mount", "true"], capture_output=True)
        if probe.returncode != 0:
            (self.fail if required else self.skipTest)(f"no user namespaces: {probe.stderr.decode().strip()}")

    def diff(self, case):
        out = FIXTURE / f".{case}.report.json"
        self.addCleanup(out.unlink, missing_ok=True)
        done = subprocess.run([sys.executable, "-I", str(HERE / "diff.py"), str(FIXTURE / f"{case}.json"),
                               "--python", str(FIXTURE / "python"), "--rust", str(BINARY), "--out", str(out)],
                              capture_output=True, text=True, timeout=300)
        return done.returncode, json.loads(out.read_text())

    def test_a_faithful_port_is_identical(self):
        code, report = self.diff("case")
        self.assertEqual((code, report["differences"]), (0, []), report["stderr"])

    def test_a_different_answer_is_found_and_only_it(self):
        code, report = self.diff("differs")
        self.assertEqual(code, 1)
        self.assertEqual([(d["where"], d["python"], d["rust"]) for d in report["differences"]],
                         [('step 2: {"call": "differs"}', {"ok": True, "res": 1}, {"ok": True, "res": 2})])


if __name__ == "__main__":
    unittest.main()
