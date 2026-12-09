"""The backend's side of the DeckyReloaded core channel (docs/design/plugin-host.md, "Protocol, version 1").

Without `DRL_HOST_SOCKET` (plain Decky layout, tests) nothing here runs and `report` does nothing."""

from asyncio import StreamWriter, open_unix_connection, sleep
from json import dumps, loads
from logging import getLogger
from os import environ
from typing import Any, Callable, Coroutine

PROTOCOL = 1
RestartCallback = Callable[[str], Coroutine[Any, Any, Any]]

logger = getLogger("host-channel")
_writer: StreamWriter | None = None


def report(type: str, **fields: Any) -> None:
    """Sends a message to the core if it is connected; dropped otherwise (the core then simply does not act)."""
    if _writer is not None and not _writer.is_closing():
        _writer.write((dumps({"type": type, **fields}, ensure_ascii=False) + "\n").encode())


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
                if fields.get("type") == "restart_plugin" and isinstance(name, str):
                    await on_restart(name)
        except OSError as e:
            logger.debug(f"core channel: {e}")
        finally:
            if _writer is not None:
                _writer.close()
            _writer = None
        await sleep(1)
