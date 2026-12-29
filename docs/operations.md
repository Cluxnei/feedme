# Operations

## Administering

These work directly on the databases, with or without the server running. Passwords are prompted for, or
read from stdin when it is not a terminal; they are never arguments.

```sh
feedme admin init --username ana --workspace casa          # the first user, an admin, and a workspace
feedme admin create-user --username rui --workspace casa --role viewer
feedme admin reset-password --username rui                 # also signs them out everywhere
feedme admin create-workspace --slug loja --as ana
feedme admin set-member --workspace loja --username rui --role member
feedme admin remove-member --workspace loja --username rui # stops the agents they created there too
feedme admin create-agent --workspace casa --name codex-api --as ana   # prints its token, once
```

`init` and `create-workspace` take `--language`, with any language of the web UI (`--help` lists them), such as `es`
or `pt-BR`, and English by default: the language of the columns that the workspace's boards start with. It cannot be
changed later, but columns can be renamed. The web UI is in the language of whoever reads it, whatever the
workspace's.

In a container, run them with `docker exec -it <container> /feedme admin …` (`-i` alone to pipe a password).

In the web UI, "Agents" shows who is at work, on which cards and since when, and the others with when they were last seen.
There a person who is an admin of the workspace creates agents, and replaces and revokes their tokens: it asks first, saying what stops and which cards that agent is working on. An agent that is an admin of its workspace can manage agents and tokens through the [API](api.md) or the
[command line](cli.md), and members who are not admins through the API.

Whoever creates an agent answers for it: the person named in `--as`, here. It never has more than the role that
person has in the workspace, and stops when they are removed from it: its tokens are revoked and its cards
released, until an admin gives it a new token and answers for it instead
([API](api.md#agents-and-their-people)). When that person becomes a viewer, or the agent does, it lets go of its
cards. Only people make others admins, and this command line: an agent cannot.

Suspending and banning, for people, agents and workspaces that misuse the instance, are in
[Stopping abuse](moderation.md).

## What the database is doing

`/admin/database`, for the instance's admins, and `feedme admin database`, for who is at the server, say what is wrong
first and then the numbers. There is nothing to install. The page reads the server's memory. The command is another
process: it shows the sizes as they are now, and the counts that the server saves every minute, and says how old
those are. The page says when its numbers are from too, for when it stays open. `--json` gives a script all of it.

The counts are kept in memory, and begin again when the server starts. Only the last saved report and one size a day are
in `platform.db`. Statements are shown as the code has them, with `?1` or `:name` where a value goes: what people wrote is
never in the page, the command, the saved report or the log.

What takes the database 200 ms or more (`FEEDME_SLOW_QUERY_MS`) is a warning in the server's log, with the route, MCP
tool, command or job that ran it. The same statement is logged at most once a minute, with how many more there were:

```
WARN slow: SELECT … ms=412 operation="list_cards" file="workspaces/<id>.db" more_since_last_told=3
```

| It says | It means | What to do |
|---|---|---|
| The workspace … does not open | Its file is damaged or gone. Nobody can use it, and the others go on. What needs attention at `/admin/overview` has it too. Damage in the middle of a file may only show in `feedme admin status`, which reads all of each | [Put its file back](#a-workspace-that-does-not-open) |
| The disk will be full in *n* days | At the pace of the last weeks, 30 days or fewer are left. It takes three days of sizes to tell | Give it more room, or [delete what else is there](#backups-and-restoring), such as old backups. Attached files may be what grows: `feedme admin usage` has the size of each workspace |
| The disk is almost full | Less than 500 MB is left. With none, nothing can be saved | The same, today |
| The write-ahead log does not shrink | Changes to a database go to the `-wal` file beside it first, which starts over at about 4 MB, once nobody reads an older state. At 64 MB, something has been reading all along | Look for another program with the file open: a copy being made, a database viewer. If there is none, restart feedme, which empties it |
| Changes wait for each other | One is written at a time. One waited a second or more in the last minutes | See "Time to write", and which operation had the worst: that is what the others waited for. An import is slow only while it lasts |
| A statement became slow | In the last 10 to 20 minutes it took five times its average since the server started, and 20 ms or more | If all did, it is the machine: its disk or processor is busy. If one did, [open an issue](https://github.com/Cluxnei/feedme/issues) with the statement, its numbers and how many cards or pages there are |
| Much of the file is empty | A quarter or more, over 100 MB. It is used again before the file grows | Nothing, unless the disk needs it. With feedme stopped and as much room free as the file has: `sqlite3 <the file> VACUUM`, on `data/platform.db` or the workspace's own |

Of the numbers:

- **Wait to write** is from when a change wants the writer to when it has it. **Time to write** is how long it keeps it.
- **9 in 10 under** is the limit that nine in ten runs stayed below, out of 0.1, 1, 10 and 100 ms and 1 s. A dash means that
  more than one in ten took longer than a second.
- **A statement opened** shows all of it, how many times it took how long, and what the server was doing when it was slowest.
- **Of it, not in the file yet** is what the write-ahead log has that the next checkpoint copies. The row is missing if
  something was being written at that moment.
- **Goes through *n* rows of a table each time** is a statement without an index for what it asks. Harmless on a small table.
- The tables and indexes are sized ten minutes after the server starts and then once a day, which reads the
  whole file: not over 2 GB, where
  `feedme admin database --tables` does it when you choose.

Counting takes about 0.4 µs for each statement: nothing that can be measured in a list of cards, 1% to 2% of a search or
a change, and 4% of the smallest requests, such as reading one card in 0.4 ms. It takes one or two MB of memory, and no
more however long the server runs. `FEEDME_WATCH_DATABASE=false` turns it off, and with it the
daily sizing of the tables, which `feedme admin database --tables` still does.

## How the instance is used

`/admin/overview`, and `feedme admin overview [--since 7d] [--json]`, tell the instance's admins how agents use it: what
needs attention, first; who is active and how far new agents get; tools and commands, how they end and how long they
take, with the clients that call them; and how many cards are done in each workspace. Each number has its change
against the same time before.

**All of it stays in the instance's own `platform.db`. feedme sends nothing about its use to its makers or to anybody
else**: there is no telemetry and no check for updates. `--overview false` ([configuration](configuration.md)) stops the
counting. `admin overview` says so too if it has the same `FEEDME_OVERVIEW` as the server, as it does in the container.

| What is counted | Kept |
|---|---|
| Calls by hour, of each MCP tool with its action, each command of the command line, and each route of the API: how many, how they ended (done, refused or failed, with the error's code), and by which client | 400 days. After 31, a day has one number instead of one for each hour |
| How long they took, in 13 steps from under 1 ms to over 5 s | The same |
| The bytes of MCP's answers, in all and of the largest | The same |
| What each agent was refused, by hour | 30 days |
| The clients and versions that each agent uses | 30 days after it last did |
| When each new agent was created, connected, and first claimed and completed a card | 30 days after it was created; as numbers of the instance, 400 days |
| Cards created, claimed, completed and expired in each workspace, by day, and how long they took from claim to done. Never by whom | 400 days |
| How many workspaces, people and agents were active, by day and in 7 days; the bytes of texts and files | 400 days |

- **Never kept**: arguments, texts, titles, words searched for, names of files, addresses. A tool, a command, a route and
  the reason of a refusal are only ever words out of feedme's own source. The reason has what was missing or wrong
  (`not_found:card`, `invalid:priority`), not what was sent.
- **A client's name and version are what it says**, so anybody can send anything there. They are cut to 40 and 20
  letters, digits, spaces and `._+/-`. An agent can bring 5 new ones a day and the instance 100; the rest are "other".
  Of programs that call the API, only feedme's command line is named.
- **A made-up flood cannot fill the disk**: an hour adds at most 1000 rows of calls, one of times for each tool, command
  and route, and 1000 of refusals, 20 for each agent. What is new past that is not counted.
- An older command line does not say which command it runs, and counts by route. A command counts once however many
  requests it takes, and once more if a later one of them is refused.
- Requests whose token MCP does not accept never get to a tool, and are only in [`usage`](moderation.md#seeing-it).
- Calls are written down every minute. Cards and new agents are counted out of the activity log every ten, so those of
  before the first start with this version are there too: a long history is counted in small steps between the requests,
  and the page says so until it is done. It also says from when each kind of number is.
- A percentage is only shown against 20 or more, and nothing needs attention below 5 failures, 20 refusals of one
  kind, or 20 of one agent in one hour.

## Behind a proxy

- Over https, set `FEEDME_SECURE_COOKIES`. Set `FEEDME_TRUST_PROXY` too, or login throttling sees
  everybody as one address ([configuration](configuration.md)).
- Turn response buffering off for `/w/*/events` and `/api/v1/workspaces/*/events/stream`, which are
  long-lived.
- Offer HTTP/2, which browsers only speak over https. Over HTTP/1.1 they open six connections to a site, and each window
  that is on the screen holds one for its live updates: a seventh side by side with them waits. Tabs in the background
  let go of theirs.
- Do not log addresses under `/upload/`: for 10 minutes, one is as good as a token. The error log counts too.
- feedme gives up on a body slower than 64 KB a second. Buffering request bodies in front of it, as nginx does unless
  told not to, spares slow senders of images in comments that.
- Let bodies of 41 MB in, for the images of a comment: four times `FEEDME_MAX_FILE_MB`, and 1 MB more.
- `/healthz` answers 200 while `platform.db` does, once the workspaces used last were opened
  ([architecture](architecture.md#migrations)). One workspace that does not open does not show there.
- Every answer says `X-Robots-Tag: noindex`, so search engines leave an instance out. Do not add a `robots.txt` that
  keeps them away: they would never read that, and could still list an address they saw linked.

[deploy/nginx/feedme.conf](../deploy/nginx/feedme.conf) does all of this for nginx behind Cloudflare.

## Stopping it

SIGTERM, which is what `docker stop` sends, or Ctrl+C. It takes no new requests, answers those under way, closes the
databases and ends: in a second or two, however many workspaces there are. A request that takes longer than 10 seconds
is cut off, such as a large file on a slow line, and all of it ends within 12. Leave it 15 before a kill, as
`stop_grace_period` in [compose.yaml](../deploy/compose.yaml) does: `docker stop` alone waits 10 (`-t 15`).

Nothing that was answered is lost, by a kill either: it is in SQLite's log, and the next start reads it. So a `-wal` beside a database
of a server that is stopped has changes in it. Copy it along, and never delete it.

## On Windows

`feedme serve` runs there too, and is tested there, on x86_64 and ARM64 ([installing](cli.md#setting-up)):

- Ctrl+C, Ctrl+Break and closing its window stop it in order. If Windows ends it before it is done, or somebody does by
  force, what was saved stays saved: every change is in SQLite's log before it is answered.
- It is not a Windows service: it lasts as long as its window or the session it runs in. To have it always on, use the
  image on a server, or a task in Task Scheduler that starts it, which stops it by force.
- Only the user who runs it can read the databases, on NTFS or ReFS. `feedme admin` has to run as that same user.
  One that was copied there has the permissions of its folder instead.
- The deploy below is for Linux.

## Upgrades

A new version applies its migrations when it starts. They only go forward, so back up first; the deploy
below does. Run one server per data directory: throttling and live updates live in its memory.

The data is `platform.db` and a file for each workspace in `workspaces/`, in one directory: that of `FEEDME_DB`, `/data` in
the image ([what is in which](architecture.md#where-the-data-is)).

### Backing up by hand

Without the deploy below, back up the databases first and then the directory `files` beside them:

```sh
feedme admin backup --to /backups/2027-01-31     # a new directory, while the server runs
cp -r data/files /backups/2027-01-31/            # not needed with files in S3
```

Never copy the databases while the server runs: a change may still be in the `-wal` beside a file. `backup` takes each
as it is at one moment, `platform.db` first, and checks it. One workspace whose file is damaged does not stop the
others: the command names it and exits with 1. So does one that finds no feedme in the folder of `--db` or `FEEDME_DB`, which
is `data/` where it is run: only `admin init` and `admin restore` make something where there is nothing. If `cp` says that a file in `files` is not there any more, it was an upload on
its way, and the backup is whole.

To go back to it, stop the server, and:

```sh
feedme admin restore --from /backups/2027-01-31
cp -rn /backups/2027-01-31/files data/
```

`restore` checks the whole backup first, and that nobody has the data open. What was there goes to `data/replaced`. If it is
killed, run it again: no server starts on half a backup. It takes a database of 1.x too. Everything written since the backup
is only in `replaced` then, and what was revoked since is valid again: check members, agents and tokens. Delete
`data/replaced` when you are sure.

To look into a database with `sqlite3`, open the workspace's own. Its name is its id:

```sh
sqlite3 -readonly data/platform.db "SELECT id, slug, name FROM workspaces"
sqlite3 -readonly data/workspaces/<id>.db "SELECT key, title FROM cards LIMIT 10"
```

### To the version with projects

The version after 2.2.0 lets a workspace have several [projects](api.md#projects). **There is nothing to do**: what a workspace has becomes
its first project, with the same keys, addresses and history, and everything goes on as before until somebody creates a second one.
From then on, old addresses of its board and its wiki lead to where those are now.
The change itself takes a moment, however large a file is. Before it, each file is copied to `data/undo/<version>/`, which takes as
long and as much room as copying it.

2.2.0 does not open the files afterwards. To go back to it, stop the server and put back what it left, or a backup. What was written since
is lost:

```sh
cp data/undo/<version>/workspaces/*.db data/workspaces/     # and delete each -wal and -shm beside them
```

`data/undo/<version>/` can be deleted when you are sure.

### From 1.x to 2

2.0.0 keeps each workspace in a file of its own, where 1.x had one database for everything. The first start converts it:
there is nothing to run and nothing changes for people and agents, whose addresses, sessions, tokens and ids stay.

1. **Try it on a backup**, some day before. 1.x has no command that makes one, but `sqlite3` does, while 1.x runs. The check is
   done by the binary of 2.x, which makes the whole conversion beside the copy, compares every row, prints how many
   there are, and deletes what it made:

   ```sh
   sqlite3 data/feedme.db ".backup backup.db"     # never cp: a change may still be in the -wal beside it
   feedme admin split check backup.db
   ```

   With `feedme-ctl`, `bin/feedme-ctl backup` of 1.x makes one in `backups/`: `gunzip -c backups/daily-….db.gz > backup.db`.
2. **See that there is room**: three times the size of `feedme.db` free where it is. Otherwise 2.0.0 does not start, and says
   how much it wants.
3. **Stop 1.x and start 2.0.0.** It does not convert a database that something else has open. A large one takes a while,
   some seconds for each 100 MB, and the server listens only afterwards. It also makes the new search index of all texts.
4. **Look**: `feedme admin status` opens every workspace.

`feedme.db` is then `feedme.v1.db`, as 1.x left it, and a text file has its name. If the conversion is refused or killed, nothing has
changed: 1.x still starts, and 2.0.0 starts over. What it says:

| | |
|---|---|
| *is open in another process* | A server of 1.x still runs, or a `sqlite3` |
| *it does not know the table …* | Somebody added it, or it is from a later 1.x than this 2.x knows. Move your own table elsewhere, or take a later 2.x |
| *is there, and feedme did not make it* | A folder of yours has a name that feedme needs beside the database: move it, or give `feedme.db` a folder of its own |
| *needs … MB free* | On the volume of the database |
| *the rows of … are not the same* | It was going to lose something, and stopped. Please [report it](https://github.com/Cluxnei/feedme/issues) |

**The way back** to 1.x keeps what was written since. It is to 1.2.0, the last one, whichever 1.x was there before. Stop the
server, then:

```sh
feedme admin split undo          # with 2.x, and then start 1.2.0
```

It writes one database of 1.x as `feedme.db`, compares every row again, and moves what 2.x had to `undone/`. If it is cut short, run it
again. It refuses if a workspace's file does not open, if a server runs, or if a workspace has more than one project or any canvas, which 1.x has no place for.
The name and the slug of an only project are lost, if it has others than its workspace. Agents that follow a workspace's events are sent
the ones since the conversion once more, because 1.x numbers them again. Going back only to what 1.x had, without what was
written since, is putting `feedme.v1.db` back under its name, with `platform.db` and `workspaces/` moved away.

**With `feedme-ctl`** ([below](#deploying-to-a-server)), install the `bin/` of 2.0.0 first: the one of 1.x copies one database only.
A 2.0.0 that does not come up is rolled back by itself, with the database from before. The conversion
has to fit in `FEEDME_HEALTH_TIMEOUT` (60 seconds): that is plenty for a few workspaces, and with many hundreds set it higher in `.env` for this
deploy. To go back later, in `~/apps/feedme`:

```sh
docker compose stop feedme
docker compose run --rm feedme admin split undo
bin/feedme-ctl deploy --allow-downgrade 1.2.0 <image>@sha256:<digest>
```

**When you are sure**, `feedme admin split forget` deletes `feedme.v1.db` and `split.tmp`, a copy that the conversion worked on.
After having gone back and converted again, there is more: a `feedme.v1-2.db` for each time, and the folders `undone`, `undone-2`…,
which have what 2.x had. It says what it deletes, with the sizes, and asks. Until then they take twice the size of the old
database, or more. What only has such a name, and nothing shows that feedme made it, such as a copy of your own, is named
and stays.

### A workspace that does not open

Its people see that it is not available, its agents get `503 workspace_unavailable`, and everyone else goes on.
`feedme admin status` says which it is and why, and lists changes that wait for a file: what was decided about members,
agents or tokens holds already, and only its event, or cards to be released, are late.

- **It is damaged, or gone**: put its file from a backup in its place, `workspaces/<id>.db`, with the server stopped, and delete
  the `-wal` and `-shm` beside it. Who is in the workspace, and which tokens work, is as it is today: that is in `platform.db`.
  While a file is gone, `feedme-ctl` makes no backup and deploys nothing: a copy without it would pass for a whole one. One that is
  damaged is copied as it is.
- **It is from a later version**: the server is older than one that ran before.
- **Another process keeps writing to it**: end it. What waits is done by itself.

## Releasing

Merging the release pull request is the release. [release-please](https://github.com/googleapis/release-please)
keeps it open, through [release-please.yml](../.github/workflows/release-please.yml), and only the maintainer can
approve it ([below](#who-can-release)).

1. Each pull request says in its description what changes for people who use feedme
   ([how](../CONTRIBUTING.md#what-goes-in-the-changelog)). As they are merged, `chore(main): release 1.2.3` collects
   those entries in [CHANGELOG.md](../CHANGELOG.md) and sets the version in `Cargo.toml` and `Cargo.lock`. An entry
   of type `feat` makes it a minor version, `fix` a patch, and a breaking change a major one.
2. Read its changelog. To change an entry, edit the description of the pull request it came from, merged or not, and
   run *Release please* by hand (*Actions → Release please → Run workflow*). An edit in the release's own branch is
   lost at the next merge.
3. Its dry run should have a green `macos` and `windows`: if GitHub had no runner for one, *Re-run failed jobs* until it
   has, because the release itself does not wait.
4. Merge it. That tags the commit, and the tag starts release.yml.
5. Once the release is out, a pull request that makes the READMEs name it opens by itself. What else they say about
   the new version goes in that one. **Until then they stay on the version before**: they are read on `main`, and
   their quickstart must name an image that exists. By hand, it is `scripts/set-readme-version.sh 1.2.3`.
6. Record what it makes and answers, for the tests of upgrades: its checksum goes in `scripts/record-release.py`, and
   what `scripts/record-release.py v2.3.4` writes in `tests/released/v2.3.4/` is committed: `platform.db.gz`,
   `workspaces/<id>.db.gz` and `journal.json.gz` (a release of 1.x has `feedme.db.gz` in place of the first two). The
   guard cannot read compressed files: look inside with `scripts/record-release.py v2.3.4 --show > it &&
   scripts/guard.sh text it`, which may only find tokens, one-time codes and
   the ids of tokens, and then add the version to the line of `.guard-exceptions`
   that names them. `tests/released/breaking.txt` starts again, empty. The next release's checks fail without it.

The [MCP Registry](https://registry.modelcontextprotocol.io) is told by hand, once a release's image is out: run
[*MCP Registry*](../.github/workflows/mcp-registry.yml) with its version (`gh workflow run mcp-registry.yml -f
version=1.2.3`). It publishes [server.json](../server.json) with that version in it, and needs no account or secret:
the registry trusts this repository's workflows with the name `io.github.Cluxnei/feedme`. A published version cannot be
changed or used again. Images before 1.1.0 lack the label that the registry asks for.

For a version of your choice, or a pre-release, the changelog block of a pull request has the line
`Release-As: 1.3.0-rc.1` below an entry; alone, release-please ignores it. After a pre-release, say the next version
the same way: release-please would count on from it.

[release.yml](../.github/workflows/release.yml) runs CI's checks, builds static binaries for Linux and
binaries for macOS and Windows, on x86_64 and aarch64 each, and publishes a GitHub Release with them, their
`SHA256SUMS`, `install.sh` and `install.ps1`, the public pages of `site/` as `feedme-site.tar.gz`, and the
image `ghcr.io/cluxnei/feedme:1.2.3`, which is also `1.2`, `1` and `latest`. It refuses a tag that is not on
`main` or not the version in `Cargo.toml`. A version with a suffix (`1.2.3-rc.1`) is a pre-release: it moves
none of those three, and is never deployed by itself. They, and the latest release that the install scripts
install, only move forward: a release of an older line leaves them.

A pull request that touches how releases are built runs all of it except publishing.

What is published is built from nothing: no job of release.yml reads a cache. CI does, for the dependencies of its
tests and of the image it tests on a pull request, which is hardly optimised. Only `main` writes those caches, and on
`main` and in a release CI tests the image as it is released.

### Who built it

Archives and image carry a provenance attestation, which says which workflow run built them from which commit. Ask for
release.yml and the tag: with `--repo` alone, any workflow of this repository passes.

```sh
built_by=(--repo Cluxnei/feedme --signer-workflow Cluxnei/feedme/.github/workflows/release.yml
    --source-ref refs/tags/v1.2.3)
gh attestation verify feedme-x86_64-unknown-linux-musl.tar.gz "${built_by[@]}"
gh attestation verify oci://ghcr.io/cluxnei/feedme:1.2.3 "${built_by[@]}"
```

### When a release fails

*Re-run failed jobs*, on the run's page, up to 30 days later. It keeps the binaries it had and finishes what is
missing: a version of the image, or a release, that is already published is compared and left as it is. *Re-run all
jobs* builds again, and is refused if that made other binaries than the published ones.

The macOS binaries are built on Linux ([build-macos.sh](../scripts/build-macos.sh)) and then tried on a Mac. If
they fail there, nothing is published. If GitHub has no Mac to give, which it says after 15 minutes, everything is
published anyway, the release notes say that those two were not tried, and the run ends as failed. *Re-run failed
jobs* then tries them again. If they turn out to be broken, release a fixed version; until then `install.sh` tells
people on a Mac, and leaves what they had. A run that ended as failed does not start a deploy by itself
(`DEPLOY_AFTER_RELEASE`): start it by hand.

The Windows binaries are the same: built on Linux ([build-windows.sh](../scripts/build-windows.sh)), then tried on
Windows, x86_64 and ARM64, with `install.ps1` and, on x86_64, the tests. A failure publishes nothing; a missing runner is
said in the notes. They link to MinGW-w64's libraries, and what CI tests on every pull request to Microsoft's: only
the release's own job tries the very files that people get. They are not signed ([what that means](cli.md#on-windows)).

If *Release please* failed, run it by hand: it looks at how things are and does what is missing. A version that was
merged and has no tag gets it, on the commit that brought it. While that has not worked, no new release pull request
opens.

### Who can release

A release needs a tag `v*`, and only two can make one: the maintainer, and a GitHub App whose key is in the `release`
environment. Only `main` can use that environment, and [CODEOWNERS](../.github/CODEOWNERS) asks for the maintainer's
approval for the workflows, for the version and for everything else that makes a release. Once the maintainer has
approved a release pull request, a collaborator can press the button; a push after the approval cancels it.

| Setting | Value |
|---|---|
| The app | *Contents* and *Pull requests*: read and write. Nothing else, no webhook, installed on this repository only |
| Environment `release` | Deployment branches: `main` only. Secret `RELEASE_APP_PRIVATE_KEY`, the app's key |
| Repository variable | `RELEASE_APP_CLIENT_ID`, which is no secret. While it is empty, *Release please* makes nothing, and says so |
| Ruleset on creating tags | Every tag, not only `v*`. May bypass it: the admin and the app |
| Ruleset on moving and deleting tags | Every tag. May bypass it: the admin |
| Ruleset on `main` | A pull request, one approval, code owners, the checks `check`, `image`, `scripts`, `title` and `leaks`. *Dismiss stale pull request approvals when new commits are pushed* and *Require approval of the most recent reviewable push*: without them, a collaborator could change a release pull request after its approval |
| Squash merges | Title: the pull request's. Message: blank |
| Labels | `autorelease: pending` and `autorelease: tagged` exist |
| *Allow GitHub Actions to create and approve pull requests* | Off |
| Immutable releases | On |

To set the app up, [register it](https://github.com/settings/apps/new?name=feedme-releases&url=https://github.com/Cluxnei/feedme&public=false&webhook_active=false&contents=write&pull_requests=write)
as the repository's owner, generate a private key at the end of its page, and install it on this repository only.
Then, with the file that was downloaded, which is deleted afterwards:

```sh
gh secret set RELEASE_APP_PRIVATE_KEY --repo Cluxnei/feedme --env release < feedme-releases.*.private-key.pem
gh variable set RELEASE_APP_CLIENT_ID --repo Cluxnei/feedme --body "<the client id on its page>"
```

Let the app through the ruleset on creating tags, and run *Release please* by hand.

Why an app: what a workflow does with its own `GITHUB_TOKEN` starts no other workflow, so its tag would not start
release.yml and its pull request would wait for somebody to approve its checks. Letting GitHub Actions through the
ruleset would let through the workflows of every branch. A deploy key can push the tag but not open a pull request,
which leaves that to `GITHUB_TOKEN` and to the setting that also lets any workflow approve. A personal token can do
all that its owner can.

### What a collaborator can still do

A repository that belongs to a person has one kind of collaborator, and it can write. Somebody with write access can
push a branch with a workflow in it, which runs before anyone reviews it and can ask for any permission of
`GITHUB_TOKEN`, whatever the default is. So trust a collaborator with this:

| They can | What closes it |
|---|---|
| Push an image to `ghcr.io/cluxnei/feedme`, or move `latest` | Nothing, while release.yml publishes with `GITHUB_TOKEN`. An image that release.yml did not build from a tag fails [the check](#who-built-it), which a deploy always makes |
| Edit a GitHub Release's text, or which one is the latest | Nothing. Immutable releases protect its files and its tag, for releases made after it was turned on |
| Make a release of their own, which `install.sh` could then take for the latest | The ruleset on creating tags, when it covers every tag |
| Approve their own pull request as `github-actions` | *Allow GitHub Actions to create and approve pull requests*, off. Files with a code owner need the maintainer either way |
| Merge ordinary source with another collaborator's approval | Nothing: that is what they are for. It ships only in a release that the maintainer approves, so read what is in it |
| Edit the description of any pull request, and so a changelog entry | The maintainer reads the changelog in the release pull request |

They cannot read the secrets of an environment closed to `main`; a secret of the repository, outside an environment,
they can, so there should be none. What closes all of it is not giving write access: a pull request from a fork
runs with a token that can only read. An organization can also give a person the *Triage* role, for issues and
reviews that do not count as approvals.

## Security checks

[security.yml](../.github/workflows/security.yml) runs every day, by hand, and on a pull request that changes
dependencies, the Dockerfile, `deploy/` or a workflow. It checks the crates (advisories, licences that let feedme stay
MIT, crates.io only) of `main` and of the last release; the published image and the ones the Dockerfile and `deploy/`
use (high or critical, with a fix); the whole history for secrets; and the workflows. A red run says in its summary
what to do.

[guard.yml](../.github/workflows/guard.yml) runs on every pull request, on every edit of its title or description, and on
every push to `main`. Its job `leaks` is a required check, so no path filter may ever skip it. It reads every commit of the
pull request by itself, since something added and then removed is public all the same, and the commit messages, the title
and the description. It refuses:

| | |
|---|---|
| Secrets | What gitleaks knows, and feedme's own tokens, codes, sessions and S3 keys: `.gitleaks.toml` |
| Internal data | Public addresses, private ones outside tests and docs, names of machines, `user@host`, home directories, e-mail addresses outside example domains, except in a trailer of a commit message (`Signed-off-by:`, `Co-authored-by:`) |
| Files | Keys, `.env`, databases, dumps, backups, logs, archives, other binaries; images and videos that say where, by whom or with what they were made |
| Changes | A merged migration edited or deleted; the changelog, the manifest or the version outside the release pull request; a file over 512 KB (2 MB for images where they belong); conflict markers; a `Cargo.lock` without a dependency of `Cargo.toml` |

Its summary lists the dependencies, actions and images that are new. All but the secrets is in
[guard.py](../scripts/guard.py), and [test-guard.py](../scripts/test-guard.py) tests it, on Linux, macOS and Windows.
`scripts/guard.sh install` runs the same before every commit and every push ([CONTRIBUTING.md](../CONTRIBUTING.md#set-up)).
The log is public: a finding has the file, the line and the rule, never what was found.

When it finds something:

1. If it is a real secret, revoke it first. It is known from the moment it was pushed.
2. Take it out of the commit that added it, not in a later one, and push with `--force-with-lease`. GitHub still serves
   the old commit to whoever has its id, and keeps the old revisions of a description until they are deleted.
3. If it is something else that has to be there, add an exception to `.guard-exceptions`, or to `.gitleaks.toml` for a rule
   of gitleaks: one file, one line, and a reason that does not tell what the thing is, if it is internal.

The rules are generic on purpose. Never write in them, nor in an exception, the address or the name to protect, or its
hash: there are few enough addresses to try them all. A pull request can change the guard that checks it, so its files
belong to the maintainer in [CODEOWNERS](../.github/CODEOWNERS). After changing a rule, `scripts/guard.sh range --all`
looks at the whole history again.

An exception says why and `until YYYY-MM-DD`, and the run fails after that day: `deny.toml`, `.grype.yaml`,
`.gitleaks.toml`, `.guard-exceptions`, `.github/zizmor.yml`. In `.guard-exceptions` it also stops counting. The scanners' versions and checksums are in
[security-tools.sh](../scripts/security-tools.sh), and nothing updates them by itself. GitHub stops a schedule after 60
days without activity in the repository, and says so by email to whoever last changed it.

A vulnerability in feedme itself is reported as [SECURITY.md](../SECURITY.md) says, never in a public issue or pull
request.

## Deploying to a server

For a host shared with other sites, with Docker, Compose, nginx, certbot and Cloudflare already there.
Everything of feedme's is in `~/apps/feedme`, one nginx site and two systemd units. Nothing below restarts a
service or touches another site.

[deploy.yml](../.github/workflows/deploy.yml) checks that the release workflow built the image, then asks the
server for it over SSH. The key it uses can do one thing: `feedme-ctl ssh`, which accepts
`deploy <version> ghcr.io/cluxnei/feedme@sha256:<digest>` and `site <version> sha256:<digest>`
([The site](#the-site)), and refuses versions older than the one there. For a deploy, on
the server, [feedme-ctl](../deploy/bin/feedme-ctl):

1. pulls the image and checks that it is the version asked for;
2. backs up the database while feedme runs, and checks the copy;
3. stops feedme, takes a second copy so that nothing written since is lost, and starts the new version;
4. waits for `/healthz`. If it does not come: starts the previous version again, with the copy from step 3
   if migrations ran;
5. removes feedme's own images, except this one and the previous one.

A deploy that is cut short, by a reboot say, is finished by the next one if its version answers; if not, see
[An interrupted deploy](#an-interrupted-deploy).

feedme is down from step 3 until the new version answers, normally a few seconds.

### First-time set-up

Do these in order. On the server, use the login user that is in the `docker` group. Set these first, in every
shell you use there:

```sh
DOMAIN=feedme.example.com     # yours
VERSION=1.2.3                 # the release to start with
```

**1. DNS record** (Cloudflare dashboard). An `A` record for the domain with the server's address, proxied.
The zone's SSL/TLS mode should already be *Full (strict)* for the other sites; do not change it for this one.
*Undo:* delete the record.

**2. Make the image public** (GitHub, once; done for `ghcr.io/cluxnei/feedme`). A new package on ghcr.io is
private, and the server pulls without a login: *Packages → feedme → Package settings → Change visibility → Public*.
*Undo:* a public package cannot be made private again; it can be deleted.

**3. Files.** Creates `~/apps/feedme` and nothing else. Use the release's tag, not `main`.

```sh
curl -fsS -o /dev/null http://127.0.0.1:8950/; [ $? = 7 ] && echo "port 8950 is free"
git clone -c advice.detachedHead=false --depth 1 --branch "v$VERSION" https://github.com/Cluxnei/feedme ~/feedme-source
mkdir -p ~/apps/feedme && chmod 700 ~/apps/feedme
cp -r ~/feedme-source/deploy/bin ~/feedme-source/deploy/compose.yaml ~/apps/feedme/
cp -n ~/feedme-source/deploy/env.example ~/apps/feedme/.env
```

If the port is taken, change `FEEDME_PORT` in `~/apps/feedme/.env`, and every `proxy_pass` line in step 7.
*Undo:* `rm -r ~/feedme-source ~/apps/feedme`, before step 4. After it, that also deletes the backups.

**4. Start feedme.** Pulls the image and a small Python one (for SQLite), and creates the container, its
network and the volume `feedme_data`. Only 127.0.0.1 can reach it. The digest is in the release's notes.

```sh
~/apps/feedme/bin/feedme-ctl deploy "$VERSION" ghcr.io/cluxnei/feedme@sha256:…
~/apps/feedme/bin/feedme-ctl status
```

*Undo*, also after a first deploy that failed: `cd ~/apps/feedme && docker compose down`. Adding `--volumes` deletes the database too.

**5. First user and workspace.** Writes them to the database. It prompts for the password.

```sh
cd ~/apps/feedme && docker compose exec feedme /feedme admin init --username ana --workspace casa
```

*Undo:* step 4's, with `--volumes`, then step 4 again.

**6. nginx, port 80 only, and the certificate.** Adds one site that answers only for this domain. The part for
443 waits, since nginx refuses a certificate that does not exist.

```sh
grep -E 'real_ip_header|set_real_ip_from' /etc/nginx/snippets/cloudflare-realip.conf
sed "/^# https:/,\$d; s/FEEDME_DOMAIN/$DOMAIN/g" ~/feedme-source/deploy/nginx/feedme.conf |
    sudo tee /etc/nginx/sites-available/feedme >/dev/null
sudo ln -s ../sites-available/feedme /etc/nginx/sites-enabled/feedme
sudo nginx -t && sudo systemctl reload nginx
```

The first command has to show `real_ip_header CF-Connecting-IP` and Cloudflare's ranges: login throttling
depends on them. If `nginx -t` fails, nothing was reloaded: undo, and look at what it says.
*Undo:* `sudo rm /etc/nginx/sites-enabled/feedme /etc/nginx/sites-available/feedme && sudo nginx -t && sudo systemctl reload nginx`.

```sh
sudo certbot certonly --webroot -w /var/www/certbot -d "$DOMAIN" \
    --deploy-hook 'nginx -t && systemctl reload nginx'
```

This creates `/etc/letsencrypt/live/$DOMAIN`, which certbot's own timer renews. If it fails with a 5xx,
Cloudflare is probably sending port 80 to https ("Always Use HTTPS"): make an exception for
`/.well-known/acme-challenge/*` on this host name.
*Undo:* `sudo certbot delete --cert-name "$DOMAIN"`, after undoing step 7.

**7. nginx, whole.** Replaces that file with the complete one. feedme is public from here on. The file also serves
the project's own site, if you install one ([The site](#the-site)); without it, every address is feedme's.

```sh
sed "s/FEEDME_DOMAIN/$DOMAIN/g" ~/feedme-source/deploy/nginx/feedme.conf |
    sudo tee /etc/nginx/sites-available/feedme >/dev/null
sudo nginx -t && sudo systemctl reload nginx
curl -fsS "https://$DOMAIN/healthz"
```

*Undo:* the first undo of step 6.

**8. Daily backup.** Installs a timer that runs `feedme-ctl backup` as you, around 04:15.

```sh
sudo cp ~/feedme-source/deploy/systemd/feedme-backup@.* /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now "feedme-backup@$USER.timer"
sudo systemctl start "feedme-backup@$USER.service" && ls -l ~/apps/feedme/backups
```

*Undo:* `sudo systemctl disable --now "feedme-backup@$USER.timer" && sudo rm /etc/systemd/system/feedme-backup@.* && sudo systemctl daemon-reload`.

**9. The deploy key.** On your own computer, make a key for this and nothing else:

```sh
ssh-keygen -t ed25519 -N '' -C feedme-deploy -f feedme-deploy
```

On the server, add its public half as **one line** that limits it. Keep the session you are in open until you have
logged in from another one.

```sh
cp ~/.ssh/authorized_keys ~/.ssh/authorized_keys.before-feedme
[ -z "$(tail -c 1 ~/.ssh/authorized_keys)" ] || echo >>~/.ssh/authorized_keys
echo "restrict,command=\"$HOME/apps/feedme/bin/feedme-ctl ssh\" ssh-ed25519 AAAA… feedme-deploy" >>~/.ssh/authorized_keys
```

From your computer, `ssh -i feedme-deploy -o IdentitiesOnly=yes <user>@<server> id` must answer
`feedme: refused: this key can only deploy a release`. *Undo:* delete that line.

**10. GitHub** (*Settings → Environments → New environment*, `production`). Under *Deployment branches and
tags* choose *Selected*, and add only `main`: otherwise any branch could change the workflow and use the
secrets. Add yourself as a required reviewer if each deploy should wait for you. Then its secrets. They are
not variables, because this repository's logs are public and only secrets are masked:

| Secret | |
|---|---|
| `DEPLOY_HOST` | The server's own address. Not the domain, which is Cloudflare |
| `DEPLOY_USER` | The user of step 9 |
| `DEPLOY_PORT` | Only if SSH is not on 22 |
| `DEPLOY_SSH_KEY` | The whole private file `feedme-deploy`; then delete it from your computer |
| `DEPLOY_HOST_KEY` | On the server: `cut -d ' ' -f 1,2 /etc/ssh/ssh_host_ed25519_key.pub`. Read it there, over a session you trust, not with `ssh-keyscan` |

To install the site with each deploy too, once it is set up, its variable `DEPLOY_SITE` is `true`.
And its variable `FEEDME_URL`, like `https://feedme.example.com`, for the link and a last check.
To deploy each release by itself, also set the **repository** variable `DEPLOY_AFTER_RELEASE` to `true`
(*Settings → Secrets and variables → Actions → Variables*). *Undo:* delete the environment.

**11. Try it.** *Actions → Deploy → Run workflow*, on `main`, with the version that is running. It must end with
`feedme: already running`, having changed nothing. Then `rm -rf ~/feedme-source` on the server.

### Day to day

- **Deploy**: *Actions → Deploy → Run workflow*. The log shows each step; the rest of the output stays in
  `~/apps/feedme/logs`, because it may name people.
- **Administer**: `cd ~/apps/feedme && docker compose exec feedme /feedme admin …`.
- **Settings**: edit `~/apps/feedme/.env`, then `cd ~/apps/feedme && docker compose up -d`.
- **Go back a version** that is healthy but wrong: the key cannot, a person can, with
  `~/apps/feedme/bin/feedme-ctl deploy --allow-downgrade <version> <image>@sha256:<digest>`. If the newer version
  had migrated the database, then restore the `deploy-…` backup that was made when it was deployed. What was
  written since is then only in the `replaced-…` backup.
- **Change `feedme-ctl`, the Compose file or nginx's**: a deploy never does, so that the key cannot. Copy them
  from the release's tag as in steps 3 and 7.
- **The key leaked**: delete its line from `authorized_keys`, and do step 9 and its secret again.

### The site

The project's public pages (`site/`: the landing page, the guides, the press kit) can share feedme's address. Only
the project itself needs this. nginx answers with a file of the site if there is one, and hands everything else to
feedme. `/` is the site's for a visitor and the app's for a browser with a session, so **people who have no session
sign in at `/login`**. The app's own addresses are a list in the nginx file, where no file is looked for.

```
/var/www/feedme/            yours, and readable by nginx
  site -> releases/…        what is served; replaced by a rename
  previous -> releases/…    the one before
  releases/                 those two
  media/                    the videos: not in git, not in a release, and never touched by feedme-ctl
```

`feedme-ctl site <version> sha256:<digest>` downloads `feedme-site.tar.gz` of that release from GitHub, checks its
digest, unpacks it beside the current one, and switches. It refuses an older version, and an archive that is not of
the version asked for. The digest is in the release's notes and in its `SHA256SUMS`.

**To set it up** on a server that has gone through the steps above. Use a release that has the archive, 1.1.0 or later.
In the shell you use there:

```sh
DOMAIN=feedme.example.com     # yours
VERSION=1.1.0                 # the release to install
```

**S1. The new files.** Replaces `feedme-ctl` and its `sqlite-tool.py`, **always together**: a new `feedme-ctl` refuses
to deploy with an old tool. The old ones stay beside them. feedme is not restarted.

```sh
git clone -c advice.detachedHead=false --depth 1 --branch "v$VERSION" https://github.com/Cluxnei/feedme ~/feedme-source
cp -rp ~/apps/feedme/bin ~/apps/feedme/bin.before-site
cp ~/feedme-source/deploy/bin/{feedme-ctl,sqlite-tool.py} ~/apps/feedme/bin/
~/apps/feedme/bin/feedme-ctl status
```

*Undo:* `cp -p ~/apps/feedme/bin.before-site/* ~/apps/feedme/bin/`.

**S2. The directory.** The only step besides nginx that needs root. Nobody sees any of it before S5.

```sh
sudo install -d -m 755 -o "$USER" -g "$(id -gn)" /var/www/feedme /var/www/feedme/media
```

*Undo*, which deletes the videos and the site: `sudo rm -r /var/www/feedme`, after undoing S5.

**S3. The videos.** From the computer that has them, in their folder. Eighteen files, about 28 MB:

```sh
scp feedme-{main,race,reply}-{en,pt-BR,es}{.mp4,-poster.png} <user>@<server>:/var/www/feedme/media/
```

Then on the server, `chmod 644 /var/www/feedme/media/* && ls -l /var/www/feedme/media`.

New videos have the names of the old ones, which browsers and Cloudflare keep for 30 days. So the site asks for each with
`?v=` and the first 8 characters of its SHA-256, which `uv run site/press.py posters <folder>` writes in `site/build.py`
([site/README.md](../site/README.md)). Copy the videos **before** S4 installs the site that names them: asked for too
early, the old file is kept under the new address. `sha256sum` on the server must begin with what `VIDEOS` has.

*Undo:* `rm /var/www/feedme/media/feedme-*`.

**S4. The site.** The digest is in the release's notes, after *Site*.

```sh
~/apps/feedme/bin/feedme-ctl site "$VERSION" sha256:…
```

*Undo:* `rm -rf /var/www/feedme/{site,previous,releases}`. After S5 that gives every address back to feedme at once.

**S5. nginx.** The site is public from here on.

```sh
sudo cp -p /etc/nginx/sites-available/feedme ~/nginx-feedme.before-site
sed "s/FEEDME_DOMAIN/$DOMAIN/g" ~/feedme-source/deploy/nginx/feedme.conf |
    sudo tee /etc/nginx/sites-available/feedme >/dev/null
sudo nginx -t && sudo systemctl reload nginx
```

If `nginx -t` fails, nothing was reloaded: undo, and look at what it says. If `FEEDME_PORT` is not 8950, change
every `proxy_pass` line first.
*Undo:* `sudo cp ~/nginx-feedme.before-site /etc/nginx/sites-available/feedme && sudo nginx -t && sudo systemctl reload nginx`.

**S6. Look.** Each line has what it must print:

```sh
curl -fsS "https://$DOMAIN/healthz"                                             # ok
curl -fsS "https://$DOMAIN/" | grep -o '<link rel="canonical"[^>]*>'            # the site's address
curl -fsSI "https://$DOMAIN/" | grep -ic 'x-robots-tag'                         # 0
curl -fsSI "https://$DOMAIN/login" | grep -i 'x-robots-tag'                     # noindex
curl -fsS "https://$DOMAIN/robots.txt" | grep Sitemap                           # the sitemap's address
curl -fsS -o /dev/null -r 0-99 -w '%{http_code}\n' "https://$DOMAIN/media/feedme-main-en.mp4"   # 206
```

In a browser that is signed in, `/` still opens the board. Then `rm -rf ~/feedme-source`.

**Afterwards**

- **Update it**: S4 with the new version, or the variable `DEPLOY_SITE` of step 10, which lets the deploy workflow
  do it. The app and the site are installed one after the other, and neither needs the other's version.
- **Go back**: `~/apps/feedme/bin/feedme-ctl site back`. A second time goes forward again. The deploy key cannot.
- **New videos** with the names of the old ones: browsers and Cloudflare keep a video for up to 30 days, so also
  purge its address in Cloudflare (*Caching → Configuration → Custom purge*).
- **Do not** make Cloudflare cache pages (a *Cache everything* rule) on this host: `/` depends on the cookie.
- **From GitHub Pages**: the workflow *Redirects from GitHub Pages*, run once after S6, turns the old address into
  redirects to the new one. *Undo:* run it from the commit before.

`scripts/test-site.sh` tests the installation, and `scripts/test-nginx.sh <image>` nginx with the app and the site.

### An interrupted deploy

When a deploy says that *a person has to choose*, an earlier one was cut short after its new version had started,
and that version does not answer now. It may have been taking writes since, so nothing is undone by itself, and
every deploy and restore stops there until you choose. feedme's own output is in `docker compose logs`.

- `~/apps/feedme/bin/feedme-ctl resolve keep` stays on the new version and its database, and starts it again. The
  database from before that deploy becomes an `undo-…` backup. If the version is still not healthy, deploy a fixed one.
- `~/apps/feedme/bin/feedme-ctl resolve back` starts the previous version. If the new one had migrated the database,
  the one from before is put back, and **what was written since is then only in the `replaced-…` backup**.

### A rollback that stopped half way

When a new version does not come up, a deploy goes back to the previous one. It stops half way, with feedme down,
when going on could start the previous version on a database it does not know:

- *cannot tell whether … migrated the database*: Docker did not run the tool that looks. Check `docker ps`, and run
  `docker run --rm busybox:1.37 true`.
- *could not go back to …*: `.env` could not be written. Check `df -h ~` and who owns `~/apps/feedme/.env`.

Whatever moves databases in the volume writes down first what it does, in `moving.json`, and the next command ends it: nothing is
left between two places. Both databases are kept, and the next deploy stops too. When the cause is gone, `~/apps/feedme/bin/feedme-ctl
resolve back` finishes the rollback. After a failed *first* deploy there is nothing to go back to: use
`resolve keep`, which says that the version is not healthy, and deploy a fixed one.

### A replaced database that cannot be backed up

A restore or a rollback that swaps the database keeps the one it took out as a `replaced-…` backup. If that failed,
because it is damaged or the disk is full, it stays in the volume as `replaced.db`, maybe the only copy. The next
deploy, restore or `resolve back` tries again, and stops before touching anything if it still cannot. Free some
disk if that is why. If the database is damaged, take it out as it is:

```sh
cd ~/apps/feedme
docker compose cp feedme:/data/replaced.db backups/damaged.db           # a folder, or one database of feedme 1
docker compose cp feedme:/data/replaced.db-wal backups/damaged.db-wal   # "not found" is fine: a folder has its own
ls -lR backups/damaged.db*                                              # before removing the original
docker run --rm --volume feedme_data:/data busybox:1.37 sh -c 'rm -rf /data/replaced.db*'
```

### Backups and restoring

`~/apps/feedme/backups` keeps the last 7 (`FEEDME_KEEP_BACKUPS`) of each kind: `daily-…`; `deploy-…`, from
before each deploy; `replaced-…`, a database that a restore or a rollback took out; and `undo-…`, from
`resolve keep`. Each name has the time in
UTC and the version that wrote it. Each is a `.tar.gz` with all databases, `platform.db` and `workspaces/`, whose integrity was
checked; one of feedme 1 is a `.db.gz`, a single database, and is restored in the same way: feedme converts it as it starts. If
the file of a workspace is damaged, the backup has it as it is and says so, and the others are whole. They
hold password hashes and everything people wrote, but not the [files](#files) that are attached, and they are **on the same disk as the database**: copy them to
another machine, too.

```sh
cd ~/apps/feedme
systemctl list-timers 'feedme-backup@*'      # when it last ran, and when it will
bin/feedme-ctl backup                         # one now
bin/feedme-ctl restore backups/daily-20270131T041500Z-2.0.0.tar.gz
```

A restore checks the file before it touches anything, stops feedme, swaps the database, and waits for
`/healthz`; if feedme does not come up, it puts the previous database back. *Undo:* restore the `replaced-…`
file it names. Everything written since the backup is gone from feedme, and what was revoked since is valid again:
check tokens, members and passwords.

#### Files

Attached files are not in the database, nor in its backups. They are in the directory `files` of the same volume.
A file never changes, so `feedme-ctl backup` copies each one **once**, to `backups/files`, however many backups of the
database there are: plan disk for twice the files, and up to twice that again for the removed ones that wait. When the
disk is short the backup stops, and says so. Copy `backups/` to another machine with everything in it.

- **A restore** puts back the files that the backup's database knows and the volume does not have. **A rollback**
  touches no file and needs none: whichever database is in place finds its own.
- **What is in a removed file is deleted 30 days later** (`FEEDME_KEEP_REMOVED_FILES_DAYS`), and leaves `backups/files`
  30 days after that. A database restored within that time finds all of its files; one from before may show a file that
  answers `404`.
- Files that no database entry refers to, such as those that came after the backup you restored, are deleted 30 days
  after they are first noticed: undo the restore before that, and they are there.
- To delete what is in removed files now, for one that should never have been attached or to have room:
  `docker compose exec feedme /feedme admin delete-removed-files`. Its copy in `backups/files` or
  `backups/files-removed` has the same name, which is the file's id: delete that too.

feedme's own settings about files, [limits](configuration.md) and [where they are](configuration.md#where-files-are), go under
`environment` in `compose.yaml`: what is only in `.env` does not reach the container.

**With files in S3**, `feedme-ctl` backs up the database alone, and says on a restore how many files it did not find in
the volume. The 30 days still hold, so a restored database finds its files in the bucket. What no command here covers is
losing the bucket: turn on versioning or replication in the service, or copy it elsewhere with
`feedme admin copy-files --from s3 --to dir --files-dir …`. Never let two instances share a bucket and prefix if one
has a copy of the other's database, a rehearsal say: each would delete files that only the other knows.

What files take now, by workspace. Each has its own database, so this asks one after the other, in the folder with
`platform.db` and `workspaces/`. It prints the slug, how many files there are, and their MB:

```sh
sqlite3 -readonly platform.db "SELECT id, slug FROM workspaces" | while IFS='|' read -r id slug; do
  sqlite3 -readonly "workspaces/$id.db" "SELECT '$slug', count(*), coalesce(sum(size), 0) / 1048576 FROM attachments"
done
```

On a new server: steps 3 and 4 with the version in the backup's name, or a later one; then restore.

`scripts/test-deploy.sh <image>` tests all of this against containers, and CI runs it. It is in three parts that run at the
same time; with the name of one, only that one runs.
