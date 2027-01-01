#!/usr/bin/env python3
"""Records what a released feedme made and answered, for tests/released.rs. Standard library only, on x86_64 Linux.

    scripts/record-release.py v1.0.0     # once a release is out: add its checksum below first, and commit the result

It downloads the release's own binary, checks it against the checksum below, and uses it as people and agents do:
`feedme admin`, the API, MCP and a comment from the web, with an antivirus of its own for 1.2.0 and later. tests/released/<version>/ then has:

    feedme.db.gz               the database it left behind, up to 1.x
    platform.db.gz             from 2.0.0 on instead, what `feedme admin backup` copies of it:
    workspaces/<id>.db.gz      the platform's file, and one for each workspace
    journal.json.gz            every request, in order, with its answer; the tokens; and the files, if it had any

The tests open those databases with today's code, and make the same requests again. It is all made up here, tokens
included. Being compressed, scripts/guard.py cannot read them and refuses them: look yourself before you add the version
to .guard-exceptions. This prints what is in them, for `scripts/guard.sh text`, which may only find tokens, one-time codes and the ids of
tokens:

    scripts/record-release.py v1.0.0 --show > it && scripts/guard.sh text it

`--binary target/debug/feedme` records that one instead, to try a change of this script; do not commit it.
"""

import argparse
import base64
import contextlib
import gzip
import hashlib
import http.client
import io
import json
import re
import socketserver
import sqlite3
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path

ASSET = "feedme-x86_64-unknown-linux-musl.tar.gz"
# From the SHA256SUMS of each release, whose attestation says who built it: docs/operations.md.
CHECKSUMS = {
    "v0.1.0": "ab2478995d7dedf25fd45c370dbd67d12bab9712fb16cc49c0e94ccd739c5672",
    "v1.0.0": "b0bea9b3e9ca7614b52231954bfe57ad7317c24c953bd1b0452dd8991ef1b820",
    "v1.1.0": "554b5bab0abbe5eeda8a0913c023eb106443eff6f2c175a27891426c6db25bee",
    "v1.2.0": "68373b3ec0fdde97e0f6b2640d91a4ed9b63dddb9966bd16a38d05e593ea2264",
    "v2.0.0": "3144d345e609e5a2784be21c6ab8a4f4a006a150fe1d5269c8aec5278f9d31c5",
    "v2.0.1": "d700126e2be5f5e326fdfe4c2cf90778d660ff0545e7beb6f932e33ba86027bc",
    "v2.0.2": "c2e601f0dad9876b65c21e69042e7f6ae2de0295585d5ea00064fb4aa76a2a01",
    "v2.0.3": "1f9bd886b12af0c842378bf5ec5bc7a7435b8864f4a1580a1c011126bc222933",
    "v2.0.4": "f432f4852569fa81d43d7cecf172cffd1aab45b03aa25da34c061981fbe2b7a2",
    "v2.1.0": "7c4c350ec765833df7bb341d99e1f43937b8453f13c28094c5dbc81b2e35e905",
    "v2.2.0": "57a84d85ed30fc736fcb77f59b0235b639fdff439f7265431c67c0d3285daf20",
    "v2.3.0": "45ad124feee5dbf7904c59fff9e61310690eaa86787e412b7195e59584134933",
    "v2.4.0": "8095ae6f18c8c5a22246d0f0a51f44e930c7714db67760767b74fd3a0411ace0",
    "v2.4.1": "57026c094aa65680b2f78581c82173d342a96c637ccb63adab70214eb59cd48d",
    "v2.4.2": "583c290ce4fc87f725f29112f157bd3c9c1aa3ef58f040c145d100509e1406c5",
}
OUT = Path(__file__).resolve().parent.parent / "tests" / "released"
PASSWORD = "correct horse battery"
PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
)
# What a frame shows is code that somebody wrote: here, a little of each kind.
SCREEN = """<!doctype html>
<meta charset="utf-8">
<title>Login</title>
<style>body { font: 16px sans-serif }</style>
<h1>Entrar</h1>
<button onclick="this.textContent = '…'">Entrar</button>
<script>document.body.dataset.ready = "1"</script>
"""
CHART = '<svg viewBox="0 0 10 10"><rect width="3" height="8"/><rect x="4" width="3" height="5"/></svg>'


def download(version, folder):
    if version not in CHECKSUMS:
        sys.exit(f"add the checksum of {version} to CHECKSUMS first, from the SHA256SUMS of its release")
    url = f"https://github.com/Cluxnei/feedme/releases/download/{version}/{ASSET}"
    with urllib.request.urlopen(url) as response:
        archive = response.read()
    found = hashlib.sha256(archive).hexdigest()
    if found != CHECKSUMS[version]:
        sys.exit(f"{url} is {found}, and not what was released: {CHECKSUMS[version]}")
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        binary = tar.extractfile("feedme").read()
    path = folder / "feedme"
    path.write_bytes(binary)
    path.chmod(0o700)
    return path


# What the antivirus below finds. Nothing that a real one would.
INFECTED = b"feedme record-release: pretend that this is infected"


class Clamd(socketserver.StreamRequestHandler):
    """As much of ClamAV's protocol as feedme speaks."""

    def handle(self):
        command = b""
        while not command.endswith(b"\0"):
            command += self.rfile.read(1) or b"\0"
        if command == b"zPING\0":
            return self.wfile.write(b"PONG\0")
        content = b""
        while size := int.from_bytes(self.rfile.read(4), "big"):
            content += self.rfile.read(size)
        found = b"Feedme.Test FOUND" if INFECTED in content else b"OK"
        self.wfile.write(b"stream: " + found + b"\0")


@contextlib.contextmanager
def antivirus():
    with socketserver.ThreadingTCPServer(("127.0.0.1", 0), Clamd) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            yield f"127.0.0.1:{server.server_address[1]}"
        finally:
            server.shutdown()


class Server:
    """The release, running, and the journal of what it was asked."""

    def __init__(self, binary, folder, version):
        self.version, self.clamav = version, None
        self.binary, self.database = binary, folder / "feedme.db"
        self.tokens, self.journal, self.banned = {}, [], []

    def admin(self, *arguments):
        command = [self.binary, "admin", "--db", self.database, *arguments]
        done = subprocess.run(command, input=PASSWORD + "\n", text=True, capture_output=True)
        if done.returncode:
            sys.exit(f"{arguments}: {done.stderr}")
        return done.stdout

    @contextlib.contextmanager
    def running(self):
        command = [self.binary, "serve", "--db", self.database, "--listen", "127.0.0.1:0"]
        environment = {"RUST_LOG": "info", "NO_COLOR": "1"}
        if self.clamav:
            environment["FEEDME_CLAMAV"] = self.clamav
        process = subprocess.Popen(command, stdout=subprocess.PIPE, text=True, env=environment)
        try:
            self.address = process.stdout.readline().split("http://")[1].strip()
            yield
        finally:
            process.terminate()
            process.wait(10)

    def send(self, method, path, body=None, headers=None):
        connection = http.client.HTTPConnection(self.address, timeout=10)
        connection.request(method, path, body, headers or {})
        response = connection.getresponse()
        return response, response.read()

    def has_files(self):
        """Whether it is 1.1.0 or later. Asked apart from the journal, which is of what each release can do."""
        headers = {"Authorization": f"Bearer {self.tokens['maestro']}"}
        response, _ = self.send("GET", "/api/v1/workspaces/casa/attachments", headers=headers)
        return response.status == 200

    def refused_file(self, who, path, content):
        """Attaches what is not taken. Not for the journal: no sample of a refused file goes into the repository."""
        headers = {"Authorization": f"Bearer {self.tokens[who]}"}
        response, text = self.send("POST", "/api/v1" + path, content, headers)
        if not 400 <= response.status < 500:
            sys.exit(f"{who} {path}: {response.status}, not refused: {text.decode()}")

    def introduce(self, who):
        """A client says its name when it connects to MCP. Its answer has the version, which no replay has."""
        headers = {
            "Authorization": f"Bearer {self.tokens[who]}",
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
        }
        client = {"name": "record-release", "version": "1"}
        params = {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client}
        message = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params})
        response, text = self.send("POST", "/mcp", message, headers)
        if response.status != 200:
            sys.exit(f"{who} cannot connect to MCP: {response.status} {text.decode()}")

    def wait_for_counts(self):
        """The server counts what happened from the events when it starts, and then only every minute."""
        tables = ["overview_read", "overview_work", "overview_agent_steps", "overview_days"]
        deadline = time.monotonic() + 30
        database = self.database.with_name("platform.db") if self.version >= (2, 0) else self.database
        with contextlib.closing(sqlite3.connect(database)) as db:
            while not all(db.execute(f"SELECT 1 FROM {table}").fetchone() for table in tables):
                if time.monotonic() > deadline:
                    sys.exit("the overview was not counted")
                time.sleep(0.1)

    def call(self, who, method, path, body=None, status=200, content=None, final=False):
        """Asks the API as an agent. Another status than the expected one means that this script is wrong."""
        headers = {"Authorization": f"Bearer {self.tokens[who]}", "Content-Type": "application/json"}
        sent = content if content is not None else None if body is None else json.dumps(body)
        response, text = self.send(method, "/api/v1" + urllib.parse.quote(path, safe="/?=&%"), sent, headers)
        if response.status != status:
            sys.exit(f"{who} {method} {path}: {response.status}, not {status}: {text.decode()}")
        answer = json.loads(text) if text else None
        entry = {"as": who, "method": method, "path": path, "body": body, "status": status, "answer": answer}
        if content is not None:
            entry["content"] = base64.b64encode(content).decode()
        if final:
            entry["final"] = True
        self.journal.append(entry)
        return answer

    def tool(self, who, name, arguments, refused=False, method="tools/call"):
        """Asks the MCP server, as the clients of its older revision do."""
        params = {"name": name, "arguments": arguments} if method == "tools/call" else {}
        headers = {
            "Authorization": f"Bearer {self.tokens[who]}",
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
            "MCP-Protocol-Version": "2025-06-18",
        }
        message = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
        response, text = self.send("POST", "/mcp", message, headers)
        answer = json.loads(text)
        if response.status != 200 or "error" in answer or answer["result"].get("isError", False) != refused:
            sys.exit(f"{who} {name}: {response.status} {text.decode()}")
        entry = {"as": who, "tool": name, "arguments": arguments, "refused": refused, "answer": answer["result"]}
        self.journal.append(entry if method == "tools/call" else {"tools": answer["result"]["tools"]})

    def comment_as_a_person(self, username, path, body, next_to=None):
        """Through the login page and the form, as in a browser."""
        cookies = {}

        def send(method, path, form=None):
            headers = {"Cookie": "; ".join(f"{name}={value}" for name, value in cookies.items())}
            if form:
                headers["Content-Type"] = "application/x-www-form-urlencoded"
            response, text = self.send(method, path, form and urllib.parse.urlencode(form), headers)
            for cookie in response.msg.get_all("Set-Cookie") or []:
                name, _, value = cookie.split(";")[0].partition("=")
                cookies[name] = value
            return response, text.decode()

        def csrf(page):
            return re.search(r'name="csrf" value="([^"]+)"', page)[1]

        _, page = send("GET", "/login")
        form = {"csrf": csrf(page), "username": username, "password": PASSWORD, "next": next_to or path}
        response, _ = send("POST", "/login", form)
        if response.status != 303 or response.getheader("Location") != (next_to or path):
            sys.exit(f"{username} cannot log in: {response.status}")
        _, page = send("GET", path)
        response, _ = send("POST", path, {"csrf": csrf(page), "body": body})
        if response.status != 303:
            sys.exit(f"{username} cannot comment: {response.status}")


def fill(s):
    """Something of everything there is, with what is refused as well."""
    s.admin("init", "--username", "ana", "--display-name", "Ana Líma", "--workspace", "casa")
    s.admin("create-user", "--username", "rui", "--workspace", "casa", "--role", "viewer")
    s.admin("create-workspace", "--slug", "loja", "--as", "ana")
    for workspace, name, role in [("casa", "maestro", "admin"), ("loja", "vendas", "admin")]:
        printed = s.admin("create-agent", "--workspace", workspace, "--name", name, "--role", role, "--as", "ana")
        s.tokens[name] = re.search(r"fdm_\S+", printed)[0]

    with antivirus() if s.version >= (1, 2) else contextlib.nullcontext() as s.clamav:
        with s.running():
            write(s)
            # Again at the end, when nothing changes any more: what an upgrade has to find as it was.
            read(s)
        if s.version >= (1, 2):
            with s.running():
                s.wait_for_counts()


def write(s):
    casa = "/workspaces/casa"

    def call(who, method, path, body=None, status=200, **more):
        return s.call(who, method, casa + path, body, status, **more)

    # Agents and tokens.
    for name, role in [("codex", "member"), ("claude", "member"), ("olheiro", "viewer"), ("antigo", "member")]:
        call("maestro", "POST", "/agents", {"name": name, "role": role}, 201)
        s.tokens[name] = call("maestro", "POST", f"/agents/{name}/tokens", {"label": "laptop"}, 201)["secret"]
    spare = call("maestro", "POST", "/agents/codex/tokens", {"label": "lost"}, 201)["id"]
    call("maestro", "DELETE", f"/agents/codex/tokens/{spare}", status=204)
    call("maestro", "PATCH", "/agents/antigo", {"role": "viewer"})
    call("maestro", "DELETE", "/agents/antigo", status=204)
    call("maestro", "PATCH", "", {"name": "Casa da Ana"})
    call("maestro", "POST", "/agents", {"name": "codex", "role": "member"}, 409)
    call("maestro", "POST", "/agents", {"name": "Not A Name", "role": "member"}, 422)
    call("codex", "POST", "/agents", {"name": "mine", "role": "member"}, 403)
    s.call("codex", "GET", "/workspaces/loja", status=404)
    s.call("antigo", "GET", "/me", status=401)

    # Boards and columns.
    board = call("maestro", "GET", "/boards")["items"][0]
    columns = {column["kind"]: column["id"] for column in board["columns"]}
    call("maestro", "PUT", "/card-prefix", {"prefix": "CASA"})
    review = {"name": "Review", "kind": "doing", "place": {"after": columns["doing"]}}
    call("maestro", "POST", f"/boards/{board['id']}/columns", review, 201)
    call("maestro", "PATCH", f"/boards/{board['id']}/columns/Review", {"name": "In review"})
    call("maestro", "POST", f"/boards/{board['id']}/columns", {"name": "Someday", "kind": "todo"}, 201)
    call("maestro", "DELETE", f"/boards/{board['id']}/columns/Someday", status=204)
    call("maestro", "DELETE", f"/boards/{board['id']}/columns/{columns['done']}", status=409)
    call("maestro", "POST", "/boards", {"name": "Garden"}, 201)
    call("maestro", "PATCH", "/boards/Garden", {"name": "The garden"})

    # Pages: a tree, links that lead somewhere and one that does not, versions, a slug that changed, archived ones.
    def page(who, title, body, **more):
        return call(who, "POST", "/pages", {"title": title, "body": body, **more}, 201)["slug"]

    start = page("codex", "Início", "Welcome. See [[arquitetura]] and [[not-yet|a page to come]].\n\n<b>not bold</b>")
    design = page("codex", "Arquitetura", "## Storage\n\nSQLite.\n\n## Search\n\nFTS5, *ação* → acao.\n", parent=start)
    page("claude", "Fila", "```rust\nfn main() {}\n```\n\n| a | b |\n|---|---|\n| 1 | 🚀 |", parent=design, labels=["api", "dúvida"])
    page("claude", "Relatório de carga", "p99: 12 ms", place="loose", slug="load-report")
    page("codex", "Velha", "Kept for the record.", parent=start)
    page("codex", "Mais velha", "Under it.", parent="velha")
    call("codex", "PATCH", f"/pages/{design}", {"base_version": 1, "append": "## Backups\n\nEvery night."})
    call("claude", "PATCH", f"/pages/{design}", {"base_version": 2, "replace": {"old": "SQLite.", "new": "SQLite, one file."}})
    call("claude", "PATCH", f"/pages/{design}", {"base_version": 3, "section": {"heading": "Search", "body": "FTS5."}, "summary": "shorter"})
    call("codex", "PATCH", f"/pages/{design}", {"base_version": 4, "title": "Arquitetura do sistema"})
    call("codex", "PATCH", f"/pages/{design}", {"base_version": 1, "body": "lost"}, 409)
    call("codex", "PATCH", f"/pages/{design}", {"base_version": 5, "replace": {"old": "absent", "new": "x"}}, 422)
    call("codex", "POST", f"/pages/{start}/versions/1/restore", {"base_version": 1, "summary": "nothing"})
    call("codex", "PATCH", "/pages/fila", {"base_version": 1, "body": "New text"})
    call("codex", "POST", "/pages/fila/versions/1/restore", {"base_version": 2, "summary": "back"})
    call("codex", "PUT", "/pages/fila/slug", {"slug": "queue"})
    call("codex", "PUT", "/pages/queue/labels", {"labels": ["API", "fila"]})
    call("codex", "POST", "/pages/queue/move", {"place": "wiki", "parent": start, "position": 0})
    call("codex", "POST", "/pages/velha/archive")
    call("codex", "PATCH", "/pages/velha", {"base_version": 1, "body": "x"}, 409)
    call("olheiro", "POST", "/pages", {"title": "No", "body": ""}, 403)
    call("codex", "GET", "/pages/nowhere", status=404)

    # Cards.
    def card(who, title, **more):
        return call(who, "POST", "/cards", {"title": title, **more}, 201)["key"]

    login = card("codex", "Limit login attempts", description="See [[queue]].\n\n- [ ] by address\n- [x] by name", labels=["api"], priority="high")
    schema = card("maestro", "Migração do esquema", assignee="codex", blocked_by=[login])
    search = card("claude", "Buscar sem acento", labels=["busca", "api"], priority="urgent", column="In review")
    done = card("claude", "Ship it", priority="low")
    gone = card("codex", "Nobody wants this")
    garden = card("maestro", "Water the plants", board="The garden", assignee="ana")
    call("codex", "PATCH", f"/cards/{login}", {"version": 1, "title": "Limit the attempts to log in", "priority": "urgent"})
    call("codex", "PATCH", f"/cards/{login}", {"version": 1, "title": "lost"}, 409)
    call("codex", "PATCH", f"/cards/{login}", {"nonsense": 1}, 400)
    call("codex", "PATCH", f"/cards/{search}", {"place": "top"})
    call("codex", "PATCH", f"/cards/{garden}", {"column": "Nowhere"}, 404)
    call("codex", "PUT", f"/cards/{garden}/blockers/{schema}")
    call("codex", "PUT", f"/cards/{login}/blockers/{garden}", status=409)
    call("codex", "DELETE", f"/cards/{garden}/blockers/{schema}")
    call("codex", "PATCH", f"/cards/{gone}", {"archived": True})
    call("claude", "POST", "/cards/claim", {"card": done})
    call("codex", "POST", "/cards/claim", {"card": done}, 409)
    call("codex", "POST", f"/cards/{done}/complete", status=409)
    call("claude", "POST", f"/cards/{done}/heartbeat")
    call("claude", "POST", f"/cards/{done}/complete")
    call("claude", "POST", "/cards/claim", {"card": search})
    call("claude", "POST", f"/cards/{search}/release")
    # Held to the end.
    call("codex", "POST", "/cards/claim", {"label": "busca", "lease_seconds": 14400})
    call("claude", "PATCH", f"/cards/{search}", {"title": "not yours"}, 409)
    call("olheiro", "POST", f"/cards/{login}/comments", {"body": "no"}, 403)
    said = call("codex", "POST", f"/cards/{login}/comments", {"body": "Started. **Bold**, `code`, [[queue]]"}, 201)["id"]
    call("codex", "PATCH", f"/cards/{login}/comments/{said}", {"body": "Started, then stopped."})
    call("claude", "PATCH", f"/cards/{login}/comments/{said}", {"body": "not mine"}, 403)
    call("codex", "GET", "/cards?limit=many", status=400)
    call("codex", "GET", "/cards?cursor=nonsense", status=400)

    # Pages of cards. v0.1.0 has them too.
    call("claude", "PUT", f"/cards/{search}/pages/load-report")
    call("claude", "PUT", f"/cards/{login}/pages/queue")
    call("claude", "DELETE", f"/cards/{login}/pages/queue")
    page("codex", "Postmortem", "What happened.", place="loose", card=login)

    # The same through MCP.
    s.tool("codex", None, None, method="tools/list")
    s.tool("codex", "overview", {})
    s.tool("codex", "create_card", {"title": "From MCP", "priority": "medium", "labels": ["mcp"], "blocked_by": [login], "place": "top"})
    mcp = call("codex", "GET", "/cards?label=mcp")["items"][0]["key"]
    s.tool("codex", "update_card", {"card": mcp, "version": 1, "title": "Made with MCP", "column": "In review"})
    s.tool("codex", "update_card", {"card": mcp, "version": 1, "title": "lost"}, refused=True)
    s.tool("codex", "update_card", {"card": mcp, "remove_blocker": login})
    s.tool("codex", "comment_on_card", {"card": mcp, "body": "A comment from MCP"})
    s.tool("codex", "claim_card", {"card": mcp, "lease_seconds": 600})
    s.tool("codex", "update_claim", {"card": mcp, "action": "heartbeat"})
    s.tool("codex", "update_claim", {"card": mcp, "action": "complete"})
    s.tool("claude", "claim_card", {"card": search}, refused=True)
    s.tool("codex", "get_card", {"card": mcp, "comments": 5})
    s.tool("codex", "list_cards", {"kind": "todo", "ready": True, "limit": 3})
    s.tool("codex", "create_page", {"title": "MCP notes", "body": "# One\n\ntext", "loose": True, "labels": ["mcp"]})
    s.tool("codex", "edit_page", {"page": "mcp-notes", "base_version": 1, "append": "more"})
    s.tool("codex", "edit_page", {"page": "mcp-notes", "base_version": 1, "append": "lost"}, refused=True)
    s.tool("codex", "edit_page", {"page": "mcp-notes", "base_version": 2, "restore": 1})
    s.tool("codex", "organize_page", {"page": "mcp-notes", "slug": "notes-of-mcp"})
    s.tool("codex", "organize_page", {"page": "notes-of-mcp", "labels": ["notes"]})
    s.tool("codex", "read_page", {"page": "notes-of-mcp", "outline": True})
    s.tool("codex", "read_page", {"page": "notes-of-mcp", "diff_from": 2})
    s.tool("codex", "list_pages", {"loose": True})
    s.tool("codex", "search", {"query": "mcp", "kind": "page"})
    s.tool("codex", "activity", {"card": mcp, "limit": 5})
    s.tool("olheiro", "comment_on_card", {"card": mcp, "body": "no"}, refused=True)

    # What came with 1.1.0: files, one-time codes, reports, archived boards, and what an operator does about abuse.
    if s.has_files():
        call("codex", "POST", f"/cards/{login}/attachments?name=dot.png", content=PNG, status=201)
        call("codex", "POST", "/pages/load-report/attachments?name=notes.txt", content=b"p99\n", status=201)
        removed = call("codex", "POST", f"/cards/{login}/attachments?name=old.txt", content=b"old", status=201)["id"]
        call("codex", "DELETE", f"/attachments/{removed}", status=204)
        call("maestro", "POST", "/agents/claude/codes", status=201)
        call("olheiro", "POST", "/reports", {"type": "card", "id": login, "reason": "It is an advertisement"}, 201)
        call("codex", "POST", "/boards", {"name": "Attic"}, 201)
        call("codex", "PATCH", "/boards/Attic", {"archived": True})
        s.admin("create-user", "--username", "mallory")
        s.admin("ban", "mallory", "--reason", "Spam", "--note", "Twice", "--as", "ana")
        s.banned.append("mallory")

    # What came with 1.2.0: cards that cite others, addresses in any script, a release that goes back, and files
    # that are marked or refused.
    if s.version >= (1, 2):
        cites = card("claude", "Follow up", description=f"After {login}, and before {schema}. Not CASA-999 yet.")
        call("codex", "POST", f"/cards/{cites}/comments", {"body": f"Same cause as {search}."}, 201)
        page("claude", "Настройка сервера", f"Сначала {login}, потом {cites}. См. [[queue]].", place="loose")
        page("codex", "Addresses", "See [[настройка-сервера]].")
        call("codex", "GET", f"/cards/{login}/mentions")
        s.introduce("codex")
        s.tool("codex", "get_card", {"card": login})

        call("maestro", "POST", f"/boards/{board['id']}/columns", {"name": "Next", "kind": "todo"}, 201)
        queued = card("codex", "Back where it was", column="Next")
        call("claude", "POST", "/cards/claim", {"card": queued})
        call("claude", "POST", f"/cards/{queued}/release")
        call("claude", "GET", f"/cards/{queued}")

        files = f"/cards/{cites}/attachments"
        pdf = b"%PDF-1.4\n1 0 obj<</OpenAction<</S/JavaScript/JS(1)>>>>endobj\n%%EOF\n"
        marked = call("codex", "POST", f"{files}?name=form.pdf", content=pdf, status=201)
        web = call("codex", "POST", f"{files}?name=page.html", content=b"<html><body>hi</body></html>\n", status=201)
        script = call("codex", "POST", f"{files}?name=build.ps1", content=b"Write-Output built\n", status=201)
        if not (marked.get("marks") and web.get("marks")):
            sys.exit(f"the files are not marked: {marked} {web} {script}")
        # The first bytes of a Linux program, and nothing that runs.
        s.refused_file("codex", casa + f"{files}?name=tool", b"\x7fELF\x02\x01\x01\x00" + bytes(60))
        s.refused_file("codex", casa + f"{files}?name=notes.txt", INFECTED)
        report = {"type": "file", "id": marked["id"], "reason": "It asks for a password"}
        call("olheiro", "POST", "/reports", report, 201)

    # The other workspace, whose content is nobody's business here.
    s.call("vendas", "POST", "/workspaces/loja/cards", {"title": "Sell more"}, 201)
    s.call("vendas", "POST", "/workspaces/loja/pages", {"title": "Prices", "body": "secret queue"}, 201)

    # What came with 2.4.0. Before the other projects, while `casa` has one and need not be told which.
    frame = canvases(s, login, search) if s.version >= (2, 4) else None

    # What came with 2.3.0. Last of what is made: from here on `casa` has several projects, and has to be told which.
    if s.version >= (2, 3):
        projects(s, login)

    # People have no API, so the journal says what to do instead of a request.
    said = {"person": "ana", "card": login, "comment": "Obrigada! Vê o [[load-report]]."}
    s.comment_as_a_person("ana", f"/w/casa/cards/{login}", said["comment"])
    s.journal.append(said)
    if frame:
        said = {"person": "ana", "frame": frame, "x": 0.75, "y": 0.5, "comment": f"Aqui, como no {search}."}
        s.comment_as_a_person("ana", f"/w/casa/frames/{frame}/comments/at?x={said['x']}&y={said['y']}", said["comment"])
        s.journal.append(said)


def canvases(s, card, other):
    """Canvases, frames with their versions, and what is said on them. Returns a frame that takes comments."""

    def call(who, method, path, body=None, status=200):
        return s.call(who, method, "/workspaces/casa" + path, body, status)

    def frame(who, canvas, title, body, **more):
        new = {"title": title, "body": body, **more}
        return call(who, "POST", f"/canvases/{canvas}/frames", new, 201)["id"]

    def listed(canvas):
        return call("codex", "GET", f"/canvases/{canvas}/frames")["items"]

    canvas = call("codex", "POST", "/canvases", {"name": "Onboarding"}, 201)["slug"]
    login = frame("codex", canvas, "Login", SCREEN, width=390, height=844, summary="first try", card=card)
    chart = frame("claude", canvas, "Carga", CHART, kind="svg", x=-900, y=40)
    old = frame("codex", canvas, "Old login", SCREEN)
    call("codex", "POST", f"/canvases/{canvas}/frames", {"title": "No", "body": "<p>", "kind": "svg"}, 422)
    call("olheiro", "POST", f"/canvases/{canvas}/frames", {"title": "No", "body": SCREEN}, 403)

    # Versions: the whole body, a passage of it, one that is no longer current, nothing new, and an old one again.
    versions = f"/frames/{login}/versions"
    call("claude", "POST", versions, {"base_version": 1, "body": SCREEN + "<p>Esqueci a senha</p>\n", "summary": "a way back"})
    passage = {"old": "<h1>Entrar</h1>", "new": "<h1>Boas-vindas</h1>"}
    call("codex", "POST", versions, {"base_version": 2, "replace": passage})
    call("codex", "POST", versions, {"base_version": 1, "body": "lost"}, 409)
    call("codex", "POST", versions, {"base_version": 3, "replace": {"old": "Boas-vindas", "new": "Boas-vindas"}})
    call("codex", "POST", f"{versions}/1/restore", {"base_version": 3, "summary": "as it was"})

    call("codex", "PATCH", f"/frames/{login}", {"title": "Entrar", "x": 40, "y": -20, "width": 414, "height": 896})
    call("codex", "PUT", f"/cards/{other}/frames/{chart}")
    call("codex", "PUT", f"/cards/{card}/frames/{chart}")
    call("codex", "DELETE", f"/cards/{card}/frames/{chart}")

    # Comments, which are numbered: at a point, about all of the frame, answered, resolved and open again.
    comments = f"/frames/{login}/comments"

    def say(who, body, status=201, **more):
        return call(who, "POST", comments, {"body": body, **more}, status)

    point = say("maestro", "The button is **too low**.", x=0.5, y=0.9)["id"]
    say("codex", "Moving it up.", reply_to=point)
    whole = say("claude", f"Belongs to {card}. See [[queue]].", version=2)["id"]
    say("codex", "Done.", reply_to=whole, resolve=True)
    again = say("codex", "Contrast?", x=0.1, y=0.1)["id"]
    call("claude", "PATCH", f"{comments}/{again}", {"resolved": True})
    call("maestro", "PATCH", f"{comments}/{again}", {"resolved": False})
    call("codex", "PATCH", f"{comments}/{again}", {"body": "Is the contrast enough?"})
    call("claude", "PATCH", f"{comments}/{again}", {"body": "not mine"}, 403)
    say("olheiro", "no", 403)

    # Archived: a frame alone, and a canvas with what is in it.
    call("codex", "POST", f"/frames/{old}/comments", {"body": "Before it goes."}, 201)
    call("codex", "PATCH", f"/frames/{old}", {"archived": True})
    call("codex", "POST", f"/frames/{old}/versions", {"base_version": 1, "body": "x"}, 409)
    drafts = call("codex", "POST", "/canvases", {"name": "Drafts", "slug": "rascunhos"}, 201)["slug"]
    draft = frame("codex", drafts, "Sketch", SCREEN)
    call("codex", "PATCH", f"/canvases/{drafts}", {"name": "Rascunhos", "slug": "drafts"})
    call("codex", "PATCH", "/canvases/drafts", {"archived": True})
    call("codex", "POST", f"/frames/{draft}/comments", {"body": "too late"}, 409)

    # The same through MCP.
    s.tool("codex", "organize_canvas", {"name": "From MCP"})
    s.tool("codex", "publish_frame", {"canvas": "from-mcp", "title": "Settings", "body": SCREEN, "card": card})
    made = listed("from-mcp")[0]["id"]
    change = {"frame": made, "base_version": 1, "replace": passage, "summary": "a greeting"}
    s.tool("codex", "publish_frame", change)
    s.tool("codex", "publish_frame", change, refused=True)
    s.tool("codex", "publish_frame", {"frame": made, "base_version": 2, "restore": 1})
    s.tool("codex", "comment_on_frame", {"frame": made, "body": "A comment from MCP", "x": 0.2, "y": 0.3})
    comment = call("codex", "GET", f"/frames/{made}/comments")["items"][0]["id"]
    s.tool("codex", "comment_on_frame", {"frame": made, "comment": comment, "body": "Fixed", "resolved": True})
    s.tool("codex", "comment_on_frame", {"frame": made, "comment": comment, "resolved": False})
    s.tool("codex", "organize_canvas", {"frame": made, "x": 100, "y": 1000, "width": 800, "height": 600})
    s.tool("codex", "organize_canvas", {"frame": made, "link_card": other})
    s.tool("codex", "organize_canvas", {"frame": made, "unlink_card": other})
    s.tool("codex", "organize_canvas", {"canvas": "from-mcp", "name": "Made with MCP"})
    s.tool("codex", "read_canvas", {})
    s.tool("codex", "read_canvas", {"canvas": canvas})
    s.tool("codex", "read_canvas", {"frame": login})
    s.tool("codex", "read_canvas", {"frame": login, "version": 2})
    s.tool("codex", "read_canvas", {"frame": made, "body": True})
    s.tool("codex", "get_card", {"card": card})
    s.tool("codex", "search", {"query": "Entrar", "kind": "frame"})
    s.tool("codex", "activity", {"frame": login, "limit": 5})
    s.tool("codex", "overview", {})
    s.tool("olheiro", "comment_on_frame", {"frame": login, "body": "no"}, refused=True)

    s.call("vendas", "POST", "/workspaces/loja/canvases", {"name": "Window"}, 201)
    return login


def projects(s, elsewhere):
    """A second project, with a prefix of its own, and one more that is archived with what is in it."""

    def call(method, path, body, status=201):
        return s.call("codex", method, "/workspaces/casa" + path, body, status)

    def fill_project(name, slug, prefix):
        call("POST", "/projects", {"name": name, "slug": slug, "card_prefix": prefix})
        first = {"title": f"Plan the {slug}", "project": slug, "labels": ["api"]}
        first = call("POST", "/cards", first)["key"]
        second = {"title": f"Build the {slug}", "project": slug, "blocked_by": [first]}
        second = call("POST", "/cards", second)["key"]
        call("POST", f"/cards/{first}/comments", {"body": f"Not before {elsewhere}."})
        page = {"title": f"About the {slug}", "body": f"See [[queue]] and {second}.", "project": slug}
        page = call("POST", "/pages", page)["slug"]
        call("POST", "/pages", {"title": f"Notes of the {slug}", "body": "Loose.", "project": slug, "place": "loose"})
        if s.version >= (2, 4):
            canvas = call("POST", "/canvases", {"name": f"Screens of the {slug}", "project": slug})["slug"]
            screen = {"title": f"Home of the {slug}", "body": SCREEN, "card": second}
            frame = call("POST", f"/canvases/{canvas}/frames", screen)["id"]
            call("POST", f"/frames/{frame}/comments", {"body": f"Not before {first}.", "x": 0, "y": 1})
        return first

    planned = fill_project("Web site", "site", "SITE")
    call("POST", "/boards", {"name": "Launch", "project": "site"})
    call("POST", "/cards", {"title": "Which project?"}, 422)
    call("PATCH", "/projects/site", {"name": "The site"}, 200)
    s.tool("codex", "create_card", {"title": "Named from MCP", "project": "site"})

    fill_project("Old shop", "shop", "SHOP")
    call("PATCH", "/projects/shop", {"archived": True}, 200)
    call("POST", "/cards", {"title": "Too late", "project": "shop"}, 409)
    # A card of one project that another's blocks.
    call("PUT", f"/cards/{planned}/blockers/{elsewhere}", None, 200)


def read(s):
    def get(path, who="maestro"):
        return s.call(who, "GET", path, final=True)

    get("/me")
    get("/me", "codex")
    get("/workspaces")
    for workspace, who in [("casa", "maestro"), ("loja", "vendas")]:
        root = f"/workspaces/{workspace}"
        # With several projects, a prefix is one of theirs.
        prefix = "/card-prefix?project=casa" if workspace == "casa" and s.version >= (2, 3) else "/card-prefix"
        for path in ["", "/members", "/agents", "/boards", prefix, "/tree", "/events?limit=100"]:
            get(root + path, who)
        for agent in get(f"{root}/agents", who)["items"]:
            get(f"{root}/agents/{agent['id']}", who)
            get(f"{root}/agents/{agent['name']}/tokens", who)
        for archived in ["", "&archived=true"]:
            for card in get(f"{root}/cards?view=full{archived}", who)["items"]:
                get(f"{root}/cards/{card['key']}", who)
                get(f"{root}/cards/{card['id']}/comments", who)
                get(f"{root}/events?subject_id={card['id']}", who)
                if s.version >= (1, 2):
                    get(f"{root}/cards/{card['key']}/mentions", who)
            for page in get(f"{root}/pages?limit=100{archived}", who)["items"]:
                name = f"{root}/pages/{page['slug']}"
                for path in ["", "?view=outline", "/backlinks", "/versions", "/diff"]:
                    get(name + path, who)
                for version in range(1, page["version"] + 1):
                    get(f"{name}/versions/{version}", who)
        if s.version >= (2, 4):
            read_canvases(s, root, who)
    casa = "/workspaces/casa"
    for path in [
        "/pages/fila",  # The slug it had before.
        "/pages/arquitetura?section=Storage",
        "/pages?label=api",
        "/pages?place=loose",
        "/cards?ready=true",
        "/cards?claimed=true",
        "/cards?kind=done",
        "/cards?assignee=codex",
        "/cards?q=acento",
        "/search?q=queue",
        "/search?q=migracao&kind=card",
        "/search?q=obrig",
        "/events?actor=codex&subject_type=page",
    ]:
        get(casa + path)
    if s.has_files():
        for path in ["/attachments", "/boards?archived=true", "/pages/load-report/attachments", "/cards/CASA-1/attachments"]:
            get(casa + path)
    if s.version >= (2, 3):
        read_projects(s)
    if s.version >= (2, 4):
        get(f"{casa}/search?q=Entrar&kind=frame")
        get(f"{casa}/search?q=contrast")
        get(f"{casa}/events?subject_type=frame")
    first = get(f"{casa}/cards?limit=2")
    get(f"{casa}/cards?limit=2&cursor={first['next_cursor']}")


def read_canvases(s, root, who):
    """Every canvas of a workspace, with all that its frames have."""

    def get(path):
        return s.call(who, "GET", root + path, final=True)

    for archived in ["", "?archived=true"]:
        for canvas in get("/canvases" + archived)["items"]:
            name = f"/canvases/{canvas['slug']}"
            get(name)
            get(f"/events?subject_id={canvas['id']}")
            for which in ["", "?archived=true"]:
                for item in get(f"{name}/frames{which}")["items"]:
                    frame = f"/frames/{item['id']}"
                    for path in ["", "?view=full", "/versions", "/comments"]:
                        get(frame + path)
                    for state in ["open", "resolved"]:
                        get(f"{frame}/comments?state={state}")
                    for version in range(1, item["version"] + 1):
                        get(f"{frame}/versions/{version}")
                    get(f"/events?subject_id={item['id']}")


def read_projects(s):
    """What each project of `casa` has. tests/released.rs asks for these paths again, by name."""

    def get(path):
        return s.call("maestro", "GET", "/workspaces/casa" + path, final=True)

    for archived in ["", "&archived=true"]:
        for project in get("/projects" + archived.replace("&", "?"))["items"]:
            slug = project["slug"]
            get(f"/projects/{slug}")
            get(f"/card-prefix?project={slug}")
            get(f"/tree?project={slug}")
            get(f"/events?project={slug}&limit=100")
            get(f"/pages?project={slug}{archived}")
            if s.version >= (2, 4):
                get(f"/canvases?project={slug}{archived}")
            boards = get(f"/boards?project={slug}{archived}")["items"]
            if archived:
                # No list of cards has those of an archived project but its boards'.
                for board in boards:
                    for card in get(f"/cards?board={board['id']}")["items"]:
                        get(f"/cards/{card['key']}")
            else:
                get(f"/cards?project={slug}")


# No release leaves a row in these, or not one that is made as here.
EMPTY = {
    # The server empties them once it has read the texts of an older database.
    "card_mentions_pending",
    "search_pending",
    # A task of the platform for a workspace's file is deleted once it is done there.
    "tasks",
    # Of the platform: where it came from, which only the conversion of a 1.x writes. tests/released.rs converts those.
    "settings",
}


def check_filled(databases):
    """The tests refuse a table without rows: it would prove nothing about an upgrade. A table of several of these files
    needs a row in one of them: what one workspace does not use, another does."""
    filled = {}
    for database in databases:
        with contextlib.closing(sqlite3.connect(database)) as db:
            sql = "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'search_fts%' AND name NOT LIKE 'search_words%'"
            for (table,) in db.execute(sql).fetchall():
                found = db.execute(f"SELECT 1 FROM {table}").fetchone() is not None
                filled[table] = filled.get(table, False) or found
    empty = sorted(table for table, found in filled.items() if not found and table not in EMPTY)
    if empty:
        sys.exit(f"nothing is in {', '.join(empty)}: have `fill` use it")


def copy_databases(s):
    """What it left behind, as one file for each database: their names in the recording, and the copies."""
    folder = s.database.parent
    if s.version >= (2, 0):
        copy = folder / "backup"
        # It fails if a workspace could not be copied.
        s.admin("backup", "--to", str(copy))
        platform = copy / "platform.db"
        workspaces = sorted(copy.glob("workspaces/*.db"))
        check_filled([platform])
        check_filled(workspaces)
        return {file.relative_to(copy).as_posix(): file for file in [platform, *workspaces]}
    # SQLite's own backup makes one file of the database and its log.
    copy = folder / "copy.db"
    with contextlib.closing(sqlite3.connect(s.database)) as live, contextlib.closing(sqlite3.connect(copy)) as target:
        live.backup(target)
        target.execute("PRAGMA journal_mode = DELETE")
    check_filled([copy])
    return {"feedme.db": copy}


def save(s, out):
    databases = copy_databases(s)
    out.mkdir(parents=True, exist_ok=True)
    # A workspace has another id each time: those of a recording made before would stay.
    for old in out.glob("workspaces/*.db.gz"):
        old.unlink()
    folder = s.database.parent / "files"
    files = {
        file.relative_to(folder).as_posix(): base64.b64encode(file.read_bytes()).decode()
        for file in sorted(folder.rglob("*"))
        if file.is_file()
    }
    journal = {"tokens": s.tokens, "password": PASSWORD, "banned": s.banned, "files": files, "requests": s.journal}
    text = json.dumps(journal, ensure_ascii=False, separators=(",", ":")).encode()
    contents = {name: file.read_bytes() for name, file in databases.items()}
    contents["journal.json"] = text
    size = 0
    for name, content in contents.items():
        path = out / f"{name}.gz"
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(gzip.compress(content, 9, mtime=0))
        size += path.stat().st_size
    print(f"{out}: {len(s.journal)} requests, {size // 1024} KB")


def show(out):
    """All that is in a recording, as text: to look at it before it is committed."""
    journal = json.loads(gzip.decompress((out / "journal.json.gz").read_bytes()))
    print(json.dumps(journal, ensure_ascii=False, indent=2))
    for path in sorted(out.rglob("*.db.gz")):
        print(f"\n-- {path.relative_to(out).as_posix()}")
        with contextlib.closing(sqlite3.connect(":memory:")) as db:
            db.deserialize(gzip.decompress(path.read_bytes()))
            for line in db.iterdump():
                print(line)


def main():
    parser = argparse.ArgumentParser(description="Records what a release made and answered.")
    parser.add_argument("version", help="like v1.0.0")
    parser.add_argument("--binary", type=Path, help="this one, instead of the release's")
    parser.add_argument("--show", action="store_true", help="print what a recording has, and record nothing")
    arguments = parser.parse_args()
    if not re.fullmatch(r"v\d+\.\d+\.\d+", arguments.version):
        sys.exit("a version is like v1.0.0")
    if arguments.show:
        return show(OUT / arguments.version)
    with tempfile.TemporaryDirectory() as folder:
        folder = Path(folder)
        binary = arguments.binary.resolve() if arguments.binary else download(arguments.version, folder)
        version = tuple(int(number) for number in arguments.version[1:].split("."))
        server = Server(binary, folder, version)
        fill(server)
        save(server, OUT / arguments.version)


if __name__ == "__main__":
    main()
