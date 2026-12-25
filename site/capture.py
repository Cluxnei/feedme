#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = ["fonttools[woff]==4.69.1", "pillow==13.0.0", "playwright==1.61.0"]
# ///
"""Plays a short story on a real feedme and keeps what it showed, for the landing page.

    cargo build && uv run site/capture.py [path/to/feedme]

Agents act through the CLI and the person comments in the web UI. What is kept, in site/captured/:
the board and the comments' HTML after each step, the activity feed, what the agent typed and read,
the product's CSS and the letters of its font that all this has, and screenshots. Nothing in there is written by hand: run this again when the
product's look changes. The server runs under libfaketime, so that a story of a day takes seconds. A
static binary, as the released ones are, does not obey it, and the script stops.

Needs Debian's `faketime`, `chromium` and `chromium-l10n`.
"""

import html
import json
import os
import re
import shlex
import shutil
import sqlite3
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
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "scripts"))
import demo_language  # noqa: E402

OUT = ROOT / "site/captured"
FEEDME = Path(sys.argv[1] if len(sys.argv) > 1 else ROOT / "target/debug/feedme").resolve()
FAKETIME = "/usr/lib/x86_64-linux-gnu/faketime/libfaketimeMT.so.1"
PASSWORD = "only for this capture"

STORIES = {
    "en": {
        "port": 3201,
        "language": "en",
        "workspace": ("home", "Home"),
        "comments": "Comments",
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
        "language": "pt-BR",
        "workspace": ("casa", "Casa"),
        "comments": "Comentários",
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
    "es": {
        "port": 3203,
        "language": "es",
        "workspace": ("casa", "Casa"),
        "comments": "Comentarios",
        "limit": "Limitar los intentos de inicio de sesión por dirección",
        "limit_body": "`POST /login` acepta tantos intentos como alguien quiera enviar.\n\n"
        "- Responder `429` con `Retry-After` al pasar el límite\n- Anotar los números en [[limites-de-inicio-de-sesion]]",
        "labels": "api,seguridad",
        "accents": "La búsqueda debe ignorar los acentos",
        "export": "Exportar una página en Markdown",
        "image": "Publicar la imagen de Docker en cada versión",
        "migrations": "Controlar las migraciones por nombre",
        "question": "Cuenta también por usuario, o una oficina entera detrás de la misma dirección se queda fuera.",
        "answer": "Listo: 5 intentos por usuario y dirección, 30 por dirección. Los números están en [[limites-de-inicio-de-sesion]].",
        "architecture": "Arquitectura",
        "architecture_body": "Una capa de servicio debajo de la API, las páginas web, el MCP y la CLI.\n\n"
        "Los límites de inicio de sesión están en [[limites-de-inicio-de-sesion]].",
        "page": "Límites de inicio de sesión",
        "page_body": "Los intentos fallidos se cuentan en una ventana móvil de 15 minutos. "
        "Al pasar el límite, el servidor responde `429` y dice cuándo volver a intentarlo.\n\n"
        "| Se cuenta por | Intentos |\n|---|---|\n| Usuario y dirección | 5 |\n| Dirección | 30 |\n\n"
        "## Por qué los dos\n\nSolo por dirección, una oficina que comparte una sola se deja fuera a sí misma. "
        "Solo por usuario, cualquiera puede dejar fuera a otra persona.\n\n"
        "## Detrás de un proxy\n\nLa dirección viene de `X-Forwarded-For`, y solo cuando el servidor está "
        "configurado para confiar en él. Consulta [[arquitectura]].",
        "decisions": "Decisiones",
        "backups": "Copias de seguridad",
        "runbook": "Operación",
    },
}

# What a page that is not the app has no use for: links to nowhere, ids that would repeat, and scripts' hooks.
CLEAN = """([html, selector]) => {
  const root = new DOMParser().parseFromString(html, 'text/html');
  const found = [...root.querySelectorAll(selector)];
  if (!found.length) throw new Error('nothing matches ' + selector);
  for (const top of found)
    for (const el of [top, ...top.querySelectorAll('*')])
      for (const name of ['id', 'href', 'title', 'tabindex']) el.removeAttribute(name);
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

    def check_clock(self):
        """Without the story's clock, everything on the page would have happened "now"."""
        db = sqlite3.connect(self.tmp / "platform.db")
        [made] = db.execute("SELECT created_at FROM users").fetchone()
        db.close()
        if time.time() - made / 1000 < 1500 * 60:
            raise SystemExit(f"{FEEDME} does not obey libfaketime: is it a static binary?")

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
        page = self.browser.request.get(self.url + path).text()
        clean = self.page.evaluate(CLEAN, [page, selector])
        (self.out / f"{name}.html").write_text(clean + "\n")

    def keep_step(self, step, card):
        self.keep(f"step-{step}-board", f"{self.base}/board", "div.board")
        self.keep(f"step-{step}-comments", f"{self.base}/cards/{card}", f"[aria-label='{self.text['comments']}']")

    def shoot(self, chromium, name, path, *viewports):
        """Screenshots in both themes, in a wide and in a narrow window."""
        state = self.browser.storage_state()
        for size, (width, height) in zip(("wide", "narrow"), viewports):
            context = chromium.new_context(
                viewport={"width": width, "height": height}, device_scale_factor=2, storage_state=state,
                locale=self.text["language"],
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
                   "--workspace-name", name, "--language", t["language"], stdin=PASSWORD + "\n")  # fmt: skip
        self.check_clock()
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
            # The header too: `request` does not send the locale.
            self.browser = chromium.new_context(
                locale=t["language"], extra_http_headers={"Accept-Language": t["language"]}
            )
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
        self.keep("activity", f"{self.base}/activity", ".day")
        self.shoot(chromium, "wiki", f"{self.base}/pages/{slug}", (1120, 640), (390, 640))


# Which of the selectors match something in the markup, as it is inside of `.app` on the page. None with a state, as
# in `:hover`: there is nothing to press on the page, and it should not look as if there were.
USED = """([html, selectors]) => {
  document.body.innerHTML = '<div class="app">' + html + '</div>';
  const app = document.querySelector('.app');
  return selectors.map((selector) => {
    if (/:root|(?<!:not\\():hover|:focus|:disabled|^\\.app|^::|\\[href\\]/.test(selector)) return false;
    const plain = selector.replace(/::[\\w-]+/g, '');
    try { return app.querySelector(plain) !== null; } catch { return false; }
  });
}"""


def rules(css):
    """The rules of a style sheet, as pairs of what is before the braces and in them."""
    css, found, start, depth = re.sub(r"/\*.*?\*/", "", css, flags=re.S), [], 0, 0
    for at, char in enumerate(css):
        if char == "{":
            depth += 1
            if depth == 1:
                opened = at
        elif char == "}":
            depth -= 1
            if depth == 0:
                found.append((css[start:opened].strip(), css[opened + 1 : at].strip()))
                start = at + 1
    return found


def selectors(prelude):
    """The selectors of a rule, one by one. A link is a `span.link` on the page: site/build.py, `captured`."""
    parts = re.split(r",\s*(?![^()]*(?:\([^()]*\)[^()]*)*\))", prelude)
    return [re.sub(r"(?<![\w.#-])a(?![\w-])", ".link", part) for part in parts]


def styles():
    """Of the product's styles, the rules that something captured uses, and its tokens that those and style.css use."""
    markup = "\n".join(path.read_text() for path in sorted(OUT.glob("*/*.html")))
    markup = re.sub(r"<a>(.*?)</a>", r'<span class="link">\1</span>', markup)
    sheets = ("10-base.css", "20-shell.css", "30-components.css", "40-board.css", "70-reading.css")
    with sync_playwright() as driver:
        chromium = driver.chromium.launch(executable_path="/usr/bin/chromium", args=["--no-sandbox", "--disable-gpu"])
        page = chromium.new_page()

        def used(css):
            kept = []
            for selector, body in rules(css):
                if selector.startswith("@media"):
                    # The page's own styles say how the board fits in a narrow frame.
                    if "width" not in selector and (inner := used(body)):
                        kept.append(f"{selector} {{\n{inner}\n}}")
                elif not selector.startswith("@"):
                    parts = selectors(selector)
                    if found := [part for part, is_used in zip(parts, page.evaluate(USED, [markup, parts])) if is_used]:
                        kept.append(f"{', '.join(found)} {{ {body} }}")
            return "\n".join(kept)

        kept = used("\n".join((ROOT / "assets/css" / name).read_text() for name in sheets))
        chromium.close()
    tokens = dict(re.findall(r"(--[\w-]+): ([^;]+);", rules((ROOT / "assets/css/00-tokens.css").read_text())[0][1]))
    # style.css has them: the font is not the whole one there.
    del tokens["--font"], tokens["--mono"]
    # What the page's own styles say of the product's parts: in lines that name `.app`, and in the block of it, the last.
    page_styles = (ROOT / "site/style.css").read_text()
    kept_too = "".join(re.findall(r"(?m)^.* \.app .*$", page_styles)) + page_styles.split("\n.app {")[1]
    wanted, new = set(), set(re.findall(r"var\((--[\w-]+)", kept + kept_too))
    while new:
        wanted |= new
        new = {name for token in new for name in re.findall(r"var\((--[\w-]+)", tokens.get(token, ""))} - wanted
    return "\n".join(f"{name}: {value};" for name, value in tokens.items() if name in wanted) + f"\n{kept}\n"


def font():
    """The product's font with only the characters captured, and without kerning: whole, it is over a page's budget."""
    from fontTools import subset  # noqa: PLC0415
    from fontTools.ttLib import TTFont  # noqa: PLC0415
    from fontTools.varLib import instancer  # noqa: PLC0415

    markup = "".join(path.read_text() for path in sorted(OUT.glob("*/*.html")))
    # The styles write these in capitals: the initials of an avatar, and the first letter of `.says`.
    capitals = re.findall(r'class="avatar[^>]*>([^<]*)', markup) + re.findall(r'class="says">(.)', markup)
    text = re.sub(r"<[^>]*>", "", markup) + "".join(capitals).upper()
    options = subset.Options(flavor="woff2", hinting=False, layout_features=[])
    subsetter = subset.Subsetter(options)
    subsetter.populate(text=html.unescape(text))
    whole = TTFont(ROOT / "assets/brand/fonts/SchibstedGrotesk.ttf", recalcTimestamp=False)
    small = instancer.instantiateVariableFont(whole, {"wght": (400, 700)})
    subsetter.subset(small)
    subset.save_font(small, OUT / "app.woff2", options)


def play(lang):
    with tempfile.TemporaryDirectory() as tmp, sync_playwright() as driver:
        chromium = driver.chromium.launch(
            executable_path="/usr/bin/chromium", args=["--no-sandbox", "--disable-gpu"], timeout=90_000,
            env=os.environ | demo_language.browser_env(STORIES[lang]["language"]),
        )  # fmt: skip
        Story(lang, Path(tmp)).play(chromium)


if __name__ == "__main__":
    shutil.rmtree(OUT, ignore_errors=True)
    # One at a time, since each has a browser, and not in this process, which Playwright's driver would stay in.
    with ProcessPoolExecutor(max_workers=1) as pool:
        list(pool.map(play, STORIES))
    # The styles that go with the captured markup, so that a page never mixes two versions.
    with ProcessPoolExecutor(max_workers=1) as pool:
        (OUT / "app.css").write_text(pool.submit(styles).result())
    font()
