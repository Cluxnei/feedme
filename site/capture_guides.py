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
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "scripts"))
import demo_language  # noqa: E402

OUT = ROOT / "site/captured/guides"
FEEDME = Path(sys.argv[1] if len(sys.argv) > 1 else ROOT / "target/debug/feedme").resolve()

STORIES = {
    "en": {
        "port": 3211,
        "language": "en",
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
        "commit": "Add the invoice tests",
        "export": "Export invoices as CSV",
        "left": "Header done, in export.py on branch invoices. Next: one line per invoice. "
        "Cancelled ones stay out: accounting counts them twice. No test covers that.",
        "fact": "The staging database is reset every night.",
        "word": "staging",
        "login": "Limit login attempts",
        "goal": "Done when the sixth attempt in a minute gets a 429, with a test.\n"
        "Leave alone: the password reset.\nAsk in a comment before adding a dependency.",
        "review": "Review: limit login attempts",
        "review_goal": "Run the tests, read the diff against the card, and comment what is wrong.",
        "built": "On branch login-limit. The count is kept per address, not per account.",
    },
    "pt-br": {
        "port": 3212,
        "language": "pt-BR",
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
        "commit": "Criar os testes de faturas",
        "export": "Exportar faturas em CSV",
        "left": "Cabeçalho pronto, em export.py na branch invoices. Falta: uma linha por fatura. "
        "As canceladas ficam de fora: a contabilidade conta em dobro. Nenhum teste cobre isso.",
        "fact": "O banco de homologação é recriado toda noite.",
        "word": "homologação",
        "login": "Limitar tentativas de login",
        "goal": "Pronto quando a sexta tentativa em um minuto receber 429, com teste.\n"
        "Não mexer: na redefinição de senha.\nPergunte em um comentário antes de incluir uma dependência.",
        "review": "Revisar: limitar tentativas de login",
        "review_goal": "Rode os testes, compare o diff com o card e comente o que estiver errado.",
        "built": "Na branch login-limit. A contagem é por endereço, não por conta.",
    },
    "es": {
        "port": 3213,
        "language": "es",
        "workspace": "casa",
        "cards": ["Agregar el cambio de contraseña", "Limitar los intentos de inicio de sesión", "Exportar páginas en Markdown"],
        "schema": "Agregar la tabla de facturas",
        "endpoint": "Listar facturas en la API",
        "retitle": "Agregar facturas y recibos",
        "tests": "Corregir la prueba de subida que falla a veces",
        "page": "Deploy",
        "slug": "deploy",
        "body": "## Pasos\n\nSube un tag. La CI construye la imagen.\n\n## Volver atrás\n\nInicia el tag anterior.\n",
        "section": "Volver atrás",
        "new": "Restaura la copia de seguridad y después inicia el tag anterior.",
        "stale": "Inicia el tag anterior. Tarda cerca de un minuto.",
        "why": "Las migraciones solo van hacia adelante",
        "old_words": "Sube un tag.",
        "new_words": "Haz el merge y sube un tag.",
        "note": "Último deploy: 14 segundos fuera de servicio.",
        "commit": "Agregar las pruebas de facturas",
        "export": "Exportar facturas en CSV",
        "left": "Encabezado listo, en export.py en la rama invoices. Falta: una línea por factura. "
        "Las canceladas quedan fuera: contabilidad las cuenta dos veces. Ninguna prueba lo cubre.",
        "fact": "La base de datos de staging se reinicia cada noche.",
        "word": "staging",
        "login": "Limitar los intentos de inicio de sesión",
        "goal": "Terminada cuando el sexto intento en un minuto reciba un 429, con una prueba.\n"
        "No tocar: el cambio de contraseña.\nPregunta en un comentario antes de agregar una dependencia.",
        "review": "Revisar: limitar los intentos de inicio de sesión",
        "review_goal": "Ejecuta las pruebas, compara el diff con la tarjeta y comenta lo que esté mal.",
        "built": "En la rama login-limit. Se cuenta por dirección, no por cuenta.",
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
        self.lang, self.text, self.tmp, self.runs, self.tokens = lang, STORIES[lang], tmp, {}, {}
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
        language = demo_language.founded_in(t["language"])
        self.bash(None, f"feedme admin init --username ana --workspace {t['workspace']} --language {language}", "only for this capture\n")
        demo_language.rename_in(self.tmp / "feedme.db", t["language"])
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
            self.half_done()
            self.worktrees()
            self.wiki()
            self.board()
            self.team()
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
        export = self.create(t["export"])
        self.show("handoff", web, f"feedme card claim {export} --lease 1m")
        self.show("handoff", web, f"feedme card comment {export} --body {quote(t['left'])}")
        time.sleep(61)
        self.show("handoff", api, f"feedme card claim {export}")
        self.show("handoff", api, f"feedme card comments {export}")
        self.show("handoff", web, f"feedme card heartbeat {export}", code=4)
        self.quiet(api, f"feedme card done {export}")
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

    def half_done(self):
        """A repository as an agent that stopped half way leaves it, and the handoff that the guide's script writes."""
        repo = self.tmp / "invoices"
        repo.mkdir()
        (repo / "export.py").write_text("import csv\n")
        (repo / "test_export.py").write_text(
            "import unittest\n\nimport export\n\n\nclass Export(unittest.TestCase):\n    def test_lines(self):\n"
            '        self.assertEqual(export.lines([{"number": 1}]), ["number", "1"])\n'
        )
        author = "-c user.name=ana -c user.email=ana@example.com"
        self.quiet(None, f"cd invoices && git init -q -b invoices && git add . && git {author} commit -qm {quote(self.text['commit'])}")
        (repo / "export.py").write_text('import csv\n\n\ndef lines(invoices):\n    return ["number"]\n')
        (repo / "handoff.sh").write_text((ROOT / f"site/handoff/{self.lang}.sh").read_text())
        (repo / ".git/info/exclude").write_text("handoff.sh\n__pycache__\n")
        self.show("facts", None, "cd invoices && TEST='python3 -m unittest' sh handoff.sh > HANDOFF.md; cat HANDOFF.md")

    def worktrees(self):
        """A note in one worktree is not in the other: why a file in git is not a memory that agents share."""
        author = "-c user.name=ana -c user.email=ana@example.com"
        self.quiet(None, f"mkdir app && cd app && git init -q -b main && touch NOTES.md && git add . && git {author} commit -qm notes"
                   " && git worktree add -q ../app-a -b a && git worktree add -q ../app-b -b b")  # fmt: skip
        self.show("worktrees", "claude-web", f"echo {quote(self.text['fact'])} >> app-a/NOTES.md")
        self.show("worktrees", "codex-api", f"grep -c {self.text['word']} app-b/NOTES.md", code=1)
        self.show("shared", "claude-web", f"feedme page create {self.text['word'].capitalize()} --body {quote(self.text['fact'])}")
        self.show("shared", "codex-api", f"feedme search {self.text['word']}")

    def team(self):
        """One agent builds and another reviews, with the order kept by the board."""
        t, api, web = self.text, "codex-api", "claude-web"
        made = self.show("plan", web, f"feedme card create {quote(t['login'])} --labels build --body {quote(t['goal'])}")
        build = re.search(r"[A-Z]+-\d+", made)[0]
        self.show("plan", web, f"feedme card create {quote(t['review'])} --labels review --blocked-by {build} --body {quote(t['review_goal'])}")
        self.show("roles", api, "feedme card claim --next --label review", code=5)
        self.show("roles", web, "feedme card claim --next --label build")
        self.show("roles", web, f"feedme card comment {build} --body {quote(t['built'])}")
        self.show("roles", web, f"feedme card done {build}")
        self.show("roles", api, "feedme card claim --next --label review")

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
