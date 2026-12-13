import copy
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from released_decky import BASELINE, check  # noqa: E402


class ReleasedDecky(unittest.TestCase):
    def check(self, result, log=None):
        with tempfile.NamedTemporaryFile("w", suffix=".json") as f, tempfile.NamedTemporaryFile("w", suffix=".log") as g:
            json.dump(result, f)
            f.flush()
            g.write(log or "")
            g.flush()
            return check(Path(f.name), Path(g.name) if log is not None else None)

    def test_only_the_rust_plugin_counts(self):
        base = json.loads(BASELINE.read_text())
        self.assertEqual(self.check(base), 0)
        other = copy.deepcopy(base)
        other["lifecycle"]["compat-v1"] = []  # another plugin, and Decky's newer routes, differ on purpose
        other["steam"] = {}
        self.assertEqual(self.check(other), 0)
        for change in (lambda r: r["lifecycle"]["compat-rust"].remove("unload"),
                       lambda r: r.update(rust_add={"timeout": True}),
                       lambda r: r.update(leftovers=["backend-x86_64"])):
            broken = copy.deepcopy(base)
            change(broken)
            self.assertEqual(self.check(broken), 1)

    def test_a_second_copy_of_the_loader_is_left_out_only_when_its_log_shows_it(self):
        base = json.loads(BASELINE.read_text())
        twice = copy.deepcopy(base)
        twice["lifecycle"]["compat-rust"] = ["main", "unload", "main", "unload"]
        ghost = "Starting Decky version v3.3.1\n" * 2 + "[errno 98] address already in use\n"
        self.assertEqual(self.check(twice, ghost), 0)
        self.assertEqual(self.check(twice), 1)
        self.assertEqual(self.check(twice, "Starting Decky version v3.3.1\n"), 1)
        thrice = copy.deepcopy(base)
        thrice["lifecycle"]["compat-rust"] = ["main", "unload", "main", "unload", "main", "unload"]
        self.assertEqual(self.check(thrice, ghost), 1, "one copy leaves out one pair")
        cut = copy.deepcopy(base)
        cut["lifecycle"]["compat-rust"] = ["main", "unload", "main"]  # the real one never unloaded
        self.assertEqual(self.check(cut, ghost), 1)


if __name__ == "__main__":
    unittest.main()
