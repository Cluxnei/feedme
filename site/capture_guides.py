#!/usr/bin/env python3
"""Runs the commands that the guides show, on a real feedme, and keeps what they printed.

    cargo build && python3 site/capture_guides.py [path/to/feedme]

What is kept, in site/captured/guides/: a JSON file per language with named transcripts, which the guides
include as {{run:name}}. Nothing in there is written by hand. It takes over a minute: a lease that runs out
is waited for. Standard library only; needs `bash`, `jq` and `curl`, as the commands do.
"""

import json
import os
import re
import subprocess
import sys
import tempfile
import time
import urllib.request
from concurrent.futures import ProcessPoolExecutor
from multiprocessing import get_context
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "site/captured/guides"
FEEDME = Path(sys.argv[1] if len(sys.argv) > 1 else ROOT / "target/debug/feedme").resolve()

STORIES = {
    "en": {
        "port": 3211,
        "workspace": "home",
        "cards": ["Add password reset", "Limit login attempts", "Export pages as Markdown"],
        "schema": "Add the invoices table",
        "endpoint": "List invoices in the API",
        "retitle": "Add invoices and receipts",
        "tests": "Fix the flaky upload test",
        "page": "Deploy",
        "slug": "deploy",
        "body": "## Steps\n\nPush a tag. CI builds the image.\n\n## Rollback\n\nStart the previous tag.\n",
        "section": "Rollback",
        "new": "Restore the backup, then start the previous tag.",
        "stale": "Start the previous tag. It takes about a minute.",
        "why": "Migrations only go forward",
        "old_words": "Push a tag.",
        "new_words": "Merge, then push a tag.",
        "note": "Last deploy: 14 seconds of downtime.",
    },
    "pt-br": {
        "port": 3212,
        "workspace": "casa",
        "cards": ["Criar a redefinição de senha", "Limitar tentativas de login", "Exportar páginas em Markdown"],
        "schema": "Criar a tabela de faturas",
        "endpoint": "Listar faturas na API",
        "retitle": "Criar faturas e recibos",
        "tests": "Corrigir o teste de upload que falha às vezes",
        "page": "Deploy",
        "slug": "deploy",
        "body": "## Passos\n\nEnvie uma tag. O CI gera a imagem.\n\n## Voltar atrás\n\nInicie a tag anterior.\n",
        "section": "Voltar atrás",
        "new": "Restaure o backup e depois inicie a tag anterior.",
        "stale": "Inicie a tag anterior. Leva cerca de um minuto.",
        "why": "As migrações só andam para a frente",
        "old_words": "Envie uma tag.",
        "new_words": "Faça o merge e envie uma tag.",
        "note": "Último deploy: 14 segundos fora do ar.",
    },
}

RACE = """for n in 1 2 3 4 5 6 7 8; do
  FEEDME_TOKEN=$(cat agent-$n.token) feedme card claim --next --json 2>/dev/null |
    jq -r --arg n $n '"agent-\\($n): \\(.card.key // "nothing ready")"' &
done; wait"""

# The same guarantee without feedme: one statement picks and takes. The guide shows this text.
CLAIM_SQL = """UPDATE tasks
SET holder = :agent, held_until = unixepoch() + 900
WHERE id = (
  SELECT id FROM tasks
  WHERE NOT done AND (held_until IS NULL OR held_until <= unixepoch())
  ORDER BY id LIMIT 1
)
RETURNING id;"""

MCP = """curl -s -o /dev/null -w '%{http_code}\\n' $FEEDME_URL/mcp \\
  -H "Authorization: Bearer $FEEDME_TOKEN" \\
  -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \\
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'"""


def claim_with_sql(job):
    import sqlite3

    path, agent = job
    db = sqlite3.connect(path, timeout=30, isolation_level=None)
    row = db.execute(CLAIM_SQL, {"agent": agent}).fetchall()
    return row[0][0] if row else None


def sql_race(tmp):
    """Eight processes, three tasks, fifty times over. Fails if a task is ever taken twice."""
    import sqlite3

    with get_context("spawn").Pool(8) as pool:
        for n in range(50):
            path = str(tmp / f"race-{n}.db")
            db = sqlite3.connect(path)
            db.execute("CREATE TABLE tasks (id INTEGER PRIMARY KEY, done INT DEFAULT 0, holder TEXT, held_until INT)")
            db.executemany("INSERT INTO tasks (id) VALUES (?)", [(1,), (2,), (3,)])
            db.commit()
            db.close()
            taken = pool.map(claim_with_sql, [(path, f"agent-{i}") for i in range(8)], chunksize=1)
            assert sorted(t for t in taken if t) == [1, 2, 3], taken


class Story:
    def __init__(self, lang, tmp):
        self.text, self.tmp, self.runs, self.tokens = STORIES[lang], tmp, {}, {}
        self.url = f"http://localhost:{self.text['port']}"
        (tmp / "bin").mkdir()
        (tmp / "bin/feedme").symlink_to(FEEDME)

    def env(self, agent=None):
        base = {k: v for k, v in os.environ.items() if not k.startswith("FEEDME_")}
        base |= {"HOME": str(self.tmp), "PATH": f"{self.tmp / 'bin'}:{base['PATH']}", "FEEDME_URL": self.url}
        base["FEEDME_DB"] = str(self.tmp / "feedme.db")
        return base | ({"FEEDME_TOKEN": self.tokens[agent]} if agent else {})

    def bash(self, agent, command, stdin=""):
        run = subprocess.run(
            ["bash", "-c", command], env=self.env(agent), cwd=self.tmp, input=stdin, text=True,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )  # fmt: skip
        return run.returncode, run.stdout

    def quiet(self, agent, command):
        code, output = self.bash(agent, command)
        assert code == 0, (command, output)
        return output

    def show(self, name, agent, command, code=0):
        """Runs what a guide shows, and checks that it ended as the guide says."""
        got, output = self.bash(agent, command)
        assert got == code, (command, got, output)
        self.runs.setdefault(name, []).append({"as": agent, "command": command, "output": output})
        return output

    def create(self, title, *more):
        made = self.quiet("codex-api", f"feedme card create {quote(title)} {' '.join(more)} --json")
        return json.loads(made)["key"]

    def play(self):
        t = self.text
        self.bash(None, f"feedme admin init --username ana --workspace {t['workspace']}", "only for this capture\n")
        for agent in ["codex-api", "claude-web", "gemini-docs"] + [f"agent-{n}" for n in range(1, 9)]:
            made = self.quiet(None, f"feedme admin create-agent --workspace {t['workspace']} --name {agent} --as ana")
            self.tokens[agent] = re.search(r"fdm_\S+", made)[0]
            (self.tmp / f"{agent}.token").write_text(self.tokens[agent])
        server = subprocess.Popen(
            [FEEDME, "serve", "--listen", f"127.0.0.1:{t['port']}"], env=self.env(), stderr=subprocess.DEVNULL
        )
        try:
            for _ in range(100):
                try:
                    urllib.request.urlopen(self.url + "/healthz")
                    break
                except OSError:
                    time.sleep(0.1)
            self.wiki()
            self.board()
            self.connect()
        finally:
            server.terminate()
            server.wait()
        return self.runs

    def board(self):
        t, api, web = self.text, "codex-api", "claude-web"
        raced = [self.create(title) for title in t["cards"]]
        output = self.show("race", None, RACE)
        assert sorted(re.findall(r"[A-Z]+-\d+", output)) == raced, output
        # In the order of the agents, not of the shell's jobs.
        self.runs["race"][0]["output"] = "".join(sorted(output.splitlines(keepends=True)))

        schema = self.create(t["schema"])
        endpoint = self.create(t["endpoint"], "--blocked-by", schema)
        self.show("blocked", api, "feedme card claim --next")
        self.show("blocked", web, f"feedme card claim {endpoint}", code=4)
        self.show("changed", web, f"feedme card edit {schema} --title {quote(t['retitle'])}", code=4)
        self.show("unblocked", api, f"feedme card done {schema}")
        self.show("unblocked", web, "feedme card claim --next")

        tests = self.create(t["tests"])
        self.show("expired", api, f"feedme card claim {tests} --lease 1m")
        time.sleep(61)
        self.show("expired", web, f"feedme card claim {tests}")
        self.show("expired", api, f"feedme card heartbeat {tests}", code=4)
        self.show("expired", web, f"feedme activity --card {tests}")
        self.quiet(web, f"feedme card release {tests}")
        self.show("work", api, "feedme card work --next --done -- npm test", code=self.failing())
        self.show("work", api, f"feedme card show {tests}")

    def failing(self):
        """An `npm` whose tests fail: what `card work` does then is what is being shown."""
        script = self.tmp / "bin/npm"
        script.write_text("#!/bin/sh\necho '1 test failed' >&2\nexit 1\n")
        script.chmod(0o755)
        return 1

    def wiki(self):
        t, api, web, docs = self.text, "codex-api", "claude-web", "gemini-docs"
        slug = t["slug"]
        self.quiet(docs, f"feedme page create {quote(t['page'])} --body {quote(t['body'])}")
        section = f"feedme page section {slug} {quote(t['section'])} --base-version"
        self.show("stale", api, f"feedme page show {slug}")
        self.show("stale", web, f"{section} 1 --body {quote(t['new'])}")
        self.show("stale", api, f"{section} 1 --body {quote(t['stale'])}", code=4)
        self.show("diff", api, f"feedme page diff {slug} --from 1")
        replace = f"feedme page replace {slug} --old {quote(t['old_words'])} --new {quote(t['new_words'])}"
        self.show("small", api, replace)
        self.show("small", docs, f"feedme page append {slug} --body {quote(t['note'])}")
        self.show("small", web, replace, code=2)
        self.show("restore", docs, f"feedme page restore {slug} 2 --base-version 4 --summary {quote(t['why'])}")
        self.show("restore", docs, f"feedme page versions {slug}")

    def connect(self):
        output = self.show("reach", "codex-api", MCP)
        assert output == "200\n"
        self.show("reach", "codex-api", "feedme whoami")


def quote(text):
    return "'" + text.replace("'", "'\\''") + "'"


def play(lang):
    with tempfile.TemporaryDirectory() as tmp:
        return lang, Story(lang, Path(tmp)).play()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp, ProcessPoolExecutor() as pool:
        stories = pool.map(play, STORIES)
        sql_race(Path(tmp))
        OUT.mkdir(parents=True, exist_ok=True)
        for lang, runs in stories:
            (OUT / f"{lang}.json").write_text(json.dumps(runs, ensure_ascii=False, indent=1) + "\n")
