"""What feedme-ctl does to the databases in the data volume, mounted at /data.

It runs in a throwaway container with no network, as the user that owns the files, because the host
user cannot read the volume and feedme's image has nothing but its own binary.

feedme 1 has one database, feedme.db. feedme 2 has platform.db and a file for each workspace in workspaces/, and may have
a text called feedme.db. NAME is what feedme uses, `feedme.db`, or a copy that is kept beside it: `undo.db`,
`incoming.db` and `replaced.db`. A copy is a file if it is of feedme 1, and a folder with the same files if it is of 2.

A copy of feedme 2 is whole if it has the file of each workspace that its platform.db lists: any other is refused. Whatever
changes several files writes down first what it is about to do (`moving.json`), and every command begins by ending what an
earlier one left half done.

  finish        only that; exits 3 if nothing was left
  backup NAME   a verified copy of NAME on stdout, gzipped: the database, or a tar of all of them; safe while feedme runs
  kind NAME     what such a copy is: `db` or `tar`
  snapshot      the same copy, kept in the volume as undo.db
  receive       a gzipped backup on stdin, verified, into incoming.db
  migrations NAME   the migrations applied to the databases of NAME, one per line
  unknown NAME  the migrations that NAME has and that what feedme uses does not know, one per line
  swap NAME     what feedme uses becomes replaced.db, and NAME takes its place (feedme must be stopped);
                refused while there is a replaced.db, which may be the only copy of what is in it
  unswap        replaced.db is what feedme uses again (feedme must be stopped)
  exists NAME   exits 0 if it is there and 3 if it is not; anything else means that nobody knows
  remove NAME...
  files         the attached files in the volume, a name and a size per line. They are never changed, so
                a name that a copy has already is a file that it has
  missing NAME  the files that NAME refers to and that are not in the volume, by name
  send          the files whose names come first on the lines of stdin, as a tar on stdout
  receive-files a tar of files on stdin: puts those that are missing in the volume
"""

import gzip
import io
import json
import os
import shutil
import re
import sqlite3
import sys
import tarfile

DATA = "/data"
LIVE = "feedme.db"
PLATFORM = "platform.db"
WORKSPACES = "workspaces"
FILES = os.path.join(DATA, "files")
# workspace/attachment, both UUIDs. Nothing else is ever read or written there.
FILE = re.compile(r"[0-9a-f-]{36}/[0-9a-f-]{36}(-thumbnail)?")
# What is in a copy of feedme 2, and in a tar of it.
PART = re.compile(r"platform\.db|workspaces/[0-9a-f-]{36}\.db")
# The -wal is only beside one that is damaged.
PACKED = re.compile(f"({PART.pattern})(-wal)?")
NAMES = {LIVE, "undo.db", "incoming.db", "replaced.db", "backup.tmp", "undo.tmp", "incoming.tmp", "discard.tmp"}
# What is to be moved, while it is.
MOVING = os.path.join(DATA, "moving.json")
# How the text begins that feedme 2 leaves in the place of a database of feedme 1.
NOTE = b"This is not a database any more. feedme 2"
MIN_FREE = int(os.environ.get("MIN_FREE_MB", "0")) * 1024 * 1024


def path(name):
    if name not in NAMES:
        sys.exit(f"unknown database {name}")
    return os.path.join(DATA, name)


def there(file):
    # Not os.path.exists, which says no when it cannot tell.
    try:
        os.stat(file)
        return True
    except (FileNotFoundError, NotADirectoryError):
        return False


def is_note(file):
    if not os.path.isfile(file):
        return False
    with open(file, "rb") as text:
        return text.read(len(NOTE)) == NOTE


def folder(name):
    """Where the files of feedme 2 are, if this is of feedme 2."""
    place = DATA if name == LIVE else path(name)
    return place if there(os.path.join(place, PLATFORM)) else None


def parts(name):
    """The databases of NAME, by the names that they have in a copy. The platform's comes first: whatever is
    decided there is done in a workspace later, and a workspace that is newer knows that it did it."""
    place = folder(name)
    if not place:
        return {LIVE: path(name)}
    # As it says itself, and not what happens to be in the folder.
    listed = [PLATFORM] + [f"{WORKSPACES}/{id}.db" for id in active(os.path.join(place, PLATFORM))]
    for part in listed:
        if not PART.fullmatch(part):
            sys.exit(f"{name}: its {PLATFORM} lists a workspace with an id that feedme does not give")
    return {part: os.path.join(place, part) for part in listed}


def active(platform):
    try:
        database = connect(platform)
        try:
            return [row[0] for row in database.execute("SELECT id FROM workspaces WHERE state = 'active' ORDER BY id")]
        finally:
            database.close()
    except sqlite3.DatabaseError as error:
        sys.exit(f"{PLATFORM}: {error}")


def check_whole(name):
    """A damaged file is there. One that is not would be lost with whatever this copy takes the place of."""
    lost = [part for part, file in parts(name).items() if not there(file)]
    if lost:
        sys.exit(f"{name} is not whole: it lacks {', '.join(lost)}")


def remove_file(file):
    for suffix in ("", "-wal", "-shm", "-journal"):
        try:
            os.remove(file + suffix)
        except FileNotFoundError:
            pass


def exists(name):
    if name == LIVE:
        if any(there(os.path.join(DATA, part)) for part in (PLATFORM, WORKSPACES)):
            return True
        return there(path(LIVE)) and not is_note(path(LIVE))
    return there(path(name))


# ---- Moving ----

def is_of_two(name):
    if name == LIVE:
        return any(there(os.path.join(DATA, item)) for item in (PLATFORM, WORKSPACES))
    return os.path.isdir(path(name))


def items(name, of_two):
    """The files of NAME that are moved. A -wal has committed changes: it goes before its database."""
    if of_two:
        place = DATA if name == LIVE else path(name)
        return [os.path.join(place, item) for item in (PLATFORM + "-wal", PLATFORM, WORKSPACES)]
    return [path(name) + "-wal", path(name)]


def take_step(source, target, of_two):
    """Moves what was not moved yet: nothing was at `target` when this was written down."""
    if of_two and target != LIVE:
        os.makedirs(path(target), exist_ok=True)
    pairs = list(zip(items(source, of_two), items(target, of_two)))
    if of_two and target == LIVE:
        # platform.db is the last to come and, above, the first to go: feedme does not start without it beside workspaces.
        pairs = pairs[2:] + pairs[:2]
    for file, place in pairs:
        if there(file):
            os.rename(file, place)
    # What SQLite left beside them, and the text about where the data is.
    for suffix in ("-shm", "-journal"):
        try:
            os.remove(items(source, of_two)[1] + suffix)
        except FileNotFoundError:
            pass
    if source == LIVE and is_note(path(LIVE)):
        os.remove(path(LIVE))
    if source != LIVE and os.path.isdir(path(source)):
        shutil.rmtree(path(source))


def write_down(steps):
    with open(MOVING + ".tmp", "w") as file:
        json.dump(steps, file)
        file.flush()
        os.fsync(file.fileno())
    os.rename(MOVING + ".tmp", MOVING)
    folder = os.open(DATA, os.O_RDONLY)
    try:
        os.fsync(folder)
    finally:
        os.close(folder)


def written_down():
    try:
        with open(MOVING) as file:
            return json.load(file)
    except FileNotFoundError:
        return None


def finish():
    """Ends what is written down, from wherever it stopped. Whether there was anything."""
    steps = written_down()
    if steps is not None:
        while steps:
            take_step(*steps[0])
            # Never again: what comes next may be put where this was taken from.
            steps = steps[1:]
            write_down(steps)
        os.remove(MOVING)
    # Only what was given up is ever in here.
    if there(path("discard.tmp")):
        if os.path.isdir(path("discard.tmp")):
            shutil.rmtree(path("discard.tmp"))
        remove_file(path("discard.tmp"))
    return steps is not None


def move(*pairs):
    """Each (source, target) after the other, all of them or none. What a target has is given up."""
    steps, gone = [], set()
    for source, target in pairs:
        if not exists(source):
            sys.exit(f"no {source}")
        if target not in gone and exists(target):
            steps.append((target, "discard.tmp", is_of_two(target)))
        steps.append((source, target, is_of_two(source)))
        gone.add(source)
    write_down(steps)
    try:
        finish()
    except OSError:
        # The disk does not let it: back, from the one that was under way.
        begun = len(steps) - len(written_down() or []) + 1
        write_down([(target, source, of_two) for source, target, of_two in reversed(steps[:begun])])
        finish()
        raise


def remove(name):
    if exists(name):
        move((name, "discard.tmp"))


def connect(file):
    # mode=rw: a missing database is an error, never a new empty one.
    return sqlite3.connect(f"file:{file}?mode=rw", uri=True, timeout=30)


def applied(file):
    database = connect(file)
    try:
        return [row[0] for row in database.execute("SELECT name FROM schema_migrations ORDER BY name")]
    finally:
        database.close()


def migrations(name):
    if not folder(name):
        return applied(path(name))
    # With the kind of file: both kinds have a first one.
    return sorted({f"{part.split('/')[0]}/{one}" for part, file in parts(name).items() for one in whole(part, file, applied) or []})


def unknown(name):
    if folder(LIVE) and not folder(name):
        return []  # feedme 2 knows every feedme 1, and converts it.
    known = set(migrations(LIVE))
    return [one for one in migrations(name) if one not in known]


def verify(file):
    database = connect(file)
    try:
        # One file from here on, without a -wal. feedme turns WAL back on when it opens it.
        database.execute("PRAGMA journal_mode = DELETE")
        problems = [row[0] for row in database.execute("PRAGMA integrity_check(5)")]
    finally:
        database.close()
    if problems != ["ok"]:
        raise sqlite3.DatabaseError("integrity check failed: " + "; ".join(problems))
    if not applied(file):
        raise sqlite3.DatabaseError("not a feedme database: no migrations in it")


def whole(name, file, work, otherwise=lambda: None):
    """Does something with one database. One workspace's that is damaged keeps nobody else from their backups, nor from
    a deploy: it is told of, and `otherwise` is done. Any other ends all of it."""
    try:
        return work(file)
    except sqlite3.DatabaseError as error:
        if not name.startswith(WORKSPACES):
            sys.exit(f"{name}: {error}")
        print(f"{name} IS DAMAGED, and kept as it is: {error}", file=sys.stderr)
        return otherwise()


def copy_file(source, target):
    origin, destination = connect(source), sqlite3.connect(target)
    try:
        # SQLite's online backup, in one step: a single consistent snapshot, WAL included.
        origin.backup(destination)
    finally:
        destination.close()
        origin.close()
    verify(target)


def copy(source, target):
    if not exists(source):
        sys.exit(f"no {source}")
    check_whole(source)
    wanted = parts(source)
    size = sum(os.path.getsize(file + suffix) for file in wanted.values() for suffix in ("", "-wal") if os.path.exists(file + suffix))
    # The copy in the volume, and its compressed form on the host.
    if shutil.disk_usage(DATA).free < 2 * size + MIN_FREE:
        sys.exit("not enough free disk to copy the database")
    remove(target)
    if not folder(source):
        whole(LIVE, path(source), lambda file: copy_file(file, path(target)))
        return
    os.makedirs(os.path.join(path(target), WORKSPACES))
    copied = [PLATFORM]
    # The list is that of the copy: a workspace may be made just now. Its file is there before it is listed.
    for name in copied:
        file, place = os.path.join(folder(source), name), os.path.join(path(target), name)

        def as_it_is():
            remove_file(place)
            for suffix in ("-wal", ""):
                if os.path.exists(file + suffix):
                    shutil.copyfile(file + suffix, place + suffix)

        whole(name, file, lambda file: copy_file(file, place), as_it_is)
        if name == PLATFORM:
            copied += [part for part in parts(target) if part != PLATFORM]
    check_whole(target)


def unpack(source, target):
    """A gzipped backup into the folder or the file `target`, as whatever it is."""
    def write(content, file):
        with open(file, "wb") as output:
            while chunk := content.read(1 << 20):
                if shutil.disk_usage(DATA).free < MIN_FREE:
                    sys.exit("not enough free disk for this backup")
                output.write(chunk)
            output.flush()
            os.fsync(output.fileno())

    content = io.BufferedReader(gzip.open(source), 1 << 20)
    # A tar of ours begins with the name of its first file.
    if not content.peek(16).startswith(PLATFORM.encode()):
        write(content, path(target))
        return
    os.makedirs(os.path.join(path(target), WORKSPACES))
    with tarfile.open(fileobj=content, mode="r|") as archive:
        for member in archive:
            if not PACKED.fullmatch(member.name) or not member.isfile():
                sys.exit("not a backup of feedme")
            write(archive.extractfile(member), os.path.join(path(target), member.name))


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
    names = []
    for part, file in parts(name).items():
        # The platform has none, nor does a database from before there were files.
        column = {LIVE: "workspace_id", PLATFORM: None}.get(part, "project_id")
        if not column or part == LIVE and "0300_attachments" not in applied(file):
            continue
        sql = f"SELECT {column} || '/' || id, thumbnail FROM attachments ORDER BY id"

        def attached(file):
            database = connect(file)
            try:
                return database.execute(sql).fetchall()
            finally:
                database.close()

        for stored, thumbnail in whole(part, file, attached) or []:
            names += [stored] + ([stored + "-thumbnail"] if thumbnail else [])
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
    finished = finish()
    if command == "backup":
        try:
            copy(names[0], "backup.tmp")
            with gzip.GzipFile(fileobj=sys.stdout.buffer, mode="wb", compresslevel=6) as target:
                if folder("backup.tmp"):
                    # Without extra headers, so that the first bytes are the first name: `unpack` goes by that.
                    with tarfile.open(fileobj=target, mode="w|", format=tarfile.GNU_FORMAT) as archive:
                        for name, file in parts("backup.tmp").items():
                            for suffix in ("", "-wal"):
                                if os.path.exists(file + suffix):
                                    archive.add(file + suffix, name + suffix, recursive=False)
                else:
                    with open(path("backup.tmp"), "rb") as source:
                        shutil.copyfileobj(source, target, 1 << 20)
            sys.stdout.buffer.flush()
        finally:
            remove("backup.tmp")
    elif command == "snapshot":
        copy(LIVE, "undo.tmp")
        move(("undo.tmp", "undo.db"))
    elif command == "receive":
        remove("incoming.tmp")
        try:
            unpack(sys.stdin.buffer, "incoming.tmp")
            check_whole("incoming.tmp")
            for name, file in parts("incoming.tmp").items():
                whole(name, file, verify)
            move(("incoming.tmp", "incoming.db"))
        finally:
            remove("incoming.tmp")
    elif command == "migrations":
        print("\n".join(migrations(names[0])))
    elif command == "unknown":
        print("\n".join(unknown(names[0])))
    elif command == "kind":
        print("tar" if folder(names[0]) else "db")
    elif command == "swap":
        if not exists(names[0]):
            sys.exit(f"no {names[0]}")
        if exists("replaced.db"):
            sys.exit("there is a replaced.db already")
        check_whole(names[0])
        if is_of_two(LIVE) and there(path(LIVE)) and not is_note(path(LIVE)):
            sys.exit("there is a database of feedme 1 beside those of feedme 2: a person has to say which it is")
        # Restoring is also for when the database is gone.
        move(*[(LIVE, "replaced.db")] * exists(LIVE), (names[0], LIVE))
    elif command == "unswap":
        # Whole or not: it is what was here, and what took its place is worse.
        move(("replaced.db", LIVE))
    elif command == "finish":
        if not finished:
            sys.exit(3)
    elif command == "exists":
        if not exists(names[0]):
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
