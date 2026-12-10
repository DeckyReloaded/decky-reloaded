"""Behaviour of dist/decky-reloaded.sh: install next to Decky Loader and go back without data loss.

Linux only, no root: system paths live under DRL_SYSROOT and systemctl is a stub that keeps unit
state in files.  python3.14 -W error -m unittest discover -s tests/installer
"""

import hashlib
import http.server
import json
import os
import shutil
import socket
import subprocess
import tempfile
import threading
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
SCRIPT = REPO / "dist" / "decky-reloaded.sh"
DRL, DECKY = "decky-reloaded.service", "plugin_loader.service"

STUB = """#!/usr/bin/env bash
# systemctl stub: state in $STUB_STATE/{enabled,active}/<unit>, calls in $STUB_STATE/calls
echo "$*" >> "$STUB_STATE/calls"
quiet=0; now=0; args=()
for a in "$@"; do case "$a" in --quiet) quiet=1 ;; --now) now=1 ;; *) args+=("$a") ;; esac; done
cmd="${args[0]}"; unit="${args[1]:-}"
mkdir -p "$STUB_STATE/enabled" "$STUB_STATE/active"
case "$cmd" in
  is-enabled) [ -f "$STUB_STATE/enabled/$unit" ] ;;
  is-active) [ -f "$STUB_STATE/active/$unit" ] ;;
  enable) touch "$STUB_STATE/enabled/$unit"; [ $now = 1 ] && touch "$STUB_STATE/active/$unit"; true ;;
  disable) rm -f "$STUB_STATE/enabled/$unit"; [ $now = 1 ] && rm -f "$STUB_STATE/active/$unit"; true ;;
  start) touch "$STUB_STATE/active/$unit" ;;
  stop) rm -f "$STUB_STATE/active/$unit" ;;
  daemon-reload) true ;;
  *) exit 3 ;;
esac
"""


class Token(http.server.BaseHTTPRequestHandler):
    works = staticmethod(lambda: True)

    def do_GET(self):
        self.send_response(200 if self.path == "/auth/token" and type(self).works() else 503)
        self.end_headers()
        self.wfile.write(b"token")

    def log_message(self, *args):
        pass


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class InstallerTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="drl-installer-"))
        self.root = self.tmp / "sysroot"
        self.home = self.tmp / "home"
        self.state = self.tmp / "state"
        self.state.mkdir()
        (self.home / "homebrew" / "settings" / "SomePlugin").mkdir(parents=True)
        self.user_file = self.home / "homebrew" / "settings" / "SomePlugin" / "settings.json"
        self.user_file.write_text('{"keep": true}')
        (self.home / ".steam" / "steam").mkdir(parents=True)
        stub = self.tmp / "systemctl"
        stub.write_text(STUB)
        stub.chmod(0o755)
        self.binary = self.tmp / "PluginLoader-build"
        self.binary.write_bytes(b"\x7fELF fake loader")
        self.sha = hashlib.sha256(self.binary.read_bytes()).hexdigest()
        self.core = self.tmp / "drl-core-build"
        self.core.write_bytes(b"\x7fELF fake core")
        self.local = ["--file", str(self.binary), "--core-file", str(self.core)]
        self.port = free_port()
        self.server = None
        self.env = {**os.environ, "DRL_SYSROOT": str(self.root), "DRL_SYSTEMCTL": str(stub),
                    "STUB_STATE": str(self.state), "DRL_USER": "deck", "DRL_USER_HOME": str(self.home),
                    "DRL_PORT": str(self.port), "DRL_HEALTH_TIMEOUT": "3"}

    def tearDown(self):
        if self.server:
            self.server.shutdown()
            self.server.server_close()
        subprocess.run(["rm", "-rf", str(self.tmp)], check=False)

    def serve_token(self):
        self.server = http.server.HTTPServer(("127.0.0.1", self.port), Token)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def install_decky(self, enabled=True):
        services = self.home / "homebrew" / "services"
        (services / ".systemd").mkdir(parents=True)
        (services / "PluginLoader").write_bytes(b"decky")
        (services / "PluginLoader").chmod(0o755)
        unit = "[Service]\nExecStart=" + str(services / "PluginLoader") + "\n"
        (services / ".systemd" / "plugin_loader-release.service").write_text(unit)
        (self.root / "etc/systemd/system").mkdir(parents=True)
        (self.root / "etc/systemd/system" / DECKY).write_text(unit)
        for kind in (["enabled", "active"] if enabled else []):
            (self.state / kind).mkdir(exist_ok=True)
            (self.state / kind / DECKY).touch()

    def run_script(self, *args):
        return subprocess.run(["bash", str(SCRIPT), *args], env=self.env, capture_output=True, text=True,
                              timeout=60)

    def unit_state(self, unit):
        return ((self.state / "enabled" / unit).exists(), (self.state / "active" / unit).exists())

    @property
    def drl_dir(self):
        return self.root / "var/lib/decky-reloaded"

    def test_install_replaces_decky_and_keeps_data(self):
        self.install_decky()
        self.serve_token()
        r = self.run_script("install", *self.local, "--sha256", self.sha)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.unit_state(DRL), (True, True))
        self.assertEqual(self.unit_state(DECKY), (False, False))
        self.assertEqual((self.drl_dir / "PluginLoader").read_bytes(), self.binary.read_bytes())
        self.assertEqual((self.drl_dir / "drl-core").read_bytes(), self.core.read_bytes())
        self.assertEqual((self.drl_dir / "decky-was-enabled").read_text().strip(), "yes")
        unit = (self.root / "etc/systemd/system" / DRL).read_text()
        self.assertIn(f"Environment=UNPRIVILEGED_PATH={self.home}/homebrew\n", unit)
        # plugins restart the loader by Decky Loader's name: it is our service now
        self.assertEqual(os.readlink(self.root / "etc/systemd/system" / DECKY), DRL)
        self.assertNotIn(DECKY, unit)  # a service cannot conflict with itself
        self.assertIn("ExecStart=/var/lib/decky-reloaded/drl-core -- /var/lib/decky-reloaded/PluginLoader\n", unit)
        self.assertEqual(self.user_file.read_text(), '{"keep": true}')
        self.assertTrue((self.home / "homebrew/services/PluginLoader").exists())
        self.assertTrue((self.home / ".steam/steam/.cef-enable-remote-debugging").exists())

    def test_embedded_unit_matches_dist_file(self):
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        dist = (REPO / "dist" / DRL).read_text().replace("${HOMEBREW_FOLDER}", f"{self.home}/homebrew")
        self.assertEqual((self.root / "etc/systemd/system" / DRL).read_text(), dist)

    def test_checksum_mismatch_changes_nothing(self):
        self.install_decky()
        r = self.run_script("install", *self.local, "--sha256", "0" * 64)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("checksum mismatch", r.stderr)
        self.assertEqual(self.unit_state(DECKY), (True, True))
        self.assertFalse((self.root / "etc/systemd/system" / DRL).exists())
        self.assertFalse((self.drl_dir / "PluginLoader").exists())

    def test_core_checksum_mismatch_changes_nothing(self):
        self.install_decky()
        r = self.run_script("install", *self.local, "--sha256", self.sha, "--core-sha256", "0" * 64)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("checksum mismatch for drl-core", r.stderr)
        self.assertEqual(self.unit_state(DECKY), (True, True))
        self.assertEqual(list(self.drl_dir.iterdir()), [])

    def test_local_install_needs_the_core(self):
        self.install_decky()
        r = self.run_script("install", "--file", str(self.binary))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("--core-file", r.stderr)
        self.assertEqual(self.unit_state(DECKY), (True, True))

    def fake_github(self, assets, digest_of=None):
        """A curl on PATH that serves one release with `assets` ({name: bytes}); real curl for localhost."""
        gh = self.tmp / "gh"
        (gh / "files").mkdir(parents=True)
        listed = []
        for name, data in assets.items():
            (gh / "files" / name).write_bytes(data)
            digest = (digest_of or {}).get(name, hashlib.sha256(data).hexdigest())
            listed.append({"name": name, "size": len(data), "digest": f"sha256:{digest}",
                           "browser_download_url": f"https://example.invalid/download/{name}"})
        (gh / "releases.json").write_text(json.dumps(
            [{"tag_name": "v0.1.0", "draft": False, "prerelease": False, "assets": listed}]))
        bin_dir = self.tmp / "bin"
        bin_dir.mkdir()
        real = shutil.which("curl")
        (bin_dir / "curl").write_text(f"""#!/usr/bin/env bash
all=("$@"); out=""; url=""
while [ $# -gt 0 ]; do case "$1" in -o) out="$2"; shift ;; -H|--max-time) shift ;; -*) ;; *) url="$1" ;; esac; shift; done
case "$url" in
  http://127.0.0.1*) exec {real} "${{all[@]}}" ;;
  */releases) cat {gh}/releases.json ;;
  *) cp "{gh}/files/${{url##*/}}" "$out" ;;
esac
""")
        (bin_dir / "curl").chmod(0o755)
        self.env["PATH"] = f"{bin_dir}:{self.env['PATH']}"

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_release_install_downloads_core_and_loader_for_the_cpu(self):
        self.fake_github({"PluginLoader": b"x86 loader", "drl-core": b"x86 core",
                          "PluginLoader-arm64": b"arm loader", "drl-core-arm64": b"arm core"})
        self.env["DRL_ARCH"] = "aarch64"
        self.serve_token()
        r = self.run_script("install")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.drl_dir / "PluginLoader").read_bytes(), b"arm loader")
        self.assertEqual((self.drl_dir / "drl-core").read_bytes(), b"arm core")
        self.assertEqual((self.drl_dir / ".loader.version").read_text().strip(), "v0.1.0")

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_release_without_core_changes_nothing(self):
        self.install_decky()
        self.fake_github({"PluginLoader": b"x86 loader"})
        self.env["DRL_ARCH"] = "x86_64"
        r = self.run_script("install")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("has no drl-core build", r.stderr)
        self.assertEqual(self.unit_state(DECKY), (True, True))
        self.assertEqual(list(self.drl_dir.iterdir()), [])

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_release_with_a_bad_core_download_changes_nothing(self):
        self.install_decky()
        self.fake_github({"PluginLoader": b"x86 loader", "drl-core": b"x86 core"}, {"drl-core": "1" * 64})
        self.env["DRL_ARCH"] = "x86_64"
        r = self.run_script("install")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("checksum mismatch for drl-core", r.stderr)
        self.assertEqual(self.unit_state(DECKY), (True, True))
        self.assertEqual(list(self.drl_dir.iterdir()), [])

    def test_failed_start_goes_back_to_decky(self):
        self.install_decky()
        r = self.run_script("install", *self.local)  # nothing answers on the port
        self.assertEqual(r.returncode, 1)
        self.assertIn("did not start", r.stderr)
        self.assertEqual(self.unit_state(DECKY), (True, True))
        self.assertEqual(self.unit_state(DRL), (False, False))
        self.assertFalse((self.root / "etc/systemd/system" / DRL).exists())
        self.assertFalse((self.root / "etc/systemd/system" / DECKY).is_symlink())
        calls = (self.state / "calls").read_text().splitlines()
        self.assertLess(calls.index(f"disable --now {DRL}"), calls.index(f"enable --now {DECKY}"))

    def test_failed_update_goes_back_to_the_version_before(self):
        self.install_decky()
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        good = self.binary.read_bytes()
        unit = self.root / "etc/systemd/system" / DRL
        unit.write_text(unit.read_text() + "# of the version before\n")
        self.binary.write_bytes(b"broken")
        Token.works = lambda: (self.drl_dir / "PluginLoader").read_bytes() != b"broken"
        try:
            r = self.run_script("install", *self.local)
        finally:
            Token.works = lambda: True
        self.assertEqual(r.returncode, 1)
        self.assertIn("version before is running again", r.stderr)
        self.assertEqual((self.drl_dir / "PluginLoader").read_bytes(), good)
        self.assertIn("# of the version before", unit.read_text())
        self.assertEqual(self.unit_state(DRL), (True, True))
        self.assertEqual(self.unit_state(DECKY), (False, False))
        self.assertEqual([p.name for p in self.drl_dir.iterdir() if p.suffix in (".prev", ".new")], [])

    def test_uninstall_restores_decky_and_keeps_data(self):
        self.install_decky()
        self.serve_token()
        unit = self.root / "etc/systemd/system" / DECKY
        before = unit.read_text() + "# the user's own line\n"
        unit.write_text(before)
        for _ in range(2):  # the second one is an update and must not lose Decky Loader's service
            self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertIn("Decky Loader: not running", self.run_script("status").stdout)
        r = self.run_script("uninstall")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(unit.is_symlink())
        self.assertEqual(unit.read_text(), before)
        self.assertEqual(self.unit_state(DECKY), (True, True))
        self.assertEqual(self.unit_state(DRL), (False, False))
        self.assertFalse(self.drl_dir.exists())
        self.assertEqual(self.user_file.read_text(), '{"keep": true}')

    def test_uninstall_leaves_disabled_decky_off(self):
        self.install_decky(enabled=False)
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertEqual(self.run_script("uninstall").returncode, 0)
        self.assertEqual(self.unit_state(DECKY), (False, False))

    def test_uninstall_recreates_missing_decky_unit(self):
        self.install_decky()
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        (self.root / "etc/systemd/system" / DECKY).unlink()  # e.g. /etc reset by a system update
        self.assertEqual(self.run_script("uninstall").returncode, 0)
        self.assertTrue((self.root / "etc/systemd/system" / DECKY).exists())
        self.assertEqual(self.unit_state(DECKY), (True, True))

    def test_reinstall_keeps_first_decky_state(self):
        self.install_decky()
        self.serve_token()
        for _ in range(2):
            self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertEqual((self.drl_dir / "decky-was-enabled").read_text().strip(), "yes")

    # Folder swap: the active loader owns ~/homebrew, the other one is parked untouched.

    @property
    def hb(self):
        return self.home / "homebrew"

    def park(self, name):
        return self.home / f"homebrew-{name}"

    def test_switch_parks_decky_folder_untouched(self):
        self.install_decky()
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        decky_file = self.park("decky") / "settings/SomePlugin/settings.json"
        self.assertEqual(decky_file.read_text(), '{"keep": true}')
        self.assertTrue((self.hb / ".decky-reloaded").exists())
        self.assertFalse((self.park("decky") / ".decky-reloaded").exists())
        self.user_file.write_text('{"changed": "under DRL"}')
        self.assertEqual(self.run_script("uninstall").returncode, 0)
        self.assertEqual(self.user_file.read_text(), '{"keep": true}')
        self.assertFalse((self.hb / ".decky-reloaded").exists())
        self.assertFalse(self.park("decky").exists())
        self.assertEqual((self.park("reloaded") / "settings/SomePlugin/settings.json").read_text(),
                         '{"changed": "under DRL"}')

    def test_switching_back_to_drl_restores_its_data(self):
        self.install_decky()
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.user_file.write_text('{"changed": "under DRL"}')
        self.assertEqual(self.run_script("uninstall").returncode, 0)
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertEqual(self.user_file.read_text(), '{"changed": "under DRL"}')
        self.assertEqual((self.park("decky") / "settings/SomePlugin/settings.json").read_text(), '{"keep": true}')
        self.assertFalse(self.park("reloaded").exists())

    def test_update_does_not_copy_again(self):
        self.install_decky()
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.user_file.write_text('{"changed": "under DRL"}')
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertEqual(self.user_file.read_text(), '{"changed": "under DRL"}')
        self.assertEqual((self.park("decky") / "settings/SomePlugin/settings.json").read_text(), '{"keep": true}')

    def test_not_enough_space_changes_nothing(self):
        self.install_decky()
        self.env["DRL_FREE_KB"] = "1"
        r = self.run_script("install", *self.local)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("not enough free space", r.stderr)
        self.assertEqual(self.unit_state(DECKY), (True, True))
        self.assertFalse(self.park("decky").exists())
        self.assertFalse((self.hb / ".decky-reloaded").exists())

    def test_existing_parked_folder_stops_before_any_change(self):
        self.install_decky()
        self.park("decky").mkdir()
        r = self.run_script("install", *self.local)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("already exists", r.stderr)
        self.assertEqual(self.unit_state(DECKY), (True, True))
        self.assertEqual(self.user_file.read_text(), '{"keep": true}')

    def test_failed_start_puts_decky_folder_back(self):
        self.install_decky()
        self.assertEqual(self.run_script("install", *self.local).returncode, 1)
        self.assertFalse((self.hb / ".decky-reloaded").exists())
        self.assertEqual(self.user_file.read_text(), '{"keep": true}')
        self.assertFalse(self.park("decky").exists())

    def test_install_without_decky_starts_empty(self):
        subprocess.run(["rm", "-rf", str(self.hb)], check=True)
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertTrue((self.hb / "plugins").is_dir())
        self.assertFalse(self.park("decky").exists())
        self.assertEqual(self.run_script("uninstall").returncode, 0)
        self.assertFalse(os.path.lexists(self.root / "etc/systemd/system" / DECKY))

    # Temporary admin password when the user has none (SteamOS default), like Decky Loader's installer.

    def run_unprivileged(self, answer, has_password=False, inner_rc=0):
        bin_dir = self.tmp / "bin"
        bin_dir.mkdir(exist_ok=True)
        log = self.tmp / "auth.log"
        stubs = {
            "id": 'case "$1" in -u) echo 1000 ;; -un) echo deck ;; *) /usr/bin/id "$@" ;; esac',
            "passwd": f'''if [ "$1" = -S ]; then echo "deck {"P" if has_password else "NP"} 2026-01-01"; exit 0; fi
read -r p1; read -r p2; echo "passwd set $* $p1 $p2" >> {log}''',
            "sudo": f'''echo "sudo $*" >> {log}
case " $* " in *" -S "*) read -r p; echo "sudo-stdin $p" >> {log} ;; esac
case " $* " in *" bash "*) exit {inner_rc} ;; esac
exit 0''',
        }
        for name, body in stubs.items():
            (bin_dir / name).write_text("#!/usr/bin/env bash\n" + body + "\n")
            (bin_dir / name).chmod(0o755)
        env = {k: v for k, v in self.env.items() if k != "DRL_SYSROOT"}
        env["PATH"] = f"{bin_dir}:{env['PATH']}"
        r = subprocess.run(["bash", str(SCRIPT), "install", "--file", "x"], env=env, input=answer + "\n",
                           capture_output=True, text=True, timeout=30)
        return r, (log.read_text().splitlines() if log.exists() else [])

    def test_temporary_password_is_set_and_removed(self):
        r, calls = self.run_unprivileged("y")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(calls[0], "passwd set deck Decky! Decky!")
        self.assertEqual(calls[1:3], ['sudo -S -p  -v', "sudo-stdin Decky!"])
        self.assertEqual(calls[3], f"sudo bash {SCRIPT} install --file x")
        self.assertEqual(calls[4:6], ["sudo -S -p  passwd -d deck", "sudo-stdin Decky!"])
        self.assertIn("Temporary password removed", r.stdout)

    def test_temporary_password_is_removed_after_a_failure(self):
        r, calls = self.run_unprivileged("y", inner_rc=1)
        self.assertEqual(r.returncode, 1)
        self.assertIn("sudo -S -p  passwd -d deck", calls)

    def test_declining_the_temporary_password_changes_nothing(self):
        r, calls = self.run_unprivileged("n")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("admin password is needed", r.stderr)
        self.assertEqual(calls, [])

    def test_existing_password_is_left_alone(self):
        r, calls = self.run_unprivileged("", has_password=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(calls, [f"sudo bash {SCRIPT} install --file x"])

    def test_updater_never_names_decky_service(self):
        source = (REPO / "backend" / "decky_loader" / "updater.py").read_text()
        self.assertFalse("plugin_loader" in source, "updater.py names the Decky Loader service")


if __name__ == "__main__":
    unittest.main()
