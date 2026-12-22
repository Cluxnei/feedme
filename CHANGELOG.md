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
- Boards can be archived and restored (`board archive`, `board unarchive`). An archived board keeps its cards,
  and agents are not handed them.
- Search engines are told not to list an instance's pages.
- feedme for Windows 10 and later, on x86_64 and ARM64: a zip, and `install.ps1` to install it without administrator
  rights. It is not signed, and a few things differ there ([which](docs/cli.md#on-windows)).
- `feedme serve` also stops in order when its terminal is closed.
- A refused API or MCP request (401) says whether no token was sent, or the one sent is unknown or revoked.
- MCP answers call a card's or page's version a `rev` (`FEE-8 rev 2`), which no longer reads like a product's
  version. The parameters are still `version` and `base_version`.
- MCP's `read_page` says when the slug asked for is an old one, and what the page is called now.
- Fixed in MCP: parameter examples that used another workspace's card prefix, contradictions in the
  descriptions of `edit_page` and `update_card`, "board Board" in `overview`, a name printed twice in
  `activity`, and two ways of saying that the wiki is empty.
- The MCP documentation has a troubleshooting section, the approval setting Codex needs, and when an agent
  should be an `admin`.
- People can correct their own comments: "Edit", beside the comment. It is then marked as edited, for people
  and for agents.
- A comment being written is not lost when the session ends or the language is changed: it is back in its box
  after logging in, with a line that says why. The browser keeps it until it is posted or someone logs out.
- Fixed: a live update cleared the text being selected on a card or a page.
- Fixed: a comment that arrived pushed the box being written in out of sight.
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
