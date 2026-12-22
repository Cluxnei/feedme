"""What feedme-ctl does to the database in the data volume, mounted at /data.

It runs in a throwaway container with no network, as the user that owns the files, because the host
user cannot read the volume and feedme's image has nothing but its own binary.

  backup NAME   a verified copy of the database NAME, gzipped, on stdout; safe while feedme runs
  snapshot      the same copy, kept in the volume as undo.db
  receive       a gzipped backup on stdin, verified, into incoming.db
  migrations NAME   the migrations applied to the database NAME, one per line
  swap NAME     feedme.db becomes replaced.db, and NAME becomes feedme.db (feedme must be stopped);
                refused while there is a replaced.db, which may be the only copy of what is in it
  unswap        replaced.db becomes feedme.db again (feedme must be stopped)
  exists NAME   exits 0 if it is there and 3 if it is not; anything else means that nobody knows
  remove NAME...
  files         the attached files in the volume, a name and a size per line. They are never changed, so
                a name that a copy has already is a file that it has
  missing NAME  the files that the database NAME refers to and that are not in the volume, by name
  send          the files whose names come first on the lines of stdin, as a tar on stdout
  receive-files a tar of files on stdin: puts those that are missing in the volume
"""

import gzip
import os
import shutil
import re
import sqlite3
import sys
import tarfile

DATA = "/data"
LIVE = "feedme.db"
FILES = os.path.join(DATA, "files")
# workspace/attachment, both UUIDs. Nothing else is ever read or written there.
FILE = re.compile(r"[0-9a-f-]{36}/[0-9a-f-]{36}(-thumbnail)?")
NAMES = {LIVE, "undo.db", "incoming.db", "replaced.db", "backup.tmp", "undo.tmp", "incoming.tmp"}
MIN_FREE = int(os.environ.get("MIN_FREE_MB", "0")) * 1024 * 1024


def path(name):
    if name not in NAMES:
        sys.exit(f"unknown database {name}")
    return os.path.join(DATA, name)


def remove(name):
    for suffix in ("", "-wal", "-shm", "-journal"):
        try:
            os.remove(path(name) + suffix)
        except FileNotFoundError:
            pass


def move(source, target):
    """The -wal goes first and with its database: it holds committed changes."""
    if not os.path.exists(path(source)):
        sys.exit(f"no {source}")
    remove(target)
    for suffix in ("-wal", ""):
        if os.path.exists(path(source) + suffix):
            os.rename(path(source) + suffix, path(target) + suffix)
    remove(source)


def connect(name):
    # mode=rw: a missing database is an error, never a new empty one.
    return sqlite3.connect(f"file:{path(name)}?mode=rw", uri=True, timeout=30)


def migrations(name):
    database = connect(name)
    try:
        return [row[0] for row in database.execute("SELECT name FROM schema_migrations ORDER BY name")]
    finally:
        database.close()


def verify(name):
    database = connect(name)
    try:
        # One file from here on, without a -wal. feedme turns WAL back on when it opens it.
        database.execute("PRAGMA journal_mode = DELETE")
        problems = [row[0] for row in database.execute("PRAGMA integrity_check(5)")]
    finally:
        database.close()
    if problems != ["ok"]:
        sys.exit("integrity check failed: " + "; ".join(problems))
    if not migrations(name):
        sys.exit("not a feedme database: no migrations in it")


def copy(source, target):
    wal = path(source) + "-wal"
    size = os.path.getsize(path(source)) + (os.path.getsize(wal) if os.path.exists(wal) else 0)
    # The copy in the volume, and its compressed form on the host.
    if shutil.disk_usage(DATA).free < 2 * size + MIN_FREE:
        sys.exit("not enough free disk to copy the database")
    remove(target)
    origin, destination = connect(source), sqlite3.connect(path(target))
    try:
        # SQLite's online backup, in one step: a single consistent snapshot, WAL included.
        origin.backup(destination)
    finally:
        destination.close()
        origin.close()
    verify(target)


def files():
    if not os.path.isdir(FILES):
        return
    for workspace in sorted(os.scandir(FILES), key=lambda entry: entry.name):
        if workspace.is_dir(follow_symlinks=False):
            for file in sorted(os.scandir(workspace), key=lambda entry: entry.name):
                name = f"{workspace.name}/{file.name}"
                if FILE.fullmatch(name) and file.is_file(follow_symlinks=False):
                    yield name, file.stat().st_size


def missing(name):
    there = {name for name, _ in files()}
    database = connect(name)
    try:
        # A database from before there were files has none.
        if "0300_attachments" not in migrations(name):
            return []
        rows = database.execute("SELECT workspace_id || '/' || id, thumbnail FROM attachments ORDER BY id")
        names = [name for row in rows for name in ([row[0]] + ([row[0] + "-thumbnail"] if row[1] else []))]
    finally:
        database.close()
    return [name for name in names if name not in there]


def send(names):
    with tarfile.open(fileobj=sys.stdout.buffer, mode="w|") as archive:
        for name in names:
            if not FILE.fullmatch(name):
                sys.exit("not the name of a file")
            try:
                archive.add(os.path.join(FILES, name), name, recursive=False)
            except FileNotFoundError:
                pass  # Deleted since it was listed, weeks after it was removed.


def receive_files():
    with tarfile.open(fileobj=sys.stdin.buffer, mode="r|") as archive:
        for member in archive:
            if not FILE.fullmatch(member.name) or not member.isfile():
                sys.exit("not a copy of feedme's files")
            target = os.path.join(FILES, member.name)
            if os.path.exists(target):
                continue
            if shutil.disk_usage(DATA).free < member.size + MIN_FREE:
                sys.exit("not enough free disk for these files")
            os.makedirs(os.path.dirname(target), exist_ok=True)
            partial = os.path.join(os.path.dirname(target), ".partial-restore")
            with open(partial, "wb") as file:
                shutil.copyfileobj(archive.extractfile(member), file)
                file.flush()
                os.fsync(file.fileno())
            os.rename(partial, target)


def main(command, *names):
    os.umask(0o077)
    if command == "backup":
        try:
            copy(names[0], "backup.tmp")
            with open(path("backup.tmp"), "rb") as source:
                with gzip.GzipFile(fileobj=sys.stdout.buffer, mode="wb", compresslevel=6) as target:
                    shutil.copyfileobj(source, target, 1 << 20)
            sys.stdout.buffer.flush()
        finally:
            remove("backup.tmp")
    elif command == "snapshot":
        copy(LIVE, "undo.tmp")
        move("undo.tmp", "undo.db")
    elif command == "receive":
        remove("incoming.tmp")
        try:
            with gzip.open(sys.stdin.buffer) as source, open(path("incoming.tmp"), "wb") as target:
                while chunk := source.read(1 << 20):
                    if shutil.disk_usage(DATA).free < MIN_FREE:
                        sys.exit("not enough free disk for this backup")
                    target.write(chunk)
                target.flush()
                os.fsync(target.fileno())
            verify("incoming.tmp")
            move("incoming.tmp", "incoming.db")
        finally:
            remove("incoming.tmp")
    elif command == "migrations":
        print("\n".join(migrations(names[0])))
    elif command == "swap":
        if not os.path.exists(path(names[0])):
            sys.exit(f"no {names[0]}")
        if os.path.exists(path("replaced.db")):
            sys.exit("there is a replaced.db already")
        # Restoring is also for when the database is gone.
        if os.path.exists(path(LIVE)):
            move(LIVE, "replaced.db")
        try:
            move(names[0], LIVE)
        except OSError:
            if os.path.exists(path("replaced.db")):
                move("replaced.db", LIVE)
            raise
    elif command == "unswap":
        move("replaced.db", LIVE)
    elif command == "exists":
        try:
            os.stat(path(names[0]))
        except FileNotFoundError:
            sys.exit(3)
    elif command == "files":
        for name, size in files():
            print(name, size)
    elif command == "missing":
        print("\n".join(missing(names[0])))
    elif command == "send":
        send([line.split()[0] for line in sys.stdin if line.strip()])
        sys.stdout.buffer.flush()
    elif command == "receive-files":
        receive_files()
    elif command == "remove":
        for name in names:
            remove(name)
    else:
        sys.exit(f"unknown command {command}")


main(*sys.argv[1:])
