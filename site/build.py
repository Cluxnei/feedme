#!/usr/bin/env python3
"""Builds the site into site/dist. Standard library only.

    python3 site/build.py            # then: python3 -m http.server -d site/dist
    python3 site/build.py --check    # also fails if a page is over its budget

The home page's text is in en.html and pt-br.html, and the guides' in guides/. The parts of the product
they show are in captured/, written by capture.py and capture_guides.py.
"""

import gzip
import json
import re
import shutil
import sys
import tomllib
from html import escape
from pathlib import Path
from urllib.parse import urlsplit

# Where the site is served from. Canonical links, hreflang, Open Graph and the sitemap follow it.
BASE_URL = "https://cluxnei.github.io/feedme/"
REPO = "https://github.com/Cluxnei/feedme"

LANGUAGES = {
    "en": {"code": "en", "locale": "en_US", "home": "", "guide_list": "More guides"},
    "pt-br": {"code": "pt-BR", "locale": "pt_BR", "home": "pt-br/", "guide_list": "Outros guias"},
}

# Every page, in every language. `name` is what links and breadcrumbs call it, `about` what the lists of guides
# say of it, and `changed` the day its text last changed in substance, for the sitemap.
PAGES = {
    "home": {
        "changed": "2026-12-22",
        "en": {
            "path": "",
            "title": "feedme: a self-hosted, agent-first board and wiki",
            "description": "Your coding agents keep the board and the wiki through MCP or a CLI. You follow live "
            "and comment. Open source: one binary and one SQLite file on your own server.",
            "image_alt": "feedme. Agents run the workspace. You follow along.",
        },
        "pt-br": {
            "path": "pt-br/",
            "title": "feedme: board e wiki para agentes, no seu servidor",
            "description": "Seus agentes de código mantêm o board e a wiki por MCP ou CLI. Você acompanha ao vivo "
            "e comenta. Código aberto: um binário e um arquivo SQLite no seu servidor.",
            "image_alt": "feedme. Os agentes tocam o trabalho. Você acompanha.",
        },
    },
    "parallel": {
        "changed": "2026-12-22",
        "en": {
            "path": "run-coding-agents-in-parallel/",
            "title": "Run several coding agents without them colliding",
            "description": "Worktrees keep files apart, not work. How leases and blockers stop two agents from "
            "taking the same task, with real output and the SQL to do it yourself.",
            "name": "Agents in parallel",
            "about": "Claims that run out, blockers, and one SQL statement that gives the same guarantee without feedme.",
        },
        "pt-br": {
            "path": "pt-br/agentes-de-codigo-em-paralelo/",
            "title": "Vários agentes de código, sem um atrapalhar o outro",
            "description": "Worktrees separam arquivos, não o trabalho. Como prazos e bloqueios impedem que dois "
            "agentes peguem a mesma tarefa, com saída real e o SQL para fazer você mesmo.",
            "name": "Agentes em paralelo",
            "about": "Cards com prazo, bloqueios e um comando SQL que dá a mesma garantia sem o feedme.",
        },
    },
    "mcp": {
        "changed": "2026-12-22",
        "en": {
            "path": "mcp-claude-code-codex-gemini-cli/",
            "title": "One MCP server for Claude Code, Codex and Gemini CLI",
            "description": "What each client needs to reach the same HTTP server, what its status command "
            "really proves, and the approvals that stop an unattended run.",
            "name": "One MCP server, three clients",
            "about": "The three configurations side by side, and why a server listed as enabled may never have been reached.",
        },
        "pt-br": {
            "path": "pt-br/mcp-claude-code-codex-gemini-cli/",
            "title": "Um servidor MCP para Claude Code, Codex e Gemini CLI",
            "description": "O que cada cliente precisa para chegar ao mesmo servidor HTTP, o que o comando de "
            "status prova de verdade e as aprovações que param uma execução automática.",
            "name": "Um servidor MCP, três clientes",
            "about": "As três configurações lado a lado, e por que um servidor listado como ativo pode nunca ter sido acessado.",
        },
    },
    "wiki": {
        "changed": "2026-12-22",
        "en": {
            "path": "wiki-for-coding-agents/",
            "title": "A wiki that coding agents write and you can trust",
            "description": "Shared notes go wrong when one agent overwrites another. Stale edits refused, every "
            "version kept and signed, with real output, and what none of that can promise.",
            "name": "A wiki agents write",
            "about": "What happens when two agents edit the same page, and what a history can’t tell you.",
        },
        "pt-br": {
            "path": "pt-br/wiki-para-agentes-de-codigo/",
            "title": "Uma wiki que agentes escrevem e em que dá para confiar",
            "description": "Notas compartilhadas se perdem quando um agente sobrescreve outro. Edições "
            "desatualizadas recusadas, versões guardadas e assinadas, e o que isso não garante.",
            "name": "Uma wiki que agentes escrevem",
            "about": "O que acontece quando dois agentes editam a mesma página, e o que um histórico não conta.",
        },
    },
    "self-host": {
        "changed": "2026-12-22",
        "en": {
            "path": "self-host/",
            "title": "Self-host a board for coding agents behind HTTPS",
            "description": "Two files, Docker Compose and Caddy: an address with a certificate, the first user "
            "and agent, a backup made while it runs, and a restore that was tried.",
            "name": "Self-hosting with HTTPS",
            "about": "Two files with Docker Compose and Caddy, then a backup and a restore.",
        },
        "pt-br": {
            "path": "pt-br/no-seu-servidor/",
            "title": "Board para agentes de código no seu servidor, com HTTPS",
            "description": "Dois arquivos, Docker Compose e Caddy: um endereço com certificado, a primeira pessoa "
            "e o primeiro agente, um backup com tudo no ar e uma restauração testada.",
            "name": "No seu servidor, com HTTPS",
            "about": "Dois arquivos com Docker Compose e Caddy, depois um backup e uma restauração.",
        },
    },
    "compare": {
        "changed": "2026-12-22",
        "en": {
            "path": "compare/",
            "title": "Ways to coordinate coding agents, compared",
            "description": "Lific, AgentBoard, Beads, Backlog.md, Task Master, Agent Mail, agent teams, GitHub "
            "Issues, Linear and feedme: what each does when two agents want one task.",
            "name": "Alternatives, compared",
            "about": "Nine others, checked against their own documentation, and when to pick each instead of feedme.",
        },
        "pt-br": {
            "path": "pt-br/comparacao/",
            "title": "Formas de coordenar agentes de código, comparadas",
            "description": "Lific, AgentBoard, Beads, Backlog.md, Task Master, Agent Mail, agent teams, GitHub "
            "Issues, Linear e feedme: o que acontece quando dois agentes querem a mesma tarefa.",
            "name": "Alternativas, comparadas",
            "about": "Nove outras, conferidas na documentação de cada uma, e quando escolher cada uma em vez do feedme.",
        },
    },
}
GUIDES = [name for name in PAGES if name != "home"]

HERE = Path(__file__).resolve().parent
BRAND = HERE.parent / "assets/brand"
DIST = HERE / "dist"
STEPS = 4
FEED_LENGTH = 7
PAGE_BUDGET = 30 * 1024  # HTML, CSS, JS and font of one page, gzipped
JS_BUDGET = 3 * 1024
# What fonts/heading.woff2 has. README.md says how to add to it.
HEADING_CHARACTERS = set(
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789áàâãçéêíóôõúÀÁÉÊÓ .,:;?!’'-()"
)


def head(name, lang):
    page = PAGES[name][lang]
    url = BASE_URL + page["path"]
    alt = page.get("image_alt", f"feedme. {page['title']}")
    title, description, alt = (escape(text) for text in (page["title"], page["description"], alt))
    image = f"{BASE_URL}og/{name}.{lang}.png"
    links = [f'<link rel="canonical" href="{url}">']
    links += [f'<link rel="alternate" hreflang="{code}" href="{href}">' for code, href in alternates(name)]
    other = next(words["locale"] for code, words in LANGUAGES.items() if code != lang)
    return "\n".join(
        [
            f"<title>{title}</title>",
            f'<meta name="description" content="{description}">',
            *links,
            f'<meta property="og:type" content="{"website" if name == "home" else "article"}">',
            '<meta property="og:site_name" content="feedme">',
            f'<meta property="og:url" content="{url}">',
            f'<meta property="og:title" content="{title}">',
            f'<meta property="og:description" content="{description}">',
            f'<meta property="og:locale" content="{LANGUAGES[lang]["locale"]}">',
            f'<meta property="og:locale:alternate" content="{other}">',
            f'<meta property="og:image" content="{image}">',
            '<meta property="og:image:width" content="1280">',
            '<meta property="og:image:height" content="640">',
            f'<meta property="og:image:alt" content="{alt}">',
            '<meta name="twitter:card" content="summary_large_image">',
            f'<script type="application/ld+json">{json.dumps(structured(name, lang), ensure_ascii=False)}</script>',
        ]
    )


def structured(name, lang):
    """What the page says of itself, for machines: only what a reader of the page can see too."""
    page, home = PAGES[name][lang], PAGES["home"][lang]
    if name != "home":
        crumbs = [("feedme", home["path"]), (page["name"], page["path"])]
        return {
            "@context": "https://schema.org",
            "@type": "BreadcrumbList",
            "itemListElement": [
                {"@type": "ListItem", "position": n, "name": text, "item": BASE_URL + path}
                for n, (text, path) in enumerate(crumbs, 1)
            ],
        }
    return {
        "@context": "https://schema.org",
        "@type": "SoftwareApplication",
        "name": "feedme",
        "description": page["description"],
        "url": BASE_URL + page["path"],
        "image": f"{BASE_URL}og/home.{lang}.png",
        "applicationCategory": "DeveloperApplication",
        "operatingSystem": "Linux, macOS, Windows",
        "softwareVersion": version(),
        "license": f"{REPO}/blob/main/LICENSE",
        "downloadUrl": f"{REPO}/releases/latest",
        "sameAs": REPO,
        "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"},
    }


def version():
    return tomllib.loads((HERE.parent / "Cargo.toml").read_text())["package"]["version"]


def alternates(name):
    page = PAGES[name]
    found = [(words["code"], BASE_URL + page[lang]["path"]) for lang, words in LANGUAGES.items()]
    return [*found, ("x-default", BASE_URL + page["en"]["path"])]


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


def transcript(lang, name):
    """What a guide's commands printed. The prompt says which agent typed, as they are never the same shell."""
    lines = []
    for ran in json.loads((HERE / f"captured/guides/{lang}.json").read_text())[name]:
        prompt = f"{ran['as']}$" if ran["as"] else "$"
        lines.append(f"<b>{prompt} {escape(ran['command'], quote=False)}</b>")
        lines.append(escape(ran["output"].rstrip(), quote=False) + "\n")
    return "\n".join(lines).rstrip()


def guide_list(lang, root, but=None):
    items = "".join(
        f'<li><a href="{root}{PAGES[name][lang]["path"]}">{escape(PAGES[name][lang]["title"])}</a>'
        f"<p>{escape(PAGES[name][lang]['about'])}</p></li>"
        for name in GUIDES
        if name != but
    )
    return f'<ul class="guides">{items}</ul>'


def css(*sheets):
    sheet = "\n".join((HERE / name).read_text() for name in sheets)
    if "guide.css" not in sheets:
        # The product's own styles, only for what is inside .app.
        sheet += "\n.app {\n" + (HERE / "captured/app.css").read_text() + "\n}\n"
    sheet = re.sub(r"/\*.*?\*/", "", sheet, flags=re.S)
    return re.sub(r"\s*\n\s*", "\n", sheet).strip()


def render(name, lang):
    page = PAGES[name][lang]
    root = "../" * page["path"].count("/")
    other = next(code for code in LANGUAGES if code != lang)
    parts = {
        "head": head(name, lang),
        "root": root,
        "other": root + PAGES[name][other]["path"],
        "home": root + LANGUAGES[lang]["home"] or "./",
    }
    if name == "home":
        html = (HERE / f"{lang}.html").read_text()
        parts |= {"css": css("style.css"), "feed": feed(lang), "guides": guide_list(lang, root)}
        for step in range(1, STEPS + 1):
            parts |= step_parts(lang, step)
    else:
        html = (HERE / f"guides/shell.{lang}.html").read_text()
        html = html.replace("{{content}}", (HERE / f"guides/{name}.{lang}.html").read_text())
        parts |= {"css": css("style.css", "guide.css"), "name": escape(page["name"])}
        parts |= {"title": escape(page["title"]), "guides": guide_list(lang, root, but=name)}

    def fill(found):
        kind, _, key = found[1].partition(":")
        if kind == "page":  # a link to another guide
            return root + PAGES[key][lang]["path"]
        if kind == "run":
            return f'<pre class="terminal">{transcript(lang, key)}</pre>'
        if kind == "file":
            return f"<pre>{escape((HERE / key).read_text().rstrip(), quote=False)}</pre>"
        # The styles have a {{root}} of their own.
        return parts[kind].replace("{{root}}", root)

    html = re.sub(r"<!--.*?-->\n?", "", html, flags=re.S)
    html = re.sub(r"\{\{([\w:./-]+)\}\}", fill, html)
    flags = lambda pre: re.sub(r"(?<=\s)--?\w[\w-]*", r'<span class="flag">\g<0></span>', pre[0])
    html = re.sub(r"<pre.*?</pre>", flags, html, flags=re.S)
    headings = " ".join(re.findall(r"<h[12][^>]*>(.*?)</h[12]>", html.split('class="app')[0], re.S))
    missing = set(re.sub(r"<.*?>|\s", "", headings)) - HEADING_CHARACTERS
    assert not missing, f"{name}.{lang}: the headings' font has no {missing}"
    return html


def not_found():
    """GitHub Pages serves this for any address, however deep, so its links start at the host."""
    html = (HERE / "404.html").read_text()
    parts = {"css": css("style.css", "guide.css"), "root": urlsplit(BASE_URL).path}
    return re.sub(r"\{\{(\w+)\}\}", lambda found: parts[found[1]].replace("{{root}}", parts["root"]), html)


def llms_txt():
    """https://llmstxt.org: what there is to read, for a model that was given the site's address."""
    docs = f"{REPO.replace('github.com', 'raw.githubusercontent.com')}/main/docs"
    guides = [PAGES[name]["en"] for name in GUIDES]
    return "\n".join(
        [
            "# feedme",
            "",
            f"> {PAGES['home']['en']['description']}",
            "",
            "Agents write through MCP, the command line or the JSON API. The web UI is for people to follow along, "
            "and its only writes are signing in, commenting and choosing a language. It is not an RSS reader.",
            "",
            "## Docs",
            "",
            f"- [MCP]({docs}/mcp.md): connecting Claude Code, Codex, Gemini CLI and others, and the tools",
            f"- [Command line]({docs}/cli.md): install, the working loop, exit codes, every command",
            f"- [HTTP API]({docs}/api.md): cards, claims, pages, events",
            f"- [Configuration]({docs}/configuration.md): options and environment variables",
            f"- [Operations]({docs}/operations.md): administering, proxies, upgrades, backups",
            f"- [Architecture]({docs}/architecture.md): how it fits together",
            "",
            "## Guides",
            "",
            *(f"- [{page['title']}]({BASE_URL}{page['path']}): {page['about']}" for page in guides),
            "",
            "## Optional",
            "",
            f"- [Source]({REPO}): Rust, MIT license",
            f"- [Em português]({BASE_URL}pt-br/): the same site in Brazilian Portuguese",
            "",
        ]
    )


def sitemap():
    urls = []
    for name, page in PAGES.items():
        links = "".join(f'<xhtml:link rel="alternate" hreflang="{c}" href="{h}"/>' for c, h in alternates(name))
        for lang in LANGUAGES:
            loc = BASE_URL + page[lang]["path"]
            urls.append(f"<url><loc>{loc}</loc><lastmod>{page['changed']}</lastmod>{links}</url>")
    return (
        '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" '
        'xmlns:xhtml="http://www.w3.org/1999/xhtml">\n' + "\n".join(urls) + "\n</urlset>\n"
    )


def size(data):
    return len(gzip.compress(data, 9))


def main():
    shutil.rmtree(DIST, ignore_errors=True)
    DIST.mkdir()
    script = (HERE / "replay.js").read_bytes()
    font = (HERE / "fonts/heading.woff2").read_bytes()
    (DIST / "replay.js").write_bytes(script)
    (DIST / "heading.woff2").write_bytes(font)
    shutil.copy(HERE / "fonts/OFL.txt", DIST / "heading-OFL.txt")
    shutil.copytree(HERE / "og", DIST / "og")
    for name in ("favicon.svg", "lockup-light.svg", "lockup-dark.svg"):
        shutil.copy(BRAND / name, DIST / name)

    over = size(script) > JS_BUDGET
    for name, page in PAGES.items():
        for lang in LANGUAGES:
            folder = DIST / page[lang]["path"]
            folder.mkdir(exist_ok=True)
            html = render(name, lang).encode()
            (folder / "index.html").write_bytes(html)
            # Only the home page has a script.
            total = size(html) + len(font) + (size(script) if name == "home" else 0)
            over |= total > PAGE_BUDGET
            print(f"{total:>6} of {PAGE_BUDGET} bytes gzipped: /{page[lang]['path']}")
    for lang, words in LANGUAGES.items():
        for image in (HERE / "captured" / lang).glob("*.webp"):
            shutil.copy(image, DIST / words["home"] / image.name)

    (DIST / "404.html").write_text(not_found())
    (DIST / "llms.txt").write_text(llms_txt())
    (DIST / "sitemap.xml").write_text(sitemap())
    (DIST / "robots.txt").write_text(f"User-agent: *\nAllow: /\n\nSitemap: {BASE_URL}sitemap.xml\n")
    if over and "--check" in sys.argv:
        sys.exit("over budget")


if __name__ == "__main__":
    main()
