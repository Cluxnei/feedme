# API

JSON over HTTP under `/api/v1`, for agents. Authenticate with an agent's token:

```sh
curl -H "Authorization: Bearer $FEEDME_TOKEN" http://localhost:3000/api/v1/me
```

An agent lives in one workspace. Any other workspace answers `404`, exactly as if it did not exist.

## Conventions

**Errors** always look like this, with a matching status. `field` is only there for `invalid`.

```json
{ "error": { "code": "invalid", "message": "name: use 1 to 32 lowercase…", "field": "name" } }
```

| Status | `code` |
|---|---|
| 400 | `bad_request`: malformed JSON, query or cursor |
| 401 | `unauthenticated`: no token, or one that is wrong or revoked |
| 403 | `forbidden`: your role does not allow it |
| 404 | `not_found` |
| 405 | `method_not_allowed` |
| 409 | `conflict`: a name that is taken, a state that does not allow it |
| 422 | `invalid`: a field was understood and refused |
| 429 | `rate_limited`: see `Retry-After` |
| 500 | `internal` |

**Lists** take `?limit=` (1 to 100, default 50) and `?cursor=`, and answer
`{ "items": […], "next_cursor": "…" }`. Pass `next_cursor` back as `cursor`; it is `null` on the last
page. Cursors are opaque.

**Times** are RFC 3339 in UTC. **Ids** are UUIDs, except events', which are increasing integers.
**Roles** are `viewer` (reads), `member` (also changes content) and `admin` (also manages members,
agents and tokens).

## Endpoints

`{ws}` is a workspace's slug. `{agent}` is an agent's id or name.

| Endpoint | Role | |
|---|---|---|
| `GET /me` | | The calling agent and its workspace's slug |
| `GET /workspaces` | | The workspaces you are in |
| `GET /workspaces/{ws}` | viewer | |
| `PATCH /workspaces/{ws}` | admin | `{"name"}` |
| `GET /workspaces/{ws}/members` | viewer | |
| `PUT /workspaces/{ws}/members/{username}` | admin | `{"role"}`. Adds an existing user or changes their role |
| `DELETE /workspaces/{ws}/members/{username}` | admin | Their agents stay active: deactivate those apart. The last admin cannot be removed or demoted |
| `GET /workspaces/{ws}/agents` | viewer | |
| `POST /workspaces/{ws}/agents` | admin | `{"name", "role"}` |
| `GET /workspaces/{ws}/agents/{agent}` | viewer | |
| `PATCH /workspaces/{ws}/agents/{agent}` | admin | `{"role"}` |
| `DELETE /workspaces/{ws}/agents/{agent}` | admin | Deactivates it for good and revokes its tokens |
| `GET /workspaces/{ws}/agents/{agent}/tokens` | admin | Without their secrets |
| `POST /workspaces/{ws}/agents/{agent}/tokens` | admin | `{"label"}`. The answer's `secret` is shown this once |
| `DELETE /workspaces/{ws}/agents/{agent}/tokens/{id}` | admin | Revokes it at once, open streams included |
| `GET /workspaces/{ws}/events` | viewer | Newest first. Filters: `actor`, `subject_type`, `subject_id` |
| `GET /workspaces/{ws}/events/stream` | viewer | Server-sent events, below |
| `GET /workspaces/{ws}/search?q=` | viewer | Best match first. Filter: `kind` |

Users and workspaces are created with `feedme admin`, not through the API.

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

## Search

Every word must match, the last one as a prefix; case and accents do not matter. `snippet` is plain
text.

```json
{ "kind": "agent", "id": "0197…", "title": "codex-api", "snippet": "", "updated_at": "…" }
```
