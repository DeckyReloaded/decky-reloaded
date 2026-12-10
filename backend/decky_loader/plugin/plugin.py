from asyncio import CancelledError, Task, create_task, get_running_loop, sleep, wait
from json import dumps, load, loads
from logging import getLogger
from os import path
import multiprocessing
from multiprocessing.process import BaseProcess
from time import time
from traceback import format_exc

from .sandboxed_plugin import SandboxedPlugin
from .messages import MethodCallRequest, PluginStopped, SocketMessageType
from ..enums import PluginLoadType, UserType
from ..localplatform.localplatform import file_owner, chown, chmod, get_chown_plugin_path
from ..localplatform.localsocket import LocalSocket
from ..helpers import get_homebrew_path, mkdir_as_user
from .. import host_channel

from typing import Any, Callable, Coroutine, Dict, List

EmittedEventCallbackType = Callable[[str, Any], Coroutine[Any, Any, Any]]
CRASHED = "backend stopped unexpectedly; reload the plugin to start it again"

# Plugins start from the forkserver (Python's default on Linux since 3.14) with the shared host preloaded: host.py.
if "forkserver" in multiprocessing.get_all_start_methods():
    _processes = multiprocessing.get_context("forkserver")
    _processes.set_forkserver_preload(["decky_loader.plugin.host"])
else:
    _processes = multiprocessing.get_context()

_shared_folders_done: set[str] = set()

def _make_shared_folder(folder: str) -> None:
    """`data` or `logs`: everything in it goes to the user once per loader start, not again for every plugin."""
    mkdir_as_user(folder, recursive=folder not in _shared_folders_done)
    _shared_folders_done.add(folder)

class PluginWrapper:
    def __init__(self, file: str, plugin_directory: str, plugin_path: str, emit_callback: EmittedEventCallbackType) -> None:
        self.file = file
        self.plugin_path = plugin_path
        self.plugin_directory = plugin_directory

        self.version = None

        self.load_type = PluginLoadType.LEGACY_EVAL_IIFE.value

        plugin_dir_path = path.join(plugin_path, plugin_directory)
        plugin_json_path = path.join(plugin_dir_path, "plugin.json")

        json = load(open(plugin_json_path, "r", encoding="utf-8"))
        if path.isfile(path.join(plugin_dir_path, "package.json")):
            package_json = load(open(path.join(plugin_dir_path, "package.json"), "r", encoding="utf-8"))
            self.version = package_json["version"]
            if ("type" in package_json and package_json["type"] == "module"):
                self.load_type = PluginLoadType.ESMODULE_V1.value

        self.name = json["name"]
        self.author = json["author"]
        self.flags = json["flags"]
        self.api_version = json["api_version"] if "api_version" in json else 0
        self.disabled = False
        
        self.passive = not path.isfile(self.file)

        self.log = getLogger("plugin")

        if get_chown_plugin_path():
            # ensure plugin folder ownership
            if file_owner(plugin_dir_path) != UserType.EFFECTIVE_USER:
                chown(plugin_dir_path, UserType.EFFECTIVE_USER if "root" in self.flags else UserType.HOST_USER, True)
                chown(plugin_dir_path, UserType.EFFECTIVE_USER, False)
                chmod(plugin_dir_path, 755, True)
            # fix plugin.json permissions
            if file_owner(plugin_json_path) != UserType.EFFECTIVE_USER:
                chown(plugin_json_path, UserType.EFFECTIVE_USER, False)
                chmod(plugin_json_path, 755, False)

        self.sandboxed_plugin = SandboxedPlugin(self.name, self.passive, self.flags, self.file, self.plugin_directory, self.plugin_path, self.version, self.author, self.api_version)
        self.proc: BaseProcess | None = None
        self._socket = LocalSocket()
        self._listener_task: Task[Any] | None = None
        self._method_call_requests: Dict[str, MethodCallRequest] = {}
        self._stopping = False
        self._exited = False  # the plugin process ended on its own; its calls fail until the plugin is reloaded

        self.emitted_event_callback: EmittedEventCallbackType = emit_callback

        # TODO enable this after websocket release
        self.legacy_method_warning = False

        home = get_homebrew_path()
        mkdir_as_user(path.join(home, "settings", self.plugin_directory))
        # TODO maybe dont chown this?
        _make_shared_folder(path.join(home, "data"))
        mkdir_as_user(path.join(home, "data", self.plugin_directory))
        # TODO maybe dont chown this?
        _make_shared_folder(path.join(home, "logs"))
        mkdir_as_user(path.join(home, "logs", self.plugin_directory))

    def __str__(self) -> str:
        return self.name
    
    def get_display_name(self) -> str:
        """Returns plugin name with version if available, formatted for logging."""
        if self.version:
            return f"{self.name} (v{self.version})"

        return self.name

    async def _response_listener(self):
        while self._socket.active:
            try:
                line = await self._socket.read_single_line()
                if line == "":  # end of stream: the plugin process is gone; reading on would spin a core forever
                    await self._on_process_exit()
                    return
                if line != None:
                    res = loads(line)
                    if res["type"] == SocketMessageType.EVENT.value:
                        create_task(self.emitted_event_callback(res["event"], res["args"]))
                    elif res["type"] == SocketMessageType.RESPONSE.value:
                        self._method_call_requests.pop(res["id"]).set_result(res)
            except CancelledError:
                self.log.info(f"Stopping response listener for {self.get_display_name()}")
                await self._socket.close_socket_connection()

                # Cancel the request so that WSRouter can perform cleanup
                for request in self._method_call_requests.values():
                    request.cancel()
                
                self._method_call_requests = {}
                raise
            except:
                pass

    @property
    def crashed(self) -> bool:
        return self._exited and not self._stopping

    def _watch_process(self):
        """The process's end, also before the loader first connects to its socket (a plugin dying in `_main`)."""
        if self.proc is None:
            return
        sentinel, loop = self.proc.sentinel, get_running_loop()
        def ended():
            loop.remove_reader(sentinel)  # stays readable once the process is gone
            create_task(self._on_process_exit())
        loop.add_reader(sentinel, ended)

    async def _on_process_exit(self):
        if self._exited:  # seen both by the socket and the process watch
            return
        if self.proc is not None:
            self.proc.join(0)  # reaps it, for its exit code
        if not self._stopping:
            self.log.error(f"Plugin {self.get_display_name()} {CRASHED}")
        self._exited = True
        host_channel.plugin_exited(self.name, self.proc.pid if self.proc else None, self.proc.exitcode if self.proc else None, self._stopping)
        await self._socket.close_socket_connection()
        for request in self._method_call_requests.values():
            if self._stopping:
                request.cancel()  # the plugin is being unloaded: its panel goes too, the call is discarded
            else:
                request.set_result({"type": SocketMessageType.RESPONSE, "id": request.id, "success": False, "res": CRASHED})
        self._method_call_requests = {}

    def _check_running(self):
        if self.passive:
            raise RuntimeError("This plugin is passive (aka does not implement main.py)")
        if self._stopping:
            raise PluginStopped("Plugin has been stopped")
        if self._exited:
            raise RuntimeError(CRASHED)  # the panel is still there and gets an error instead of waiting forever
        self._listen()

    def _listen(self):
        if self._listener_task is None:
            self._listener_task = create_task(self._response_listener())

    async def execute_legacy_method(self, method_name: str, kwargs: Dict[Any, Any]):
        if not self.legacy_method_warning:
            self.legacy_method_warning = True
            self.log.warning(f"Plugin {self.get_display_name()} is using legacy method calls. This will be removed in a future release.")
        self._check_running()

        request = MethodCallRequest()
        self._method_call_requests[request.id] = request  # before writing, so a crash meanwhile cancels it too
        await self._socket.get_socket_connection()
        await self._socket.write_single_line(dumps({ "type": SocketMessageType.CALL, "method": method_name, "args": kwargs, "id": request.id, "legacy": True }, ensure_ascii=False))

        return await request.wait_for_result()

    async def execute_method(self, method_name: str, *args: List[Any]):
        self._check_running()

        request = MethodCallRequest()
        self._method_call_requests[request.id] = request  # before writing, so a crash meanwhile cancels it too
        await self._socket.get_socket_connection()
        await self._socket.write_single_line(dumps({ "type": SocketMessageType.CALL, "method": method_name, "args": args, "id": request.id }, ensure_ascii=False))

        return await request.wait_for_result()
    
    def start(self):
        if self.passive:
            return self
        self.proc = _processes.Process(target=self.sandboxed_plugin.initialize, args=[self._socket])
        self.proc.start()
        if not host_channel.core_takes_calls():  # else only for a call the core could not take (_check_running)
            self._listen()
        self._watch_process()
        if self.proc.pid is not None:
            host_channel.plugin_started(self.name, self.proc.pid, self._socket.socket_addr, self.get_display_name())
        return self

    async def stop(self, uninstall: bool = False):
        try:
            start_time = time()
            if self.passive:
                return
            self.log.info(f"Shutting down {self.get_display_name()}")
            self._stopping = True
            host_channel.report("plugin_stopping", name=self.name, pid=self.proc.pid if self.proc else None)

            pending: set[Task[None]] | None = None;

            if uninstall:
                _, pending = await wait([
                    create_task(self._announce_uninstall())
                ], timeout=1)

            self.terminate() # the plugin process will handle SIGTERM and shut down cleanly without a socket message

            if self._listener_task is not None:
                self._listener_task.cancel()
            
            await self.kill_if_still_running()

            if pending:
                for pending_task in pending:
                    pending_task.cancel()

            self.log.info(f"Plugin {self.get_display_name()} has been stopped in {time() - start_time:.1f}s")
        except Exception as e:
            self.log.error(f"Error during shutdown for plugin {self.get_display_name()}: {str(e)}\n{format_exc()}")

    async def _announce_uninstall(self):
        # With the core on the calls this opens a new connection, which the plugin would only read after the SIGTERM,
        # too late for `_uninstall`: so it has to answer first.
        confirm = self._listener_task is None
        await self._socket.write_single_line(dumps({ "uninstall": True, "confirm": confirm }, ensure_ascii=False))
        if confirm:
            await self._socket.read_single_line()

    async def kill_if_still_running(self):
        start_time = time()
        while self.proc and self.proc.is_alive():
            elapsed_time = time() - start_time
            if elapsed_time >= 5:
                self.log.warning(f"Plugin {self.get_display_name()} still alive 5 seconds after stop request! Sending SIGKILL!")
                self.terminate(True)
            await sleep(0.1)


    def terminate(self, kill: bool = False):
        if self.proc and self.proc.is_alive():
            if kill:
                self.proc.kill()
            else:
                self.proc.terminate()