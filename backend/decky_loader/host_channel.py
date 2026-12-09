"""The backend's side of the DeckyReloaded core channel (docs/design/plugin-host.md, "Protocol").

Without `DRL_HOST_SOCKET` (plain Decky layout, tests) nothing here runs and `report` does nothing."""

from asyncio import Event, StreamWriter, open_unix_connection, sleep, wait_for
from json import dumps, loads
from logging import getLogger
from os import environ
from typing import Any, Callable, Coroutine

PROTOCOL = 2
RestartCallback = Callable[[str], Coroutine[Any, Any, Any]]

logger = getLogger("host-channel")
_writer: StreamWriter | None = None
_core_ready = Event()  # the core said hello: it connects to the plugins itself and takes their calls and events
_running: dict[int, dict[str, Any]] = {}  # started plugin processes, reported again when the channel reconnects


def report(type: str, **fields: Any) -> None:
    """Sends a message to the core if it is connected; dropped otherwise (the core then simply does not act)."""
    if _writer is not None and not _writer.is_closing():
        _writer.write((dumps({"type": type, **fields}, ensure_ascii=False) + "\n").encode())


def core_takes_calls() -> bool:
    return _core_ready.is_set()


async def wait_for_core(timeout: float) -> None:
    """So that plugins start with the core on their calls; without an answer the backend serves them, as in Decky."""
    try:
        await wait_for(_core_ready.wait(), timeout)
    except TimeoutError:
        logger.warning("the core did not answer, plugin calls stay in the backend")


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


async def run(path: str, on_restart: RestartCallback) -> None:
    """Connects to the core and serves it until cancelled; reconnects after a lost connection."""
    global _writer
    while True:
        try:
            reader, writer = await open_unix_connection(path)
            _writer = writer
            report("hello", protocol=PROTOCOL)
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
                name = fields.get("name")
                if fields.get("type") == "hello":
                    _core_ready.set()
                elif fields.get("type") == "restart_plugin" and isinstance(name, str):
                    await on_restart(name)
        except OSError as e:
            logger.debug(f"core channel: {e}")
        finally:
            if _writer is not None:
                _writer.close()
            _writer = None
            _core_ready.clear()
        await sleep(1)
