"""One real plugin through one loader, inside the sandbox of full.py (docs/design/full-compat-test.md).

    full_probe.py <plugin.zip> <plugin name> <version> <out.json> <kept loader log> -- <loader command…>
"""

import asyncio
import hashlib
import json
import os
import pwd
import re
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import aiohttp

sys.path.insert(0, str(Path(__file__).resolve().parent))
from run import Client, free_port, installed_layout, normalize, stop, wait_http  # noqa: E402

MISSING = "drl_compat_missing_method"  # no plugin has it, so the plugin's own process must answer with an error
SETTLE = float(os.environ.get("DRL_FULL_SETTLE", "5"))  # seconds a plugin gets for `_main`
# Decky takes the empty line at the end of a plugin's socket for a message; by chance, with any plugin.
END_OF_SOCKET = re.compile(r'File "/media/stage/decky/.*, in on_new_message\n +data = loads\(message\)\n')
HELPERS = ("multiprocessing", "(plugin host)", "full_probe.py", "/media/")  # loader and test processes, not the plugin's


def processes() -> dict[int, tuple[int, str]]:
    """{pid: (parent, command line)}"""
    out = {}
    for entry in os.listdir("/proc"):
        if entry.isdigit():
            try:
                cmd = Path(f"/proc/{entry}/cmdline").read_bytes().replace(b"\0", b" ").decode(errors="replace").strip()
                state, parent = Path(f"/proc/{entry}/stat").read_text(errors="replace").rpartition(")")[2].split()[:2]
            except OSError:
                continue
            if cmd and state != "Z":
                out[int(entry)] = (int(parent), cmd)
    return out


def backends(plugins: Path) -> set[int]:
    """Plugin processes: the loader titles them `<name> (<path>/main.py)`. A backend in Rust, which DeckyReloaded runs in
    the place of that process, is the program in the plugin's folder that its host started. On Decky such a plugin can
    turn that process into `<path>/<program> relay`, which starts the backend."""
    all = processes()
    titled = {pid: parent for pid, (parent, cmd) in all.items()
              if re.search(rf"\({re.escape(str(plugins))}/.+/main\.py\)$", cmd)}
    native = {pid for pid, (parent, cmd) in all.items()
              if cmd.startswith(f"{plugins}/") and (cmd.endswith(" relay") or "(plugin host)" in all.get(parent, (0, ""))[1])}
    # A program the plugin starts carries the plugin's title for a moment, between fork and exec.
    return {pid for pid, parent in titled.items() if parent not in titled} | native


def others(plugins: Path) -> dict[int, str]:
    """{pid: name} of the programs the plugin started."""
    main = backends(plugins)
    title = f"({plugins}/"
    return {pid: os.path.basename(cmd.split()[0]) for pid, (_, cmd) in processes().items()
            if pid not in main and pid != 1 and title not in cmd and not any(h in cmd for h in HELPERS)}


async def settle(plugins: Path, old: set[int]) -> tuple[str, list[str]]:
    """Waits for the plugin's process, says whether it stayed and which of its programs ran for a second or longer
    (whether a shorter one is seen at all is chance). About staying: DeckyReloaded restarts a crashed one,
    Decky does not, so a process that ended once counts as dead on both."""
    end = time.monotonic() + 10
    while backends(plugins) & old and time.monotonic() < end:
        await asyncio.sleep(0.05)
    seen: set[int] = set()
    missed: set[int] = set()
    started: dict[tuple[int, str], float] = {}
    programs: set[str] = set()
    end = time.monotonic() + SETTLE
    while time.monotonic() < end:
        now = backends(plugins) - old
        if missed - now:  # twice: a process has no command line for a moment while it becomes another program
            return "dead", []
        missed = seen - now
        seen |= now
        running = others(plugins).items()
        started = {program: started.get(program, time.monotonic()) for program in running}
        programs.update(name for (_, name), since in started.items() if time.monotonic() - since >= 1)
        await asyncio.sleep(0.05)
    return "alive" if seen else "dead", sorted(programs)


def tree(root: Path) -> list[str]:
    """Paths under a folder; dates, times, long numbers and random ids in names are masked and then counted once."""
    return sorted({re.sub(r"[0-9a-f]{32}|\d{9,}|\d{4}-?\d\d-?\d\d(?:[T _.-]?\d\d[.:_-]?\d\d(?:[.:_-]?\d\d)?)?", "<n>",
                          str(p.relative_to(root))) for p in root.rglob("*") if "__pycache__" not in p.parts})


def exceptions(text: str, only_plugin: str = "") -> list[str]:
    """Exception types of the tracebacks in a log; with `only_plugin` those whose text names that folder."""
    found = set()
    # a failed call: Decky logs nothing of it (docs/compat/known-differences.md)
    text = re.sub(r"Method .* failed!\nTraceback \(most recent call last\):", "", text)
    for block in text.split("Traceback (most recent call last):")[1:]:
        lines = block.splitlines()
        last = next((i for i, line in enumerate(lines) if line and not line[0].isspace()), None)
        if last is None or (END_OF_SOCKET.search(block) and lines[last].startswith("json.decoder.JSONDecodeError")):
            continue
        if only_plugin in "\n".join(lines[:last]):
            found.add(re.split(r"[:\s]", lines[last], maxsplit=1)[0])
    return sorted(found)


async def exercise(base: str, token: str, plugins: Path, args) -> dict:
    zip_path, name, version = args
    r: dict = {}
    async with aiohttp.ClientSession() as s, s.ws_connect(f"{base}/ws?auth={token}", max_msg_size=0) as ws:
        c = Client(ws)

        async def state() -> list:
            res = await c.call("loader/get_plugins")
            return res.get("result", res)

        async def phase(key: str, old: set[int]) -> None:
            passive = not any(p.is_file() for p in plugins.glob("*/main.py"))  # HLTB has a folder of that name
            status, programs = ("passive", []) if passive else await settle(plugins, old)
            step = r[key] = {"backend": status, "plugins": await state()}
            if status == "dead":  # Decky never answers these, DeckyReloaded answers with an error (intended)
                return
            step["call"] = await c.call("loader/call_plugin_method", name, MISSING, timeout=8)
            step["legacy_call"] = await c.call("loader/call_legacy_plugin_method", name, MISSING, {}, timeout=8)
            step["programs"] = programs

        digest = hashlib.sha256(Path(zip_path).read_bytes()).hexdigest()
        r["request"] = await c.call("utilities/install_plugin", f"file://{zip_path}", name, version, digest, 0)
        await asyncio.sleep(0.2)
        prompt = [e for e in c.events if e["event"] == "loader/add_plugin_install_prompt"]
        r["install"] = await c.call("utilities/confirm_plugin_install", prompt[0]["args"][2], timeout=90)
        await phase("loaded", set())
        r["installed_files"] = hashlib.sha256("\n".join(tree(plugins)).encode()).hexdigest()
        for key, path, headers in (("esm", "dist/index.js", {}), ("iife", "frontend_bundle", {"X-Decky-Auth": token})):
            async with s.get(f"{base}/plugins/{name}/{path}", headers=headers) as res:
                body = await res.read()
                r[key] = [res.status, res.content_type, hashlib.sha256(body).hexdigest() if res.status == 200 else None]
        old = backends(plugins)
        r["reload"] = await c.call("loader/reload_plugin", name)
        await phase("reloaded", old)
        r["disable"] = await c.call("utilities/disable_plugin", name, timeout=30)
        r["disabled"] = {"plugins": await state(), "running": bool(backends(plugins))}
        r["enable"] = await c.call("utilities/enable_plugin", name, timeout=30)
        await phase("enabled", set())
        r["uninstall"] = await c.call("utilities/uninstall_plugin", name, timeout=30)
        await asyncio.sleep(1)
        r["uninstalled"] = {"plugins": await state(), "running": bool(backends(plugins)),
                            "programs": sorted(set(others(plugins).values()))}
        # Which events, not how many: a plugin may emit on a timer.
        r["events"] = sorted({e["args"][0]["event"] if e["event"] == "loader/plugin_event" else "! " + e["event"]
                              for e in c.events if not e["event"].startswith("drl/")})
        c.reader.cancel()
    return r


async def main() -> None:
    split = sys.argv.index("--")
    zip_path, name, version, out, kept_log = sys.argv[1:split]
    command = sys.argv[split + 1:]
    user = pwd.getpwnam(os.environ["DRL_FULL_USER"])
    user_home = Path(user.pw_dir)
    home = user_home / "homebrew"
    plugins = home / "plugins"
    plugins.mkdir(parents=True)
    (home / "services").mkdir()  # where Decky's service runs, and its plugins with it
    if os.geteuid() == 0:
        for path in (user_home, home, plugins, home / "services"):
            os.chown(path, user.pw_uid, user.pw_gid)
    cwd = home / "services"
    if Path(command[0]).name == "drl-core":  # as installed: its own folder and the plugins' files outside ~/homebrew
        installed = Path(tempfile.mkdtemp(prefix="drl-installed-"))
        installed.chmod(0o755)
        cwd = installed / "var"
        cwd.mkdir()
        plugins = installed_layout(home, installed / "beside")
        os.environ["DRL_PLUGINS_PATH"] = str(plugins)
    port = free_port()
    env = dict(os.environ, HOME=pwd.getpwuid(os.getuid()).pw_dir, UNPRIVILEGED_PATH=str(home),
               PRIVILEGED_PATH=str(home), UNPRIVILEGED_USER=user.pw_name, SERVER_PORT=str(port), LOG_LEVEL="INFO")
    if os.geteuid() != 0:
        # Without root the loader sees every plugin folder as wrongly owned and fixes it on each load; its own file
        # watcher takes that for a change and loads the plugin again, without end.
        env["CHOWN_PLUGIN_PATH"] = "0"
    log_path = Path(kept_log)
    with open(log_path, "wb") as log:
        proc = subprocess.Popen(command, env=env, stdout=log, stderr=subprocess.STDOUT, cwd=cwd,
                                start_new_session=True)
        base = f"http://127.0.0.1:{port}"
        try:
            result = await exercise(base, await wait_http(base, proc), plugins, (zip_path, name, version))
        finally:
            stopped = stop(proc) if proc.poll() is None else {"crashed": proc.returncode}
    result["stop"] = stopped
    result["after_stop"] = sorted(set(others(plugins).values()))
    text = log_path.read_text(errors="replace")
    result["errors"] = exceptions(text, str(plugins))
    result["failed"] = sorted(set(re.findall(r"Failed to (?:start|unload|uninstall)|Could not load|SHA-256 Mismatch"
                                             r"|Could not download remote binaries",
                                             text)))
    result["killed"] = "still alive 5 seconds" in text
    # SystemExit: how the loader itself ends a plugin
    result["plugin_log_errors"] = sorted({e for f in (home / "logs").rglob("*") if f.is_file()
                                          for e in exceptions(f.read_text(errors="replace"))} - {"SystemExit"})
    for kind in ("settings", "data", "logs"):  # DeckyReloaded removes the empty folders of an uninstalled plugin
        for folder in (p for p in (home / kind).glob("*/") if not p.is_symlink() and not any(p.iterdir())):
            folder.rmdir()
    result["files"] = sorted(tree(home) + ([f"plugins/{p}" for p in tree(plugins)] if (home / "plugins").is_symlink() else []))
    result["home_files"] = [p for p in tree(user_home) if not p.startswith("homebrew")]
    settings = home / "settings" / "loader.json"
    result["loader_settings"] = json.loads(settings.read_text()) if settings.exists() else None
    if result["loader_settings"]:
        result["loader_settings"].pop("drl_plugin_origins", None)  # only DeckyReloaded writes it
        result["loader_settings"].pop("branch", None)  # the update channel, by the loader's own version
    subs = [(str(plugins), "$HOMEBREW/plugins"), (str(home), "$HOMEBREW"), (str(user_home), "$USER_HOME"), (str(port), "<port>")]
    Path(out).write_text(json.dumps(normalize(result, subs), sort_keys=True), encoding="utf-8")


if __name__ == "__main__":
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    asyncio.run(main())
