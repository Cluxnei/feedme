#!/usr/bin/env python3
"""Builds the landing page into site/dist. Standard library only.

    python3 site/build.py            # then: python3 -m http.server -d site/dist
    python3 site/build.py --check    # also fails if a page is over its budget

The text is in en.html and pt-br.html, one page each, and the parts of the product they show are in
captured/, written by capture.py.
"""

import gzip
import json
import re
import shutil
import sys
from html import escape
from pathlib import Path

# Where the site is served from. Canonical links, hreflang, Open Graph and the sitemap follow it.
BASE_URL = "https://cluxnei.github.io/feedme/"

PAGES = {
    "en": {
        "path": "",
        "locale": "en_US",
        "title": "feedme: a self-hosted, agent-first board and wiki",
        "description": "Your coding agents keep the board and the wiki through MCP or a CLI. You follow live "
        "and comment. Open source: one binary and one SQLite file on your own server.",
        "image_alt": "feedme. Agents run the workspace. You follow along.",
    },
    "pt-br": {
        "path": "pt-br/",
        "locale": "pt_BR",
        "title": "feedme: board e wiki para agentes, no seu servidor",
        "description": "Seus agentes de código mantêm o board e a wiki por MCP ou CLI. Você acompanha ao vivo "
        "e comenta. Código aberto: um binário e um arquivo SQLite no seu servidor.",
        "image_alt": "feedme. Agents run the workspace. You follow along.",
    },
}

HERE = Path(__file__).resolve().parent
BRAND = HERE.parent / "assets/brand"
DIST = HERE / "dist"
STEPS = 4
FEED_LENGTH = 7
PAGE_BUDGET = 30 * 1024  # HTML, CSS, JS and font of one page, gzipped
JS_BUDGET = 3 * 1024


def head(lang):
    page = PAGES[lang]
    url = BASE_URL + page["path"]
    title, description, alt = (escape(page[key]) for key in ("title", "description", "image_alt"))
    links = [f'<link rel="canonical" href="{url}">']
    links += [f'<link rel="alternate" hreflang="{code}" href="{href}">' for code, href in alternates()]
    other = next(p["locale"] for code, p in PAGES.items() if code != lang)
    return "\n".join(
        [
            f"<title>{title}</title>",
            f'<meta name="description" content="{description}">',
            *links,
            '<meta property="og:type" content="website">',
            '<meta property="og:site_name" content="feedme">',
            f'<meta property="og:url" content="{url}">',
            f'<meta property="og:title" content="{title}">',
            f'<meta property="og:description" content="{description}">',
            f'<meta property="og:locale" content="{page["locale"]}">',
            f'<meta property="og:locale:alternate" content="{other}">',
            f'<meta property="og:image" content="{BASE_URL}social-preview.png">',
            '<meta property="og:image:width" content="1280">',
            '<meta property="og:image:height" content="640">',
            f'<meta property="og:image:alt" content="{alt}">',
            '<meta name="twitter:card" content="summary_large_image">',
        ]
    )


def alternates():
    codes = {"en": "en", "pt-br": "pt-BR"}
    found = [(codes[lang], BASE_URL + page["path"]) for lang, page in PAGES.items()]
    return [*found, ("x-default", BASE_URL)]


def terminal(lang, step):
    lines = []
    for ran in json.loads((HERE / f"captured/{lang}/step-{step}.json").read_text()):
        lines.append(f"<b>$ {escape(ran['command'], quote=False)}</b>")
        lines.append(escape(ran["output"].rstrip(), quote=False))
    return "\n".join(lines)


def step_parts(lang, step):
    """The board, with the card that the story follows marked, so that it can be seen moving."""
    board = captured(lang, f"step-{step}-board")
    key = re.search(r"[A-Z]+-\d+", json.loads((HERE / f"captured/{lang}/step-3.json").read_text())[0]["command"])[0]
    before, after = board.split(f'<span class="key">{key}</span>')
    start = before.rindex("<article")
    board = f"{before[:start]}<article data-followed{before[start + 8 :]}<span class=\"key\">{key}</span>{after}"
    return {
        f"board-{step}": board,
        f"comments-{step}": captured(lang, f"step-{step}-comments"),
        f"terminal-{step}": terminal(lang, step),
    }


def captured(lang, name):
    """Markup from the app. Its links lead nowhere here, so they only look like links."""
    html = (HERE / f"captured/{lang}/{name}.html").read_text()
    html = html.replace('<a class="card-title"', '<span class="card-title"')
    return re.sub(r"<a(?=[ >])", '<span class="link"', html).replace("</a>", "</span>")


def feed(lang):
    items = captured(lang, "activity")
    kept = re.findall(r'<li class="activity".*?</li>', items, re.S)[:FEED_LENGTH]
    return f'<ol class="activity-list">{"".join(kept)}</ol>'


def css():
    # The product's own styles, only for what is inside .app.
    app = (HERE / "captured/app.css").read_text()
    sheet = (HERE / "style.css").read_text() + "\n.app {\n" + app + "\n}\n"
    sheet = re.sub(r"/\*.*?\*/", "", sheet, flags=re.S)
    return re.sub(r"\s*\n\s*", "\n", sheet).strip()


def render(lang, styles):
    page = PAGES[lang]
    parts = {
        "head": head(lang),
        "css": styles.replace("{{root}}", "../" * page["path"].count("/")),
        "root": "../" * page["path"].count("/"),
        "feed": feed(lang),
    }
    for step in range(1, STEPS + 1):
        parts |= step_parts(lang, step)
    html = (HERE / f"{lang}.html").read_text()
    html = re.sub(r"<!--.*?-->\n?", "", html, flags=re.S)
    html = re.sub(r"\{\{([\w-]+)\}\}", lambda found: parts[found[1]], html)
    flags = lambda pre: re.sub(r"(?<=\s)--?\w[\w-]*", r'<span class="flag">\g<0></span>', pre[0])
    html = re.sub(r"<pre.*?</pre>", flags, html, flags=re.S)
    return html


def size(data):
    return len(gzip.compress(data, 9))


def main():
    shutil.rmtree(DIST, ignore_errors=True)
    DIST.mkdir()
    styles = css()
    script = (HERE / "replay.js").read_bytes()
    font = (HERE / "fonts/heading.woff2").read_bytes()
    (DIST / "replay.js").write_bytes(script)
    (DIST / "heading.woff2").write_bytes(font)
    shutil.copy(HERE / "fonts/OFL.txt", DIST / "heading-OFL.txt")
    for name in ("favicon.svg", "social-preview.png", "lockup-light.svg", "lockup-dark.svg"):
        shutil.copy(BRAND / name, DIST / name)

    over = size(script) > JS_BUDGET
    for lang, page in PAGES.items():
        folder = DIST / page["path"]
        folder.mkdir(exist_ok=True)
        html = render(lang, styles).encode()
        (folder / "index.html").write_bytes(html)
        for image in (HERE / "captured" / lang).glob("*.webp"):
            shutil.copy(image, folder / image.name)
        total = size(html) + size(script) + len(font)
        over |= total > PAGE_BUDGET
        print(f"/{page['path']}: {total} bytes gzipped, of {PAGE_BUDGET} (script {size(script)}, font {len(font)})")

    urls = []
    for page in PAGES.values():
        links = "".join(f'<xhtml:link rel="alternate" hreflang="{c}" href="{h}"/>' for c, h in alternates())
        urls.append(f"<url><loc>{BASE_URL}{page['path']}</loc>{links}</url>")
    (DIST / "sitemap.xml").write_text(
        '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" '
        'xmlns:xhtml="http://www.w3.org/1999/xhtml">\n' + "\n".join(urls) + "\n</urlset>\n"
    )
    (DIST / "robots.txt").write_text(f"User-agent: *\nAllow: /\n\nSitemap: {BASE_URL}sitemap.xml\n")
    if over and "--check" in sys.argv:
        sys.exit("over budget")


if __name__ == "__main__":
    main()
