"""Translations of the panel: what each language still needs, and putting translations back.

  python scripts/dev/i18n.py todo OUT_DIR [BASE_REF]   one <lang>.todo.json per language: keys missing there or whose
                                                     English changed since the git ref BASE_REF (default: the
                                                     newest stable Decky Loader's texts)
  python scripts/dev/i18n.py merge IN_DIR             reads <lang>.json (flat {"a.b.c": text}) and writes it into the
                                                     locale; a plural key replaces ALL forms of its group, so give
                                                     every form the language uses

After a full pass, pass that commit as BASE_REF next time (last full pass: the commit that added this script).

Plural keys follow i18next: `name_one`, `name_other`, plus `_zero`/`_two`/`_few`/`_many` where the language has them
(checked by frontend/tests/locales.test.ts).
"""

import json
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import decky_release  # noqa: E402

LOCALES = Path(__file__).resolve().parents[2] / "backend/decky_loader/locales"
PLURAL = ("_zero", "_one", "_two", "_few", "_many", "_other")


def flat(d, p=""):
    out = {}
    for k, v in d.items():
        if isinstance(v, dict):
            out.update(flat(v, p + k + "."))
        else:
            out[p + k] = v
    return out


def plural_base(key):
    return next((key[: -len(s)] for s in PLURAL if key.endswith(s)), None)


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def save(path, data):
    path.write_text(json.dumps(data, indent=4, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")


def todo(out_dir, base_ref):
    out_dir = Path(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    en = flat(load(LOCALES / "en-US.json"))
    pl = flat(load(LOCALES / "pl-PL.json"))
    if base_ref:
        old = flat(json.loads(subprocess.run(
            ["git", "show", f"{base_ref}:backend/decky_loader/locales/en-US.json"],
            cwd=LOCALES, capture_output=True, text=True, encoding="utf-8", check=True,
        ).stdout))
    else:
        with tempfile.TemporaryDirectory() as tmp:
            decky_release.source(Path(tmp))
            old = flat(load(Path(tmp, "backend/decky_loader/locales/en-US.json")))
    for path in sorted(LOCALES.glob("*.json")):
        lang = path.stem
        if lang in ("en-US", "pl-PL"):
            continue
        have = {k: v for k, v in flat(load(path)).items() if v}  # Decky's files hold some empty texts
        keys, groups = {}, set()
        for k, text in en.items():
            base = plural_base(k)
            if base:
                if base in groups:
                    continue
                forms = {s: en[base + s] for s in PLURAL if base + s in en}
                stale = any(old.get(base + s) != t for s, t in forms.items())
                missing = not any(base + s in have for s in PLURAL)
                if stale or missing:
                    groups.add(base)
                    keys[base + "_*"] = {
                        "en": forms,
                        "pl": {s: pl[base + s] for s in PLURAL if base + s in pl},
                        "now": {s: have[base + s] for s in PLURAL if base + s in have},
                    }
                continue
            if k not in have or old.get(k) != text:
                keys[k] = {"en": text, "pl": pl.get(k), "now": have.get(k)}
        save(out_dir / f"{lang}.todo.json", keys)
        print(lang, len(keys))


def merge(in_dir):
    for path in sorted(Path(in_dir).glob("*.json")):
        if path.name.endswith(".todo.json"):
            continue
        target = LOCALES / path.name
        data = load(target)
        new = load(path)
        bases = {plural_base(k) for k in new if plural_base(k)}

        # drop every old plural form of a group that is being replaced, so no stale form survives
        for full in bases:
            *parents, leaf = full.split(".")
            node = data
            for p in parents:
                node = node.get(p, {})
            for s in PLURAL:
                node.pop(leaf + s, None)
        for full, text in new.items():
            *parents, leaf = full.split(".")
            node = data
            for p in parents:
                node = node.setdefault(p, {})
            node[leaf] = text
        save(target, data)
        print(path.stem, len(new))


if __name__ == "__main__":
    if len(sys.argv) >= 3 and sys.argv[1] == "todo":
        todo(sys.argv[2], sys.argv[3] if len(sys.argv) > 3 else None)
    elif len(sys.argv) == 3 and sys.argv[1] == "merge":
        merge(sys.argv[2])
    else:
        sys.exit(__doc__)
