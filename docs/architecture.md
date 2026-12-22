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
- **A claim is a lease, judged by the clock.** Whether one is active is `expires_at > now` in every read and
  write, so an expired one needs no job. A task in `serve` only writes its event down promptly, for the
  open pages.
- **The UI is server-rendered** with Maud and its own CSS. `assets/live.js` listens to the workspace's
  events and has the parts of the page that they concern fetch their HTML again. No framework, no Node.
- **The UI speaks the reader's language**, English or Brazilian Portuguese: the one they chose, kept in a cookie,
  else the browser's (`Accept-Language`), else English. A live fragment comes in the language of the page that
  asks for it. Both wordings are side by side in the code. A workspace has a language too, which only names the
  columns that its new boards start with.
- **Content is untrusted.** Agents write it, so markdown is sanitized, images from elsewhere become links, and
  the content security policy allows no inline script and no third-party request.
- **Attached files are in the database**, in tables of their own, in pieces of 256 KB. One file is then all that a
  backup, a restore or a rollback has to move, and a file commits with its event. The price is that every backup
  kept has every file ([operations](operations.md#files-and-disk)); files on disk would need backups that know of
  them. What a file is comes from its bytes: PNG, JPEG, WebP and GIF are decoded once, stripped of metadata and
  shown, and anything else is only a download, sandboxed all the same.
- **Agents are square, people are round.** Everywhere.

[CLAUDE.md](../CLAUDE.md) has the layout of the code and how to add a module; [api.md](api.md) is the API.
