"""The contract test's plugin in Rust on Decky Loader as released (the frozen PluginLoader of decky-release.json, with
the environment its PyInstaller bundle sets), compared with the baseline of Decky's code where it concerns that plugin.
The rest differs on purpose: the baseline is Decky's main@374ac9b, newer than the release.

    python released_decky.py fetch                      the release's PluginLoader, checked; prints its path
    python released_decky.py check <result.json> [<loader.log>]   run.py's result on it against the user baseline

In this test (not on a device: checked on the Legion) the released PluginLoader sometimes starts a second copy of itself
when it restarts steamwebhelper; that copy loads every plugin, cannot take the port and stops them again. Given the
loader's log, the check leaves out the steps of that copy: one `main`, `unload` pair before the real ones per extra start.
"""

import hashlib
import json
import sys
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
RELEASE = json.loads((HERE / "decky-release.json").read_text())
BASELINE = HERE / "baseline" / "decky-374ac9b-user.json"
RUST, FOLDER = "DRL Compat Rust", "compat-rust"


def fetch() -> Path:
    path = Path.home() / ".cache" / "drl-decky" / f"PluginLoader-{RELEASE['version']}"
    if not path.exists() or hashlib.sha256(path.read_bytes()).hexdigest() != RELEASE["sha256"]:
        path.parent.mkdir(parents=True, exist_ok=True)
        data = urllib.request.urlopen(RELEASE["url"], timeout=120).read()
        if hashlib.sha256(data).hexdigest() != RELEASE["sha256"]:
            raise SystemExit(f"{RELEASE['url']}: not the pinned file")
        path.write_bytes(data)
    path.chmod(0o755)
    return path


def rust_part(result: dict) -> dict:
    return {
        "calls": {k: v for k, v in result.items() if k.startswith("rust_")},
        "plugin": [p for p in result.get("plugins", []) if p.get("name") == RUST],
        "lifecycle": result.get("lifecycle", {}).get(FOLDER),
        "files": [p for p in result.get("tree", []) if FOLDER in p],
        "events": [e for e in result.get("events", []) if RUST in json.dumps(e)],
        "leftovers": result.get("leftovers"),
    }  # its lifecycle shows it stopped in time; Decky's own kills of Python plugins (#975) are not its business


def extra_starts(log: str) -> int:
    """How many copies of the loader started besides the real one and gave up for want of the port."""
    starts = log.count("Starting Decky version")
    return starts - 1 if starts > 1 and "address already in use" in log else 0


def check(result_file: Path, loader_log: Path | None = None) -> int:
    expected, got = rust_part(json.loads(BASELINE.read_text())), rust_part(json.loads(result_file.read_text()))
    extra = extra_starts(loader_log.read_text(errors="replace")) if loader_log else 0
    steps = got["lifecycle"] or []
    for _ in range(extra):
        if steps[:2] == ["main", "unload"] and steps[2:3] == ["main"]:
            steps = steps[2:]
    got["lifecycle"] = steps or got["lifecycle"]
    diff = [k for k in expected if expected[k] != got[k]]
    if diff:
        for k in diff:
            print(f"{k}: expected {json.dumps(expected[k])[:300]}\n   got {json.dumps(got[k])[:300]}", file=sys.stderr)
        print("DIFFERENT: " + ", ".join(diff), file=sys.stderr)
        return 1
    print(f"IDENTICAL (Decky {RELEASE['version']} as released, the Rust plugin)", file=sys.stderr)
    return 0


if __name__ == "__main__":
    if sys.argv[1:2] == ["fetch"]:
        print(fetch())
    elif sys.argv[1:2] == ["check"] and len(sys.argv) in (3, 4):
        sys.exit(check(Path(sys.argv[2]), Path(sys.argv[3]) if len(sys.argv) == 4 else None))
    else:
        sys.exit(__doc__)
