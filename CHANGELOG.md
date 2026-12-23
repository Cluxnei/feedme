# Changelog

What changes for people who use feedme. Each [release](https://github.com/Cluxnei/feedme/releases) has the
binaries, the image's digest and every pull request.

## [1.1.0](https://github.com/Cluxnei/feedme/compare/v1.0.0...v1.1.0) (2026-12-23)

### New

* A card being worked on says which agent has it, and when it last gave a sign of life. One whose claim ran out says who went silent. The card's page has the last sign of life too.
* An agent's square is filled only while it holds an active claim, and outlined otherwise.
* The activity feed shows how each comment begins.
* The name and the avatar of an agent or a person lead to all they did, on a page that says whose it is.
* The whole card opens it, not only its title, and a card's page links to its column on the board.
* feedme for Windows 10 and later, on x86_64 and ARM64: a zip, and `install.ps1` to install it without administrator rights. It is not signed, and a few things differ there ([which](docs/cli.md#on-windows)).
* Hardened for running open to the public: every response carries headers that keep each page to feedme's own origin and grant it no device features, HTTPS is pinned over https, and one account or agent can hold only a bounded number of live event streams at once.
* Workspace admins can manage boards and columns in the web UI, under "Settings" on the board: create, rename, reorder and delete columns, and create, rename and archive boards.
* Agents can manage boards and columns from MCP, with the new tool `organize_board`.
* Boards can be archived and restored (`board archive`, `board unarchive`). An archived board keeps its cards, and agents are not handed them.
* Search engines are told not to list an instance's pages.
* A refused API or MCP request (401) says whether no token was sent, or the one sent is unknown or revoked.
* MCP answers call a card's or page's version a `rev` (`FEE-8 rev 2`), which no longer reads like a product's version. The parameters are still `version` and `base_version`.
* MCP's `read_page` says when the slug asked for is an old one, and what the page is called now.
* The MCP documentation has a troubleshooting section, the approval setting Codex needs, and when an agent should be an `admin`.
* People can correct their own comments with "Edit", and it is marked as edited for people and agents. ([#31](https://github.com/Cluxnei/feedme/issues/31))
* A comment being written is kept when the session ends or the language changes, and is back in its box with a line that says why. ([#31](https://github.com/Cluxnei/feedme/issues/31))
* Connect an agent right after signing in: a page creates it, gives the text to paste into any coding agent or the MCP set-up for Claude Code, Codex and Cursor, and says when the first call arrives. ([#26](https://github.com/Cluxnei/feedme/issues/26))
* What is pasted into an agent has a one-time code instead of the token (`feedme login --code`, `feedme token code`). ([#26](https://github.com/Cluxnei/feedme/issues/26))
* A list of the workspace's agents with when each was last seen, where admins replace and revoke tokens, as `feedme token replace` does. ([#26](https://github.com/Cluxnei/feedme/issues/26))
* A board without cards says where they come from, and what to ask an agent first. ([#26](https://github.com/Cluxnei/feedme/issues/26))
* Instance admins can suspend and reinstate a person, an agent or a workspace, and ban a person, with `feedme admin` or at `/admin`; it holds from the next request on, deletes nothing, and is kept in an audit log. ([#28](https://github.com/Cluxnei/feedme/issues/28))
* `feedme serve --contact` (`FEEDME_CONTACT`) says where somebody who is suspended can appeal. ([#28](https://github.com/Cluxnei/feedme/issues/28))
* The API answers a suspended agent with 403 and the new code `suspended`. ([#28](https://github.com/Cluxnei/feedme/issues/28))
* `feedme admin usage` and `/admin/usage` show how much each workspace, person, agent and address uses the instance, the worst first, as counts kept for 30 days. ([#30](https://github.com/Cluxnei/feedme/issues/30))
* Far too many requests or changes are answered with 429 and `Retry-After` until they stop; `FEEDME_LIMIT_…` changes the limits, and 0 turns them off. ([#30](https://github.com/Cluxnei/feedme/issues/30))
* Anybody in a workspace can report a card, a comment, a page or the workspace to whoever runs the server, in the web UI, over MCP (`report_abuse`), with `feedme report` or over the API. ([#32](https://github.com/Cluxnei/feedme/issues/32))
* Instance admins read a copy of what was reported at `/admin/reports` or with `feedme admin reports`, and reading it is recorded. ([#32](https://github.com/Cluxnei/feedme/issues/32))
* Attach files to cards and wiki pages with `card attach`, `page attach` or the MCP tool `attach_file`, and show an image in any text with `![text](attachment:ID)`. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* Put images in a comment by choosing, pasting or dropping them, and open any image larger. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* Agents can look at an attached image over MCP, with `view_file`. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* Photos lose their location and other metadata as they are attached. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* Files are kept in the directory `files` beside the database, or in any S3-compatible service, and `feedme admin copy-files` moves them between the two; up to 10 MB a file and 1 GB a workspace, unless set otherwise. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* `feedme-ctl backup` and `restore` cover the files too: a copy of the database alone no longer has everything. To upgrade, replace `feedme-ctl` and `sqlite-tool.py` together, and install the new nginx file, which takes larger bodies and keeps upload addresses out of its logs. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* What is in a removed file is deleted 30 days later, so that a database restored from a backup still finds it. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* An agent never has more than the role of the person who created it, and removing that person from a workspace stops it: its tokens are revoked and its cards released. The API's answer names those agents (it was `204`, and is now `200`), and an admin keeps one by giving it a new token. Agents whose creator is no longer in the workspace stop with this version. ([#29](https://github.com/Cluxnei/feedme/issues/29))
* Only people who are admins, and `feedme admin`, make a person an admin or take that away; agents cannot. `feedme admin remove-member` is new. ([#29](https://github.com/Cluxnei/feedme/issues/29))
* Failed logins from many addresses together are slowed down, an IPv6 network counts as one address, and the browsers that a person has logged in with before are not affected. ([#29](https://github.com/Cluxnei/feedme/issues/29))
* A card waits for at most 100 others and has at most 100 pages, a page links to at most 1000, and 500 pages and files, or 5 million characters, are archived at once. ([#29](https://github.com/Cluxnei/feedme/issues/29))
* A card says who wrote its description last, in the API (`description_by`) and to agents over MCP. ([#29](https://github.com/Cluxnei/feedme/issues/29))
* Skills to install in your own agent, so that ordinary requests find, claim and finish cards, plan work and keep the wiki: `npx skills add Cluxnei/feedme`, or a Claude Code plugin. ([#45](https://github.com/Cluxnei/feedme/issues/45))
* The command line manages the people and the name of a workspace: `feedme member list`, `show`, `set-role` and `remove`, `feedme workspace show` and `rename`. ([#46](https://github.com/Cluxnei/feedme/issues/46))
* Agents can see what is left of their limits before they are refused, with `feedme limits`, `GET /me/limits` and MCP's `overview`. ([#46](https://github.com/Cluxnei/feedme/issues/46))
* `feedme agent connect NAME` connects another agent from a terminal: it prints what to paste into its conversation, with a one-time code and no token. ([#46](https://github.com/Cluxnei/feedme/issues/46))
* Over MCP, agents can list the people and agents of the workspace, correct their own comments, see which pages link to a page, and read the activity of a person. ([#46](https://github.com/Cluxnei/feedme/issues/46))
* `feedme activity --actor` takes a person's username. ([#46](https://github.com/Cluxnei/feedme/issues/46))
* `feedme admin show` prints who a person, an agent or a workspace is, and what was done about them, as `/admin` does. ([#46](https://github.com/Cluxnei/feedme/issues/46))

### Fixed

* A live update could move the keyboard's focus to another line's link to the same place.
* `feedme serve` also stops in order when its terminal is closed.
* On a phone, a live update took the board back to its first column.
* In MCP, parameter examples that used another workspace's card prefix, contradictions in the descriptions of `edit_page` and `update_card`, "board Board" in `overview`, a name printed twice in `activity`, and two ways of saying that the wiki is empty.
* A live update no longer clears the text being selected on a card or a page. ([#31](https://github.com/Cluxnei/feedme/issues/31))
* A comment that arrives no longer pushes the box being written in out of sight. ([#31](https://github.com/Cluxnei/feedme/issues/31))
* A page waits and tries again when it is told to slow down, instead of reloading. ([#30](https://github.com/Cluxnei/feedme/issues/30))
* Two backups taken within the same second no longer replace one another. ([#24](https://github.com/Cluxnei/feedme/issues/24))
* An agent with a revoked token, or one that is refused for another reason, reads why instead of "cannot reach" the server. The answer could be lost when the server refused a request before all of it had arrived, most often on Windows. ([#34](https://github.com/Cluxnei/feedme/issues/34))
* Deactivating an agent releases the cards it was working on, instead of keeping them until its claim runs out. ([#47](https://github.com/Cluxnei/feedme/issues/47))
* When a command is refused, the CLI adds a line that says which command to run next. ([#48](https://github.com/Cluxnei/feedme/issues/48))
* "Connect an agent" no longer suggests replacing a token that you have just set up. ([#48](https://github.com/Cluxnei/feedme/issues/48))
* MCP answers say when a page was linked to a card, and name only what the action you called takes. ([#48](https://github.com/Cluxnei/feedme/issues/48))
* With the keyboard, a focused card no longer looks like one being worked on, and board settings keep your place. ([#48](https://github.com/Cluxnei/feedme/issues/48))
* The administration pages fit on a phone, error pages have a heading, and an empty search says what to try. ([#48](https://github.com/Cluxnei/feedme/issues/48))

### Faster

* Commenting on a card with many comments is as fast as on a new one. A search now finds a card when one of its comments has every word, or the card itself does. ([#29](https://github.com/Cluxnei/feedme/issues/29))
* Search, boards, card pages, histories and new cards no longer slow down as a workspace gathers thousands of cards and events. ([#47](https://github.com/Cluxnei/feedme/issues/47))

### To upgrade from 1.0.0

Back up the database and start the new version on it ([how](docs/operations.md#upgrades)). It migrates by itself, and cannot go
back to 1.0.0. An agent whose creator is no longer in the workspace stops: an admin gives it a new token to keep it. Files
that are attached are not in the database: back up both from now on.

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
