#!/usr/bin/env python3
"""Fails when a link in the docs, the READMEs or the site leads to nothing in this repository. Standard library only.

    python3 site/build.py && scripts/check-links.py

It checks files and headings: relative links, links to this repository on GitHub, and links to the site. What is on
other sites is not asked for: they are down, or refuse robots, without anything here being wrong. Nor are the films,
which are on the server and not here (site/README.md), nor releases, which GitHub has.
"""

import re
import subprocess
import sys
import unicodedata
from functools import cache
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "site" / "dist"
REPOSITORY = "https://github.com/Cluxnei/feedme/"
SITE = "https://feedme.cluxnei.dev/"


def without_code(text):
    """Links are not links in code. Lines stay, so that they can be counted."""
    text = re.sub(r"^( *)(```+|~~~+).*?^\1\2 *$", lambda m: "\n" * m[0].count("\n"), text, flags=re.M | re.S)
    return re.sub(r"(`+)(?!`).+?(?<!`)\1(?!`)", "", text)


def slug(heading):
    """The anchor that GitHub gives to a heading."""
    heading = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", heading).replace("`", "")
    heading = re.sub(r"<[^>]+>|\*+", "", heading).strip().lower()
    kept = (c for c in heading if c in " -_" or unicodedata.category(c)[0] in "LN" or unicodedata.category(c) == "Mn")
    return "".join(kept).replace(" ", "-")


class Page(HTMLParser):
    def __init__(self, text):
        super().__init__()
        self.ids, self.links = set(), []
        self.feed(text)

    def handle_starttag(self, tag, attributes):
        for name, value in attributes:
            if name in ("id", "name") and value:
                self.ids.add(value)
            elif name in ("href", "src", "poster") and value:
                self.links.append((self.getpos()[0], value))
            elif name == "srcset" and value:
                self.links += [(self.getpos()[0], part.split()[0]) for part in value.split(",")]


@cache
def anchors(path):
    text = path.read_text()
    if path.suffix != ".md":
        return Page(text).ids
    found, seen = set(Page(text).ids), {}
    text = re.sub(r"^( *)(```+|~~~+).*?^\1\2 *$", "", text, flags=re.M | re.S)
    for heading in re.findall(r"^#{1,6} +(.+?) *#*$", text, re.M):
        name = slug(heading)
        count = seen[name] = seen.get(name, -1) + 1
        found.add(f"{name}-{count}" if count else name)
    return found


def links(path):
    text = path.read_text()
    if path.suffix != ".md":
        return Page(text).links
    text = without_code(text)
    found = [(text.count("\n", 0, m.start()) + 1, m[1]) for m in re.finditer(r"\]\(<?([^)\s>]+)>?(?: +\"[^\"]*\")?\)", text)]
    found += [(text.count("\n", 0, m.start()) + 1, m[1]) for m in re.finditer(r"^\[[^\]]+\]: +(\S+)", text, re.M)]
    return found + Page(text).links


def target(path, link, tracked):
    """The file that a link is to, or None if it is not for us to say, or the reason why it is broken."""
    if link.startswith(REPOSITORY):
        rest = urlsplit(link).path.removeprefix(urlsplit(REPOSITORY).path)
        if not (match := re.match(r"(?:blob|tree|raw)/main/(.*)", rest)):
            return None
        file = ROOT / unquote(match[1])
    elif link.startswith(SITE) or (link.startswith("/") and path.is_relative_to(DIST)):
        file = DIST / unquote(urlsplit(link).path.lstrip("/"))
    elif urlsplit(link).scheme or link.startswith("//"):
        return None
    elif not urlsplit(link).path:
        return path
    else:
        file = path.parent / unquote(urlsplit(link).path)
    file = file.resolve()
    if file.is_relative_to(DIST):
        if file.is_relative_to(DIST / "media"):
            return None
        file = file / "index.html" if file.is_dir() else file
        return file if file.is_file() else "is not in the site"
    if file in tracked or any(file in other.parents for other in tracked):
        return file
    return "is not in the repository"


def main():
    if not (DIST / "index.html").is_file():
        sys.exit("build the site first: python3 site/build.py")
    names = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, check=True, capture_output=True, text=True).stdout
    tracked = {ROOT / name for name in names.split("\0") if name}
    pages = sorted(file for file in tracked if file.suffix == ".md" and file.exists()) + sorted(DIST.rglob("*.html"))
    for home in ("", "pt-br", "es"):
        if DIST / home / "index.html" not in pages:
            sys.exit(f"the site has no /{home}")
    broken = checked = 0
    for path in pages:
        for line, link in links(path):
            file = target(path, link, tracked)
            if file is None:
                continue
            checked += 1
            problem = file if isinstance(file, str) else None
            fragment = unquote(urlsplit(link).fragment)
            if not problem and fragment and file.suffix in (".md", ".html") and fragment not in anchors(file):
                problem = f"has no #{fragment}"
            if problem:
                broken += 1
                print(f"{path.relative_to(ROOT)}:{line}: {link} {problem}", file=sys.stderr)
    print(f"{checked} links in {len(pages)} pages, {broken} broken")
    # Fewer means that this script no longer finds them.
    sys.exit(1 if broken or checked < 200 else 0)


if __name__ == "__main__":
    main()
