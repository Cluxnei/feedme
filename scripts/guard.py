#!/usr/bin/env python3
"""Keeps what is secret or internal out of this repository, which is public from the first push of a branch.

    scripts/guard.sh install          the git hooks, and the gitleaks that they run
    scripts/guard.sh text <file>      a text before it is published, such as a pull request's description; - is stdin
    scripts/guard.sh range <a>..<b>   the commits that `git log` would list; also --all
    scripts/guard.sh tree [<commit>]  every file, as it is there

`staged` and `pre-push` are for .githooks/, `ci` for .github/workflows/guard.yml.

What has a shape of its own (keys, tokens) is gitleaks' work: .gitleaks.toml. What needs more than a pattern is here:
addresses, names of people and machines, files that should not be here, what images carry. .guard-exceptions has the
exceptions. The rules are generic: what they protect is never written here, nor its hash, which can be guessed.

A finding never has the value, because the log is public. docs/operations.md, "Security checks".
"""

import collections
import concurrent.futures
import datetime
import ipaddress
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXCEPTIONS = ".guard-exceptions"
IN_CI = os.environ.get("GITHUB_ACTIONS") == "true"

Finding = collections.namedtuple("Finding", "rule path line commit")
# A line to look at. `path` is None in a message or a description, where `source` says which.
Line = collections.namedtuple("Line", "text path number commit source", defaults=(None,))


class Stop(Exception):
    """The check could not be made, which is not the same as passing."""


def git(*args, stdin=None):
    done = subprocess.run(["git", *args], input=stdin, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if done.returncode:
        raise Stop("git %s: %s" % (args[0], done.stderr.decode("utf-8", "replace").strip()))
    return done.stdout


def git_text(*args):
    return git(*args).decode("utf-8", "replace")


# ---------------------------------------------------------------- What to do about each rule

REMOVE = "Take it out"
ADVICE = {
    "public-address": REMOVE + ", or use a documentation address: 192.0.2.0/24, 198.51.100.0/24, 203.0.113.0/24, 2001:db8::/32.",
    "private-address": REMOVE + ", or use a documentation address, such as 192.0.2.10. Tests and docs may have private ones.",
    "home-directory": "Write ~ or $HOME, or a made-up name, such as /home/ana.",
    "email": "Use an address at example.com.",
    "login": "Write it with a made-up host: deploy@server, or a name under example.com.",
    "ssh-host": "Write `server` for the name of the machine.",
    "internal-host": "Use a name under example.com or .example.",
    "secret-file": "Do not commit it. If anything in it is in use, revoke that first. A sample ends in .example.",
    "data-file": "Do not commit databases, dumps, backups, logs or archives. A test makes its own when it runs.",
    "binary-file": "Only images, fonts and videos may be binary, in types that this check can look into.",
    "metadata": "The file says who made it, where or with what. Strip it: exiftool -all= FILE, or export it without metadata.",
    "file-name": "It has something secret, personal or internal, so it is not printed. Rename the file.",
    "ignore-file": "gitleaks would leave out what this file lists, with no reason and no date. .gitleaks.toml has the exceptions.",
    "merged-migration": "A merged migration has already run somewhere. Leave it as it is on main, and add a new one.",
    "release-file": "Only the release pull request changes this file. Put it back; the entry goes in the description (CONTRIBUTING.md).",
    "release-version": "Only the release pull request changes the version. Put it back as it is on main.",
    "file-size": "Too large for the repository. Make it smaller, or keep it elsewhere.",
    "merge-marker": "A conflict was left unresolved.",
    "lock-file": "Cargo.lock does not match Cargo.toml. Run `cargo check` and commit the lock file.",
}
SECRET = "If it is real, revoke it now, before anything else. If it is not, .gitleaks.toml has the exceptions."
# Rules about what a pull request changes, which nobody needs to rewrite history for.
OF_CHANGES = {"merged-migration", "release-file", "release-version", "file-size", "merge-marker", "lock-file"}


# ---------------------------------------------------------------- Lines

# Addresses that tests use on purpose, and that everyone knows.
KNOWN_PUBLIC = {"1.1.1.1", "2.2.2.2", "8.8.8.8", "9.9.9.9"}
IPV4 = re.compile(r"(?<![\w.])(?:\d{1,3}\.){3}\d{1,3}(?![\w]|\.\d)")
# Every public one starts with four digits, the first a 2 or a 3. Anything shorter is as likely to be a Rust path: a::b.
IPV6 = re.compile(r"(?<![\w:.])[23][0-9a-fA-F]{3}:[0-9a-fA-F:]+(?![\w])")
LOCAL_IPV6 = re.compile(r"(?<![\w:.])(?:f[cd][0-9a-fA-F]{2}|fe80):[0-9a-fA-F:]+(?![\w])", re.I)
SHARED = ipaddress.ip_network("100.64.0.0/10")
PRIVATE = [ipaddress.ip_network(n) for n in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")] + [SHARED]
DOCUMENTATION = [ipaddress.ip_network(n) for n in ("2001:db8::/32", "3fff::/20")]

# Whoever these are, they are nobody.
MADE_UP = {
    "ana", "bia", "alice", "bob", "user", "username", "you", "me", "name", "someone", "somebody", "example", "runner",
    "runneradmin", "app", "feedme", "deploy", "linuxbrew", "ubuntu", "shared", "public", "default", "usuario", "voce",
}
HOME = re.compile(r"(?:(?<![\w.~}-])/(?:home|Users)/|\b[A-Za-z]:(?:\\{1,2}|/)[Uu]sers(?:\\{1,2}|/))([A-Za-z0-9_][\w.-]*)")

EMAIL = re.compile(r"(?<![\w.+/-])([A-Za-z0-9][\w.+-]*)@((?:[A-Za-z0-9-]+\.)+[A-Za-z]{2,})(?![\w-])")
RESERVED = re.compile(r"(?:^|\.)(?:example\.(?:com|org|net)|example|test|invalid|localhost)$", re.I)
UNIT = re.compile(r"\.(?:service|timer|socket|target|path)$")  # of systemd: name@instance.service
# Addresses of services, not of people: what git clones from, Dependabot, and what tools sign commits with.
SERVICES = {
    "git@github.com", "noreply@github.com", "support@github.com", "noreply@anthropic.com", "noreply@openai.com",
    "cursoragent@cursor.com",
}
# `Signed-off-by: Name <address>`, the whole line. In a commit message it says no more than the commit's author does.
TRAILER = re.compile(r"^(?:[A-Za-z]+-)+by: [^<>@]*<[^<>@\s]+@[^<>@\s]+>\s*$", re.I)
MESSAGE = "commit message"
NOREPLY = "users.noreply.github.com"

HOSTS = {"host", "server", "hostname", "your-server", "servidor", "localhost", "example", "vps", "machine"}
# An account at a machine whose name has no dot. The names are those of accounts on servers: others are packages and systemd units.
LOGIN = re.compile(r"(?<![\w./-])(?:root|admin|ubuntu|debian|ec2-user|deploy|deployer|opc|pi|user|git)@(?!sha256:)([A-Za-z][\w-]*)(?![\w(-]|\.\w)")
SSH = re.compile(
    r"(?:^|[`$;&|(\"']\s*|\bsudo\s+)(?:ssh|sftp|mosh|autossh)\s+(?:-[46AaCfGgKkMNnqsTtVvXxYy]+\s+|-[BbcDEeFIiJLlmOopQRSWw]\s*\S+\s+)*"
    r"([A-Za-z][\w.@-]*)(?=$|[\s`\"')])"
)
SCP = re.compile(r"(?:^|[`$;&|(\"']\s*)(?:scp|rsync)\s.*?(?<![\w/.:@-])([A-Za-z][\w.@-]*):(?=[~/.\w])")
SSH_CONFIG = re.compile(r"^\s*(?:Host|HostName|ProxyJump)\s+([A-Za-z0-9][\w.@-]*)\s*$")
SSH_URL = re.compile(r"\bssh://(?:[\w.-]+@)?([A-Za-z][\w.-]*)")
INTERNAL = re.compile(
    r"(?<![\w.-])(?:[A-Za-z0-9](?:[\w-]*[A-Za-z0-9])?\.)+(?:internal|intranet|corp|lan|home\.arpa|ts\.net)(?![\w-]|\.\w)", re.I
)
# The names of feedme that are public. Any other one of the same domains is somebody's own machine.
OWN_DOMAIN = re.compile(r"(?<![\w.-])((?:[\w-]+\.)+cluxnei\.dev)(?![\w-])", re.I)
OWN_PUBLIC = {"feedme.cluxnei.dev"}
DOCKER_HOST = {"host.docker.internal", "gateway.docker.internal"}


def for_tests_or_docs(path):
    return path is not None and (
        path.startswith(("tests/", "docs/")) or path.endswith(".md") or re.match(r"scripts/(?:test|smoke-test)-", path)
    )


def address(text):
    try:
        return ipaddress.ip_address(text)
    except ValueError:
        return None


def made_up_host(host):
    host = host.lower().split("@")[-1].rstrip(".")
    return host in HOSTS or host == "github.com" or host in OWN_PUBLIC or bool(RESERVED.search(host))


def rules_of(text, path, source=None):
    """The rules that this line breaks: of a file, or else of what `source` says."""
    if any(address(m) and m not in KNOWN_PUBLIC and address(m).is_global and not address(m).is_multicast
           for m in IPV4.findall(text)):
        yield "public-address"
    elif any(ip and ip.is_global and not any(ip in n for n in DOCUMENTATION) for ip in map(address, IPV6.findall(text))):
        yield "public-address"
    if not for_tests_or_docs(path):
        for match in IPV4.finditer(text):
            ip = address(match.group())
            # A range that a standard names says nothing about anyone's network.
            a_range = any(text.startswith(str(n), match.start()) for n in PRIVATE)
            if ip and not a_range and any(ip in n for n in PRIVATE):
                yield "private-address"
                break
        else:
            if any(ip and "::" != str(ip)[-2:] for ip in map(address, LOCAL_IPV6.findall(text))):
                yield "private-address"
    if "sers" in text or "home" in text.lower():
        if any(name.rstrip(".").lower() not in MADE_UP for name in HOME.findall(text)):
            yield "home-directory"
    if "@" in text:
        signed = source == MESSAGE and TRAILER.match(text)
        for user, host in [] if signed else EMAIL.findall(text):
            host = host.lower()
            if not (RESERVED.search(host) or host == NOREPLY or UNIT.search(host) or "%s@%s" % (user.lower(), host) in SERVICES):
                yield "email"
                break
        if any(host.lower() not in HOSTS for host in LOGIN.findall(text)):
            yield "login"
    if any(not made_up_host(h) for p in (SSH, SCP, SSH_CONFIG, SSH_URL) for h in p.findall(text)):
        yield "ssh-host"
    if any(h.lower() not in DOCKER_HOST and not h.lower().startswith("metadata.google.") for h in INTERNAL.findall(text)) or any(
        h.lower() not in OWN_PUBLIC for h in OWN_DOMAIN.findall(text)
    ):
        yield "internal-host"


# ---------------------------------------------------------------- Files

SAMPLE = re.compile(r"\.(?:example|sample|template)$", re.I)
SECRET_FILE = re.compile(
    r"(?:^|/)(?:\.env(?:\..+)?|[^/]+\.env|id_(?:rsa|dsa|ecdsa|ed25519)[^/]*|authorized_keys|known_hosts|\.netrc|_netrc|\.pgpass"
    r"|\.npmrc|\.pypirc|\.git-credentials|\.htpasswd|kubeconfig|credentials(?:\.json|\.toml)?|\.(?:aws|ssh|gnupg|kube)/.+"
    r"|[^/]+\.(?:pem|key|p8|p12|pfx|jks|keystore|ppk|kdbx?|gpg|asc|age|tfstate|tfvars|mobileprovision|ovpn))$",
    re.I,
)
DATA_FILE = re.compile(
    r"(?:\.(?:db|sqlite3?|s3db|mdb|dump|dmp|bak|backup|old|orig|rdb|har|pcapng?|log|core|zip|7z|rar|tar|tgz|gz|bz2|xz|zst|jsonl"
    r"|parquet)|-(?:wal|shm|journal)|\.db-(?:wal|shm)|\.sql\.\w+|(?:^|/)\.DS_Store|_history)$",
    re.I,
)
MEDIA = re.compile(r"\.(?:png|jpe?g|webp|gif|ico|ttf|otf|woff2?|mp4|m4v|mov|webm)$", re.I)
# Archives and databases under another name.
DATA_MAGIC = (b"SQLite format 3\0", b"PGDMP", b"PK\3\4", b"\x1f\x8b", b"BZh", b"\xfd7zXZ", b"\x28\xb5\x2f\xfd", b"7z\xbc\xaf")

# What an image may say of itself: its size, resolution, colours, which way is up, and what wrote it.
EXIF_FINE = {
    0x0100, 0x0101, 0x0102, 0x0103, 0x0106, 0x0112, 0x0115, 0x011A, 0x011B, 0x0128, 0x0131, 0x0213, 0x8769,
    0x9000, 0x9101, 0xA000, 0xA001, 0xA002, 0xA003,
}
PNG_TEXT_FINE = {b"Software"}
VIDEO_PERSONAL = re.compile(
    rb"\xa9(?:xyz|mak|mod|ART|aut|day|cmt|nam)|loci|com\.apple\.quicktime\.(?:location|make|model|author|creationdate)"
    rb"|com\.android\.(?:version|manufacturer|model)"
)


def exif_is_personal(data):
    data = data[6:] if data.startswith(b"Exif\0\0") else data
    order = {b"II": "<", b"MM": ">"}.get(data[:2])
    if not order:
        return True
    try:
        pending, seen = [struct.unpack_from(order + "I", data, 4)[0]], set()
        while pending:
            at = pending.pop()
            if at in seen or at == 0:
                continue
            seen.add(at)
            (count,) = struct.unpack_from(order + "H", data, at)
            for entry in range(at + 2, at + 2 + 12 * count, 12):
                tag, _, _, value = struct.unpack_from(order + "HHII", data, entry)
                if tag not in EXIF_FINE:
                    return True
                if tag == 0x8769:
                    pending.append(value)
    except struct.error:
        return True
    return False


def has_personal_metadata(data):
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        at = 8
        while at + 8 <= len(data):
            size, kind = struct.unpack_from(">I4s", data, at)
            body = data[at + 8 : at + 8 + size]
            if kind == b"eXIf" and exif_is_personal(body):
                return True
            if kind in (b"tEXt", b"zTXt", b"iTXt") and body.split(b"\0")[0] not in PNG_TEXT_FINE:
                return True
            at += size + 12
        return False
    if data.startswith(b"\xff\xd8"):
        at = 2
        while at + 4 <= len(data) and data[at] == 0xFF and data[at + 1] != 0xDA:
            size = struct.unpack_from(">H", data, at + 2)[0]
            marker, body = data[at + 1], data[at + 4 : at + 2 + size]
            if marker == 0xE1 and not (body.startswith(b"Exif\0\0") and not exif_is_personal(body)):
                return True
            if marker in (0xFE, 0xED):  # a comment, and what a press photograph says of its author
                return True
            at += 2 + size
        return False
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        at = 12
        while at + 8 <= len(data):
            kind, size = struct.unpack_from("<4sI", data, at)
            if kind == b"XMP " or (kind == b"EXIF" and exif_is_personal(data[at + 8 : at + 8 + size])):
                return True
            at += 8 + size + size % 2
        return False
    if data.startswith(b"GIF8"):
        return b"XMP DataXMP" in data
    if data[4:8] in (b"ftyp", b"moov", b"wide", b"mdat"):
        # Only the index: the film itself has any four bytes there are.
        at, index = 0, b""
        while at + 8 <= len(data):
            size, kind = struct.unpack_from(">I4s", data, at)
            head = 8
            if size == 1 and at + 16 <= len(data):
                size, head = struct.unpack_from(">Q", data, at + 8)[0], 16
            size = len(data) - at if size == 0 else max(size, head)
            if kind in (b"moov", b"meta", b"udta", b"uuid"):
                index += data[at + head : at + size]
            at += size
        return bool(VIDEO_PERSONAL.search(index))
    if data.startswith(b"\x1a\x45\xdf\xa3"):
        return bool(re.search(rb"LOCATION|ARTIST|com\.android|com\.apple", data[:65536] + data[-65536:]))
    return False


def utf16(data):
    return data[:2] in (b"\xff\xfe", b"\xfe\xff")


def rules_of_file(path, data):
    """The rules that this file breaks as a whole."""
    if path.split("/")[-1] == ".gitleaksignore":
        yield "ignore-file"
    if SAMPLE.search(path):
        pass
    elif SECRET_FILE.search(path):
        yield "secret-file"
        return
    elif DATA_FILE.search(path) or data.startswith(DATA_MAGIC):
        yield "data-file"
        return
    if b"\0" in data[:8000] and not utf16(data) and not MEDIA.search(path):
        yield "binary-file"
    elif data.startswith(b"%PDF-"):
        yield "binary-file"
    elif has_personal_metadata(data):
        yield "metadata"


# ---------------------------------------------------------------- What git has

HUNK = re.compile(rb"@@ -\d+(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")
NO_BLOB = re.compile(r"^0+$")
MARK = "guard-commit "


def changed_files(raw):
    """(commit, status, blob, path) from `--raw -z`, with a line of MARK before each commit."""
    commit, fields = None, iter(raw.split(b"\0"))
    for field in fields:
        text = field.decode("utf-8", "surrogateescape").lstrip("\n")
        if text.startswith(MARK):
            commit, _, text = text[len(MARK) :].partition("\n")
            text = text.lstrip("\n")
        if text.startswith(":"):
            _, mode, _, blob, status = text.split(" ")
            path = next(fields).decode("utf-8", "surrogateescape")
            # 160000 is a submodule, whose "blob" is a commit elsewhere.
            if mode != "160000":
                yield commit, status[0], blob, path


def blobs(names):
    """The contents of many blobs, with one git."""
    names = list(dict.fromkeys(names))
    out, at, contents = git("cat-file", "--batch", stdin="\n".join(names).encode()), 0, {}
    for name in names:
        end = out.index(b"\n", at)
        header = out[at:end].split()
        if len(header) != 3:
            raise Stop("a file's content is missing: is this a shallow clone?")
        size = int(header[2])
        contents[name] = out[end + 1 : end + 1 + size]
        at = end + 1 + size + 1
    return contents


def added_lines(patch, not_shown=None):
    """The lines that a patch adds. The hunks' own counts say what is a line, and what is a header. The files that git
    takes for binary, because of their encoding or of .gitattributes, go to the set `not_shown`."""
    commit = path = both = None
    old = new = number = 0
    for raw in patch.split(b"\n"):
        if old or new:
            if raw.startswith(b"+"):
                yield Line(raw[1:].decode("utf-8", "replace").rstrip("\r"), path, number, commit)
                number, new = number + 1, new - 1
            elif raw.startswith(b"-"):
                old -= 1
            continue
        hunk = HUNK.match(raw)
        if hunk:
            old, new = (int(n) if n is not None else 1 for n in (hunk.group(1), hunk.group(3)))
            number = int(hunk.group(2))
        elif raw.startswith(MARK.encode()):
            commit = raw[len(MARK) :].decode()
        elif raw.startswith(b"+++ "):
            path = unquote(raw[4:])
        elif raw.startswith(b"diff --git "):
            names = raw[len(b"diff --git ") :]
            # Twice the same name, after a/ and b/: nothing is a rename here.
            both = unquote(names[len(names) // 2 + 1 :])
        elif raw.startswith(b"Binary files ") and not_shown is not None:
            not_shown.add((commit, both))


def unquote(name):
    name = name.rstrip(b"\t")
    if name.startswith(b'"'):
        name = name[1:-1].decode("unicode_escape").encode("latin-1")
    return name[2:].decode("utf-8", "surrogateescape") if name.startswith(b"b/") else None


# Whatever the person's own configuration says. A rename is a new file: some rules look at where a file is.
DIFF = ["--no-renames", "--no-ext-diff", "--no-textconv", "--no-color", "--no-abbrev", "--src-prefix=a/", "--dst-prefix=b/"]


def decoded(content):
    return content.decode("utf-16" if utf16(content) else "utf-8", "replace")


def whole(content, path, commit):
    return [Line(text, path, number, commit) for number, text in enumerate(decoded(content).splitlines(), 1)]


def look_at(raw, patch):
    """Findings of our own in a diff: its files, and the lines it adds."""
    files = [f for f in changed_files(raw) if f[1] != "D"]
    contents = blobs(blob for _, _, blob, _ in files if not NO_BLOB.match(blob))
    # gitleaks reads the same patch, but does not look at names.
    names = [Line(path, None, 0, commit, NAME) for commit, _, _, path in files]
    in_names = AT_ONCE.submit(gitleaks_on, names)
    not_shown, hidden, findings = set(), [], []
    lines = list(added_lines(patch, not_shown))
    for commit, status, blob, path in files:
        content = contents.get(blob, b"")
        if any(rules_of(path, None)):
            findings.append(Finding("file-name", None, 0, commit))
        findings += [Finding(rule, path, 0, commit) for rule in rules_of_file(path, content)]
        if (commit, path) in not_shown and (utf16(content) or b"\0" not in content[:8000]):
            hidden += whole(content, path, commit)
    for at, _ in in_names.result():
        UNPRINTABLE.add(names[at].text)
        findings.append(Finding("file-name", None, 0, names[at].commit))
    # Nor did it see what the patch does not show.
    findings += [Finding(rule, hidden[at].path, hidden[at].number, hidden[at].commit) for at, rule in gitleaks_on(hidden)]
    return findings + look_at_lines(lines + hidden)


def look_at_lines(lines):
    return [Finding(rule, line.path or line.source, line.number, line.commit)
            for line in lines for rule in dict.fromkeys(rules_of(line.text, line.path, line.source))]


# ---------------------------------------------------------------- gitleaks

def pinned_gitleaks():
    with open(os.path.join(ROOT, "scripts", "security-tools.sh"), encoding="utf-8") as tools:
        return re.search(r"gitleaks/gitleaks tag=v([\d.]+)", tools.read()).group(1)


def tools_dir():
    common = git_text("rev-parse", "--git-common-dir").strip()
    return os.path.join(os.path.abspath(common), "guard", "gitleaks-" + pinned_gitleaks())


def gitleaks_program():
    suffix = ".exe" if os.name == "nt" else ""
    installed = os.path.join(tools_dir(), "gitleaks" + suffix)
    program = installed if os.path.exists(installed) else shutil.which("gitleaks")
    if not program:
        raise Stop("gitleaks is missing, so nothing was checked. Install it with: scripts/guard.sh install")
    return program


def gitleaks(*args, stdin=None, cwd=None):
    """Its findings as ours. It writes the file, the line and the rule to a report; nothing else of it is printed,
    since its log has the commit's message."""
    with tempfile.TemporaryDirectory() as work:
        report = os.path.join(work, "report.json")
        done = subprocess.run(
            [gitleaks_program(), *args, "--config", os.path.join(ROOT, ".gitleaks.toml"), "--redact", "--no-banner",
             "--ignore-gitleaks-allow", "--log-level", "error", "--exit-code", "3",
             "--report-format", "json", "--report-path", report],
            input=stdin, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
            cwd=cwd or git_text("rev-parse", "--show-toplevel").strip(),
        )
        # It logs a git that failed, and passes.
        if done.returncode not in (0, 3) or done.stderr.strip():
            raise Stop("gitleaks could not run (exit code %d)" % done.returncode)
        with open(report, encoding="utf-8") as found:
            results = json.load(found) or []
    return [Finding(one["RuleID"], one["File"], one["StartLine"], one["Commit"] or None) for one in results]


def gitleaks_on(lines):
    """(index, rule) of what it finds in lines that are not a file or a patch."""
    if not lines:
        return []
    found = gitleaks("stdin", stdin="\n".join(line.text for line in lines).encode("utf-8", "replace"))
    return [(min(max(f.line, 1), len(lines)) - 1, f.rule) for f in found]


def look_at_texts(texts):
    """`texts` is (source, commit, text): messages and descriptions, which are data and nothing else."""
    lines = [Line(line, None, number, commit, source)
             for source, commit, text in texts for number, line in enumerate(text.splitlines(), 1)]
    return look_at_lines(lines) + [Finding(rule, lines[at].source, lines[at].number, lines[at].commit)
                                   for at, rule in gitleaks_on(lines)]


# ---------------------------------------------------------------- What each command looks at

# gitleaks is another program, which need not wait for ours.
AT_ONCE = concurrent.futures.ThreadPoolExecutor(2)


def look_at_commits(*revisions):
    """Every commit by itself: what one adds and the next removes is public all the same."""
    log = ["log", "-m", "--format=" + MARK + "%H", *DIFF]
    leaks = AT_ONCE.submit(gitleaks, "git", "--log-opts=-m %s" % " ".join(revisions), ".")
    findings = look_at(git(*log, "--raw", "-z", *revisions, "--"), git(*log, "-p", "-U0", *revisions, "--"))
    messages = git_text("log", "-z", "--format=%H%n%B", *revisions, "--").split("\0")
    findings += look_at_texts((MESSAGE, m[: m.index("\n")], m[m.index("\n") + 1 :]) for m in messages if "\n" in m)
    return findings + leaks.result()


def look_at_staged():
    diff = ["diff", "--cached", *DIFF]
    leaks = AT_ONCE.submit(gitleaks, "git", "--staged", ".")
    return look_at(git(*diff, "--raw", "-z"), git(*diff, "-p", "-U0")) + leaks.result()


def look_at_tree(commit):
    empty = git("hash-object", "-t", "tree", "--stdin", stdin=b"").decode().strip()
    diff = ["diff", *DIFF, empty, commit]
    findings = look_at(git(*diff, "--raw", "-z"), git(*diff, "-p", "-U0"))
    texts = []
    for _, _, blob, path in changed_files(git(*diff, "--raw", "-z")):
        texts.append((blob, path))
    contents = blobs(blob for blob, _ in texts)
    with tempfile.TemporaryDirectory() as work:
        # Its own rules look at paths, so the files keep theirs.
        for blob, path in texts:
            target = os.path.join(work, path)
            os.makedirs(os.path.dirname(target), exist_ok=True)
            with open(target, "wb") as file:
                file.write(contents[blob])
        found = gitleaks("dir", ".", cwd=work)
    return findings + [f._replace(path=f.path.replace("\\", "/")) for f in found]


# ---------------------------------------------------------------- What a pull request may change

# As release-please names it, with the package at the end.
RELEASE_BRANCH = "release-please--branches--main--components--feedme"
RELEASE_FILES = {"CHANGELOG.md", ".release-please-manifest.json"}
KILOBYTE = 1024
LARGEST, LARGEST_MEDIA = 512 * KILOBYTE, 2048 * KILOBYTE
MEDIA_PLACES = ("docs/images/", "site/", "assets/brand/", "scripts/demo_content/images/")
MERGE_MARKER = re.compile(r"^(?:<{7}|>{7}|\|{7})(?: |$)")


def file_at(commit, path):
    listed = git("ls-tree", "-z", commit, "--", path)
    return git("show", "%s:%s" % (commit, path)).decode("utf-8", "replace") if listed else ""


def look_at_changes(base, head, releasing):
    """What the whole of it changes, from `base`, which is on main, to `head`."""
    diff = ["diff", *DIFF, base, head]
    files = list(changed_files(git(*diff, "--raw", "-z")))
    contents = blobs(blob for _, status, blob, _ in files if status != "D")
    findings = []
    for _, status, blob, path in files:
        if path.startswith("migrations/") and status != "A":
            findings.append(Finding("merged-migration", path, 0, None))
        if path in RELEASE_FILES and not releasing:
            findings.append(Finding("release-file", path, 0, None))
        limit = LARGEST_MEDIA if path.startswith(MEDIA_PLACES) and MEDIA.search(path) else LARGEST
        if status != "D" and len(contents[blob]) > limit:
            findings.append(Finding("file-size", path, 0, None))
    findings += [Finding("merge-marker", line.path, line.number, None)
                 for line in added_lines(git(*diff, "-p", "-U0")) if MERGE_MARKER.match(line.text)]
    if {path for _, _, _, path in files} & {"Cargo.toml", "Cargo.lock"}:
        findings += look_at_cargo(base, head, releasing)
    return findings


def look_at_cargo(base, head, releasing):
    try:
        import tomllib
    except ImportError:  # before Python 3.11, on somebody's machine; CI has it
        print("guard: the version and the lock file are left to CI (they need Python 3.11).")
        return []
    try:
        before, after, lock = (tomllib.loads(file_at(*at)) for at in
                               ((base, "Cargo.toml"), (head, "Cargo.toml"), (head, "Cargo.lock")))
    except tomllib.TOMLDecodeError:
        return [Finding("lock-file", "Cargo.toml", 0, None)]
    package = after.get("package", {})
    findings = []
    if not releasing and before and before["package"].get("version") != package.get("version"):
        findings.append(Finding("release-version", "Cargo.toml", 0, None))
    # Only the names, which is quick: that the versions fit too is `cargo --locked`, in ci.yml.
    wanted = set()
    for table in [after, *after.get("target", {}).values()]:
        for kind in ("dependencies", "dev-dependencies", "build-dependencies"):
            wanted |= {spec.get("package", name) if isinstance(spec, dict) else name for name, spec in table.get(kind, {}).items()}
    locked = next((p for p in lock.get("package", []) if p["name"] == package.get("name") and "source" not in p), {})
    if locked.get("version") != package.get("version") or {d.split(" ")[0] for d in locked.get("dependencies", [])} != wanted:
        findings.append(Finding("lock-file", "Cargo.lock", 0, None))
    return findings


LOCKED = re.compile(r'^\[\[package\]\]\nname = "([\w-]+)"\nversion = "([\w.+-]+)"', re.M)
USES = re.compile(r"^\s*(?:-\s*)?uses:\s*['\"]?([\w./-]+)@", re.M)
FROM = re.compile(r"^(?:FROM|COPY --from=)\s*(?:--platform=\S+\s+)?([\w./-]+[:@][\w.:@-]+)", re.M)


def new_dependencies(base, head):
    """For the summary: what a reviewer should know is new. In words of the lock file, which cannot be markup."""
    def crates(commit):
        found = collections.defaultdict(set)
        for name, version in LOCKED.findall(file_at(commit, "Cargo.lock")):
            found[name].add(version)
        return found

    def others(commit):
        paths = git_text("ls-tree", "-r", "-z", "--name-only", commit, "--", ".github", "Dockerfile").split("\0")
        texts = [file_at(commit, path) for path in paths if path]
        return {name for text in texts for name in USES.findall(text) + FROM.findall(text)}

    before, after = crates(base), crates(head)
    rows = ["New crate: `%s` %s" % (name, ", ".join(sorted(after[name]))) for name in sorted(after.keys() - before.keys())]
    rows += ["Changed crate: `%s` %s → %s" % (name, ", ".join(sorted(before[name])), ", ".join(sorted(after[name])))
             for name in sorted(after.keys() & before.keys()) if after[name] != before[name] and name != "feedme"]
    return rows + ["New action or image: `%s`" % name for name in sorted(others(head) - others(base))]


# ---------------------------------------------------------------- Exceptions, and saying it

def exceptions():
    """`rule | path | line`, the last two regular expressions, under a comment that says why, and until when."""
    try:
        with open(os.path.join(ROOT, EXCEPTIONS), encoding="utf-8") as file:
            lines = file.read().splitlines()
    except FileNotFoundError:
        return []
    today, until, found, above = datetime.date.today().isoformat(), None, [], False
    for number, line in enumerate(lines, 1):
        if line.startswith("#"):
            until = None if not above else until
            above = True
            date = re.search(r"\buntil (\d{4}-\d{2}-\d{2})\b", line)
            until = date.group(1) if date else until
        elif not line.strip():
            until, above = None, False
        else:
            above = False
            parts = [part.strip() for part in line.split(" | ")]
            if len(parts) != 3 or parts[0] not in ADVICE or not until or not parts[1]:
                raise Stop("%s:%d: needs `rule | path | line`, under a comment with why and `until YYYY-MM-DD`" % (EXCEPTIONS, number))
            if until >= today:
                found.append((parts[0], re.compile(parts[1]), re.compile(parts[2])))
    return found


def text_of(finding, cache):
    """The line that a finding is about, for the exceptions."""
    key = (finding.commit, finding.path)
    if key not in cache:
        try:
            cache[key] = git("show", "%s:%s" % (finding.commit or "", finding.path)).decode("utf-8", "replace").splitlines()
        except Stop:
            cache[key] = []
    lines = cache[key]
    return lines[finding.line - 1] if 0 < finding.line <= len(lines) else ""


def without_exceptions(findings, commit=None):
    allowed, cache, left = exceptions(), {}, []
    for finding in dict.fromkeys(findings):
        rules = [(path, line) for rule, path, line in allowed if rule == finding.rule and finding.path and path.search(finding.path)]
        if rules:
            at = finding if finding.commit else finding._replace(commit=commit)
            if any(line.search(text_of(at, cache)) for _, line in rules):
                continue
        left.append(finding)
    return left


# Names of files that gitleaks found something in.
UNPRINTABLE = set()
NAME = "a file's name"


def printable(path):
    """A path, without the folders and the name that break a rule themselves."""
    if path in UNPRINTABLE:
        return NAME
    if not any(rules_of(path, None)):
        return plain(path)
    masked = "/".join("(hidden)" if any(rules_of(part, None)) else part for part in path.split("/"))
    return NAME if any(rules_of(masked, None)) else plain(masked)


def plain(text):
    """A name out of a commit, in a log that takes some lines for commands."""
    return re.sub(r"[^\x20-\x7e]|::|##\[", "?", text)


def report(findings, done, commit=None):
    findings = without_exceptions(findings, commit)
    if not findings:
        print("guard: %s, nothing found." % done)
        return 0
    lines = []
    for f in sorted(set(findings), key=lambda f: (f.path or "", f.line, f.rule, f.commit or "")):
        where = printable(f.path) if f.path else NAME
        where += ":%d" % f.line if f.line else ""
        where += " (commit %s)" % f.commit[:12] if f.commit else ""
        lines.append("%s: %s. %s" % (where, plain(f.rule), ADVICE.get(f.rule, SECRET)))
    print("guard: %d found. What was found is not printed: this may be a public log.\n" % len(lines))
    for line in lines:
        print(("::error::" + line.replace("%", "%25")) if IN_CI else "  " + line)
    leaks = [f for f in findings if f.rule not in OF_CHANGES]
    if leaks:
        print("\nA real secret is revoked first: whoever wanted it may have it already.")
    if any(f.commit for f in leaks):
        print("Then take it out of the commit that added it, since a later commit leaves it in the history:\n"
              "git rebase -i, or git reset --soft origin/main and commit again; then git push --force-with-lease.")
    if any(f.path in ("title", "description") for f in leaks):
        print("Edit the title or the description, and delete the old revision from its list of edits.")
    print("Not what it seems? %s and .gitleaks.toml. docs/operations.md, \"Security checks\"." % EXCEPTIONS)
    return 1


# ---------------------------------------------------------------- Commands

def ci():
    with open(os.environ["GITHUB_EVENT_PATH"], encoding="utf-8") as file:
        event = json.load(file)
    name = os.environ["GITHUB_EVENT_NAME"]
    if name != "pull_request":
        before = event.get("before") or ""
        known = before and not NO_BLOB.match(before) and subprocess.run(
            ["git", "cat-file", "-e", before], stderr=subprocess.DEVNULL).returncode == 0
        return report(look_at_commits(before + "..HEAD" if known else "HEAD"), "every commit of the push")
    # Checked out is the merge that GitHub would make: its first parent is main, and its second the pull request.
    base, head = git_text("rev-parse", "HEAD^1", "HEAD^2").split()
    pull = event["pull_request"]
    releasing = pull["head"]["ref"] == RELEASE_BRANCH and (pull["head"]["repo"] or {}).get("full_name") == event["repository"]["full_name"]
    findings = look_at_commits(base + ".." + head)
    findings += look_at_texts([("title", None, pull["title"]), ("description", None, pull["body"] or "")])
    findings += look_at_changes(base, "HEAD", releasing)
    rows = new_dependencies(base, "HEAD")
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
        summary.write("### Dependencies\n\n" + ("\n".join("- " + row for row in rows) or "Nothing new.") + "\n")
    return report(findings, "every commit, the title and the description", "HEAD")


def pre_push(remote):
    findings, looked = [], False
    remotes = git_text("remote").split()
    for line in sys.stdin.read().splitlines():
        ref, new, target, _ = line.split(" ")
        if NO_BLOB.match(new):
            continue  # deletes a branch
        looked = True
        # What the remote has is public already. A push to an address, and not to a remote, is compared with them all.
        findings += look_at_commits(new, "--not", "--remotes=" + remote if remote in remotes else "--remotes")
        if git_text("cat-file", "-t", new).strip() == "tag":
            findings += look_at_texts([("tag message", None, git_text("cat-file", "tag", new).partition("\n\n")[2])])
        main = (remote if remote in remotes else "origin") + "/main"
        related = subprocess.run(["git", "merge-base", main, new], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        if related.returncode == 0 and target.startswith("refs/heads/"):
            releasing = target == "refs/heads/" + RELEASE_BRANCH
            changes = look_at_changes(related.stdout.decode().strip(), new, releasing)
            findings += without_exceptions(changes, new)
    if not looked:
        return 0
    status = report(findings, "what this push makes public")
    if status:
        print("\nNothing was pushed.")
    return status


HOOKS = ("pre-commit", "pre-push")
# In .git/hooks, and not in core.hooksPath, which may be somebody's already. Other branches may not have the guard.
HOOK = """#!/bin/sh
# Made by feedme's scripts/guard.sh install: runs the hook of the branch that is checked out.
[ -z "$GUARD_PROBE" ] || { echo guard-is-here; exit 0; }
hook=$(git rev-parse --show-toplevel)/.githooks/%s
[ ! -f "$hook" ] || exec "$hook" "$@"
"""


def install():
    folder = os.path.join(os.path.abspath(git_text("rev-parse", "--git-common-dir").strip()), "hooks")
    shell = shutil.which("bash")
    if not shell:
        raise Stop("bash is missing. On Windows, run this in Git Bash.")
    if subprocess.run([shell, "scripts/security-tools.sh", tools_dir().replace("\\", "/"), "gitleaks"], cwd=ROOT).returncode:
        raise Stop("gitleaks could not be downloaded, so nothing was installed.")
    for name in HOOKS:
        path = os.path.join(folder, name)
        if os.path.exists(path):
            with open(path, encoding="utf-8", errors="replace") as file:
                if "scripts/guard.sh install" not in file.read():
                    raise Stop("you have a %s hook of your own, which was left alone. Call .githooks/%s from it; gitleaks "
                               "is installed already." % (name, name))
    os.makedirs(folder, exist_ok=True)
    for name in HOOKS:
        path = os.path.join(folder, name)
        with open(path, "w", encoding="utf-8", newline="\n") as file:
            file.write(HOOK % name)
        os.chmod(path, 0o755)
    for name in HOOKS:
        # Where core.hooksPath is set, git only gets to these if the hooks there call them.
        if not reached(name):
            raise Stop("installed, but git does not run it: core.hooksPath is set, and there is no %s there that calls the "
                       "one of the repository. Call .githooks/%s from it." % (name, name))
    print("guard: installed. Every commit and every push is checked from now on, in all worktrees of this clone.")
    return 0


def reached(name):
    path = subprocess.run(["git", "config", "--type=path", "core.hooksPath"], stdout=subprocess.PIPE).stdout.decode().strip()
    if not path:
        return True
    hook = os.path.join(git_text("rev-parse", "--show-toplevel").strip(), path, name)
    if not os.path.exists(hook):
        return False
    done = subprocess.run([shutil.which("sh") or "sh", hook, "origin", "probe"], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL, env={**os.environ, "GUARD_PROBE": "1"})
    return b"guard-is-here" in done.stdout


def main(args):
    command, rest = (args[0], args[1:]) if args else ("", [])
    if command == "install" and not rest:
        return install()
    if command == "text" and len(rest) == 1:
        text = sys.stdin.buffer.read() if rest[0] == "-" else open(rest[0], "rb").read()
        return report(look_at_texts([("text", None, decoded(text))]), "the text")
    if command == "range" and rest:
        return report(look_at_commits(*rest), "every commit")
    if command == "tree" and len(rest) < 2:
        commit = rest[0] if rest else "HEAD"
        return report(look_at_tree(commit), "every file", commit)
    if command == "staged" and not rest:
        return report(look_at_staged(), "what is staged")
    if command == "pre-push" and rest:
        return pre_push(rest[0])
    if command == "ci" and not rest:
        return ci()
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.exit(main(sys.argv[1:]))
    except Stop as stop:
        print(("::error::" if IN_CI else "") + "guard: %s" % plain(str(stop)), file=sys.stderr)
        sys.exit(2)
