import ctypes
import sys
import os
from os import path, environ, execv
from importlib.util import module_from_spec, spec_from_file_location
from json import dumps, loads
from logging import getLogger
from traceback import format_exc
from asyncio import (ensure_future, get_event_loop, new_event_loop,
                     set_event_loop)
from signal import SIGINT, SIGTERM
from setproctitle import setproctitle, setthreadtitle

from .messages import SocketResponseDict, SocketMessageType
from ..localplatform.localsocket import LocalSocket
from ..localplatform.localplatform import setgid, setuid, get_username, get_home_path, ON_LINUX
from ..enums import UserType
from .. import helpers
from .. import settings # pyright: ignore [reportUnusedImport]

from typing import List, TypeVar, Any

DataType = TypeVar("DataType")

MEMORY_BACK_AFTER = 60  # seconds: most plugins have done what they do at their start


def give_memory_back() -> None:
    """glibc keeps what a plugin used only while it started: about 2 MiB in most of them."""
    ctypes.CDLL(None).malloc_trim(0)


def shown_file(flags: list[str], file: str, plugin_path: str, shown: str) -> str:
    """What `__file__` says in `main.py`. A plugin without root gets the `~/homebrew/plugins` path, as on Decky Loader:
    some find `~/homebrew` from it and refuse to write through the links beside the real folder. The code is still
    read from the real folder. A root plugin keeps the real path: the user could change what the other one leads to."""
    if "root" in flags or not file.startswith(path.join(plugin_path, "")):
        return file
    return path.join(shown, path.relpath(file, plugin_path))

class SandboxedPlugin:
    def __init__(self,
                 name: str,
                 passive: bool,
                 flags: List[str],
                 file: str,
                 plugin_directory: str,
                 plugin_path: str,
                 version: str|None,
                 author: str,
                 api_version: int,
                 shown: str | None = None) -> None:
        self.name = name
        self.passive = passive
        self.flags = flags
        self.file = file
        self.plugin_path = plugin_path  # where the files really are: the core's own folder when installed
        self.shown = shown or plugin_path  # what plugins are told, `~/homebrew/plugins` as in Decky
        self.plugin_directory = plugin_directory
        self.version = version
        self.author = author
        self.api_version = api_version
        self.shutdown_running = False
        self.uninstalling = False

        self.log = getLogger("sandboxed_plugin")

    def get_display_name(self) -> str:
        """Returns plugin name with version if available, formatted for logging."""
        if self.version:
            return f"{self.name} (v{self.version})"

        return self.name

    def _become_plugin(self) -> None:
        """The plugin's user and the environment Decky gives plugins."""
        if ON_LINUX and os.getuid() == 0 and "root" not in self.flags:
            os.setgroups([])  # none of root's groups for a plugin that runs as the user
        setgid(UserType.EFFECTIVE_USER if "root" in self.flags else UserType.HOST_USER)
        setuid(UserType.EFFECTIVE_USER if "root" in self.flags else UserType.HOST_USER)
        # export a bunch of environment variables to help plugin developers
        environ["HOME"] = get_home_path(UserType.EFFECTIVE_USER if "root" in self.flags else UserType.HOST_USER)
        environ["USER"] = "root" if "root" in self.flags else get_username()
        # The Decky Loader a release was compared with, from build.json (scripts/pack.sh): DeckyReloaded's own 1.x would
        # read as an old Decky. From source "dev", as Decky from source.
        environ.setdefault("DECKY_VERSION", "dev")
        environ["DECKY_USER"] = get_username()
        environ["DECKY_USER_HOME"] = helpers.get_home_path()
        environ["DECKY_HOME"] = helpers.get_homebrew_path()
        environ["DECKY_PLUGIN_SETTINGS_DIR"] = path.join(environ["DECKY_HOME"], "settings", self.plugin_directory)
        environ["DECKY_PLUGIN_RUNTIME_DIR"] = path.join(environ["DECKY_HOME"], "data", self.plugin_directory)
        environ["DECKY_PLUGIN_LOG_DIR"] = path.join(environ["DECKY_HOME"], "logs", self.plugin_directory)
        environ["DECKY_PLUGIN_DIR"] = path.join(self.shown, self.plugin_directory)
        environ["DECKY_PLUGIN_NAME"] = self.name
        if self.version:
            environ["DECKY_PLUGIN_VERSION"] = self.version
        environ["DECKY_PLUGIN_AUTHOR"] = self.author

    def exec_native(self, socket: LocalSocket, binary: str, more: dict[str, str]) -> None:
        """A backend in Rust takes the place of this process, with the same user and environment plus `more`, and serves
        the same socket protocol (docs/design/rust-plugins.md)."""
        setproctitle(f"{self.name} ({binary})")
        self._become_plugin()
        environ.update(more, DRL_PLUGIN_SOCKET=socket.socket_addr)
        if not os.access(binary, os.X_OK):  # nobody set the modes of the plugin's files, as drl-plugin's main.py finds them
            os.chmod(binary, os.stat(binary).st_mode | 0o100)
        execv(binary, [binary])

    def initialize(self, socket: LocalSocket):
        self._socket = socket

        try:
            setproctitle(f"{self.name} ({self.file})")
            setthreadtitle(self.name)

            loop = new_event_loop()
            set_event_loop(loop)
            # When running Decky manually in a terminal, ctrl-c will trigger this, so we have to handle it properly
            if ON_LINUX:
                loop.add_signal_handler(SIGINT, lambda: ensure_future(self.shutdown()))
                loop.add_signal_handler(SIGTERM, lambda: ensure_future(self.shutdown()))
            
            if self.passive:
                return
                
            self._become_plugin()

            # append the plugin's `py_modules` to the recognized python paths
            # from the real folder: the user can change where `~/homebrew/plugins` leads
            sys.path.append(path.join(self.plugin_path, self.plugin_directory, "py_modules"))

            #TODO: FIX IN A LESS CURSED WAY
            keys = [key for key in sys.modules if key.startswith("decky_loader.")]
            for key in keys:
                sys.modules[key.replace("decky_loader.", "")] = sys.modules[key]
            
            from .imports import decky
            async def emit(event: str, *args: Any) -> None:
                await self._socket.write_single_line_server(dumps({
                    "type": SocketMessageType.EVENT,
                    "event": event,
                    "args": args
                }))
            # copy the docstring over so we don't have to duplicate it
            emit.__doc__ = decky.emit.__doc__
            decky.emit = emit
            sys.modules["decky"] = decky
            # provided for compatibility
            sys.modules["decky_plugin"] = decky

            spec = spec_from_file_location("_", self.file)
            assert spec is not None
            module = module_from_spec(spec)
            assert spec.loader is not None
            module.__file__ = shown_file(self.flags, self.file, self.plugin_path, self.shown)
            spec.loader.exec_module(module)
            # TODO fix self weirdness once plugin.json versioning is done. need this before WS release!
            if self.api_version > 0:
                self.Plugin = module.Plugin()
            else:
                self.Plugin = module.Plugin

            if hasattr(self.Plugin, "_migration"):
                if self.api_version > 0:
                    get_event_loop().run_until_complete(self.Plugin._migration())
                else:
                    get_event_loop().run_until_complete(self.Plugin._migration(self.Plugin))
            if hasattr(self.Plugin, "_main"):
                if self.api_version > 0:
                    get_event_loop().create_task(self.Plugin._main())
                else:
                    get_event_loop().create_task(self.Plugin._main(self.Plugin))
            get_event_loop().create_task(socket.setup_server(self.on_new_message))
        except:
            self.log.error(f"Failed to start {self.get_display_name()}!\n{format_exc()}")
            sys.exit(0)
        try:
            get_event_loop().call_later(MEMORY_BACK_AFTER, give_memory_back)
            get_event_loop().run_forever()
        except SystemExit:
            pass
        except:
            self.log.error(f"Loop exited for {self.get_display_name()}!\n{format_exc()}")
        finally:
            get_event_loop().close()

    async def _unload(self):
        try:
            self.log.info(f"Attempting to unload with plugin {self.get_display_name()}'s \"_unload\" function.\n")
            if hasattr(self.Plugin, "_unload"):
                if self.api_version > 0:
                    await self.Plugin._unload()
                else:
                    await self.Plugin._unload(self.Plugin)
                self.log.info(f"Unloaded {self.get_display_name()}\n")
            else:
                self.log.info(f"Could not find \"_unload\" in {self.get_display_name()}'s main.py\n")
        except:
            self.log.error(f"Failed to unload {self.get_display_name()}!\n{format_exc()}")
            pass

    async def _uninstall(self):
        try:
            self.log.info(f"Attempting to uninstall with plugin {self.get_display_name()}'s \"_uninstall\" function.\n")
            if hasattr(self.Plugin, "_uninstall"):
                if self.api_version > 0:
                    await self.Plugin._uninstall()
                else:
                    await self.Plugin._uninstall(self.Plugin)
                self.log.info(f"Uninstalled {self.get_display_name()}\n")
            else:
                self.log.info(f"Could not find \"_uninstall\" in {self.get_display_name()}'s main.py\n")
        except:
            self.log.error(f"Failed to uninstall {self.get_display_name()}!\n{format_exc()}")
            pass

    async def shutdown(self):
        if not self.shutdown_running:
            self.shutdown_running = True
            self.log.info(f"Calling Loader unload function for {self.get_display_name()}.")
            await self._unload()

            if self.uninstalling:
                self.log.info("Calling Loader uninstall function.")
                await self._uninstall()

        self.log.debug("Stopping event loop")

        loop = get_event_loop()
        loop.call_soon_threadsafe(loop.stop)
        sys.exit(0)

    async def on_new_message(self, message : str) -> str|None:
        data = loads(message)

        if "uninstall" in data:
            self.uninstalling = data.get("uninstall")
            return "{}" if data.get("confirm") else None

        d: SocketResponseDict = {"type": SocketMessageType.RESPONSE, "res": None, "success": True, "id": data["id"]}
        try:
            if data.get("legacy"):
                if self.api_version > 0:
                    raise Exception("Legacy methods may not be used on api_version > 0")
                # Legacy kwargs
                d["res"] = await getattr(self.Plugin, data["method"])(self.Plugin, **data["args"])
            else:
                if self.api_version < 1 :
                    raise Exception("api_version 1 or newer is required to call methods with index-based arguments")
                # New args
                d["res"] = await getattr(self.Plugin, data["method"])(*data["args"])
            # in here: a result that cannot be sent is an error too, else the call never ends
            answer = dumps(d, ensure_ascii=False, allow_nan=False)
            answer.encode()
            return answer
        except Exception as e:
            self.log.error(f"Method {data['method']} of {self.get_display_name()} failed!\n{format_exc()}")
            d["res"] = str(e).encode(errors="backslashreplace").decode()
            d["success"] = False
        return dumps(d, ensure_ascii=False)
