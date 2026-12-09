#!/usr/bin/env python3
"""Measure a plugin loader service on a SteamOS device: stop and start time, memory and idle CPU.

Run as root on the device, with the loader installed and running:

    sudo python3 measure-loader.py --unit plugin_loader --label "Decky 3.3.1" --runs 3 [--no-plugins]

Each run stops the service (stop time), starts it and waits until 127.0.0.1:1337 answers (ready) and until every
enabled plugin is logged as loaded (plugins), lets it settle, then reads the memory of every process in the
service's cgroup (PSS, so shared pages count once) and its CPU use over a quiet window. --no-plugins disables every
plugin in ~/homebrew/settings/loader.json for the measurement and puts the list back afterwards; --disable NAME
leaves out one more plugin (to compare the same plugin set on two loaders). One JSON line per run, then a summary
with medians, go to stdout. Standard library only.
"""

import argparse
import json
import os
import statistics
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

HOME = Path(os.environ.get("MEASURE_HOME", "/home/deck"))
SETTINGS = HOME / "homebrew/settings/loader.json"
PLUGINS = HOME / "homebrew/plugins"
READY_URL = "http://127.0.0.1:1337/auth/token"
TIMEOUT = 180


def sh(*cmd: str) -> str:
    return subprocess.run(cmd, check=True, capture_output=True, text=True).stdout


def plugin_names() -> list[str]:
    names = []
    for meta in sorted(PLUGINS.glob("*/plugin.json")):
        try:
            names.append(json.loads(meta.read_text(encoding="utf-8"))["name"])
        except (OSError, ValueError, KeyError):
            pass
    return names


def read_settings() -> dict:
    return json.loads(SETTINGS.read_text(encoding="utf-8")) if SETTINGS.exists() else {}


def write_disabled(disabled: list[str]) -> None:
    """Rewrites only disabled_plugins, keeping the file's owner and mode (the loader is stopped meanwhile)."""
    data = read_settings()
    data["disabled_plugins"] = disabled
    st = (SETTINGS if SETTINGS.exists() else SETTINGS.parent).stat()  # no loader.json yet: owner of its folder
    SETTINGS.write_text(json.dumps(data, indent=4), encoding="utf-8")
    os.chown(SETTINGS, st.st_uid, st.st_gid)
    os.chmod(SETTINGS, st.st_mode & 0o666)


def cgroup(unit: str) -> Path:
    group = sh("systemctl", "show", "-p", "ControlGroup", "--value", unit).strip()
    return Path("/sys/fs/cgroup") / group.lstrip("/")


def loaded_count(unit: str, since: float) -> int:
    log = sh("journalctl", "-u", unit, "--since", f"@{since:.0f}", "-o", "cat", "--no-pager")
    return sum(1 for line in log.splitlines() if "]: Loaded " in line)


def ready() -> bool:
    try:
        with urllib.request.urlopen(READY_URL, timeout=2) as res:
            return res.status == 200
    except OSError:
        return False


def wait(check, start: float) -> float | None:
    while time.monotonic() - start < TIMEOUT:
        if check():
            return round(time.monotonic() - start, 2)
        time.sleep(0.1)
    return None


def memory(cg: Path) -> dict:
    pss = rss = 0
    pids = [int(p) for p in (cg / "cgroup.procs").read_text().split()]
    for pid in pids:
        try:
            for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
                if line.startswith("Pss:"):
                    pss += int(line.split()[1])
                elif line.startswith("Rss:"):
                    rss += int(line.split()[1])
        except OSError:
            pass  # the process ended meanwhile
    current = int((cg / "memory.current").read_text()) // 1024
    return {"processes": len(pids), "pss_mib": round(pss / 1024, 1), "rss_mib": round(rss / 1024, 1),
            "cgroup_mib": round(current / 1024, 1)}


def cpu_usec(cg: Path) -> int:
    for line in (cg / "cpu.stat").read_text().splitlines():
        if line.startswith("usage_usec"):
            return int(line.split()[1])
    raise ValueError("no usage_usec in cpu.stat")


def run_once(unit: str, expected: int, settle: int, window: int) -> dict:
    t = time.monotonic()
    subprocess.run(["systemctl", "stop", unit], check=True)
    stop_s = round(time.monotonic() - t, 2)
    time.sleep(3)

    since = time.time() - 1
    t = time.monotonic()
    subprocess.run(["systemctl", "start", unit], check=True)
    ready_s = wait(ready, t)
    plugins_s = wait(lambda: loaded_count(unit, since) >= expected, t) if expected else ready_s

    time.sleep(settle)
    cg = cgroup(unit)
    mem = memory(cg)
    u0, w0 = cpu_usec(cg), time.monotonic()
    time.sleep(window)
    cpu = (cpu_usec(cg) - u0) / ((time.monotonic() - w0) * 1e6) * 100
    return {"stop_s": stop_s, "ready_s": ready_s, "plugins_s": plugins_s, **mem, "cpu_idle_pct": round(cpu, 2)}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--unit", required=True, help="plugin_loader or decky-reloaded")
    ap.add_argument("--label", required=True)
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--settle", type=int, default=60, help="seconds after start before measuring memory")
    ap.add_argument("--window", type=int, default=60, help="seconds of idle CPU measurement")
    ap.add_argument("--no-plugins", action="store_true")
    ap.add_argument("--disable", action="append", default=[], help="plugin name to leave out")
    args = ap.parse_args()
    if os.geteuid() != 0:
        sys.exit("run as root")
    if sh("systemctl", "is-active", args.unit).strip() != "active":
        sys.exit(f"{args.unit} is not running")

    original = read_settings().get("disabled_plugins", [])
    names = plugin_names()
    disabled = sorted(set(names if args.no_plugins else original) | set(args.disable))
    expected = len([n for n in names if n not in disabled])
    results = []
    try:
        if disabled != original:
            subprocess.run(["systemctl", "stop", args.unit], check=True)
            write_disabled(disabled)
            subprocess.run(["systemctl", "start", args.unit], check=True)
            wait(ready, time.monotonic())
        for i in range(args.runs):
            r = run_once(args.unit, expected, args.settle, args.window)
            print(json.dumps({"run": i + 1, **r}), flush=True)
            results.append(r)
    finally:
        if read_settings().get("disabled_plugins", []) != original:
            subprocess.run(["systemctl", "stop", args.unit], check=True)
            write_disabled(original)
            subprocess.run(["systemctl", "start", args.unit], check=True)

    def median(key):
        values = [r[key] for r in results if r[key] is not None]
        return statistics.median(values) if values else None

    keys = ["stop_s", "ready_s", "plugins_s", "processes", "pss_mib", "rss_mib", "cgroup_mib", "cpu_idle_pct"]
    print(json.dumps({"label": args.label, "unit": args.unit, "plugins": expected, "runs": len(results),
                      "machine": os.uname().machine, **{k: median(k) for k in keys}}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
