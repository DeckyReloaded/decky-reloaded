# The shared plugin host. Every plugin process is forked from multiprocessing's forkserver, which imports this module
# once at its start: the plugin-side code is then shared by all plugins instead of loaded again by each (about 20 MiB
# less per plugin). Nothing plugin-specific may happen here: the decky module reads the plugin's environment and is
# imported in the plugin's own process, as before.
import gc

try:
    from . import sandboxed_plugin  # noqa: F401  # pyright: ignore[reportUnusedImport]
except Exception:  # the forkserver skips only ImportError; anything else here would stop every plugin
    pass

gc.freeze()  # shared objects stay out of garbage collection, so plugins don't copy their memory pages
