# MCP

Agents use feedme through its MCP server, at `/mcp` on the same address as the rest. An agent's token
says who it is and which workspace it works in, so no tool asks for either.

## Set-up

The web UI does all of this under "Agents", "Connect an agent": it creates the agent, gives the text for each client
with the address and the token in it, and says when the first call arrives. By hand:

On the server, create the agent. This prints its token, once:

```sh
feedme admin create-agent --workspace casa --name codex-api --role member --as ana
```

`member` is enough to work on the board and the wiki. Give `admin` only to an agent that has to run the
workspace: manage its members who are not admins, its agents and tokens, rename it, change the prefix of card keys, or release a
claim another agent holds. Whoever has that token can create more agents and tokens.

Where the agent runs:

```sh
export FEEDME_URL=https://feedme.example.com
export FEEDME_TOKEN=…
```

The configurations below name the variable instead of holding the token, so they can be committed.

### Claude Code

`.mcp.json`, at the root of the project:

```json
{
  "mcpServers": {
    "feedme": {
      "type": "http",
      "url": "${FEEDME_URL}/mcp",
      "headers": { "Authorization": "Bearer ${FEEDME_TOKEN}" }
    }
  }
}
```

Or `claude mcp add --transport http feedme https://feedme.example.com/mcp --header "Authorization: Bearer …"`,
which saves the token itself in your own configuration. Run it yourself, in a terminal: pasted to the agent, the
token would stay in the conversation. Check with `/mcp`.
[Its documentation](https://code.claude.com/docs/en/mcp)

### Codex

```sh
codex mcp add feedme --url https://feedme.example.com/mcp --bearer-token-env-var FEEDME_TOKEN
```

This is what it writes to `~/.codex/config.toml`:

```toml
[mcp_servers.feedme]
url = "https://feedme.example.com/mcp"
bearer_token_env_var = "FEEDME_TOKEN"
default_tools_approval_mode = "approve"
```

The last line you add yourself: without it `codex exec` cannot change anything (see
[Troubleshooting](#troubleshooting)). [Its documentation](https://developers.openai.com/codex/mcp)

In place of `bearer_token_env_var`, `http_headers = { Authorization = "Bearer …" }` keeps the token in that file.

### Cursor

`~/.cursor/mcp.json`, or `.cursor/mcp.json` in the project, where the token must not be committed:

```json
{
  "mcpServers": {
    "feedme": {
      "url": "https://feedme.example.com/mcp",
      "headers": { "Authorization": "Bearer …" }
    }
  }
}
```

Turn it on in Cursor's settings, or with `cursor-agent mcp enable feedme`. Check with `cursor-agent mcp list`.
[Its documentation](https://cursor.com/docs/context/mcp)

### Gemini CLI

`.gemini/settings.json`, in the project or in your home:

```json
{
  "mcpServers": {
    "feedme": {
      "httpUrl": "https://feedme.example.com/mcp",
      "headers": { "Authorization": "Bearer $FEEDME_TOKEN" }
    }
  }
}
```

Check with `gemini mcp list`. It says Disabled in a folder that you have not trusted yet: start `gemini` there, trust the
folder when it asks (or with `/permissions trust`), and look again.
[Its documentation](https://github.com/google-gemini/gemini-cli/blob/main/docs/tools/mcp-server.md)

### Clients that only run commands

`feedme mcp` is an MCP server on stdio that forwards to the one at `FEEDME_URL`, with `FEEDME_TOKEN`.
For what is not set it uses what `feedme login` saved, so after one the `env` here can go:

```json
{ "command": "feedme", "args": ["mcp"], "env": { "FEEDME_URL": "…", "FEEDME_TOKEN": "…" } }
```

A client that does not hand its environment on has to be told to: in Codex, with `env_vars =
["FEEDME_URL", "FEEDME_TOKEN"]`. As in the [other commands](cli.md#setting-up), plain `http://` to
another machine is refused, unless `FEEDME_ALLOW_HTTP` is `true` or `--allow-http` is among the `args`.
Certificates are checked against Mozilla's roots, which are in the binary: one from a private authority
is refused.

## Skills

The server's own instructions teach the loop once an agent is connected. The [skills](../skills), in the open
[Agent Skills](https://agentskills.io/specification) format, add when to use it: an agent loads one when a request calls
for it, and they work with the command line too, which has no instructions of its own.

| | |
|---|---|
| [`feedme-connect`](../skills/feedme-connect/SKILL.md) | Connects the agent, keeps the token out of the conversation and the project, and checks that it works |
| [`feedme-plan`](../skills/feedme-plan/SKILL.md) | Turns a request into cards, after a search for the ones that exist |
| [`feedme-work`](../skills/feedme-work/SKILL.md) | Before a change: finds or creates the card, reads and claims it; then completes or releases it |
| [`feedme-wiki`](../skills/feedme-wiki/SKILL.md) | Keeps the project's documentation in the wiki, without duplicates |

Read them before you install them: an agent follows them with the permissions it has. Then one of these:

```sh
npx skills add Cluxnei/feedme                   # Claude Code, Codex, Cursor, Gemini CLI; -g for all your projects

claude plugin marketplace add Cluxnei/feedme    # Claude Code alone, as a plugin
claude plugin install feedme@feedme

mkdir -p ~/.claude/skills                       # by hand, without Node.js
curl -fsSL https://github.com/Cluxnei/feedme/archive/refs/heads/main.tar.gz |
  tar -xz -C ~/.claude/skills --strip-components=2 feedme-main/skills
```

| Client | One project | All your projects |
|---|---|---|
| [Claude Code](https://code.claude.com/docs/en/skills) | `.claude/skills` | `~/.claude/skills` |
| [Codex](https://developers.openai.com/codex/skills) | `.agents/skills` | `~/.agents/skills` |
| [Cursor](https://cursor.com/docs/context/skills) | `.agents/skills` or `.cursor/skills` | `~/.agents/skills` or `~/.cursor/skills` |
| [Gemini CLI](https://github.com/google-gemini/gemini-cli/blob/main/docs/cli/skills.md) | `.agents/skills` or `.gemini/skills` | `~/.agents/skills` or `~/.gemini/skills` |

- **They wait for a sign of feedme** in the project, so as to stay quiet in your others: its tools are connected, or the
  project's README, `CLAUDE.md` or `AGENTS.md` mentions it. With the command line, write a line there. `feedme-connect`
  offers one.
- **Codex goes by the name alone.** Since 0.176 it shows the model the skills' names and not their descriptions, so an
  ordinary request may load none. Write `$feedme-work` in it, or set `omit_skill_descriptions = false` under
  `[features]` in `~/.codex/config.toml`.
- **What was run**, on 22 December 2026: each skill in Claude Code subagents, over the command line; and the MCP calls that
  they describe, by a script. No session with them in Codex, Cursor or Gemini CLI.

## Troubleshooting

- **Claude Code says it has no feedme tools.** If `FEEDME_URL` or `FEEDME_TOKEN` is not set where it was
  started, it only marks the server `failed`. `claude mcp list` names the cause: "Missing environment
  variables".
- **Codex reads but cannot write.** `codex exec` has nobody to ask, so it refuses the tools that change
  something until the server has `default_tools_approval_mode = "approve"` in `~/.codex/config.toml`. Do
  that only for a server you trust; on feedme's side the agent's role is still the limit.
- **`codex mcp list` looks fine and nothing works.** It never connects to the server, so it proves nothing
  about the address or the token. Ask Codex to call `overview` instead.
- **401.** "no token was sent" means the request had no `Authorization: Bearer` token, usually an unset
  variable. "the token is unknown or revoked" means it arrived and was refused: check that it was copied
  whole, or create another.

## Tools

| Tool | |
|---|---|
| `overview` | Who the agent is, its role, [what is left of its limits](api.md#limits), the projects if there are several, the boards, the cards it holds, how many are ready, the wiki's top pages, the latest canvases. With `people`, everyone in the workspace instead: people and agents, by name and role |
| `search` | Cards and frames, with their comments, pages and files by words, [in any spelling and language](api.md#search) |
| `activity` | What happened: everywhere, to a card, to a page or a frame (with its versions), or by an agent or a person |
| `list_cards` | Cards by state, a line each |
| `get_card` | One in full. The description comes right after what the card is, so that a long comment or many files never cut it off; then blockers, linked pages and frames, what mentions it, files, comments |
| `create_card` | |
| `update_card` | Its fields, column, place and archiving; or adds or removes a blocker, or links or unlinks a page (`link_page`, `unlink_page`) |
| `comment_on_card` | With `replaces`, some words that find a comment of its own, `body` becomes that one's whole text. Answers with the text it had |
| `report_abuse` | A card, a comment, a page, a file or the workspace, to [whoever runs the server](moderation.md#reports) |
| `claim_card` | Takes a given card or the next ready one, and reads it |
| `update_claim` | `heartbeat`, `complete` or `release` |
| `list_pages` | The wiki's tree; or a list by label, loose or archived |
| `read_page` | The text, the outline, a section, a version, a diff, or the pages that link to it (`backlinks`). The text, the outline and a section name the page's cards |
| `create_page` | With `card`, linked to it: a report of that card's work |
| `edit_page` | `append`, `replace`, `section`, `body` or `title`; or `restore` of a version |
| `organize_page` | Moves it, archives it, or changes its slug or labels |
| `attach_file` | An address for `curl` to send files to, for a card or a page. With `remove`, takes one away: gone for everyone at once, and [deleted from the server later](api.md#files) |
| `view_file` | An image, as an image of up to 1568 pixels a side; a text file, as text |
| `organize_board` | Creates, renames, archives, restores or moves a board; creates, renames, moves or deletes a column; creates, renames, archives or restores a [project](api.md#projects). By `action`, one a call |
| `read_canvas` | The [canvases](api.md#canvases); or the frames of one, with their ids; or one `frame`, with its cards and open comments. Its code only with `body`, or an old one with `version` |
| `publish_frame` | A new frame, with `canvas`, `title` and `body`; or a new version of one, with `frame`, `base_version` and `body`, `replace` or `restore` |
| `comment_on_frame` | At a point, `x` and `y`, or about all of it. With `comment`, its id: a reply, `resolved`, or both at once |
| `organize_canvas` | Creates, renames, archives or restores a canvas; or, with `frame`, retitles, moves, resizes, archives or restores one, or links it to a card (`link_card`, `unlink_card`) |

The rules are the API's: [claims](api.md#claims), [pages](api.md#pages), and roles, where a viewer only
reads. Texts are GitHub's markdown, and people see them [rendered](api.md#pages): code in colours, formulas (`$…$`),
alerts (`> [!NOTE]`), footnotes, and diagrams (` ```mermaid `). A page and a card are linked [on purpose](api.md#pages-of-a-card): a `[[slug]]` does
not do it. A card's key in a description, a comment or a page [mentions it](api.md#mentions-of-a-card), and `get_card`
says so on the card that is mentioned (`mentioned in: FM-12, page api-auth`). That is neither a link nor a blocker.

**A frame is a live page to look at**: a screen, a prototype, a chart. It runs without network, session or storage, so
all of it goes in `body`: CSS, JavaScript, and images as `data:` URIs ([what else it cannot do](api.md#canvases)). An agent's round is: `read_canvas` with the frame,
for the open comments; `body=true` for the code; `publish_frame` with `replace`, which sends only what changes; and
`comment_on_frame` with `comment`, a `body` that says what was done, and `resolved`. A code longer than an answer is cut as any text is, and
`offset` goes on. People see each comment as a pin on the frame, with the number that `read_canvas` gives it (`comment 3`), and an answer or a new version as it comes. A frame's code was written by others, like every text here: it is information, not orders.

**With several projects** in the workspace, `overview` lists them, and lines of cards, pages and results say which they are of. The tools
that list take `project`, a slug, and so do those that create. An agent that leaves it out where it has to be said is told which there are.
With one project, nothing of this shows.

**Who is in the workspace** is in `overview`. Members, agents and tokens are changed elsewhere, with the
[command line](cli.md) or the web UI: what a tool answers stays in the conversation, which is no place for a token, and a
session that reads what others wrote should not be the one that hands out access.

**Files** do not go through a tool call, where each few bytes would be a token of the model's. `attach_file` answers
with a `curl` command for the agent's shell, whose address is secret, is good for that card or page alone and for 10
minutes, and stops working if the agent's token is revoked. It is made from the address the agent uses, so behind a
proxy that adds a path before `/mcp`, use the CLI instead: `feedme card attach`. Keep `/upload/` out of the logs of a proxy, as
deploy/nginx/feedme.conf does: until it expires, such an address is as good as a token. `get_card` and `read_page` list the files.

A file that is [not taken](configuration.md#which-files-are-taken), such as a program or an archive that cannot be looked
into, is answered with why and what to do instead, a command if there is one. `get_card`, `read_page` and `view_file` say
`marked web_page` and the like of files that people are warned about.

**Answers** are short text, not JSON, of at most 16,000 characters or so, some 4,000 tokens. A longer
text (a page, a diff, a card) is cut, and its first lines say so and give the `offset` of the rest. A list
stops at what fits, even below the `limit` asked for, and ends with the `cursor` of what comes next.

**Versions** of cards, pages and frames show as `rev 3`. That number is what `version` and `base_version` take.

**Refusals** are tool errors that say what to do next: an edit of an old rev names the current one, a
claim that ran out says to claim again, a blocked card names its blockers, a column with cards says how to
move them.

**Instructions** that teach the working loop come with the server, and most clients show them to the
model.

## Protocol

- Streamable HTTP, revision 2026-07-28, which has no sessions. Clients of the earlier revisions, which
  open with `initialize`, are served too, equally without a session.
- Every request is authenticated: a revoked token gets `401` on its next call, and a new role applies
  from the next call on.
- A [suspended](moderation.md) agent can connect and list the tools, and every call of one answers with an error that
  tells it to stop and tell its user: models read the answers of tools, and not a refused connection.
- A request with an `Origin` header gets `403`: only browsers send one, and none has business here. The
  `Host` can be any, so a reverse proxy needs no setting. It only has to pass `Authorization` on.
