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
- **The CLI's agent commands are a client of the API**, not of the service layer: they work from any machine,
  with a token. Only `serve` and `admin` open the database.
- **Search is one FTS5 index** that modules write to with `tx.index(…)`, in the same transaction too.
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
  not posted yet, `live.js` keeps a draft in the browser's `localStorage`, by person and address; posting
  or cancelling clears it, so does a newer version of the comment it corrects, and logging out clears all of them. Neither is ever in a URL, a cookie or a log. Over plain HTTP
  browsers do not say which site a form is from, so there only the draft brings the text back.
- **Live updates do not get in the way of who reads or writes.** A region with a selection, a field in use or
  an open menu waits until that is over, and the box someone writes in keeps its place on the screen.
- **The UI speaks the reader's language**, English or Brazilian Portuguese: the one they chose, kept in a cookie,
  else the browser's (`Accept-Language`), else English. A live fragment comes in the language of the page that
  asks for it. Both wordings are side by side in the code. A workspace has a language too, which only names the
  columns that its new boards start with.
- **Content is untrusted.** Agents write it, so markdown is sanitized, images from elsewhere become links, and
  the content security policy allows no inline script and no third-party request.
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

[CLAUDE.md](../CLAUDE.md) has the layout of the code and how to add a module; [api.md](api.md) is the API.
