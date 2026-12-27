"""The Python host (docs/design/python-host.md): forks a process for every plugin the core asks for, and ends it.

One thread without asyncio: a process can only be forked safely from one. Logging stays unconfigured, because plugins
would inherit the configuration. The core sends `start` and `stop`, one JSON object per line."""

import atexit
import ctypes
import gc
import multiprocessing
import os
import selectors
import signal
import socket
import sys
import threading
from fcntl import LOCK_EX, LOCK_NB, flock
from json import dumps, load, loads
from time import monotonic, sleep
from traceback import print_exc
from typing import Any, NoReturn

from setproctitle import setproctitle

from .helpers import (get_csrf_token, get_homebrew_path, get_loader_version, get_system_pythonpaths, mkdir_as_user,
                      user_agent)
from .localplatform.localsocket import LocalSocket
from .plugin.sandboxed_plugin import SandboxedPlugin

PROTOCOL = 4
KILL_AFTER = 5  # seconds from SIGTERM to SIGKILL, as in Decky
STOPS = (signal.SIGTERM, signal.SIGINT)
HOST_BEFORE = 8  # seconds the plugins of a host before this one get to end


class Host:
    def __init__(self, core: socket.socket) -> None:
        self.core = core
        self.lock = wait_for_host_before()
        self.plugins: dict[int, str] = {}  # running processes: pid and the plugin's name
        self.ending: dict[int, float] = {}  # those asked to end, and when they are killed
        self.clean: dict[int, dict[int, Program]] = {}  # the programs of those asked to end, to end with them

    def report(self, type: str, **fields: Any) -> None:
        try:
            self.core.sendall((dumps({"type": type, **fields}, ensure_ascii=False) + "\n").encode())
        except OSError:
            pass  # the core is gone: `serve` notices and ends the plugins

    def start(self, msg: dict[str, Any]) -> None:
        if self.lock is None:  # an encrypted home was still locked when the host started; the core waits for it
            self.lock = wait_for_host_before()
            sys.path.extend(path for path in get_system_pythonpaths() if path not in sys.path)
        services = os.path.join(get_homebrew_path(), "services")
        if not os.path.isdir(services):  # Decky Loader's installer makes it; a DeckyReloaded without Decky had none
            try:
                mkdir_as_user(services)
            except OSError as e:
                print(f"cannot make {services}: {e}", file=sys.stderr)
        plugin = SandboxedPlugin(msg["name"], False, msg["flags"], msg["file"], msg["folder"], msg["plugins"], msg["version"],
                                 msg["author"], msg["api_version"], msg.get("shown"))
        plugin_socket = LocalSocket()
        backend = msg.get("backend")  # a backend in Rust, run instead of main.py
        # a stop right after the start waits until the plugin's process no longer has the host's handlers, which only tell the host
        signal.pthread_sigmask(signal.SIG_BLOCK, STOPS)
        try:
            pid = os.fork()
            if pid == 0:
                os.setpgid(0, 0)  # so what it leaves running can be found
                self.run(plugin, plugin_socket, backend, msg.get("protocol"))
        finally:
            signal.pthread_sigmask(signal.SIG_UNBLOCK, STOPS)
        self.plugins[pid] = plugin.name
        self.report("plugin_started", id=msg["id"], name=plugin.name, pid=pid, socket=plugin_socket.socket_addr,
                    label=plugin.get_display_name(), native=backend is not None)

    def run(self, plugin: SandboxedPlugin, plugin_socket: LocalSocket, backend: str | None, protocol: Any) -> NoReturn:
        """The plugin's own process. Ends like an interpreter does, but without the host's part of the stack."""
        code = 1
        try:
            signal.set_wakeup_fd(-1)
            for signum in (*STOPS, signal.SIGCHLD):
                signal.signal(signum, signal.SIG_DFL)
            signal.pthread_sigmask(signal.SIG_UNBLOCK, STOPS)
            self.core.close()
            if self.lock is not None:
                os.close(self.lock)
            # Decky's service runs in ~/homebrew/services, and plugins inherit it: relative paths land where they did
            # (in ~/homebrew itself Decky's SettingsManager would move a plugin's own .json files away)
            try:
                os.chdir(os.path.join(get_homebrew_path(), "services"))
            except OSError:
                os.chdir("/")
            if backend is not None:
                plugin.exec_native(plugin_socket, backend, {  # only returns by raising
                    "DRL_VERSION": get_loader_version().removeprefix("v"), "DRL_PLUGIN_PROTOCOL": str(protocol)})
            plugin.initialize(plugin_socket)
            code = 0
        except SystemExit as e:
            code = e.code if isinstance(e.code, int) else int(e.code is not None)
        except BaseException:
            print_exc()
        finally:
            try:
                threading._shutdown()  # pyright: ignore # waits for the plugin's threads, as at every interpreter's end
                atexit._run_exitfuncs()  # pyright: ignore[reportPrivateUsage]
                sys.stdout.flush()
                sys.stderr.flush()
            finally:
                os._exit(code & 0xFF)

    def stop(self, pid: int, clean: bool = False) -> None:
        """Only for processes not waited for yet: until then nobody else can get their pid."""
        if pid in self.plugins and pid not in self.ending:
            self.ending[pid] = monotonic() + KILL_AFTER
            if clean:
                self.clean[pid] = programs(pid)
            os.kill(pid, signal.SIGTERM)

    def kill_late(self) -> None:
        for pid, deadline in self.ending.items():
            if monotonic() >= deadline:
                print(f"core: plugin {self.plugins[pid]} still runs {KILL_AFTER} s after it was asked to stop, killing it",
                      file=sys.stderr, flush=True)
                os.kill(pid, signal.SIGKILL)
                self.ending[pid] = float("inf")

    def reap(self) -> list[tuple[int, str, int, bool]]:
        """The plugin processes that ended: pid, name, exit code (negative: the signal), whether it was asked to."""
        ended: list[tuple[int, str, int, bool]] = []
        for pid in list(self.plugins):
            done, status = os.waitpid(pid, os.WNOHANG)
            if done:
                expected = self.ending.pop(pid, None) is not None
                name = self.plugins.pop(pid)
                before = self.clean.pop(pid, {})
                left = programs(pid)
                # What a plugin starts while it ends is its own clean-up.
                end_programs(name, {p: left[p] for p in left if not expected or before.get(p) == left[p]})
                ended.append((pid, name, os.waitstatus_to_exitcode(status), expected))
        return ended

    def wait_time(self) -> float | None:
        deadlines = [d for d in self.ending.values() if d != float("inf")]
        return max(0, min(deadlines) - monotonic()) if deadlines else None


def no_huge_pages() -> None:
    """For this process and all it starts. The kernel gives 2 MiB at once where a plugin needs a part of it: about 2 MiB more
    for each one in Rust and up to 12 for one in Python."""
    PR_SET_THP_DISABLE = 41
    ctypes.CDLL(None).prctl(PR_SET_THP_DISABLE, *map(ctypes.c_ulong, (1, 0, 0, 0)))


def wait_for_host_before() -> int | None:
    """After the core was killed, its host still ends the plugins while the next core starts: the same plugin must not run
    twice, or the old one undoes at its end what the new one set. Kept locked until this host is gone."""
    try:
        folder = os.open(get_homebrew_path(), os.O_RDONLY | os.O_DIRECTORY)
    except OSError as e:
        print(f"cannot look for a host before this one: {e}", file=sys.stderr)
        return None
    deadline = monotonic() + HOST_BEFORE
    while True:
        try:
            flock(folder, LOCK_EX | LOCK_NB)
            return folder
        except OSError:
            if monotonic() >= deadline:
                print("a host before this one still runs, going on", file=sys.stderr, flush=True)
                return folder
            sleep(0.05)


Program = tuple[str, str]  # when it started, so a number used again is noticed, and its name


def programs(group: int) -> dict[int, Program]:
    """What runs in a plugin's process group, by pid. Programs with a session or group of their own are not in it: they are
    meant to stay."""
    found: dict[int, Program] = {}
    for entry in os.listdir("/proc"):
        if entry.isdigit():
            try:
                with open(f"/proc/{entry}/stat", encoding="utf-8", errors="replace") as f:
                    name, _, rest = f.read().partition("(")[2].rpartition(")")
            except OSError:
                continue  # ended meanwhile
            fields = rest.split()  # from the third one of proc_pid_stat(5) on: state, ppid, pgrp, …, starttime
            if int(fields[2]) == group and fields[0] != "Z":
                found[int(entry)] = (fields[19], name)
    return found


def end_programs(plugin: str, left: dict[int, Program]) -> None:
    """Never with SIGKILL: one of them may be giving a fan back to the firmware."""
    if left:
        names = ", ".join(sorted(name for _, name in left.values()))
        print(f"core: ending what plugin {plugin} left running: {names}", file=sys.stderr, flush=True)
    for pid in left:
        try:
            os.kill(pid, signal.SIGTERM)
        except OSError:
            pass  # ended meanwhile


def serve(host: Host) -> None:
    """Until the core is gone or the host is asked to end; then every plugin ends too."""
    wakeup, wake = socket.socketpair()
    for end in (wakeup, wake):
        end.setblocking(False)
    signal.set_wakeup_fd(wake.fileno(), warn_on_full_buffer=False)
    asked_to_end = False

    def on_signal(signum: int, _: Any) -> None:
        nonlocal asked_to_end
        asked_to_end = asked_to_end or signum != signal.SIGCHLD

    for signum in (signal.SIGCHLD, signal.SIGTERM, signal.SIGINT):
        signal.signal(signum, on_signal)
    buffer = b""
    with selectors.DefaultSelector() as ready:
        ready.register(wakeup, selectors.EVENT_READ)
        ready.register(host.core, selectors.EVENT_READ)
        connected = True
        while connected and not asked_to_end:
            for key, _ in ready.select(host.wait_time()):
                if key.fileobj is wakeup:
                    wakeup.recv(4096)
                    continue
                try:
                    data = host.core.recv(1 << 16)
                except OSError:  # killed before it read everything
                    data = b""
                connected = bool(data)
                *lines, buffer = (buffer + data).split(b"\n")
                for line in lines:
                    handle(host, loads(line))
            host.kill_late()
            for pid, name, code, expected in host.reap():
                host.report("plugin_exited", name=name, pid=pid, code=code, expected=expected)
        ready.unregister(host.core)
        for pid in host.plugins:
            host.stop(pid)
        while host.plugins:
            if ready.select(host.wait_time()):
                wakeup.recv(4096)
            host.kill_late()
            for pid, name, code, expected in host.reap():
                host.report("plugin_exited", name=name, pid=pid, code=code, expected=expected)


def handle(host: Host, msg: dict[str, Any]) -> None:
    if msg.get("type") == "start":
        try:
            host.start(msg)
        except Exception as e:  # one plugin must not stop the others
            host.report("start_failed", id=msg.get("id"), name=msg.get("name"), error=f"{type(e).__name__}: {e}")
    elif msg.get("type") == "stop":
        host.stop(msg["pid"], msg.get("clean", False))
    # other types: the core may be newer


def main() -> None:
    setproctitle(f"DeckyReloaded {get_loader_version()} (plugin host)")  # before any change of the environment: it looks there
    no_huge_pages()
    build = os.path.join(os.path.dirname(os.path.dirname(__file__)), "build.json")
    if os.path.exists(build):  # written by scripts/pack.sh; plugins see the same in Decky
        with open(build, encoding="utf-8") as f:
            os.environ.update(load(f))
    core = socket.socket(socket.AF_UNIX)
    # taken out, so plugins see the same environment as under Decky
    core.connect(os.environ.pop("DRL_HOST_SOCKET"))
    # PyInstaller always sets these in Decky, and some plugins delete or read them without asking. Empty does nothing.
    for name in ("LD_LIBRARY_PATH", "LD_LIBRARY_PATH_ORIG"):
        os.environ.setdefault(name, "")
    sys.path.extend(get_system_pythonpaths())
    multiprocessing.set_start_method("forkserver")  # as a plugin finds it in Decky
    host = Host(core)
    # the panel's files, the token and the version are the core's; they are packed with the host
    host.report("hello", protocol=PROTOCOL, python=sys.version.split()[0], token=get_csrf_token(), user_agent=user_agent,
                files=os.path.dirname(__file__), version=get_loader_version(),
                repo=os.getenv("DECKY_REPO", "SteamDeckHomebrew/decky-loader"), branch=os.getenv("DECKY_BRANCH", "dirty"),
                pr=os.getenv("DECKY_PR", ""), decky=os.getenv("DECKY_VERSION", "dev"))
    gc.collect()
    gc.freeze()  # what plugins share stays out of garbage collection, so they do not copy its memory pages
    serve(host)
