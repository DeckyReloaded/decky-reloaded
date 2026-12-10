import platform, os

# Decky's names, which plugins may read; DeckyReloaded only runs on Linux
ON_WINDOWS = False
ON_MAC = False
ON_LINUX = True

ON_ARM64 = platform.machine() in ("arm64", "aarch64")

from .localplatformlinux import *
from . import localplatformlinux as localplatform

def get_privileged_path() -> str:
    '''Get path accessible by elevated user. Holds plugins, decky loader and decky loader configs'''
    return localplatform.get_privileged_path()

def get_unprivileged_path() -> str:
    '''Get path accessible by non-elevated user. Holds plugin configuration, plugin data and plugin logs. Externally referred to as the 'Homebrew' directory'''
    return localplatform.get_unprivileged_path()

def get_unprivileged_user() -> str:
    '''Get user that should own files made in unprivileged path'''
    return localplatform.get_unprivileged_user()

def get_chown_plugin_path() -> bool:
    return os.getenv("CHOWN_PLUGIN_PATH", "1") == "1"
