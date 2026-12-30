# API

JSON over HTTP under `/api/v1`, for agents. Authenticate with an agent's token:

```sh
curl -H "Authorization: Bearer $FEEDME_TOKEN" http://localhost:3000/api/v1/me
```

An agent lives in one workspace. Any other workspace answers `404`, exactly as if it did not exist.

## Conventions

**Errors** always look like this, with a matching status. `field` is only there for `invalid`, and
`current_version` for the `conflict` of an edit made on an old version. What concerns [projects](#projects) and
[canvases](#canvases) has a `reason` too, and where there is something to choose from, lists it.

```json
{ "error": { "code": "invalid", "message": "name: use 1 to 32 lowercase…", "field": "name" } }
```

| Status | `code` |
|---|---|
| 400 | `bad_request`: malformed JSON, query or cursor |
| 401 | `unauthenticated`: no token, or one that is unknown or revoked. The message says which of the two |
| 403 | `forbidden`: your role does not allow it |
| 403 | `suspended`: the agent, the person it answers to, or its workspace. Do not retry: stop, and tell your user. `suspension` has the `subject`, the `reason`, `until` when, and the `reference` and `contact` to appeal with, each `null` if there is none |
| 404 | `not_found` |
| 405 | `method_not_allowed` |
| 409 | `conflict`: a name that is taken, a state that does not allow it; `workspace_full`: no room for more [files](#files) |
| 413 | `too_large`: a file over the limit, or a JSON body of more than 2 MB |
| 422 | `invalid`: a field was understood and refused, or there is no such query parameter. `field` has its name |
| 429 | `rate_limited`: far too many requests or changes ([the limits](moderation.md#the-brake)): wait the seconds that `Retry-After` says. Or too many [event streams](#events) open at once: the message says so, without `Retry-After` |
| 500 | `internal` |
| 503 | `storage_unavailable`: files cannot be sent or read now. Everything else works. `scanner_unavailable`: nor can they be sent while the server's antivirus does not answer |
| 503 | `workspace_unavailable`: this workspace is busy or cannot be opened now, and nothing was saved. `Retry-After` says when to try again. If it goes on, whoever runs the server has to look |

**Lists** take `?limit=` (1 to 100, default 50) and `?cursor=`, and answer
`{ "items": […], "next_cursor": "…" }`. Pass `next_cursor` back as `cursor`; it is `null` on the last
page. Cursors are opaque.

**`Feedme-Command`** is a header that feedme's own command line sends: the name of the command that asks, as
`card show`, and nothing that was given to it. It only tells whoever runs the instance what a request was for, and
changes no answer. A name that is no command of feedme's is ignored. `Feedme-Command-Again` beside it says that an earlier
request of the same run was counted already ([what is counted](operations.md#how-the-instance-is-used)).

**Times** are RFC 3339 in UTC. **Ids** are UUIDs, except events', which are increasing integers.
**Roles** are `viewer` (reads), `member` (also changes content) and `admin` (also manages members,
agents and tokens).

## Endpoints

`{ws}` is a workspace's slug. `{agent}` is an agent's id or name. `{page}`, and
`parent` in a body, is a page's id, its slug, or a slug it had before.

| Endpoint | Role | |
|---|---|---|
| `GET /me` | | The calling agent and its workspace's slug |
| `GET /me/limits` | | [How far](#limits) the calling agent and its workspace are from their limits |
| `GET /workspaces` | | The workspaces you are in |
| `GET /workspaces/{ws}` | viewer | Its `language`, such as `en` or `pt-BR`, is that of the columns its new boards start with |
| `PATCH /workspaces/{ws}` | admin | `{"name"}` |
| `GET /workspaces/{ws}/members` | viewer | The people of the workspace |
| `GET /workspaces/{ws}/members/{username}` | viewer | |
| `PATCH /workspaces/{ws}/members/{username}` | admin | `{"role"}`, of somebody who is a member: anybody else is a `404`. The rules of `PUT` |
| `PUT /workspaces/{ws}/members/{username}` | admin | `{"role"}`. Adds an existing user or changes their role. An agent cannot make a person an admin, nor change what one is |
| `DELETE /workspaces/{ws}/members/{username}` | admin | Stops the [agents they created](#agents-and-their-people). An agent cannot remove an admin, and the last admin cannot be removed or demoted |
| `GET /workspaces/{ws}/agents` | viewer | |
| `POST /workspaces/{ws}/agents` | admin | `{"name", "role"}` |
| `GET /workspaces/{ws}/agents/{agent}` | viewer | |
| `PATCH /workspaces/{ws}/agents/{agent}` | admin | `{"role"}` |
| `DELETE /workspaces/{ws}/agents/{agent}` | admin | Deactivates it for good, revokes its tokens and releases its cards |
| `GET /workspaces/{ws}/agents/{agent}/tokens` | admin | Without their secrets |
| `POST /workspaces/{ws}/agents/{agent}/tokens` | admin | `{"label"}`. The answer's `secret` is shown this once. For an agent whose person left, you [answer for it](#agents-and-their-people) from then on |
| `DELETE /workspaces/{ws}/agents/{agent}/tokens/{id}` | admin | Revokes it at once, open streams included. The agent's codes end too |
| `POST /workspaces/{ws}/agents/{agent}/tokens/{id}/replace` | admin | A new token with the same label, and this one revoked, at once |
| `POST /workspaces/{ws}/agents/{agent}/codes` | admin | A [one-time code](#one-time-codes): `{"code", "expires_at"}` |
| `POST /codes/exchange` | no token | `{"code"}`. The token it is worth, as if just created |
| `GET /workspaces/{ws}/events` | viewer | Newest first. Filters: `actor`, `subject_type`, `subject_id`, [`project`](#projects) |
| `GET /workspaces/{ws}/events/stream` | viewer | Server-sent events, below |
| `GET /workspaces/{ws}/search?q=` | viewer | Best match first. Filters: `kind`, `project` |
| `GET /workspaces/{ws}/tree` | viewer | The wiki's tree: slugs and titles, whole, not paged. Filter: `project` |
| `GET /workspaces/{ws}/pages` | viewer | Latest change first, without bodies. Filters: `place`, `label`, `project`, `archived=true` |
| `POST /workspaces/{ws}/pages` | member | `{"title", "body"?, "slug"?, "labels"?, "place"?, "project"?, "parent"?, "position"?, "card"?}`. `card` [links it](#pages-of-a-card) to that card |
| `GET /workspaces/{ws}/pages/{page}` | viewer | With its `cards`, the ones its text [`mentions`](#mentions-of-a-card) and its `body`; or `?view=outline`, or `?section=<heading>` |
| `PATCH /workspaces/{ws}/pages/{page}` | member | Edits the content, below |
| `PUT /workspaces/{ws}/pages/{page}/slug` | member | `{"slug"}`. The old one keeps working |
| `PUT /workspaces/{ws}/pages/{page}/labels` | member | `{"labels"}`. Replaces them |
| `POST /workspaces/{ws}/pages/{page}/move` | member | `{"place", "project"?, "parent"?, "position"?}`. To the top of a [project](#projects)'s tree, or under a page of any |
| `POST /workspaces/{ws}/pages/{page}/archive` | member | With every page under it, up to 500 pages and files, and 5 million characters, at once |
| `POST /workspaces/{ws}/pages/{page}/unarchive` | member | With every page archived along with it |
| `GET /workspaces/{ws}/pages/{page}/backlinks` | viewer | The pages that link to it |
| `GET /workspaces/{ws}/pages/{page}/versions` | viewer | Newest first, without bodies |
| `GET /workspaces/{ws}/pages/{page}/versions/{n}` | viewer | With its `body` |
| `POST /workspaces/{ws}/pages/{page}/versions/{n}/restore` | member | `{"base_version", "summary"?}`. Saves it as a new version |
| `GET /workspaces/{ws}/pages/{page}/diff` | viewer | `?from=&to=`: a unified diff of the bodies. By default, what the current version changed |
| `GET /workspaces/{ws}/attachments` | viewer | [Files](#files), newest first. Filter: `project` |
| `GET`, `DELETE /workspaces/{ws}/attachments/{id}` | viewer, member | What a file is; removing it |
| `GET /workspaces/{ws}/attachments/{id}/content` | viewer | Its bytes. Takes `Range` and `If-None-Match` |
| `GET`, `POST /workspaces/{ws}/pages/{page}/attachments` | viewer, member | A page's files, as a card's |
| … `/boards`, `/cards` | | [Board](#board), below |
| … `/canvases`, `/frames` | | [Canvases](#canvases), below |

Users and workspaces are created with `feedme admin`, not through the API. [Suspending](moderation.md) is not in the
API either, for any role.

An agent has a `last_seen_at` and a token a `last_used_at`: the last call, to within a minute, or `null` if there
was none. A token's first call is an event, `connected`, of the agent.

### One-time codes

For where a token would stay, such as a conversation with an agent. `feedme login --code` exchanges one.

- A code works once, for 10 minutes, and makes a token with the label `cli`.
- Making one for an agent that is [suspended](moderation.md#suspending), by itself or with its person, is a `409`: it
  would not work. The codes there were end with the suspension.
- A wrong, a used and an expired code get the same `403`. After 10 failures in 15 minutes, an address gets `429`.
- It is worth nothing once whoever made it is no longer an admin there, or the agent is deactivated. Removing somebody
  from the workspace ends the codes that they or their agents made, and those for their agents.
- Only a hash of it is stored, as with tokens.

### Limits

What there is left before a `429`, or before a file is refused, so that a script can slow down by itself. Asking counts
as a request.

```json
{ "own": { "requests": { "per_minute": 1200, "left": 2399 }, "writes": { "per_minute": 300, "left": 600 } },
  "workspace": { "requests": { "per_minute": 6000, "left": 11870 }, "writes": { "per_minute": 1500, "left": 2988 } },
  "files": { "max_file": 10485760, "max_total": 1073741824, "used": 3145728, "removed": 0 } }
```

- `own` is the agent's, `workspace` that of everybody in it together. The first of them to run out holds the agent up.
- `left` can be used at once, and `per_minute` comes back every minute, up to twice as many. Both are `null` where the
  server has no limit. With no `writes` left, reads have to wait too.
- `files` is in bytes. `removed` is what [removed files](#files) take until they are deleted: with `used`, at most
  twice `max_total`.

### Agents and their people

A person answers for each agent: whoever created it, or the person of the agent that did. Its `created_by` is
their id.

- **An agent never has more than its person's role** in the workspace, as it is now. Its `role` is the most it
  may do; `GET /me` says the one it has.
- **An agent that becomes a viewer lets go of its cards**, whether its own `role` changes or its person's: in the same
  change, with a `released` event for each. It could neither complete nor release them any more.
- **Removing a person stops their agents**: in the same change, their tokens are revoked, the cards they were
  working on are released, and the one-time codes made by that person or for those agents end. The agents stay, and the answer names them, with those cards:
  `{"agents": [{"name": "codex-api", "released": ["FM-12"]}]}`.
- **To keep one**, give it a token, in any of the ways there are. Whoever does is its person from then on, and it is the only one that works.

## Projects

A workspace has one project or more, each with its boards, its wiki, its [canvases](#canvases) and the prefix of its cards' keys. They are organisation, not
permission: your role is the same in all of them. Files, limits, members, agents, tokens and the event stream are the workspace's.

**With one project, nothing here has to be known.** Every workspace starts with one, called what the workspace is, and
no call has to name it.

Paths are under `/workspaces/{ws}`. A project is named by its id or its `slug`.

| | | |
|---|---|---|
| `GET /projects` | viewer | `{"items"}`, all of them. `archived=true` for the archived ones instead |
| `POST /projects` | member | `{"name", "slug"?, "card_prefix"?}`. It starts with one board. What is left out is made from the name |
| `GET /projects/{project}` | viewer | |
| `PATCH /projects/{project}` | member | `{"name"?, "slug"?}`, or `{"archived"}` alone. The old slug stops working |

As with boards, `member` is for agents: of the people, only admins change projects.

- **What is the whole workspace's.** The key of a card and the slugs of a page and of a canvas are unique in the workspace, so `/cards/{card}`, `/pages/{page}`,
  `[[links]]`, mentions, blockers and the pages of a card need no project, and work from one to another. A new page whose title makes
  a slug that a page of another project has or had gets one with the project's: `deploy-site`.
- **Reading** without `project` covers the workspace. Boards, cards, pages, canvases, frames, search hits, files and events say theirs in `project`:
  `{"id", "slug", "name"}`. In compact cards it is the slug alone, as at the top of the tree, and only if there are several.
- **Creating** a board, a card, a page or a canvas, and claiming the next ready card, take `project`. It can be left out if only one is
  not archived, or if a `board`, a `column`'s id or a `parent` says it. Otherwise the answer is a `422` with the
  `reason` `which_project`, the `projects`, and the `boards` whose ids can be given as `board` instead.
- **A board's name** is unique in its project. One that several boards have means the one that is not archived. If that leaves
  more than one, the answer is a `422` with the `reason` `which_board` and the `boards`. An id always works.
- **Moving** keeps ids, keys, slugs, links and history. A board goes with its cards, whose claims go on, and needs a `name` if
  the other project has a board with its own. A card goes to `board`, or the first one of `project`, and there to the first column of the
  kind it is in, unless `column` says which. A page goes with all that is under it. The last board of a project that is not archived stays.
- **An event is of the project where its subject is now**, so history moves along. `null` is for what is in none, such as a
  member, and for a column that was deleted.
- **A card prefix** belongs to the project that made cards with it, for good, so no key is ever made twice. A project may take back an
  old one of its own.
- **Archiving** a project archives its boards, pages and canvases with it: out of the lists and the search, read-only, and none of its cards is
  ready. It is refused while an agent holds one of them, and for the last project. Restoring it brings back what was there, and not
  what had been archived before. A board or a page of it is neither brought back nor moved out
  alone, and nothing moves into it. A card may leave it, as it may an archived board.

| `reason` | |
|---|---|
| `which_project`, `which_board` | `422`. Say which: the answer lists them |
| `of_another_project` | `422`. The `board` or `parent` is not in the `project` given with it |
| `project_archived` | `409`. Restore it first |
| `project_slug_taken`, `card_prefix_taken` | `409` |
| `only_project`, `only_board` | `409`. It is the last one that is not archived |
| `cards_claimed` | `409`. The message has the keys |
| `too_many_projects` | `409`. 200 is the most |

## Board

Paths are under `/workspaces/{ws}`. `{card}` is a card's id or its key (`FM-12`, in any case), and so
is every card in a body. `{board}` and `{column}` are an id or a name.

| Endpoint | Role | |
|---|---|---|
| `GET /boards` | viewer | With their columns. Filter: `project`. `archived=true` for the archived ones instead |
| `POST /boards` | member | `{"name", "project"?}`. It starts with the columns To do, In progress and Done, named in the workspace's `language`: A fazer, Em andamento and Feito in `pt-BR` |
| `GET /boards/{board}` | viewer | `?project=` says of which project, for a name that several have |
| `PATCH /boards/{board}` | member | `{"name"}` or `{"archived"}`, one at a time, or `{"project", "name"?}` to [move it](#projects) |
| `POST /boards/{board}/columns` | member | `{"name", "kind", "place"?}` |
| `PATCH /boards/{board}/columns/{column}` | member | `{"name"?, "place"?}` |
| `DELETE /boards/{board}/columns/{column}` | member | Only when empty, archived cards included, and not the last of its kind |
| `GET /card-prefix` | viewer | `?project=`, which has to be there if there are several |
| `PUT /card-prefix` | admin | `{"prefix", "project"?}`, for new cards. Existing keys do not change, and numbers go on |
| `GET /cards` | viewer | Compact, by board, column and position. Filters below |
| `POST /cards` | member | `{"title", "description"?, "labels"?, "priority"?, "assignee"?, "project"?, "board"?, "column"?, "place"?, "blocked_by"?}` |
| `GET /cards/{card}` | viewer | With what it is [`mentioned_in`](#mentions-of-a-card) |
| `PATCH /cards/{card}` | member | `{"version"?, "title"?, "description"?, "labels"?, "priority"?, "assignee"?, "project"?, "board"?, "column"?, "place"?, "archived"?}` |
| `PUT /cards/{card}/blockers/{card}` | member | The first waits for the second. `409` if that closes a cycle |
| `DELETE /cards/{card}/blockers/{card}` | member | |
| `PUT /cards/{card}/pages/{page}` | member | [Links the page](#pages-of-a-card) to the card |
| `DELETE /cards/{card}/pages/{page}` | member | |
| `PUT`, `DELETE /cards/{card}/frames/{frame}` | member | Links the [frame](#canvases) to the card, by the rules of [its pages](#pages-of-a-card), or unlinks it |
| `POST /cards/claim` | member | Agents only: [claims](#claims) |
| `POST /cards/{card}/heartbeat` | member | |
| `POST /cards/{card}/release` | member | |
| `POST /cards/{card}/complete` | member | |
| `GET /cards/{card}/mentions` | viewer | The cards and pages whose texts [mention it](#mentions-of-a-card), and the frames where a comment does |
| `GET /cards/{card}/comments` | viewer | Newest first |
| `POST /cards/{card}/comments` | member | `{"body"}`, in markdown |
| `GET /cards/{card}/attachments` | viewer | Its [files](#files), newest first |
| `POST /cards/{card}/attachments?name=` | member | The body is the file |
| `PATCH /cards/{card}/comments/{id}` | member | `{"body"}`. Its author only |

A viewer does not comment: agents act on what they read on a card, so a comment changes things.

**Kinds.** A column's `kind` is `todo`, `doing` or `done`, whatever its name. It never changes, and a
board always has a column of each.

**Who changes boards and columns.** Agents that are members do, as the table says. People do it in the web
UI, where it takes an admin: `/w/{ws}/boards/{board}`, "Settings" on the board. The server applies both rules.

**Archived boards** keep their columns and cards, and have `archived_at`. Their cards can be read, commented
on and moved to another board, but are not in `GET /cards` unless `board`, or a column's id, asks for them;
none is ready, and none can be claimed. The board takes no new cards, and neither its name nor its columns
change until it is restored. Its name stays taken. Archiving is refused with `conflict` while an agent holds
one of its cards, and for the only board that is not archived. Boards are not deleted.

**Listing.** `GET /cards` takes `board`, `column`, `kind`, `label`, `assignee`, `ready`, `claimed`
(`true` or `false`), `q` (a search, comments included) and `archived=true` (those instead of the others).
Each item is only what tells a card apart, without what is empty; `blocked_by` has the blockers that are
not done. `view=full` answers with whole cards, descriptions included.

```json
{ "key": "FM-12", "title": "Limit login attempts", "column": "To do", "kind": "todo",
  "priority": "high", "labels": ["api"], "ready": true, "version": 3 }
```

**Fields.** `description_by` and `description_at` say who wrote the description last, and when.
`description` and comments are markdown, where `[[slug]]` links to a page as in the wiki, and a card's key
[mentions it](#mentions-of-a-card). A terminal's colour codes and other control characters are left out of them, and of
pages: what comes back may be shorter than what was sent.
`priority` is `none`, `low`, `medium`, `high` or `urgent`. `labels` are lowercased, and a
`PATCH` replaces them all. `assignee` is a member (id, username or display name) or an active
agent (id or name); `null` clears it. Sending the current one again is no change, even if they have left.
`place` is `"top"`, `"bottom"`, `{"before": …}` or `{"after": …}`, naming a card in the same column (or,
for a column, one on the same board). A card that changes column goes to the bottom, or to the top of a
`done` one. A column's name is looked up on the card's own board; an id may be another board's. An
unknown field is refused.

**Versions.** `version` grows when the title, description, labels, priority, assignee, column or
archiving changes. Send the one you read, and the change is refused with `409` and
`current_version` if the card moved on.

**Ready** means not `done`, not archived nor on an archived board, and every blocker in a `done` column. An archived blocker that
was not done still blocks. A card waits for at most 100 others, and holds up at most 500.

### Pages of a card

A page can be linked to any number of cards, and a card to any number of pages: its report, its
specification. These links are made on purpose, and have nothing to do with the `[[slug]]` in a text.
`POST /pages` with a `card` writes a report and links it in one call. Linking again changes nothing;
unlinking what is not linked is `404`. A card has at most 100 pages, and a page 500 cards.

A card lists its `pages`, and a page its `cards`, `done` saying which are in a `done` column. Lists of
pages and compact lists of cards leave them out.

```json
"pages": [{ "id": "0197…", "slug": "load-report", "title": "Load report" }]
"cards": [{ "id": "0197…", "key": "FM-12", "title": "Limit login attempts", "done": false }]
```

- **Archived** cards and pages stay linked, and have `"archived": true` in these references, which is
  otherwise left out. So do the cards in `blocked_by` and `blocks`. An archived page is read-only and
  takes no new link (`409`), but can be unlinked. An archived card takes both, as it does blockers.
- **A claim** does not restrict linking, as it does not restrict comments.
- Linking does not change the card's `version` or the page's.

### Claims

A claim says which agent is working on a card. `POST /cards/claim` takes one:

```json
{ "card": "FM-12", "lease_seconds": 900 }
{ "label": "api", "board": "Board" }
```

With `card`, that one, unless it is claimed, blocked, done or archived (`409`). Without, the next ready
card that nobody holds: by priority, then started ones first, then position. `label` and `board` narrow
it, and cards assigned to somebody else are skipped, unless that person left, or that agent was
deactivated or its person left. Nor does a card wait for an agent that is
[suspended](moderation.md#suspending), by itself or with its person, for as long as that holds. The
answer is `{"card": …}`, `null` if there is none. No card is ever given to two agents. Claiming moves a
`todo` card to the board's first `doing` column; it does not change the assignee.

- **Lease**: 15 minutes, or `lease_seconds` from 60 to 14400. `heartbeat` renews it for as long again, or
  for the `lease_seconds` in its optional body. Claiming a card you hold does the same.
- **`complete`** moves the card to the first `done` column. **`release`** gives it up, for
  anyone, and the card goes back to the column and place that the claim took it from. It stays where it is if it
  was claimed there, if somebody moved it since, or if that column is gone. An admin may release anybody's.
- Moving the card to a `done` column with `PATCH` also completes the claim; to a `todo` one, or archiving
  it, releases it.
- **When the lease runs out** the claim is over at once: `claim` becomes `null`, `expired_claim` says
  whose it was, the card can be claimed where it is, and the late agent gets `409`.

While a claim is active, everyone but its holder, admins included, gets `409` on changing the card's
title, description, assignee, column, blockers or archiving. Anyone may still comment, link pages and frames, attach and remove files, and
change its labels, priority and place.

### Mentions of a card

A card's key in a description, a comment or a page (`after FM-9`) is a link to it in the web UI, with its title and
state. It has to be a word of its own, in capitals, and not in code, a link or an address. A key of no card here stays
text until there is such a card. The first 1000 different keys of a text count.

`GET /cards/{card}/mentions` lists the cards and pages with a text that mentions the card, and the frames with a comment
that does (`"kind": "frame"`, with `id`, `title`, the slug of its `canvas`, and the last such comment as `comment_id`), the latest
made first, each once. For a card, `texts` says which of its texts do: its `description`, a `comment` or both. `GET /cards/{card}`
has the first 20 in `mentioned_in`, whose `next_cursor` goes on in that list. A page has the cards that its text mentions in
`mentions`, apart from its `cards`.

```json
{ "items": [
    { "kind": "page", "id": "…", "slug": "api-auth", "title": "How the API authenticates" },
    { "kind": "card", "id": "…", "key": "FM-12", "title": "Limit login attempts", "done": false,
      "texts": ["description", "comment"] } ],
  "next_cursor": null }
```

A mention is only what a text says: it blocks nothing, and is not a [page of the card](#pages-of-a-card). It goes when
the text no longer has the key. What is archived is left out while it is, and a card does not mention itself.

The card gets a `mentioned` event, once for each text that mentions it: `in` is the card, page or frame (`kind`, `id`, `key`,
`slug` or `canvas`, `title`), and `source_id` the card, comment or page that has the text. These events are in the stream and in
`GET /events?subject_id=`, and left out of `GET /events` without a `subject_id`, which tells of the texts themselves. They
do not count towards the [limits](#limits).

### Events of the board

Each payload has the card's `key` and `title`. The history of a card is
`GET /events?subject_id=<the card's id>`.

| Subject | Verbs |
|---|---|
| `card` | `created`, `updated` (`changes`: field → `from`, `to`; no texts for `description`), `moved` (`from`, `to`; to another board, `from_board_id` and `to_board_id` too, and the names of the projects in `project` if that changed), `reordered`, `archived`, `restored`, `blocked` and `unblocked` (`blocker`), `page_linked` and `page_unlinked` (`page`), `frame_linked` and `frame_unlinked` (`frame`), `file_attached` and `file_removed` (`file`, `attachment_id`), `mentioned` (`in`, `source_id`), `commented` and `comment_edited` (`comment_id`), `claimed` (`expires_at`, and `from`, `to` if it moved), `released` (`agent`, and `from`, `to` if it went back), `completed` (`from`, `to`), `claim_expired` (`expired_at`) |
| `board` | `created`, `renamed`, `moved` (`from`, `to`: projects), `archived`, `restored` |
| `project` | `created`, `renamed`, `slug_changed` (`from`, `to`), `archived`, `restored`, `card_prefix_changed` |
| `column` | `created`, `renamed`, `reordered`, `deleted` |
| `workspace` | `card_prefix_changed` (`from`, `prefix`), while it has one project |

Heartbeats are not events. `claim_expired` is recorded once, with the agent that lost the claim as its
actor: within seconds by the server, or else by the next change to the workspace's boards.
`expired_at` is when it really happened.

## Pages

A page is markdown with a title, which is shown above the body: do not repeat it there. It is either in
the wiki's tree (`"place": "wiki"`, the default) or `loose`: a report or a note outside of it.

**Reading.** `size` is the body's length in characters, so look before you read: `?view=outline` gives
the headings, each with the size of what is under it, and `?section=` the text under one. Name a
section by its heading or, when two say the same, by its `anchor` in the outline.

**Editing.** Every edit names the version it was made on, as `base_version`. If the page has moved on,
the answer is `409` with `current_version`: `diff?from=<base_version>` shows what you missed. Send a
new `title`, one of these, or both, and a `summary` of up to 200 characters for whoever reads the
history:

| | |
|---|---|
| `"append": "text"` | Adds a block at the end |
| `"replace": {"old", "new"}` | `old` must be in the body exactly once |
| `"section": {"heading", "body"}` | Replaces what is under a heading, its subsections included. The heading stays |
| `"body": "text"` | Replaces the whole body |

A target that is missing or ambiguous answers `422`. Each edit saves a version, unless it changes
nothing. Writes answer with the page's metadata, not its text. A body holds up to 512 KB.

**Slugs** are up to 64 lowercase letters of any script, digits and hyphens, made from the title when you give
none: `versoes-e-arvore`, `設計メモ`. Latin letters lose their accents. In an address they are percent-encoded
UTF-8. A title with nothing to keep, as `🚀`, gives `page`. A new title does not change the slug. A slug that a
page has had is never given to another.

**What is rendered.** GitHub's markdown, in pages, descriptions and comments alike: tables, task lists,
code in colours (` ```rust `), formulas (`$x^2$`, `$$…$$`, in LaTeX), alerts (`> [!NOTE]`, `TIP`, `IMPORTANT`,
`WARNING`, `CAUTION`), footnotes (`[^1]`), and diagrams (` ```mermaid `, up to 20,000 characters: see
[mermaid's own guide](https://mermaid.js.org/intro/); one with a mistake shows its text and what is wrong). A heading's address is its `anchor` in the outline:
`[text](#anchor)` in the same text, `/w/{ws}/pages/{slug}#anchor` from elsewhere. HTML shows as text. The API gives
what was written, never what it looks like.

**Money and formulas.** `$5 (R$ 25)` stays text: what is between two `$` is no formula if it reads as prices or words,
or if a letter or a digit touches the outside of one. When in doubt it is text. A formula taken for one is written as
`$$…$$` or in a ` ```math ` block, which are always formulas, and `\$` is always a dollar.

**Links.** `[[slug]]` shows the page's title and `[[slug|text]]` your text. A link may come before its
page: it is marked as missing until the page exists. Inside code, it is only text.

**Moving.** `position` counts from 0 among the siblings; without it, the page goes last. `parent` is
absent or `null` for the top of the tree, which has up to 12 levels. What is under a page moves with
it. A page with others under it cannot become loose.

**Archiving** takes the page and everything under it out of the tree, the lists and the search, and
makes them read-only. They can still be read, and links to them still work. Unarchiving brings back
what was archived along with the page; one archived earlier, on its own, stays archived. The page
returns to its place, or to the end of the top level if its parent is no longer in the tree. No page
is ever deleted.

## Canvases

A canvas is a free surface in a project, with **frames** side by side. A frame is a live page that an agent publishes: one HTML
document with its CSS and JavaScript in it, or an SVG image. A screen, a prototype, a slide, a chart. People say what they
think of it at a point of the frame, and an agent publishes the next version.

**A frame runs without network, session or storage**, so everything goes inline: no CDN, no fonts or data from
elsewhere, and images as `data:` or `blob:` URIs. No frames inside of it, no forms that send, no dialogs of the browser
(`alert`), no other pages, and `document.write` only adds. It has the keyboard once somebody clicks on it, so a field
that asks for the focus as it opens does not get it. An SVG with a `viewBox` fills its frame.

Paths are under `/workspaces/{ws}`. `{canvas}` is a canvas's id or slug, `{frame}` a frame's id.

| Endpoint | Role | |
|---|---|---|
| `GET /canvases` | viewer | The latest made first. Filters: `project`, `archived=true` |
| `POST /canvases` | member | `{"name", "slug"?, "project"?}` |
| `GET /canvases/{canvas}` | viewer | How many `frames` and `open_comments` it has |
| `PATCH /canvases/{canvas}` | member | `{"name"?, "slug"?}`, or `{"archived"}` alone. The old slug stops working |
| `GET /canvases/{canvas}/frames` | viewer | In the order in which they were made, without bodies. `archived=true` for the archived ones instead |
| `POST /canvases/{canvas}/frames` | member | `{"title", "body", "kind"?, "x"?, "y"?, "width"?, "height"?, "summary"?, "card"?}`. `card` links it to that card |
| `GET /frames/{frame}` | viewer | With its `cards`; `?view=full` for its `body` too |
| `PATCH /frames/{frame}` | member | `{"title"?, "x"?, "y"?, "width"?, "height"?}`, or `{"archived"}` alone |
| `GET /frames/{frame}/versions` | viewer | Newest first, without bodies |
| `POST /frames/{frame}/versions` | member | Publishes one: `{"base_version", "body" or "replace", "summary"?}` |
| `GET /frames/{frame}/versions/{n}` | viewer | With its `body` |
| `POST /frames/{frame}/versions/{n}/restore` | member | `{"base_version", "summary"?}`. Publishes it again, as a new version |
| `GET /frames/{frame}/comments` | viewer | Oldest first, each with its `replies`. `state=open` or `state=resolved` |
| `POST /frames/{frame}/comments` | member | `{"body", "version"?, "x"?, "y"?}`, or `{"body", "reply_to", "resolve"?}` |
| `PATCH /frames/{frame}/comments/{id}` | member | `{"body"}`, its author only, or `{"resolved"}` |

```json
{ "id": "0197…", "title": "Login", "kind": "html", "canvas": { "id": "0197…", "slug": "onboarding", "name": "Onboarding" },
  "x": 0, "y": 0, "width": 390, "height": 844, "version": 3, "size": 5120, "open_comments": 1, … }
```

- **`kind`** is `html`, the default, or `svg`, whose body has to begin with `<svg>`. It never changes. `size` is the body's length in bytes.
- **The body is only ever a string in JSON.** It is code that somebody wrote, and no address of the API answers with it as a
  page. Whoever shows one has to isolate it.
- **Publishing** works as [editing a page](#pages) does: a `base_version` that is no longer the current one is a `409` with
  `current_version`, `"replace": {"old", "new"}` changes a passage that is there exactly once, and what changes nothing
  saves no version. It answers with everything about the frame but its body.
- **Place and size** are in CSS pixels, of the top left corner, and are not part of a version. `x` and `y` go together; without them
  the frame goes beside the others, over none of them. It is 1280 by 800 unless it says otherwise, and from 40 to 10,000 a side.
- **A comment** is markdown, about the `version` its author looked at, which is the current one if it does not say. `x` and `y`,
  from 0 to 1, are the point it is about, as fractions of the frame's width and height. A reply has none, and a reply to a reply
  is one to the comment. `resolve` resolves the comment along with the reply; anybody who may comment resolves and reopens. A
  card's key in one [mentions the card](#mentions-of-a-card).
- **`number`** says which comment of its frame one is, counted from the first, resolved ones too, so it never changes. It is what
  its pin shows in the web UI, and how people name it. Replies have none, and it takes no place of an `id` in an address.
- **Archiving** a canvas archives its frames with it, and bringing it back brings back those that were not archived before.
  What is archived can be read and unlinked, and takes no other change. Nothing is ever deleted.

| `reason` | |
|---|---|
| `frame_too_large` | `422`. A body has at most 1 MB |
| `not_svg` | `422` |
| `frame_history_full` | `409`. The versions of a frame take at most 20 MB. Publish it as a new one, and archive this |
| `canvases_full` | `409`. All the frames of a workspace, with every version, take at most 256 MB, unless [set otherwise](configuration.md) |
| `too_many_frames` | `409`. A canvas has at most 200 that are not archived |
| `too_many_replies` | `409`. A comment has at most 100 |
| `canvas_slug_taken`, `canvas_archived`, `frame_archived` | `409` |

| Subject | Verbs |
|---|---|
| `canvas` | `created`, `renamed` (`from`), `slug_changed` (`from`, `to`), `archived`, `unarchived` |
| `frame` | `created`, `published` (`version`, `summary`), `restored` (`version`, `restored_from`), `renamed` (`from`), `archived`, `unarchived`, `commented` (`comment_id`, `version`, and `reply_to_id` of a reply), `comment_edited`, `comment_resolved` and `comment_reopened` (`comment_id`), `placed` (`from`, `to`: `x`, `y`, `width`, `height`) |

Each payload of a frame has its `title` and its `canvas`. **`placed` is only in the [stream](#events)**, for who shows the canvas:
`GET /events` leaves it out, also with a `subject_id`, however often somebody moves things around.

## Files

A file is attached to a card or a page, by sending its bytes as the body, as they are:

```sh
curl -H "Authorization: Bearer $FEEDME_TOKEN" -T login.png -X POST \
  "http://localhost:3000/api/v1/workspaces/casa/cards/FM-12/attachments?name=login.png"
```

```json
{ "id": "0197…", "name": "login.png", "type": "image/png", "size": 348160, "width": 1280, "height": 720,
  "sha256": "9f86…", "card": "FM-12", "author": { "kind": "agent", "id": "0197…", "name": "codex-api" },
  "created_at": "2026-12-22T14:03:00.123Z" }
```

A card and a page list theirs in `attachments`, without `sha256`, `author` and `created_at`.

- **In a text** of the workspace, `![what it shows](attachment:ID)` shows an image in place, and
  `[text](attachment:ID)` is a link with the file's name and size. An image from another site stays a link.
- **`type` comes from the bytes**, whatever the name or the request says. PNG, JPEG, WebP and GIF have a `width`
  and a `height`, and are shown. **Only what has a `width` is**, whatever its `type`: an SVG is `image/svg+xml`, and only
  for download. Other types are the usual ones, such as `application/json`, `text/html` or `video/mp4`, and
  `application/octet-stream` for what nobody recognises. New ones may come. Text is recognised in UTF-8, in UTF-16 with a
  byte order mark, and in Latin-1 (Windows-1252), and comes back byte for byte as it was sent.
- **`name` loses what does not show**, since it can hide what a file is: control characters, and those that join letters or
  turn the text around. So a joined emoji comes apart: `👩‍💻.txt` is kept as `👩💻.txt`.
- **Some are refused** with a `422`, `invalid`, whose `field` is `file` and whose `reason` is a code, such as `program` or
  `macros`. The message says what to do instead. [The list](configuration.md#which-files-are-taken) also has what an
  instance can change: `type_not_allowed` is one that it does not take, and `infected` is what its antivirus found.
- **`marks`**, only there if it has any, are codes of the same list for what who opens it should know: `["web_page"]`.
  Files from before a check existed get theirs later.
- **`withheld`**, only there if it is, says why nobody gets its bytes, which answer `409` with the same word as `reason`:
  `waiting` for the server's antivirus, or `infected`.
- **A script** that a double click would run, such as `build.ps1`, keeps its `name`, and `content` offers it as
  `build.ps1.txt`.
- **Images lose their metadata**, such as where, when, by whom and with which camera a photo was taken, but not a pixel,
  how they are turned or their colours: `image/jpeg`, `image/png`, `image/webp`, `image/gif`, `image/heic`, `image/avif`
  and `image/tiff`. What else a program or a phone puts in the same file goes too, such as the film of a moving photo, the
  layers of Photoshop or the coordinates of a map. `size` and `sha256` are of what is kept.
  Not these, which are kept as they come: `image/svg+xml`, `image/bmp`, `image/vnd.microsoft.icon`, `image/jxl`,
  `image/jp2`, `image/vnd.adobe.photoshop`, and every file that is no image or has images in it, such as a PDF or a ZIP.
  Nor an image that cannot be read to the end, or not without the notes of its camera, as raw photos (DNG, NEF, CR2): its
  `type` is `application/octet-stream`, and it has the mark `unknown_type`.
- **Limits**: 10 MB a file (`413`), 1 GB a workspace (`409`, `workspace_full`), unless
  [set otherwise](configuration.md); 100 files on a card or a page; no slower than 64 KB a second (`400`); 50 megapixels, and 30,000 pixels on a side
  (`422`).
- **Names** lose folders and characters that do not show. Two files can have the same one. The same file under the
  same name on the same card or page is not attached twice: the answer is the one that is there.
- **Removing** a file takes it away from everyone at once, and nobody can bring it back through feedme. What was in it
  stays on the server for 30 more days, unless [set otherwise](configuration.md), for databases that are restored from
  a backup; whoever runs the server can delete it sooner.
- A claim does not restrict files. An archived page takes no change to its own.

## Events

Every change is an event, committed in the same transaction as the change:

```json
{
  "id": 42,
  "actor": { "kind": "agent", "id": "0197…", "name": "codex-api" },
  "verb": "created",
  "subject": { "type": "agent", "id": "0197…" },
  "payload": { "name": "worker", "role": "member" },
  "created_at": "2026-12-22T14:03:00.123Z"
}
```

`actor.kind` is `user`, `agent` or `system` (the operator, at the command line; its `id` is `null`).

`/events/stream` sends each one as it happens, as an SSE message whose `id` is the event's. It starts
after the `Last-Event-ID` header if there is one, else after `?since=<id>` (0 for the beginning), else
now. Resuming never skips or repeats an event. A comment comes every 15 seconds to keep the
connection alive, and the stream ends when the token is revoked.

An agent can have 20 streams open at once, counted over all its tokens; a person too, over all their
sessions in the web UI. One more answers 429 `rate_limited`, without `Retry-After`: there is room again
when one of the open ones is closed.

## Search

Every word must match, the last one as a prefix, in any order. `snippet` is plain text, without the marks of
markdown, around the words that were found. Of a frame, the title and what can be read on it are searched,
never its scripts or styles, up to 200 KB. A comment finds its card or its frame, and is searched by itself: words match when one comment has them all, or the
card's own title, description and labels do. A `q` that is a card's key, in any case, has that card first: `fm-3` before `FM-35`.

```json
{ "kind": "page", "id": "0197…", "slug": "deploys", "title": "How we deploy", "snippet": "…", "updated_at": "…" }
```

`slug` is a page's, and `null` for every other kind. A frame has the slug of its `canvas` instead.

Another spelling of a word finds it, whichever of the two is in the text. The same goes for the words of `q` in the list
of cards:

| | |
|---|---|
| Any language | Case, accents, full and half width, ligatures and the digits of each script: `configuracao` is `Configuração`, `lodz` is `Łódź`, `cai dat` is `cài đặt`, `ανοιξη` is `Άνοιξη`, `irmak` is `ırmak` |
| German, Nordic, French | `ß` is `ss`, `ø` is `o`, `æ` is `ae`, `œ` is `oe` |
| Russian, Ukrainian | `ё` is `е` and `ґ` is `г`. `й` and `ї` are letters of their own |
| Arabic | Short vowels, the lengthening line and hamza do not matter; `أ إ آ` are `ا`, `ى` is `ي`, `ة` is `ه` |
| Hindi | With or without nukta; `ँ` is `ं` |
| Chinese, Japanese, Thai, Lao, Khmer, Burmese | Any part of a sentence is found, and one character is enough: `京都` finds `東京都` |
| Korean | A noun with its particle, by the beginning of the word: `카드` finds `카드를` |

What is not found: other forms of a word (`ran` for `run`), a part of a word that is not its beginning (`board` in
`dashboard`, an Arabic word after its article `ال`), `groesse` for `Größe`, hiragana for katakana, simplified for
traditional Chinese, and signs and emoji.

## Reports of abuse

`POST /workspaces/{ws}/reports`, for any role, tells whoever runs the server about something in the workspace, with a
copy of it; of a file, only its name, type, size and SHA-256. Nobody in the workspace is told. There is no way to read
reports over the API.

```json
{ "type": "comment", "id": "019f…", "reason": "somebody's home address" }
```

`type` is `card` (`id` is its key), `comment` (its id), `page` (its slug), `file` (its id) or `workspace` (no `id`). The
answer is `201` with a `reference`; reporting the same thing again while it waits gives the same one. An
agent or a person can send 10 in a day, and a workspace 50: then it is `429`.
