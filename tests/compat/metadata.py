"""Unpacks what the loaders read from every cached plugin ZIP and writes what the backend makes of it, for
scripts/dev/metadata.sh: `<dir>/expected.json`, {folder: [name, version, load_type, debug, passive] or null}."""

import json
import logging
import sys
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "backend"))
from decky_loader.plugin import plugin  # noqa: E402

plugin.mkdir_as_user = lambda *_, **__: None  # the plugin's folders are not compared

ZIPS = Path.home() / ".cache/drl-full-zips"


def unpack(archive: Path, target: Path) -> None:
    with zipfile.ZipFile(archive) as z:
        for name in z.namelist():
            parts = name.split("/")
            if len(parts) == 2 and parts[1] in ("plugin.json", "package.json", "main.py"):
                target.mkdir(parents=True, exist_ok=True)
                (target / parts[1]).write_bytes(b"" if parts[1] == "main.py" else z.read(name))


def backend_reads(plugins: Path, folder: str) -> list | None:
    async def emit(*_):
        pass

    try:
        p = plugin.PluginWrapper(str(plugins / folder / "main.py"), folder, str(plugins), emit)
        return [p.name, p.version, p.load_type, "debug" in p.flags, p.passive]
    except Exception:
        return None


def main() -> None:
    logging.disable()
    plugins = Path(sys.argv[1])
    plugins.mkdir(parents=True)
    expected = {}
    for archive in sorted(ZIPS.glob("*.zip")):
        folder = archive.stem[:16]
        unpack(archive, plugins / folder)
        if (plugins / folder / "plugin.json").is_file():
            expected[folder] = backend_reads(plugins, folder)
    (plugins / "expected.json").write_text(json.dumps(expected), encoding="utf-8")
    print(f"{len(expected)} plugins, {sum(v is None for v in expected.values())} refused by the backend")


if __name__ == "__main__":
    main()
