"""Differential test: a plugin's backend in Python and its port to Rust get the same steps in the same sandbox, and must
answer, send events, write files and run programs alike (docs/design/rust-plugins.md).

    python diff.py <case.json> --python <plugin folder> --rust <backend binary> [--out report.json] [--keep]

Linux only, Python 3.14, as a normal user. A case (paths are relative to the case file):

    {"name": "DeckyLS", "root": false,
     "home": "fixture/home",                 copied to the sandbox: the user's home, with homebrew/ in it
     "mounts": {"/sys/class/net": "fixture/net", "/dev/port": "fixture/port"},   copies bound over these paths
     "programs": {"nmcli": {"stdout": "…", "code": 0}},   stand-ins on PATH; each logs its arguments
     "env": {"LANG": "C"},
     "ignore": ["\\\\d+\\\\.\\\\d+ s"],             parts of any text (and of file names) left out of the comparison
     "ignore_keys": ["checked_at"],          values of these keys, at any depth, left out (a time, a counter)
     "steps": [{"call": "add", "args": [1, 2]}, {"parallel": [{"call": "a"}, {"call": "b"}]},
               {"lifecycle": "unload"}, {"lifecycle": "uninstall"}, {"sleep": 0.2}]}

The backend starts (migration, then main) before the first step and stops after the last. Each side runs in the same
sandbox path, one after the other, so paths need no rewriting. With mounts, a user and mount namespace binds the copies
(no code for tests in the backend), and the backend still runs as the user; "root": true leaves it root in there.
Compared: each step's answers, all events in order, every file in the sandbox (bytes, mode), every program run.
"""

import argparse
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "scripts"))  # not there with python -I
import decky_release  # noqa: E402

SIDE = HERE / "diff_side.py"
SANDBOX = Path(tempfile.gettempdir()) / f"drl-diff-{os.getuid()}"


def fake_program(path: Path, spec: dict) -> None:
    """A stand-in for a system program: logs its arguments (one JSON list a line), answers as the case says."""
    path.write_text(
        "#!/usr/bin/env python3\n"
        "import json, os, sys\n"
        "with open(os.environ['DRL_DIFF_PROGRAMS'], 'a') as f:\n"
        "    f.write(json.dumps([os.path.basename(sys.argv[0])] + sys.argv[1:]) + '\\n')\n"
        f"sys.stdout.write({spec.get('stdout', '')!r})\n"
        f"sys.stderr.write({spec.get('stderr', '')!r})\n"
        f"sys.exit({int(spec.get('code', 0))})\n")
    path.chmod(0o755)


def prepare(case: dict, base: Path) -> dict:
    """A fresh sandbox at SANDBOX; returns the environment of the backend."""
    shutil.rmtree(SANDBOX, ignore_errors=True)
    home, mounts, bin_dir = SANDBOX / "home", SANDBOX / "mounts", SANDBOX / "bin"
    if case.get("home"):
        shutil.copytree(base / case["home"], home, symlinks=True)
    home.mkdir(parents=True, exist_ok=True)
    mounts.mkdir()
    for i, source in enumerate(case.get("mounts", {}).values()):
        (shutil.copytree if (base / source).is_dir() else shutil.copy2)(base / source, mounts / str(i))
    bin_dir.mkdir()
    for name, spec in case.get("programs", {}).items():
        fake_program(bin_dir / name, spec)
    name = case["name"]
    brew = home / "homebrew"
    env = {"PATH": f"{bin_dir}:/usr/bin:/bin", "HOME": str(home), "LANG": "C.UTF-8",
           "DECKY_PLUGIN_NAME": name, "DECKY_HOME": str(brew), "DECKY_USER_HOME": str(home),
           "DECKY_PLUGIN_SETTINGS_DIR": str(brew / "settings" / name), "DECKY_PLUGIN_RUNTIME_DIR": str(brew / "data" / name),
           "DECKY_PLUGIN_LOG_DIR": str(brew / "logs" / name), "DECKY_PLUGIN_DIR": str(SANDBOX / "plugin"),
           "DECKY_USER": os.environ.get("USER", ""), "DECKY_VERSION": decky_release.release()["version"],
           "DRL_DIFF_PROGRAMS": str(SANDBOX / "programs.log")}
    for d in ("DECKY_PLUGIN_SETTINGS_DIR", "DECKY_PLUGIN_RUNTIME_DIR", "DECKY_PLUGIN_LOG_DIR"):
        Path(env[d]).mkdir(parents=True, exist_ok=True)
    env.update(case.get("env", {}))
    return env


def command(case: dict, argv: list[str]) -> list[str]:
    """argv, inside a namespace with the case's mounts when it has any."""
    mounts = list(case.get("mounts", {}))
    if not mounts and not case.get("root"):
        return argv
    binds = "; ".join(f"mount --bind {shlex.quote(str(SANDBOX / 'mounts' / str(i)))} {shlex.quote(target)}"
                      for i, target in enumerate(mounts))
    run = shlex.join(argv)
    if not case.get("root"):  # back to the user: only root in the namespace may mount
        run = f"exec unshare --user --map-user={os.getuid()} --map-group={os.getgid()} {run}"
    return ["unshare", "--user", "--map-root-user", "--mount", "bash", "-c", f"set -e; {binds or 'true'}; {run}"]


def snapshot() -> dict:
    """Every file of the sandbox but the backend's own logs, the program log and drl-plugin's lock (every Rust
    backend has it, in its runtime folder): bytes and mode."""
    out = {}
    for path in sorted(SANDBOX.rglob("*")):
        rel = str(path.relative_to(SANDBOX))
        if (rel.split("/")[0] in ("plugin", "bin", "programs.log") or "/homebrew/logs/" in f"/{rel}"
                or path.name == ".drl-backend.lock"):
            continue
        st = path.lstat()
        if path.is_symlink():
            out[rel] = {"link": os.readlink(path)}
        elif path.is_file():
            data = path.read_bytes()
            entry = {"sha256": hashlib.sha256(data).hexdigest(), "mode": oct(st.st_mode & 0o7777)}
            if len(data) <= 4096:
                entry["text"] = data.decode(errors="replace")
            out[rel] = entry
        elif path.is_dir():
            out[rel] = {"dir": oct(st.st_mode & 0o7777)}
    return out


def run_side(case: dict, base: Path, side: str, target: Path, timeout: float) -> dict:
    env = prepare(case, base)
    plugin = SANDBOX / "plugin"
    if side == "python":
        shutil.copytree(target, plugin, ignore=shutil.ignore_patterns("node_modules", ".git", "__pycache__"))
        argv = [sys.executable, "-I", str(SIDE), "python", str(plugin)]
    else:
        plugin.mkdir()
        shutil.copy2(target, plugin / "backend")
        argv = [sys.executable, "-I", str(SIDE), "rust", str(plugin / "backend")]
    steps = SANDBOX / "steps.json"
    steps.write_text(json.dumps(case["steps"]))
    answers = SANDBOX / "answers.json"
    done = subprocess.run(command(case, argv + [str(steps), str(answers)]), env=env, timeout=timeout,
                          capture_output=True, text=True)
    steps.unlink()
    if done.returncode != 0 or not answers.exists():
        raise RuntimeError(f"{side} side failed ({done.returncode}):\n{done.stderr[-3000:]}")
    result = json.loads(answers.read_text())
    answers.unlink()
    log = SANDBOX / "programs.log"
    result["programs"] = [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []
    result["files"] = snapshot()
    result["stderr"] = done.stderr[-2000:]
    return result


def scrub(value, patterns: list[re.Pattern], keys: frozenset = frozenset()):
    if isinstance(value, dict):
        return {k: "<ignored>" if k in keys else scrub(v, patterns, keys) for k, v in value.items()}
    if isinstance(value, list):
        return [scrub(v, patterns, keys) for v in value]
    if isinstance(value, str):
        for p in patterns:
            value = p.sub("<ignored>", value)
    return value


def compare(case: dict, python: dict, rust: dict) -> list[dict]:
    patterns = [re.compile(p) for p in case.get("ignore", [])]
    keys = frozenset(case.get("ignore_keys", []))
    py, rs = scrub(python, patterns, keys), scrub(rust, patterns, keys)
    diffs = []
    for i, (a, b) in enumerate(zip(py["answers"], rs["answers"])):
        if a != b:
            diffs.append({"where": f"step {i + 1}: {json.dumps(case['steps'][i])[:120]}", "python": a, "rust": b})
    for key in ("events", "programs"):
        if py[key] != rs[key]:
            diffs.append({"where": key, "python": py[key], "rust": rs[key]})
    for side in (py, rs):  # a file named after the time or a random token (a .corrupt-* copy)
        side["files"] = {scrub(path, patterns): entry for path, entry in side["files"].items()}
    for path in sorted(set(py["files"]) | set(rs["files"])):
        a, b = py["files"].get(path), rs["files"].get(path)
        if a != b:
            diffs.append({"where": f"file {path}", "python": a, "rust": b})
    return diffs


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("case", type=Path)
    ap.add_argument("--python", type=Path, required=True, help="the plugin's folder at its last Python version")
    ap.add_argument("--rust", type=Path, required=True, help="its backend binary for this machine")
    ap.add_argument("--out", type=Path)
    ap.add_argument("--timeout", type=float, default=120)
    ap.add_argument("--keep", action="store_true", help="keep the Rust side's sandbox")
    args = ap.parse_args()
    case = json.loads(args.case.read_text())
    base = args.case.resolve().parent
    python = run_side(case, base, "python", args.python.resolve(), args.timeout)
    rust = run_side(case, base, "rust", args.rust.resolve(), args.timeout)
    if not args.keep:
        shutil.rmtree(SANDBOX, ignore_errors=True)
    diffs = compare(case, python, rust)
    report = {"case": case["name"], "identical": not diffs, "differences": diffs,
              "stderr": {"python": python["stderr"], "rust": rust["stderr"]}}
    text = json.dumps(report, indent=2, ensure_ascii=False) + "\n"
    if args.out:
        args.out.write_text(text, encoding="utf-8")
    for d in diffs:
        print(f"{d['where']}\n  python: {json.dumps(d['python'], ensure_ascii=False)[:400]}\n"
              f"  rust:   {json.dumps(d['rust'], ensure_ascii=False)[:400]}", file=sys.stderr)
    print("IDENTICAL" if not diffs else f"DIFFERENT: {len(diffs)}", file=sys.stderr)
    return 0 if not diffs else 1


if __name__ == "__main__":
    sys.exit(main())
