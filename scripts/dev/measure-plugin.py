#!/usr/bin/env python3
"""One installed plugin's backend on a device with DeckyReloaded or Decky Loader, in Game Mode (as root, next to measure-loader.py):

    sudo python3 measure-plugin.py --plugin "CSS Loader" --method get_themes --legacy --label python
    sudo python3 measure-plugin.py --plugin "Decky Vibrance HDR" --method get_state --label python
    sudo python3 measure-plugin.py --plugin "Example Plugin" --method add --args "[1, 2]" --label shim

Each run reloads the plugin from the panel (`loader/reload_plugin`) and takes:
- `start_ms`: from the reload until the new backend first answers the method (the panel's import included, the same
  for both backends);
- after --settle seconds, `pss_mib` and `processes` of the plugin's process and what it started (PSS: shared pages
  count once), each process's PSS in `pss_by_process` (on Decky a backend in Rust is drl-plugin's main.py and the
  binary), and `rss_mib`;
- `cpu_pct`: their CPU time over the next --window seconds, in % of one core, with the device idle;
- `call_ms`: --calls calls of the method one after another, middle and 95 %.

The method must only read: it is called hundreds of times. One JSON line per run, then one with the middle values.
"""
import argparse
import importlib.util
import json
import os
import statistics
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("measure_loader", HERE / "measure-loader.py")
assert spec and spec.loader
ml = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ml)

TICK = os.sysconf("SC_CLK_TCK")

START_JS = """(async () => {
  const b = window.DeckyBackend, plugin = %(plugin)s;
  const call = () => %(legacy)s
    ? b.call('loader/call_legacy_plugin_method', plugin, %(method)s, {})
    : b.call('loader/call_plugin_method', plugin, %(method)s, ...%(args)s);
  const imported = new Promise((r) => {
    const l = b.addEventListener('loader/import_plugin', (name) => {
      if (name === plugin) { b.removeEventListener('loader/import_plugin', l); r(); }
    });
  });
  const s = performance.now();
  await b.call('loader/reload_plugin', plugin);
  await imported;  // the new process runs: reloading answers before it is started
  for (let i = 0; i < 2000; i++) {
    try { await call(); return performance.now() - s; } catch (e) { await new Promise((r) => setTimeout(r, 5)); }
  }
  return null;
})()"""

CALLS_JS = """(async () => {
  const b = window.DeckyBackend, plugin = %(plugin)s, n = %(n)d;
  const call = () => %(legacy)s
    ? b.call('loader/call_legacy_plugin_method', plugin, %(method)s, {})
    : b.call('loader/call_plugin_method', plugin, %(method)s, ...%(args)s);
  for (let i = 0; i < 20; i++) await call();
  const t = [];
  for (let i = 0; i < n; i++) { const s = performance.now(); await call(); t.push(performance.now() - s); }
  t.sort((x, y) => x - y);
  return { p50: +t[Math.floor(n / 2)].toFixed(2), p95: +t[Math.floor(n * 0.95)].toFixed(2) };
})()"""


def children(pid: int) -> list[int]:
    out = subprocess.run(["pgrep", "-P", str(pid)], capture_output=True, text=True).stdout
    return [int(p) for p in out.split()]


def processes(folder: str) -> list[int]:
    """The plugin's processes and everything below them: those whose program or command line is in the plugin's
    folder (a fork of DeckyReloaded's plugin host names it, a backend in Rust is a program there). On Decky Loader a
    backend in Rust runs under drl-plugin's main.py in a fork of PluginLoader: that parent, whose only child it is,
    counts too. A Python plugin on Decky Loader is not found (its process is PluginLoader's fork, named nowhere)."""
    paths = {str(ml.PLUGINS / folder) + "/", os.path.realpath(ml.PLUGINS / folder) + "/"}
    loaders = {int(ml.sh("systemctl", "show", "-p", "MainPID", "--value", u) or 0)
               for u in ("decky-reloaded", "plugin_loader")} | {0, 1}
    top = set()
    for pid in map(int, filter(str.isdigit, os.listdir("/proc"))):
        try:
            exe = os.readlink(f"/proc/{pid}/exe")
            cmdline = Path(f"/proc/{pid}/cmdline").read_bytes().replace(b"\0", b" ").decode(errors="replace")
            parent = int(Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[1])
            parent_cmd = Path(f"/proc/{parent}/cmdline").read_bytes().decode(errors="replace")
        except (OSError, ValueError):
            continue
        if any(exe.startswith(p) or p in cmdline for p in paths):
            top.add(pid)
            if parent not in loaders and "plugin host" not in parent_cmd and children(parent) == [pid]:
                top.add(parent)  # main.py's process has only the binary below it
    found, todo = set(), list(top)
    while todo:
        pid = todo.pop()
        if pid not in found:
            found.add(pid)
            todo += children(pid)
    return sorted(found)


def name(pid: int) -> str:
    try:
        return Path(os.readlink(f"/proc/{pid}/exe")).name
    except OSError:
        return "?"


def kib(pid: int, field: str, file: str) -> int:
    try:
        for line in Path(f"/proc/{pid}/{file}").read_text().splitlines():
            if line.startswith(field + ":"):
                return int(line.split()[1])
    except OSError:
        pass
    return 0


def cpu_ticks(pids: list[int]) -> int:
    total = 0
    for pid in pids:
        try:
            fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
            total += int(fields[11]) + int(fields[12])  # utime, stime
        except OSError:
            pass
    return total


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--plugin", required=True, help="the plugin's name")
    ap.add_argument("--method", required=True, help="a method that only reads")
    ap.add_argument("--legacy", action="store_true", help="API 0: called with named arguments")
    ap.add_argument("--args", default="[]", help="the method's arguments, a JSON list (API 1)")
    ap.add_argument("--label", required=True)
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--settle", type=int, default=30)
    ap.add_argument("--window", type=int, default=60)
    ap.add_argument("--calls", type=int, default=300)
    args = ap.parse_args()
    folder = next(p.name for p in ml.PLUGINS.iterdir()
                  if (p / "plugin.json").is_file() and json.loads((p / "plugin.json").read_text()).get("name") == args.plugin)
    fill = {"plugin": json.dumps(args.plugin), "method": json.dumps(args.method), "legacy": json.dumps(args.legacy),
            "args": json.dumps(json.loads(args.args))}
    runs = []
    for i in range(args.runs):
        start_ms = ml.evaluate(START_JS % fill)
        time.sleep(args.settle)
        pids = processes(folder)
        each = {f"{name(p)}:{p}": round(kib(p, "Pss", "smaps_rollup") / 1024, 1) for p in pids}
        pss = sum(kib(p, "Pss", "smaps_rollup") for p in pids)
        rss = sum(kib(p, "VmRSS", "status") for p in pids)
        before = cpu_ticks(pids)
        time.sleep(args.window)
        cpu = (cpu_ticks(pids) - before) / TICK / args.window * 100
        calls = ml.evaluate(CALLS_JS % {**fill, "n": args.calls})
        run = {"label": args.label, "plugin": args.plugin, "run": i + 1, "start_ms": round(start_ms or -1, 1),
               "processes": len(pids), "pss_by_process": each, "pss_mib": round(pss / 1024, 1), "rss_mib": round(rss / 1024, 1),
               "cpu_pct": round(cpu, 2), "call_ms": calls}
        runs.append(run)
        print(json.dumps(run), flush=True)
    middle = {k: statistics.median(r[k] for r in runs) for k in ("start_ms", "processes", "pss_mib", "rss_mib", "cpu_pct")}
    middle["call_p50_ms"] = statistics.median(r["call_ms"]["p50"] for r in runs)
    middle["call_p95_ms"] = statistics.median(r["call_ms"]["p95"] for r in runs)
    print(json.dumps({"label": args.label, "plugin": args.plugin, "runs": args.runs, **middle}), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
