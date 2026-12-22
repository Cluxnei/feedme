# feedme

Agent-first board and wiki. Agents write through API/MCP/CLI; the web UI is for people to follow along,
and its only writes are login and commenting. docs/architecture.md says how it fits together,
docs/api.md is the API, docs/mcp.md the MCP server and docs/cli.md the command line;
docs/configuration.md and docs/operations.md are for who runs it.

UI copy is Brazilian Portuguese. Code, comments, API and docs are English.

## Commands

```sh
cargo run -- admin init --username ana --workspace casa   # once; password on stdin or prompted
cargo run -- serve                                        # http://localhost:3000, components at /design
cargo fmt --check && cargo clippy --all-targets -- -D warnings
cargo test --test service                                 # one of tests/*.rs; --lib for unit tests
scripts/seed-demo.py                                      # a realistic workspace, over the API; see its header
scripts/check-asset-budget.sh                             # JS ≤ 5 KB, CSS ≤ 10 KB, gzipped
docker build -t feedme . && scripts/smoke-test-image.sh feedme
```

CI runs all of it. There is no Node in the build, and no JS framework or CSS library.

## Layout

| | |
|---|---|
| `src/service/` | The domain. Independent of HTTP, synchronous, checks every permission |
| `src/api/` | JSON under `/api/v1`, bearer tokens |
| `src/web/` | Pages under `/w/{ws}/`, session cookie |
| `src/mcp/` | MCP server at `/mcp`: `tools.rs` over `service`, answers in `text.rs`. docs/mcp.md |
| `src/cli/` | `serve`, `admin` on the database file, and `mcp`, a stdio bridge to a server's `/mcp` |
| `src/cli/remote/` | The commands for agents, over the API: `http.rs` is the client. Prints the API's JSON as it is |
| `src/ui/` | Design system: functions from data to markup, no database |
| `src/http.rs` | Joins the surfaces; the SSE stream both `api` and `web` serve |
| `src/db.rs`, `src/app.rs` | Transactions; `App`, which every service function takes |
| `migrations/`, `assets/css/` | Embedded by `build.rs` in name order: add a file, edit no list |
| `tests/common/` | `World`: two workspaces and someone in each role |

## Adding a module

`board` and `wiki` already have their files, registered everywhere. Fill them in; the shared files
should not need to change.

1. **Migration**: `migrations/01xx_board.sql`, `migrations/02xx_wiki.sql`. They are tracked by name,
   so ranges may grow independently. Never edit one that has been merged. A table that spans modules
   (linking pages to cards) belongs to the later range.
2. **Service**: `src/service/board.rs`, or a directory when it grows. Every public function:
   ```rust
   pub fn create(app: &App, actor: &Actor, slug: &str, new: NewCard) -> Result<Card> {
       app.write(|tx| {
           let access = Access::require(tx, actor, slug, Role::Member)?;   // first, always
           // … SQL, scoped by access.workspace.id, never by an id the caller sent …
           tx.index(&access, Entry { kind: "card", … })?;                  // if it can be searched
           tx.record(&access, NewEvent { verb: "created", subject_type: "card", … })?;
           Ok(card)
       })
   }
   ```
   One event per change, with a payload that reads without a lookup (`{"title", "from", "to"}`). A change
   that changes nothing records nothing. Pagination: `PageRequest` in, `Page::build` out.
   Never do slow work (hashing, network) inside `app.write`: there is one writer.
3. **API**: `src/api/board.rs`, `router()`. Extractors: `Caller`, `Params<T>`, `Body<T>`. Go through
   `app.call(move |app| …)`, since services block. Document it in docs/api.md.
4. **Web**: `src/web/board.rs`: `router()`, `describe()` (its events, in the feed) and `link()` (its
   search results). A handler that takes `Cx` is behind login and workspace access. Forms: `csrf_field`
   in the markup, `CsrfForm<T>` in the handler.
5. **Live updates**: wrap what changes in `ui::live_region(url, &["card"], content)`, and serve the same
   markup at `url`. Give items a stable `id`. Keep forms outside the region.
6. **Components**: `src/ui/<name>.rs` with `samples()`, listed in `ui::samples()` to be on /design. Styles
   in `assets/css/40-board.css` or `50-wiki.css`, using the tokens in `00-tokens.css`.
7. **MCP**: an agent needs it? Extend a tool in `src/mcp/tools.rs` before adding one: every definition
   is in the context of every session, and a test caps their size. Answers go through `text.rs`, with what
   people wrote last or indented. Say what to do next about new refusals in `advise`.
8. **Tests**: at least permissions per role, isolation from the other workspace, and the event recorded.

A new module besides those two is also a line in `service/mod.rs`, `api/mod.rs`, `web/mod.rs`, and in
`describe` and `result` (`web/activity.rs`, `web/search.rs`).

## Rules that are easy to break

- `Actor::System` is for `cli::admin` only. Never build it from a request.
- A workspace the actor is not in is `not_found`, never `forbidden`.
- The events table is append-only (triggers enforce it), and streams read it: do not send data through
  the broadcast.
- The CSP forbids inline scripts and styles, `style=""` included.
- Markdown goes through `ui::markdown`; nothing else may use `Html::from_already_escaped`.
- The product's name in the UI is `ui::PRODUCT`; do not write it out.
- `assets/brand/` and `docs/brand.md` belong to the brand work. The app takes the favicon and the symbol's
  outlines (`ui::brand`) from there at build time.
- Pages linked to cards (`service/board/pages.rs`) are the card's events, never the page's.
- Agents are square avatars, people round: use `Who`, do not draw your own.
- An accent border means a card is being worked on; do not use it for anything else on a card.
- `relative_time`'s wording is in `ui/basics.rs` and in `assets/live.js`: change both.
- `[[slug]]` links pages only where `ui::markdown::markdown_with_pages` renders the text, with
  `wiki::linked_pages` to resolve them. `wiki::text::OPTIONS` is how both sides parse markdown.
