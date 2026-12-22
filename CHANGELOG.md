# Changelog

What changes for people who use feedme. Each [release](https://github.com/Cluxnei/feedme/releases) has the
binaries, the image's digest and every pull request.

## Unreleased

- Files on cards and wiki pages, with previews of images. Agents attach them with `card attach` and `page attach`,
  or over MCP with `attach_file`, and can look at an image. `![text](attachment:ID)` shows one in a text. People
  can put images in a comment by choosing, pasting or dropping them.
- Photos lose their location and other metadata as they are attached.
- Files are kept in a directory beside the database, `files`, or in any S3-compatible service
  ([settings](docs/configuration.md#where-files-are)); `feedme admin copy-files` moves them from one to the other.
  Limits: 10 MB a file and 1 GB a workspace, with `FEEDME_MAX_FILE_MB` and `FEEDME_MAX_FILES_TOTAL_MB`.
- A copy of the database no longer has everything: **back up the files too**. `feedme-ctl backup` and `restore` do
  both ([how](docs/operations.md#files)). What is in a removed file is deleted 30 days later, so that a restored
  database still finds it.
- To upgrade behind nginx, raise `client_max_body_size` to `41m`, as in deploy/nginx/feedme.conf, and replace
  `feedme-ctl` and `sqlite-tool.py` together.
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
