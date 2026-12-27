"""Full compatibility test: real plugins on the newest stable Decky Loader and on DeckyReloaded
(docs/design/full-compat-test.md).

Linux only, Python 3.14 with requirements.txt. Every run of a plugin gets its own sandbox: no network, no home folder,
no other mounts or processes. The plugins are other people's programs, never run them outside it.

    python full.py --out <folder> [--zips <folder>] [--part-b] [--jobs 8] [--only NAME]… [--limit N] [--every N [--start N]] [--redo]

full-plugins.json pins the plugins: release, address and SHA-256 (made by plugin_list.py). ZIPs are kept in --zips and
downloaded when missing. Results are kept per plugin in --out, so an interrupted run continues where it stopped; a
result of other loaders, another test or another ZIP is not used again. report.json has the verdicts. Differences listed
in known-differences.json do not fail the test, any other one does. A plugin whose ZIP is no longer published is counted
and left out.
Run as root (sudo -E) only on a disposable machine: root plugins then really run as root.
"""

import argparse
import hashlib
import json
import os
import platform
import pwd
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO / "scripts"))  # not there with python -I
import decky_release  # noqa: E402

CORE = REPO / "target/x86_64-unknown-linux-musl/release/drl-core"
TIMEOUT = 300
LIST = HERE / "full-plugins.json"
KNOWN = {name: entry["fields"] for entry in json.loads((HERE / "known-differences.json").read_text(encoding="utf-8"))
         for name in entry["plugins"]}
# Seconds a plugin gets after each start. A difference counts only when every repeat shows it; the repeats wait longer,
# because DeckyReloaded starts plugins faster and something a plugin does after 5 s is then seen on one side only.
SETTLE = (5, 8, 12)
# After Decky killed a plugin in the middle of `_unload`, these differ because DeckyReloaded let it finish.
AFTER_KILL = {"errors", "failed", "plugin_log_errors", "files", "home_files", "after_stop", "uninstalled"}

# Everything the loader needs is copied or bound under /media, then every place with the user's data is covered by an
# empty tmpfs. The inner user namespace maps the process back to the normal user, so it cannot undo the mounts.
SANDBOX = r"""
set -e
stage=$1; out=$2; venv=$3; shift 3
mount --make-rprivate /
mount -t tmpfs -o size=64m t /media
mkdir /media/stage /media/out /media/venv
mount --bind "$stage" /media/stage; mount -o remount,bind,ro /media/stage
mount --bind "$venv" /media/venv; mount -o remount,bind,ro /media/venv
mount --bind "$out" /media/out
for dir in /mnt /run /home /root /tmp /var/tmp /dev/shm; do
    if [ -d $dir ]; then mount -t tmpfs -o size=3g,mode=1777 t $dir; fi
done
mount -t proc proc /proc
ip link set lo up
mkdir "/home/$DRL_FULL_USER"
cd /tmp
exec "$@"
"""


def sandboxed(stage: Path, out: Path, venv: Path, command: list[str]) -> list[str]:
    root = os.geteuid() == 0
    outer = ["unshare", "--mount", "--pid", "--fork", "--net", "--uts", "--ipc", "--kill-child"]
    if not root:
        outer[1:1] = ["--user", "--map-root-user"]
        command = ["unshare", "--user", f"--map-user={os.getuid()}", f"--map-group={os.getgid()}", *command]
    return [*outer, "bash", "-c", SANDBOX, "sandbox", str(stage), str(out), str(venv), *command]


def prepare_stage(stage: Path) -> None:
    """The two loaders and the probe; compiled once, because the sandbox sees them read-only."""
    decky_release.source(stage / "decky")
    ours = stage / "drl/backend"
    shutil.copytree(REPO / "backend", ours, ignore=shutil.ignore_patterns("__pycache__", "*.log"))
    (ours / "decky_loader/static").mkdir(exist_ok=True)
    (ours / "build.json").write_text(json.dumps({"DECKY_VERSION": decky_release.release()["version"]}))
    shutil.copy(CORE, stage / "drl-core")
    (stage / "drl-core").chmod(0o755)
    # the probe imports run.py, which imports most of the others
    for script in (*HERE.glob("*.py"), REPO / "scripts/decky_release.py"):
        shutil.copy(script, stage)
    subprocess.run([sys.executable, "-m", "compileall", "-q", str(stage)], check=True)


def loaders_of(stage: Path) -> str:
    """Changes with the loaders and the test: a result of another state says nothing about these."""
    digest = hashlib.sha256()
    for path in sorted(p for p in stage.rglob("*") if p.is_file() and p.suffix != ".pyc"):
        digest.update(f"{path.relative_to(stage)} {hashlib.sha256(path.read_bytes()).hexdigest()}\n".encode())
    return digest.hexdigest()


def fetch(plugin: dict, zips: Path) -> None:
    """Puts the pinned ZIP into the cache unless it is there; any other content is refused."""
    path = zips / f"{plugin['sha256']}.zip"
    if not path.is_file():
        request = urllib.request.Request(plugin["url"], headers={"User-Agent": "full-compat-test"})
        with urllib.request.urlopen(request, timeout=120) as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != plugin["sha256"]:
            raise ValueError("the release changed: SHA-256 differs from full-plugins.json")
        part = path.with_suffix(f".{plugin['sha256'][:6]}.part")
        part.write_bytes(data)
        part.replace(path)
    plugin["zip"] = str(path)


def run_once(plugin: dict, loader: str, stage: Path, work: Path, logs: Path, settle: int) -> dict:
    python = "/media/venv/bin/python"
    # PyInstaller sets both in a released Decky, and some plugins delete them without asking
    command = ["env", "LD_LIBRARY_PATH=", "LD_LIBRARY_PATH_ORIG=", python, "/media/stage/decky/backend/main.py"]
    if loader == "drl":
        command = ["/media/stage/drl-core", "--", python, "/media/stage/drl/backend/drl_host.py"]
    with tempfile.TemporaryDirectory(dir=work) as tmp:
        out = Path(tmp)
        shutil.copy(plugin["zip"], out / "plugin.zip")
        probe = [python, "-I", "/media/stage/full_probe.py", "/media/out/plugin.zip", plugin["name"],
                 plugin["version"] or "0.0.0", "/media/out/result.json", "/media/out/loader.log", "--", *command]
        user = os.environ.get("SUDO_USER") or pwd.getpwuid(os.getuid()).pw_name
        env = {"PATH": "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin", "LANG": "C.UTF-8", "DRL_FULL_USER": user,
               "DRL_FULL_SETTLE": str(settle)}
        try:
            done = subprocess.run(sandboxed(stage, out, Path(sys.prefix), probe), env=env, timeout=TIMEOUT,
                                  stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            error = done.stdout.decode(errors="replace")[-3000:] if done.returncode else None
        except subprocess.TimeoutExpired:
            error = f"the run took over {TIMEOUT} s"
        if (out / "loader.log").is_file():
            shutil.copy(out / "loader.log", logs / f"{loader}.log")
        if error is None and (out / "result.json").is_file():
            return json.loads((out / "result.json").read_text(encoding="utf-8"))
        return {"probe_error": error or "no result"}


def differences(a, b, path: str = "") -> dict:
    """{path: [decky, drl]} for every place where two results differ."""
    if isinstance(a, dict) and isinstance(b, dict):
        out = {}
        for key in sorted(a.keys() | b.keys()):
            out |= differences(a.get(key), b.get(key), f"{path}.{key}" if path else key)
        return out
    if a == b:
        return {}
    if isinstance(a, list) and isinstance(b, list) and all(isinstance(x, str) for x in a + b):
        return {path: [sorted(set(a) - set(b)), sorted(set(b) - set(a))]}
    return {path: [a, b]}


def unintended(decky: dict, drl: dict) -> dict:
    """`differences` without those DeckyReloaded makes on purpose."""
    # A plugin that cannot be installed: Decky leaves its files behind and says nothing, DeckyReloaded removes them and
    # answers with an error.
    failed = drl.get("install", {}).get("error", {}).get("name") == "InstallError"
    empty = all(side.get("loaded", {}).get("plugins") == [] for side in (decky, drl))
    if failed and empty and not any(f.startswith("plugins/") for f in drl["files"]):
        return {}
    diff = differences(decky, drl)
    # What a plugin emits before Decky connects to it (up to 2 s) is lost there; "! ": the loader's own events.
    lost, extra = diff.get("events", ([], []))
    if extra and not lost and not any(e.startswith("! ") for e in extra):
        del diff["events"]
    # Decky reports a plugin disabled while it ran as enabled until the loader restarts.
    plugins = decky.get("disabled", {}).get("plugins")
    if "disabled.plugins" in diff and isinstance(plugins, list) and diff["disabled.plugins"][1] == [{**p, "disabled": True} for p in plugins]:
        del diff["disabled.plugins"]
    # A backend in Rust is a program of the plugin's main.py on Decky; DeckyReloaded runs it in the place of main.py.
    for key in ("loaded.programs", "reloaded.programs", "enabled.programs"):
        if diff.get(key) == [[f"backend-{platform.machine()}"], []]:
            del diff[key]
    # DeckyReloaded ends the programs a plugin leaves running.
    for key in ("uninstalled.programs", "after_stop"):
        if key in diff and not diff[key][1]:
            del diff[key]
    return diff


def in_every_run(diffs: list[dict]) -> dict:
    """What differs the same way in every run; of two lists of names only the names that do."""
    out = {}
    for key in diffs[-1]:
        sides = [diff.get(key) for diff in diffs]
        if None in sides:
            continue
        if all(isinstance(side, list) for pair in sides for side in pair):
            both = [[x for x in sides[-1][i] if all(x in pair[i] for pair in sides)] for i in (0, 1)]
            if both != [[], []]:
                out[key] = both
        else:
            out[key] = sides[-1]
    return out


def unknown(name: str, different: dict) -> list[str]:
    """The fields of a difference that known-differences.json does not have. A backend that DeckyReloaded alone cannot
    keep running is never known."""
    return [field for field, sides in different.items()
            if field not in KNOWN.get(name, []) or (field.endswith(".backend") and sides[1] == "dead")]


def verdict(decky: dict) -> str:
    if "probe_error" in decky:
        return "not testable"
    if "Could not download remote binaries" in decky.get("failed", []):  # the sandbox has no network
        return "needs the network to install"
    return "broken at source" if decky["loaded"]["backend"] == "dead" or not decky["loaded"]["plugins"] else "works"


def test_plugin(plugin: dict, stage: Path, work: Path, folder: Path, zips: Path, tested: str) -> dict:
    fetch(plugin, zips)
    folder.mkdir(parents=True, exist_ok=True)
    runs = []
    for settle in SETTLE:
        runs.append({loader: run_once(plugin, loader, stage, work, folder, settle) for loader in ("decky", "drl")})
        diffs = [unintended(run["decky"], run["drl"]) for run in runs]
        after_kill = {}
        for diff in diffs:
            if diff.get("killed") == [True, False]:  # Decky blocks a plugin at the end of its socket and then has to
                del diff["killed"]  # kill it in the middle of `_unload`; fixed in DeckyReloaded
                after_kill |= {k: diff.pop(k) for k in list(diff) if k.split(".")[0] in AFTER_KILL}
        if not diffs[-1]:
            break
    # Same on both in any run: the plugin itself is not repeatable there. Only what differs every time is ours.
    stable = in_every_run(diffs)
    varies = sorted({k for d in diffs for k in d} - stable.keys())
    result = {"name": plugin["name"], "version": plugin["version"], "tested": tested, "decky": verdict(runs[0]["decky"]),
              "killed_by_decky": all(r["decky"].get("killed") and not r["drl"].get("killed") for r in runs),
              "after_kill": after_kill, "different": stable, "varies": varies, "runs": runs}
    (folder / "result.json").write_text(json.dumps(result, indent=1, sort_keys=True), encoding="utf-8")
    return result


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--zips", type=Path, default=Path.home() / ".cache/drl-full-zips")
    ap.add_argument("--part-b", action="store_true", help="only root plugins and the official store")
    ap.add_argument("--jobs", type=int, default=8)
    ap.add_argument("--only", action="append", default=[], metavar="NAME")
    ap.add_argument("--limit", type=int)
    ap.add_argument("--every", type=int, default=1, metavar="N", help="a sample: every Nth plugin of the list")
    ap.add_argument("--start", type=int, default=0, metavar="N", help="with --every: leave out the first N plugins")
    ap.add_argument("--redo", action="store_true", help="run plugins that already have a result again")
    args = ap.parse_args()
    if not CORE.is_file():
        sys.exit(f"build {CORE} first (scripts/dev/README.md)")
    plugins = [p for p in json.loads(LIST.read_text(encoding="utf-8"))
               if (not args.only or p["name"] in args.only)
               and (not args.part_b or p["root"] or p["source"] == "official")][args.start:args.limit:args.every]
    args.out.mkdir(parents=True, exist_ok=True)
    args.zips.mkdir(parents=True, exist_ok=True)
    results = []
    with tempfile.TemporaryDirectory(prefix="drl-full-") as tmp, ThreadPoolExecutor(args.jobs) as pool:
        stage, work = Path(tmp, "stage"), Path(tmp, "work")
        stage.mkdir()
        work.mkdir()
        prepare_stage(stage)
        loaders = loaders_of(stage)
        todo = {}
        for p in plugins:
            folder = args.out / hashlib.sha256(p["name"].encode()).hexdigest()[:12]
            tested = f"{loaders} {p['sha256']}"
            kept = json.loads((folder / "result.json").read_text(encoding="utf-8")) if (folder / "result.json").is_file() else {}
            if kept.get("tested") == tested and not args.redo:
                results.append(kept)
            else:
                todo[pool.submit(test_plugin, p, stage, work, folder, args.zips, tested)] = p["name"]
        for n, future in enumerate(as_completed(todo), 1):
            try:
                result = future.result()
            except urllib.error.HTTPError as e:
                state = "no longer published" if e.code in (404, 410) else "not testable"
                result = {"name": todo[future], "decky": state, "different": {}, "varies": [], "error": str(e)}
            except Exception as e:  # one unreadable plugin must not end an hour of work
                result = {"name": todo[future], "decky": "not testable", "different": {"test": str(e)}, "varies": []}
            results.append(result)
            new = unknown(result["name"], result["different"])
            mark = result["decky"]
            if result["different"]:
                mark = "DIFFERENT " + ", ".join(new) if new else "known difference"
            print(f"[{n}/{len(todo)}] {result['name']}: {mark}", flush=True)
    report = sorted(({k: v for k, v in r.items() if k != "runs"} for r in results), key=lambda r: r["name"])
    (args.out / "report.json").write_text(json.dumps(report, indent=1, ensure_ascii=False), encoding="utf-8")
    different = [r["name"] for r in report if unknown(r["name"], r["different"])]
    known = [r["name"] for r in report if r["different"] and r["name"] not in different]
    for state in ("works", "needs the network to install", "broken at source", "no longer published", "not testable"):
        print(f"{state}: {sum(r['decky'] == state for r in report)}")
    print(f"killed by Decky on stop, not by DeckyReloaded: {sum(r.get('killed_by_decky', False) for r in report)}")
    print(f"known differences: {len(known)}" + "".join(f", {name}" for name in known))
    print(decky_release.describe())
    untested = [r["name"] for r in report if r["decky"] == "not testable"]
    compared = sum(r["decky"] not in ("not testable", "no longer published") for r in report)
    if different:
        print(f"DIFFERENT: {len(different)}: {', '.join(different)}")
    elif untested or not compared:
        print(f"NOT TESTED: {len(untested)}: {', '.join(untested)}" if untested else "NOT TESTED: no plugin was compared")
    else:
        print(f"IDENTICAL ({compared} plugins)")
    return bool(different or untested or not compared)


if __name__ == "__main__":
    sys.exit(main())
