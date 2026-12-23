#!/usr/bin/env python3
"""Records what a released feedme made and answered, for tests/released.rs. Standard library only, on x86_64 Linux.

    scripts/record-release.py v1.0.0     # once a release is out: add its checksum below first, and commit the result

It downloads the release's own binary, checks it against the checksum below, and uses it as people and agents do:
`feedme admin`, the API, MCP and a comment from the web. tests/released/<version>/ then has:

    feedme.db.gz     the database it left behind
    journal.json.gz  every request, in order, with its answer; the tokens; and the files, if it had any

The tests open that database with today's code, and make the same requests again. It is all made up here, tokens
included. Being compressed, scripts/guard.py cannot read it and refuses it: look yourself before you add it to
.guard-exceptions. `zcat …/journal.json.gz | python3 -m json.tool > it && scripts/guard.sh text it` may only find tokens.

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
import sqlite3
import subprocess
import sys
import tarfile
import tempfile
import urllib.parse
import urllib.request
from pathlib import Path

ASSET = "feedme-x86_64-unknown-linux-musl.tar.gz"
# From the SHA256SUMS of each release, whose attestation says who built it: docs/operations.md.
CHECKSUMS = {
    "v0.1.0": "ab2478995d7dedf25fd45c370dbd67d12bab9712fb16cc49c0e94ccd739c5672",
    "v1.0.0": "b0bea9b3e9ca7614b52231954bfe57ad7317c24c953bd1b0452dd8991ef1b820",
    "v1.1.0": "554b5bab0abbe5eeda8a0913c023eb106443eff6f2c175a27891426c6db25bee",
}
OUT = Path(__file__).resolve().parent.parent / "tests" / "released"
PASSWORD = "correct horse battery"
PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
)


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


class Server:
    """The release, running, and the journal of what it was asked."""

    def __init__(self, binary, folder):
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

    def comment_as_a_person(self, username, path, body):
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
        form = {"csrf": csrf(page), "username": username, "password": PASSWORD, "next": path}
        response, _ = send("POST", "/login", form)
        if response.status != 303 or response.getheader("Location") != path:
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

    with s.running():
        write(s)
        # Again at the end, when nothing changes any more: what an upgrade has to find as it was.
        read(s)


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

    # The other workspace, whose content is nobody's business here.
    s.call("vendas", "POST", "/workspaces/loja/cards", {"title": "Sell more"}, 201)
    s.call("vendas", "POST", "/workspaces/loja/pages", {"title": "Prices", "body": "secret queue"}, 201)

    # People have no API, so the journal says what to do instead of a request.
    said = {"person": "ana", "card": login, "comment": "Obrigada! Vê o [[load-report]]."}
    s.comment_as_a_person("ana", f"/w/casa/cards/{login}", said["comment"])
    s.journal.append(said)


def read(s):
    def get(path, who="maestro"):
        return s.call(who, "GET", path, final=True)

    get("/me")
    get("/me", "codex")
    get("/workspaces")
    for workspace, who in [("casa", "maestro"), ("loja", "vendas")]:
        root = f"/workspaces/{workspace}"
        for path in ["", "/members", "/agents", "/boards", "/card-prefix", "/tree", "/events?limit=100"]:
            get(root + path, who)
        for agent in get(f"{root}/agents", who)["items"]:
            get(f"{root}/agents/{agent['id']}", who)
            get(f"{root}/agents/{agent['name']}/tokens", who)
        for archived in ["", "&archived=true"]:
            for card in get(f"{root}/cards?view=full{archived}", who)["items"]:
                get(f"{root}/cards/{card['key']}", who)
                get(f"{root}/cards/{card['id']}/comments", who)
                get(f"{root}/events?subject_id={card['id']}", who)
            for page in get(f"{root}/pages?limit=100{archived}", who)["items"]:
                name = f"{root}/pages/{page['slug']}"
                for path in ["", "?view=outline", "/backlinks", "/versions", "/diff"]:
                    get(name + path, who)
                for version in range(1, page["version"] + 1):
                    get(f"{name}/versions/{version}", who)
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
    first = get(f"{casa}/cards?limit=2")
    get(f"{casa}/cards?limit=2&cursor={first['next_cursor']}")


def save(s, out):
    out.mkdir(parents=True, exist_ok=True)
    # SQLite's own backup makes one file of the database and its log.
    copy = s.database.with_name("copy.db")
    with contextlib.closing(sqlite3.connect(s.database)) as live, contextlib.closing(sqlite3.connect(copy)) as target:
        live.backup(target)
        target.execute("PRAGMA journal_mode = DELETE")
    folder = s.database.parent / "files"
    files = {
        file.relative_to(folder).as_posix(): base64.b64encode(file.read_bytes()).decode()
        for file in sorted(folder.rglob("*"))
        if file.is_file()
    }
    journal = {"tokens": s.tokens, "password": PASSWORD, "banned": s.banned, "files": files, "requests": s.journal}
    text = json.dumps(journal, ensure_ascii=False, separators=(",", ":")).encode()
    for name, content in [("feedme.db", copy.read_bytes()), ("journal.json", text)]:
        (out / f"{name}.gz").write_bytes(gzip.compress(content, 9, mtime=0))
    print(f"{out}: {len(s.journal)} requests, {sum(f.stat().st_size for f in out.iterdir()) // 1024} KB")


def main():
    parser = argparse.ArgumentParser(description="Records what a release made and answered.")
    parser.add_argument("version", help="like v1.0.0")
    parser.add_argument("--binary", type=Path, help="this one, instead of the release's")
    arguments = parser.parse_args()
    if not re.fullmatch(r"v\d+\.\d+\.\d+", arguments.version):
        sys.exit("a version is like v1.0.0")
    with tempfile.TemporaryDirectory() as folder:
        folder = Path(folder)
        binary = arguments.binary.resolve() if arguments.binary else download(arguments.version, folder)
        server = Server(binary, folder)
        fill(server)
        save(server, OUT / arguments.version)


if __name__ == "__main__":
    main()
