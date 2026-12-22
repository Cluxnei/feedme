#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = ["pillow==13.0.0", "playwright==1.61.0"]
# ///
"""Plays a short story on a real feedme and keeps what it showed, for the landing page.

    cargo build && uv run site/capture.py [path/to/feedme]

Agents act through the CLI and the person comments in the web UI. What is kept, in site/captured/:
the board and the comments' HTML after each step, the activity feed, what the agent typed and read,
the product's CSS, and screenshots. Nothing in there is written by hand: run this again when the
product's look changes. The server runs under libfaketime, so that a story of a day takes seconds.

Needs Debian's `faketime` and `chromium`.
"""

import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
from concurrent.futures import ProcessPoolExecutor
from io import BytesIO
from pathlib import Path

from PIL import Image
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "site/captured"
FEEDME = Path(sys.argv[1] if len(sys.argv) > 1 else ROOT / "target/debug/feedme").resolve()
FAKETIME = "/usr/lib/x86_64-linux-gnu/faketime/libfaketimeMT.so.1"
PASSWORD = "only for this capture"

STORIES = {
    "en": {
        "port": 3201,
        "workspace": ("home", "Home"),
        "columns": ("To do", "In progress", "Done"),
        "limit": "Limit login attempts by address",
        "limit_body": "`POST /login` takes as many guesses as anyone cares to send.\n\n"
        "- Answer `429` with `Retry-After` past the limit\n- Write the numbers down in [[login-limits]]",
        "labels": "api,security",
        "accents": "Search should ignore accents",
        "export": "Export a page as Markdown",
        "image": "Publish the Docker image on every release",
        "migrations": "Track migrations by name",
        "question": "Count by user too, or one office behind the same address gets locked out.",
        "answer": "Done: 5 tries per user and address, 30 per address. The numbers are in [[login-limits]].",
        "architecture": "Architecture",
        "architecture_body": "One service layer under the API, the web pages, MCP and the CLI.\n\n"
        "Limits on signing in are in [[login-limits]].",
        "page": "Login limits",
        "page_body": "Failed attempts are counted in a sliding window of 15 minutes. "
        "Past the limit, the server answers `429` and says when to try again.\n\n"
        "| Counted by | Attempts |\n|---|---|\n| User and address | 5 |\n| Address | 30 |\n\n"
        "## Why both\n\nBy address alone, an office behind one address locks itself out. By user "
        "alone, anybody can lock somebody else out.\n\n"
        "## Behind a proxy\n\nThe address comes from `X-Forwarded-For`, and only when the server is "
        "told to trust it. See [[architecture]].",
        "decisions": "Decisions",
        "backups": "Backups",
        "runbook": "Operations",
    },
    "pt-br": {
        "port": 3202,
        "workspace": ("casa", "Casa"),
        "columns": ("A fazer", "Em andamento", "Feito"),
        "limit": "Limitar tentativas de login por endereço",
        "limit_body": "`POST /login` aceita quantos palpites alguém quiser mandar.\n\n"
        "- Responder `429` com `Retry-After` acima do limite\n- Anotar os números em [[limites-de-login]]",
        "labels": "api,segurança",
        "accents": "A busca deve ignorar acentos",
        "export": "Exportar uma página em Markdown",
        "image": "Publicar a imagem Docker a cada versão",
        "migrations": "Controlar migrações pelo nome",
        "question": "Conte por usuário também, senão um escritório inteiro atrás do mesmo endereço fica de fora.",
        "answer": "Feito: 5 tentativas por usuário e endereço, 30 por endereço. Os números estão em [[limites-de-login]].",
        "architecture": "Arquitetura",
        "architecture_body": "Uma camada de serviço por baixo da API, das páginas web, do MCP e da CLI.\n\n"
        "Os limites de login estão em [[limites-de-login]].",
        "page": "Limites de login",
        "page_body": "As tentativas que falham são contadas em uma janela móvel de 15 minutos. "
        "Acima do limite, o servidor responde `429` e diz quando tentar de novo.\n\n"
        "| Contado por | Tentativas |\n|---|---|\n| Usuário e endereço | 5 |\n| Endereço | 30 |\n\n"
        "## Por que os dois\n\nSó por endereço, um escritório atrás de um único endereço se tranca "
        "do lado de fora. Só por usuário, qualquer um tranca outra pessoa.\n\n"
        "## Atrás de um proxy\n\nO endereço vem de `X-Forwarded-For`, e só quando o servidor foi "
        "configurado para confiar nele. Veja [[arquitetura]].",
        "decisions": "Decisões",
        "backups": "Backups",
        "runbook": "Operação",
    },
}

# What a page that is not the app has no use for: links to nowhere, ids that would repeat, and scripts' hooks.
CLEAN = """([html, selector, lang]) => {
  const root = new DOMParser().parseFromString(html, 'text/html');
  const found = [...root.querySelectorAll(selector)];
  if (!found.length) throw new Error('nothing matches ' + selector);
  for (const top of found)
    for (const el of [top, ...top.querySelectorAll('*')])
      for (const name of ['id', 'href', 'title', 'tabindex']) el.removeAttribute(name);
  for (const top of found)
    for (const el of top.querySelectorAll('.card-title, .column h2, .comment p, .activity a, .activity em'))
      if (lang !== 'pt-br') el.lang = lang;
  return found.map((el) => el.outerHTML).join('\\n');
}"""


class Story:
    def __init__(self, lang, tmp):
        self.lang, self.tmp, self.text = lang, tmp, STORIES[lang]
        self.url = f"http://127.0.0.1:{self.text['port']}"
        self.out = OUT / lang
        self.out.mkdir(parents=True, exist_ok=True)
        self.clock = tmp / "clock"
        self.tokens = {}

    def at(self, minutes_ago):
        """The server's clock. libfaketime reads the file at every call."""
        self.clock.with_suffix(".new").write_text(f"-{minutes_ago * 60}\n")
        self.clock.with_suffix(".new").rename(self.clock)

    def env(self, **more):
        base = {k: v for k, v in os.environ.items() if not k.startswith("FEEDME_")}
        return base | {"FEEDME_DB": str(self.tmp / "feedme.db"), "HOME": str(self.tmp)} | more

    def fake(self):
        return self.env(
            LD_PRELOAD=FAKETIME,
            FAKETIME_TIMESTAMP_FILE=str(self.clock),
            FAKETIME_NO_CACHE="1",
            FAKETIME_DONT_FAKE_MONOTONIC="1",
        )

    def admin(self, *args, stdin=None):
        run = subprocess.run([FEEDME, "admin", *args], env=self.fake(), input=stdin, text=True, capture_output=True)
        if run.returncode:
            raise SystemExit(f"admin {args}: {run.stderr}")
        return run.stdout

    def cli(self, agent, *args):
        """What `agent` runs. Answers with what it printed."""
        env = self.env(FEEDME_URL=self.url, FEEDME_TOKEN=self.tokens[agent])
        run = subprocess.run([FEEDME, *args], env=env, text=True, capture_output=True)
        if run.returncode:
            raise SystemExit(f"{agent}: {args}: {run.stderr}")
        return run.stdout

    def json(self, agent, *args):
        return json.loads(self.cli(agent, *args, "--json"))

    def shown(self, agent, step, *commands):
        """Runs commands that the page shows, and keeps them with what they printed."""
        ran = []
        for args in commands:
            line = " ".join(a if re.fullmatch(r"[\w./-]+", a) else "'" + a.replace("'", "'\\''") + "'" for a in args)
            assert shlex.split(line) == list(args)
            ran.append({"command": f"feedme {line}", "output": self.cli(agent, *args)})
        (self.out / f"step-{step}.json").write_text(json.dumps(ran, ensure_ascii=False, indent=1) + "\n")

    def keep(self, name, path, selector):
        html = self.browser.request.get(self.url + path).text()
        clean = self.page.evaluate(CLEAN, [html, selector, self.lang])
        (self.out / f"{name}.html").write_text(clean + "\n")

    def keep_step(self, step, card):
        self.keep(f"step-{step}-board", f"{self.base}/board", "div.board")
        self.keep(f"step-{step}-comments", f"{self.base}/cards/{card}", "[aria-label='Comentários']")

    def shoot(self, chromium, name, path, *viewports):
        """Screenshots in both themes, in a wide and in a narrow window."""
        state = self.browser.storage_state()
        for size, (width, height) in zip(("wide", "narrow"), viewports):
            context = chromium.new_context(
                viewport={"width": width, "height": height}, device_scale_factor=2, storage_state=state
            )
            page = context.new_page()
            page.set_default_timeout(60_000)
            assert page.goto(self.url + path).ok, path
            for theme in ("light", "dark"):
                page.emulate_media(color_scheme=theme)
                image = Image.open(BytesIO(page.screenshot()))
                image.save(self.out / f"{name}-{size}-{theme}.webp", quality=82, method=4)
            context.close()

    def play(self, chromium):
        t = self.text
        slug, name = t["workspace"]
        self.base = f"/w/{slug}"
        self.at(1570)
        self.admin("init", "--username", "ana", "--display-name", "Ana Lima", "--workspace", slug,
                   "--workspace-name", name, stdin=PASSWORD + "\n")  # fmt: skip
        for agent in ("codex-api", "claude-web", "gemini-docs"):
            role = "admin" if agent == "gemini-docs" else "member"
            printed = self.admin("create-agent", "--workspace", slug, "--name", agent, "--as", "ana", "--role", role)
            self.tokens[agent] = re.search(r"fdm_\S+", printed)[0]
        server = subprocess.Popen(
            [FEEDME, "serve", "--listen", self.url.removeprefix("http://")],
            env=self.fake(), stdout=subprocess.DEVNULL, stderr=(self.tmp / "log").open("w"),
        )  # fmt: skip
        try:
            for _ in range(100):
                try:
                    urllib.request.urlopen(self.url + "/healthz")
                    break
                except OSError:
                    time.sleep(0.1)
            self.browser = chromium.new_context()
            self.browser.set_default_timeout(60_000)
            self.page = self.browser.new_page()
            self.tell(chromium)
        finally:
            server.terminate()
            server.wait()

    def tell(self, chromium):
        t, page = self.text, self.page
        docs, api, web = "gemini-docs", "codex-api", "claude-web"
        page.goto(self.url + "/login")
        page.fill("[name=username]", "ana")
        page.fill("[name=password]", PASSWORD)
        page.click("button.primary")
        page.wait_for_url("**/w/**")

        # Yesterday: the board and the first pages.
        for old, new in zip(("A fazer", "Em andamento", "Feito"), t["columns"]):
            if old != new:
                self.cli(docs, "column", "rename", old, new)

        def create(title, *args):
            return self.json(docs, "card", "create", title, *args)["key"]

        migrations = create(t["migrations"], "--labels", "infra")
        accents = create(t["accents"], "--labels", "wiki")
        export = create(t["export"], "--labels", "wiki")
        self.at(1500)
        architecture = self.json(docs, "page", "create", t["architecture"], "--body", t["architecture_body"])["slug"]
        self.cli(docs, "page", "create", t["decisions"], "--parent", architecture, "--body", t["architecture_body"])
        runbook = self.json(docs, "page", "create", t["runbook"], "--body", t["architecture_body"])["slug"]
        self.cli(docs, "page", "create", t["backups"], "--parent", runbook, "--body", t["architecture_body"])
        self.at(1450)
        self.cli(web, "card", "claim", migrations)
        self.cli(web, "card", "done", migrations)

        # Today.
        self.at(130)
        limit = create(t["limit"], "--labels", t["labels"], "--priority", "high", "--body", t["limit_body"], "--top")
        create(t["image"], "--labels", "infra", "--blocked-by", limit, "--after", export)
        self.at(48)
        self.cli(web, "card", "claim", accents, "--lease", "4h")
        self.at(17)
        self.shown(api, 1, ("card", "list", "--ready"))
        self.keep_step(1, limit)

        self.at(15)
        self.shown(api, 2, ("card", "claim", "--next"))
        self.at(13)
        self.keep_step(2, limit)

        self.at(10)
        page.goto(f"{self.url}{self.base}/cards/{limit}")
        page.fill("textarea[name=body]", t["question"])
        page.click(".comment-form button.primary")
        page.wait_for_selector("article.comment")
        self.at(9)
        self.shown(api, 3, ("card", "comments", limit))
        self.keep_step(3, limit)

        self.at(5)
        slug = self.json(api, "page", "create", t["page"], "--parent", architecture, "--body", t["page_body"])["slug"]
        self.at(4)
        self.shown(api, 4, ("card", "comment", limit, "--body", t["answer"]), ("card", "done", limit))
        self.at(3)
        self.keep_step(4, limit)

        self.at(0)
        self.keep("activity", f"{self.base}/activity", ".activity-list")
        self.shoot(chromium, "wiki", f"{self.base}/pages/{slug}", (1120, 640), (390, 640))


def play(lang):
    # Each language in a process of its own, as Playwright's driver does not share threads.
    with tempfile.TemporaryDirectory() as tmp, sync_playwright() as driver:
        chromium = driver.chromium.launch(
            executable_path="/usr/bin/chromium", args=["--no-sandbox", "--disable-gpu"], timeout=90_000
        )
        Story(lang, Path(tmp)).play(chromium)


if __name__ == "__main__":
    shutil.rmtree(OUT, ignore_errors=True)
    with ProcessPoolExecutor() as pool:
        list(pool.map(play, STORIES))
    # The styles that go with the captured markup, so that a page never mixes two versions.
    names = ("30-components.css", "40-board.css")
    (OUT / "app.css").write_text("".join((ROOT / "assets/css" / name).read_text() for name in names))
