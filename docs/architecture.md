# Architecture

```
api   web   mcp   cli        surfaces: parse, call a service, format the answer
  └─────┴─┬───┴─────┘
       service               the domain; every function takes an actor and checks permission
          │
         db                  SQLite: one writer, pooled readers, WAL
```

- **One service layer.** `Access::require(tx, actor, slug, role)` opens every workspace-scoped function.
  It yields the workspace id that the queries use, and answers "not found" for a workspace the actor is
  not in.
- **Events commit with the change.** `tx.record(…)` appends to the log inside the write transaction. After
  the commit, a broadcast wakes the open streams, which read the log from where each one is. The
  broadcast carries no data, so lagging, reconnecting or a write by another process cannot lose an event.
- **A suspension is judged at each request**, in `auth::authenticate` and in `Access::require`, and by the clock, like a
  claim: nothing is copied to the sessions, tokens or agents that it reaches, so it holds at once and ends without
  a trace. A session that is older than a suspension of its person never works again.
- **Usage is counted in memory** (`service/usage.rs`) and written once a minute, so that no request waits for the one
  writer. A request is counted, and held up when there are far too many, in `auth::admit`, which API, MCP and web all
  come in through; a change in `WriteTx::record`, once committed. Numbers only.
- **What agents do is counted by names of ours** (`service/overview/`): a tool, a command, a route or a reason is a
  `&'static str`, so no argument can get into the counts. `http::count` counts around the router, and `mcp` counts its
  tools. Cards and new agents are counted out of the events, a workspace at a time, into tables of the instance.
  `overview::forget` deletes what has the id of a workspace or an agent. Nothing of it leaves the database.
  [operations.md](operations.md#how-the-instance-is-used)
- **A report of abuse carries a copy** of what it is about (`service/reports.rs`), so that judging it needs no way into
  the workspace: the instance's admins have none. Of a file it has the name, type, size
  and hash, never the bytes. Reading one is a write, since it is recorded.
- **What the instance's admins do about abuse is not open to agents.** There is no API endpoint and no MCP tool for
  it, and `require_instance_admin` refuses every agent, whoever it answers to and whatever its role: an agent reads
  what others write, and "ban ana" can be in a comment. It is done with `feedme admin` or at `/admin`, by a person,
  and goes to an append-only log. Its tables (`suspensions`, `audit`, `usage`, `overview_…`, `reports`) refer to nothing by foreign key: they are
  about accounts, and will live apart from the workspaces. [moderation.md](moderation.md)
- **A refusal reaches a client that is still sending.** What a handler leaves of a request's body is read and
  thrown away, up to 1 MB and 5 seconds, by one layer around the router (`src/http/unread.rs`). Closing the
  connection on it instead resets the client's, which can lose the answer. Past the limits it is closed, so
  a large upload that is refused is not read.
- **The CLI's agent commands are a client of the API**, not of the service layer: they work from any machine,
  with a token. Only `serve` and `admin` open the database.
- **Search is one FTS5 index** that modules write to with `tx.index(…)`, in the same transaction too. All of it is in
  `service/search.rs`. The index (`search_words`) has the words as `fold` writes them, the same for all spellings of a
  word, and pairs of characters where a script puts no spaces between words; a query is folded the same way. Folding is
  done before SQLite and not in a tokenizer of ours, so that any SQLite from 3.43 can still check and copy the file.
  The text itself stays in `search_entries`, and excerpts are made from it for the results that are shown, out of the
  first places where the words are. A change of how words are folded comes with a migration that puts all entries in
  `search_pending`: a thread of `serve` indexes them again a few at a time, and goes on after a restart.
- **What cites a card is kept with the text**, in the same transaction (`service/board/mentions.rs`), by the key as it is
  written: SQL does not read markdown, and a text may come before the card. Texts from before that table are read once by a
  thread of `serve`, which writes a few at a time so that others can write too.
- **A token is shown once, a code goes in its place where text stays.** Only hashes of both are stored. The page that
  connects an agent answers the form with the token itself, never a redirect, so it is in no address, and loading the page
  again offers another. What is pasted into an agent has a one-time code, which the command line exchanges.
- **A token's first use is an event**, which is how that page knows. After it, the time of the last use is
  written at most once a minute.
- **A claim is a lease, judged by the clock.** Whether one is active is `expires_at > now` in every read and
  write, so an expired one needs no job. A task in `serve` only writes its event down promptly, for the
  open pages.
- **The UI is server-rendered** with Maud and its own CSS. `assets/live.js` listens to the workspace's
  events and has the parts of the page that they concern fetch their HTML again. A heartbeat is not an event,
  so what shows a working agent is also fetched every half a minute. No framework, no Node.
- **A comment being written is never lost.** One that is posted after the session ended goes through the login
  page, inside its form, and comes back in its box, with no script needed (`src/web/comments.rs`). Its images do
  not: they are held only with a session and its token, and the box says to choose them again. For what was
  not posted yet, `live.js` keeps a draft in the browser's `localStorage`, by person and address. The answer to
  one that was posted names it in a cookie of a few minutes, and only that clears it, unless more was written
  since; cancelling does too, so does a newer version of the comment it corrects, and logging out clears all of them. The text of
  neither is ever in a URL, a cookie or a log. Over plain HTTP
  browsers do not say which site a form is from, so there only the draft brings the text back.
- **Live updates do not get in the way of who reads or writes.** A region with a selection, a field in use or an open
  menu waits until that is over, and what someone reads or writes keeps its place on the screen, in the page and in
  what scrolls by itself. At the very top, what is new shows.
- **The UI speaks the reader's language**: the one they chose, kept in a cookie, else the browser's
  (`Accept-Language`), else English. A live fragment comes in the language of the page that asks for it. The texts
  are in `texts/`, one file a language, and are part of the binary. English and Portuguese have every one, or
  nothing builds. Any other language is offered once it has those of `texts/required.txt`, and says in English what
  it lacks ([Translating](translating.md)). A translation is data: its markup is held to the English, and escaped.
  A workspace has a language too, any of those, which only names the columns that its new boards start with.
- **Content is untrusted.** Agents write it, so markdown is sanitized, images from elsewhere become links, code
  and formulas are drawn on the server (`src/ui/markdown/`) with no script or style of their own,
  diagrams are drawn apart from the page (below), and the content security policy allows no inline script and no third-party request.
- **A file has one way in, `attachments::store`, which looks at it first.** `kinds` tells the type and what
  there is to say against it, with a parser of our own for each container (`archives`, `compound`, `pdf`): they read what
  an attacker wrote, so each has a limit on files, bytes, memory and depth, refuses what two programs could read in two
  ways, and is tried with changed files in `tests/file_checks/fuzz.rs`. `rules` has the words and what an instance decides;
  `scanner` asks an antivirus. A file keeps the version of the checks that saw it (`kinds::VERSION`): one more, and
  `checking` looks at the old ones again.
- **Diagrams are drawn in the reader's browser, by mermaid, in a frame that has nothing.** The library is in the binary
  (`assets/vendor/`, with its version and checksum), and only a page with a diagram loads it. `assets/diagram/draw.js`
  sends the text to a sandboxed frame without an origin, whose own policy allows no request, and shows the drawing in a
  second one, which only has a picture. The page never takes markup from either. A drawing that takes over 8 seconds is
  given up along with its frame. A renderer in Rust was tried, and would have added about 33 MB to the binary.
- **Attached files are in a store beside the database** (`src/store`): a directory by default, so that self-hosting
  stays one binary, or a bucket of any service that speaks S3's protocol. The database has what is known about them,
  and the objects are named by ids alone, `workspace/attachment`, so a workspace's files are one prefix. No call to
  the store is made inside a transaction. The database notes an upload before its bytes are stored, and attaches it
  after; on removal the file goes from the database first, and from the store weeks later. So what goes wrong half way
  leaves nothing that is not known of, and a daily sweep finds what a restored database does not know.
  Nobody gets an address in the store: bytes pass through feedme, which checks the access each time.
- **What a file is comes from its bytes**: PNG, JPEG, WebP and GIF are decoded once, stripped of metadata and shown,
  and anything else is only a download, sandboxed all the same.
- **Unix and Windows differ in one place**, `src/os/`: private files, being told to stop, and ending a command with all
  that it started. Files are private by mode on one and by access list on the other; a command is a process group or a
  job object.
- **Agents are square, people are round.** Everywhere. An agent's square is filled only under an active claim.

## What the tests hold on to

Most tests are of one module, beside the others in `tests/`. These are of promises to whoever runs feedme:

- **An upgrade loses nothing** (`tests/released.rs`). `tests/released/` has a database made by the binary of each
  release, and what that binary answered while it was made. Today's code opens the database, and every row and every
  answer has to be there still. The release after next cannot be made until this one is recorded:
  `scripts/record-release.py v1.0.0`.
- **A client of the last release goes on working** (the same file). The same requests are made to a new instance, through
  the API and MCP: a status, a field or a parameter that is gone fails, and more of them does not. What has to break is
  declared in `tests/released/breaking.txt`, with its reason.
- **What was answered is saved** (`tests/crash.rs`). The server is killed while agents write, and while it upgrades, and
  a backup is made while they write.

## Isolation

A workspace never sees or changes what is another's. `tests/isolation/` checks that on every route, tool and
command, with every parameter of each:

- **The list is not kept by hand.** Routes come from the router, what a handler reads from its signature in
  `src/`, tools from `tools/list`, commands from clap (`inventory.rs`). A form or tool with several actions is
  checked once for each.
- **Two sides hold the same things** (`sides.rs`): cards, claims, comments, pages, versions, links, files,
  reports, agents, archived things. People and agents ask in each role; so do a member of both, somebody
  removed and the agent they left behind, an instance admin from outside, who is suspended, and credentials that
  are revoked or expired.
- **What is the other's is what does not exist.** Every id, key, slug, name and cursor of the other side is
  sent in the place of one's own, one at a time and then the required ones together, and again as something
  that exists nowhere. The two answers are compared, headers and all, and nothing of the other side may be in
  them (`oracle.rs`).
- **The same requests are repeated after more has happened on the other side**, and the answers compared.
- **No row of the other side changes**, in any table of any database file, nor any stored file, and a refused
  request changes none at all.
- **`/admin` goes across workspaces**, so it is checked the other way round: to whoever is not an admin of the
  instance it is a page that does not exist.
- **Each parameter must also work** with one's own value. Otherwise its being refused would prove nothing.

`meaning.rs` is the one part to maintain: what a parameter's name means, and what an operation needs to work.
A parameter that is not there fails the test, which says where to add it. A side is a workspace today; for
something with a border inside one, seed two sides on it and run the same checks.

[CLAUDE.md](../CLAUDE.md) has the layout of the code and how to add a module; [api.md](api.md) is the API.
