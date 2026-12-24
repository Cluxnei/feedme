# Stopping abuse

How the instance's admins see that somebody misuses it, and what they (`feedme admin create-user --admin`) can do
about it, from the command line or at `/admin`, which nobody else can find.

## Seeing it

```sh
feedme admin usage                                            # the last day, the worst first
feedme admin usage --window hour --kind address --json
```

For each workspace, person, agent and address: requests, changes, logins and tokens refused, and limits reached; for a
workspace, also the size of its cards, comments, pages with every version and attached files, and how much it grew. Files have
[limits of their own](configuration.md) besides. At `/admin/usage` too.

- **Counts, never content**: neither what was asked for nor what was written. They are kept by the hour for 30 days,
  and those of addresses, which are personal data, for 7. An IPv6 address counts as its /64.
- **The worst come first**: what is out of the ordinary, then by limits reached, logins refused, changes and requests.
  Out of the ordinary is any limit reached, 20 refusals, 20 MB of growth, or at least three times the requests or
  changes that are usual for it, once they are many. One with no past to compare with has to use a lot more.
- They are written once a minute, so a crash loses a minute of them, and the command line is that far behind.
  Sizes are measured every ten minutes, and every minute in the first hour after a start.

## The brake

Who is far over a limit gets `429` with `Retry-After` until it stops, on every surface, and is in the list. It wears
off by itself: suspending somebody is always up to a person.

| A minute | Option | Environment | Default |
|---|---|---|---|
| Requests of a person or an agent | `--limit-requests` | `FEEDME_LIMIT_REQUESTS` | 1200 |
| Changes by a person or an agent | `--limit-writes` | `FEEDME_LIMIT_WRITES` | 300 |
| Requests of a workspace's agents together | `--limit-workspace-requests` | `FEEDME_LIMIT_WORKSPACE_REQUESTS` | 6000 |
| Changes in a workspace together | `--limit-workspace-writes` | `FEEDME_LIMIT_WORKSPACE_WRITES` | 1500 |
| Requests of an address whose token or session is not accepted | `--limit-refused` | `FEEDME_LIMIT_REFUSED` | 60 |

- Twice as many can come at once after a quiet while, and `0` is no limit. For comparison, the busiest minute of
  feedme's own board, with several agents at work, has 25 changes; importing a wiki by script can reach the limit, and
  has to wait when told to.
- Changes over the limit hold up the requests that come next, reads included.
- A workspace over its limits holds up its agents, not its people.
- An address is held up only for what is not accepted: an office or a CI service shares one, and those in it with a
  good token or session notice nothing. Logins have a limit of their own, of 5 wrong passwords in 15 minutes.
- Behind a proxy, set `FEEDME_TRUST_PROXY`, or every address is the proxy's.

## Reports

Everybody in a workspace, viewers and agents included, can report a card, a comment, a page, a file attached to one, or the workspace:
"Report abuse" under a card or a page, `report_abuse` in MCP, `feedme report`, or the [API](api.md#reports-of-abuse).

```sh
feedme admin reports                                          # those that wait
feedme admin read-report 4f1c09ab27de --as ana
feedme admin close-report 4f1c09ab27de --outcome "Suspended the agent" --as ana
```

- A report has the reason, who sent it, who wrote what it is about, and **a copy of that one thing as it was then**. That
  is all an admin sees: it opens nothing else of the workspace, and still shows what was changed afterwards.
- **Of a file, a report has its name, type, size and SHA-256**, and who attached it. The bytes are not copied, and an admin
  has no way to open the file, which may be private and have been reported by mistake or in bad faith. The hash is of
  the file as feedme keeps it, for a photo without its metadata, so it can differ from that of the original.
- **Reading one is recorded** in the audit log, and so is dealing with it.
- Nobody in the workspace is told that there was a report, its admins included. Whoever sent it gets a reference, and no
  answer.
- The copy is dropped 30 days after the report is dealt with. The rest stays.
- A person or an agent can send 10 in a day, and a workspace 50.

## Files

`/admin/files` and `feedme admin files` count the files that were [refused](configuration.md#which-files-are-taken), by day
and reason, for 90 days: neither who sent them, nor their names, nor what was in them. What an
[antivirus](configuration.md#an-antivirus) found also has the account that attached it, which may be in somebody else's
hands: consider [suspending](#suspending) it until its person knows.

An admin can remove an attached file by its id, which a report has, without a way to see it: only its type, size, SHA-256,
workspace, and who attached it.

```sh
feedme admin show-file 0197…
feedme admin remove-file 0197… --reason "Malware, report 3f2a…" --as ana
feedme admin remove-file 0197… --reason "Malware, report 3f2a…" --as ana --every-copy   # asks first, with how many
```

`--every-copy`, or the second button at `/admin/files`, removes every file with the same bytes, in all workspaces. Each is a
removal of its own: if it is cut short, run it again. A photo is compared as feedme keeps it. The activity of each
workspace says that the system removed the file, and the audit log says who did and why. The bytes are deleted
[some weeks later](operations.md#files), or now with `feedme admin delete-removed-files`.

## Suspending

```sh
feedme admin suspend user rui --reason "Your agents flood other boards" --until 2026-12-30 --as ana
feedme admin suspend agent casa/codex-api --reason "It retries without a pause" --as ana
feedme admin suspend workspace casa --reason "…" --note "third time" --as ana
feedme admin ban rui --reason "…" --as ana                    # a person, without an end
feedme admin reinstate user rui --reason "Talked it over" --as ana
feedme admin show user rui                                     # who that is, and what was done about them
feedme admin suspensions                                      # who is, and workspaces with no active admin
feedme admin audit-log
```

- **Nothing is deleted**, and it can be undone at any time. Without `--until` it has no end; with it, it is over as
  that day begins, in UTC. Suspending again changes the reason and the end.
- **A ban does not turn into a suspension by accident**: `suspend` refuses who is banned, and says since when and by whom.
  Reinstate them first. At `/admin` it can be done in one step, by who sees the ban on the page. A page of `/admin`
  changes nothing if what holds is no longer what it showed: it shows what holds now, and keeps what was typed.
- **It holds from the next request on**, on every surface: pages, API, MCP and event streams, which get nothing
  more. An open stream closes at once if it was done at `/admin`, and within 15 seconds if at the command line,
  which is another process.
- **One-time codes** that connect an agent end for good: those that whoever is suspended made, and those for an agent
  that stops. While it holds, nobody can make another for that agent, and the page that connects agents gives no token
  for it. It says that the agent is suspended, and not why, until when, or whether it is the agent or its person.
  Whoever tries a code is only told that it does not work, as with any other.
- **Cards assigned to an agent that stops** go to whichever agent asks for the next one, until it is reinstated. Those
  assigned to a suspended person stay theirs.
- **`--reason` is what they are told**, so write it for them, in their language. `--note` is for the instance's
  admins only. Set [`FEEDME_CONTACT`](configuration.md) to say where to appeal: they are shown it with a
  reference, which `suspensions` lists too.

| Suspended | What stops | Who is told |
|---|---|---|
| A person | Their sessions, for good: they log in again afterwards. The agents they answer for (`created_by`), in every workspace, which let go of their cards | The person, in the place of any page, and as they log in. The agents, without the reason |
| An agent | Its tokens, which work again afterwards. It lets go of its cards | The agent: to stop, not to retry, and to tell its user |
| A workspace | Everything in it, for everyone. Its claims run out by themselves | Its members and agents. To others it does not exist, as before |

**Workspaces of a suspended person** go on for the others. One that is left without an active admin goes on too, for
its members and their agents, but nobody manages it: `suspend` says which, and `suspensions` and `/admin` list
them. Name another admin with `feedme admin set-member --role admin`, which also works on a suspended workspace, or
suspend it.

**A ban** is a person's suspension without an end that also keeps the username from being used again, even
once the account is gone. Reinstating the person frees it.

## Who may, and what is kept

- Only people who are instance admins, and the operator at the command line. **Never an agent**, whatever its role:
  there is no API or MCP call for any of this.
- Nobody can suspend themselves, nor the last instance admin who is not suspended.
- `/admin` asks for the password again before a suspension or a ban. At the command line, `--as` says who does it:
  whoever holds the database files is believed, and the log says it came from there.
- Every action goes to a log with who, whom, when and why, which nothing in feedme changes or deletes.
