"""The loader's version is the release tag, so the panel can tell the installed version from the newest one.

    python3.14 -W error -m unittest discover -s tests/backend
"""

import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))

from decky_loader import helpers  # noqa: E402


class LoaderVersion(unittest.TestCase):
    def test_version_is_the_release_tag(self):
        for packed, tag in [("1.0.0", "v1.0.0"), ("1.0.0-pre.1", "v1.0.0-pre.1"), ("1.0.0-pre.12", "v1.0.0-pre.12"),
                            ("0.0.0", "dev")]:
            with self.subTest(packed), patch("importlib.metadata.version", return_value=packed):
                self.assertEqual(helpers.get_loader_version(), tag)


if __name__ == "__main__":
    unittest.main()
