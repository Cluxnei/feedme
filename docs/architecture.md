# Architecture

```
api   web   mcp   cli        surfaces: parse, call a service, format the answer
  └─────┴─┬───┴─────┘
       service               the domain; every function takes an actor and checks permission
          │
         db                  SQLite: platform.db, and a file for each workspace
```

- **One service layer.** `app.read(actor, slug, role, …)` and `app.write(…)` open every function about a workspace's
  content. They ask `platform.db` whether the actor may, answer "not found" for a workspace the actor is not in, and
  only then open the workspace's file. [Where the data is](#where-the-data-is) has the rest.
- **Events commit with the change.** `tx.record(…)` appends to the log inside the write transaction. After
  the commit, the streams that follow the workspace are woken, and read the log from where each one is. The
  wake-up carries no data, so lagging, reconnecting or a write by another process cannot lose an event.
- **A suspension is judged at each request**, in `auth::authenticate` and in `Access::require`, and by the clock, like a
  claim: nothing is copied to the sessions, tokens or agents that it reaches, so it holds at once and ends without
  a trace. A session that is older than a suspension of its person never works again.
- **Usage is counted in memory** (`service/usage.rs`) and written once a minute, so that no request waits for the one
  writer. A request is counted, and held up when there are far too many, in `auth::admit`, which API, MCP and web all
  come in through; a change in `WriteTx::record`, once committed. Numbers only.
- **What agents do is counted by names of ours** (`service/overview/`): a tool, a command, a route or a reason is a
  `&'static str`, so no argument can get into the counts. `http::count` counts around the router, and `mcp` counts its
  tools. Cards and new agents are counted out of the events, a workspace at a time, into tables of the instance.
  `overview::forget` deletes what has the id of a workspace or an agent. Nothing of it leaves `platform.db`.
  [operations.md](operations.md#how-the-instance-is-used)
- **Who did what in a workspace is counted when it is asked for** (`service/analytics.rs`, `/w/{ws}/analytics`), out of
  the events, so it covers all that was done before there was a page for it. The index `events_counted` has only the
  events that are counted, and SQLite takes it only for a query with the same condition, word for word. A card counts as
  finished once: the first time ever that it got to a column of kind `done`, for who moved it there. An event names a
  column by what it was called then, so what each name was for at the time is read from the events of the columns.
  Where a name was for finished work on one board and for something else on another at the same time, the board that the
  card was on then decides: the event of a move to another board says which it left, so moving a card or a board, also to
  another project, changes no number. Moves from before there were projects do not say it, and there the board that the card is on
  now has to do, which is a guess. If the column for finished work was deleted since, its board is not known, and of that
  time what got to it does not count.
- **A report of abuse carries a copy** of what it is about (`service/reports.rs`), so that judging it needs no way into
  the workspace: the instance's admins have none. Of a file it has the name, type, size
  and hash, never the bytes. Reading one is a write, since it is recorded.
- **What the instance's admins do about abuse is not open to agents.** There is no API endpoint and no MCP tool for
  it, and `require_instance_admin` refuses every agent, whoever it answers to and whatever its role: an agent reads
  what others write, and "ban ana" can be in a comment. It is done with `feedme admin` or at `/admin`, by a person,
  and goes to an append-only log. Its tables (`suspensions`, `audit`, `usage`, `overview_…`, `reports`) refer to nothing by foreign key: they are
  about accounts, in `platform.db`. [moderation.md](moderation.md)
- **A refusal reaches a client that is still sending.** What a handler leaves of a request's body is read and
  thrown away, up to 1 MB and 5 seconds, by one layer around the router (`src/http/unread.rs`). Closing the
  connection on it instead resets the client's, which can lose the answer. Past the limits it is closed, so
  a large upload that is refused is not read.
- **The CLI's agent commands are a client of the API**, not of the service layer: they work from any machine,
  with a token. Only `serve` and `admin` open the databases.
- **Search is one FTS5 index in each workspace** that modules write to with `tx.index(…)`, in the same transaction too.
  All of it is in `service/search.rs`. The index (`search_words`) has the words as `fold` writes them, the same for all
  spellings of a word, and pairs of characters where a script puts no spaces between words; a query is folded the same
  way. Folding is done before SQLite and not in a tokenizer of ours, so that any SQLite from 3.43 can still check and
  copy the file. The text itself stays in `search_entries`, and excerpts are made from it for the results that are
  shown, out of the first places where the words are. The conversion from 1.x indexes every text. A change of how words
  are folded has to have every workspace's entries indexed again.
- **What cites a card is kept with the text**, in the same transaction (`service/board/mentions.rs`), by the key as it is
  written: SQL does not read markdown, and a text may come before the card. Texts from before that table are read once by a
  thread of `serve`, one workspace at a time, which writes a few at a time so that others can write too.
- **A frame's body is code that nobody has looked at** (`service/canvas/`), so it leaves only as a string in JSON, or as text of a
  tool or a command, but for the one route that runs it (below). It is kept in the workspace's file with every version, as a
  page's is, and none is ever deleted, so three things have a bound, each with a refusal of its own (`canvas::Refusal`): a body
  (1 MB), the versions of a frame together (20 MB) and all of a workspace's (`max_canvases_total`, 256 MB). The sums come
  from an index that has the sizes alone. What the search gets is what can be read on it: `canvas/text.rs` goes over the body once, from the start to the end,
  leaves scripts and styles out, and stops at 200 KB, whatever somebody wrote.
- **Where a frame was put is an event that only streams tell** (`placed`). Whoever shows the canvas follows it live, and `events::list` leaves
  it out, or a feed would be full of somebody tidying up. The server finds a place for a frame that comes without one (`canvas/space.rs`).
- **A token is shown once, a code goes in its place where text stays.** Only hashes of both are stored. The page that
  connects an agent answers the form with the token itself, never a redirect, so it is in no address, and loading the page
  again offers another. What is pasted into an agent has a one-time code, which the command line exchanges.
- **A token's first use is an event**, which is how that page knows. After it, the time of the last use is
  written at most once a minute.
- **A claim is a lease, judged by the clock.** Whether one is active is `expires_at > now` in every read and
  write, so an expired one needs no job. A job in `serve` only writes its event down promptly, for the
  open pages.
- **The UI is server-rendered** with Maud and its own CSS. `assets/live.js` listens to the workspace's
  events and has the parts of the page that they concern fetch their HTML again. A heartbeat is not an event,
  so what shows a working agent is also fetched every half a minute. No framework, no Node.
- **A page knows when its connection died**, even if nobody closed it: a firewall forgot it, or the network changed. The
  pages' stream says `ping` every 15 seconds, as an event, since a browser tells a page nothing of a comment. After 40 to 50
  seconds in which it was listening and heard nothing, the page says that it is reconnecting, connects again and fetches its
  regions. The API's stream has a comment instead, as always: its clients may take every event for one of the workspace.
- **One element of a page is announced to screen readers**, `#said`: it is there from the start, and only its words
  change. In a region that an update makes again, an announced element would be read out again.
- **A comment being written is never lost.** One that is posted after the session ended goes through the login
  page, inside its form, and comes back in its box, with no script needed (`src/web/comments.rs`). Its images do
  not: they are held only with a session and its token, and the box says to choose them again. For what was
  not posted yet, `live.js` keeps a draft in the browser's `localStorage`, by person and address. The answer to
  one that was posted names it in a cookie of a few minutes, and only that clears it, unless more was written
  since; cancelling does too, and so does a newer version of the comment it corrects. Logging out clears all of them, on
  purpose: the next person at a shared computer finds nothing. What another tab has in its box stays there, on the screen,
  and posting it asks to log in and takes it along. The text of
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
- **What a frame of a canvas runs is alone with itself.** One route answers with it as a document (`web/canvas/document.rs`), to
  who may see the workspace and only to an `<iframe>`: opened by itself, under feedme's address, it could pass for a page of
  feedme's, so it leads to the frame's page. Browsers say which it is in `Sec-Fetch-Dest`, but not over plain HTTP. One that does not say
  gets the document at an address with a proof that only a page of the same session has, and else the frame's page too. The document's
  policy is a sandbox without an origin, in which only what is in it works: inline scripts and styles, and images, fonts and media
  as `data:` or `blob:`. Every feature that a browser asks about is denied, `Connection-Allowlist` closes the network under the
  policy, and the `frame-src` of our own page keeps the frame from going elsewhere. A script of ours runs before the body
  (`assets/canvas/guard.js`), for what those leave open in some browser: it takes away WebRTC, the session's history, messages
  between frames and documents inside of the frame.
- **The page takes nothing from a frame**, and listens to no message. A frame that nobody uses gets no click and no key, and one that
  takes the focus all the same gives it back, and is stopped if it does it again. Esc in a frame moves the focus back to the page,
  which is what the page sees. `tests/browser.rs` has a frame that tries all of it.
- **A frame begins again when it is put in the page again**, which is what `live.js` does with what it updates. So the live region of a
  canvas is a list of its frames, which is also what there is without JavaScript, and `assets/canvas/canvas.js` follows that list: it
  moves, adds, takes away and loads only what the list says is different, and leaves what somebody is using or moving for later.
  At most 24 frames run at a time, those nearest to the middle of the view, and fewer where they hold the page up.
- **What people say on a frame is over it, in our own page** (`web/canvas/comments.rs`). A pin is at fractions of the frame's width and
  height, so it is at its point at every zoom and size. For that, a frame is always laid out at the size that it has on the canvas, also on its own
  page and in all of the window, where it is only drawn larger or smaller, or scrolls. A pin does not know what the frame's own scrolling
  has there. While somebody chooses
  where a comment goes, the layer with the pins takes every click, and the point is read of that layer: the frame gets nothing, and is asked
  nothing. While a comment is open or written, a frame that fills the window has neither the mouse nor the keyboard, or it could take
  what is typed.
- **Every comment has a page**, `/w/{ws}/frames/{frame}/comments/{id}`, which is where the activity, the search and a card that is
  mentioned lead, and where one is answered, resolved and edited without JavaScript. `canvas.js` takes the comment out of that page and shows
  it beside its pin, posts the same forms, and asks for the answer in JSON so as to stay where it is. If the session ended, it sends the form
  as a browser does, and the login takes the text along. The point of a new comment is in the address that its form posts to, and so
  outlives the login. What is not sent stays in the browser, and shows as a pin where it was begun.
- **Attached files are in a store beside the database** (`src/store`): a directory by default, so that self-hosting
  stays one binary, or a bucket of any service that speaks S3's protocol. The workspace's file has what is known about them,
  and the objects are named by ids alone, `workspace/attachment`, so a workspace's files are one prefix. No call to
  the store is made inside a transaction. It notes an upload before its bytes are stored, and attaches it
  after; on removal the file goes from there first, and from the store weeks later. So what goes wrong half way
  leaves nothing that is not known of, and a daily sweep finds what a restored database does not know.
  Nobody gets an address in the store: bytes pass through feedme, which checks the access each time.
  A service that hangs is given up 15 seconds after bytes last moved, which `src/store/tcp.rs` counts itself: the
  timeouts of a socket are for each call of the system, and one upload makes several.
- **What a file is comes from its bytes**: PNG, JPEG, WebP and GIF are decoded once, stripped of metadata and shown,
  and anything else is only a download, sandboxed all the same. HEIC, AVIF and TIFF lose their metadata without being
  decoded: what is not known to be of the image is overwritten in its place, so that nothing moves.
- **Unix and Windows differ in one place**, `src/os/`: private files, being told to stop, and ending a command with all
  that it started. Files are private by mode on one and by access list on the other; a command is a process group or a
  job object.
- **Agents are square, people are round.** Everywhere. An agent's square is filled only under an active claim.

## Where the data is

```
data/platform.db          who there is, what they may do, which workspaces there are
data/workspaces/<id>.db   one for each workspace: all of its content, and nothing of any other
data/files/<id>/<file>    the bytes of attached files, unless they are in S3
data/undo/<version>/      databases as they were before that version migrated them
```

**`platform.db`** has accounts, sessions, workspaces, memberships, agents, their tokens and codes, suspensions, reports, the
audit log, usage counts, what is counted and saved for `/admin/overview` and `/admin/database`, and what happened to accounts. It says nothing of what a workspace has in it, except for the copy
that a report takes. **A workspace's file** has its boards, cards, claims, comments, pages, files, event log and
search index. Everything the platform says about access is asked of it anew: **no workspace's file grants anything**, so
putting back an old one brings back no member, agent or token.

Each file knows whose it is (`meta`), and is refused under another's name. The people and agents that rows name are in `actors`, by a
real foreign key: how each was called when they last did something there. It is for names alone.

**A workspace's projects** sort its boards, its wiki and its canvases (`service/projects.rs`), and grant nothing. The first one has the workspace's
id. `project_id` is two things in these files:

| It is the project in | It is the workspace in |
|---|---|
| `boards`, `pages`, `canvases`, `board_settings`, `card_prefixes` | `cards`, `page_names`, `events`, `search_entries`, `card_mentions`, `card_mentions_pending`, `attachments`, `unattached_files` |

What the second column has is unique in the workspace: keys, and slugs, former ones included, by `page_names`. In Rust it is
compared with `access.workspace_id()`, and what the first has with a `ProjectRef`. The column was not renamed, because the `sqlite-tool.py`
that people have installed reads that of `attachments`.

- **A card is of its board's project**, a frame of its canvas's, a comment or a file of what it is on, and an event of its subject's, as that is now. So
  moving a board changes one row, and the log stays append-only. The events of one project are looked for among the newest of the
  workspace, and then by the project's own subjects (`service/events.rs`).
- **In the web UI, one project is never mentioned**, and every page is what it was before there were projects. With several, a board
  and a wiki are at `/w/{ws}/p/{project}/…` (`Cx::place`), and the bar says which project the page is in and leads to the same place in
  the others. Cards, pages, files and settings of boards have one address whatever project they are in. The addresses without a project
  are good for ever: with several projects they lead to the board they name, or to the first project in use. Fragments, and older
  parts of a list, are answered where they are asked for, so that a tab from before the second project goes on. A region asks by the project's
  id, which stays when its slug changes. If what it shows was moved to another project, it is redirected, for which `live.js` loads the page
  again, and the bar is right.
- **What is of no project** (activity, search, analytics, agents) leads back to the project whose board, wiki, card or page was opened last, by its
  id in the cookie `feedme_project`. No address means something else because of it, only those links do.
- **An archived project is one date**, and nothing is written on its boards, pages and canvases. Every query that asks whether one of
  them is archived does it with `board_archived_at!`, `page_archived_at!`, `canvas_archived_at!` or, for what is on a canvas, `frame_archived_at!`.
- **An event of a card that went to another board says between which** (`from_board_id`, `to_board_id`): the analytics judge a column by
  the board that the card was on then.
- **A prefix has one project** (`card_prefixes`), and numbers only grow in a project, so no key is made twice, wherever cards go.
- **For permission by project**, if it comes: boards, pages and canvases name their project, and all else is reached through them.

### Opening a file

- **An `Access` is the only key**, and only the platform makes one (`service/access.rs`). What a content function
  gets is a transaction of one workspace's file. It cannot name another: the connection refuses `ATTACH`.
- What the server does for nobody (expiries, deleting removed files, measuring, backups) has a way of its own,
  `app.upkeep_read` and `upkeep_write`. `tests/files.rs` has the list of who uses it.
- **At most 64 files are open** (`db/workspaces.rs`): one writer and up to 4 readers each, opened when needed. The one
  used longest ago makes room, and one that nobody used for 5 minutes is closed. Whoever finds all of them in use
  waits 2 seconds at most.
- **What is wrong with one workspace is its own.** No more than 64 threads are at work or waiting in one, and none waits
  more than 10 seconds for its writer. A busy or damaged file answers `503 workspace_unavailable`, or a page that says so,
  to its people alone.
- **A stop does not take longer with more workspaces** (`cli/serve.rs`). What the server does by itself goes through them in
  an `upkeep::round`, which ends at the next one, and requests under way have 10 seconds to be answered. After 12, what
  is still going on or open is left as a kill would leave it, inside the 15 that Docker waits: what was answered is in SQLite's log,
  which the next start reads.
- A stream does not keep its workspace's file open. Every 15 seconds it asks the platform whether it may go on, and looks at
  the file's time and size, which show what another process wrote.

### What spans both

SQLite cannot commit to two files at once, so **every operation is decided by one commit, in one file**.

- **The platform decides** about members, agents, tokens, names and suspensions. What the workspace's file has to hear
  of it (the event, the cards an agent lets go of, the search entry) is written as a **task**, in the same transaction
  (`service/tasks.rs`). It is done right after, before the answer. If the server is killed in between, or the file is busy or
  damaged, the decision holds all the same, and the task is done later: `serve` looks for waiting ones every 5 seconds, and
  tries one that fails again after 5 seconds, then 10, up to an hour. A file keeps the ids of the tasks that were
  done in it (`applied_tasks`), in the transaction that does them, so none is done twice.
- **Creating a workspace**: its row says `creating` until its file is there, under a name of its own until it is whole.
  Nobody sees it before. One that was cut short is finished at the next start.
- **A report** reads its copy from the workspace first, and is then written to the platform.
- **Nothing that was allowed before a revocation is saved after it.** A change takes the workspace's writer, asks the
  platform, does its work, and asks again right before it commits. A revocation is committed in the platform, and then waits
  until whoever is writing there at that moment is done. If the file is stuck it waits 5 seconds and answers anyway,
  since the second question refuses what was still under way. Suspending a workspace opens no file.
- **The order of the locks** is a workspace's writer, then the platform to read. Whoever writes to the platform holds no
  workspace, and nobody holds two. Debug builds check it at each step, and a test in `tests/files.rs` has everybody at it at
  once.
- `platform.db` is on the disk before a commit is answered, and so is a workspace's file after a task. The other changes to
  a workspace may lose the last moments to a power cut, never part of one, as before.

### Files that are open

On Unix, the locks of a process on a file are gone as soon as it closes that file, whichever part of it opened it. Something
that read the first bytes of a live database would so take SQLite's locks away, and the next one to come from outside, a backup say, would
delete the write-ahead log that the server goes on writing to. So a database that may be open here is opened by SQLite alone, and what
`/admin/database` tells of a file is asked with a query. `db/plain.rs` is the only place that opens a database's file otherwise, for copies
and for what nobody uses yet, and refuses one that is open.

### Migrations

`migrations/platform/` and `migrations/workspace/` are applied each to its own kind of file. `migrations/*.sql` are those of 1.x:
none is added there any more, except for a 1.x that is still released, and then `split/tables.rs` has to say where it goes. The last
one, 0408, was in no release: `build.rs` leaves it out, so that going back makes a database that 1.2.0 knows.

`platform.db` migrates as the server starts. A workspace's file migrates when it is first opened, and the server opens all
of them once after it started, the ones used last first. All that a version adds to a file is one transaction. Before
that, the file is copied to `undo/<version>/`. `/healthz` answers 200 once the 20 workspaces used last were opened. It does
not if this version fails to migrate one of them, or most do not open: then the version is at fault, and a deploy goes back. A few
damaged files are not its fault, and no other version would open them. A file from a later version is refused.

### From 1.x, and back

1.x had everything in one database, `feedme.db`. `src/split` converts it when 2.x first opens the folder, and
[operations.md](operations.md#from-1x-to-2) says what that means for who runs a server.

1. It takes a lock that keeps other processes of 2.x out, and opens the old database so that nobody else can have it. It
   refuses, having written nothing, if somebody does, if there is a table or a column that it does not know, or if there
   is less than three times the size free on that volume.
2. In `split.tmp`, it makes a copy, and brings the copy to the last schema of 1.x.
3. From the copy it makes `platform.db` and the workspaces' files. One table, `split/tables.rs`, says where the rows of each go.
4. It reads the new files again, and compares them with the copy. For each table of 1.x, the number of rows and the sum of their
   hashes, over all the files, have to be the same. SQLite checks each file, its foreign keys and its search index. No
   row may be in the file of a workspace that is not its own.
5. It moves `workspaces/` to its place, and then `platform.db`. **That rename is the commit**: killed before it, everything
   starts over from the old database, which is as it was. Killed after it, only the next step is left.
6. `feedme.db` becomes `feedme.v1.db`, and a text takes its name, which makes a 1.x that is started there fail loudly.

The database may be in a folder with other things in it. feedme deletes, or moves into, only a folder with a file of its own
in it that says so (`db/ours.rs`), or an empty one, and refuses otherwise with nothing changed. So does a new instance beside a
`workspaces` that is somebody else's, and so do `undo`, `restore` and `forget`. Of the old databases, `forget` deletes those that a
`platform.db` says it was made of, the one in use or one in a folder `undone` of ours: by name, and by the time to the
millisecond at which each migration was applied. The others it only names.

Nothing is deleted. Ids stay, those of events included: a client goes on from the last id that it saw. From then on each
workspace counts its events for itself, so two may have the same id, in different files.

**Back** (`split/undo.rs`), it makes one database of 1.x from the files, with everything written since, and checks it in
the same way. In 1.x the events of all workspaces share one sequence. So those from before the conversion keep their ids,
and the ones since are numbered again, after the highest id of any file. A client that follows a workspace
through this is sent the events since the conversion once more, and misses none. The new `feedme.db` in its place is what decides
there. A table or column that a later 2.x adds stops it, until somebody says here where it goes in 1.x. A second project and a canvas
have no place there: with one of them, going back is refused, and without them it is as it was.

## What the tests hold on to

Most tests are of one module, beside the others in `tests/`. These are of promises to whoever runs feedme:

- **An upgrade loses nothing** (`tests/released.rs`). `tests/released/` has the databases made by the binary of each
  release, one file up to 1.x and the folder of them since 2.0.0, and what that binary answered while they were made.
  Today's code opens them, and every row and every answer has to be there still. The release after next cannot be made until this one is recorded:
  `scripts/record-release.py v1.0.0`.
- **A client of the last release goes on working** (the same file). The same requests are made to a new instance, through
  the API and MCP: a status, a field or a parameter that is gone fails, and more of them does not. What has to break is
  declared in `tests/released/breaking.txt`, with its reason.
- **What was answered is saved** (`tests/crash.rs`). The server is killed while agents write, and while it upgrades from each
  release, and a backup is made while they write. In `src/split` the conversion and the way back are ended after each of
  their steps, and started again.
- **The two kinds of files agree** (`tests/files.rs`): a decision whose task was cut short is finished once, a revocation holds
  when the workspace's file is stuck or damaged, and the others go on.

## Isolation

A workspace never sees or changes what is another's. `tests/isolation/` checks that on every route, tool and
command, with every parameter of each:

- **The list is not kept by hand.** Routes come from the router, what a handler reads from its signature in
  `src/`, tools from `tools/list`, commands from clap (`inventory.rs`). A form or tool with several actions is
  checked once for each.
- **Two sides hold the same things** (`sides.rs`): cards, claims, comments, pages, canvases, frames, versions, links, files,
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
