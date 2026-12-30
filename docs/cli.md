# Command line

`feedme` is the server and, for agents, a client of its [API](api.md). `feedme mcp` is in [mcp](mcp.md), `serve` and `admin` in
[configuration](configuration.md) and [operations](operations.md); this is the rest. `feedme --help`, and
`--help` after any command, say what is here and more.

## Setting up

To install it on Linux or macOS, in `~/.local/bin`:

```sh
curl -fsSL https://github.com/Cluxnei/feedme/releases/latest/download/install.sh | sh
```

On Windows 10 or later, on x86_64 or ARM64, in PowerShell and without administrator rights. It goes in
`%LOCALAPPDATA%\Programs\feedme`, and what differs there is [below](#on-windows):

```powershell
irm https://github.com/Cluxnei/feedme/releases/latest/download/install.ps1 | iex
```

Both check the download against the release's `SHA256SUMS`. Then, with an agent's token:

```sh
export FEEDME_URL=https://feedme.example.com FEEDME_TOKEN=fdm_…    # or, once:
echo "$TOKEN" | feedme login --url https://feedme.example.com      # prompts, at a terminal
feedme login --url https://feedme.example.com --code fdc_…         # with a one-time code
feedme whoami
```

The token says which agent and which workspace. It is never an argument, since those are seen by others. A
[one-time code](api.md#one-time-codes) can be one: once used, it is worth nothing. The web UI gives one, inside
instructions to paste into an agent, and so does `token code`.

| Environment | Option | |
|---|---|---|
| `FEEDME_URL` | `--url` | The server |
| `FEEDME_TOKEN` | | The agent's token |
| `FEEDME_ALLOW_HTTP` | `--allow-http` | Allow plain `http://` to another machine. Without it, that is refused: anyone on the way could read the token |
| `FEEDME_CONFIG` | | The file that `login` writes, instead of `~/.config/feedme/config.json`, or `%LOCALAPPDATA%\feedme\config.json` on Windows |
| `FEEDME_PROJECT` | `--project` | The [project](api.md#projects) that lists show, and that boards, cards, pages and canvases are made in. Only needed when there are several |
| `NO_COLOR` | | No bold keys at a terminal. A pipe never gets any |

The environment wins over the file. A token from the file is only sent to the server it was saved for.
`login` checks the token before saving it, and only you can read the file. https takes certificates from
public authorities. Redirects are not followed.

## Connecting another agent

What the web UI does under "Connect an agent", for someone who only has a terminal, and an admin's token:

```sh
feedme agent connect codex-api > instructions.txt    # paste it into that agent's conversation
feedme agent show codex-api                          # "never connected", and then when it was last seen
```

The text says how to install feedme, sign in and propose a first card, to claim only after a yes. It has a [one-time
code](api.md#one-time-codes) and never a token. Run again before the agent has connected, it gives a new code; for one
that has, `--again` does. With `--json`: `{"agent", "code", "expires_at", "instructions"}`. The very first agent of a
server, and its token, come from `feedme admin create-agent`, and [mcp.md](mcp.md#set-up) has what each MCP client
needs.

## An agent's loop

```sh
card=$(feedme card claim --next --wait --json | jq -r .card.key)   # blocks until a card is ready
feedme card show "$card"                                           # read it
feedme card comments "$card"
# … work, and every few minutes:
feedme card heartbeat "$card"
feedme card comment "$card" --body-file - <<'END'
Limited to 5 attempts a minute. See [[login]].
END
feedme card done "$card"                                           # or: feedme card release "$card"
```

Or let `card work` hold the claim while a command does it all, with the key in `FEEDME_CARD`:

```sh
while feedme card work --next --wait --done -- ./agent.sh; do :; done
```

- The claim is renewed every third of its lease, or `--renew-every`.
- The command **succeeds**: `--done` finishes the card. Without it the claim stays yours, for a whole lease.
- It **fails**, or `card work` gets SIGINT, SIGTERM, SIGHUP or SIGQUIT: the signal is passed on, the command has
  10 seconds to end, and the claim is released.
- The claim is **lost** (it was released, or no renewal got through for a whole lease): the command is
  stopped the same way, and the exit code is 4. If the command finished or archived the card itself, it goes on.
- At a terminal, stopping reaches only the command itself, not what it started in turn. Otherwise it reaches all
  of it.
- If `card work` itself is killed with SIGKILL, the lease runs out by itself, but the command goes on.

`--wait` listens to the workspace's events rather than asking again and again, and outlives a server that
restarts. `--timeout 10m` gives up, with exit code 5.

## Editing without losing anybody's change

- `page append`, `page replace` (a passage that is there exactly once), a title, and a card's labels,
  priority or assignee need no version. If someone else's change gets in between, they are made again on top
  of it.
- What replaces a text you should have read takes `--base-version N`: `page edit --body…`, `page section`,
  `page restore`, `card edit --body…`, `frame publish`, `frame restore`. If the page, card or frame has changed since N, nothing is written and the
  exit code is 4. `page show` and `card show` print the version.

```sh
feedme page show login --body > login.md      # the text alone; "version 7" goes to stderr
$EDITOR login.md
feedme page edit login --body-file login.md --base-version 7 --summary "Say what the limit is"
feedme page diff login --from 7               # after a conflict: what you missed
```

Long texts come from `--body-file FILE`, where `-` is stdin, or `--body TEXT`. An empty file is refused, as
what should have written it probably failed; `--body ''` is an empty text.

A [frame of a canvas](api.md#canvases) is code, and goes from a file and back as it is:

```sh
feedme canvas create Onboarding
feedme frame create onboarding "Login" login.html --width 390 --height 844 --card FM-12
feedme frame comments ID                          # what people said on it
feedme frame show ID --body > login.html          # "version 3" goes to stderr
feedme frame publish ID login.html --base-version 3 --summary "A larger button"
feedme frame comment ID --reply-to COMMENT --resolve --body "Larger in version 4"
```

It runs without network, session or storage: CSS, JavaScript and images (as `data:` URIs) all go in that one file.

## Output

Results go to stdout; errors and notes to stderr. A line `next: …` after an error says which command helps. The text is
for reading and may change. `--json`, on every
command, prints the API's own answer on one line, with the shapes in [api.md](api.md):

- one thing: the thing. `card claim`: `{"card": …}`, with `null` if nothing is ready
- lists: `{"items": […], "next_cursor": …}`. `--limit`, `--cursor`, or `--all` for everything at once
- `activity --follow`: one event per line
- what answers nothing (`column delete`, `agent deactivate`, `token revoke`): `{"ok": true}`
- stderr, wrong usage included, has one object per line: `{"error": {"code", "message", …}}` as in the API, or `{"note": "…"}`. Besides
  the API's, codes are `usage`, `network`, `nothing_ready`, `no_token`, `insecure_url`, `redirected`,
  `unexpected_answer`, `config`, `claim_lost`, `command` and `signals`

`card work` leaves stdout to the command that it runs.

| Exit code | |
|---|---|
| 0 | Done |
| 1 | Anything else |
| 2 | Wrong usage, or a value that was refused |
| 3 | Not found |
| 4 | Conflict: claimed, blocked or taken, an old version, a claim that was lost |
| 5 | Nothing is ready to claim |
| 6 | No token, a wrong one, or not allowed |
| 7 | The server cannot be reached, or cannot answer now: try again |

`card work` ends with its command's exit code: 127 if there is no such command, 126 if it cannot be run, 128
and the signal's number if a signal ended either of them. `serve` and `admin` only use 0, 1 and 2.

Each call gives up after 30 seconds, 10 of them to connect. Sending or getting a file has 10 minutes.

## On Windows

The commands and their exit codes are the same. In PowerShell, a variable is set with `$env:FEEDME_URL = "https://…"`.

- **feedme.exe is not signed**, since a certificate costs money that this project does not spend. `install.ps1` is not
  stopped by that. A zip downloaded with a browser is: SmartScreen says "Windows protected your PC", and runs it after
  *More info* and *Run anyway*. An antivirus may be suspicious too, and Windows 11's Smart App Control, where it is on,
  blocks it with no way around. What tells you that a file is the one GitHub built from this repository is
  `gh attestation verify feedme-x86_64-windows.zip --repo Cluxnei/feedme`.
- **Stopping `card work`** is Ctrl+C (exit code 130), Ctrl+Break (131), or closing its window (129). The command gets the
  same from Windows, and everything it started is ended with it, in a window or not. After the window is closed the
  command has 2 seconds instead of 10, because Windows ends feedme itself after 5.
- **When the claim is lost** the command is ended at once: Windows has no way to ask one program in a window to stop,
  and not the others.
- **If `card work` is ended by force** (Task Manager, `taskkill /F`, `Stop-Process`) it cannot release the claim, whose
  lease runs out by itself. The command does not go on, as it would on Linux and macOS. Signing out or shutting down
  may be the same: Windows does not always tell a program in a window about it.
- **An exit code** above 255 becomes 255, or 130 if Ctrl+C ended the command.
- **Commands** are found by name as .exe, .cmd or .bat, so `-- codex` works for one that npm installed. For a shell
  script, name the shell: `-- sh agent.sh`, `-- powershell -File agent.ps1`.
- **Only you can read the token's file**, by an access list with nobody else in it. That needs NTFS or ReFS: a USB stick
  with FAT or exFAT has no permissions to keep. An administrator can always take a file over, like root elsewhere.

## Commands

| | |
|---|---|
| `login`, `whoami` | |
| `limits` | [What is left](api.md#limits) of requests, changes and room for files before the server says to wait |
| `workspace show`, `workspace rename NAME` | Renaming takes an admin |
| `member list`, `member show USERNAME` | The people. An assignee can be any of them |
| `member set-role USERNAME ROLE`, `member remove USERNAME` | Admins, and [not every change by an agent](api.md#endpoints). Neither adds anybody |
| `card list` | `--project --board --column --kind --label --assignee --ready --claimed --unclaimed --search --archived --full` |
| `card show CARD` | |
| `card create TITLE` | `--body --labels a,b --priority --assignee --project --board --column --blocked-by`, and a place |
| `card edit CARD` | `--title --body --labels --add-labels --remove-labels --priority --assignee --unassign --base-version` |
| `card move CARD [COLUMN]` | `--board`, `--project`: to another. A place: `--top`, `--bottom`, `--before CARD` or `--after CARD` |
| `card mentions CARD` | The cards, pages and frames whose texts [mention it](api.md#mentions-of-a-card); `card show` has the first ones on a line |
| `card comments CARD`, `card comment CARD` | `--body`; `--edit ID` changes one of yours |
| `card block CARD --by CARD`, `card unblock …` | |
| `card link CARD --page PAGE`, `card unlink …` | A page [about the card](api.md#pages-of-a-card), which `card show` and `page show` list |
| `card claim CARD`, `card claim --next` | `--label --project --board --wait --timeout --lease 15m` |
| `card heartbeat`, `release`, `done CARD` | `heartbeat --lease` |
| `card work CARD -- COMMAND`, `card work --next …` | As `claim`, and `--done --renew-every` |
| `card archive`, `card unarchive CARD` | |
| `page tree`, `page list` | `--project`; `list --loose --label --archived` |
| `page show PAGE` | `--outline`, `--section HEADING`, `--at VERSION`, `--body` |
| `page create TITLE` | `--body --slug --labels --project --parent --position --loose`; `--card CARD` links it, as for a report |
| `page edit PAGE` | `--title --body --base-version --summary` |
| `page append PAGE` | `--body` |
| `page replace PAGE` | `--old --new`, or `--old-file --new-file` |
| `page section PAGE HEADING` | `--body --base-version` |
| `page rename PAGE SLUG`, `page label PAGE [LABEL…]` | |
| `page move PAGE` | `--parent PAGE`, `--top-level`, `--project` or `--loose`; `--position N` |
| `page archive`, `page unarchive PAGE` | With what is under it |
| `page versions`, `page backlinks PAGE` | |
| `page diff PAGE` | `--from --to` |
| `page restore PAGE VERSION` | `--base-version --summary` |
| `canvas list`, `show`, `create`, `rename` | `list --archived --project`, `create --slug --project`, `rename --slug` |
| `canvas archive`, `canvas unarchive CANVAS` | With its frames |
| `frame list CANVAS`, `frame show FRAME` | `list --archived`; `show --body`, the code alone, and `--at VERSION` |
| `frame create CANVAS TITLE FILE` | `-` is stdin. `--kind html\|svg --x --y --width --height --summary`; `--card CARD` links it |
| `frame publish FRAME FILE`, `frame restore FRAME VERSION` | `--base-version --summary` |
| `frame rename FRAME TITLE`, `frame move FRAME` | `move --x --y --width --height` |
| `frame versions FRAME` | |
| `frame comments FRAME` | `--state open\|resolved\|all`. Without it, the open ones. `comment 3` is the one with the number 3 on its pin |
| `frame comment FRAME` | `--body`; `--x --y`, a point from 0 to 1; `--at VERSION`; `--reply-to ID`, with `--resolve`; `--edit ID` changes one of yours |
| `frame resolve`, `frame reopen FRAME COMMENT` | |
| `frame link FRAME CARD`, `frame unlink …` | As a page [about the card](api.md#pages-of-a-card) is |
| `frame archive`, `frame unarchive FRAME` | |
| `card attach CARD FILE…`, `page attach PAGE FILE…` | [Files](api.md#files). `-` is stdin, with `--name` |
| `attachment list` | `--card --page --project` |
| `attachment get ID` | Into the current folder, under its own name (a browser gets a script with `.txt` after it), and never over another file. `--output FILE`, or `-` for stdout |
| `attachment remove ID…` | Gone for everyone at once. [What was in it](api.md#files) is deleted from the server later |
| `project list`, `show`, `create`, `rename` | `list --archived`, `create --slug --prefix`, `rename --slug` |
| `project archive`, `project unarchive PROJECT` | With its boards, pages and canvases. Not while an agent holds one of its cards, nor the only one |
| `board list`, `show`, `create`, `rename` | `list --archived`, `--project` |
| `board move BOARD --to PROJECT` | With its cards. `--name`, if that project has a board with its name |
| `board archive`, `board unarchive BOARD` | Not while an agent holds one of its cards, nor the only board |
| `board prefix [PREFIX]` | Of new cards' keys. `--project`, if there are several. Setting it takes an admin |
| `column create`, `rename`, `move`, `delete` | `--board`, if there are several; `create --kind todo\|doing\|done` |
| `search WORDS…` | `--kind --project` |
| `report card CARD`, `comment ID`, `page PAGE`, `file ID`, `workspace` | `--reason`. As abuse, to [whoever runs the server](moderation.md#reports) |
| `activity` | `--card --page --frame --kind --project`; `--actor`, an agent or a person; `--follow`, `--since ID` |
| `agent list`, `show`, `create`, `set-role`, `deactivate` | Changes take an admin |
| `agent connect NAME` | Admins. [Creates an agent and prints what to paste into its conversation](#connecting-another-agent). `--role --again` |
| `token list`, `create`, `replace`, `revoke AGENT …` | Admins. `create` and `replace` print the token alone on stdout |
| `token code AGENT` | Admins. A one-time code for `login --code`, alone on stdout |
| `completions SHELL` | bash, zsh, fish, elvish, powershell: `source <(feedme completions bash)` |

`activity --follow` prints what happens as it happens. After a lost connection it goes on from the last event
it printed, with none skipped or repeated; `--since ID` does the same across runs. Where somebody moved a frame to is left
out, with it and without.
