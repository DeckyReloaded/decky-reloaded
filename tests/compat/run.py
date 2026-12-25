"""Backend contract test: runs a loader against the test plugins and records what plugins observe.

Linux only. The same run against unmodified Decky Loader gives the baseline; any other loader must
produce an identical normalized result.

    python run.py [--out result.json] [--compare] --core <drl-core>
    python run.py […] --released
    python run.py […] -- <command of another loader…>

With --core it is DeckyReloaded: the core with the Python host of this repository, which runs in this Python (needs
the packages in requirements.txt), in the folders the installer makes. --compare runs the newest stable Decky Loader
(scripts/decky_release.py) the same way first and compares; its result is kept until Decky or this test changes.
--released runs that Decky as released and compares the plugin in Rust (released_decky.py). Run as root (sudo -E) to
cover the root/non-root split; as a normal user both run as that user, which is recorded in the result's `mode`.
"""

import argparse
import asyncio
import hashlib
import json
import os
import platform
import pwd
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import aiohttp

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path[:0] = [str(HERE), str(REPO / "scripts")]  # not there with python -I
import decky_release  # noqa: E402
import files  # noqa: E402
import install  # noqa: E402
import legacy  # noqa: E402
import network  # noqa: E402
import steam  # noqa: E402
from released_decky import extra_starts, rust_part  # noqa: E402

V1, V0, ROOT, IIFE, PASSIVE, NOVER, NATIVE, RUST = (
    "DRL Compat V1", "DRL Compat V0", "DRL Compat Root", "DRL Compat IIFE", "DRL Compat Passive",
    "DRL Compat NoVersion", "DRL Compat Native", "DRL Compat Rust",
)
EXPECTED = [V1, V0, ROOT, IIFE, PASSIVE, NATIVE, RUST]
RUST_SHIM = REPO / "crates" / "drl-plugin" / "shim" / "main.py"
# built before the test: cargo build --release -p compat-rust-backend --target <cpu>-unknown-linux-musl
RUST_BACKEND = REPO / "target" / f"{platform.machine()}-unknown-linux-musl" / "release" / "compat-rust-backend"


class Client:
    """Minimal frontend side of the loader WebSocket protocol (CONTRACT.md 3.2)."""

    def __init__(self, ws: aiohttp.ClientWebSocketResponse):
        self.ws = ws
        self.next_id = 1
        self.pending: dict[int, asyncio.Future] = {}
        self.events: list[dict] = []
        self.reader = asyncio.create_task(self._read())

    async def _read(self) -> None:
        async for msg in self.ws:
            data = json.loads(msg.data)
            if data["type"] == 5:
                self.events.append({"event": data["event"], "args": data.get("args", [])})
            elif data.get("id") in self.pending:
                self.pending.pop(data["id"]).set_result(data)
                if data["type"] in (1, -1):
                    await self.ws.send_json({"type": 3, "id": data["id"]})

    async def call(self, route: str, *args, timeout: float = 15):
        call_id, self.next_id = self.next_id, self.next_id + 1
        fut = asyncio.get_running_loop().create_future()
        self.pending[call_id] = fut
        await self.ws.send_json({"type": 0, "id": call_id, "route": route, "args": list(args)})
        try:
            data = await asyncio.wait_for(fut, timeout)
        except TimeoutError:
            self.pending.pop(call_id, None)
            return {"timeout": True}
        if data["type"] == 1:
            return {"result": data["result"]}
        if data["type"] == 2:
            return {"discard": True}
        err = data.get("error") or {}
        return {"error": {k: err.get(k) for k in ("name", "message", "error")}}


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def host_user() -> pwd.struct_passwd:
    return pwd.getpwnam(os.environ.get("SUDO_USER") or pwd.getpwuid(os.getuid()).pw_name)


def prepare(home: Path, user: pwd.struct_passwd) -> None:
    plugins = home / "plugins"
    shutil.copytree(HERE / "plugins", plugins)
    # a plugin with a backend in Rust, packed as scripts/build-rust-plugin.sh packs it
    rust = plugins / "compat-rust"
    (rust / "bin").mkdir()
    shutil.copy(RUST_BACKEND, rust / "bin" / f"backend-{platform.machine()}")
    shutil.copy(RUST_SHIM, rust)
    (home / "services").mkdir()  # an installed Decky Loader has it: its program lives there, and its service runs there
    for main in plugins.glob("*/main.py"):
        (main.parent / "py_modules").mkdir()
        shutil.copy(HERE / "common" / "compat_probe.py", main.parent / "py_modules")
    if os.geteuid() == 0:
        for path in [home.parent, home, *home.rglob("*")]:
            os.chown(path, user.pw_uid, user.pw_gid)


def installed_layout(home: Path, beside: Path) -> Path:
    """Moves the plugins where dist/decky-reloaded.sh (own_plugins) has them, `beside` ~/homebrew, with its links both
    ways. Returns their real folder, the core's DRL_PLUGINS_PATH."""
    beside.mkdir()
    plugins = beside / "plugins"
    shutil.move(home / "plugins", plugins)
    (home / "plugins").symlink_to(plugins)
    for name in ("settings", "data", "logs", "services"):
        (beside / name).symlink_to(home / name)
    return plugins


async def wait_http(base: str, proc: subprocess.Popen, seconds: float = 60) -> str:
    end = time.monotonic() + seconds
    async with aiohttp.ClientSession() as s:
        while time.monotonic() < end:
            if proc.poll() is not None:
                raise RuntimeError(f"loader exited with {proc.returncode}")
            try:
                async with s.get(base + "/auth/token") as r:
                    if r.status == 200:
                        return await r.text()
            except aiohttp.ClientError:
                pass
            await asyncio.sleep(0.3)
    raise RuntimeError("loader did not answer /auth/token")


async def http_checks(base: str, token: str) -> dict:
    out = {}
    async with aiohttp.ClientSession() as s:
        async def get(name, path, headers=None):
            async with s.get(base + path, headers=headers or {}) as r:
                body = await r.read()
                out[name] = {"status": r.status, "type": r.content_type,
                             "body": body.decode(errors="replace")[:120] if r.status == 200 else None}
        await get("esm_dist", f"/plugins/{V1}/dist/index.js")
        await get("bundle_no_auth", f"/plugins/{IIFE}/frontend_bundle")
        await get("bundle_auth", f"/plugins/{IIFE}/frontend_bundle", {"X-Decky-Auth": token})
        await get("ws_bad_token", "/ws?auth=wrong")
        await get("locale_no_auth", "/locales/en-US")
        for name, headers in {"token_for_steam": {"Origin": "https://steamloopback.host"},
                              "token_for_others": {"Origin": "https://example.com"}}.items():
            async with s.get(base + "/auth/token", headers=headers) as r:
                out[name] = {"status": r.status, "type": r.headers["Content-Type"], "is_token": await r.text() == token,
                             "cors": r.headers.get("Access-Control-Allow-Origin")}
        for name, auth in {"socket_bad_token": "?auth=wrong", "socket": f"?auth={token}"}.items():
            try:
                async with s.ws_connect(f"{base}/ws{auth}") as ws:
                    await ws.send_json({"type": 0, "id": 900001, "route": "utilities/ping", "args": []})
                    out[name] = await ws.receive_json()
                    await ws.send_json({"type": 3, "id": 900001})
                    async with s.ws_connect(f"{base}/ws{auth}"):  # a newer one takes its place
                        out[name + "_replaced"] = (await ws.receive(timeout=5)).type.name
                    if name == "socket":
                        async with s.ws_connect(f"{base}/ws{auth}") as other:
                            await other.send_str("close")
                            out["socket_close"] = (await other.receive(timeout=5)).type.name
            except aiohttp.WSServerHandshakeError as e:
                out[name] = e.status
    return out


async def wait_plugins(c: Client, seconds: float = 40) -> list:
    end = time.monotonic() + seconds
    while True:
        res = await c.call("loader/get_plugins")
        names = {p["name"] for p in res.get("result", [])}
        if set(EXPECTED) <= names or time.monotonic() > end:
            return sorted(res.get("result", []), key=lambda p: p["name"])
        await asyncio.sleep(0.5)


async def exercise(base: str, token: str, home: Path, programs: Path, window: steam.FakeSteam | None) -> dict:
    r: dict = {}
    async with aiohttp.ClientSession() as s, s.ws_connect(f"{base}/ws?auth={token}") as ws:
        c = Client(ws)
        call = c.call
        m = lambda name, method, *a: call("loader/call_plugin_method", name, method, *a)  # noqa: E731
        r["plugins"] = await wait_plugins(c)
        await asyncio.sleep(2)  # let _main of every plugin run
        r["ping"] = await call("utilities/ping")
        r["unknown_route"] = await call("no/such_route")
        r["settings_set"] = await call("utilities/settings/set", "drlCompatKey", {"a": [1, 2]})
        r["settings_get"] = await call("utilities/settings/get", "drlCompatKey", None)
        r["settings_default"] = await call("utilities/settings/get", "drlCompatMissing", "fallback")
        r["v1_probe"] = await m(V1, "probe")
        r["v1_add"] = await m(V1, "add", 2, 3)
        r["v1_fail"] = await m(V1, "fail")
        r["v1_missing"] = await m(V1, "nope")
        r["v1_private"] = await m(V1, "_main")
        r["v1_legacy_call"] = await call("loader/call_legacy_plugin_method", V1, "add", {"a": 2, "b": 3})
        r["v1_emit"] = await m(V1, "emit_test", "hello")
        # a main.py that relays to a program (plugins/compat-native)
        r["native_add"] = await m(NATIVE, "add", 2, 3)
        r["native_emit"] = await m(NATIVE, "emit", "hello")
        r["native_missing"] = await m(NATIVE, "nope")
        # a backend in Rust: DeckyReloaded runs it, Decky Loader through drl-plugin's main.py
        r["rust_add"] = await m(RUST, "add", 2, 3)
        r["rust_emit"] = await m(RUST, "emit", "hello")
        r["rust_fail"] = await m(RUST, "fail")
        r["rust_missing"] = await m(RUST, "nope")
        r["rust_private"] = await m(RUST, "_main")
        r["v0_probe"] = await call("loader/call_legacy_plugin_method", V0, "probe", {})
        r["v0_add"] = await call("loader/call_legacy_plugin_method", V0, "add", {"a": 2, "b": 3})
        r["v0_fail"] = await call("loader/call_legacy_plugin_method", V0, "fail", {})
        r["v0_modern_call"] = await m(V0, "add", 2, 3)
        r["root_probe"] = await m(ROOT, "probe")
        r["iife_add"] = await m(IIFE, "add", 1, 1)
        r["passive_call"] = await m(PASSIVE, "anything")
        r["unknown_plugin"] = await m("DRL Compat Missing", "probe")
        r["legacy_utility"] = await call("utilities/_call_legacy_utility", "ping", {})
        r["network"] = await network.exercise(call, base, token)
        r["files"] = await files.exercise(base, token, home, IIFE, "compat-iife")
        r["legacy"] = await legacy.exercise(call, base, token, home, programs, host_user().pw_name)
        r["v1_reload"] = await call("loader/reload_plugin", V1)
        await asyncio.sleep(8)  # Decky may need 5 s to kill the old one, and loses a call meanwhile
        r["v1_after_reload"] = await m(V1, "add", 4, 5)
        r["v1_uninstall"] = await call("utilities/uninstall_plugin", V1, timeout=30)
        await asyncio.sleep(2)
        r["plugins_after_uninstall"] = sorted(p["name"] for p in (await call("loader/get_plugins"))["result"])
        await asyncio.sleep(1)
        r["events"] = list(c.events)
        r["install"] = await install.exercise(c, home / "plugins")
        if window:
            r["steam"] = await steam.exercise(window, call, base, token, programs)
        c.reader.cancel()
    return r


def stop(proc: subprocess.Popen) -> dict:
    start = time.monotonic()
    proc.send_signal(signal.SIGTERM)
    try:
        proc.wait(60)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()
        return {"exited": False}
    return {"exited": True, "under_10s": time.monotonic() - start < 10}


def leftovers(home: Path, seconds: float = 5) -> list[str]:
    """The plugins' programs that outlived the stopped loader, by name; none may. A plugin's process has DECKY_HOME."""
    mark = f"DECKY_HOME={home}".encode()
    end = time.monotonic() + seconds
    while True:
        found = []
        for pid in filter(str.isdigit, os.listdir("/proc")):
            try:
                if mark in Path(f"/proc/{pid}/environ").read_bytes().split(b"\0"):
                    found.append(Path(os.readlink(f"/proc/{pid}/exe")).name)
            except OSError:  # ended meanwhile, or not ours to read
                pass
        if not found or time.monotonic() > end:
            return sorted(found)
        time.sleep(0.2)


def collect_files(home: Path) -> dict:
    tree = sorted(str(p.relative_to(home)) for p in home.rglob("*")
                  if "__pycache__" not in p.parts and p.parts[len(home.parts)] != "plugins"
                  and p.suffix != ".log")
    plugins = sorted(p.name for p in (home / "plugins").iterdir())
    # DeckyReloaded removes the empty folders of an uninstalled plugin
    tree = [p for p in tree if not (p.count("/") == 1 and (home / p).is_dir() and not any((home / p).iterdir())
                                    and Path(p).name not in plugins)]
    lifecycle = {d.name: (d / "lifecycle.log").read_text().split()
                 for d in sorted((home / "settings").iterdir()) if (d / "lifecycle.log").exists()}
    loader_json = home / "settings" / "loader.json"
    settings = json.loads(loader_json.read_text()) if loader_json.exists() else None
    if settings and "pluginOrder" in settings:
        settings["pluginOrder"] = sorted(settings["pluginOrder"])  # initial order = os.listdir order
        settings.pop("drl_plugin_origins", None)  # only DeckyReloaded writes it
    return {"tree": tree, "plugin_folders": plugins, "lifecycle": lifecycle, "loader_settings": settings}


def normalize(value, subs: list[tuple[str, str]]):
    if isinstance(value, dict):
        return {k: normalize(v, subs) for k, v in value.items()}
    if isinstance(value, list):
        return [normalize(v, subs) for v in value]
    if isinstance(value, str):
        for old, new in subs:
            value = value.replace(old, new)
        value = re.sub(r"\d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d", "<time>", value)
        value = re.sub(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", "<uuid>", value)
    return value


def loader_log_summary(log: str) -> dict:
    return {
        "failed_to_start": sorted(set(re.findall(r"Failed to start (.+?)!", log))),
        "killed_after_5s": len(re.findall(r"still alive 5 seconds", log)),
        "could_not_load": len(re.findall(r"Could not load", log)),
        "extra_starts": extra_starts(log),
    }


async def main_async(args) -> dict:
    user = host_user()
    tmp = Path(tempfile.mkdtemp(prefix="drl-compat-"))
    home = tmp / "homebrew"
    prepare(home, user)
    port = free_port()
    env = {k: v for k, v in os.environ.items() if not k.startswith(("DECKY_", "LIVE_RELOAD"))}
    env.update(UNPRIVILEGED_PATH=str(home), PRIVILEGED_PATH=str(home), UNPRIVILEGED_USER=user.pw_name,
               SERVER_PORT=str(port), LOG_LEVEL="INFO", **legacy.stand_ins(tmp / "bin"))
    if os.geteuid() != 0:
        # Without root the loader sees every new plugin folder as wrongly owned and fixes it on each load; its own file
        # watcher takes that for a change and loads the plugin again, without end.
        env["LIVE_RELOAD"] = "0"
    cmd = args.command
    plugins = home / "plugins"
    if args.core:
        plugins = installed_layout(home, tmp / "beside")
        env["DRL_PLUGINS_PATH"] = str(plugins)
        # Private copy of the host; `static/` (the built frontend) is not needed here.
        backend = shutil.copytree(REPO / "backend", tmp / "backend",
                                  ignore=shutil.ignore_patterns("__pycache__"))
        (backend / "decky_loader" / "static").mkdir(exist_ok=True)
        (backend / "build.json").write_text(json.dumps({"DECKY_VERSION": decky_release.release()["version"]}))
        cmd = [str(args.core.resolve()), "--", sys.executable, str(backend / "drl_host.py")]  # it runs with cwd=tmp
    window = steam.FakeSteam()
    await window.start()
    log_path = tmp / "loader.log"
    with open(log_path, "wb") as log:
        proc = subprocess.Popen(cmd, env=env, stdout=log, stderr=subprocess.STDOUT, cwd=tmp,
                                start_new_session=True)
        base = f"http://127.0.0.1:{port}"
        try:
            token = await wait_http(base, proc)
            # of Decky as released only the plugin in Rust is compared, and it does not always connect to Steam again
            result = {"http": await http_checks(base, token),
                      **await exercise(base, token, home, tmp / "bin", None if args.released else window)}
        except BaseException:
            log.flush()
            sys.stderr.write(log_path.read_text(errors="replace")[-4000:] + f"\n(log: {log_path})\n")
            raise
        finally:
            result_stop = stop(proc) if proc.poll() is None else {"exited": True, "crashed": proc.returncode}
            left = leftovers(home)
            try:
                os.killpg(proc.pid, signal.SIGKILL)  # leftovers of the loader's process group
            except ProcessLookupError:
                pass
    result["stop"] = result_stop
    result["leftovers"] = left
    result.update(collect_files(home))
    result["log"] = loader_log_summary(log_path.read_text(errors="replace"))
    result["mode"] = "root" if os.geteuid() == 0 else "user"
    root_home = pwd.getpwuid(0).pw_dir
    subs = [(str(plugins), "$HOMEBREW/plugins"), (str(home), "$HOMEBREW"), (user.pw_dir, "$USER_HOME"), (root_home + "/", "$ROOT_HOME/"),
            (f"/tmp/plugin_socket_", "<socket>")]
    result = normalize(result, subs)
    for key in ("v1_probe", "v0_probe", "root_probe"):
        probe = result.get(key, {}).get("result")
        if isinstance(probe, dict):
            probe = probe.get("result", probe)  # legacy calls wrap the value
            for part in ("env", "decky"):
                for k in ("USER", "DECKY_USER"):
                    if probe[part].get(k) == user.pw_name:
                        probe[part][k] = "$USER"
    if args.keep:
        print(f"kept {tmp}", file=sys.stderr)
    else:
        shutil.rmtree(tmp, ignore_errors=True)
    return result


def decky_result() -> dict:
    """What unchanged Decky Loader does in the same run, from the last time when neither it nor this test changed."""
    state = hashlib.sha256()
    for path in sorted([*HERE.glob("*.py"), *HERE.glob("common/*.py"), *HERE.glob("plugins/**/*"), RUST_SHIM, RUST_BACKEND]):
        if path.is_file():
            state.update(path.read_bytes())
    mode = "root" if os.geteuid() == 0 else "user"
    kept = decky_release.CACHE / f"baseline-{decky_release.release()['commit'][:12]}-{mode}-{state.hexdigest()[:12]}.json"
    if not kept.exists():
        with tempfile.TemporaryDirectory(prefix="drl-decky-") as tmp:
            decky_release.source(Path(tmp))
            Path(tmp).chmod(0o755)  # as root: plugins without root import from it
            out = Path(tmp, "result.json")
            for _ in range(3):
                subprocess.run([sys.executable, "-I", __file__, "--out", str(out), "--", sys.executable,
                                str(Path(tmp, "backend/main.py"))], check=True)
                if not json.loads(out.read_text(encoding="utf-8"))["log"]["killed_after_5s"]:
                    break  # a run in which Decky killed plugins (without_decky_faults) compares less
            decky_release.keep(kept, out.read_bytes())
    print(f"Decky's result: {kept}", file=sys.stderr)
    result = json.loads(kept.read_text(encoding="utf-8"))
    if result["log"]["killed_after_5s"]:
        print("NOTE: Decky killed plugins in that run, so what they do at their end is not compared; delete the file to "
              "record it again", file=sys.stderr)
    return result


def without_decky_faults(expected: dict, result: dict) -> tuple[dict, dict]:
    """Both results without two faults Decky shows as root, by chance, which DeckyReloaded does not have: it loads an
    updated plugin twice (its file watcher takes the new owner of the files for a change), and its plugins can miss the
    SIGTERM (SteamDeckHomebrew/decky-loader#975), so it kills them after 5 s, before `_unload` and `_uninstall` ran. Then
    the lifecycles are compared without those two, and DeckyReloaded must have killed none; user mode checks them whole."""
    expected, result = json.loads(json.dumps(expected)), json.loads(json.dumps(result))
    events = expected.get("install", {}).get("updated", {}).get("events")
    if isinstance(events, list):
        expected["install"]["updated"]["events"] = [
            e for i, e in enumerate(events) if not (i and e == events[i - 1] and e["event"] == "loader/import_plugin")]
    if expected.get("log", {}).get("killed_after_5s") and result.get("log", {}).get("killed_after_5s") == 0:
        expected["log"]["killed_after_5s"] = 0
        for side in (expected, result):
            for name, steps in side.get("lifecycle", {}).items():
                side["lifecycle"][name] = [step for step in steps if step not in ("unload", "uninstall")]
    return expected, result


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=Path)
    ap.add_argument("--compare", action="store_true", help="with the newest stable Decky Loader")
    ap.add_argument("--keep", action="store_true", help="keep the temporary homebrew and loader log")
    ap.add_argument("--core", type=Path, help="DeckyReloaded, with this drl-core binary")
    ap.add_argument("--released", action="store_true", help="the newest stable Decky Loader's own program")
    ap.add_argument("command", nargs="*")
    args = ap.parse_args()
    if bool(args.core) + bool(args.command) + args.released != 1:
        ap.error("give one of --core, --released and the command of a loader")
    if args.released:
        args.command = [str(decky_release.loader())]
    decky = decky_result() if args.compare or args.released else None
    result = asyncio.run(main_async(args))
    text = json.dumps(result, indent=2, sort_keys=True) + "\n"
    if args.out:
        args.out.write_text(text, encoding="utf-8", newline="\n")
    else:
        sys.stdout.write(text)
    if decky:
        expected, compared = ((rust_part(decky), rust_part(result)) if args.released
                              else without_decky_faults(decky, result))
        diff = [k for k in sorted(set(expected) | set(compared)) if expected.get(k) != compared.get(k)]
        print(decky_release.describe(), file=sys.stderr)
        if diff:
            for k in diff:
                print(f"{k}: expected {json.dumps(expected.get(k))[:300]}\n   got {json.dumps(compared.get(k))[:300]}",
                      file=sys.stderr)
            print("DIFFERENT: " + ", ".join(diff), file=sys.stderr)
            return 1
        print("IDENTICAL", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
