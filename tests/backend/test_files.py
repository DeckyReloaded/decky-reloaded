"""Requests for files cannot leave the folder they name.

    python3.14 -W error -m unittest discover -s tests/backend
"""

import sys
import unittest
from pathlib import Path

from aiohttp.web import HTTPNotFound

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))

from decky_loader.loader import file_below  # noqa: E402


class FileBelow(unittest.TestCase):
    def test_stays_in_the_folder(self):
        self.assertEqual(file_below("/data/a", "x/../y z.png"), "/data/a/y z.png")
        self.assertEqual(file_below("/data/a/", "..png"), "/data/a/..png")
        for name in ("/etc/passwd", "../b/x", "x/../../b", "../ab/x", "..", ""):
            with self.assertRaises(HTTPNotFound, msg=name):
                file_below("/data/a", name)


if __name__ == "__main__":
    unittest.main()
