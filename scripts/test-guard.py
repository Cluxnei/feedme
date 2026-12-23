#!/usr/bin/env python3
"""Tests of scripts/guard.py: each rule, the hooks in a clone, and what CI does with a pull request.

    scripts/test-guard.py [name of a test...]

Nothing here is real. What a rule should find is written with ¦ inside, which `made` takes out, so that neither the guard
nor GitHub's push protection finds it in this file.
"""

import concurrent.futures
import json
import os
import secrets
import shutil
import string
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import guard  # noqa: E402

GITLEAKS = os.path.abspath(guard.gitleaks_program())
FILES = ["scripts/guard.py", "scripts/guard.sh", "scripts/security-tools.sh", ".githooks/pre-commit", ".githooks/pre-push",
         ".gitleaks.toml", ".guard-exceptions"]


def made(text):
    return text.replace("¦", "")


def random(length):
    return "".join(secrets.choice(string.ascii_letters + string.digits) for _ in range(length))


FOUND = {
    "public-address": ["server at 45.¦67.89.10", "http://45.¦67.89.10:8080/x", "ip=2a01:¦4f8:1:2::3", "[2606:¦4700::1]:443",
                       "allow 45.¦67.0.0/16;"],
    "private-address": ["10.¦1.2.3", "host 192.¦168.1.20 up", "100.¦101.102.103", "fd12:345¦6:789a::1"],
    "home-directory": ["/ho¦me/zeca/x", "/Use¦rs/zeca", r"C:\Use¦rs\zeca\x", r"C:\\Use¦rs\\zeca", "C:/Use¦rs/zeca",
                       "cd=/ho¦me/zeca", "file:///ho¦me/zeca/x"],
    "email": ["write to zeca@¦gmail.com", "<zeca.silva+x@¦empresa.com.br>", "mailto:zeca@¦empresa.io"],
    "login": ["ro¦ot@box7", "`ubu¦ntu@web-1`"],
    "ssh-host": ["ssh¦ box7", "$ ssh¦ -p 22 zeca@box7", "`ssh¦ box7`", "scp¦ a.txt box7:/srv", "rsync¦ -a x/ box7:y",
                 "Host¦ box7", "  HostName¦ box7.empresa.io", "ssh:¦//zeca@box7"],
    "internal-host": ["http://db.empresa.inter¦nal/", "nas.l¦an", "box7.tail1.ts.n¦et", "x.home.ar¦pa", "other.clux¦nei.dev"],
}
FINE = [
    "listen 127.0.0.1:3000 and 0.0.0.0 and [::1]", "192.0.2.10 198.51.100.7 203.0.113.9 2001:db8::1 3fff::1",
    "10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 100.64.0.0/10", "version 1.2.3.4.5", "path d='M1.5.2.3'", "a::b::c fe::add",
    "/home/ana/x ~/x $HOME/x /home/$USER /home/<you> C:\\Users\\ana", "https://example.com/home/zeca", "GET /users/zeca",
    "ana@example.com git@github.com:x/y.git 1+me@users.noreply.github.com ana@casa.example", "uses: actions/checkout@v7",
    "ubuntu@sha256:0123", "feedme-backup@daily.service", "@media (width > 1px)", "ssh server", "ssh -i key <user>@<server>",
    "deploy@server ssh -p 22 deploy@server.example.com", "over ssh and back", "use ssh, then", "Host: example.com",
    "https://feedme.cluxnei.dev/mcp", "host.docker.internal", "crate::internal::x", "Domain::new(host)", "std::lan",
]


class Lines(unittest.TestCase):
    def test_what_each_rule_finds(self):
        for rule, texts in FOUND.items():
            for text in texts:
                with self.subTest(rule=rule, text=text):
                    self.assertIn(rule, list(guard.rules_of(made(text), "src/x.rs")))

    def test_what_is_fine(self):
        for text in FINE:
            with self.subTest(text=text):
                self.assertEqual([], list(guard.rules_of(text, "src/x.rs")))

    def test_trailers_of_a_commit_message(self):
        person = made("Zeca <zeca@¦empresa.io>")
        for name in ("Signed-off-by", "Co-authored-by", "Co-Authored-By", "Reviewed-by", "Tested-by"):
            line = "%s: %s" % (name, person)
            self.assertEqual([], list(guard.rules_of(line, None, guard.MESSAGE)), name)
            for path, source in ((None, "title"), (None, "description"), ("docs/x.md", None)):
                self.assertEqual(["email"], list(guard.rules_of(line, path, source)), (name, path, source))
        for line in ("Ask " + person, "See Signed-off-by: " + person, "Signed-off-by: %s, and %s" % (person, person)):
            self.assertEqual(["email"], list(guard.rules_of(line, None, guard.MESSAGE)), line)
        # Only the address is let through.
        self.assertIn("login", list(guard.rules_of(made("Signed-off-by: Zeca <ro¦ot@box7>"), None, guard.MESSAGE)))
        # A tool is nobody, wherever it is.
        for line in ("Co-authored-by: Claude <noreply@anthropic.com>", "Signed-off-by: dependabot[bot] <support@github.com>"):
            for path, source in ((None, "description"), ("docs/x.md", None)):
                self.assertEqual([], list(guard.rules_of(line, path, source)), line)

    def test_private_addresses_are_for_tests_and_docs(self):
        line = made("10.¦1.2.3")
        for path in ("tests/x.rs", "docs/x.md", "README.md", "scripts/test-x.sh"):
            self.assertEqual([], list(guard.rules_of(line, path)))
        # A description is neither.
        self.assertEqual(["private-address"], list(guard.rules_of(line, None)))


# As Dependabot writes them, with crates that do not exist.
DEPENDABOT = """build(deps): bump the rust group across 1 directory with 2 updates

Bumps the rust group with 2 updates in the / directory: [made-up](https://github.com/made-up/made-up) and [other](https://github.com/x/other).

| Package | From | To |
| --- | --- | --- |
| [made-up](https://github.com/made-up/made-up) | `1.0.228` | `1.0.229` |
| [other](https://github.com/x/other) | `0.12.3+1.2.3` | `0.13.0-rc.1` |

Updates `made-up` from 1.0.228 to 1.0.229
- [Release notes](https://github.com/made-up/made-up/releases)
- [Changelog](https://github.com/made-up/made-up/blob/main/CHANGELOG.md)
- [Commits](https://github.com/made-up/made-up/compare/v1.0.228...v1.0.229)
"""
NOTES = """
<details>
<summary>Release notes</summary>
<blockquote>
<h2>v1.0.229</h2>
<ul>
<li>Fix <code>a::b</code> over ssh, by <a href="https://github.com/zeca"><code>@zeca</code></a> in
<a href="https://redirect.github.com/made-up/made-up/pull/12">made-up/made-up#12</a></li>
<li><a href="https://github.com/made-up/made-up/commit/0123456789abcdef0123456789abcdef01234567"><code>0123456</code></a> Release</li>
</ul>
</blockquote>
</details>
<br />

[![Dependabot compatibility score](https://dependabot-badges.githubapp.com/badges/compatibility_score?dependency-name=made-up&package-manager=cargo&previous-version=1.0.228&new-version=1.0.229)](https://docs.github.com/en/github/managing-security-vulnerabilities/about-dependabot-security-updates)

- `@dependabot rebase` will rebase this PR
"""
SIGNED = """
---
updated-dependencies:
- dependency-name: made-up
  dependency-version: 1.0.229
  dependency-type: direct:production
  update-type: version-update:semver-patch
  dependency-group: rust
...

Signed-off-by: dependabot[bot] <support@github.com>
"""


def png(*chunks):
    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
    return b"\x89PNG\r\n\x1a\n" + b"".join(chunk(*c) for c in [(b"IHDR", bytes(13)), *chunks, (b"IEND", b"")])


def exif(*tags):
    return b"II*\0" + struct.pack("<IH", 8, len(tags)) + b"".join(struct.pack("<HHII", tag, 4, 1, 1) for tag in tags) + bytes(4)


def jpeg(body, marker=0xE1):
    return b"\xff\xd8\xff" + bytes([marker]) + struct.pack(">H", len(body) + 2) + body + b"\xff\xda\0\2\xff\xd9"


def webp(kind, body):
    chunk = kind + struct.pack("<I", len(body)) + body + bytes(len(body) % 2)
    return b"RIFF" + struct.pack("<I", 4 + len(chunk)) + b"WEBP" + chunk


def atom(kind, body):
    return struct.pack(">I", 8 + len(body)) + kind + body


GPS, CAMERA, UPRIGHT = 0x8825, 0x0110, 0x0112


class Files(unittest.TestCase):
    def rules(self, path, content=b"x\n"):
        return list(guard.rules_of_file(path, content))

    def test_names(self):
        for path in (".env", "deploy/.env.production", "a/prod.env", "id_ed25519", "a/tls.key", "x.pem", ".ssh/config", ".netrc"):
            self.assertEqual(["secret-file"], self.rules(path), path)
        for path in ("feedme.db", "x.db-wal", "a.sqlite3", "dump.sql.gz", "x.bak", "b.tar.gz", "server.log", "x.har"):
            self.assertEqual(["data-file"], self.rules(path), path)
        for path in (".env.example", "deploy/env.example", "src/key.rs", "migrations/0001_x.sql", "docs/log.md", "src/db.rs"):
            self.assertEqual([], self.rules(path), path)

    def test_contents_under_another_name(self):
        self.assertEqual(["data-file"], self.rules("docs/notes.txt", b"SQLite format 3\0" + bytes(90)))
        self.assertEqual(["data-file"], self.rules("docs/a.png", b"PK\3\4" + bytes(90)))
        self.assertEqual(["binary-file"], self.rules("tool", b"\x7fELF" + bytes(90)))
        self.assertEqual(["binary-file"], self.rules("a.pdf", b"%PDF-1.7\n"))

    def test_metadata(self):
        film = atom(b"ftyp", b"isom")
        for name, content in {
            "gps.png": png((b"eXIf", exif(GPS))),
            "comment.png": png((b"tEXt", b"Author\0Zeca")),
            "gps.jpg": jpeg(b"Exif\0\0" + exif(UPRIGHT, GPS)),
            "camera.jpg": jpeg(b"Exif\0\0" + exif(CAMERA)),
            "xmp.jpg": jpeg(b"http://ns.adobe.com/xap/1.0/\0<x/>"),
            "comment.jpg": jpeg(b"by Zeca", 0xFE),
            "gps.webp": webp(b"EXIF", exif(GPS)),
            "xmp.webp": webp(b"XMP ", b"<x/>"),
            "gps.mp4": film + atom(b"moov", atom(b"udta", atom(b"\xa9xyz", b"+0+0/"))),
            "damaged.jpg": jpeg(b"Exif\0\0II*\0\xff\xff"),
        }.items():
            self.assertEqual(["metadata"], self.rules(name, content), name)
        for name, content in {
            "a.png": png((b"tEXt", b"Software\0x")),
            "a.jpg": jpeg(b"Exif\0\0" + exif(UPRIGHT)),
            "a.webp": webp(b"VP8 ", b"abc"),
            # The same bytes in the film, and not in what is said of it.
            "a.mp4": film + atom(b"mdat", b"\xa9xyz") + atom(b"moov", atom(b"mvhd", bytes(8))),
        }.items():
            self.assertEqual([], self.rules(name, content), name)


class Clone(unittest.TestCase):
    """A repository with the guard in it, and a remote to push to."""

    def setUp(self):
        self.work = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.work, ignore_errors=True)
        self.root = os.path.join(self.work, "clone")
        self.environment = {k: v for k, v in os.environ.items() if not k.startswith(("GIT_", "GITHUB_"))}
        self.environment.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1", GIT_AUTHOR_NAME="Ana",
                                GIT_AUTHOR_EMAIL="ana@example.com", GIT_COMMITTER_NAME="Ana", GIT_COMMITTER_EMAIL="ana@example.com")
        subprocess.run(["git", "init", "-q", "--bare", "-b", "main", self.root + ".git"], check=True)
        subprocess.run(["git", "init", "-q", "-b", "main", self.root], check=True)
        for name in FILES:
            os.makedirs(os.path.dirname(os.path.join(self.root, name)), exist_ok=True)
            shutil.copy(os.path.join(HERE, "..", name), os.path.join(self.root, name))
        # As `install` leaves it, without the download.
        program = "gitleaks.exe" if os.name == "nt" else "gitleaks"
        self.tools = os.path.join(self.root, ".git", "guard", "gitleaks-" + guard.pinned_gitleaks())
        os.makedirs(self.tools)
        try:
            os.symlink(GITLEAKS, os.path.join(self.tools, program))
        except OSError:  # Windows, where not everyone may
            shutil.copy(GITLEAKS, os.path.join(self.tools, program))
        self.git("remote", "add", "origin", self.root + ".git")
        self.write("migrations/0001_x.sql", "CREATE TABLE x (y);\n")
        self.write("CHANGELOG.md", "# Changelog\n")
        self.write("Cargo.toml", '[package]\nname = "feedme"\nversion = "1.0.0"\n[dependencies]\naxum = "1"\n')
        self.write("Cargo.lock", self.lock("1.0.0", "axum"))
        self.commit("feat: start")
        self.git("push", "-q", "origin", "main")
        for name in guard.HOOKS:
            self.write(".git/hooks/" + name, guard.HOOK % name)
            os.chmod(os.path.join(self.root, ".git", "hooks", name), 0o755)
        self.git("switch", "-q", "-c", "work")

    def lock(self, version, *crates):
        listed = "".join(' "%s",\n' % c for c in crates)
        text = '[[package]]\nname = "feedme"\nversion = "%s"\ndependencies = [\n%s]\n' % (version, listed)
        return text + "".join('\n[[package]]\nname = "%s"\nversion = "1.2.0"\nsource = "x"\n' % c for c in crates)

    def run_it(self, *command, **more):
        return subprocess.run(command, cwd=self.root, env={**self.environment, **more}, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, encoding="utf-8", errors="replace")

    def git(self, *args):
        done = self.run_it("git", *args)
        self.assertEqual(0, done.returncode, done.stdout)
        return done.stdout.strip()

    def write(self, name, content):
        path = os.path.join(self.root, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as file:
            file.write(content if isinstance(content, bytes) else content.encode())

    def commit(self, message):
        """Past pre-commit, for pre-push and CI to find it."""
        self.git("add", "-A")
        self.git("commit", "-q", "--no-verify", "--allow-empty", "-m", message)

    def refused(self, done, *said, secret=None):
        self.assertEqual(1, done.returncode, done.stdout)
        for text in said:
            self.assertIn(text, done.stdout)
        if secret:
            self.assertNotIn(secret, done.stdout)

    def test_hooks(self):
        secret = "fdm_" + random(43)
        self.write("a.txt", "one\ntoken " + secret + "\n")
        self.git("add", "-A")
        self.refused(self.run_it("git", "commit", "-m", "feat: a"), "a.txt:2: feedme-token", "revoke", secret=secret)
        # Added, then removed: public all the same.
        self.commit("feat: a")
        self.write("a.txt", "one\n")
        self.commit("fix: a")
        done = self.run_it("git", "push", "origin", "work")
        self.refused(done, "a.txt:2 (commit ", "feedme-token", "Nothing was pushed", secret=secret)
        self.assertEqual("", self.git("ls-remote", "origin", "work"))
        # Out of the history, it can go.
        self.git("reset", "-q", "--soft", "origin/main")
        self.git("commit", "-q", "-m", "feat: a")
        self.git("push", "-q", "origin", "work")
        # What the remote has already is not looked at again, and a branch can be deleted.
        self.git("push", "-q", "origin", "work:other")
        self.git("push", "-q", "origin", ":other")

    def test_hooks_without_the_tools(self):
        shutil.rmtree(self.tools)
        self.write("a.txt", "one\n")
        self.git("add", "-A")
        # Nothing in PATH but what the hook itself needs.
        bare = os.path.join(self.work, "bin")
        os.makedirs(bare)
        if os.name != "nt":
            for name in ("git", "sh", "dirname", "python3"):
                os.symlink(shutil.which(name), os.path.join(bare, name))
            done = self.run_it("git", "commit", "-m", "feat: a", PATH=bare)
            self.assertNotEqual(0, done.returncode)
            self.assertIn("scripts/guard.sh install", done.stdout)
            os.remove(os.path.join(bare, "python3"))
            done = self.run_it("git", "commit", "-m", "feat: a", PATH=bare)
            self.assertNotEqual(0, done.returncode)
            self.assertIn("Python 3.9", done.stdout)

    def test_install(self):
        """It says when git would not run the hooks, and leaves the ones that are there."""
        self.write("scripts/security-tools.sh", "# gitleaks/gitleaks tag=v" + guard.pinned_gitleaks() + "\n")  # downloads nothing

        def install():
            done = self.run_it(sys.executable, "scripts/guard.py", "install")
            return done.returncode, done.stdout
        self.assertEqual(0, install()[0])
        self.git("config", "core.hooksPath", "mine")
        self.assertIn("core.hooksPath", install()[1])
        # As a folder of hooks for every repository does it.
        for name in guard.HOOKS:
            self.write("mine/" + name, '#!/bin/sh\nexec "$(git rev-parse --git-common-dir)/hooks/%s" "$@"\n' % name)
        self.assertEqual(0, install()[0])
        self.git("config", "--unset", "core.hooksPath")
        self.write(".git/hooks/pre-push", "#!/bin/sh\n")
        status, said = install()
        self.assertEqual(2, status, said)
        self.assertIn("pre-push hook of your own", said)
        with open(os.path.join(self.root, ".git", "hooks", "pre-push"), encoding="utf-8") as file:
            self.assertEqual("#!/bin/sh\n", file.read())

    def test_secrets_of_feedme(self):
        codes = {"feedme-token": "fdm_" + random(43), "feedme-code": "fdc_" + random(22), "feedme-session": "feedme_session=" + random(43),
                 "feedme-s3-key": "FEEDME_S3_SECRET_ACCESS_KEY=" + random(40)}
        key = made("-----BEGIN PRIV¦ATE KEY-----\n%s\n-----END PRIV¦ATE KEY-----\n") % "\n".join(random(64) for _ in range(6))
        self.write("a.txt", "\n".join(codes.values()) + "\n# gitleaks:allow is not enough: " + codes["feedme-token"] + "\n")
        self.write("b.txt", key)
        self.write("c.txt", "FEEDME_S3_SECRET_ACCESS_KEY=$SECRET fdm_… fdc_…\n")
        self.git("add", "-A")
        done = self.run_it(sys.executable, "scripts/guard.py", "staged")
        self.refused(done, *codes, "a.txt:5: feedme-token", "b.txt:1: private-key")
        self.assertNotIn("c.txt", done.stdout)
        for secret in codes.values():
            self.assertNotIn(secret.split("=")[-1], done.stdout)

    def test_files_git_does_not_show(self):
        self.write(".gitattributes", "*.dat -diff\n")
        token = "fdm_" + random(43)
        self.write("a.dat", made("ro¦ot@box7\n"))
        self.write("changed.dat", "one\n")
        self.commit("feat: a")
        self.write("changed.dat", "one\n" + token + "\n")
        self.write("a.dat", made("two\nro¦ot@box7\n"))
        self.write("b.txt", made("one\nro¦ot@box7\n" + token).encode("utf-16"))
        self.write(made("ro¦ot@box7"), "x\n")
        self.git("add", "-A")
        done = self.run_it(sys.executable, "scripts/guard.py", "staged")
        self.refused(done, "a.dat:2: login", "changed.dat:2: feedme-token", "b.txt:2: login", "b.txt:3: feedme-token",
                     "file-name", secret="box7")
        self.assertNotIn(token, done.stdout)

    def test_a_value_in_a_name_is_not_printed(self):
        address, token = made("45.¦67.89.10"), "fdm_" + random(43)
        self.write("logs/%s.log" % address, "x\n")
        self.write("%s/id_rsa" % address, "x\n")
        self.write("docs/%s.txt" % address, token + "\n" + made("ssh¦ box7\n"))
        self.write("notes/%s.log" % token, "x\n")
        self.write("big-%s.txt" % address, "x" * (600 * 1024))
        self.git("add", "-A")
        staged = self.run_it(sys.executable, "scripts/guard.py", "staged")
        self.commit("feat: a")
        tree = self.run_it(sys.executable, "scripts/guard.py", "tree")
        ci, _ = self.pull_request()
        for done in (staged, tree, ci):
            self.refused(done, "logs/(hidden)", "(hidden)/id_rsa", "docs/(hidden):1", "docs/(hidden):2", "data-file", "secret-file",
                         "feedme-token", "ssh-host", "file-name", secret=address)
            self.assertNotIn(token, done.stdout)
        self.assertIn("(hidden): file-size", ci.stdout)

    def test_gitleaksignore(self):
        self.write(".gitleaksignore", "x\n")
        self.git("add", "-A")
        self.refused(self.run_it(sys.executable, "scripts/guard.py", "staged"), ".gitleaksignore: ignore-file")

    def test_message_of_a_tag(self):
        self.git("tag", "-a", "-m", made("one\n\nfrom zeca@¦empresa.io"), "v9")
        self.refused(self.run_it("git", "push", "origin", "v9"), "tag message:3: email", secret="zeca")
        self.git("tag", "-f", "-a", "-m", "one", "v9")
        self.git("push", "-q", "origin", "v9")

    def test_text_as_powershell_writes_it(self):
        self.write("a.txt", made("one\nssh¦ box7\n").encode("utf-16"))
        self.refused(self.run_it(sys.executable, "scripts/guard.py", "text", "a.txt"), "text:2: ssh-host")

    def test_exceptions(self):
        self.write("a.txt", made("ssh¦ box7\nssh¦ box8\n"))
        self.git("add", "-A")

        def staged(exceptions):
            self.write(".guard-exceptions", exceptions)
            return self.run_it(sys.executable, "scripts/guard.py", "staged")
        rule = "ssh-host | ^a\\.txt$ | box7\n"
        done = staged("# Why. Look again: until 2999-01-01.\n" + rule)
        self.refused(done, "a.txt:2: ssh-host")
        self.assertNotIn("a.txt:1", done.stdout)
        self.refused(staged("# Why. Look again: until 2020-01-01.\n" + rule), "a.txt:1: ssh-host")
        self.assertEqual(2, staged("# Why, and no date.\n" + rule).returncode)
        self.assertEqual(2, staged("# Until 2999-01-01, of another.\n\n" + rule).returncode)

    def pull_request(self, title="feat: a", body="", branch="work", fork=False):
        """What `ci` says when `work` is a pull request; and its summary."""
        self.git("switch", "-q", "--detach", "main")
        self.git("merge", "-q", "--no-ff", "--no-verify", "-m", "Merge", "work")
        event, summary = os.path.join(self.work, "event.json"), os.path.join(self.work, "summary")
        with open(event, "w", encoding="utf-8") as file:
            json.dump({"repository": {"full_name": "a/b"}, "pull_request": {
                "title": title, "body": body, "head": {"ref": branch, "repo": {"full_name": "c/b" if fork else "a/b"}}}}, file)
        done = self.run_it(sys.executable, "scripts/guard.py", "ci", GITHUB_EVENT_NAME="pull_request", GITHUB_EVENT_PATH=event,
                           GITHUB_STEP_SUMMARY=summary, GITHUB_ACTIONS="true")
        self.git("switch", "-q", "work")
        with open(summary, encoding="utf-8") as file:
            return done, file.read()

    def test_ci_reads_every_commit_and_text(self):
        secret = "fdc_" + random(22)
        self.write("a.txt", made("ssh¦ box7\n"))
        self.commit("feat: a\n\n" + made("As zeca@¦empresa.io said"))
        os.remove(os.path.join(self.root, "a.txt"))
        self.commit("fix: a")
        done, _ = self.pull_request(made("fix: 45.¦67.89.10"), "$(touch pwned)\n::warning::x\n" + secret)
        self.refused(done, "::error::a.txt:1 (commit", "commit message:3", "title:1: public-address", "description:3: feedme-code",
                     secret=secret)
        self.assertNotIn("::warning", done.stdout)
        self.assertFalse(os.path.exists(os.path.join(self.root, "pwned")))

    def test_ci_with_nothing_wrong(self):
        self.write("migrations/0002_y.sql", "CREATE TABLE z (y);\n")
        self.write("Cargo.toml", '[package]\nname = "feedme"\nversion = "1.0.0"\n[dependencies]\naxum = "1"\n[dev-dependencies]\nnew-one = "1"\n')
        self.write("Cargo.lock", self.lock("1.0.0", "axum", "new-one"))
        self.commit("feat: a")
        done, summary = self.pull_request(body="fine", fork=True)
        self.assertEqual(0, done.returncode, done.stdout)
        self.assertIn("New crate: `new-one` 1.2.0", summary)

    def test_ci_on_dependabot(self):
        self.write("Cargo.lock", self.lock("1.0.0", "axum").replace("1.2.0", "1.2.1"))
        self.commit(DEPENDABOT + SIGNED + made("Co-authored-by: Zeca <zeca@¦empresa.io>\n"))
        done, summary = self.pull_request(DEPENDABOT.splitlines()[0], DEPENDABOT + NOTES, "dependabot/cargo/rust-0123456789")
        self.assertEqual(0, done.returncode, done.stdout)
        self.assertIn("Changed crate: `axum` 1.2.0 → 1.2.1", summary)

    def test_ci_on_what_may_not_change(self):
        self.write("migrations/0001_x.sql", "CREATE TABLE x (y, z);\n")
        self.write("CHANGELOG.md", "# Changelog\n\nMine\n")
        self.write("Cargo.toml", '[package]\nname = "feedme"\nversion = "1.1.0"\n[dependencies]\naxum = "1"\nother = "1"\n')
        self.write("b.txt", "<" * 7 + " main\na\n" + "=" * 7 + "\nb\n" + ">" * 7 + " work\n")
        self.write("c.txt", "x" * (600 * 1024))
        self.commit("feat: a")
        done, _ = self.pull_request()
        self.refused(done, "migrations/0001_x.sql: merged-migration", "CHANGELOG.md: release-file", "Cargo.toml: release-version",
                     "Cargo.lock: lock-file", "b.txt:1: merge-marker", "b.txt:5: merge-marker", "c.txt: file-size")
        self.refused(self.run_it("git", "push", "origin", "work"), "merged-migration", "Nothing was pushed")

    def test_ci_on_a_release(self):
        self.write("CHANGELOG.md", "# Changelog\n\n1.1.0\n")
        self.write("Cargo.toml", '[package]\nname = "feedme"\nversion = "1.1.0"\n[dependencies]\naxum = "1"\n')
        self.write("Cargo.lock", self.lock("1.1.0", "axum"))
        self.commit("chore: release 1.1.0")
        done, _ = self.pull_request(branch=guard.RELEASE_BRANCH)
        self.assertEqual(0, done.returncode, done.stdout)
        # A fork may give its branch any name.
        done, _ = self.pull_request(branch=guard.RELEASE_BRANCH, fork=True)
        self.refused(done, "release-file", "release-version")

    def test_tree(self):
        self.write("a.txt", "fdc_" + random(22) + "\n" + made("ssh¦ box7\n"))
        self.commit("feat: a")
        self.refused(self.run_it(sys.executable, "scripts/guard.py", "tree"), "  a.txt:1: feedme-code", "  a.txt:2: ssh-host")


def cases(suite):
    for one in suite:
        yield from cases(one) if isinstance(one, unittest.TestSuite) else [one]


def main():
    """At once: each has a clone of its own, and waits for git and gitleaks most of the time."""
    loader, module = unittest.defaultTestLoader, sys.modules[__name__]
    suite = loader.loadTestsFromNames(sys.argv[1:], module) if sys.argv[1:] else loader.loadTestsFromModule(module)
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        results = list(pool.map(lambda case: case.run(), cases(suite)))
    problems = [problem for result in results for problem in result.failures + result.errors]
    for case, trace in problems:
        print("FAILED: %s\n%s" % (case, trace))
    print("%d tests, %d problems" % (len(results), len(problems)))
    return 1 if problems or not results else 0


if __name__ == "__main__":
    sys.exit(main())
