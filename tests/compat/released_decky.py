"""What `run.py --released` compares: the contract test's plugin in Rust on Decky Loader as released (its frozen
PluginLoader, with the environment its PyInstaller bundle sets), with the same Decky from source. Only that plugin: the
program of compat-native, in Python, does not answer there, and a second copy (below) changes what the others see.

In this test (not on a device: checked on the Legion) the released PluginLoader sometimes starts a second copy of itself
when it restarts steamwebhelper; that copy loads every plugin, cannot take the port and stops them again. When the
loader's log shows it, the steps of that copy are left out: one `main`, `unload` pair before the real ones per copy.
"""

import json

RUST, FOLDER = "DRL Compat Rust", "compat-rust"


def rust_part(result: dict) -> dict:
    steps = result["lifecycle"].get(FOLDER, [])
    for _ in range(result["log"]["extra_starts"]):
        if steps[:3] == ["main", "unload", "main"]:
            steps = steps[2:]
    return {
        "calls": {k: v for k, v in result.items() if k.startswith("rust_")},
        "plugin": [p for p in result["plugins"] if p.get("name") == RUST],
        "lifecycle": steps,
        "files": [p for p in result["tree"] if FOLDER in p],
        "events": [e for e in result["events"] if RUST in json.dumps(e)],
        "leftovers": result["leftovers"],
    }  # its lifecycle shows it stopped in time; Decky's own kills of Python plugins (#975) are not its business


def extra_starts(log: str) -> int:
    """How many copies of the loader started besides the real one and gave up for want of the port."""
    starts = log.count("Starting Decky version")
    return starts - 1 if starts > 1 and "address already in use" in log else 0
