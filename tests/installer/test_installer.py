"""Behaviour of dist/decky-reloaded.sh: install next to Decky Loader and go back without data loss.

Linux only, no root: system paths live under DRL_SYSROOT and systemctl is a stub that keeps unit
state in files.  python3.14 -W error -m unittest discover -s tests/installer
"""

import hashlib
import http.server
import io
import json
import os
import shutil
import socket
import subprocess
import tarfile
import fcntl
import tempfile
import threading
import time
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
SCRIPT = REPO / "dist" / "decky-reloaded.sh"
DRL, DECKY = "decky-reloaded.service", "plugin_loader.service"
SHORTCUT = "decky-reloaded-rescue.desktop"
WINDOW_SHORTCUT = "io.github.deckyreloaded.installer.desktop"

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
  is-failed) [ -f "$STUB_STATE/failed" ] ;;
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
    token = staticmethod(lambda: b"token")  # another one after each start of a loader

    def do_GET(self):
        self.send_response(200 if self.path in ("/auth/token", "/rescue") and type(self).works() else 503)
        self.end_headers()
        self.wfile.write(type(self).token())

    def log_message(self, *args):
        pass


def packed(files: dict[str, bytes]) -> bytes:
    """One folder, as scripts/pack.sh packs it."""
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz") as tar:
        for name, data in files.items():
            info = tarfile.TarInfo(f"x/{name}")
            info.size, info.mode = len(data), 0o755
            tar.addfile(info, io.BytesIO(data))
    return out.getvalue()


def program(core: bytes, python="python-1", version="0.1.0", rescue=False) -> bytes:
    """A build as scripts/pack.sh makes it, packed as `version` (fake_github's tag is v0.1.0); with `rescue` it has the
    installer and the shortcut, as every build since the rescue page."""
    meta = f"backend/decky_loader-{version}.dist-info/METADATA"
    files = {"drl-core": core, "python": f"{python}\n".encode(), DRL: (REPO / "dist" / DRL).read_bytes(),
             meta: f"Metadata-Version: 2.1\nName: decky_loader\nVersion: {version}\n".encode()}
    if rescue:
        files |= {"decky-reloaded.sh": SCRIPT.read_bytes()}
        files |= {name: (REPO / "dist" / name).read_bytes() for name in (SHORTCUT, WINDOW_SHORTCUT)}
    return packed(files)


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
        self.build(b"fake core")
        self.sha = hashlib.sha256(self.program.read_bytes()).hexdigest()
        self.local = ["--file", str(self.program), "--python-file", str(self.python)]
        cpuinfo = self.tmp / "cpuinfo"
        cpuinfo.write_text("processor : 0\nflags\t\t: fpu aes avx avx2 adx bmi1 bmi2 pclmulqdq\n")
        self.port = free_port()
        self.server = None
        (self.tmp / "fast").mkdir()
        sleep = self.tmp / "fast/sleep"  # the installer asks the loader once a second
        sleep.write_text("#!/bin/sh\nexec /usr/bin/sleep 0.02\n")
        sleep.chmod(0o755)
        self.env = {**os.environ, "PATH": f"{sleep.parent}:{os.environ['PATH']}", "DRL_SYSROOT": str(self.root), "DRL_SYSTEMCTL": str(stub),
                    "STUB_STATE": str(self.state), "DRL_ARCH": "x86_64", "DRL_CPUINFO": str(cpuinfo), "DRL_USER": "deck", "DRL_USER_HOME": str(self.home),
                    "DRL_PORT": str(self.port), "DRL_HEALTH_TIMEOUT": "6", "DRL_HEALTH_STEADY": "2"}

    def tearDown(self):
        if self.server:
            self.server.shutdown()
            self.server.server_close()
        subprocess.run(["rm", "-rf", str(self.tmp)], check=False)

    def build(self, core, python="python-1", version="0.1.0", rescue=False):
        self.program = self.tmp / "decky-reloaded-x86_64.tar.gz"
        self.program.write_bytes(program(core, python, version, rescue))
        self.python = self.tmp / f"{python}-x86_64.tar.gz"
        self.python.write_bytes(packed({"bin/python3.14": python.encode()}))

    def pythons(self):
        return sorted(p.name for p in (self.root / "opt/decky-reloaded").iterdir())

    def assert_nothing_left(self):
        self.assertEqual([p for p in self.drl_dir.iterdir() if p.name != ".slots.lock"] + self.pythons(), [])

    def serve_token(self):
        self.server = http.server.HTTPServer(("127.0.0.1", 0), Token)
        self.port = self.server.server_address[1]
        self.env["DRL_PORT"] = str(self.port)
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

    def test_refuses_a_loader_of_the_users_systemd(self):
        wants = self.home / ".config/systemd/user/default.target.wants"
        wants.mkdir(parents=True)
        (wants / DECKY).symlink_to("../plugin_loader.service")  # the unit's own link, also when it leads nowhere
        r = self.run_script("install", *self.local)
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn(f"systemctl --user disable --now {DECKY}", r.stderr)
        self.assertFalse(self.drl_dir.exists())
        self.assertEqual(self.user_file.read_text(), '{"keep": true}')

    def run_script(self, *args):
        return subprocess.run(["bash", str(SCRIPT), *args], env=self.env, capture_output=True, text=True,
                              timeout=60, stdin=subprocess.DEVNULL)  # no terminal, as a test runner may have one

    def unit_state(self, unit):
        return ((self.state / "enabled" / unit).exists(), (self.state / "active" / unit).exists())

    @property
    def drl_dir(self):
        return self.root / "var/lib/decky-reloaded"

    @property
    def beside(self):
        return self.root / "home/.decky-reloaded"

    def test_install_replaces_decky_and_keeps_data(self):
        self.install_decky()
        self.serve_token()
        r = self.run_script("install", *self.local, "--sha256", self.sha)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.unit_state(DRL), (True, True))
        self.assertEqual(self.unit_state(DECKY), (False, False))
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"fake core")
        self.assertTrue(os.access(self.drl_dir / "app/drl-core", os.X_OK))
        self.assertEqual(sorted(p.name for p in self.drl_dir.iterdir()),
                         [".slots.lock", "app", "app-a", "cef-made", "decky-was-enabled"])
        self.assertTrue((self.beside / (DECKY + ".decky")).exists())
        self.assertEqual((self.root / "opt/decky-reloaded/python-1/bin/python3.14").read_bytes(), b"python-1")
        self.assertEqual((self.drl_dir / "decky-was-enabled").read_text().strip(), "yes")
        unit = (self.root / "etc/systemd/system" / DRL).read_text()
        self.assertIn(f"Environment=UNPRIVILEGED_PATH={self.home}/homebrew\n", unit)
        # plugins restart the loader by Decky Loader's name: it is our service now
        self.assertEqual(os.readlink(self.root / "etc/systemd/system" / DECKY), DRL)
        self.assertNotIn(DECKY, unit)  # a service cannot conflict with itself
        self.assertIn("ExecStart=/var/lib/decky-reloaded/app/drl-core\n", unit)
        self.assertEqual(self.user_file.read_text(), '{"keep": true}')
        self.assertTrue((self.home / "homebrew/services/PluginLoader").exists())
        self.assertTrue((self.home / ".steam/steam/.cef-enable-remote-debugging").exists())

    def test_unit_comes_from_the_build(self):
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
        self.assert_nothing_left()

    def test_python_checksum_mismatch_changes_nothing(self):
        self.install_decky()
        r = self.run_script("install", *self.local, "--sha256", self.sha, "--python-sha256", "0" * 64)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("checksum mismatch for python", r.stderr)
        self.assertEqual(self.unit_state(DECKY), (True, True))
        self.assert_nothing_left()

    def test_local_install_needs_the_right_python(self):
        self.install_decky()
        for args in ([], ["--python-file", str(self.program)]):
            r = self.run_script("install", "--file", str(self.program), *args)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("--python-file with python-1-x86_64.tar.gz", r.stderr)
            self.assertEqual(self.unit_state(DECKY), (True, True))
            self.assert_nothing_left()

    def test_old_cpu_changes_nothing(self):
        self.install_decky()
        Path(self.env["DRL_CPUINFO"]).write_text("flags : fpu aes avx avx2 bmi1 bmi2 pclmulqdq\n")
        r = self.run_script("install", *self.local)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("too old for DeckyReloaded (it has no adx)", r.stderr)
        self.assertEqual(self.unit_state(DECKY), (True, True))
        self.assertFalse(self.drl_dir.exists())

    def key(self, name):
        """A test release key: the private key's path and the public key."""
        private = self.tmp / f"{name}.key"
        if not private.exists():
            subprocess.run(["openssl", "genpkey", "-algorithm", "ed25519", "-out", str(private)], check=True)
        public = subprocess.run(["openssl", "pkey", "-in", str(private), "-pubout"], check=True, capture_output=True)
        return private, public.stdout.decode()

    def fake_github(self, assets, digest_of=None, tags=("v0.1.0",), signed_with="release"):
        """A curl on PATH that serves releases `tags` (newest published first) with `assets` ({name: bytes}) and their
        SHA256SUMS (`digest_of` in place of the real ones), signed with the test release key (`signed_with`: another key,
        or None); real curl for localhost."""
        gh = self.tmp / "gh"
        shutil.rmtree(gh, ignore_errors=True)
        (gh / "files").mkdir(parents=True)
        self.env["DRL_TEST_RELEASE_KEY"] = self.key("release")[1]
        sums = "".join(f"{(digest_of or {}).get(name, hashlib.sha256(data).hexdigest())}  {name}\n"
                       for name, data in assets.items())
        (gh / "files" / "SHA256SUMS").write_text(sums)
        assets = {**assets, "SHA256SUMS": sums.encode()}
        if signed_with:
            subprocess.run(["openssl", "pkeyutl", "-sign", "-inkey", str(self.key(signed_with)[0]), "-rawin",
                            "-in", str(gh / "files" / "SHA256SUMS"), "-out", str(gh / "files" / "SHA256SUMS.sig")],
                           check=True)
            assets["SHA256SUMS.sig"] = (gh / "files" / "SHA256SUMS.sig").read_bytes()
        listed = []
        for name, data in assets.items():
            (gh / "files" / name).write_bytes(data)
            listed.append({"name": name, "size": len(data), "digest": f"sha256:{hashlib.sha256(data).hexdigest()}",
                           "browser_download_url": f"https://example.invalid/download/{name}"})
        (gh / "releases.json").write_text(json.dumps(
            [{"tag_name": tag, "draft": False, "prerelease": "-" in tag, "assets": listed} for tag in tags]))
        bin_dir = self.tmp / "bin"
        bin_dir.mkdir(exist_ok=True)
        real = "/usr/bin/curl"
        # gh/offline: no network; gh/status and gh/headers: GitHub's answer to the list
        (bin_dir / "curl").write_text(f"""#!/usr/bin/env bash
all=("$@"); out=""; url=""; dump=/dev/null; write=""
while [ $# -gt 0 ]; do case "$1" in -o) out="$2"; shift ;; -D) dump="$2"; shift ;; -w) write="$2"; shift ;;
  -H|--max-time|--connect-timeout|--speed-limit|--speed-time) shift ;; -*) ;; *) url="$1" ;; esac; shift; done
case "$url" in
  http://127.0.0.1*) exec {real} "${{all[@]}}" ;;
esac
[ ! -e {gh}/offline ] || exit 6
case "$url" in
  https://api.github.com/*)
    status=$(cat {gh}/status 2>/dev/null || echo 200)
    {{ echo "HTTP/2 $status"; cat {gh}/headers 2>/dev/null; }} > "$dump"
    [ "$status" = 200 ] && cat {gh}/releases.json || echo '{{"message": "no"}}'
    [ -z "$write" ] || printf '\\n%s' "$status" ;;
  *) echo "$url" >> {gh}/downloads; cp "{gh}/files/${{url##*/}}" "$out" ;;
esac
""")
        (bin_dir / "curl").chmod(0o755)
        self.env["PATH"] = f"{bin_dir}:{self.env['PATH']}"

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_release_install_downloads_what_the_cpu_needs(self):
        python = packed({"bin/python3.14": b"arm python"})
        self.fake_github({"decky-reloaded-x86_64.tar.gz": b"no", "decky-reloaded-arm64.tar.gz": program(b"arm core"),
                          "python-1-x86_64.tar.gz": b"no", "python-1-arm64.tar.gz": python})
        self.env["DRL_ARCH"] = "aarch64"
        Path(self.env["DRL_CPUINFO"]).write_text("processor : 0\nFeatures\t: fp asimd aes pmull sha1 sha2 crc32\n")
        self.serve_token()
        r = self.run_script("install")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"arm core")
        self.assertEqual((self.root / "opt/decky-reloaded/python-1/bin/python3.14").read_bytes(), b"arm python")

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_the_highest_version_wins_not_the_last_published(self):
        self.serve_token()
        for args, tag in [((), "v1.0.1"), (("--beta",), "v1.1.0-pre.10")]:
            with self.subTest(tag):
                good = {"decky-reloaded-x86_64.tar.gz": program(b"core", version=tag[1:]),
                        "python-1-x86_64.tar.gz": self.python.read_bytes()}
                # a fix for 1.0 published after the 1.1 betas
                self.fake_github(good, tags=("v1.0.1", "v1.1.0-pre.2", "v1.1.0-pre.10", "v1.0.0", "nightly"))
                r = self.run_script("install", *args)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertIn(f"Downloading DeckyReloaded {tag}\n", r.stdout + r.stderr)

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_before_the_first_stable_release_the_newest_beta(self):
        self.serve_token()
        good = {"decky-reloaded-x86_64.tar.gz": program(b"core", version="1.0.0-pre.2"),
                "python-1-x86_64.tar.gz": self.python.read_bytes()}
        self.fake_github(good, tags=("v1.0.0-pre.2", "v1.0.0-pre.1"))
        r = self.run_script("install")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("There is no stable release yet. v1.0.0-pre.2 is a beta", r.stdout)
        self.assertIn("Downloading DeckyReloaded v1.0.0-pre.2\n", r.stdout)
        self.fake_github(good, tags=())
        r = self.run_script("install")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("no release found", r.stderr)

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_github_problems_are_told_apart(self):
        self.install_decky()
        self.fake_github({"python-1-x86_64.tar.gz": self.python.read_bytes()})
        gh = self.tmp / "gh"
        reset = 4102444800
        after = time.strftime("%H:%M", time.localtime(reset))
        limited = f"x-ratelimit-remaining: 0\nx-ratelimit-reset: {reset}\n"
        for offline, status, headers, message in [
            (True, None, "", "no network connection"),
            (False, "403", limited, f"no more requests from this network for now (a limit for everyone without a GitHub login). Try again after {after}."),
            (False, "429", "", "Try again in an hour."),
            (False, "403", "x-ratelimit-remaining: 12\n", "GitHub answered with error 403"),
            (False, "404", "", "GitHub answered with error 404"),
        ]:
            with self.subTest(message):
                for name in ("offline", "status", "headers"):
                    (gh / name).unlink(missing_ok=True)
                if offline:
                    (gh / "offline").touch()
                if status:
                    (gh / "status").write_text(status)
                    (gh / "headers").write_text(headers)
                r = self.run_script("install")
                self.assertNotEqual(r.returncode, 0)
                self.assertIn(message, r.stderr)
                self.assertEqual(self.unit_state(DECKY), (True, True))
                self.assert_nothing_left()

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_nothing_goes_back_to_an_older_version_by_itself(self):
        self.serve_token()
        python = self.python.read_bytes()

        def releases(version, *tags):
            self.fake_github({"decky-reloaded-x86_64.tar.gz": program(b"core", version=version),
                              "python-1-x86_64.tar.gz": python}, tags=tags)
        releases("1.1.0-pre.1", "v1.1.0-pre.1", "v1.0.0")
        self.assertEqual(self.run_script("install", "--beta").returncode, 0)
        r = self.run_script("install")  # a beta gets the newest beta, here the same one
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("DeckyReloaded 1.1.0-pre.1 is the newest version", r.stdout)
        releases("1.0.0", "v1.0.0")
        r = self.run_script("install")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("there is nothing newer. To go back to v1.0.0, run: install --version v1.0.0", r.stdout)
        self.assertTrue(list(self.drl_dir.glob("app/backend/decky_loader-1.1.0-pre.1.dist-info")))
        (self.state / "active" / DRL).unlink()
        self.assertEqual(self.run_script("install").returncode, 1)
        self.assertFalse((self.drl_dir / ".tried-for-steam").exists())
        r = self.run_script("install", "--version", "v1.0.0")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(list(self.drl_dir.glob("app/backend/decky_loader-1.0.0.dist-info")))
        # the version left does not come back by itself (crates/drl-core/src/updater.rs, `tried`)
        self.assertEqual((self.drl_dir / ".tried-for-steam").read_text(), "1.1.0-pre.1\n")

    def release(self, version, *tags, rescue=True):
        self.fake_github({"decky-reloaded-x86_64.tar.gz": program(version.encode(), version=version, rescue=rescue),
                          "python-1-x86_64.tar.gz": self.python.read_bytes()}, tags=tags or (f"v{version}",))

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_an_update_with_nothing_newer_keeps_the_version_before(self):
        self.serve_token()
        for version in ("0.1.0", "0.2.0"):
            self.release(version)
            self.assertEqual(self.run_script("install").returncode, 0)
        [shortcut] = self.shortcuts()
        shortcut.unlink()
        r = self.run_script("install")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("Downloading", r.stdout)
        self.assertEqual(self.shortcuts(), [shortcut])  # it still repairs
        self.assertEqual(self.unit_state(DRL), (True, True))
        self.assertIn("drl_version=0.2.0\nkept_version=0.1.0\n", self.run_script("state").stdout)
        # what a run cut off while it unpacked has left is not offered
        (self.drl_dir / "previous").unlink()
        self.assertEqual(self.run_script("install").returncode, 0)
        self.assertNotIn("kept_version", self.run_script("state").stdout)
        # one that does not run is installed again
        (self.state / "active" / DRL).unlink()
        self.assertIn("Downloading DeckyReloaded v0.2.0\n", self.run_script("install").stdout)

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_the_newest_version_downloaded_again_leaves_the_one_before(self):
        self.serve_token()
        for version in ("0.1.0", "0.2.0"):
            self.release(version)
            self.assertEqual(self.run_script("install").returncode, 0)
        active = self.state / "active" / DRL
        active.unlink()  # only stopped
        r = self.run_script("install")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("Downloading DeckyReloaded v0.2.0\n", r.stdout)
        self.assertIn("drl_version=0.2.0\nkept_version=0.1.0\n", self.run_script("state").stdout)
        # it does not start any more
        core = self.drl_dir / "app/drl-core"
        Token.works = lambda: core.read_bytes() != b"0.2.0"
        self.addCleanup(setattr, Token, "works", lambda: True)
        self.env["DRL_HEALTH_TIMEOUT"] = "2"
        r = self.run_script("install")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("The version before is running again.", r.stderr)
        self.assertEqual(core.read_bytes(), b"0.1.0")
        self.assertEqual(self.unit_state(DRL), (True, True))

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_the_newest_version_that_crashes_again_and_again_gives_way_to_the_one_before(self):
        self.serve_token()
        for version in ("0.1.0", "0.2.0"):
            self.release(version)
            self.assertEqual(self.run_script("install").returncode, 0)
        core = self.drl_dir / "app/drl-core"
        starts = iter(range(1000))
        Token.token = lambda: b"%d" % next(starts) if core.read_bytes() == b"0.2.0" else b"token"
        self.addCleanup(setattr, Token, "token", lambda: b"token")
        self.env |= {"DRL_HEALTH_TIMEOUT": "3", "DRL_HEALTH_STEADY": "2"}
        r = self.run_script("install")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("The version before is running again.", r.stderr)
        self.assertEqual(core.read_bytes(), b"0.1.0")
        self.assertEqual(self.unit_state(DRL), (True, True))
        self.assertTrue((self.home / "homebrew").is_dir())

    def test_a_version_that_crashes_again_and_again_is_not_taken_for_one_that_works(self):
        self.serve_token()
        self.install(b"one", "python-1", "1.0.0")
        core = self.drl_dir / "app/drl-core"
        starts = iter(range(1000))
        # it is back before the next question, each time
        Token.token = lambda: b"%d" % next(starts) if core.read_bytes() == b"two" else b"token"
        self.addCleanup(setattr, Token, "token", lambda: b"token")
        self.env |= {"DRL_HEALTH_TIMEOUT": "3", "DRL_HEALTH_STEADY": "2"}
        self.build(b"two", "python-2", "2.0.0", rescue=True)
        r = self.run_script("install", "--file", str(self.program), "--python-file", str(self.python))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("The version before is running again.", r.stderr)
        self.assertEqual(core.read_bytes(), b"one")

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_a_repair_that_fails_or_is_stopped_leaves_the_loader_running(self):
        self.serve_token()
        self.release("0.2.0")
        self.assertEqual(self.run_script("install").returncode, 0)
        stub = Path(self.env["DRL_SYSTEMCTL"])
        for name, old, new in (
            ("cannot be written", "  daemon-reload) true ;;",
             '  daemon-reload) [ -f "$STUB_STATE/failed-once" ] || { touch "$STUB_STATE/failed-once"; exit 1; } ;;'),
            ("stopped", '  stop) rm -f "$STUB_STATE/active/$unit" ;;',
             '  stop) rm -f "$STUB_STATE/active/$unit"; kill -TERM $PPID ;;'),
        ):
            with self.subTest(name):
                self.assertIn(old, STUB)
                stub.write_text(STUB.replace(old, new))
                r = self.run_script("install")
                self.assertNotEqual(r.returncode, 0)
                self.assertIn("It runs again as before.", r.stderr)
                self.assertEqual(self.unit_state(DRL), (True, True))
                self.assertIn("drl_version=0.2.0\n", self.run_script("state").stdout)
                self.assertTrue((self.home / "homebrew").is_dir())

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_a_first_install_that_did_not_start_leaves_no_version(self):
        self.install_decky()
        self.serve_token()
        self.env["DRL_HEALTH_TIMEOUT"] = "2"
        core = self.drl_dir / "app/drl-core"
        Token.works = lambda: not core.exists() or core.read_bytes() != b"1.1.0-pre.1"
        self.addCleanup(setattr, Token, "works", lambda: True)
        self.release("1.1.0-pre.1", "v1.1.0-pre.1", "v1.0.0")
        self.assertIn("did not start", self.run_script("install", "--beta").stderr)
        self.assertEqual(self.slots(), ([], None))
        self.assertEqual(self.unit_state(DECKY), (True, True))
        self.release("1.0.0", "v1.1.0-pre.1", "v1.0.0")
        r = self.run_script("install")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("kept_version", self.run_script("state").stdout)
        # one that ran, and is not the loader in use, stays the one to return to
        self.assertEqual(self.run_script("uninstall", "--keep-files").returncode, 0)
        self.release("1.1.0-pre.1", "v1.1.0-pre.1", "v1.0.0")
        self.assertIn("did not start", self.run_script("install", "--beta").stderr)
        self.assertEqual((core.read_bytes(), self.slots()), (b"1.0.0", (["app", "app-a"], None)))

    @unittest.skipUnless(shutil.which("jq"), "the setting is read with jq, as on SteamOS")
    def test_the_panels_channel_counts(self):
        self.serve_token()
        self.release("1.1.0-pre.1")
        self.assertEqual(self.run_script("install", "--beta").returncode, 0)
        settings = self.hb / "settings/loader.json"
        settings.write_text('{"branch": 0}')
        self.release("1.1.0-pre.2", "v1.1.0-pre.2", "v1.0.0")
        r = self.run_script("install")
        self.assertIn("DeckyReloaded 1.1.0-pre.1 is installed and there is nothing newer. To go back to v1.0.0", r.stdout)
        # it does not run: only another beta can repair it
        (self.state / "active" / DRL).unlink()
        r = self.run_script("install")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("Downloading DeckyReloaded v1.1.0-pre.2\n", r.stdout)
        self.release("1.1.0", "v1.1.0")
        self.assertEqual(self.run_script("install").returncode, 0)
        self.release("1.2.0-pre.1", "v1.2.0-pre.1", "v1.1.0")
        for branch, message in (("0", "1.1.0 is the newest"), ("-1", "1.1.0 is the newest"), ("1", "Downloading DeckyReloaded v1.2.0-pre.1")):
            settings.write_text(f'{{"branch": {branch}}}')
            self.assertIn(message, self.run_script("install").stdout, branch)

    @unittest.skipUnless(shutil.which("jq"), "the setting is read with jq, as on SteamOS")
    def test_deckys_channel_is_not_ours(self):
        self.install_decky()
        self.serve_token()
        (self.hb / "settings/loader.json").write_text('{"branch": 1}')
        self.release("1.0.0", "v1.1.0-pre.1", "v1.0.0")
        self.assertIn("Downloading DeckyReloaded v1.0.0\n", self.run_script("install").stdout)

    def stamped(self, tag):
        """This installer as the Release workflow publishes it in release `tag`."""
        text = SCRIPT.read_text()
        self.assertIn('\nINSTALLER_RELEASE=""\n', text)
        path = self.tmp / f"installer-{tag}.sh"
        path.write_text(text.replace('\nINSTALLER_RELEASE=""\n', f'\nINSTALLER_RELEASE="{tag}"\n'))
        return path

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_a_newer_release_brings_its_own_installer(self):
        newer = b'#!/usr/bin/env bash\nINSTALLER_RELEASE="v1.0.1-pre.1"\necho "newer installer: $DRL_INSTALLER_UPDATED $*"\n'
        old = self.stamped("v1.0.0")

        def run(*args, **env):
            return subprocess.run(["bash", str(old), *args], env={**self.env, **env}, capture_output=True, text=True,
                                  timeout=60, stdin=subprocess.DEVNULL)

        tags = ("v1.0.1-pre.1", "v1.0.0")
        self.fake_github({"decky-reloaded.sh": newer}, tags=tags)
        r = run("install", "--beta")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("Using the installer of v1.0.1-pre.1, newer than this one (v1.0.0)", r.stdout)
        self.assertIn("newer installer: 1 install --beta\n", r.stdout)
        # the channel chosen in the panel counts
        (self.root / "home/.decky-reloaded/plugins").mkdir(parents=True)
        (self.hb / ".decky-reloaded").touch()
        (self.hb / "settings/loader.json").write_text('{"branch": 1}')
        self.assertIn("newer installer: 1 install\n", run("install").stdout)
        (self.hb / "settings/loader.json").unlink()
        (self.hb / ".decky-reloaded").unlink()
        # this copy goes on: stable has nothing newer, it ran once already, a release is chosen, a wrong checksum
        for args, env in [(("install",), {}), (("install", "--beta"), {"DRL_INSTALLER_UPDATED": "1"}),
                          (("install", "--beta", "--version", "v1.0.0"), {})]:
            with self.subTest(args=args, env=env):
                r = run(*args, **env)
                self.assertNotIn("newer installer", r.stdout + r.stderr)
        # nor does it take a wrong checksum, or an old installer, signed at its time, under a newer tag
        for script, digests in ((newer, {"decky-reloaded.sh": "1" * 64}), (newer.replace(b"v1.0.1-pre.1", b"v0.9.0"), None)):
            self.fake_github({"decky-reloaded.sh": script}, digests, tags=tags)
            r = run("install", "--beta")
            self.assertIn("Could not get the installer of v1.0.1-pre.1; going on with this one.", r.stdout)
            self.assertNotIn("newer installer", r.stdout)
        (self.tmp / "gh/offline").touch()
        r = run("install", DRL_WINDOW="1")
        self.assertIn("Could not look for a newer installer: could not reach GitHub", r.stdout)
        self.assertIn("@error download\n", r.stdout)
        # going back never looks for one: a bad connection would only make it wait
        r = run("uninstall")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("GitHub", r.stdout)
        self.assertIn("Done.", r.stdout)

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_over_githubs_limit_a_known_release_is_still_installed(self):
        self.install_decky()
        self.serve_token()
        good = {"decky-reloaded-x86_64.tar.gz": program(b"core", version="1.0.0-pre.2"),
                "python-1-x86_64.tar.gz": self.python.read_bytes()}

        def limited(**more):
            self.fake_github(good, **more)
            (self.tmp / "gh/status").write_text("403")
            (self.tmp / "gh/headers").write_text("x-ratelimit-remaining: 0\n")

        script = self.stamped("v1.0.0-pre.2")
        install = lambda *args: subprocess.run(["bash", str(script), "install", *args], env=self.env, capture_output=True,
                                               text=True, timeout=120)
        # its signature and its checksum count as always
        for more, message in [({"signed_with": "other"}, "not signed with DeckyReloaded's key"),
                              ({"digest_of": {"decky-reloaded-x86_64.tar.gz": "0" * 64}}, "checksum mismatch")]:
            limited(**more)
            r = install()
            self.assertNotEqual(r.returncode, 0)
            self.assertIn(message, r.stderr)
            self.assertEqual(self.unit_state(DECKY), (True, True))
        limited()
        r = install()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("Going on with v1.0.0-pre.2.", r.stdout)
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"core")
        for url in (self.tmp / "gh/downloads").read_text().split():
            self.assertRegex(url, "^https://github.com/[^/]+/[^/]+/releases/download/v1.0.0-pre.2/[^/]+$")
        # an old copy must not take itself for the newest, but a version asked for is known
        r = install()
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("no more requests from this network", r.stderr)
        for wanted, works in [("../x", False), ("1.0.0-pre.2", True)]:
            self.assertEqual(install("--version", wanted).returncode == 0, works, wanted)

    @unittest.skipUnless(shutil.which("jq"), "the channel is left out with jq, as on SteamOS")
    def test_deckys_update_channel_stays_with_decky(self):
        self.install_decky()
        self.serve_token()
        (self.hb / "settings/loader.json").write_text(json.dumps({"branch": 0, "disabled_plugins": ["Off"]}))
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertEqual(json.loads((self.hb / "settings/loader.json").read_text()), {"disabled_plugins": ["Off"]})
        self.assertEqual(json.loads((self.park("decky") / "settings/loader.json").read_text())["branch"], 0)

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_a_chosen_version_also_an_older_one(self):
        self.serve_token()
        for wanted, tag in [("1.0.0-pre.2", "v1.0.0-pre.2"), ("v1.0.0", "v1.0.0")]:
            with self.subTest(wanted):
                good = {"decky-reloaded-x86_64.tar.gz": program(b"core", version=tag[1:]),
                        "python-1-x86_64.tar.gz": self.python.read_bytes()}
                self.fake_github(good, tags=("v1.1.0", "v1.0.0-pre.2", "v1.0.0"))
                r = self.run_script("install", "--version", wanted)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertIn(f"Downloading DeckyReloaded {tag}\n", r.stdout + r.stderr)
        r = self.run_script("install", "--version", "0.9.0")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("release v0.9.0 not found", r.stderr)

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_only_a_release_signed_with_the_release_key_is_installed(self):
        self.install_decky()
        good = {"decky-reloaded-x86_64.tar.gz": program(b"core"), "python-1-x86_64.tar.gz": self.python.read_bytes()}
        for signed_with, message in [(None, "has no SHA256SUMS.sig"), ("other", "not signed with DeckyReloaded's key")]:
            with self.subTest(signed_with):
                self.fake_github(good, signed_with=signed_with)
                r = self.run_script("install")
                self.assertNotEqual(r.returncode, 0)
                self.assertIn(message, r.stderr)
                self.assertEqual(self.unit_state(DECKY), (True, True))
                self.assert_nothing_left()

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_a_release_holds_the_version_of_its_tag(self):
        # the signed checksums name no version: an old signed build under a newer tag is refused
        self.install_decky()
        old = {"decky-reloaded-x86_64.tar.gz": program(b"core", version="1.0.0"),
               "python-1-x86_64.tar.gz": self.python.read_bytes()}
        self.fake_github(old, tags=("v1.0.1",))
        r = self.run_script("install")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("release v1.0.1 holds version 1.0.0", r.stderr)
        self.assertEqual(self.unit_state(DECKY), (True, True))
        self.assert_nothing_left()

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_a_stable_candidate_tag_is_no_stable_release(self):
        good = {"decky-reloaded-x86_64.tar.gz": program(b"core", version="1.0.0"),
                "python-1-x86_64.tar.gz": self.python.read_bytes()}
        self.fake_github(good, tags=("v1.0.0",))
        releases = json.loads((self.tmp / "gh/releases.json").read_text())
        releases.insert(0, {**releases[0], "tag_name": "v1.1.0-pre.1", "prerelease": False})  # published by mistake
        (self.tmp / "gh/releases.json").write_text(json.dumps(releases))
        self.serve_token()
        r = self.run_script("install")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("Downloading DeckyReloaded v1.0.0\n", r.stdout + r.stderr)

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_any_of_the_release_keys_will_do(self):
        good = {"decky-reloaded-x86_64.tar.gz": program(b"core"), "python-1-x86_64.tar.gz": self.python.read_bytes()}
        self.serve_token()
        for signed_with, taken in [("release", True), ("spare", True), ("other", False)]:
            with self.subTest(signed_with):
                self.fake_github(good, signed_with=signed_with)
                self.env["DRL_TEST_RELEASE_KEY"] = (self.key("release")[1] + self.key("spare")[1]).strip()
                r = self.run_script("install")
                self.assertEqual(r.returncode == 0, taken, r.stderr)
                self.assertEqual("not signed with DeckyReloaded's key" in r.stderr, not taken)

    def test_a_draft_is_signed_only_with_a_release_key(self):
        for folder in ("scripts", "dist", "bin", "draft"):
            (self.tmp / folder).mkdir()
        script = self.tmp / "scripts/sign-release.sh"
        shutil.copy(REPO / "scripts/sign-release.sh", script)
        (self.tmp / "dist/release-key.pem").write_text(self.key("release")[1] + self.key("spare")[1])
        sums = f"{'a' * 64}  file\n"
        draft = self.tmp / "draft"
        (draft / "SHA256SUMS").write_text(sums)
        gh = self.tmp / "bin/gh"
        gh.write_text(f"""#!/usr/bin/env bash
case "$*" in
  *isDraft*) echo true ;;
  *"release download"*) cp {draft}/SHA256SUMS "${{@: -1}}" ;;
  *"--json assets"*) cat {draft}/SHA256SUMS ;;
  *"release upload"*) cp "${{@: -1}}" {draft} ;;
  *--draft=false) touch {draft}/published ;;
esac
""")
        gh.chmod(0o755)
        openssl = self.tmp / "bin/openssl"  # as in Git for Windows, where the public key comes with CRLF
        openssl.write_text(f"""#!/usr/bin/env bash
[ "$1" = pkey ] || exec {shutil.which("openssl")} "$@"
set -o pipefail; {shutil.which("openssl")} "$@" | sed 's/$/\\r/'
""")
        openssl.chmod(0o755)
        env = {**self.env, "PATH": f"{self.tmp}/bin:{self.env['PATH']}"}
        for name, taken in [("other", False), ("release", True), ("spare", True)]:
            with self.subTest(name):
                private, public = self.key(name)
                (self.tmp / "public.pem").write_text(public)
                r = subprocess.run(["bash", str(script), "v1.0.0", str(private)], env=env, input="y\n",
                                   capture_output=True, text=True, timeout=60)
                self.assertEqual(r.returncode == 0, taken, r.stdout + r.stderr)
                self.assertEqual((draft / "published").exists(), taken)
                if taken:
                    subprocess.run(["openssl", "pkeyutl", "-verify", "-pubin", "-inkey", str(self.tmp / "public.pem"),
                                    "-rawin", "-in", str(draft / "SHA256SUMS"), "-sigfile",
                                    str(draft / "SHA256SUMS.sig")], check=True, capture_output=True)
                    (draft / "published").unlink()
                else:
                    self.assertIn("not in dist/release-key.pem", r.stdout)

    def test_the_built_in_key_is_the_release_key(self):
        key = (REPO / "dist" / "release-key.pem").read_text().strip()
        self.assertIn(f"RELEASE_KEY='{key}'\n", SCRIPT.read_text())

    @unittest.skipUnless(shutil.which("jq"), "release downloads need jq, as on SteamOS")
    def test_bad_releases_change_nothing(self):
        self.install_decky()
        good = {"decky-reloaded-x86_64.tar.gz": program(b"core"), "python-1-x86_64.tar.gz": self.python.read_bytes()}
        for missing, message in [("decky", "has no decky-reloaded-x86_64"), ("python", "has no python-1-x86_64")]:
            with self.subTest(missing):
                self.fake_github({n: d for n, d in good.items() if not n.startswith(missing)})
                r = self.run_script("install")
                self.assertNotEqual(r.returncode, 0)
                self.assertIn(message, r.stderr)
                self.assertEqual(self.unit_state(DECKY), (True, True))
                self.assert_nothing_left()
        self.fake_github(good, {"python-1-x86_64.tar.gz": "1" * 64})
        r = self.run_script("install")
        self.assertIn("checksum mismatch for python", r.stderr)
        self.assert_nothing_left()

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

    def test_a_service_systemd_gave_up_on_is_not_waited_for(self):
        self.install_decky()
        self.env["DRL_HEALTH_TIMEOUT"] = "50"
        (self.state / "failed").touch()
        start = time.monotonic()
        r = self.run_script("install", *self.local)
        self.assertLess(time.monotonic() - start, 25)
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.unit_state(DECKY), (True, True))

    def test_everything_is_on_the_disk_before_it_is_used(self):
        self.install_decky()
        self.serve_token()
        bin_dir = self.tmp / "bin"
        bin_dir.mkdir()
        (bin_dir / "sync").write_text(f"""#!/usr/bin/env bash
echo "$* $(readlink {self.drl_dir}/app) $([ -e {self.home}/homebrew-decky ] && echo parked)" >> {self.tmp}/synced
""")
        (bin_dir / "sync").chmod(0o755)
        self.env["PATH"] = f"{bin_dir}:{self.env['PATH']}"
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        pythons = self.root / "opt/decky-reloaded"
        # none of it after ~/homebrew is parked or `app` leads to the new version
        self.assertEqual([line.split() for line in (self.tmp / "synced").read_text().splitlines()],
                         [["-f", f"{self.drl_dir}/app-a"], ["-f", f"{pythons}/python-1.new"], ["-f", str(pythons)],
                          ["-f", f"{self.home}/homebrew.drl-copy"],
                          [f"{self.beside}/{DECKY}.decky.new", "app-a", "parked"]])
        (self.tmp / "synced").unlink()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertEqual([line.split() for line in (self.tmp / "synced").read_text().splitlines()],
                         [["-f", f"{self.drl_dir}/app-b", "app-a", "parked"],
                          [f"{self.drl_dir}/{DRL}.prev.new", "app-a", "parked"],
                          [f"{self.drl_dir}/previous", "app-a", "parked"]])

    def test_failed_update_goes_back_to_the_version_before(self):
        self.install_decky()
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        unit = self.root / "etc/systemd/system" / DRL
        unit.write_text(unit.read_text() + "# of the version before\n")
        self.build(b"broken", "python-2")
        self.local[-1] = str(self.python)
        Token.works = lambda: (self.drl_dir / "app/drl-core").read_bytes() != b"broken"
        try:
            r = self.run_script("install", *self.local)
        finally:
            Token.works = lambda: True
        self.assertEqual(r.returncode, 1)
        self.assertIn("version before is running again", r.stderr)
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"fake core")
        self.assertIn("# of the version before", unit.read_text())
        self.assertEqual(self.unit_state(DRL), (True, True))
        self.assertEqual(self.unit_state(DECKY), (False, False))
        self.assertEqual(sorted(p.name for p in self.drl_dir.iterdir()),
                         [".slots.lock", "app", "app-a", "cef-made", "decky-was-enabled"])
        self.assertEqual(self.pythons(), ["python-1"])

    def test_update_replaces_the_version_and_its_python(self):
        self.serve_token()
        for core, python in [(b"one", "python-1"), (b"two", "python-1"), (b"three", "python-2")]:
            self.build(core, python)
            self.local[-1] = str(self.python)
            r = self.run_script("install", *self.local)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), core)
            self.assertEqual(self.pythons(), [python])
            self.assertEqual(len(list(self.drl_dir.glob("app-*"))), 1)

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
        self.assertFalse((self.root / "opt/decky-reloaded").exists())
        self.assertEqual(self.user_file.read_text(), '{"keep": true}')

    @staticmethod
    def plugin(homebrew, folder, name, version):
        (homebrew / "plugins" / folder).mkdir(parents=True, exist_ok=True)
        (homebrew / "plugins" / folder / "plugin.json").write_text(json.dumps({"name": name}))
        (homebrew / "plugins" / folder / "package.json").write_text(json.dumps({"version": version}))

    @unittest.skipUnless(shutil.which("jq"), "the plugin list needs jq, as on SteamOS")
    def test_going_back_tells_which_plugins_decky_lacks(self):
        self.install_decky()
        for folder, name, version in [("a", "Same", "1.0"), ("b", "Older", "1.2"), ("n", "Newer here", "1.10")]:
            self.plugin(self.home / "homebrew", folder, name, version)
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        drl = self.home / "homebrew"
        self.plugin(drl, "n", "Newer here", "1.11")
        self.plugin(drl, "b", "Older", "1.1")
        self.plugin(drl, "x", "Only here", "0.3")
        r = self.run_script("uninstall")
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = r.stdout.splitlines()
        only = lines.index(f"==> Only in DeckyReloaded, so not in Decky Loader (they stay in {self.home / 'homebrew-reloaded'}):")
        self.assertEqual(lines[only + 1], "    Only here 0.3")
        newer = lines.index("==> Newer in DeckyReloaded than in Decky Loader:")
        self.assertEqual(lines[newer + 1:newer + 2], ["    Newer here 1.11 (Decky Loader has 1.10)"])
        self.assertNotIn("Older", r.stdout)
        self.assertEqual(json.loads((self.home / "homebrew/plugins/n/package.json").read_text())["version"], "1.10")

    def test_plugins_live_in_roots_folder_while_drl_runs(self):
        self.install_decky()
        self.plugin(self.home / "homebrew", "a", "Decky's", "1.0")
        (self.home / "homebrew/.drl-previous/old").mkdir(parents=True)
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        real = self.root / "home/.decky-reloaded/plugins"
        link = self.home / "homebrew/plugins"
        self.assertEqual(os.readlink(link), str(real))
        self.assertTrue((real / "a/plugin.json").is_file())
        self.assertTrue((real.parent / ".drl-previous/old").is_dir())
        for name in ("settings", "data", "logs", "services"):
            self.assertEqual(os.readlink(real.parent / name), str(self.home / "homebrew" / name))
        # an update leaves it as it is
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertEqual(os.readlink(link), str(real))
        (self.drl_dir / "trusted.json").write_text('{"drl_plugin_origins": {}}')
        r = self.run_script("uninstall")
        self.assertEqual(r.returncode, 0, r.stderr)
        kept = self.home / "homebrew-reloaded/plugins"
        self.assertFalse(kept.is_symlink())
        self.assertTrue((kept / "a/plugin.json").is_file())
        self.assertTrue((self.home / "homebrew-reloaded/.drl-previous/old").is_dir())
        self.assertFalse(real.parent.exists())
        # and back: the plugins and where their updates come from
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertTrue((real / "a/plugin.json").is_file())
        self.assertEqual((self.drl_dir / "trusted.json").read_text(), '{"drl_plugin_origins": {}}')

    def test_report_without_the_panel(self):
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        homebrew = self.home / "homebrew"
        self.plugin(homebrew, "p", "Some Plugin", "2.0")
        self.plugin(homebrew, "q", "Off Plugin", "1.0")
        (homebrew / "settings" / "loader.json").write_text(json.dumps({"disabled_plugins": ["Off Plugin"]}))
        token = "ghp_" + "a" * 36
        (homebrew / "logs" / "Some Plugin").mkdir(parents=True)
        (homebrew / "logs" / "Some Plugin" / "old.log").write_text("old start\n")
        os.utime(homebrew / "logs" / "Some Plugin" / "old.log", (1, 1))
        (homebrew / "logs" / "Some Plugin" / "new.log").write_text(f"new start {token}\nsent Bearer {'b' * 20}\n")
        (homebrew / "logs" / "Linked").symlink_to(self.tmp)
        r = self.run_script("report")
        self.assertEqual(r.returncode, 0, r.stderr)
        reports = list((homebrew / "logs").glob("report-*.txt"))
        self.assertEqual(len(reports), 1, r.stdout)
        text = reports[0].read_text()
        self.assertIn("Installed: 0.1.0, Python python-1\n", text)
        self.assertIn("DeckyReloaded: running", text)
        self.assertIn("Some Plugin/new.log:\nnew start [hidden]\nsent [hidden]\n", text)
        self.assertNotIn(token, text)
        self.assertNotIn("old start", text)
        self.assertNotIn("Linked", text)
        if shutil.which("jq"):
            self.assertIn("Some Plugin 2.0\nOff Plugin 1.0 (off)\n", text.replace("Off Plugin 1.0 (off)\nSome Plugin 2.0\n", "Some Plugin 2.0\nOff Plugin 1.0 (off)\n"))

    def test_uninstall_leaves_disabled_decky_off(self):
        self.install_decky(enabled=False)
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertEqual(self.run_script("uninstall").returncode, 0)
        self.assertEqual(self.unit_state(DECKY), (False, False))

    def test_uninstall_after_an_install_that_stopped_early_leaves_decky_off(self):
        self.install_decky(enabled=False)
        self.assertNotEqual(self.run_script("install", *self.local, "--sha256", "0" * 64).returncode, 0)
        self.assertTrue(self.drl_dir.exists())
        r = self.run_script("uninstall")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.unit_state(DECKY), (False, False))
        self.assertFalse(self.drl_dir.exists())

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

    def test_linked_folders_are_copied_not_shared(self):
        for linked in ("homebrew", "homebrew/settings"):
            with self.subTest(linked):
                self.tearDown()
                self.setUp()
                card = self.tmp / "card"
                shutil.move(self.home / linked, card)
                (self.home / linked).symlink_to(card)
                self.install_decky()
                self.serve_token()
                r = self.run_script("install", *self.local)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.user_file.write_text("changed")
                parked = self.home / "homebrew-decky/settings/SomePlugin/settings.json"
                self.assertEqual(parked.read_text(), '{"keep": true}')
                self.assertEqual(list(self.home.glob("homebrew-decky/.decky-reloaded")), [])
                self.assertEqual(self.run_script("uninstall").returncode, 0)
                self.assertEqual(os.readlink(self.home / linked), str(card))
                self.assertEqual(self.user_file.read_text(), '{"keep": true}')

    def test_a_mount_point_in_homebrew_stops_before_any_change(self):
        self.install_decky()
        self.serve_token()
        card = self.tmp / "card"
        card.mkdir()
        mountpoint = self.tmp / "fast/mountpoint"  # follows links, as the real one
        mountpoint.write_text('#!/bin/bash\n[ "$(realpath -- "${@: -1}")" = "$MOUNTED" ]\n')
        mountpoint.chmod(0o755)
        for name in ("", "plugins", "settings", "data", "logs"):
            with self.subTest(name):
                folder = self.hb / name
                folder.mkdir(exist_ok=True)
                self.env["MOUNTED"] = str(folder)
                r = self.run_script("install", *self.local)
                self.assertNotEqual(r.returncode, 0)
                self.assertIn(f"make {folder} a link to it; nothing was changed.", r.stderr.replace("/ ", " "))
                self.assertEqual(self.unit_state(DECKY), (True, True))
                self.assertFalse(self.park("decky").exists())
        # what the message advises
        (self.hb / "plugins").rmdir()
        (self.hb / "plugins").symlink_to(card)
        self.env["MOUNTED"] = str(card)
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)

    def test_goes_on_after_an_interrupted_switch(self):
        self.install_decky()
        self.serve_token()
        (self.home / "homebrew").rename(self.home / "homebrew-decky")  # the power went off here
        r = self.run_script("install", *self.local)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.user_file.read_text(), '{"keep": true}')
        self.assertEqual(self.run_script("uninstall").returncode, 0)
        self.assertEqual(self.unit_state(DECKY), (True, True))
        (self.home / "homebrew").rename(self.home / "homebrew-decky")
        r = self.run_script("uninstall")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.user_file.read_text(), '{"keep": true}')

    def test_decky_stays_enabled_while_its_folder_is_copied(self):
        self.install_decky()
        self.serve_token()
        bin_dir = self.tmp / "bin"
        bin_dir.mkdir()
        (bin_dir / "cp").write_text(f"""#!/usr/bin/env bash
case "$*" in *drl-copy*) ls {self.state}/enabled > {self.tmp}/while-copying ;; esac
exec /usr/bin/cp "$@"
""")
        (bin_dir / "cp").chmod(0o755)
        self.env["PATH"] = f"{bin_dir}:{self.env['PATH']}"
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertEqual((self.tmp / "while-copying").read_text().split(), [DECKY])
        self.assertEqual(self.unit_state(DECKY), (False, False))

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

    def install_decky_over_drl(self):
        """What Decky Loader's installer does: its own unit over our other name, Decky in the folder in use, ours."""
        units = self.root / "etc/systemd/system"
        (units / DECKY).unlink()
        (units / DECKY).write_text("[Service]\nExecStart=decky\n")
        (self.state / "enabled" / DRL).unlink()
        (self.state / "active" / DRL).unlink()
        for kind in ("enabled", "active"):
            (self.state / kind / DECKY).touch()
        return units

    def test_status_tells_when_decky_was_installed_over_drl_and_install_repairs_it(self):
        self.install_decky()
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertNotIn("installed over", self.run_script("status").stdout)
        units = self.install_decky_over_drl()
        self.assertIn("Decky Loader was installed over DeckyReloaded", self.run_script("status").stdout)

        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertEqual(os.readlink(units / DECKY), DRL)
        self.assertEqual((self.beside / (DECKY + ".decky")).read_text(), "[Service]\nExecStart=decky\n")
        status = self.run_script("status").stdout
        self.assertIn("DeckyReloaded: running", status)
        self.assertNotIn("installed over", status)
        self.assertEqual((self.park("decky") / "settings/SomePlugin/settings.json").read_text(), '{"keep": true}')

    def test_python_goes_to_var_opt_where_opt_is_read_only(self):
        opt = self.root / "opt"
        opt.mkdir(parents=True, exist_ok=True)
        opt.chmod(0o555)  # as on Armada, where / is composefs; stays empty, so tearDown still removes it
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertEqual(list(opt.iterdir()), [])
        elsewhere = self.root / "var/opt/decky-reloaded"
        self.assertEqual((elsewhere / "python-1/bin/python3.14").read_bytes(), b"python-1")
        self.assertEqual(self.run_script("uninstall").returncode, 0)
        self.assertFalse(elsewhere.exists())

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

    def test_a_failed_first_install_leaves_no_old_copy(self):
        self.install_decky()
        r = self.run_script("install", *self.local)
        self.assertEqual(r.returncode, 1)
        self.assertNotIn("are kept in", r.stdout)
        self.assertFalse(self.park("reloaded").exists())
        self.user_file.write_text('{"later": "under Decky"}')
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertEqual(self.user_file.read_text(), '{"later": "under Decky"}')

    def test_decky_comes_back_after_the_system_was_installed_again(self):
        self.install_decky()
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        shutil.rmtree(self.root)  # /home stays
        shutil.rmtree(self.state)
        self.state.mkdir()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        r = self.run_script("uninstall")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.unit_state(DECKY), (True, True))

    def test_install_without_decky_starts_empty(self):
        subprocess.run(["rm", "-rf", str(self.hb)], check=True)
        self.serve_token()
        self.assertEqual(self.run_script("install", *self.local).returncode, 0)
        self.assertTrue((self.hb / "plugins").is_dir())
        self.assertFalse(self.park("decky").exists())
        self.assertEqual(self.run_script("uninstall").returncode, 0)
        self.assertFalse(os.path.lexists(self.root / "etc/systemd/system" / DECKY))

    # Temporary admin password when the user has none (SteamOS default), like Decky Loader's installer.

    def run_unprivileged(self, answer="", command=("install", "--file", "x"), password=None, root_part="exit 0", sudo="",
                         passwd="", **env):
        """Runs the script as a user whose `password` is in a file, with stand-ins for what asks for it. `root_part` is what
        root does, with the note of the temporary password as $note and the password's file as $secret; `sudo` comes
        before what sudo does, `passwd` after what passwd does."""
        bin_dir, secret, log = self.tmp / "bin", self.tmp / "secret", self.tmp / "auth.log"
        bin_dir.mkdir(exist_ok=True)
        if password is not None:
            secret.write_text(password)
        root = f"""note={self.home}/.decky-reloaded-password; secret={secret}
case "$1" in
  passwd) rm {secret}; echo "password removed" >>{log} ;;
  /usr/bin/bash)
    [ "$2" = -c ] && [ "$4 $5 $6" = "start {SCRIPT} $(sha256sum <"{SCRIPT}")" ] || exit 99
    echo "root: window=$7 temporary=$8 ${{*:9}}" >>{log}; {root_part} ;;
esac
"""
        stubs = {
            "id": 'case "$1" in -u) echo 1000 ;; -un | -nu) echo deck ;; *) /usr/bin/id "$@" ;; esac',
            "passwd": f"""if [ "$1" = -S ]; then echo "deck $([ -e {secret} ] && echo P || echo NP) 2026-01-01"; exit 0; fi
read -r p1; read -r p2; [ "$p1" = "$p2" ] && printf %s "$p1" >{secret}; echo "password set" >>{log}
{passwd}""",
            "sudo": f"""{sudo}
if [ "$1" = -S ]; then
  read -r p; [ "$p" = "$(cat {secret} 2>/dev/null)" ] || exit 1
  shift 4
else echo "sudo asks" >>{log}; fi
{root}""",
            "pkexec": f'echo "window asks" >>{log}\n{root}',
            "su": f'[ "$*" = "deck -c true" ] && read -r p && [ "$p" = "$(cat {secret} 2>/dev/null)" ]',
        }
        for name, body in stubs.items():
            (bin_dir / name).write_text("#!/usr/bin/env bash\n" + body + "\n")
            (bin_dir / name).chmod(0o755)
        log.unlink(missing_ok=True)
        env = {**{k: v for k, v in self.env.items() if k != "DRL_SYSROOT"}, **env}
        env["PATH"] = f"{bin_dir}:{env['PATH']}"
        r = subprocess.run(["bash", str(SCRIPT), *command], env=env, input=answer + "\n", capture_output=True, text=True,
                           timeout=30)
        return r, (log.read_text().splitlines() if log.exists() else [])

    @property
    def password_note(self):
        return self.home / ".decky-reloaded-password"

    def test_temporary_password_is_set_and_removed(self):
        ran = "root: window= temporary=yes install --file x"
        # by the root part; by this script when that failed early or was killed before it began
        for root_part, code in (("rm $note $secret", 0), ("exit 3", 1), ("kill -9 $$", 1), ("exit 1", 1)):
            with self.subTest(root_part):
                r, calls = self.run_unprivileged("y", root_part=root_part)
                self.assertEqual(r.returncode, code, r.stderr)
                self.assertEqual(calls, ["password set", ran] + ["password removed"] * bool(code))
                self.assertFalse((self.tmp / "secret").exists() or self.password_note.exists())

    def test_the_note_of_a_temporary_password_outlives_a_kill(self):
        r, calls = self.run_unprivileged("y", root_part="kill -9 $PPID $$")
        self.assertEqual((r.returncode, calls[-1]), (-9, "root: window= temporary=yes install --file x"))
        self.assertTrue(self.password_note.exists())
        # the next run, whatever it is, removes it and asks for nothing
        r, calls = self.run_unprivileged(command=("rollback",), root_part="rm $note $secret", DRL_WINDOW="1")
        self.assertEqual((r.returncode, calls), (0, ["root: window=1 temporary=yes rollback"]))
        # the user has set a password since: that one stays
        self.password_note.touch()
        r, calls = self.run_unprivileged(password="mine", command=("rollback",))
        self.assertEqual((r.returncode, calls), (0, ["sudo asks", "root: window= temporary= rollback"]))
        self.assertEqual((self.tmp / "secret").read_text(), "mine")
        self.assertFalse(self.password_note.exists())
        # also where sudo asks for no password, and so takes any
        self.password_note.touch()
        r, calls = self.run_unprivileged(password="mine", command=("rollback",), sudo='[ "$1" != -S ] || { cat >/dev/null; shift 4; }')
        self.assertEqual(calls[-1], "root: window= temporary= rollback")
        self.assertEqual((self.tmp / "secret").read_text(), "mine")

    def test_a_user_who_may_not_use_sudo(self):
        """The temporary password cannot be removed: every run says so, and with what it can."""
        for answer in ("y", ""):
            r, calls = self.run_unprivileged(answer, sudo="exit 1")
            self.assertEqual((r.returncode, calls), (1, ["password set"] if answer else []))
            self.assertIn("The temporary password 'Decky!' is still set.", r.stdout)
            self.assertIn("set your own with: passwd", r.stdout)
            self.assertTrue(self.password_note.exists())

    def test_a_password_set_while_the_work_runs_stays(self):
        r, _ = self.run_unprivileged("y", root_part="echo mine >$secret; exit 3")
        self.assertEqual((r.returncode, (self.tmp / "secret").read_text()), (1, "mine\n"))
        self.assertFalse(self.password_note.exists())

    def test_stopped_while_the_temporary_password_is_set(self):
        r, calls = self.run_unprivileged("y", passwd="kill $PPID")
        self.assertEqual((r.returncode, calls), (130, ["password set", "password removed"]))
        self.assertFalse(self.password_note.exists())

    def test_declining_the_temporary_password_changes_nothing(self):
        for answer, env in (("n", {}), ("y", {"DRL_WINDOW": "1"})):  # the window never reads an answer
            r, calls = self.run_unprivileged(answer, **env)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("Error: an admin password is needed", r.stderr)
            self.assertEqual(calls, [])
            self.assertFalse(self.password_note.exists())
        r, calls = self.run_unprivileged(root_part="rm $note $secret", DRL_WINDOW="1", DRL_TEMP_PASSWORD="yes")
        self.assertEqual((r.returncode, calls[0]), (0, "password set"))

    def test_existing_password_is_left_alone(self):
        r, calls = self.run_unprivileged(password="mine")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(calls, ["sudo asks", "root: window= temporary= install --file x"])

    def test_the_desktops_password_window(self):
        """126: closed, nothing was changed. Everything else that goes wrong has an `Error:` line."""
        for root_part, code, told in (("exit 0", 0, ""), ("exit 126", 126, ""), ("exit 3", 1, ""),
                                      ("exit 127", 1, "Error: the system did not give administrator rights"),
                                      ("kill -9 $$", 1, "Error: this program was stopped")):
            with self.subTest(root_part):
                r, calls = self.run_unprivileged(password="mine", root_part=root_part, DRL_WINDOW="1",
                                                 DRL_TEMP_PASSWORD="yes")
                self.assertEqual((r.returncode, calls), (code, ["window asks",
                                                                "root: window=1 temporary= install --file x"]))
                self.assertIn(told, r.stderr)
                self.assertEqual("Error:" in r.stderr, bool(told))

    def test_updater_never_names_decky_service(self):
        source = (REPO / "crates/drl-core/src/updater.rs").read_text()
        self.assertFalse("plugin_loader" in source, "updater.rs names the Decky Loader service")


    # ---- docs/design/rescue.md: the version kept before, switching to it, and the shortcut to the rescue page ----

    def install(self, core, python="python-1", version="0.1.0"):
        self.build(core, python, version, rescue=True)
        self.local = ["--file", str(self.program), "--python-file", str(self.python)]
        r = self.run_script("install", *self.local)
        self.assertEqual(r.returncode, 0, r.stderr)

    def slots(self):
        return sorted(p.name for p in self.drl_dir.glob("app*")), (self.drl_dir / "previous").read_text().strip() \
            if (self.drl_dir / "previous").exists() else None

    def two_versions(self):
        self.serve_token()
        self.install(b"one", "python-1", "1.0.0")
        self.install(b"two", "python-2", "2.0.0")

    def test_the_version_before_is_kept_and_goes_when_a_new_one_is_unpacked(self):
        self.two_versions()
        self.assertEqual(self.slots(), (["app", "app-a", "app-b"], "app-a"))
        self.assertEqual(os.readlink(self.drl_dir / "app"), "app-b")
        self.assertEqual(self.pythons(), ["python-1", "python-2"])
        # a broken download leaves it
        r = self.run_script("install", *self.local, "--sha256", "0" * 64)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(self.slots(), (["app", "app-a", "app-b"], "app-a"))
        self.assertEqual((self.drl_dir / "app-a/drl-core").read_bytes(), b"one")
        # so does a new Python that is missing or wrong: it is checked before anything is unpacked
        self.build(b"three", "python-3", "3.0.0", rescue=True)
        for python in ([], ["--python-file", str(self.python), "--python-sha256", "0" * 64]):
            r = self.run_script("install", "--file", str(self.program), *python)
            self.assertNotEqual(r.returncode, 0)
            self.assertEqual(self.slots(), (["app", "app-a", "app-b"], "app-a"))
            self.assertEqual((self.drl_dir / "app-a/drl-core").read_bytes(), b"one")
            self.assertEqual(self.pythons(), ["python-1", "python-2"])
        self.install(b"three", "python-3", "3.0.0")
        self.assertEqual(self.slots(), (["app", "app-a", "app-b"], "app-b"))
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"three")
        self.assertEqual(self.pythons(), ["python-2", "python-3"])
        # a version without the installer cannot switch back, so it is not kept after the next one
        self.build(b"four", "python-3")
        self.assertEqual(self.run_script("install", "--file", str(self.program), "--python-file", str(self.python))
                         .returncode, 0)
        self.assertEqual(self.slots(), (["app", "app-a", "app-b"], "app-a"))
        self.install(b"five", "python-3")
        self.assertEqual(self.slots(), (["app", "app-a"], None))
        self.assertEqual(self.pythons(), ["python-3"])

    def test_rollback_switches_and_keeps_the_other(self):
        self.two_versions()
        unit = self.root / "etc/systemd/system" / DRL
        unit.write_text(unit.read_text() + "# written by version 2\n")
        r = self.run_script("rollback")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("Switching to DeckyReloaded 1.0.0", r.stdout)
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"one")
        self.assertEqual((self.drl_dir / ".tried-for-steam").read_text(), "2.0.0\n")
        self.assertEqual(self.slots(), (["app", "app-a", "app-b"], "app-b"))
        self.assertNotIn("# written by version 2", unit.read_text())  # the version's own
        self.assertFalse((self.drl_dir / f"{DRL}.prev").exists())
        self.assertEqual(self.unit_state(DRL), (True, True))
        # and forward again
        self.assertEqual(self.run_script("rollback").returncode, 0)
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"two")
        self.assertEqual(self.slots(), (["app", "app-a", "app-b"], "app-a"))

    def test_rollback_after_decky_was_installed_over_drl_turns_drl_on_again(self):
        self.install_decky()
        self.two_versions()
        units = self.install_decky_over_drl()
        self.user_file.write_text('{"in": "use"}')
        self.assertIn("kept_version=2.0.0\n", self.run_script("state").stdout)
        # Decky Loader holds the port as long as it runs
        Token.works = lambda: self.unit_state(DRL)[1] != self.unit_state(DECKY)[1]
        try:
            r = self.run_script("rollback")
        finally:
            Token.works = lambda: True
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.unit_state(DRL), self.unit_state(DECKY)), ((True, True), (False, False)))
        self.assertEqual(os.readlink(units / DECKY), DRL)
        self.assertEqual((self.beside / (DECKY + ".decky")).read_text(), "[Service]\nExecStart=decky\n")
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"two")
        self.assertEqual(self.slots(), (["app", "app-a", "app-b"], "app-a"))
        self.assertEqual(self.user_file.read_text(), '{"in": "use"}')
        self.assertEqual((self.park("decky") / "settings/SomePlugin/settings.json").read_text(), '{"keep": true}')

    def test_a_kept_version_that_does_not_start_is_dropped(self):
        self.two_versions()
        unit = self.root / "etc/systemd/system" / DRL
        unit.write_text(unit.read_text() + "# written by version 2\n")
        Token.works = lambda: (self.drl_dir / "app/drl-core").read_bytes() != b"one"
        try:
            r = self.run_script("rollback")
        finally:
            Token.works = lambda: True
        self.assertEqual(r.returncode, 1)
        self.assertIn("1.0.0 did not start. The version before is running again.", r.stderr)
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"two")
        self.assertIn("# written by version 2", unit.read_text())
        self.assertEqual(self.slots(), (["app", "app-b"], None))
        self.assertEqual(self.pythons(), ["python-2"])
        self.assertEqual((self.drl_dir / ".update-failed").read_text().strip(), "1.0.0")

    def test_a_full_disk_takes_neither_version(self):
        self.two_versions()
        unit = self.root / "etc/systemd/system" / DRL
        before = unit.read_text()
        cp = self.tmp / "fast/cp"  # as on a full /var: an empty file and an error
        cp.write_text('#!/bin/bash\ncase "${@: -1}" in *.prev*) : >"${@: -1}"; echo "No space left on device" >&2; exit 1 ;; esac\n'
                      'exec /usr/bin/cp "$@"\n')
        cp.chmod(0o755)
        r = self.run_script("rollback")
        self.assertEqual(r.returncode, 1)
        self.assertIn("The version before is running again.", r.stderr)
        self.assertEqual((unit.read_text(), self.unit_state(DRL)), (before, (True, True)))
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"two")
        self.assertEqual(self.slots(), (["app", "app-a", "app-b"], "app-a"))
        # a new version that was never tried is not kept
        self.build(b"three", "python-2", "3.0.0", rescue=True)
        r = self.run_script("install", *self.local[:1], str(self.program), "--python-file", str(self.python))
        self.assertIn("The version before is running again.", r.stderr)
        self.assertEqual((unit.read_text(), self.slots()), (before, (["app", "app-b"], None)))

    def test_rollback_changes_nothing_when_it_cannot_be_done(self):
        self.serve_token()
        self.install(b"one")
        r = self.run_script("rollback")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("no other version is kept", r.stderr)
        self.install(b"two", "python-2", "2.0.0")
        before = self.slots()
        # the loader's own update holds the lock, or its watcher runs
        with open(self.drl_dir / ".slots.lock", "w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            r = self.run_script("rollback")
        self.assertIn("installing an update right now", r.stderr)
        (self.state / "active" / "decky-reloaded-update").touch()
        for args in (["rollback"], ["install", *self.local], ["uninstall"]):
            r = self.run_script(*args)
            self.assertIn("installing an update right now", r.stderr, args)
        self.assertEqual(self.slots(), before)
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"two")

    def test_the_users_own_service_file_is_kept(self):
        self.two_versions()
        unit = self.root / "etc/systemd/system" / DRL
        own = "[Service]\nEnvironment=KEEP_SYSTEMD_SERVICE=1\nExecStart=mine\n"
        unit.write_text(own)
        r = self.run_script("rollback")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"one")
        self.assertEqual(unit.read_text(), own)
        self.install(b"three", "python-1", "3.0.0")
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"three")
        self.assertEqual(unit.read_text(), own)

    def off_during_the_trial(self):
        """Version 2.0.0 does not start, and the device is turned off before the installer has gone back from it."""
        self.serve_token()
        self.install(b"one", "python-1", "1.0.0")
        unit = self.root / "etc/systemd/system" / DRL
        unit.write_text(unit.read_text() + "# written by version 1\n")
        Token.works = lambda: (self.drl_dir / "app/drl-core").read_bytes() != b"two"
        self.addCleanup(setattr, Token, "works", lambda: True)
        self.build(b"two", "python-2", "2.0.0", rescue=True)
        self.local = ["--file", str(self.program), "--python-file", str(self.python)]
        sleep = self.tmp / "bin/sleep"  # the first wait for an answer ends the installer
        sleep.parent.mkdir()
        sleep.write_text("#!/usr/bin/env bash\nkill -9 $PPID\n")
        sleep.chmod(0o755)
        path = self.env["PATH"]
        self.env["PATH"] = f"{sleep.parent}:{path}"
        self.assertEqual(self.run_script("install", *self.local).returncode, -9)
        self.env["PATH"] = path
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"two")
        self.assertEqual(self.slots(), (["app", "app-a", "app-b"], "app-a"))
        self.assertTrue((self.drl_dir / "trial").exists())
        return unit

    def test_after_an_interrupted_trial_rollback_works(self):
        self.off_during_the_trial()
        r = self.run_script("rollback")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"one")
        self.assertFalse((self.drl_dir / "trial").exists())

    def test_after_an_interrupted_trial_a_bad_download_leaves_the_good_version(self):
        self.off_during_the_trial()
        self.assertNotEqual(self.run_script("install", *self.local, "--sha256", "0" * 64).returncode, 0)
        self.assertEqual((self.drl_dir / "app-a/drl-core").read_bytes(), b"one")
        self.assertEqual(self.run_script("rollback").returncode, 0)

    def test_after_an_interrupted_trial_the_same_update_goes_back_to_the_good_version(self):
        unit = self.off_during_the_trial()
        r = self.run_script("install", *self.local)
        self.assertEqual(r.returncode, 1)
        self.assertIn("version before is running again", r.stderr)
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"one")
        self.assertIn("# written by version 1", unit.read_text())
        self.assertEqual(self.slots(), (["app", "app-a"], None))

    def test_after_an_interrupted_trial_a_service_file_written_since_is_kept(self):
        unit = self.off_during_the_trial()
        own = "[Service]\nEnvironment=KEEP_SYSTEMD_SERVICE=1\nExecStart=mine\n"
        unit.write_text(own)
        self.install(b"three", "python-2", "3.0.0")
        self.assertEqual(unit.read_text(), own)

    def test_after_an_interrupted_trial_a_version_that_works_is_the_one_kept(self):
        self.off_during_the_trial()
        Token.works = lambda: True  # it only needed longer
        self.install(b"three", "python-2", "3.0.0")
        self.assertEqual((self.drl_dir / "app/drl-core").read_bytes(), b"three")
        self.assertEqual((self.drl_dir / "app-b/drl-core").read_bytes(), b"two")
        self.assertEqual(self.slots(), (["app", "app-a", "app-b"], "app-b"))

    def shortcuts(self):
        places = [self.home / ".local/share/applications" / SHORTCUT, self.home / "Desktop" / SHORTCUT]
        return [p for p in places if p.exists()]

    def test_install_writes_the_shortcut_and_uninstall_removes_it(self):
        self.serve_token()
        self.install(b"one")
        self.assertEqual(self.shortcuts(), [self.home / ".local/share/applications" / SHORTCUT])
        (self.home / "Desktop").mkdir()
        self.install(b"two")
        self.assertEqual(len(self.shortcuts()), 2)
        for shortcut in self.shortcuts():
            self.assertEqual(shortcut.stat().st_mode & 0o777, 0o755)
        self.assertEqual(self.run_script("uninstall", "--keep-files").returncode, 0)
        self.assertEqual(self.shortcuts(), [])

    def rescue(self, uid, browser="firefox.desktop", stub=False, flatpaks=(), native=""):
        """`rescue` as the shortcut runs it, with the loader's port owned by `uid` (in /proc/net/tcp's form). The default
        `browser` is a real one, or with `stub` SteamOS' "Install Firefox"; `flatpaks` are installed Flatpak apps, by
        their id and whether they are browsers; `native` is a browser program on PATH."""
        bin_dir = self.tmp / "bin"
        bin_dir.mkdir(exist_ok=True)
        apps = self.tmp / "share" / "applications"
        apps.mkdir(parents=True, exist_ok=True)
        opened = self.tmp / "opened"
        ids = "\\n".join(app for app, _ in flatpaks)
        stubs = [("xdg-settings", f"echo {browser}"), ("xdg-mime", f"echo {browser}"),
                 ("xdg-open", f'echo "$@" > {opened}'),
                 ("flatpak", f'[ "$1" = list ] && printf "{ids}\\n" || echo "flatpak $@" > {opened}')]
        if native:
            stubs.append((native, f'echo "{native} $@" > {opened}'))
        for name, text in stubs:
            (bin_dir / name).write_text(f"#!/bin/sh\n{text}\n")
            (bin_dir / name).chmod(0o755)
        if browser:
            run = "sh -c 'xdg-open appstream://org.mozilla.firefox' %U" if stub else "/usr/bin/firefox %u"
            (apps / browser).write_text(f"[Desktop Entry]\nName=Firefox\nExec={run}\n"
                                        "Categories=Network;WebBrowser;\n[Desktop Action new]\nExec=xdg-open x\n")
        for app, is_browser in flatpaks:
            kind = "Network;WebBrowser;" if is_browser else "AudioVideo;Audio;"
            (apps / f"{app}.desktop").write_text(f"[Desktop Entry]\nExec=/usr/bin/flatpak run {app}\nCategories={kind}\n")
        tcp = self.tmp / "tcp"
        tcp.write_text("  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n"
                       f"   0: 0100007F:{self.port:04X} 00000000:0000 0A 00000000:00000000 00:00000000 00000000"
                       f"  {uid}        0 1 1 0 100 0 0 10 0\n")
        env = {**self.env, "PATH": f"{bin_dir}:{os.environ['PATH']}", "DRL_PROC_NET_TCP": str(tcp),
               "HOME": str(self.tmp), "XDG_DATA_HOME": str(self.tmp / "share"),
               "XDG_DATA_DIRS": str(self.tmp / "none"), "DRL_NATIVE_BROWSERS": native}
        r = subprocess.run(["bash", str(SCRIPT), "rescue"], env=env, capture_output=True, text=True, timeout=60,
                           stdin=subprocess.DEVNULL)
        for _ in range(50):  # setsid -f does not wait
            if opened.exists():
                break
            time.sleep(0.05)
        return r, opened.read_text() if opened.exists() else None

    def test_rescue_opens_the_page_only_from_the_loader(self):
        self.serve_token()
        self.install(b"one")
        r, opened = self.rescue(0)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(opened, f"http://127.0.0.1:{self.port}/rescue\n")
        self.assertNotIn("menu instead", r.stdout)
        (self.tmp / "opened").unlink()
        # another user's program on the port, the service not running, no browser: the menu in the terminal
        for uid, active, browser in [(1000, True, "firefox.desktop"), (0, False, "firefox.desktop"), (0, True, "")]:
            with self.subTest(uid=uid, active=active, browser=browser):
                (self.state / "active" / DRL).unlink(missing_ok=True)
                if active:
                    (self.state / "active" / DRL).touch()
                r, opened = self.rescue(uid, browser)
                self.assertIsNone(opened)
                self.assertIn("The menu instead:", r.stdout)
                self.assertIn("1) Update DeckyReloaded", r.stdout)
                (self.tmp / "opened").unlink(missing_ok=True)
        self.assertIn("No web browser is installed", r.stdout)

    def test_rescue_skips_steamos_install_firefox(self):
        self.serve_token()
        self.install(b"one")
        url = f"http://127.0.0.1:{self.port}/rescue"
        # the default is a stub that opens Discover; Spotify is no browser
        for flatpaks, native, expected in [
            ((), "", None),
            ((("com.spotify.Client", False), ("com.vivaldi.Vivaldi", True)), "", f"flatpak run com.vivaldi.Vivaldi {url}\n"),
            ((("com.spotify.Client", False),), "chromium", f"chromium {url}\n"),
        ]:
            with self.subTest(flatpaks=flatpaks, native=native):
                (self.tmp / "opened").unlink(missing_ok=True)
                for app in (self.tmp / "share" / "applications").glob("*"):
                    app.unlink()
                r, opened = self.rescue(0, "org.mozilla.firefox.desktop", stub=True, flatpaks=flatpaks, native=native)
                self.assertEqual(opened, expected, r.stdout)
                self.assertEqual(expected is None, "No web browser is installed" in r.stdout, r.stdout)

    def test_the_menu_offers_the_kept_version(self):
        self.two_versions()
        r = self.run_script("menu")
        self.assertIn("5) Switch to version 1.0.0 (works offline)\n6) Cancel", r.stdout)
        self.assertIn("3) Remove DeckyReloaded (your plugins and settings are kept)\n", r.stdout)  # no Decky Loader here


if __name__ == "__main__":
    unittest.main()
