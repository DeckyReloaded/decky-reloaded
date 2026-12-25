import copy
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from released_decky import extra_starts, rust_part  # noqa: E402

RESULT = {"plugins": [{"name": "DRL Compat Rust"}, {"name": "DRL Compat V1"}], "rust_add": {"result": 5},
          "lifecycle": {"compat-rust": ["main", "unload"], "compat-v1": ["main"]}, "tree": ["data/compat-rust"],
          "events": [], "leftovers": [], "log": {"extra_starts": 0}, "steam": {"start": []}}


class ReleasedDecky(unittest.TestCase):
    def changed(self, change):
        result = copy.deepcopy(RESULT)
        change(result)
        return rust_part(result)

    def test_only_the_rust_plugin_counts(self):
        self.assertEqual(self.changed(lambda r: r["lifecycle"].update({"compat-v1": []})), rust_part(RESULT))
        self.assertEqual(self.changed(lambda r: r.update(steam={})), rust_part(RESULT))
        for change in (lambda r: r["lifecycle"]["compat-rust"].remove("unload"),
                       lambda r: r.update(rust_add={"timeout": True}),
                       lambda r: r.update(leftovers=["backend-x86_64"])):
            self.assertNotEqual(self.changed(change), rust_part(RESULT))

    def test_a_second_copy_of_the_loader_is_left_out_only_when_its_log_shows_it(self):
        one = "Starting Decky version\n"
        ghost = extra_starts(one * 2 + "[errno 98] address already in use\n")
        self.assertEqual((ghost, extra_starts(one), extra_starts(one * 2)), (1, 0, 0))

        def lifecycle(steps, extra):
            return self.changed(lambda r: r.update(lifecycle={"compat-rust": steps}, log={"extra_starts": extra}))

        self.assertEqual(lifecycle(["main", "unload"] * 2, ghost), rust_part(RESULT))
        self.assertNotEqual(lifecycle(["main", "unload"] * 2, 0), rust_part(RESULT))
        self.assertNotEqual(lifecycle(["main", "unload"] * 3, ghost), rust_part(RESULT), "one copy leaves out one pair")
        self.assertNotEqual(lifecycle(["main", "unload", "main"], ghost), rust_part(RESULT), "the real one never unloaded")


if __name__ == "__main__":
    unittest.main()
