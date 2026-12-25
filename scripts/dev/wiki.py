"""Build the GitHub wiki from docs/: python scripts/dev/wiki.py OUT_DIR

OUT_DIR is a clone of the wiki (https://github.com/DeckyReloaded/decky-reloaded.wiki.git). Pages of their own are in
docs/wiki/; the others are copies of documents in docs/, so each text is written once. Links between them become wiki
links, every other relative link a link to the file on GitHub. Ends with ALL OK or FAIL.
"""

import re
import sys
from pathlib import Path

DOCS = Path(__file__).resolve().parents[2] / "docs"
BLOB = "https://github.com/DeckyReloaded/decky-reloaded/blob/main/"
PAGES = {  # document in docs/ -> wiki page
    "troubleshooting.md": "Troubleshooting",
    "for-plugin-authors.md": "For-plugin-authors",
    "plugins/rust.md": "Plugins-in-Rust",
    "releases.md": "Release-channels",
    "source-format.md": "Plugin-list-format",
}
LINK = re.compile(r"\]\(([^)\s]+)\)")


def relink(text, source):
    def fix(m):
        target = m.group(1)
        if re.match(r"[a-z]+:|#", target):
            return m.group(0)
        path, _, anchor = target.partition("#")
        rel = (DOCS / source).parent.joinpath(path).resolve()
        if not rel.exists():
            sys.exit(f"FAIL: docs/{source} links to {target}, which does not exist")
        try:
            key = rel.relative_to(DOCS).as_posix()
        except ValueError:
            key = None
        page = Path(key).stem if key and key.startswith("wiki/") else PAGES.get(key)
        if page:
            return f"]({page}{'#' + anchor if anchor else ''})"
        repo_path = rel.relative_to(DOCS.parent).as_posix()
        return f"]({BLOB}{repo_path}{'#' + anchor if anchor else ''})"

    return LINK.sub(fix, text)


def main(out):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    pages = {p.name: relink(p.read_text(encoding="utf-8"), f"wiki/{p.name}") for p in (DOCS / "wiki").glob("*.md")}
    for doc, page in PAGES.items():
        pages[page + ".md"] = relink((DOCS / doc).read_text(encoding="utf-8"), doc)
    known = {Path(n).stem for n in pages}
    bad = []
    for name, text in pages.items():
        (out / name).write_text(text, encoding="utf-8", newline="\n")
        for target in LINK.findall(text):
            page = target.partition("#")[0]
            if page and not re.match(r"[a-z]+:", page) and page not in known:
                bad.append(f"{name}: {target}")
    print("\n".join(bad) or f"{len(pages)} pages")
    print("FAIL: links to missing pages" if bad else "ALL OK")
    return 1 if bad else 0


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1]))
