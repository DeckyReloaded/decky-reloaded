import ssl
import uuid
import os
import subprocess
from hashlib import sha256
import importlib.metadata

import certifi
import aiohttp.web  # pyright: ignore[reportUnusedImport]  # in Decky it is there after a plugin's `import aiohttp` alone
from aiohttp import ClientSession
from .localplatform import localplatform
from .enums import UserType
from logging import getLogger
from packaging.version import Version

# global vars
csrf_token = str(uuid.uuid4())
ssl_ctx = ssl.create_default_context(cafile=certifi.where())

logger = getLogger("Main")

def get_ssl_context():
    return ssl_ctx

def get_csrf_token():
    return csrf_token

# Get the default homebrew path unless a home_path is specified. home_path argument is deprecated
def get_homebrew_path() -> str:
    return localplatform.get_unprivileged_path()

# Recursively create path and chown as user
def mkdir_as_user(path: str, recursive: bool = True):
    path = os.path.realpath(path)
    os.makedirs(path, exist_ok=True)
    localplatform.chown(path, recursive=recursive)

# Fetches the version of loader
# The Decky Loader whose contract DeckyReloaded keeps (plan: base 3.3.1). Plugins read it in DECKY_VERSION and compare it with the
# Decky they need; DeckyReloaded's own version is DRL_VERSION.
DECKY_COMPAT_VERSION = "v3.3.1"


def get_loader_version() -> str:
    try:
        # Normalize Python-style version to conform to Decky style
        v = Version(importlib.metadata.version("decky_loader"))
        if v.major == 0 and v.minor == 0 and v.micro == 0:
            # We are probably running from source
            return "dev"

        version_str = f'v{v.major}.{v.minor}.{v.micro}'

        if v.pre:  # as the release tag, 1.0.0-rc.1 (Decky's 1.0.0-pre1 is the same version to Python)
            version_str += f'-rc.{v.pre[1]}'

        if v.post:
            version_str += f'-dev{v.post}'

        return version_str
    except Exception as e:
        logger.warning(f"Failed to execute get_loader_version(): {str(e)}")
        return "unknown"

user_agent = f"DeckyReloaded/{get_loader_version()} (https://github.com/DeckyReloaded/decky-reloaded)"

# returns the appropriate system python paths
def get_system_pythonpaths() -> list[str]:
    try:
        # run as the normal user to also include user python paths
        proc = subprocess.run(["python3", "-c", "import sys; print('\\n'.join(x for x in sys.path if x))"],
                              capture_output=True, user=get_user_id(), env={})
        proc.check_returncode()

        versions = [x.strip() for x in proc.stdout.decode().strip().split("\n")]
        return [x for x in versions if x and not x.isspace()]
    except Exception as e:
        logger.warning(f"Failed to execute get_system_pythonpaths(): {str(e)}")
        return []

# Download Remote Binaries to local Plugin
async def download_remote_binary_to_path(url: str, binHash: str, path: str) -> bool:
    rv = False
    try:
        if os.access(os.path.dirname(path), os.W_OK):
            async with ClientSession() as client:
                res = await client.get(url, ssl=get_ssl_context())
                if res.status == 200:
                    logger.debug("Download attempt of URL: " + url)
                    data = await res.read()
                    remoteHash = sha256(data).hexdigest()
                    if binHash == remoteHash:
                        with open(path, 'wb') as f:
                            f.write(data)
                            rv = True
                    else:
                        raise Exception(f"Fatal Error: Hash Mismatch for remote binary {path}@{url}")
                else:
                    rv = False
    except Exception as e:
        logger.error("Error during download " + str(e))
        rv = False

    return rv

# Deprecated
def set_user():
    pass

# Deprecated
def set_user_group() -> str:
    return get_user_group()

#########
# Below is legacy code, provided for backwards compatibility.
#########

# Get the user id hosting the plugin loader
def get_user_id() -> int:
    return localplatform.localplatform._get_user_id() # pyright: ignore [reportPrivateUsage]

# Get the user hosting the plugin loader
def get_user() -> str:
    return localplatform.localplatform._get_user() # pyright: ignore [reportPrivateUsage]

# Get the effective user id of the running process
def get_effective_user_id() -> int:
    return localplatform.localplatform._get_effective_user_id() # pyright: ignore [reportPrivateUsage]

# Get the effective user of the running process
def get_effective_user() -> str:
    return localplatform.localplatform._get_effective_user() # pyright: ignore [reportPrivateUsage]

# Get the effective user group id of the running process
def get_effective_user_group_id() -> int:
    return localplatform.localplatform._get_effective_user_group_id() # pyright: ignore [reportPrivateUsage]

# Get the effective user group of the running process
def get_effective_user_group() -> str:
    return localplatform.localplatform._get_effective_user_group() # pyright: ignore [reportPrivateUsage]

# Get the user owner of the given file path.
def get_user_owner(file_path: str) -> str:
    return localplatform.localplatform._get_user_owner(file_path) # pyright: ignore [reportPrivateUsage]

# Get the user group of the given file path, or the user group hosting the plugin loader
def get_user_group(file_path: str | None = None) -> str:
    return localplatform.localplatform._get_user_group(file_path) # pyright: ignore [reportPrivateUsage]

# Get the group id of the user hosting the plugin loader
def get_user_group_id() -> int:
    return localplatform.localplatform._get_user_group_id() # pyright: ignore [reportPrivateUsage]

# Get the default home path unless a user is specified
def get_home_path(username: str | None = None) -> str:
    # TODO hardcoded root is kinda a hack
    return localplatform.get_home_path(UserType.EFFECTIVE_USER if username == "root" else UserType.HOST_USER)

async def is_systemd_unit_active(unit_name: str) -> bool:
    return await localplatform.service_active(unit_name)

async def stop_systemd_unit(unit_name: str) -> bool:
    return await localplatform.service_stop(unit_name)

async def start_systemd_unit(unit_name: str) -> bool:
    return await localplatform.service_start(unit_name)
