"""Ownership like `chown` and `chown -R`, without starting a program for every folder. Compared with the real `chown`
when run as root (`wsl -u root`, CI runs the rest as a user).

    python3.14 -W error -m unittest discover -s tests/backend
"""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))

from decky_loader.enums import UserType  # noqa: E402
from decky_loader.localplatform import localplatformlinux as linux  # noqa: E402
from decky_loader.plugin import plugin  # noqa: E402


def tree(root: Path) -> Path:
    (root / "outside").mkdir(parents=True)
    (root / "outside" / "file").write_text("")
    folder = root / "folder"
    (folder / "a" / "b").mkdir(parents=True)
    for name in ("top", "a/file", "a/b/deep", "a/ą ż"):
        (folder / name).write_text("")
    (folder / "to-folder").symlink_to(root / "outside")
    (folder / "a" / "to-file").symlink_to(root / "outside" / "file")
    (folder / "dangling").symlink_to(root / "nowhere")
    (root / "link-to-folder").symlink_to(folder)
    return root


def owners(root: Path) -> dict[str, tuple[int, int]]:
    return {str(p.relative_to(root)): (p.lstat().st_uid, p.lstat().st_gid) for p in [root, *root.rglob("*")]}


class Chown(unittest.TestCase):
    @unittest.skipUnless(hasattr(os, "geteuid") and os.geteuid() == 0, "needs root")
    def test_same_as_the_program(self):
        for recursive in (True, False):
            for target in ("folder", "link-to-folder", "folder/a/to-file", "missing"):
                with self.subTest(target=target, recursive=recursive), tempfile.TemporaryDirectory() as tmp:
                    ours, theirs = tree(Path(tmp) / "ours"), tree(Path(tmp) / "theirs")
                    ok = subprocess.run(["chown", *(["-R"] if recursive else []), "1234:2345", theirs / target],
                                        stderr=subprocess.DEVNULL).returncode == 0
                    with patch.object(linux, "_get_user_id", return_value=1234), \
                         patch.object(linux, "_get_user_group_id", return_value=2345):
                        self.assertEqual(linux.chown(str(ours / target), UserType.HOST_USER, recursive), ok)
                    self.assertEqual(owners(ours), owners(theirs))

    def test_links_are_not_followed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = tree(Path(tmp) / "t")
            changed: list[str] = []

            def record(name: str, uid: int, gid: int, dir_fd: int | None = None, follow_symlinks: bool = True):
                self.assertFalse(follow_symlinks)
                base = Path(os.readlink(f"/proc/self/fd/{dir_fd}")) if dir_fd is not None else Path()
                changed.append(str((base / name).relative_to(root)))

            with patch.object(linux.os, "chown", record):
                self.assertTrue(linux.chown(str(root / "folder"), UserType.EFFECTIVE_USER))
            expected = [str(p.relative_to(root)) for p in [root / "folder", *(root / "folder").rglob("*")]]
            self.assertEqual(sorted(changed), sorted(expected))

    def test_one_failure_does_not_stop_the_rest(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = tree(Path(tmp) / "t")
            seen: list[str] = []

            def fail(name: str, *_, **__):
                seen.append(name)
                raise PermissionError(1, "no", name)

            with patch.object(linux.os, "chown", fail), self.assertLogs("localplatform", "WARNING"):
                self.assertFalse(linux.chown(str(root / "folder"), UserType.EFFECTIVE_USER))
            self.assertIn("deep", seen)

    def test_shared_folders_are_walked_once(self):
        with patch.object(plugin, "mkdir_as_user") as mkdir, patch.object(plugin, "_shared_folders_done", set()):
            for folder in ("/h/data", "/h/logs", "/h/data"):
                plugin._make_shared_folder(folder)
            self.assertEqual([c.kwargs["recursive"] for c in mkdir.call_args_list], [True, True, False])


if __name__ == "__main__":
    unittest.main()
