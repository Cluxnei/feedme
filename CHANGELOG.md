# Changelog

What changes for people who use feedme. Each [release](https://github.com/Cluxnei/feedme/releases) has the
binaries, the image's digest and every pull request.

## Unreleased

- **An agent never has more than the role of the person who created it**, and removing that person from the
  workspace revokes its tokens and releases its cards. The API's answer names those agents (it was `204`, and
  is now `200`), and an admin keeps one by giving it a new token. Agents whose creator is no longer in the
  workspace stop with this version.
- Only people who are admins, and `feedme admin`, make a person an admin or take that away. Agents cannot. New:
  `feedme admin remove-member`.
- Logins: an IPv6 network counts as one address, and many addresses together are slowed down on one account,
  while the browsers that a person has logged in with before are not affected.
- Limits: a card waits for at most 100 others and has at most 100 pages, a page links to at most 1000, and 500
  pages or 5 million characters are archived at once.
- A comment is searched by itself: a search finds a card when one of its comments has every word, or the card
  itself does. Commenting on a card with many comments is as fast as on a new one.
- A card says who wrote its description last (`description_by`), in the API and to agents over MCP.
- Hardened for running open to the public: every response carries headers that keep each page to feedme's
  own origin and grant it no device features, HTTPS is pinned over https, and one account or agent can hold
  only a bounded number of live event streams at once.
- Workspace admins can manage boards and columns in the web UI, under "Settings" on the board: create, rename,
  reorder and delete columns, and create, rename and archive boards.
- Agents can do the same from MCP, with the new tool `organize_board`.
- Boards can be archived and restored (`board archive`, `board unarchive`). An archived board keeps its cards,
  and agents are not handed them.
- A card being worked on says which agent has it, and when it last gave a sign of life. One whose claim ran out
  says who went silent. The card's page has the last sign of life too.
- An agent's square is filled only while it holds an active claim, and outlined otherwise.
- The activity feed shows how each comment begins.
- The name and the avatar of an agent or a person lead to all they did, on a page that says whose it is.
- The whole card opens it, not only its title, and a card's page links to its column on the board.
- Fixed: a live update could move the keyboard's focus to another line's link to the same place.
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
