#!/usr/bin/env python3
"""Tests deploy/bin/sqlite-tool.py on a folder instead of the volume: it is killed at each thing that it does to a file, and
whatever is asked next finds every database whole. tests/deploy.rs runs this; it needs nothing but Python."""

import io
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import tarfile
import tempfile

TOOL = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../deploy/bin/sqlite-tool.py")).read()
IDS = [f"01970000-0000-7000-8000-00000000000{n}" for n in range(3)]
# Counts what changes a file, and dies before the one that is asked for.
KILL = '''
import os, shutil
left = int(os.environ["KILL_AT"])
def killing(real):
    def call(*args, **more):
        global left
        if left == 0:
            os._exit(9)
        left -= 1
        return real(*args, **more)
    return call
for name in ("rename", "remove", "makedirs"):
    setattr(os, name, killing(getattr(os, name)))
'''


def tool(data, *args, kill_at=None, stdin=b""):
    code = TOOL.replace('DATA = "/data"', f"DATA = {data!r}")
    if kill_at is not None:
        code = re.sub(r"\nmain\(", lambda found: KILL + found.group(0), code)
    return subprocess.run([sys.executable, "-I", "-c", code, *args], input=stdin, capture_output=True,
                          env={**os.environ, "KILL_AT": str(kill_at)})


def make(place, word, ids=IDS):
    """An instance of feedme 2, or enough of one, in which everything says `word`."""
    os.makedirs(f"{place}/workspaces")
    for file in ["platform.db"] + [f"workspaces/{id}.db" for id in ids]:
        db = sqlite3.connect(f"{place}/{file}")
        db.executescript(f"CREATE TABLE schema_migrations (name); INSERT INTO schema_migrations VALUES ('{word}');"
                         "CREATE TABLE workspaces (id, state); CREATE TABLE attachments (id, project_id, thumbnail)")
        if file == "platform.db":
            db.executemany("INSERT INTO workspaces VALUES (?, 'active')", [(id,) for id in ids])
        db.commit()
        db.close()


def make_one(file, word):
    db = sqlite3.connect(file)
    db.executescript(f"CREATE TABLE schema_migrations (name); INSERT INTO schema_migrations VALUES ('{word}')")
    db.close()


def says(place):
    """What all databases in a place say, which has to be one thing. None if there are none."""
    if os.path.isfile(place):
        files = [place]
    elif os.path.exists(f"{place}/platform.db"):
        files = [f"{place}/platform.db"] + [f"{place}/workspaces/{id}.db" for id in IDS]
    else:
        assert not os.path.exists(f"{place}/workspaces"), f"{place}: workspaces without their platform.db"
        first = f"{place}/feedme.db"
        return says(first) if os.path.exists(first) and open(first, "rb").read(4) != b"This" else None
    words = set()
    for file in files:
        assert os.path.exists(file), f"{file} is lost"
        db = sqlite3.connect(file)
        words |= {word for (word,) in db.execute("SELECT name FROM schema_migrations")}
        db.close()
    assert len(words) == 1, f"{place} is of more than one: {words}"
    return words.pop()


def kill_everywhere(what, prepare, args, before, after, stdin=b""):
    """`before` and `after` are what each place says: whenever it is killed, the next command finds one or the other."""
    at = 0
    while True:
        with tempfile.TemporaryDirectory() as data:
            prepare(data)
            done = tool(data, *args, kill_at=at, stdin=stdin)
            killed = done.returncode == 9
            assert killed or done.returncode == 0, f"{what}, {at}: {done.stderr.decode()}"
            # Whatever is asked next, here the least that there is.
            assert tool(data, "exists", "feedme.db").returncode in (0, 3)
            found = {place: says(f"{data}/{place}".rstrip("/")) if os.path.exists(f"{data}/{place}") else None for place in after}
            assert found in ([before, after] if killed else [after]), f"{what}, killed at {at}: {found}"
            left = set(os.listdir(data)) & {"moving.json", "discard.tmp"}
            assert not left, f"{what}, {at}: it left {left}"
            # As documented: again, or on from there, ends where it should.
            if killed and found == before:
                again = tool(data, *args, stdin=stdin)
                assert again.returncode == 0, f"{what}, {at}, again: {again.stderr.decode()}"
                assert {place: says(f"{data}/{place}".rstrip("/")) if os.path.exists(f"{data}/{place}") else None for place in after} == after
        if not killed:
            assert at > 3, f"{what} did little"
            print(f"ok: {what}, killed at each of {at} moments")
            return
        at += 1


def refused(done, why):
    assert done.returncode not in (0, 9) and why in done.stderr.decode(), (done.returncode, done.stderr.decode())


LIVE, UNDO, REPLACED, INCOMING = "", "undo.db", "replaced.db", "incoming.db"


def live_and(slot, word, of_two=True):
    def prepare(data):
        make(data, "live")
        with open(f"{data}/feedme.db", "w") as note:
            note.write("This is not a database any more. feedme 2 keeps its data in platform.db")
        make(f"{data}/{slot}", word) if of_two else make_one(f"{data}/{slot}", word)
    return prepare


def main():
    kill_everywhere("swap", live_and(UNDO, "undo"), ["swap", UNDO],
                    {LIVE: "live", UNDO: "undo", REPLACED: None}, {LIVE: "undo", UNDO: None, REPLACED: "live"})
    kill_everywhere("swap with feedme 1", live_and(UNDO, "one", of_two=False), ["swap", UNDO],
                    {LIVE: "live", UNDO: "one", REPLACED: None}, {LIVE: "one", UNDO: None, REPLACED: "live"})
    kill_everywhere("unswap", live_and(REPLACED, "old"), ["unswap"],
                    {LIVE: "live", REPLACED: "old"}, {LIVE: "old", REPLACED: None})
    kill_everywhere("remove", live_and(REPLACED, "old"), ["remove", REPLACED],
                    {LIVE: "live", REPLACED: "old"}, {LIVE: "live", REPLACED: None})
    kill_everywhere("snapshot over an older one", live_and(UNDO, "older"), ["snapshot"],
                    {LIVE: "live", UNDO: "older"}, {LIVE: "live", UNDO: "live"})
    with tempfile.TemporaryDirectory() as data:
        make(data, "new")
        backup = tool(data, "backup", "feedme.db").stdout
    kill_everywhere("receive", live_and(INCOMING, "older"), ["receive"],
                    {LIVE: "live", INCOMING: "older"}, {LIVE: "live", INCOMING: "new"}, stdin=backup)

    # A copy that lacks a workspace is none, wherever it comes from.
    def without(archive, name):
        output = io.BytesIO()
        with tarfile.open(fileobj=io.BytesIO(archive)) as source, \
                tarfile.open(fileobj=output, mode="w:gz", format=tarfile.GNU_FORMAT) as target:
            for member in source:
                if name not in member.name:
                    target.addfile(member, source.extractfile(member))
        return output.getvalue()

    for name in ("workspaces/", IDS[1]):
        with tempfile.TemporaryDirectory() as data:
            make(data, "live")
            refused(tool(data, "receive", stdin=without(backup, name)), "not whole")
            assert says(data) == "live" and not os.path.exists(f"{data}/incoming.db")
    for args in (["backup", "feedme.db"], ["snapshot"]):
        with tempfile.TemporaryDirectory() as data:
            make(data, "live")
            os.remove(f"{data}/workspaces/{IDS[2]}.db")
            refused(tool(data, *args), IDS[2])
    with tempfile.TemporaryDirectory() as data:
        live_and(UNDO, "undo")(data)
        shutil.rmtree(f"{data}/undo.db/workspaces")
        refused(tool(data, "swap", UNDO), "not whole")
        assert says(data) == "live"
    # What was there comes back as it was, also if it was broken already.
    def lost(place):
        os.remove(f"{place}/workspaces/{IDS[1]}.db")

    def damaged(place):
        with open(f"{place}/platform.db", "w") as platform:
            platform.write("damaged")

    for broken in (lost, damaged):
        with tempfile.TemporaryDirectory() as data:
            make(data, "old")
            broken(data)
            before = {file: open(f"{data}/{file}", "rb").read() for file in
                      ["platform.db"] + [f"workspaces/{name}" for name in os.listdir(f"{data}/workspaces")]}
            make(f"{data}/{INCOMING}", "backup")
            for args in (["swap", INCOMING], ["unswap"]):
                done = tool(data, *args)
                assert done.returncode == 0, done.stderr.decode()
                assert args == ["unswap"] or says(data) == "backup"
            assert {file: open(f"{data}/{file}", "rb").read() for file in before} == before
            assert len(os.listdir(f"{data}/workspaces")) == len(before) - 1 and not os.path.exists(f"{data}/{REPLACED}")
    print("ok: a restore that is undone brings back what was there, broken or not")
    # What is in the folder and not in the list is no part of it, and one that is damaged is there as it is.
    with tempfile.TemporaryDirectory() as data:
        make(data, "live")
        make_one(f"{data}/workspaces/01970000-0000-7000-8000-00000000000f.db", "being made")
        with open(f"{data}/workspaces/{IDS[0]}.db", "w") as damaged:
            damaged.write("damaged")
        done = tool(data, "backup", "feedme.db")
        assert done.returncode == 0 and b"IS DAMAGED" in done.stderr
        with tarfile.open(fileobj=io.BytesIO(done.stdout)) as archive:
            assert len(archive.getnames()) == 4, archive.getnames()
            assert archive.extractfile(f"workspaces/{IDS[0]}.db").read() == b"damaged"
    with tempfile.TemporaryDirectory() as data:
        make(data, "live")
        db = sqlite3.connect(f"{data}/platform.db")
        db.execute("INSERT INTO workspaces VALUES ('../../outside', 'active')")
        db.commit()
        db.close()
        refused(tool(data, "backup", "feedme.db"), "does not give")
    print("ok: a copy that is not whole is refused")


main()
