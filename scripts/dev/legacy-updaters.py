#!/usr/bin/env python3
"""Would every released version of a plugin take this release ZIP from its own updater? (2f design §3, gate B6)

    python3 legacy-updaters.py <plugin repo> <release ZIP> [--tags 1.0.0,1.1.0]

For each tag of the repository (all by default), the updater as it was at that tag runs the checks it runs on a
downloaded release: the size limit, the asset's name, and the archive check itself (files, manifests, versions, flags,
limits). The code comes from the tag (git archive into a temporary folder, one Python process per tag); what it imports
and the tag does not hold (decky, pwd on Windows...) is a stand-in. Checks before the download that a ZIP cannot fail
(the release's URL, digest, uploader) are listed, not run. Python 3.14; ends with ALL OK or FAIL.

The updaters it knows: DeckyKit's dk_update (Updates(...) in the tag's main.py, its arguments read from the source), a
`_validate_archive` method (static, (stream, version), or Vibrance HDR 1.2's (self, source, asset_name)), FSR4 1.0's
`validate_archive(path, version)`, Vibrance HDR 1.1's check inside `_download`, and updaters without an archive check
(only the size limit and the asset's name).
"""

import ast
import importlib.abc
import importlib.machinery
import importlib.util
import inspect
import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import textwrap
import types
import zipfile
from pathlib import Path

MIB = 1 << 20


class Stub(str):
    """Anything a tag imports and does not hold: a string, callable, with any attribute."""

    def __call__(self, *args, **kwargs):
        return Stub()

    def __getattr__(self, name):
        if name.startswith("__"):
            raise AttributeError(name)
        return Stub()


class StubFinder(importlib.abc.MetaPathFinder, importlib.abc.Loader):
    """Last on sys.meta_path: a top-level module nobody else found becomes a stand-in."""

    stubbed: list[str] = []

    def find_spec(self, name, path=None, target=None):
        if "." in name:
            return None
        self.stubbed.append(name)
        return importlib.machinery.ModuleSpec(name, self)

    def create_module(self, spec):
        module = types.ModuleType(spec.name)
        module.__getattr__ = lambda attr: Stub()  # type: ignore[attr-defined]
        return module

    def exec_module(self, module):
        pass


def sources(root: Path):
    for path in sorted(root.rglob("*.py")):
        rel = path.relative_to(root).as_posix()
        if not rel.startswith(("tests/", "test/", "node_modules/", "scripts/", ".")) and "/tests/" not in rel:
            yield rel, path.read_text(encoding="utf-8", errors="replace")


def literal(node, root: Path, main_tree: ast.Module, dk_required):
    """The value of an argument written in main.py, as far as it is a plain value."""
    if isinstance(node, ast.Constant):
        return node.value
    if isinstance(node, (ast.Tuple, ast.List)):
        out = []
        for item in node.elts:
            if isinstance(item, ast.Starred):
                out.extend(literal(item.value, root, main_tree, dk_required))
            else:
                out.append(literal(item, root, main_tree, dk_required))
        return tuple(out) if isinstance(node, ast.Tuple) else out
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.LShift):
        return literal(node.left, root, main_tree, dk_required) << literal(node.right, root, main_tree, dk_required)
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Mult):
        return literal(node.left, root, main_tree, dk_required) * literal(node.right, root, main_tree, dk_required)
    if isinstance(node, ast.Name):
        if node.id == "REQUIRED":
            return dk_required
        return constant(main_tree, node.id, root, dk_required)
    if isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name):
        module = root / f"{node.value.id}.py"
        if node.value.id == "dk_update" and node.attr == "REQUIRED":
            return dk_required
        if module.exists():
            return constant(ast.parse(module.read_text(encoding="utf-8")), node.attr, root, dk_required)
    raise ValueError(f"not a plain value: {ast.unparse(node)}")


def constant(tree: ast.Module, name: str, root: Path, dk_required):
    for stmt in tree.body:
        if isinstance(stmt, ast.Assign) and any(isinstance(t, ast.Name) and t.id == name for t in stmt.targets):
            return literal(stmt.value, root, tree, dk_required)
    raise ValueError(f"no plain value {name}")


def call_kwargs(root: Path, class_name: str, dk_required=None) -> dict:
    """The keyword arguments of the one call of class_name in the tag's main.py that are plain values."""
    tree = ast.parse((root / "main.py").read_text(encoding="utf-8"))
    for node in ast.walk(tree):
        if isinstance(node, ast.Call) and ast.unparse(node.func).split(".")[-1] == class_name:
            out = {}
            for kw in node.keywords:
                try:
                    out[kw.arg] = literal(kw.value, root, tree, dk_required)
                except (ValueError, TypeError):
                    out[kw.arg] = None  # a lambda, the logger, a path: not part of the archive check
            return out
    raise ValueError(f"main.py does not build {class_name}")


def load(root: Path, rel: str):
    name = rel[:-3].replace("/", ".")
    sys.path.insert(0, str(root))
    sys.meta_path.append(StubFinder())
    return importlib.import_module(name)


def zip_facts(path: Path) -> tuple[str, str, bytes]:
    data = path.read_bytes()
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        manifest = next(n for n in archive.namelist() if n.count("/") == 1 and n.endswith("/plugin.json"))
        return manifest.split("/")[0], json.loads(archive.read(manifest))["version"], data


def check_tag(root: Path, zip_path: Path) -> str:
    """Runs in its own process, in the folder of one tag. Returns what was checked; raises when the ZIP is refused."""
    folder, version, data = zip_facts(zip_path)
    expected_name = f"{folder}-{version}.zip"
    if zip_path.name != expected_name:
        raise ValueError(f"the asset must be named {expected_name}")
    files = dict(sources(root))
    if "dk_update.py" in files:
        dk = load(root, "dk_update.py")
        kwargs = call_kwargs(root, "Updates", dk.REQUIRED)
        params = inspect.signature(dk.Updates).parameters
        max_download = kwargs.get("max_download") or params["max_download"].default
        if not 0 < len(data) <= max_download:
            raise ValueError(f"{len(data)} bytes; the limit is {max_download}")
        wanted = {k: kwargs[k] for k in ("folder", "plugin_name", "package_name", "required", "max_expanded",
                                         "max_members", "flags") if k in kwargs}
        for key in ("plugin_name", "folder"):
            if wanted.get(key) is None:
                raise ValueError(f"main.py's Updates({key}=...) is not a plain value")
        updates = dk.Updates(repo="owner/repo", current="0.0.0", home=tempfile.gettempdir(), **wanted)
        updates.validate(data, version)
        extra = f", uploader {kwargs['uploader']!r} before the download" if kwargs.get("uploader") else ""
        return f"dk_update (limit {max_download // MIB} MiB{extra})"
    for rel, text in files.items():
        if "def _validate_archive" in text:
            module = load(root, rel)
            cls = next(c for c in vars(module).values() if isinstance(c, type) and "_validate_archive" in vars(c))
            limit = getattr(module, "MAX_DOWNLOAD", None) or getattr(module, "MAX_DOWNLOAD_BYTES")
            if not 0 < len(data) <= limit:
                raise ValueError(f"{len(data)} bytes; the limit is {limit}")
            method = vars(cls)["_validate_archive"]
            if isinstance(method, staticmethod):
                cls._validate_archive(io.BytesIO(data), version)
            else:  # Vibrance HDR 1.2: an Updater built in main.py
                kwargs = call_kwargs(root, cls.__name__)
                self = types.SimpleNamespace(archive_root=kwargs["archive_root"], archive_files=kwargs["archive_files"],
                                             asset_name=lambda v: f"{folder}-{v}.zip")
                method(self, io.BytesIO(data), zip_path.name)
            return f"{rel}: {cls.__name__}._validate_archive (limit {limit // MIB} MiB)"
    for rel, text in files.items():  # after: Ayaneo's bootstrap_installer.validate_archive is no updater
        if "def validate_archive" in text and "MAX_DOWNLOAD" in text:
            module = load(root, rel)
            if not 0 < len(data) <= module.MAX_DOWNLOAD:
                raise ValueError(f"{len(data)} bytes; the limit is {module.MAX_DOWNLOAD}")
            module.validate_archive(str(zip_path), version)
            return f"{rel}: validate_archive (limit {module.MAX_DOWNLOAD // MIB} MiB)"
    for rel, text in files.items():
        if "def _download" in text and "zipfile.ZipFile(tmp) as archive" in text:
            return inline_check(root, rel, text, data, folder, zip_path)
    for rel, text in files.items():
        if "MAX_DOWNLOAD_BYTES" in text and "def download_to" in text:
            module = load(root, rel)
            if not 0 < len(data) <= module.MAX_DOWNLOAD_BYTES:
                raise ValueError(f"{len(data)} bytes; the limit is {module.MAX_DOWNLOAD_BYTES}")
            return f"{rel}: no archive check, only the limit of {module.MAX_DOWNLOAD_BYTES // MIB} MiB and the name"
    raise ValueError("no updater found at this tag")


def inline_check(root: Path, rel: str, text: str, data: bytes, folder: str, zip_path: Path) -> str:
    """Vibrance HDR 1.1: the check sits in _download, after the download. That block runs as the tag has it."""
    module = load(root, rel)
    tree = ast.parse(text)
    fn = next(n for n in ast.walk(tree) if isinstance(n, ast.FunctionDef) and n.name == "_download")
    block = next(n for n in ast.walk(fn) if isinstance(n, ast.With)
                 and ast.unparse(n.items[0].context_expr) == "zipfile.ZipFile(tmp)")
    code = textwrap.dedent(ast.get_source_segment(text, block))
    kwargs = call_kwargs(root, "Updater")
    self = types.SimpleNamespace(archive_root=kwargs["archive_root"], archive_files=kwargs["archive_files"],
                                 asset_name=lambda v: f"{folder}-{v}.zip")
    limit = module.MAX_DOWNLOAD_BYTES
    if not 0 < len(data) <= limit:
        raise ValueError(f"{len(data)} bytes; the limit is {limit}")
    exec(compile(code, f"{rel}:_download", "exec"), {**vars(module), "self": self, "tmp": str(zip_path),
                                                     "asset_name": zip_path.name})
    return f"{rel}: the check in _download (limit {limit // MIB} MiB)"


def main() -> int:
    if sys.argv[1:2] == ["--one"]:  # one tag, in its own process
        try:
            print("OK   " + check_tag(Path(sys.argv[2]), Path(sys.argv[3])))
            return 0
        except Exception as e:  # any refusal, a malformed ZIP included
            print(f"FAIL {type(e).__name__}: {e}")
            return 1
    import argparse

    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("repo", type=Path)
    ap.add_argument("zip", type=Path)
    ap.add_argument("--tags", help="a comma-separated list instead of every tag")
    args = ap.parse_args()
    tags = args.tags.split(",") if args.tags else subprocess.run(
        ["git", "-C", str(args.repo), "tag", "--sort=v:refname"], check=True, capture_output=True, text=True).stdout.split()
    failed = []
    for tag in tags:
        with tempfile.TemporaryDirectory(prefix="drl-legacy-") as tmp:
            archive = subprocess.run(["git", "-C", str(args.repo), "archive", tag], check=True, capture_output=True).stdout
            with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
                tar.extractall(tmp, filter="data")
            done = subprocess.run([sys.executable, "-I", "-W", "ignore", __file__, "--one", tmp, str(args.zip.resolve())],
                                  capture_output=True, text=True, cwd=tmp, timeout=120)
            line = (done.stdout.strip().splitlines() or [f"FAIL {done.stderr.strip()[-300:]}"])[-1]
            print(f"{tag:>8}  {line}")
            if done.returncode != 0:
                failed.append(tag)
    print("ALL OK" if not failed else f"FAIL: {', '.join(failed)} would refuse {args.zip.name}")
    return 1 if failed else 0


if __name__ == "__main__":
    os.environ.setdefault("PYTHONDONTWRITEBYTECODE", "1")
    sys.exit(main())
