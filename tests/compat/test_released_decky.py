import copy
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from released_decky import BASELINE, check  # noqa: E402


class ReleasedDecky(unittest.TestCase):
    def check(self, result):
        with tempfile.NamedTemporaryFile("w", suffix=".json") as f:
            json.dump(result, f)
            f.flush()
            return check(Path(f.name))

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


if __name__ == "__main__":
    unittest.main()
