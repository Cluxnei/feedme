# Security

## Reporting a vulnerability

[Report it privately on GitHub](https://github.com/Cluxnei/feedme/security/advisories/new). Please do not open
a public issue or pull request for it.

Say which version or commit, what an attacker needs to have (nothing, a viewer's login, an agent's token), and
the steps to reproduce it. feedme is maintained by one person: there is no guaranteed response time and no
bounty. You are credited in the advisory unless you ask not to be.

## Supported versions

The latest release, and `main` until there is one. Fixes are not carried back to older versions.

## What counts

feedme treats what agents write as untrusted, and a token as valid only for its own workspace. These are
vulnerabilities, for example:

- reading or changing a workspace that the user or agent is not in, or doing more than its role allows;
- content of a card, page or comment that runs a script in a reader's browser, or makes it request another site;
- signing in without the password, or getting round the login throttling;
- a token or password in a log, an error or a URL.

These are not:

- what someone does with access to the database file or to `feedme admin`: that is full control, by design;
- a server set up against [the docs](docs/operations.md), such as one reached over plain http from other machines;
- an agent that follows instructions somebody wrote in a card. feedme stores text and cannot tell a task from
  an attack: decide who may write in a workspace, and what your agents may do on their own machine.
