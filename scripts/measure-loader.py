#!/usr/bin/env python3
"""Measure a plugin loader service on a SteamOS device: stop and start time, memory and idle CPU.

Run as root on the device, with the loader installed and running:

    sudo python3 measure-loader.py --unit plugin_loader --label "Decky <its version>" --runs 3 [--no-plugins]

Each run stops the service (stop time), starts it and waits until 127.0.0.1:1337 answers (ready) and until every
enabled plugin is logged as loaded (plugins), lets it settle, then reads the memory of every process in the
service's cgroup (PSS, so shared pages count once) and its CPU use over a quiet window. --no-plugins disables every
plugin in ~/homebrew/settings/loader.json for the measurement and puts the list back afterwards; --disable NAME
leaves out one more plugin (to compare the same plugin set on two loaders). One JSON line per run, then a summary
with medians, go to stdout. Standard library only.

The panel is measured too: from `systemctl start` until Steam's reloaded page lists every enabled plugin (panel), and
the JavaScript heap of Steam's page after the settling time.

--install MB measures the loader's peak memory (VmHWM of its main process) while it installs a test plugin of MB
megabytes, served from this device, and removes the plugin afterwards. With --count N it installs N such plugins in one
request, as "Update all" does.

--calls N measures plugin calls instead: it adds a small test plugin, restarts the loader, and times N calls one
after another from Steam's own page (the panel's connection), through Chrome's debugging port. The plugin is removed
and the loader restarted at the end.
"""

import argparse
import base64
import hashlib
import http.server
import json
import os
import shutil
import socket
import statistics
import struct
import subprocess
import sys
import threading
import time
import urllib.request
import zipfile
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
    return sum(1 for line in log.splitlines() if "]: Loaded " in line or line.startswith("core: Loaded "))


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


def process_ticks(cg: Path, proc: Path = Path("/proc")) -> dict[str, tuple[str, int]]:
    """Each process of the service: its command and the CPU time it has used, in clock ticks."""
    found = {}
    for pid in (cg / "cgroup.procs").read_text().split():
        try:
            stat = (proc / pid / "stat").read_text()
            command = (proc / pid / "cmdline").read_bytes().replace(b"\0", b" ").decode(errors="replace").strip()
        except OSError:  # it ended meanwhile
            continue
        # the name in parentheses may have spaces and parentheses of its own; utime and stime are fields 14 and 15
        name, rest = stat[stat.index("(") + 1:stat.rindex(")")], stat[stat.rindex(")") + 1:].split()
        found[pid] = (command[:80] or name, int(rest[11]) + int(rest[12]))
    return found


def cpu_by_process(before: dict, after: dict, seconds: float, ticks_per_second: int) -> list[dict]:
    """Percent of one core of each process that used any between the two readings, the busiest first."""
    used = [(command, ticks - before[pid][1]) for pid, (command, ticks) in after.items() if pid in before]
    return [{"process": command, "pct": round(ticks / ticks_per_second / seconds * 100, 2)}
            for command, ticks in sorted(used, key=lambda u: -u[1]) if ticks > 0]


def run_once(unit: str, expected: int, settle: int, window: int) -> dict:
    t = time.monotonic()
    subprocess.run(["systemctl", "stop", unit], check=True)
    stop_s = round(time.monotonic() - t, 2)
    time.sleep(3)

    mark_page()
    since = time.time() - 1
    t, started = time.monotonic(), time.time()
    subprocess.run(["systemctl", "start", unit], check=True)
    ready_s = wait(ready, t)
    plugins_s = wait(lambda: loaded_count(unit, since) >= expected, t) if expected else ready_s
    panel_s = panel_time(expected, started, t)

    time.sleep(settle)
    cg = cgroup(unit)
    mem = memory(cg)
    try:  # Steam's page: what the panel and the plugins keep there, with what DevTools keeps for the loader
        heap = round(evaluate("window.gc?.(); performance.memory.usedJSHeapSize", 10) / 2**20, 1)
    except (OSError, RuntimeError, StopIteration, KeyError, TypeError, ValueError):
        heap = None
    before, u0, w0 = process_ticks(cg), cpu_usec(cg), time.monotonic()
    time.sleep(window)
    cpu = (cpu_usec(cg) - u0) / ((time.monotonic() - w0) * 1e6) * 100
    processes = cpu_by_process(before, process_ticks(cg), time.monotonic() - w0, os.sysconf("SC_CLK_TCK"))
    return {"stop_s": stop_s, "ready_s": ready_s, "plugins_s": plugins_s, "panel_s": panel_s, "steam_heap_mib": heap, **mem, "cpu_idle_pct": round(cpu, 2),
            "cpu_by_process": processes}


CALL_PLUGIN = "DRL Call Latency"
CALL_PLUGIN_FILES = {
    "plugin.json": json.dumps({"name": CALL_PLUGIN, "author": "DeckyReloaded", "flags": [], "api_version": 1}),
    "package.json": json.dumps({"name": "drl-call-latency", "version": "1.0.0", "type": "module"}),
    "main.py": "class Plugin:\n    async def echo(self, value):\n        return value\n",
    "dist/index.js": f"export default () => ({{ name: {json.dumps(CALL_PLUGIN)}, content: null, icon: null }});\n",
}
CALL_JS = """(async () => {
  const b = window.DeckyBackend, plugin = %(plugin)s, n = %(n)d;
  const echo = (v) => b.call('loader/call_plugin_method', plugin, 'echo', v);
  const stats = (t) => {
    t.sort((x, y) => x - y);
    const at = (p) => +t[Math.min(t.length - 1, Math.floor(t.length * p))].toFixed(2);
    return { n: t.length, p50: at(0.5), p95: at(0.95), p99: at(0.99), mean: +(t.reduce((x, y) => x + y) / t.length).toFixed(3) };
  };
  const serial = async (count, call) => {
    const t = [];
    for (let i = 0; i < count; i++) { const s = performance.now(); await call(); t.push(performance.now() - s); }
    return stats(t);
  };
  await serial(50, () => echo(1));
  const out = { ping_ms: await serial(n, () => b.call('utilities/ping')), echo_ms: await serial(n, () => echo(1)) };
  const big = 'x'.repeat(100000);
  out.echo_100kb_ms = await serial(Math.ceil(n / 10), () => echo(big));
  const s = performance.now();
  await Promise.all(Array.from({ length: n }, (_, i) => echo(i)));
  out.parallel_calls_per_s = Math.round(n / (performance.now() - s) * 1000);
  const first = [];
  for (let i = 0; i < 5; i++) {
    const started = new Promise((r) => {
      const l = b.addEventListener('loader/import_plugin', (name) => {
        if (name === plugin) { b.removeEventListener('loader/import_plugin', l); r(); }
      });
    });
    await b.call('loader/reload_plugin', plugin);
    await started;
    const t = performance.now(); await echo(1); first.push(performance.now() - t);
  }
  out.first_call_after_start_ms = stats(first);
  return out;
})()"""


def evaluate(js: str, timeout: int = 300):
    """Runs JS in Steam's SharedJSContext over the debugging port and returns its (awaited) value."""
    with urllib.request.urlopen("http://127.0.0.1:8080/json", timeout=5) as res:
        tab = next(t for t in json.load(res) if t["title"] == "SharedJSContext")
    path = "/" + tab["webSocketDebuggerUrl"].split("/", 3)[3]
    with socket.create_connection(("127.0.0.1", 8080), timeout=timeout) as s:
        key = base64.b64encode(os.urandom(16)).decode()
        s.sendall(f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:8080\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                  f"Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n".encode())
        f = s.makefile("rb")
        if b"101" not in f.readline():
            raise RuntimeError("the debugging port refused the connection")
        while f.readline() not in (b"\r\n", b""):
            pass
        data = json.dumps({"id": 1, "method": "Runtime.evaluate", "params": {
            "expression": js, "awaitPromise": True, "returnByValue": True}}).encode()
        mask = os.urandom(4)
        s.sendall(struct.pack("!BBH", 0x81, 0x80 | 126, len(data)) + mask
                  + bytes(c ^ mask[i % 4] for i, c in enumerate(data)))
        text = b""
        while True:
            head, size = f.read(2)
            size &= 0x7F
            if size == 126:
                size, = struct.unpack("!H", f.read(2))
            elif size == 127:
                size, = struct.unpack("!Q", f.read(8))
            payload = f.read(size)
            if head & 0x0F > 2:
                continue  # ping or close
            text += payload
            if not head & 0x80:
                continue
            msg, text = json.loads(text), b""
            if msg.get("id") == 1:
                result = msg["result"]
                if "exceptionDetails" in result:
                    raise RuntimeError(json.dumps(result["exceptionDetails"])[:500])
                return result["result"].get("value")


def mark_page() -> None:
    """Marks Steam's page, so that the loader's start is seen by the page reloading."""
    try:
        evaluate("window.__drlMeasure = 1", 5)
    except (OSError, RuntimeError, StopIteration, KeyError, TypeError, ValueError):
        pass  # no page: nothing old to tell apart


# Waits in the page for up to 2 s; null on the old (marked) page, 0 when not ready yet, else the time it was ready.
PANEL_JS = """new Promise((resolve) => {
  const until = Date.now() + 2000;
  const check = () => {
    if (window.__drlMeasure) return resolve(null);
    if (window.DeckyPluginLoader && window.DeckyPluginLoader.plugins.length >= %d) return resolve(Date.now());
    if (Date.now() > until) return resolve(0);
    setTimeout(check, 10);
  };
  check();
})"""


def panel_time(expected: int, started: float, t: float) -> float | None:
    """Seconds from `started` until the reloaded page lists `expected` plugins."""
    while time.monotonic() - t < TIMEOUT:
        try:
            ready_ms = evaluate(PANEL_JS % expected, 10)
        except (OSError, RuntimeError, StopIteration, KeyError, TypeError, ValueError):
            ready_ms = None  # the page is reloading
        if ready_ms:
            return round(ready_ms / 1000 - started, 2)
        time.sleep(0.05)
    return None


def panel_ready() -> bool:
    try:
        return bool(evaluate(f"!!window.DeckyPluginLoader?.plugins?.some((p) => p.name === {json.dumps(CALL_PLUGIN)})", 5))
    except (OSError, RuntimeError, StopIteration, KeyError, TypeError, ValueError):
        return False  # Steam's page is reloading


def measure_calls(unit: str, label: str, n: int, runs: int, settle: int) -> None:
    folder = PLUGINS / "drl-call-latency"
    if folder.exists():
        sys.exit(f"{folder} already exists: left by an earlier run? Remove it first")
    try:
        for name, text in CALL_PLUGIN_FILES.items():
            (folder / name).parent.mkdir(parents=True, exist_ok=True)
            (folder / name).write_text(text, encoding="utf-8")
        subprocess.run(["systemctl", "restart", unit], check=True)
        if wait(panel_ready, time.monotonic()) is None:
            sys.exit("the test plugin did not show up in Steam's page")
        time.sleep(settle)
        for i in range(runs):
            result = evaluate(CALL_JS % {"plugin": json.dumps(CALL_PLUGIN), "n": n})
            print(json.dumps({"label": label, "unit": unit, "run": i + 1, "machine": os.uname().machine, **result}), flush=True)
    finally:
        shutil.rmtree(folder, ignore_errors=True)
        for leftover in ("settings", "data", "logs"):
            shutil.rmtree(HOME / "homebrew" / leftover / folder.name, ignore_errors=True)
        subprocess.run(["systemctl", "restart", unit], check=True)


INSTALL_PLUGIN = "DRL Install Size"

INSTALL_JS = """(async () => {
  const id = new Promise((resolve) => {
    const take = (...args) => {
      DeckyBackend.removeEventListener(%(event)s, take);
      resolve(args[%(at)d]);
    };
    DeckyBackend.addEventListener(%(event)s, take);
  });
  await %(call)s;
  const request = await id;
  await new Promise((r) => setTimeout(r, 5000)); // the install window looks into the file first, as when a user reads it
  const start = Date.now();
  await DeckyBackend.call('drl/confirm_install', request, []);
  return Date.now() - start;
})()"""


def peak_mib(unit: str) -> float:
    pid = sh("systemctl", "show", "-p", "MainPID", "--value", unit).strip()
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith("VmHWM:"):
            return round(int(line.split()[1]) / 1024, 1)
    raise ValueError("no VmHWM")


def measure_install(unit: str, label: str, mb: int, runs: int, settle: int, count: int = 1) -> None:
    work = Path("/tmp/drl-measure-install")
    folders = [PLUGINS / f"drl-install-size{i or ''}" for i in range(count)]
    names = [f"{INSTALL_PLUGIN}{f' {i}' if i else ''}" for i in range(count)]
    if work.exists() or any(f.exists() for f in folders):
        sys.exit(f"{work} or {folders[0]}… already exists: left by an earlier run? Remove it first")
    expected = len([n for n in plugin_names() if n not in read_settings().get("disabled_plugins", [])])
    server = None
    try:
        work.mkdir()
        digests = []
        for folder, name in zip(folders, names):
            zip_path = work / f"{folder.name}.zip"
            with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_STORED) as z:
                z.writestr(f"{folder.name}/plugin.json", json.dumps(
                    {"name": name, "author": "DeckyReloaded", "flags": [], "api_version": 1}))
                z.writestr(f"{folder.name}/main.py", "class Plugin:\n    pass\n")
                z.writestr(f"{folder.name}/data.bin", os.urandom(mb * 1024 * 1024))  # does not compress
            digests.append(hashlib.sha256(zip_path.read_bytes()).hexdigest())

        handler = lambda *a: http.server.SimpleHTTPRequestHandler(*a, directory=str(work))  # noqa: E731
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        urls = [f"http://127.0.0.1:{server.server_address[1]}/{f.name}.zip" for f in folders]
        if count == 1:
            call = (f"DeckyBackend.call('utilities/install_plugin', {json.dumps(urls[0])}, {json.dumps(names[0])}, '1.0.0', "
                    f"{json.dumps(digests[0])}, 0)")
            event, at = "loader/add_plugin_install_prompt", 2
        else:
            requests = [{"artifact": u, "name": n, "version": "1.0.0", "hash": h, "install_type": 0}
                        for u, n, h in zip(urls, names, digests)]
            call = f"DeckyBackend.call('utilities/install_plugins', {json.dumps(requests)})"
            event, at = "loader/add_multiple_plugins_install_prompt", 0

        for i in range(runs):
            mark_page()
            t, started = time.monotonic(), time.time()
            subprocess.run(["systemctl", "restart", unit], check=True)
            panel_time(expected, started, t)
            time.sleep(settle)
            before = peak_mib(unit)
            install_ms = evaluate(INSTALL_JS % {"call": call, "event": json.dumps(event), "at": at})
            after = peak_mib(unit)
            for name in names:
                evaluate(f"DeckyBackend.call('utilities/uninstall_plugin', {json.dumps(name)})")
            print(json.dumps({"label": label, "unit": unit, "run": i + 1, "machine": os.uname().machine, "zip_mib": mb,
                              "plugins": count,
                              "install_ms": install_ms, "peak_before_mib": before, "peak_after_mib": after,
                              "peak_rise_mib": round(after - before, 1)}), flush=True)
    finally:
        if server:
            server.shutdown()
        shutil.rmtree(work, ignore_errors=True)
        for folder in folders:
            shutil.rmtree(folder, ignore_errors=True)
            for leftover in ("settings", "data", "logs"):
                shutil.rmtree(HOME / "homebrew" / leftover / folder.name, ignore_errors=True)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--unit", required=True, help="plugin_loader or decky-reloaded")
    ap.add_argument("--label", required=True)
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--settle", type=int, default=60, help="seconds after start before measuring memory")
    ap.add_argument("--window", type=int, default=60, help="seconds of idle CPU measurement")
    ap.add_argument("--no-plugins", action="store_true")
    ap.add_argument("--disable", action="append", default=[], help="plugin name to leave out")
    ap.add_argument("--calls", type=int, default=0, metavar="N", help="measure the latency of N plugin calls instead")
    ap.add_argument("--install", type=int, default=0, metavar="MB", help="measure peak memory installing MB instead")
    ap.add_argument("--count", type=int, default=1, metavar="N", help="with --install: N plugins in one request")
    args = ap.parse_args()
    if os.geteuid() != 0:
        sys.exit("run as root")
    if sh("systemctl", "is-active", args.unit).strip() != "active":
        sys.exit(f"{args.unit} is not running")
    if args.calls:
        measure_calls(args.unit, args.label, args.calls, args.runs, args.settle)
        return 0
    if args.install:
        measure_install(args.unit, args.label, args.install, args.runs, args.settle, args.count)
        return 0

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

    keys = ["stop_s", "ready_s", "plugins_s", "panel_s", "steam_heap_mib", "processes", "pss_mib", "rss_mib", "cgroup_mib", "cpu_idle_pct"]
    print(json.dumps({"label": args.label, "unit": args.unit, "plugins": expected, "runs": len(results),
                      "machine": os.uname().machine, **{k: median(k) for k in keys}}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
