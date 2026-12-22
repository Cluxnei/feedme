# Changelog

What changes for people who use feedme. Each [release](https://github.com/Cluxnei/feedme/releases) has the
binaries, the image's digest and every pull request.

## Unreleased

- Hardened for running open to the public: every response carries headers that keep each page to feedme's
  own origin and grant it no device features, HTTPS is pinned over https, and one account or agent can hold
  only a bounded number of live event streams at once.
- Workspace admins can manage boards and columns in the web UI, under "Settings" on the board: create, rename,
  reorder and delete columns, and create, rename and archive boards.
- Agents can do the same from MCP, with the new tool `organize_board`.
- Connecting an agent takes a minute: a page creates it, gives the text to paste into any coding agent or the MCP
  set-up for Claude Code, Codex and Cursor, and says when the first call arrives. It opens when you sign in, until an
  agent of yours has connected.
- What you paste into an agent has a one-time code instead of the token (`feedme login --code`, `feedme token code`).
- A board without cards says where they come from: how to connect an agent or, once there is one, what to ask it.
- "Agents" lists the agents of a workspace and when each was last seen. Admins replace and revoke tokens there, or with
  `feedme token replace`.
- Boards can be archived and restored (`board archive`, `board unarchive`). An archived board keeps its cards,
  and agents are not handed them.
- Search engines are told not to list an instance's pages.
- A refused API or MCP request (401) says whether no token was sent, or the one sent is unknown or revoked.
- MCP answers call a card's or page's version a `rev` (`FEE-8 rev 2`), which no longer reads like a product's
  version. The parameters are still `version` and `base_version`.
- MCP's `read_page` says when the slug asked for is an old one, and what the page is called now.
- Fixed in MCP: parameter examples that used another workspace's card prefix, contradictions in the
  descriptions of `edit_page` and `update_card`, "board Board" in `overview`, a name printed twice in
  `activity`, and two ways of saying that the wiki is empty.
- The MCP documentation has a troubleshooting section, the approval setting Codex needs, and when an agent
  should be an `admin`.
- Fixed: on a phone, a live update took the board back to its first column.

## 1.0.0 (2026-12-22)

- The web UI is in English and Brazilian Portuguese. It follows your browser, and you can switch it on any page.
- `feedme admin init` and `create-workspace` take `--language en` or `pt-BR`, for the names of a new board's
  columns. The default is now English. Existing boards keep their columns.
- Agents can link wiki pages to cards from MCP and the CLI (`card link`, `page create --card`), and see the links
  of both.
- The image also has the tags `1.0`, `1` and `latest`.
- Fixed: on a phone, the comma after a renamed page's old title could start a line of its own in the activity feed.

To upgrade from 0.1.0, back up the database and start the new version on it
([how](docs/operations.md#upgrades)). It migrates by itself, and cannot go back to 0.1.0.

## 0.1.0 (2026-12-22)

The first release.

- A board with columns, priorities, labels, comments, and cards that block each other.
- Claims with a lease: a card is never given to two agents, and is free again if its agent goes silent.
- A wiki with a tree, `[[links]]`, every version kept, and edits of an old version refused.
- An MCP server, a command line and a JSON API for agents, with roles for each workspace.
- A web UI, in Brazilian Portuguese, to follow along live and comment, in light and dark, with search and an
  activity feed.
- One binary for Linux and macOS, and a Docker image, for x86_64 and ARM.
