#!/usr/bin/env python3
"""Takes a data folder of the last release through an upgrade to today's code, and back. Standard library only, on x86_64 Linux.

    cargo build && scripts/test-upgrade.py            # downloads the release and checks it; some seconds
    scripts/test-upgrade.py --release path/to/feedme --binary target/release/feedme

tests/released.rs opens what a release recorded, and asks for it again as its clients do. This has the release itself at
both ends: its server makes the folder, its command line then works against the new server, and it opens again what the
new version put aside. What it says is not the same is an upgrade that somebody would notice.
"""

import argparse
import contextlib
import importlib.util
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
PASSWORD = "correct horse battery"
RELEASE = "v2.2.0"

spec = importlib.util.spec_from_file_location("record_release", HERE / "record-release.py")
record = importlib.util.module_from_spec(spec)
spec.loader.exec_module(record)


def check(what, true, more=""):
    if not true:
        sys.exit(f"FAILED: {what} {more}")
    print(f"ok: {what}")


class Server:
    def __init__(self, binary, folder):
        self.binary, self.database = binary, folder / "feedme.db"

    def admin(self, *arguments, fails=False):
        command = [self.binary, "admin", "--db", self.database, *arguments]
        done = subprocess.run(command, input=PASSWORD + "\n", text=True, capture_output=True)
        if bool(done.returncode) != fails:
            sys.exit(f"admin {arguments}: {done.returncode} {done.stdout} {done.stderr}")
        return done.stdout

    @contextlib.contextmanager
    def running(self):
        command = [self.binary, "serve", "--db", self.database, "--listen", "127.0.0.1:0"]
        environment = {"RUST_LOG": "info", "NO_COLOR": "1"}
        process = subprocess.Popen(command, stdout=subprocess.PIPE, text=True, env=environment)
        try:
            self.address = process.stdout.readline().split("http://")[1].strip()
            yield self
        finally:
            process.terminate()
            process.wait(15)


class Client:
    """The command line of one version, with an agent's token, on a running server."""

    def __init__(self, binary, server, token):
        self.binary = binary
        self.environment = {
            "FEEDME_URL": f"http://{server.address}",
            "FEEDME_TOKEN": token,
            "FEEDME_CONFIG": "/nonexistent/config.json",
            "NO_COLOR": "1",
        }

    def run(self, *arguments):
        command = [self.binary, *arguments]
        return subprocess.run(command, text=True, capture_output=True, env=self.environment, timeout=30)

    def text(self, *arguments):
        done = self.run(*arguments)
        if done.returncode:
            sys.exit(f"{arguments}: {done.returncode} {done.stderr}")
        return done.stdout

    def json(self, *arguments):
        return json.loads(self.text(*arguments, "--json"))


def fill(client, person):
    """Several boards, an archived one, columns, cards in all states, pages, old slugs, files, and a prefix that changed."""
    client.text("board", "create", "Site")
    client.text("board", "create", "Attic")
    client.text("board", "archive", "Attic")
    client.text("column", "create", "Review", "--kind", "doing", "--board", "Site")
    first = client.json("card", "create", "First", "--body", "zebra", "--labels", "api")["key"]
    person.text("board", "prefix", "NEW")
    second = client.json("card", "create", "Second", "--body", f"after {first} [[plan]]", "--board", "Site")["key"]
    third = client.json("card", "create", "Third", "--blocked-by", first)["key"]
    old = client.json("card", "create", "Old")["key"]
    client.text("card", "archive", old)
    client.text("card", "claim", second, "--lease", "4h")
    client.text("card", "comment", first, "--body", f"giraffe, see {third}")
    for title in ["Plan", "Notes", "Gone"]:
        client.text("page", "create", title, "--body", f"# {title}\n\nzebra {first} [[notes]]")
    client.text("page", "create", "Under", "--parent", "plan", "--body", "leaf")
    client.text("page", "rename", "plan", "roadmap")
    client.text("page", "archive", "gone")
    client.text("page", "create", "Report", "--loose", "--card", first, "--body", "done")
    with tempfile.TemporaryDirectory() as folder:
        file = Path(folder) / "log.txt"
        file.write_text("what happened\n")
        client.text("card", "attach", first, str(file))
        client.text("page", "attach", "roadmap", str(file))
    return first, second, third


def readings(client, keys):
    """All that the command line can read, as JSON and as text."""
    commands = [
        ["whoami"], ["workspace", "show"], ["board", "list"], ["board", "list", "--archived"], ["board", "show", "Site"],
        ["board", "prefix"], ["card", "list"], ["card", "list", "--archived"], ["card", "list", "--ready"],
        ["card", "list", "--claimed"], ["card", "list", "--full", "--search", "zebra"], ["card", "list", "--board", "Site"],
        ["page", "tree"], ["page", "list"], ["page", "list", "--archived"], ["page", "list", "--loose"],
        ["page", "show", "plan"], ["page", "show", "roadmap"], ["page", "show", "gone"], ["page", "versions", "plan"],
        ["page", "backlinks", "notes"], ["attachment", "list"], ["search", "zebra"], ["search", "log"],
        ["activity", "--limit", "100"], ["activity", "--card", keys[0]], ["agent", "list"],
    ]
    for key in keys:
        commands += [["card", "show", key], ["card", "comments", key], ["card", "mentions", key]]
    return {" ".join(command): (client.json(*command), client.text(*command)) for command in commands}


def lacks(was, now, at=""):
    """Where `now` does not have what `was` has. It may have more fields."""
    if isinstance(was, dict) and isinstance(now, dict):
        found = [lacks(was[key], now[key], f"{at}.{key}") if key in now else f"{at}.{key} is gone" for key in was]
        return next(filter(None, found), None)
    if isinstance(was, list) and isinstance(now, list) and len(was) == len(now):
        return next(filter(None, (lacks(a, b, f"{at}[{n}]") for n, (a, b) in enumerate(zip(was, now)))), None)
    # Asking is a sign of life.
    if was == now or at.endswith("last_seen_at"):
        return None
    return f"{at}: {was!r} became {now!r}"


def same(what, before, after):
    for command, (was, text) in before.items():
        now, now_text = after[command]
        check(f"{what}: {command}", not lacks(was, now), lacks(was, now) or "")
        if command not in ("agent list", "whoami"):  # The time it was last seen; the port.
            check(f"{what}: {command}, as text", text == now_text, f"\n{text}\n---\n{now_text}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, default=None, help="today's [default: what cargo built]")
    parser.add_argument("--release", type=Path, help=f"the binary of {RELEASE}, instead of downloading it")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="feedme-upgrade-") as folder:
        folder = Path(folder)
        release = options.release or record.download(RELEASE, folder)
        release, binary = release.resolve(), (options.binary or HERE.parent / "target/debug/feedme").resolve()
        data = folder / "data"
        data.mkdir()
        old, new = Server(release, data), Server(binary, data)
        old.admin("init", "--username", "ana", "--workspace", "casa")
        token = lambda name, role: next(
            word
            for word in old.admin(
                "create-agent", "--workspace", "casa", "--name", name, "--role", role, "--as", "ana"
            ).split()
            if word.startswith("fdm_")
        )
        bot, boss = token("bot", "member"), token("boss", "admin")
        with old.running():
            keys = fill(Client(release, old, bot), Client(release, old, boss))
            before = readings(Client(release, old, bot), keys)
        backup = folder / "backup"
        old.admin("backup", "--to", str(backup))
        shutil.copytree(data / "files", backup / "files", dirs_exist_ok=True)

        # The upgrade, with nothing done by hand.
        with new.running():
            client = Client(release, new, bot)
            same("2.2.0's command line on the new server", before, readings(client, keys))
            same("the new command line", before, readings(Client(binary, new, bot), keys))
            made = client.json("card", "create", "After")["key"]
            check("numbers go on", made == "NEW-5", made)
            for command in [
                ["card", "heartbeat", keys[1]], ["card", "done", keys[1]], ["card", "claim", "--next"],
                ["card", "move", made, "--top"], ["card", "edit", made, "--priority", "high"],
                ["page", "create", "New", "--parent", "roadmap"], ["page", "append", "plan", "--body", "more"],
                ["page", "move", "new", "--top-level"], ["page", "unarchive", "gone"], ["board", "unarchive", "Attic"],
                ["board", "create", "Later"], ["column", "rename", "Review", "Checking", "--board", "Site"],
            ]:
                client.text(*command)
            check("2.2.0's command line writes", True)

            # A second project, which 2.2.0 knows nothing of.
            today = Client(binary, new, bot)
            today.text("project", "create", "Second")
            refused = client.run("card", "create", "Where?")
            check("2.2.0 is told what to do", refused.returncode and "Or give `board`" in refused.stderr, refused.stderr)
            board = today.json("board", "list", "--project", "second")["items"][0]["id"]
            key = client.json("card", "create", "There", "--board", board)["key"]
            check("and can", key.startswith("SEC-"), key)
            check("2.2.0 reads both", {"NEW", "SEC"} <= {c["key"][:3] for c in client.json("card", "list")["items"]})
            default = Client(binary, new, bot)
            default.environment["FEEDME_PROJECT"] = "second"
            check("FEEDME_PROJECT", [c["key"] for c in default.json("card", "list")["items"]] == [key])
            check("FEEDME_PROJECT creates", default.json("card", "create", "x")["key"] == "SEC-2")
            check("FEEDME_PROJECT leaves ids alone", default.json("card", "show", keys[0])["key"] == keys[0])
            check("--project wins", "SEC" not in str(default.json("card", "list", "--project", "casa")))
        with contextlib.suppress(FileNotFoundError):
            shutil.rmtree(folder / "refused")
        shutil.copytree(data, folder / "refused")
        with Server(release, folder / "refused").running() as refusing:
            done = Client(release, refusing, bot).run("card", "list")
            check("2.2.0 does not open the new files", done.returncode, done.stdout)

        # Back, as docs/operations.md says.
        put_aside = list((data / "undo").iterdir())
        check("what was there was put aside", len(put_aside) == 1, put_aside)
        for file in (put_aside[0] / "workspaces").glob("*.db"):
            for suffix in ["-wal", "-shm"]:
                (data / "workspaces" / (file.name + suffix)).unlink(missing_ok=True)
            shutil.copy(file, data / "workspaces" / file.name)
        with old.running():
            same("2.2.0 again", before, readings(Client(release, old, bot), keys))

        # And a backup of 2.2.0 into the new version.
        restored = folder / "restored"
        restored.mkdir()
        restoring = Server(binary, restored)
        restoring.admin("restore", "--from", str(backup))
        shutil.copytree(backup / "files", restored / "files", dirs_exist_ok=True)
        with restoring.running():
            same("a backup of 2.2.0, restored", before, readings(Client(binary, restoring, bot), keys))
        for file in (restored / "workspaces").glob("*.db"):
            with contextlib.closing(sqlite3.connect(file)) as db:
                check("sound", db.execute("PRAGMA integrity_check").fetchall() == [("ok",)])
                check("no foreign key is broken", not db.execute("PRAGMA foreign_key_check").fetchall())


if __name__ == "__main__":
    os.chdir("/")
    main()
