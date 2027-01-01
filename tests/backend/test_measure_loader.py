"""The CPU of each process, as scripts/measure-loader.py reads it."""
import importlib.util
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).parents[2] / "scripts" / "measure-loader.py"
spec = importlib.util.spec_from_file_location("measure_loader", SCRIPT)
measure = importlib.util.module_from_spec(spec)
spec.loader.exec_module(measure)


class CpuByProcess(unittest.TestCase):
    def test_reads_and_compares_the_processes_of_a_service(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "cgroup.procs").write_text("7\n8\n")  # 8 has ended
            (root / "7").mkdir()
            (root / "7" / "stat").write_text("7 (a (b) c) S 1 1 1 0 -1 0 0 0 0 0 30 12 0 0\n")
            (root / "7" / "cmdline").write_bytes(b"plugin\0--flag\0")

            before = measure.process_ticks(root, root)

            self.assertEqual(before, {"7": ("plugin --flag", 42)})
        after = {"7": ("plugin --flag", 92), "9": ("new", 500)}
        self.assertEqual(measure.cpu_by_process(before, after, 10, 100), [{"process": "plugin --flag", "pct": 5.0}])
        self.assertEqual(measure.cpu_by_process(before, before, 10, 100), [])


if __name__ == "__main__":
    unittest.main()
