from typing import Any, TypedDict
from enum import IntEnum

class SocketMessageType(IntEnum):
    CALL = 0
    RESPONSE = 1
    EVENT = 2

class SocketResponseDict(TypedDict):
    type: SocketMessageType
    id: str
    success: bool
    res: Any
