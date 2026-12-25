"""Probe shared by the contract test plugins; run.py copies it into each plugin's py_modules."""

import multiprocessing
import os
import sys

ENV_KEYS = [
    "HOME", "USER", "DECKY_VERSION", "DECKY_USER", "DECKY_USER_HOME", "DECKY_HOME",
    "DECKY_PLUGIN_SETTINGS_DIR", "DECKY_PLUGIN_RUNTIME_DIR", "DECKY_PLUGIN_LOG_DIR",
    "DECKY_PLUGIN_DIR", "DECKY_PLUGIN_NAME", "DECKY_PLUGIN_VERSION", "DECKY_PLUGIN_AUTHOR",
    "DECKY_PLUGIN_LOG",
]


def lifecycle(event: str) -> None:
    folder = os.environ.get("DECKY_PLUGIN_SETTINGS_DIR", "")
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, "lifecycle.log"), "a", encoding="utf-8") as f:
        f.write(event + "\n")


def _importable(name: str) -> bool:
    try:
        __import__(name)
        return True
    except Exception:
        return False


def probe(module_name: str) -> dict:
    import decky

    plugin_dir = os.environ.get("DECKY_PLUGIN_DIR", "")
    return {
        "env": {k: os.environ.get(k) for k in ENV_KEYS},
        "decky": {k: getattr(decky, k, None) for k in ENV_KEYS + ["__version__"]},
        "decky_functions": sorted(
            n for n in ("emit", "migrate_any", "migrate_settings", "migrate_runtime", "migrate_logs")
            if callable(getattr(decky, n, None))
        ),
        "decky_logger": type(getattr(decky, "logger", None)).__name__,
        "decky_plugin_alias": sys.modules.get("decky_plugin") is sys.modules.get("decky"),
        "module_name": module_name,
        "is_root": os.geteuid() == 0,
        "py_modules_on_path": os.path.realpath(os.path.join(plugin_dir, "py_modules")) in map(os.path.realpath, sys.path),
        # plugins look for ~/homebrew/settings from their own file, and that is not always below ~/homebrew
        "settings_from_own_file": os.path.realpath(os.path.join(os.path.dirname(__file__), "../../../settings"))
        == os.path.realpath(os.path.join(os.environ.get("DECKY_HOME", ""), "settings")),
        "plugin_dir_on_path": plugin_dir in sys.path,
        "legacy_imports": {n: _importable(n) for n in ("helpers", "settings", "localplatform")},
        "start_method": multiprocessing.get_start_method(allow_none=True),
        "python": list(sys.version_info[:2]),
    }
