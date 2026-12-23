"""What the demos in a language need besides their texts.

A new workspace gets its columns in English or Portuguese. They are data, so the web UI shows them as they
are to everybody: a demo in another language has to rename them, or its board would be half in English. What the browser itself says, such as the button of a file field,
is in the language of its environment and not of the page.
"""

import sqlite3

OF_THE_SERVER = ("en", "pt-BR")
NAMES = {"es": {"board": "Tablero", "todo": "Por hacer", "doing": "En curso", "done": "Terminado"}}


def browser_env(language):
    """For Chromium, which reads these and not the `locale` of a Playwright context."""
    name = language.replace("-", "_")
    return {"LANGUAGE": name, "LC_ALL": f"{name}.UTF-8"}


def founded_in(language):
    """What to give to `admin init --language`."""
    return language if language in OF_THE_SERVER else "en"


def rename_in(database, language):
    """Straight in a new database's file, before its server starts: so that no activity tells of it."""
    names = NAMES.get(language)
    if not names:
        return
    db = sqlite3.connect(database)
    with db:
        db.execute("UPDATE boards SET name = ?", (names["board"],))
        db.executemany("UPDATE board_columns SET name = ? WHERE kind = ?",
                       [(names[kind], kind) for kind in ("todo", "doing", "done")])  # fmt: skip
    db.close()


def rename_over(admin, board, language):
    """Over the API, the columns of a board as it was made. `admin` is seed-demo.py's client."""
    names = NAMES.get(language, {})
    for column in board["columns"]:
        name = names.get(column["kind"], column["name"])
        if name != column["name"]:
            admin("PATCH", f"/boards/{board['id']}/columns/{column['id']}", {"name": name})
