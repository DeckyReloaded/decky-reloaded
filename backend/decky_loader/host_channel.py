"""The backend's side of the DeckyReloaded core channel (docs/design/plugin-host.md, "Protocol").

Without `DRL_HOST_SOCKET` (plain Decky layout, tests) nothing here runs and `report` does nothing."""

from asyncio import Event, Future, StreamWriter, Task, create_task, get_running_loop, open_unix_connection, sleep
from itertools import count
from json import dumps, loads
from logging import getLogger
from os import environ
from typing import Any, Callable, Coroutine

PROTOCOL = 3
LoadCallback = Callable[[str, bool], Coroutine[Any, Any, Any]]
StopCallback = Callable[[str], Coroutine[Any, Any, Any]]

logger = getLogger("host-channel")
_writer: StreamWriter | None = None
_core_ready = Event()  # the core said hello: it connects to the plugins itself and takes their calls and events
_core_protocol = 0
_core_updates = False
_core_keeps_panel = False
_plugins_started = Event()
_requests: set[Task[None]] = set()  # the loop keeps only weak references to tasks
_ids = count(1)
_waiting: dict[int, Future[None]] = {}  # our requests without the core's `done`
_running: dict[int, dict[str, Any]] = {}  # started plugin processes, reported again when the channel reconnects


def report(type: str, **fields: Any) -> None:
    """Sends a message to the core if it is connected; dropped otherwise (the core then simply does not act)."""
    if _writer is not None and not _writer.is_closing():
        _writer.write((dumps({"type": type, **fields}, ensure_ascii=False) + "\n").encode())


def core_takes_calls() -> bool:
    return _core_ready.is_set()


async def core_starts_plugins() -> bool:
    """Waits for the core's hello, so plugins are never started by both, then until it has started them all. The core
    is this process's parent: without it nothing reaches the backend anyway."""
    await _core_ready.wait()
    if _core_protocol < 3:
        return False
    await _plugins_started.wait()
    return True


def core_has_plugins() -> bool:
    """The core keeps the list of plugins and decides what runs; the backend only does what it is told."""
    return _core_protocol >= 3


def core_updates() -> bool:
    """The core looks for new versions of the loader and installs them."""
    return _core_updates


def core_keeps_panel() -> bool:
    """The core puts the panel into Steam's window and watches that window."""
    return _core_keeps_panel


async def request(type: str, **fields: Any) -> None:
    """Sends a request to the core and waits until it is done with it."""
    if _writer is None:
        raise ConnectionError("not connected to the core")
    id = next(_ids)
    _waiting[id] = get_running_loop().create_future()
    try:
        report(type, id=id, **fields)
        await _waiting[id]
    finally:
        del _waiting[id]


async def _answer(msg: dict[str, Any], on_load: LoadCallback, on_stop: StopCallback, on_remove: StopCallback) -> None:
    error = None
    try:
        if msg["type"] == "load_plugin":
            await on_load(msg["folder"], msg["start"])
        elif msg["type"] == "remove_plugin":
            await on_remove(msg["name"])
        else:
            await on_stop(msg["name"])
    except Exception as e:
        logger.exception(f"{msg['type']} failed for {msg.get('folder') or msg.get('name')}")
        error = f"{type(e).__name__}: {e}"
    report("done", id=msg.get("id"), error=error)


def plugin_started(name: str, pid: int, socket: str, label: str) -> None:
    _running[pid] = {"name": name, "pid": pid, "socket": socket, "label": label}
    report("plugin_started", **_running[pid])


def plugin_exited(name: str, pid: int | None, code: int | None, expected: bool) -> None:
    if pid is not None:
        _running.pop(pid, None)
    report("plugin_exited", name=name, pid=pid, code=code, expected=expected)


def socket_path() -> str | None:
    """Taken out of the environment, so plugin processes see the same environment as under Decky."""
    return environ.pop("DRL_HOST_SOCKET", None)


async def run(path: str, on_load: LoadCallback, on_stop: StopCallback, on_remove: StopCallback, **identity: str) -> None:
    """Connects to the core and serves it until cancelled; reconnects after a lost connection. `identity`: what the
    core needs to answer requests in the backend's place."""
    global _writer, _core_protocol, _core_updates, _core_keeps_panel
    while True:
        try:
            reader, writer = await open_unix_connection(path)
            _writer = writer
            report("hello", protocol=PROTOCOL, **identity)
            for plugin in _running.values():
                report("plugin_started", **plugin)
            logger.info("connected to the core")
            while line := await reader.readline():
                try:
                    msg: Any = loads(line)
                except ValueError:
                    continue
                if not isinstance(msg, dict):
                    continue
                fields: dict[str, Any] = msg  # pyright: ignore[reportUnknownVariableType]
                if fields.get("type") == "hello":
                    _core_protocol = fields.get("protocol", 0)
                    _core_updates = fields.get("updates") is True
                    _core_keeps_panel = fields.get("steam") is True
                    _core_ready.set()
                elif fields.get("type") == "plugins_started":
                    _plugins_started.set()
                elif fields.get("type") == "done":
                    waiting = _waiting.get(fields.get("id", 0))
                    if waiting is not None and not waiting.done():
                        waiting.set_result(None)
                elif fields.get("type") in ("load_plugin", "stop_plugin", "remove_plugin"):  # not here: one may wait for another
                    task = create_task(_answer(fields, on_load, on_stop, on_remove))
                    _requests.add(task)
                    task.add_done_callback(_requests.discard)
        except OSError as e:
            logger.debug(f"core channel: {e}")
        finally:
            if _writer is not None:
                _writer.close()
            _writer = None
            _core_ready.clear()
            for waiting in _waiting.values():
                if not waiting.done():
                    waiting.set_exception(ConnectionError("the connection to the core was lost"))
        await sleep(1)
