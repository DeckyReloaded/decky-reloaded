#!/usr/bin/env python3.14
"""A test machine in QEMU without a window, for the installer on other systems (WSL with KVM).

    vm.py NAME start [--iso PATH] [--size 64G] [--ssh PORT] [--mem 8G]  disk ~/drl-vm/NAME.qcow2, UEFI, SSH on localhost:PORT
    vm.py NAME shot FILE.png                                   the screen
    vm.py NAME keys KEY...                                     QEMU key names: ret tab esc ctrl-alt-f2 shift-a spc ...
    vm.py NAME type TEXT                                       text as key presses (US layout)
    vm.py NAME stop                                            off at once, like pulling the plug
    vm.py NAME eject                                           takes the ISO out

Needs qemu-system-x86, qemu-utils and ovmf, and the user in the kvm group.
"""

import json
import shutil
import socket
import subprocess
import sys
import time
from pathlib import Path

HOME = Path.home() / "drl-vm"
OVMF = Path("/usr/share/OVMF")
SHIFTED = {
    **{c: c.lower() for c in "ABCDEFGHIJKLMNOPQRSTUVWXYZ"},
    "!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "^": "6", "&": "7", "*": "8", "(": "9", ")": "0",
    "_": "minus", "+": "equal", "{": "bracket_left", "}": "bracket_right", ":": "semicolon", '"': "apostrophe",
    "~": "grave_accent", "|": "backslash", "<": "comma", ">": "dot", "?": "slash",
}
PLAIN = {
    " ": "spc", "-": "minus", "=": "equal", "[": "bracket_left", "]": "bracket_right", ";": "semicolon",
    "'": "apostrophe", "`": "grave_accent", "\\": "backslash", ",": "comma", ".": "dot", "/": "slash", "\n": "ret",
}


def qmp(name: str, command: str, **arguments) -> dict:
    with socket.socket(socket.AF_UNIX) as s:
        s.connect(str(HOME / f"{name}.qmp"))
        stream = s.makefile("rw")
        stream.readline()  # the greeting
        for message in ({"execute": "qmp_capabilities"}, {"execute": command, "arguments": arguments}):
            stream.write(json.dumps(message) + "\n")
            stream.flush()
            while True:
                answer = json.loads(stream.readline())
                if "event" not in answer:
                    break
        if "error" in answer:
            sys.exit(f"FAIL: {answer['error']}")
        return answer


def hmp(name: str, line: str) -> str:
    return qmp(name, "human-monitor-command", **{"command-line": line}).get("return", "")


def start(name: str, iso: str | None, size: str, ssh: int, memory: str) -> None:
    HOME.mkdir(exist_ok=True)
    disk, nvram = HOME / f"{name}.qcow2", HOME / f"{name}.vars.fd"
    if not disk.exists():
        subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", str(disk), size], check=True)
    if not nvram.exists():
        shutil.copy(OVMF / "OVMF_VARS_4M.fd", nvram)
    command = [
        "qemu-system-x86_64", "-name", name, "-machine", "q35,accel=kvm", "-cpu", "host", "-smp", "4", "-m", memory,
        "-drive", f"if=pflash,format=raw,readonly=on,file={OVMF / 'OVMF_CODE_4M.fd'}",
        "-drive", f"if=pflash,format=raw,file={nvram}",
        "-drive", f"id=hd,if=none,format=qcow2,file={disk}", "-device", "virtio-blk-pci,drive=hd,bootindex=1",
        "-device", "virtio-vga", "-display", "none",
        "-device", "qemu-xhci", "-device", "usb-tablet",
        "-netdev", f"user,id=net,hostfwd=tcp:127.0.0.1:{ssh}-:22", "-device", "virtio-net-pci,netdev=net",
        "-qmp", f"unix:{HOME / f'{name}.qmp'},server,nowait",
        "-device", "ide-cd,drive=cd,id=cdrom,bootindex=0", "-drive", f"id=cd,if=none,media=cdrom,readonly=on{f',file={iso}' if iso else ''}",
        "-daemonize", "-pidfile", str(HOME / f"{name}.pid"),
    ]
    subprocess.run(command, check=True)
    print(f"started {name}, SSH on 127.0.0.1:{ssh}")


def keys_of(text: str) -> list[str]:
    keys = []
    for c in text:
        if c in SHIFTED:
            keys.append(f"shift-{SHIFTED[c]}")
        elif c in PLAIN:
            keys.append(PLAIN[c])
        elif c.isalnum():
            keys.append(c)
        else:
            sys.exit(f"FAIL: no key for {c!r}")
    return keys


def main() -> None:
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    name, action, rest = sys.argv[1], sys.argv[2], sys.argv[3:]
    if action == "start":
        options = dict(zip(rest[::2], rest[1::2]))
        start(name, options.get("--iso"), options.get("--size", "64G"), int(options.get("--ssh", "2222")), options.get("--mem", "8G"))
    elif action == "shot":
        qmp(name, "screendump", filename=str(Path(rest[0]).resolve()), format="png")
        print(rest[0])
    elif action in ("keys", "type"):
        for key in rest if action == "keys" else keys_of(" ".join(rest)):
            hmp(name, f"sendkey {key}")
            time.sleep(0.08)  # GRUB and consoles drop keys that come faster
    elif action == "stop":
        qmp(name, "quit")
    elif action == "eject":
        qmp(name, "eject", id="cdrom", force=True)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
