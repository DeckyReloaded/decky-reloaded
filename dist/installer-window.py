#!/usr/bin/env python3
"""The installer's window: install DeckyReloaded, update it, go back to Decky Loader (docs/design/installer-window.md).

    installer-window.py [path of decky-reloaded.sh]     without it: the one next to this file

It only asks and shows. decky-reloaded.sh does the work, on its own: closing or killing the window never stops it.
Needs GTK 4 and PyGObject; without them, or without a screen, it ends with code 3 and the caller shows the text menu.
It runs on the system's own Python, so nothing newer than Python 3.11.
"""

import base64
import fcntl
import os
import re
import shutil
import socket
import subprocess
import sys
import threading
import time
import traceback
from pathlib import Path

try:
    import gi

    gi.require_version("Gdk", "4.0")
    gi.require_version("Gtk", "4.0")
    from gi.repository import Gdk, Gio, GLib, Gtk, Pango
except (ImportError, ValueError):
    Gtk = None

APP_ID = "io.github.deckyreloaded.installer"  # the name of its shortcut too
NO_WINDOW = 3
CANCELLED = 126  # pkexec's code when its password window is closed
DOUBLE_TAP = 0.5  # seconds a new page takes no click: the second tap was meant for the page before
QUIET = 120  # seconds without news, after which the window may be closed during the work

# A language needs only the texts it has: the rest is English.
TEXT = {
    "en": {
        "window": "DeckyReloaded installer",
        "tagline": "Plugins for Game Mode",
        "on_device": "On this device",
        "is_none": "Not installed",
        "is_running": "Running",
        "is_stopped": "Not running",
        "is_parked": "Kept, ready to come back",
        "is_changing": "Changing now",
        "loading": "Looking at this device…",
        "install_title": "Install DeckyReloaded",
        "install_over": "It takes over from Decky Loader and starts with a copy of your plugins and settings.",
        "install_again": "It takes over from Decky Loader and continues with the plugins and settings DeckyReloaded "
                         "had before.",
        "install_new": "It adds plugins to the Quick Access menu in Game Mode.",
        "keep_1": "Decky Loader and its folder stay as they are",
        "keep_2": "You can go back at any time, even without internet",
        "new_1": "Steam and your games are not changed",
        "new_2": "You can remove it at any time",
        "install": "Install",
        "install_beta": "Install the beta",
        "manage_running": "DeckyReloaded is running",
        "manage_stopped": "DeckyReloaded is not running",
        "manage_waiting": "Decky Loader is waiting to come back",
        "manage_waiting_text": "The last switch did not finish. Your plugins and settings are safe.",
        "manage_text": "What would you like to do?",
        "update": "Update DeckyReloaded",
        "update_text": "Installs the newest version. Plugins and settings stay.",
        "again": "Install DeckyReloaded again",
        "again_text": "Repairs it by installing the newest version. Plugins and settings stay.",
        "go_back": "Go back to Decky Loader",
        "go_back_text": "Quick, and works without internet.",
        "blocked_text": "Something is in the way. See what to do.",
        "blocked_title": "Going back is not possible yet",
        "check_again": "Check again",
        "anyway": "Go back all the same",
        "return": "Use DeckyReloaded",
        "remove": "Remove DeckyReloaded",
        "remove_text": "Your plugins and settings are kept.",
        "rollback": "Switch to version {version}",
        "report": "Save a report",
        "beta": "Get the beta",
        "back_title": "Go back to Decky Loader?",
        "back_1": "Decky Loader starts with the plugins and settings from before you installed DeckyReloaded.",
        "back_2": "Plugins and changes made since then will not be in Decky Loader. They are kept in {folder}; "
                  "nothing is deleted.",
        "back_3": "If you install DeckyReloaded again, it continues with them.",
        "remove_title": "Remove DeckyReloaded?",
        "remove_1": "Plugins disappear from Game Mode. Steam and your games are not changed.",
        "remove_2": "Your plugins and settings are kept in {folder}. Nothing of yours is deleted.",
        "beta_title": "Install the beta?",
        "beta_1": "A beta may have more problems. When none is newer than the stable version, you get the stable one.",
        "beta_2": "You can go back to Decky Loader at any time.",
        "rollback_title": "Switch to version {version}?",
        "rollback_1": "Plugins and settings stay. It works without internet.",
        "rollback_2": "The version you have now is kept, so you can switch again.",
        "rollback_yes": "Switch the version",
        "cancel": "Cancel",
        "password_title": "Your account has no password",
        "password_text": "The system asks for one before anything can be changed. The installer can set a temporary "
                         "one for you.",
        "password_is": "The temporary password is “{password}”",
        "password_removed": "It is removed at the end, also when something goes wrong.",
        "password_yes": "Set it and continue",
        "network_check": "Checking the internet connection…",
        "offline_title": "No internet connection",
        "offline_text": "Nothing was changed. Connect to the internet and try again.",
        "offline_back": "Going back to Decky Loader works without internet.",
        "retry": "Try again",
        "done": "Done",
        "work_install": "Installing DeckyReloaded",
        "work_update": "Updating DeckyReloaded",
        "work_uninstall": "Going back to Decky Loader",
        "work_remove": "Removing DeckyReloaded",
        "work_rollback": "Switching the version",
        "work_return": "Turning DeckyReloaded on",
        "work_report": "Saving the report",
        "work_text": "Leave the device on. This takes a few minutes at most.",
        "work_quick": "Leave the device on. This is usually quick.",
        "work_quiet": "Nothing new for a while. You can close this window: the work goes on, and you can open it "
                      "again to look.",
        "work_password": "Enter your password in the window that opens.",
        "steps_install": ["Check this device", "Download", "Copy plugins and settings", "Start DeckyReloaded",
                          "Make sure it works"],
        "steps_update": ["Check this device", "Download", "Put the new version in place", "Start DeckyReloaded",
                         "Make sure it works"],
        "steps_uninstall": ["Stop DeckyReloaded", "Put Decky Loader’s folder back", "Start Decky Loader"],
        "steps_remove": ["Stop DeckyReloaded", "Set plugins and settings aside", "Clean up"],
        "steps_rollback": ["Stop DeckyReloaded", "Switch the version", "Make sure it works"],
        "steps_return": ["Stop Decky Loader", "Start DeckyReloaded", "Make sure it works"],
        "steps_report": ["Collect the logs"],
        "step_done": "{step}, done",
        "step_now": "{step}, in progress",
        "step_next": "{step}, waiting",
        "details": "Details",
        "done_install": "DeckyReloaded is ready",
        "done_install_text": "Return to Game Mode and open the Quick Access menu to find your plugins.",
        "way_back": "To go back to Decky Loader, open DeckyReloaded from the application menu in Desktop Mode.",
        "done_update": "DeckyReloaded is updated",
        "done_update_text": "Your plugins and settings stayed as they were.",
        "done_uninstall": "Decky Loader is back",
        "done_uninstall_text": "Your plugins and settings are as they were before you installed DeckyReloaded.",
        "done_off": "Decky Loader is back, but not running",
        "done_off_text": "If it was off before you installed DeckyReloaded, it stays off. Otherwise restart the "
                         "device; if it still does not run, install Decky Loader again. Your plugins stay.",
        "done_remove": "DeckyReloaded is removed",
        "done_remove_text": "Your plugins and settings are kept in the folder {folder}.",
        "done_rollback": "The version is switched",
        "done_rollback_text": "The version before is kept, so you can switch again.",
        "done_report": "The report is saved",
        "done_report_text": "It has your plugins’ logs. Look through it before you send it to anyone.",
        "gaming": "Return to Game Mode",
        "gaming_failed": "Game Mode did not start. Use the “Return to Gaming Mode” icon on the desktop.",
        "close": "Close",
        "open_folder": "Open the folder",
        "failed_install": "DeckyReloaded was not installed",
        "failed_update": "The update did not finish",
        "failed_uninstall": "Going back did not finish",
        "failed_remove": "DeckyReloaded was not removed",
        "failed_rollback": "The version was not switched",
        "failed_return": "DeckyReloaded was not turned on",
        "failed_report": "The report was not saved",
        "advice": "Try again. If it fails again, save a report.",
        "from_installer": "Message from the installer:",
        "error_no_space": "There is not enough free space. Free some and try again.",
        "error_download": "The download failed. Check the internet connection.",
        "error_not_started": "That version of DeckyReloaded did not start.",
        "error_busy": "DeckyReloaded is installing an update right now. Try again in a few minutes.",
        "now_drl": "DeckyReloaded is running with your plugins.",
        "now_decky": "Decky Loader is running with your plugins.",
        "now_none": "Plugins are not running now. Steam, your games and your plugins’ files are safe.",
        "now_unknown": "The installer cannot tell what is running now. Steam and your games are not affected.",
        "stopped": "The work stopped before the end.",
        "not_so": "The installer reported no error, but this device is not as it should be now.",
        "no_state": "This device could not be checked",
        "cancelled": "Cancelled. Nothing was changed.",
    },
    "pl": {
        "window": "Instalator DeckyReloaded",
        "tagline": "Pluginy w trybie gry",
        "on_device": "Na tym urządzeniu",
        "is_none": "Niezainstalowany",
        "is_running": "Działa",
        "is_stopped": "Nie działa",
        "is_parked": "Czeka na powrót",
        "is_changing": "Trwa zmiana",
        "loading": "Sprawdzam to urządzenie…",
        "install_title": "Zainstaluj DeckyReloaded",
        "install_over": "Zastąpi Decky Loader i użyje kopii Twoich pluginów i ustawień.",
        "install_again": "Zastąpi Decky Loader i wróci do pluginów i ustawień, które DeckyReloaded miał wcześniej.",
        "install_new": "Dodaje pluginy do menu szybkiego dostępu w trybie gry.",
        "keep_1": "Decky Loader i jego folder zostają bez zmian",
        "keep_2": "Możesz wrócić w każdej chwili, nawet bez internetu",
        "new_1": "Steam i gry zostają bez zmian",
        "new_2": "Możesz go usunąć w każdej chwili",
        "install": "Zainstaluj",
        "install_beta": "Zainstaluj betę",
        "manage_running": "DeckyReloaded działa",
        "manage_stopped": "DeckyReloaded nie działa",
        "manage_waiting": "Decky Loader czeka na powrót",
        "manage_waiting_text": "Ostatnia zmiana loadera nie dobiegła końca. Pluginy i ustawienia są bezpieczne.",
        "manage_text": "Co chcesz zrobić?",
        "update": "Zaktualizuj DeckyReloaded",
        "update_text": "Instaluje najnowszą wersję. Pluginy i ustawienia zostają.",
        "again": "Zainstaluj DeckyReloaded ponownie",
        "again_text": "Naprawi go, instalując najnowszą wersję. Pluginy i ustawienia zostaną.",
        "go_back": "Wróć do Decky Loadera",
        "go_back_text": "Szybko i bez internetu.",
        "blocked_text": "Coś stoi na przeszkodzie. Zobacz, co zrobić.",
        "blocked_title": "Powrót nie jest jeszcze możliwy",
        "check_again": "Sprawdź ponownie",
        "anyway": "Wróć mimo to",
        "return": "Włącz DeckyReloaded",
        "remove": "Usuń DeckyReloaded",
        "remove_text": "Pluginy i ustawienia zostaną zachowane.",
        "rollback": "Przełącz na wersję {version}",
        "report": "Zapisz raport",
        "beta": "Pobierz betę",
        "back_title": "Wrócić do Decky Loadera?",
        "back_1": "Decky Loader uruchomi się z pluginami i ustawieniami sprzed instalacji DeckyReloaded.",
        "back_2": "Nie będzie w nim pluginów dodanych ani zmian wprowadzonych później. Zostaną w folderze {folder}; "
                  "nic nie zostanie usunięte.",
        "back_3": "Gdy znów zainstalujesz DeckyReloaded, będzie ich dalej używać.",
        "remove_title": "Usunąć DeckyReloaded?",
        "remove_1": "Pluginy znikną z trybu gry. Steam i gry zostają bez zmian.",
        "remove_2": "Pluginy i ustawienia zostaną w folderze {folder}. Nic Twojego nie zostanie usunięte.",
        "beta_title": "Zainstalować betę?",
        "beta_1": "Beta może mieć więcej błędów. Gdy nie ma bety nowszej od wersji stabilnej, zainstaluje się stabilna.",
        "beta_2": "Możesz wrócić do Decky Loadera w każdej chwili.",
        "rollback_title": "Przełączyć na wersję {version}?",
        "rollback_1": "Pluginy i ustawienia zostają. Działa bez internetu.",
        "rollback_2": "Obecna wersja zostanie zachowana, więc możesz do niej wrócić.",
        "rollback_yes": "Przełącz wersję",
        "cancel": "Anuluj",
        "password_title": "Twoje konto nie ma hasła",
        "password_text": "System wymaga hasła, zanim cokolwiek zmieni. Instalator może ustawić tymczasowe.",
        "password_is": "Tymczasowe hasło to „{password}”",
        "password_removed": "Zostanie usunięte na końcu, także gdy coś się nie uda.",
        "password_yes": "Ustaw i kontynuuj",
        "network_check": "Sprawdzam połączenie z internetem…",
        "offline_title": "Brak internetu",
        "offline_text": "Nic nie zostało zmienione. Połącz się z internetem i spróbuj ponownie.",
        "offline_back": "Powrót do Decky Loadera działa bez internetu.",
        "retry": "Spróbuj ponownie",
        "done": "Gotowe",
        "work_install": "Instaluję DeckyReloaded",
        "work_update": "Aktualizuję DeckyReloaded",
        "work_uninstall": "Wracam do Decky Loadera",
        "work_remove": "Usuwam DeckyReloaded",
        "work_rollback": "Przełączam wersję",
        "work_return": "Włączam DeckyReloaded",
        "work_report": "Zapisuję raport",
        "work_text": "Nie wyłączaj urządzenia. Potrwa to najwyżej kilka minut.",
        "work_quick": "Nie wyłączaj urządzenia. To zwykle trwa krótko.",
        "work_quiet": "Od dłuższej chwili nic nowego. Możesz zamknąć to okno: praca będzie trwać, a okno możesz "
                      "otworzyć ponownie.",
        "work_password": "Wpisz swoje hasło w oknie, które się otworzy.",
        "steps_install": ["Sprawdzenie urządzenia", "Pobieranie", "Kopiowanie pluginów i ustawień",
                          "Uruchomienie DeckyReloaded", "Sprawdzenie, czy działa"],
        "steps_update": ["Sprawdzenie urządzenia", "Pobieranie", "Przełączenie na nową wersję",
                         "Uruchomienie DeckyReloaded", "Sprawdzenie, czy działa"],
        "steps_uninstall": ["Zatrzymanie DeckyReloaded", "Przywrócenie folderu Decky Loadera",
                            "Uruchomienie Decky Loadera"],
        "steps_remove": ["Zatrzymanie DeckyReloaded", "Przeniesienie pluginów i ustawień", "Sprzątanie"],
        "steps_rollback": ["Zatrzymanie DeckyReloaded", "Przełączenie wersji", "Sprawdzenie, czy działa"],
        "steps_return": ["Zatrzymanie Decky Loadera", "Uruchomienie DeckyReloaded", "Sprawdzenie, czy działa"],
        "steps_report": ["Zbieranie logów"],
        "step_done": "{step}, gotowe",
        "step_now": "{step}, w toku",
        "step_next": "{step}, czeka",
        "details": "Szczegóły",
        "done_install": "DeckyReloaded jest gotowy",
        "done_install_text": "Wróć do trybu gry i otwórz menu szybkiego dostępu: tam są Twoje pluginy.",
        "way_back": "Aby wrócić do Decky Loadera, otwórz DeckyReloaded z menu aplikacji w trybie pulpitu.",
        "done_update": "DeckyReloaded jest zaktualizowany",
        "done_update_text": "Pluginy i ustawienia zostały bez zmian.",
        "done_uninstall": "Decky Loader wrócił",
        "done_uninstall_text": "Pluginy i ustawienia są takie jak przed instalacją DeckyReloaded.",
        "done_off": "Decky Loader wrócił, ale nie działa",
        "done_off_text": "Jeśli był wyłączony przed instalacją DeckyReloaded, taki zostaje. W przeciwnym razie "
                         "uruchom urządzenie ponownie, a gdy to nie pomoże, zainstaluj Decky Loader jeszcze raz. "
                         "Pluginy zostaną.",
        "done_remove": "DeckyReloaded został usunięty",
        "done_remove_text": "Pluginy i ustawienia są zachowane w folderze {folder}.",
        "done_rollback": "Wersja jest przełączona",
        "done_rollback_text": "Poprzednia wersja została zachowana, więc możesz do niej wrócić.",
        "done_report": "Raport jest zapisany",
        "done_report_text": "Zawiera logi pluginów. Przejrzyj go, zanim go komuś wyślesz.",
        "gaming": "Wróć do trybu gry",
        "gaming_failed": "Tryb gry się nie uruchomił. Użyj ikony powrotu do trybu gry na pulpicie.",
        "close": "Zamknij",
        "open_folder": "Otwórz folder",
        "failed_install": "DeckyReloaded nie został zainstalowany",
        "failed_update": "Aktualizacja nie dobiegła końca",
        "failed_uninstall": "Powrót nie dobiegł końca",
        "failed_remove": "DeckyReloaded nie został usunięty",
        "failed_rollback": "Wersja nie została przełączona",
        "failed_return": "DeckyReloaded nie został włączony",
        "failed_report": "Raport nie został zapisany",
        "advice": "Spróbuj ponownie. Jeśli znów się nie uda, zapisz raport.",
        "from_installer": "Komunikat instalatora:",
        "error_no_space": "Brakuje wolnego miejsca. Zwolnij trochę i spróbuj ponownie.",
        "error_download": "Pobieranie się nie udało. Sprawdź połączenie z internetem.",
        "error_not_started": "Ta wersja DeckyReloaded się nie uruchomiła.",
        "error_busy": "DeckyReloaded właśnie instaluje aktualizację. Spróbuj ponownie za kilka minut.",
        "now_drl": "DeckyReloaded działa, a z nim Twoje pluginy.",
        "now_decky": "Decky Loader działa, a z nim Twoje pluginy.",
        "now_none": "Pluginy teraz nie działają. Steam, gry i pliki pluginów są bezpieczne.",
        "now_unknown": "Instalator nie wie, co teraz działa. Steam i gry są bezpieczne.",
        "stopped": "Praca została przerwana przed końcem.",
        "not_so": "Instalator nie zgłosił błędu, ale stan urządzenia nie jest taki, jaki powinien być.",
        "no_state": "Nie udało się sprawdzić urządzenia",
        "cancelled": "Anulowano. Nic nie zostało zmienione.",
    },
}

TEMPORARY_PASSWORD = "Decky!"  # TEMP_PASS in decky-reloaded.sh
KEPT_FOLDER = "~/\u2060homebrew-\u2060reloaded"  # never broken at the end of a line

STATE = {
    "drl": ("none", "running", "stopped"),
    "decky": ("none", "running", "parked", "stopped"),
    "can_go_back": ("yes", "no"),
    "drl_version": None, "decky_version": None, "kept_version": None, "why_not": None,
}

# What `state` must say after the work: the script's own word that it is done is not enough.
RESULT = {"install": ("drl", "running"), "update": ("drl", "running"), "rollback": ("drl", "running"),
          "return": ("drl", "running"),
          "uninstall": ("decky", "running"), "remove": ("drl", "none")}


def language(env):
    """The first language of the system that has texts here."""
    system = env.get("LC_ALL") or env.get("LC_MESSAGES") or env.get("LANG") or "en"
    wanted = f"{env.get('LANGUAGE', '')}:{system}" if system not in ("C", "POSIX") else system
    return next((code for code in re.split(r"[:_.@]", wanted) if code in TEXT), "en")


def read_state(text):
    """`decky-reloaded.sh state` as a dict; None when it is no answer."""
    state = {key: "" for key in STATE}
    for line in text.splitlines():
        key, _, value = line.partition("=")
        if key in STATE and (STATE[key] is None or value in STATE[key]):
            state[key] = value.strip()[:32 if key.endswith("_version") else None]
    return state if state["drl"] and state["decky"] else None


def screen_for(state):
    if state is None:
        return "trouble"
    if state["drl"] != "none":
        return "manage"
    # a switch cut off half way: DeckyReloaded is not there, and Decky Loader's folder still waits or it was not started
    return "manage" if state["decky"] in ("parked", "stopped") and state["can_go_back"] == "yes" else "install"


def turns_on(state):
    """Whether `rollback` turns the version in use on again (`other_version` in decky-reloaded.sh): there is no other then."""
    return state["drl"] == "none" or state["drl"] == "stopped" and state["kept_version"] == state["drl_version"]


def running_now(state):
    if state is None:
        return "now_unknown"
    if state["drl"] == "running":
        return "now_drl"
    return "now_decky" if state["decky"] == "running" else "now_none"


def way_to_root(action, passwd_status):
    """`none`, `desktop` (its password window) or `temporary` (the user must agree first)."""
    if action == "report":
        return "none"
    return "temporary" if passwd_status.split()[1:2] == ["NP"] else "desktop"


def passwd_status():
    try:
        return subprocess.run(["passwd", "-S"], capture_output=True, text=True, stdin=subprocess.DEVNULL).stdout
    except OSError:
        return ""


def ask_state(source):
    """`source` is the script's text: going back removes the installed script, and the window still asks after that."""
    try:
        answer = subprocess.run(["bash", "-s", "state"], input=source, capture_output=True, text=True, errors="replace",
                                timeout=20)
        return read_state(answer.stdout)
    except (OSError, subprocess.TimeoutExpired):
        return None


def online():
    if os.environ.get("https_proxy") or os.environ.get("HTTPS_PROXY"):
        return True  # only curl knows how to go through it
    try:
        socket.create_connection(("github.com", 443), timeout=6).close()
        return True
    except OSError:
        return False


class Progress:
    """What the script's lines say so far."""

    def __init__(self):
        self.kind, self.step, self.steps = "", 0, 0
        self.error, self.code, self.report, self.exit = "", "", "", None

    def feed(self, line):
        if match := re.fullmatch(r"@step (\d{1,3})/(\d{1,3})", line):
            self.steps = self.steps or int(match[2])
            if int(match[2]) == self.steps:  # else the way back inside a failed install
                self.step = int(match[1])
        elif match := re.fullmatch(r"@exit (\d{1,3})", line):
            self.exit = int(match[1])
        elif match := re.fullmatch(r"@kind (\w+)", line):
            self.kind = match[1]
        elif match := re.fullmatch(r"@error ([\w-]+)", line):
            self.code = match[1].replace("-", "_")
        elif line.startswith("Error: "):
            self.error = line[7:8].upper() + line[8:]
        elif line.startswith("==> Report saved: "):
            self.report = line[18:]

    @property
    def result(self):
        if self.exit == CANCELLED and not self.step and not self.error:
            return "cancelled"
        return "done" if self.exit == 0 else "failed"


class Work:
    """The script at work, followed through a file and not a pipe, so that it goes on without the window.

    Who holds the lock on the file is at work: the script inherits it, and a window opened again finds it."""

    def __init__(self, file):
        self.file, self.process, self.at, self.rest = Path(file), None, 0, b""

    def is_running(self):
        if self.process:
            self.process.poll()
        try:
            with open(self.file, "rb") as log:
                fcntl.flock(log, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return not self.has_ended()
        except OSError:
            pass
        return False

    def has_ended(self):
        """Also while a program that the script left behind still holds the lock."""
        with open(self.file, "rb") as log:
            log.seek(max(0, log.seek(0, os.SEEK_END) - 4096))
            return re.search(rb"^@exit \d{1,3}$", log.read(), re.MULTILINE) is not None

    def start(self, script, kind, action, args=(), temporary=False):
        """Raises BlockingIOError when another window's work is still running."""
        self.file.parent.mkdir(parents=True, exist_ok=True)
        if self.file.exists() and self.has_ended():
            self.file.unlink()  # someone may still hold its lock
        env = {**os.environ, "DRL_WINDOW": "1", "DRL_WINDOW_LOG": str(self.file)}
        env.pop("DRL_TEMP_PASSWORD", None)
        if temporary:
            env["DRL_TEMP_PASSWORD"] = "yes"
        with open(self.file, "ab") as log:
            fcntl.flock(log, fcntl.LOCK_EX | fcntl.LOCK_NB)
            log.truncate(0)
            log.write(f"@kind {kind}\n".encode())
            log.flush()
            self.at, self.rest = 0, b""
            self.process = subprocess.Popen(
                ["bash", "-c", 'bash "$0" "$@"; code=$?; echo; echo "@exit $code"', str(script), action, *args],
                stdin=subprocess.DEVNULL, stdout=log, stderr=log, env=env, start_new_session=True, cwd="/")

    def read(self):
        """The new whole lines, and whether the work goes on."""
        running = self.is_running()  # before reading: what is written until the end is then read too
        with open(self.file, "rb") as log:
            log.seek(self.at)
            new = log.read()
        self.at += len(new)
        *lines, self.rest = (self.rest + new).split(b"\n")
        return [line.decode(errors="replace").rsplit("\r", 1)[-1] for line in lines], running


def log_folder():
    """In memory where there is such a folder: a full disk must not stop the way back."""
    return Path(os.environ.get("XDG_RUNTIME_DIR") or Path.home() / ".cache") / "decky-reloaded"


# White on nothing, 208 px: the logo.
LOGO = """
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
"""

# The colours of the website: dark, with SteamOS's blue. Every text has at least 4.5:1 on its background.
# Text sizes are in pt: GTK applies the desktop's text size only to those.
CSS = """
window.drl { background: #0E141B; color: #E8ECF0; border-radius: 12px; font-family: "Noto Sans", sans-serif;
  font-size: 12pt; }
window.drl.solid-csd { border-radius: 0; border: 1px solid #64728A; padding: 0; box-shadow: none; }
window.drl.maximized, window.drl.fullscreen, window.drl.tiled { border-radius: 0; }
.drl label { color: inherit; }
.side { background: #17202A; padding: 40px 28px 28px 28px; min-width: 232px; }
.low .side { padding-top: 24px; }
.low .actions { padding-bottom: 24px; }
.low .badge { min-width: 40px; min-height: 40px; }
.side .name { font-size: 16.5pt; font-weight: 800; margin-top: 22px; }
.side .tagline { color: #A3AEBA; font-size: 10.5pt; }
.side .caption { color: #A3AEBA; font-size: 9.75pt; font-weight: 600; margin-bottom: 4px; }
.loader { padding: 12px 0; border-top: 1px solid #2B3745; }
.loader .which { font-weight: 700; font-size: 11.25pt; }
.loader .how { color: #A3AEBA; font-size: 9.75pt; }
.dot { min-width: 10px; min-height: 10px; border-radius: 7px; border: 2px solid #85919F; margin-top: 0.35em; }
.dot.running { background: #4CC38A; border-color: #4CC38A; }
.dot.parked { background: #1A9FFF; border-color: #1A9FFF; }
.dot.changing { border-color: #7CC7FF; }
.dot.stopped { background: #E5B454; border-color: #E5B454; }
.page { padding: 0 48px 20px 48px; }
.actions { padding: 16px 48px 36px 48px; }
.title { font-size: 22.5pt; font-weight: 800; letter-spacing: -0.3px; }
.lead { font-size: 12.75pt; color: #C3CBD4; }
.fact { font-size: 12pt; }
.fact image { color: #4CC38A; -gtk-icon-size: 13.5pt; min-height: 1.45em; }
.fact .bullet { background: #85919F; min-width: 8px; min-height: 8px; border-radius: 4px; margin-top: 0.5em; }
.panel { background: #17202A; border-radius: 8px; padding: 16px 20px; }
.muted { color: #A3AEBA; font-size: 10.5pt; }
.strong { font-weight: 700; }
.notice { background: #17202A; border-left: 3px solid #1A9FFF; border-radius: 4px; padding: 12px 16px; }
.why { background: #2A1D20; border-left: 3px solid #FF8A80; border-radius: 4px; padding: 12px 16px; }
.drl button { background: none; box-shadow: none; text-shadow: none; border: 2px solid transparent; border-radius: 8px;
  min-width: 48px; min-height: 48px; padding: 0 22px; font-size: 12pt; font-weight: 700; color: #E8ECF0; transition: none;
  outline: 3px solid transparent; outline-offset: 3px; }
.drl button:focus-visible { outline: 3px solid #7CC7FF; }
.drl expander-widget:focus-visible > box > title { outline: 3px solid #7CC7FF; outline-offset: -3px; }
.drl button.primary { background: #1A9FFF; color: #04111D; }
.actions button.primary { min-width: 180px; }
.drl button.primary:hover { background: #4DB5FF; }
.drl button.primary:active { background: #1488DD; }
.drl button.plain { border-color: #64728A; }
.drl button.plain:hover { background: #1F2A36; border-color: #8593A8; }
.drl button.plain:active { background: #17202A; }
.drl button.quiet { color: #7CC7FF; font-weight: 600; padding: 0 14px; }
.drl button.quiet:hover { background: #17202A; }
.more { margin-left: -16px; }
.more > flowboxchild { padding: 0; }
.drl button.card { min-height: 54px; padding: 12px 22px; }
.drl button.card .big { font-size: 13.5pt; font-weight: 700; }
.drl button.card .small { font-size: 10.5pt; font-weight: 400; }
.drl button.card.plain .small { color: #A3AEBA; }
.drl button:disabled { color: #A3AEBA; border-color: #2B3745; background: none; }
.drl windowcontrols button { min-width: 48px; min-height: 48px; padding: 0; margin: 6px; color: #C3CBD4; }
.drl windowcontrols button image { background: none; box-shadow: none; }
.drl windowcontrols button:hover { background: #26303D; }
.step { padding: 7px 0; font-size: 12.75pt; color: #A3AEBA; }
.step .mark { min-width: 26px; min-height: 26px; border-radius: 15px; border: 2px solid #64728A; }
.step.now { color: #FFFFFF; font-weight: 700; }
.step.now .mark { -gtk-icon-size: 26px; border-color: transparent; color: #1A9FFF; }
.step.done { color: #E8ECF0; }
.step.done .mark { background: #1A9FFF; border-color: #1A9FFF; color: #04111D; }
.wait { -gtk-icon-size: 32px; color: #1A9FFF; }
.badge { min-width: 56px; min-height: 56px; border-radius: 28px; }
.badge.good { background: #4CC38A; color: #06150D; }
.badge.unsure { background: #E5B454; color: #221703; }
.badge.bad { background: #FF8A80; color: #240705; }
.drl expander-widget > box > title { min-height: 48px; color: #A3AEBA; font-size: 11.25pt; border-radius: 6px; }
.drl expander-widget > box > title:hover { color: #E8ECF0; }
.drl expander-widget expander { margin-right: 8px; }
.log { background: #090D12; border-radius: 8px; }
.log textview, .log textview text { background: none; color: #C3CBD4; font-family: monospace; font-size: 9.75pt; }
"""


def label(text, *classes, wrap=True, **options):
    return Gtk.Label(label=text, xalign=0, wrap=wrap, wrap_mode=Pango.WrapMode.WORD_CHAR, css_classes=list(classes),
                     **options)


def box(*children, vertical=True, gap=0, **options):
    made = Gtk.Box(orientation=Gtk.Orientation.VERTICAL if vertical else Gtk.Orientation.HORIZONTAL, spacing=gap,
                   **options)
    for child in children:
        if child:
            made.append(child)
    return made


def icon(name, size=-1, **options):
    return Gtk.Image(icon_name=name, pixel_size=size, accessible_role=Gtk.AccessibleRole.PRESENTATION, **options)


def facts(*texts, promise=False):
    """A tick for each promise, a dot for what is only to know."""
    def mark():
        return icon("object-select-symbolic", valign=Gtk.Align.START) if promise else Gtk.Box(
            css_classes=["bullet"], valign=Gtk.Align.START)
    return box(*(box(mark(), label(text, hexpand=True), vertical=False, gap=14, css_classes=["fact"])
                 for text in texts if text), gap=12, css_classes=["panel"] if promise else [])


def open_folder(folder):
    Gio.AppInfo.launch_default_for_uri(Path(folder).as_uri(), None)


class Window:
    def __init__(self, app, script):
        self.app, self.script, self.source = app, script, ""
        self.words = {**TEXT["en"], **TEXT[language(os.environ)]}
        self.state, self.progress, self.lines = None, Progress(), []
        self.escape, self.again, self.busy, self.quiet, self.changing = None, self.home, False, False, False
        self.number, self.shown_at = 0, 0.0

        styles = Gtk.CssProvider()
        styles.load_from_data(CSS.encode())
        display = Gdk.Display.get_default()
        # above the user's own theme: its button colours would mix with these
        Gtk.StyleContext.add_provider_for_display(display, styles, Gtk.STYLE_PROVIDER_PRIORITY_USER + 1)

        room = display.get_monitors().get_item(0).get_geometry()
        height = min(620, room.height - 90)
        self.low = height < 560
        self.window = Gtk.ApplicationWindow(
            application=app, title=self.words["window"], css_classes=["drl", "low"] if self.low else ["drl"],
            overflow=Gtk.Overflow.HIDDEN, default_width=min(920, room.width - 40), default_height=height)
        self.window.set_titlebar(Gtk.Box(visible=False))  # the page has the close button; the desktop adds no bar
        self.window.connect("close-request", lambda _: self.busy and not self.quiet)
        keys = Gtk.EventControllerKey()
        keys.connect("key-pressed", self.on_key)
        self.window.add_controller(keys)

        self.side = box(css_classes=["side"])
        self.page = box(css_classes=["page"], gap=18, vexpand=True)
        self.actions = box(vertical=False, gap=12, css_classes=["actions"])
        self.scroller = Gtk.ScrolledWindow(child=self.page, hscrollbar_policy=Gtk.PolicyType.NEVER, vexpand=True)
        top = box(Gtk.Box(hexpand=True), Gtk.WindowControls(side=Gtk.PackType.END, decoration_layout=":close"),
                  vertical=False, height_request=64)
        side = Gtk.ScrolledWindow(child=self.side, hscrollbar_policy=Gtk.PolicyType.NEVER)
        self.window.set_child(box(Gtk.WindowHandle(child=side),
                                  box(Gtk.WindowHandle(child=top), self.scroller, self.actions, hexpand=True),
                                  vertical=False))
        self.paint_side()
        self.home()
        self.window.present()

    def on_key(self, _keys, key, *_):
        if key != Gdk.KEY_Escape or not self.escape:
            return False
        self.escape()
        return True

    def say(self, key):
        text = self.words[key].format(folder=KEPT_FOLDER, password=TEMPORARY_PASSWORD,
                                      version=self.state["kept_version"] if self.state else "")
        return re.sub(r"\b([aiouwzAIOUWZ]) ", "\\1\u00a0", text)  # no line ends with a one-letter word, as Polish wants

    def later(self, work, then):
        """`then` gets what `work` returns, unless another page is shown by that time."""
        number = self.number
        threading.Thread(target=lambda: GLib.idle_add(
            lambda answer: then(answer) if number == self.number else None, work()), daemon=True).start()

    # --- what every page has

    def paint_side(self, known=True):
        while child := self.side.get_first_child():
            self.side.remove(child)
        logo = Gtk.Image(paintable=Gdk.Texture.new_from_bytes(GLib.Bytes.new(base64.b64decode(LOGO))),
                         pixel_size=64 if self.low else 88, halign=Gtk.Align.START,
                         accessible_role=Gtk.AccessibleRole.PRESENTATION)
        loaders = box(label(self.say("on_device"), "caption"), valign=Gtk.Align.END, vexpand=True)
        for name, key in (("DeckyReloaded", "drl"), ("Decky Loader", "decky")) if self.state else ():
            how, version = self.state[key], self.state[f"{key}_version"]
            if self.changing and (key == "drl" or how != "none" and self.progress.kind in ("install", "uninstall", "return")):
                how, version = "changing", ""
            text = self.say(f"is_{how}")
            if version and how != "none":
                text = f"{version}, {text[0].lower()}{text[1:]}"
            loaders.append(box(
                Gtk.Box(css_classes=["dot", how], valign=Gtk.Align.START),
                box(label(name, "which", wrap=False), label(text, "how"), gap=1, hexpand=True),
                vertical=False, gap=12, css_classes=["loader"]))
        loaders.set_visible(known and self.state is not None)
        for child in (logo, label("DeckyReloaded", "name", wrap=False), label(self.say("tagline"), "tagline"), loaders):
            self.side.append(child)

    def button(self, text, on_click, kind="plain", detail=""):
        """With `detail` a wide card of two lines."""
        made = Gtk.Button(css_classes=[kind])
        if detail:
            made.add_css_class("card")
            made.set_child(box(label(text, "big"), label(detail, "small"), gap=2, valign=Gtk.Align.CENTER))
        else:
            made.set_label(text)
        made.connect("clicked", lambda _: on_click() if time.monotonic() - self.shown_at >= DOUBLE_TAP else None)
        return made

    def show(self, title, *content, actions=(), escape=None, badge=None):
        """A new page. The first of `actions`, or else of the page's own buttons, has the focus."""
        self.number, self.shown_at = self.number + 1, time.monotonic()
        for part in (self.page, self.actions):
            while child := part.get_first_child():
                part.remove(child)
        self.escape = escape
        heading = Gtk.Label(label=self.say(title), xalign=0, wrap=True, css_classes=["title"],
                            accessible_role=Gtk.AccessibleRole.HEADING)
        mark = {"good": "object-select-symbolic", "unsure": "dialog-warning-symbolic", "bad": "window-close-symbolic"}
        top = [badge and box(icon(mark[badge], 28, hexpand=True, vexpand=True), css_classes=["badge", badge],
                             halign=Gtk.Align.START, valign=Gtk.Align.START, hexpand=False, vexpand=False), heading]
        if badge and self.low:  # side by side, so that the reason of a failure needs no scrolling
            top = [box(*top, vertical=False, gap=16)]
        for child in (*top, *content):
            if child:
                self.page.append(child)
        for child in actions:
            if child:
                self.actions.append(child)
        self.actions.set_visible(any(actions))
        first = next((child for child in (*actions, *content) if isinstance(child, Gtk.Button)), None)
        if first:
            first.grab_focus()
        # GTK 4.14; without an accessibility service GTK 4.22 has a stand-in that crashes on it
        if hasattr(self.window, "announce") and type(self.window.get_at_context()).__name__ != "GtkTestATContext":
            self.window.announce(self.say(title), Gtk.AccessibleAnnouncementPriority.MEDIUM)

    def details(self):
        self.log = Gtk.TextView(editable=False, cursor_visible=False, wrap_mode=Gtk.WrapMode.WORD_CHAR, left_margin=14,
                                right_margin=14, top_margin=10, bottom_margin=10, accepts_tab=False)
        self.log.update_property([Gtk.AccessibleProperty.LABEL], [self.say("details")])
        self.add_to_log(self.lines)
        made = Gtk.Expander(label=self.say("details"), child=Gtk.ScrolledWindow(
            child=self.log, min_content_height=140, css_classes=["log"]))

        def to_the_log():
            room = self.scroller.get_vadjustment()
            room.set_value(room.get_upper())
        made.connect("notify::expanded", lambda *_: made.get_expanded() and GLib.timeout_add(100, to_the_log))
        return made

    def add_to_log(self, lines):
        text = self.log.get_buffer()
        text.insert(text.get_end_iter(), "".join(f"{line}\n" for line in lines if line and line[0] != "@"))
        self.log.scroll_to_mark(text.create_mark(None, text.get_end_iter(), False), 0, False, 0, 0)

    def why(self, text):
        """The script's own sentence, which is English."""
        return box(label(self.say("from_installer"), "muted"),
                   label(text, "why", selectable=True, focusable=False), gap=8)

    # --- home

    def home(self, notice=""):
        self.show("loading")
        if not self.source and self.script.is_file():
            self.source = self.script.read_text(errors="replace")

        def then(state):
            self.state = state
            self.paint_side()
            self.work = Work(log_folder() / "installer.log")
            if self.work.is_running():
                self.follow()
            else:
                self.show_home(notice)
        self.later(lambda: ask_state(self.source), then)

    def show_home(self, notice=""):
        getattr(self, f"home_{screen_for(self.state)}")(notice and label(self.say(notice), "notice"))

    def home_trouble(self, _notice):
        self.lines = []
        self.show("no_state", label(self.say("now_unknown"), "lead"), badge="bad", actions=(
            self.button(self.say("retry"), self.home, "primary"),
            self.button(self.say("report"), lambda: self.begin("report"))))

    def home_install(self, notice):
        over = self.state["decky"] != "none"
        # kept from an earlier install (PARK_DRL in decky-reloaded.sh): nothing is copied then
        again = over and (Path.home() / "homebrew-reloaded").is_dir()
        self.show("install_title", notice, label(self.say("install_again" if again else "install_over" if over else "install_new"), "lead"),
                  facts(*(self.say(f"{'keep' if over else 'new'}_{n}") for n in (1, 2)), promise=True), actions=(
            self.button(self.say("install"), lambda: self.begin("install"), "primary"),
            self.button(self.say("install_beta"), self.confirm_beta, "quiet")))

    def home_manage(self, notice):
        state = self.state
        how = "waiting" if state["drl"] == "none" else state["drl"]
        new = "update" if how == "running" else "again"
        leave = "remove" if state["decky"] == "none" else "go_back"
        blocked = leave == "go_back" and state["can_go_back"] == "no"
        cards = [(new, lambda: self.begin("install"), f"{new}_text"),
                 (leave, self.blocked if blocked else self.confirm_leaving,
                  "blocked_text" if blocked else f"{leave}_text")]
        if how != "running" and not blocked and leave == "go_back":  # the sure way out comes first
            cards.reverse()
        more = Gtk.FlowBox(css_classes=["more"], selection_mode=Gtk.SelectionMode.NONE, max_children_per_line=3)
        other = ("return", lambda: self.begin("rollback")) if turns_on(state) else ("rollback", self.confirm_rollback)
        for shown, text, action in ((state["kept_version"], *other),
                                    (True, "report", lambda: self.begin("report")),
                                    (how != "waiting", "beta", self.confirm_beta)):
            if shown:  # the button takes the focus, not the box around it
                more.append(Gtk.FlowBoxChild(child=self.button(self.say(text), action, "quiet"), focusable=False,
                                             halign=Gtk.Align.START))
        self.show(f"manage_{how}", notice,
                  label(self.say("manage_waiting_text" if how == "waiting" else "manage_text"), "lead"),
                  *(self.button(self.say(text), action, kind, self.say(detail))
                    for (text, action, detail), kind in zip(cards, ("primary", "plain"))), more)

    def blocked(self):
        self.show("blocked_title", self.why(self.state["why_not"]),
                  box(self.button(self.say("anyway"), lambda: self.begin("uninstall", "--anyway"), "quiet"),
                      css_classes=["more"], halign=Gtk.Align.START),
                  badge="unsure", escape=self.show_home, actions=(
            self.button(self.say("check_again"), self.home, "primary"),
            self.button(self.say("open_folder"), lambda: open_folder(Path.home()))))

    # --- questions before the work

    def confirm(self, title, texts, yes, *action):
        self.show(title, facts(*texts), escape=self.show_home, actions=(
            self.button(self.say(yes), lambda: self.begin(*action), "primary"),
            self.button(self.say("cancel"), self.show_home)))

    def confirm_leaving(self):
        kind, yes = ("remove", "remove") if self.state["decky"] == "none" else ("back", "go_back")
        self.confirm(f"{kind}_title", [self.say(text) for text in (f"{kind}_1", f"{kind}_2", "back_3")], yes,
                     "uninstall")

    def confirm_beta(self):
        self.confirm("beta_title", (self.say("beta_1"), self.state["decky"] != "none" and self.say("beta_2")),
                     "install_beta", "install", "--beta")

    def confirm_rollback(self):
        self.confirm("rollback_title", (self.say("rollback_1"), self.say("rollback_2")), "rollback_yes", "rollback")

    def begin(self, action, *args):
        self.again = lambda: self.begin(action, *args)
        if action != "install":
            self.ask_password(action, args)
            return
        self.show("network_check", Gtk.Spinner(spinning=True, css_classes=["wait"], halign=Gtk.Align.START),
                  actions=(self.button(self.say("cancel"), self.show_home),), escape=self.show_home)
        self.later(online, lambda yes: self.ask_password(action, args) if yes else self.offline())

    def offline(self):
        has_way_back = self.state["drl"] != "none" and self.state["decky"] != "none"
        self.show("offline_title", label(self.say("offline_text"), "lead"),
                  has_way_back and label(self.say("offline_back"), "muted"), badge="bad",
                  escape=self.show_home, actions=(
            self.button(self.say("retry"), self.again, "primary"), self.button(self.say("cancel"), self.show_home)))

    def ask_password(self, action, args):
        way = way_to_root(action, passwd_status())
        if way != "temporary":
            self.start(action, args, way)
            return
        self.show("password_title", label(self.say("password_text"), "lead"),
                  box(label(self.say("password_is"), "strong"), label(self.say("password_removed")), gap=4,
                      css_classes=["notice"]), escape=self.show_home, actions=(
            self.button(self.say("password_yes"), lambda: self.start(action, args, way), "primary"),
            self.button(self.say("cancel"), self.show_home)))

    # --- the work

    def start(self, action, args, way):
        kind = action
        if action == "install" and self.state["drl"] != "none":
            kind = "update"
        elif action == "uninstall" and self.state["decky"] == "none":
            kind = "remove"
        elif action == "rollback" and turns_on(self.state):
            kind = "return"
        # the report has its own file: it may be about the work before, whose lines it adds
        self.work = Work(log_folder() / ("report.log" if action == "report" else "installer.log"))
        try:
            self.work.start(self.script, kind, action, args, way == "temporary")
        except BlockingIOError:
            pass  # another window's work: show that
        except OSError as error:
            self.progress, self.lines = Progress(), []
            self.progress.kind, self.progress.error = kind, str(error)
            self.finish_failed(self.state)
            return
        self.follow(way == "desktop")

    def follow(self, password=False):
        self.busy, self.quiet, self.progress, self.lines = True, False, Progress(), []
        self.window.set_deletable(False)
        self.awake = self.app.inhibit(self.window, Gtk.ApplicationInhibitFlags.SUSPEND
                                      | Gtk.ApplicationInhibitFlags.LOGOUT, self.say("window"))
        self.password, self.painted, self.heard = password, None, time.monotonic()
        self.tick()
        GLib.timeout_add(200, self.tick)

    def tick(self):
        if not self.busy:
            return False
        broken = False
        try:
            if self.look():
                return True
        except Exception as error:  # whatever it is, the window must not stay locked
            traceback.print_exc()
            self.progress.error, broken = str(error), True
        self.busy = self.changing = False
        self.window.set_deletable(True)
        if self.awake:
            self.app.uninhibit(self.awake)
        if broken:
            self.finish_failed(None)
        else:
            self.later(lambda: ask_state(self.source), self.finish)
        return False

    def look(self):
        """Shows what is new; whether the work goes on."""
        try:
            lines, running = self.work.read()
        except OSError:
            lines, running = [], False
        for line in lines:
            self.progress.feed(line)
        self.lines += lines
        if self.painted is None:
            self.show_work()
        else:
            self.add_to_log(lines)
        if lines:
            self.heard = time.monotonic()
        quiet = time.monotonic() - self.heard > QUIET
        if quiet != self.quiet:
            self.quiet = quiet
            self.window.set_deletable(quiet)
            self.quiet_note.set_visible(quiet)
        if running:
            self.paint_steps()
        return running

    def show_work(self):
        kind = self.progress.kind or "install"
        self.names = self.words.get(f"steps_{kind}", [])
        self.steps = [box(vertical=False, gap=14, css_classes=["step"]) for _ in self.names]
        self.asking = box(Gtk.Spinner(spinning=True), label(self.say("work_password"), hexpand=True), vertical=False,
                          gap=14, css_classes=["notice"])
        self.quiet_note = label(self.say("work_quiet"), "notice", visible=False)
        self.doing = box(label(self.say("work_text" if kind in ("install", "update") else "work_quick"), "lead"),
                         box(*self.steps), gap=18)
        self.show(f"work_{kind}", self.asking, self.doing, self.quiet_note, self.details())
        self.paint_steps()

    def paint_steps(self):
        waiting = self.password and not self.progress.step
        now = (self.progress.step if self.progress.steps == len(self.names) else 1, waiting)
        if now == self.painted:
            return
        self.painted = now
        self.asking.set_visible(waiting)
        self.doing.set_visible(not waiting)
        self.changing = not waiting and self.progress.kind != "report"
        self.paint_side()
        for number, (row, name) in enumerate(zip(self.steps, self.names), 1):
            how = "done" if number < now[0] else "now" if number == now[0] else "next"
            while child := row.get_first_child():
                row.remove(child)
            row.set_css_classes(["step", how])
            row.append(Gtk.Spinner(spinning=True, css_classes=["mark"]) if how == "now" else box(
                how == "done" and icon("object-select-symbolic", 16, hexpand=True, vexpand=True), css_classes=["mark"],
                hexpand=False, vexpand=False, valign=Gtk.Align.CENTER))
            text = label(name)
            text.update_property([Gtk.AccessibleProperty.LABEL], [self.words[f"step_{how}"].format(step=name)])
            row.append(text)

    # --- after it

    def finish(self, state):
        self.state = state or self.state
        self.paint_side()
        kind = self.progress.kind
        key, value = RESULT.get(kind, ("", ""))
        if self.progress.result == "cancelled":
            self.home("cancelled")
        elif self.progress.result == "failed":
            self.finish_failed(state)
        elif kind == "report" and self.progress.report:
            self.finish_report()
        elif state and key and state[key] == value:
            self.finish_done(kind)
        elif kind == "uninstall" and state and state["decky"] == "stopped":
            self.finish_done("off")
        else:
            self.finish_failed(state)

    def finish_report(self):
        self.show("done_report", label(self.progress.report, "notice", selectable=True, focusable=False),
                  label(self.say("done_report_text"), "lead"), badge="good", escape=self.home, actions=(
            self.button(self.say("open_folder"), lambda: open_folder(Path(self.progress.report).parent), "primary"),
            self.button(self.say("done"), self.home)))

    def finish_done(self, how):
        gaming = shutil.which("steamos-session-select")
        how = "install" if how == "return" else how
        self.show(f"done_{how}", label(self.say(f"done_{how}_text"), "lead"),
                  how == "install" and self.state["decky"] != "none" and label(self.say("way_back"), "notice"),
                  how in ("uninstall", "off") and self.lines and self.details(),  # the plugins that Decky Loader does not have
                  badge="unsure" if how == "off" else "good", actions=(
            gaming and self.button(self.say("gaming"), self.to_gaming_mode, "primary"),
            self.button(self.say("close"), self.window.close, "plain" if gaming else "primary")))

    def to_gaming_mode(self):
        self.shown_at = time.monotonic()  # a second tap starts nothing

        def then(code):
            if code:
                self.page.append(label(self.say("gaming_failed"), "notice"))
            else:
                self.window.close()
        self.later(lambda: subprocess.run(["steamos-session-select", "gamescope"], start_new_session=True).returncode,
                   then)

    def finish_failed(self, state):
        self.paint_side(state is not None)
        progress = self.progress
        report = progress.kind == "report"
        can_leave = not report and state and state["drl"] != "running" and screen_for(state) == "manage" \
            and state["decky"] != "none" and state["can_go_back"] != "no" and progress.kind != "uninstall"
        # Decky Loader does not start: the version of DeckyReloaded that was in use is still there
        can_return = progress.kind == "uninstall" and state and state["drl"] == "none" and state["kept_version"]
        if f"error_{progress.code}" in self.words:
            why = label(self.say(f"error_{progress.code}"), "why")
        elif progress.error:
            why = self.why(progress.error)
        else:
            why = label(self.say("not_so" if progress.exit == 0 and not report else "stopped"), "why")
        self.show(f"failed_{progress.kind or 'install'}", label(self.say(running_now(state)), "lead"), why,
                  not report and label(self.say("advice")), self.lines and self.details(),
                  not report and box(self.button(self.say("report"), lambda: self.begin("report"), "quiet"),
                                     css_classes=["more"], halign=Gtk.Align.START),
                  badge="bad", escape=self.home, actions=(
            can_leave and self.button(self.say("go_back"), self.confirm_leaving, "primary"),
            self.button(self.say("retry"), self.again, "plain" if can_leave else "primary"),
            can_return and self.button(self.say("return"), lambda: self.begin("rollback")),
            report and self.button(self.say("cancel"), self.home)))


def main(args):
    if Gtk is None or not Gdk.Display.get_default():
        return NO_WINDOW
    script = Path(args[0] if args else Path(__file__).with_name("decky-reloaded.sh")).absolute()  # not where `app` leads now
    GLib.set_prgname(APP_ID)  # X11 finds the shortcut and its icon by this, Wayland by the application's id
    app = Gtk.Application(application_id=APP_ID)
    shown, failed = [], []

    def activate(_):
        if shown:
            shown[0].window.present()
            return
        try:
            shown.append(Window(app, script))
        except Exception as error:  # the text menu instead of a program that nobody sees
            traceback.print_exc()
            failed.append(error)
            app.quit()
    app.connect("activate", activate)
    code = app.run(None)
    return NO_WINDOW if failed else code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
