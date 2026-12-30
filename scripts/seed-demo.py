#!/usr/bin/env python3
"""Fills a workspace with a believable project, for demos, videos and looking at the UI.

Uses only the HTTP API, as any agent would, and Python's standard library. The token must be an
admin agent's, since the script creates the other agents:

    cargo run -- admin init --username ana --display-name "Ana Lima" --workspace bookshop
    export FEEDME_TOKEN=$(cargo run -- admin create-agent --workspace bookshop --name maestro \\
        --role admin --as ana)
    cargo run -- serve &
    scripts/seed-demo.py            # FEEDME_URL is http://localhost:3000 unless set

The content is in the workspace's language (`--language` of `admin init`), or in the one that
`--language en`, `pt-BR` or `es` asks for here. A workspace cannot be made in Spanish, so there the
script also renames the columns. On purpose, some of it is hard on a layout: long titles, words that do not break, wide tables and code, empty columns. One claim runs out a minute
after the script ends, and the others last four hours. The API gives everything the current time.

`--small` is a calm board instead, for recordings (scripts/video/): a few cards in the default columns,
three agents named after what they do, no files, and nobody working yet.
"""

import argparse
import importlib
import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request

sys.dont_write_bytecode = True  # Nothing is left beside the script.

URL = os.environ.get("FEEDME_URL", "http://localhost:3000").rstrip("/") + "/api/v1"
HOLD = 4 * 60 * 60
CONTENT = {"en": "demo_content.en", "pt-BR": "demo_content.pt_br", "es": "demo_content.es"}


class Client:
    def __init__(self, token, workspace=None):
        self.token = token
        self.workspace = workspace

    def attach(self, path, name, content):
        """Sends a file to a card or a page, and returns how a text names it."""
        path = f"{path}/attachments?name={urllib.parse.quote(name)}"
        return f"attachment:{self('POST', path, content=content)['id']}"

    def __call__(self, method, path, body=None, content=None):
        prefix = f"/workspaces/{self.workspace}" if self.workspace else ""
        request = urllib.request.Request(
            URL + prefix + urllib.parse.quote(path, safe="/?=&%"),
            method=method,
            data=content if body is None else json.dumps(body).encode(),
            headers={"Authorization": f"Bearer {self.token}", "Content-Type": "application/json"},
        )
        try:
            with urllib.request.urlopen(request) as response:
                text = response.read()
        except urllib.error.HTTPError as error:
            sys.exit(f"{method} {path}: {error.code} {error.read().decode()}")
        except urllib.error.URLError as error:
            sys.exit(f"cannot reach {URL}: {error.reason}")
        return json.loads(text) if text else None


# ---- What there is ----
#
# Its texts are in demo_content/, a file for each language, under the same keys.

# (page, its parent). A page without a place in the tree has "loose" for its parent.
PAGES = [
    ("inicio", None),
    ("arquitetura", None),
    ("eventos", "arquitetura"),
    ("banco", "arquitetura"),
    ("busca", "arquitetura"),
    ("sinonimos", "busca"),
    ("operacao", None),
    ("deploy", "operacao"),
    ("alertas", "operacao"),
    ("frete", "operacao"),
    ("decisoes", None),
    ("sem-app", "decisoes"),
    ("pagamento", "decisoes"),
    ("glossario", None),
    ("antigo", "operacao"),
    ("carga", "loose"),
    ("incidente", "loose"),
    ("acessibilidade", "loose"),
    ("concorrentes", "loose"),
]

# A card that is "done" was claimed and completed by its agent; one that is "held" is being worked on; the
# claim of one that "lapses" runs out.
CARDS = {
    "pix": {"priority": "high", "held": "web", "pages": ["eventos", "pagamento"]},
    "legado": {"priority": "urgent", "held": "legacy"},
    "indice": {"priority": "high", "held": "api", "column": "review", "pages": ["carga", "banco"]},
    "leitor": {"priority": "high", "lapses": "qa", "column": "review", "pages": ["acessibilidade"]},
    "etiqueta": {"assignee": "api", "column": "doing", "pages": ["frete"]},
    "avisos": {"priority": "medium", "assignee": "web", "blocked_by": ["etiqueta"]},
    "rastreio": {"blocked_by": ["etiqueta", "avisos"]},
    "conciliacao": {"priority": "medium", "blocked_by": ["pix"]},
    "fotos": {"priority": "high", "blocked_by": ["legado"], "pages": ["concorrentes"]},
    "devolucao": {"priority": "medium"},
    "isbn": {"assignee": "api"},
    "carrinho": {"priority": "urgent"},
    "cupom": {},
    "lista": {"priority": "low"},
    "mapa": {"priority": "low"},
    "erro404": {},
    "variavel": {"blocked_by": ["legado"]},
    "backup": {"priority": "medium", "pages": ["alertas"]},
    "estoque": {"priority": "high", "done": "api"},
    "webhook": {"priority": "urgent", "done": "api", "pages": ["incidente", "eventos"]},
    "carga": {"done": "qa", "pages": ["carga"]},
    "auditoria": {"done": "qa", "pages": ["acessibilidade"]},
    "acentos": {"done": "api", "pages": ["busca"]},
    "sinonimos": {"done": "api", "pages": ["sinonimos", "busca"]},
    "cep": {"done": "api", "pages": ["frete"]},
    "escuro": {"priority": "low", "done": "web"},
    "instalar": {"done": "web", "pages": ["sem-app"]},
    "imagens": {"done": "web"},
    "logs": {"priority": "high", "done": "api"},
    "fumaca": {"done": "qa", "pages": ["deploy"]},
    "ftp": {"done": "legacy", "pages": ["antigo"], "archived": True},
    "vps": {"priority": "medium", "second_board": True, "pages": ["banco"]},
    "metricas": {"second_board": True},
    "certificado": {"assignee": "api", "second_board": True},
}

# ---- Files ----
#
# The images are in demo_content/images/, and the log is made up.
IMAGES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "demo_content", "images")


def image(name):
    with open(os.path.join(IMAGES, name), "rb") as file:
        return file.read()


def log():
    lines = [
        f"2026-12-21T09:{n // 60:02}:{n % 60:02}Z INFO search q={n % 17} rows={n * 7 % 90} ms={60 + n * 13 % 48}"
        for n in range(900)
    ]
    return "\n".join(lines).encode()


# ---- The canvas ----

FRAMES = os.path.join(os.path.dirname(IMAGES), "frames")

# frame: its file, who publishes it, its size, and the card it is linked to.
SCREENS = {
    "checkout": ("checkout.html", "web", (1280, 720), "pix"),
    "product": ("product.html", "web", (390, 720), None),
    "sales": ("sales.html", "api", (980, 560), None),
    "flow": ("flow.svg", "api", (900, 460), "estoque"),
    "shipping": ("shipping.html", "qa", (460, 470), "etiqueta"),
}
# Side by side, in two rows.
PLACES = {"checkout": (0, 0), "product": (1360, 0), "sales": (0, 820), "flow": (1060, 820), "shipping": (1830, 0)}
# What the checkout looked like in the versions before the last one: another colour, and another order.
BEFORE = [("#1f3a5f", "#4a4a4a"), ("#e4572e", "#1f3a5f")]

# On the checkout: where, on which of its versions, who says it and who answers, and whether that settled it.
THREADS = {
    "colour": ((0.36, 0.52), 2, ("qa", "web"), True),
    "fields": ((0.12, 0.4), 2, ("qa",), False),
    "voucher": ((0.88, 0.6), 3, ("qa", "api"), False),
    "names": (None, 3, ("api",), False),
}


def frame_body(text, name):
    with open(os.path.join(FRAMES, name), encoding="utf-8") as file:
        body = file.read()
    for key, word in text.CANVAS["words"].items():
        body = body.replace("{{" + key + "}}", word)
    return body


def publish_canvas(clients, text, keys):
    said = text.CANVAS
    web = clients["web"]
    old = web("POST", "/canvases", {"name": said["old"]})["id"]
    web("PATCH", f"/canvases/{old}", {"archived": True})
    web("POST", "/canvases", {"name": said["ideas"]})
    canvas = web("POST", "/canvases", {"name": said["canvas"]})["id"]
    for frame, (file, agent, (width, height), card) in SCREENS.items():
        client, body = clients[agent], frame_body(text, file)
        *before, last = said["summaries"][frame]
        drafts = [body.replace(*BEFORE[number]) for number in range(len(before))]
        x, y = PLACES[frame]
        new = {
            "title": said["titles"][frame], "kind": file.rsplit(".")[-1], "body": (drafts + [body])[0],
            "summary": (before + [last])[0], "x": x, "y": y, "width": width, "height": height,
        }
        if card:
            new["card"] = keys[card]
        made = client("POST", f"/canvases/{canvas}/frames", new)
        for number, summary in enumerate((before + [last])[1:], 1):
            version = {"base_version": number, "body": (drafts + [body])[number], "summary": summary}
            client("POST", f"/frames/{made['id']}/versions", version)
        if frame == "checkout":
            talk_about(clients, said["threads"], f"/frames/{made['id']}/comments")


def talk_about(clients, said, comments):
    for name, (point, version, (first, *others), resolved) in THREADS.items():
        opening, *answers = said[name]
        new = {"body": opening, "version": version}
        if point:
            new["x"], new["y"] = point
        thread = clients[first]("POST", comments, new)["id"]
        for who, answer in zip(others, answers, strict=True):
            clients[who]("POST", comments, {"body": answer, "reply_to": thread, "resolve": resolved})


def attach_files(clients, text, keys, slugs):
    web, api, qa = clients["web"], clients["api"], clients["qa"]
    pix, indice, carga = f"/cards/{keys['pix']}", f"/cards/{keys['indice']}", f"/pages/{slugs['carga']}"
    shot = web.attach(pix, text.FILES["checkout"], image(text.CHECKOUT))
    web("POST", f"{pix}/comments", {"body": f"{text.FILES['checkout_comment']}\n\n![{text.FILES['checkout_alt']}]({shot})"})
    api.attach(indice, text.FILES["chart"], image("load.png"))
    api.attach(indice, "search.log", log())
    chart = qa.attach(carga, text.FILES["chart"], image("load.png"))
    qa.attach(carga, "search.log", log())
    version = qa("GET", carga)["version"]
    shown = f"![{text.FILES['chart_alt']}]({chart})"
    qa("PATCH", carga, {"base_version": version, "append": shown, "summary": text.FILES["chart_summary"]})


# With --small.
SMALL_AGENTS = {"api": "api-agent", "web": "web-agent", "qa": "docs-agent"}
SMALL_PAGES = ["decisoes", "sem-app", "glossario"]
SMALL_CARDS = ["cupom", "backup", "escuro", "acentos"]


def seed_small(admin, text):
    clients = {}
    for agent, name in SMALL_AGENTS.items():
        admin("POST", "/agents", {"name": name, "role": "member"})
        secret = admin("POST", f"/agents/{name}/tokens", {"label": "demo"})["secret"]
        clients[agent] = Client(secret, admin.workspace)
    slugs = {}
    for key in SMALL_PAGES:
        new = {**text.PAGES[key], "parent": slugs.get(dict(PAGES)[key])}
        slugs[key] = clients["qa"]("POST", "/pages", new)["slug"]
    for name in SMALL_CARDS:
        new = {field: text.CARDS[name][field] for field in ("title", "labels")}
        worker = clients.get(CARDS[name].get("done"))
        key = (worker or admin)("POST", "/cards", new)["key"]
        if worker:
            worker("POST", "/cards/claim", {"card": key})
            worker("POST", f"/cards/{key}/complete")
    print(f"{admin.workspace}: {len(SMALL_CARDS)} cards, {len(SMALL_PAGES)} pages, {len(SMALL_AGENTS)} agents")


def main():
    parser = argparse.ArgumentParser(description="Fills a workspace with a believable project.")
    parser.add_argument("--language", choices=CONTENT, help="of the content [default: the workspace's]")
    parser.add_argument("--small", action="store_true", help="a few cards and pages, for a recording")
    arguments = parser.parse_args()
    language = arguments.language
    token = os.environ.get("FEEDME_TOKEN")
    if not token:
        sys.exit("set FEEDME_TOKEN to an admin agent's token")
    workspace = Client(token)("GET", "/me")["workspace"]
    admin = Client(token, workspace)
    language = language or admin("GET", "")["language"]
    text = importlib.import_module(CONTENT[language])
    if admin("GET", "/cards?limit=1")["items"] or admin("GET", "/pages?limit=1")["items"]:
        sys.exit(f"{workspace} already has content: use a new workspace")
    main_board = admin("GET", "/boards")["items"][0]
    if arguments.small:
        return seed_small(admin, text)

    known = {agent["name"] for agent in admin("GET", "/agents?limit=100")["items"]}
    clients = {}
    for agent, name in text.AGENTS.items():
        if name not in known:
            admin("POST", "/agents", {"name": name, "role": "member"})
        secret = admin("POST", f"/agents/{name}/tokens", {"label": "demo"})["secret"]
        clients[agent] = Client(secret, workspace)
    api, web, qa, _ = clients.values()

    # By id, since the names are in the workspace's language.
    columns = {column["kind"]: column["id"] for column in main_board["columns"]}

    def add_column(name, kind, after):
        new = {"name": name, "kind": kind, "place": {"after": after}}
        return admin("POST", f"/boards/{main_board['id']}/columns", new)["id"]

    columns["review"] = add_column(text.REVIEW, "doing", columns["doing"])
    add_column(text.WAITING, "todo", columns["todo"])
    admin("POST", "/boards", {"name": text.SECOND_BOARD})

    slugs = {}
    writers = [api, web, qa]
    for number, (key, parent) in enumerate(PAGES):
        where = {"place": "loose"} if parent == "loose" else {"parent": slugs.get(parent)}
        slugs[key] = writers[number % 3]("POST", "/pages", {**text.PAGES[key], **where})["slug"]

    people = [m["display_name"] for m in admin("GET", "/members?limit=100")["items"]]
    keys = {}
    for name, card in CARDS.items():
        new = {field: value for field, value in text.CARDS[name].items() if field != "comments"}
        if "priority" in card:
            new["priority"] = card["priority"]
        if "assignee" in card:
            new["assignee"] = text.AGENTS[card["assignee"]]
        if "column" in card:
            new["column"] = columns[card["column"]]
        if card.get("second_board"):
            new["board"] = text.SECOND_BOARD
        author = clients.get(card.get("done") or card.get("held") or card.get("assignee"), admin)
        keys[name] = author("POST", "/cards", new)["key"]
    if people:
        for name in ("cupom", "devolucao"):
            admin("PATCH", f"/cards/{keys[name]}", {"assignee": people[0]})

    for name, card in CARDS.items():
        key = keys[name]
        for blocker in card.get("blocked_by", []):
            admin("PUT", f"/cards/{key}/blockers/{keys[blocker]}")
        worker = card.get("done") or card.get("held") or card.get("lapses")
        for page in card.get("pages", []):
            clients.get(worker, admin)("PUT", f"/cards/{key}/pages/{slugs[page]}")
        if worker:
            lease = 60 if card.get("lapses") else HOLD
            clients[worker]("POST", "/cards/claim", {"card": key, "lease_seconds": lease})
        for author, body in text.CARDS[name].get("comments", []):
            clients[author]("POST", f"/cards/{key}/comments", {"body": body})
        if card.get("done"):
            clients[worker]("POST", f"/cards/{key}/complete")
        if card.get("archived"):
            admin("PATCH", f"/cards/{key}", {"archived": True})

    # A few pages change, so that there are versions to compare.
    for client, key, base, change in [
        (qa, "alertas", 1, "shorter_title"),
        (api, "eventos", 1, "retries"),
        (web, "eventos", 2, "dead_queue"),
        (api, "glossario", 1, "one_more_word"),
    ]:
        client("PATCH", f"/pages/{slugs[key]}", {"base_version": base, **text.EDITS[change]})
    api("POST", "/pages", {**text.REPORT, "place": "loose", "card": keys["estoque"]})
    attach_files(clients, text, keys, slugs)
    publish_canvas(clients, text, keys)
    admin("POST", f"/pages/{slugs['antigo']}/archive")

    print(f"{workspace}: {len(CARDS)} cards on 2 boards, {len(PAGES) + 1} pages, a canvas with {len(SCREENS)} frames, {len(text.AGENTS)} agents")


if __name__ == "__main__":
    main()
