# Contributing

Bug reports, fixes and docs are welcome. For a new feature or a change in behaviour, open an issue first:
feedme leaves several things out on purpose, and it is better to find that out before you write the code.

Issues and pull requests can be in English or Portuguese. Code, comments, commits and docs are in English;
the web interface is written in English and Brazilian Portuguese, and a new text needs both ([how](CLAUDE.md#adding-a-text)).
It is translated into seventeen more by AI, and you can [correct your own language](docs/translating.md#correcting-something)
in the browser, without installing anything.

## Set up

You need Rust, through [rustup](https://rustup.rs), and a C compiler. `rust-toolchain.toml` picks the
version. There is no Node in the build.

```sh
git clone https://github.com/Cluxnei/feedme && cd feedme
cargo run -- admin init --username ana --workspace home   # once; asks for a password
cargo run -- serve                                        # http://localhost:3000
```

The databases are in `data/`: `platform.db`, and one for each workspace. Delete `data/` to start again. Every component of the interface is at
<http://localhost:3000/design>.

Then turn on the check that keeps secrets and internal data out of the repository. Everything here is public, and a
branch is public from its first push, before any pull request:

```sh
scripts/guard.sh install    # once in a clone; on Windows, in Git Bash
```

It needs Python 3.9 or later, downloads [gitleaks](https://github.com/gitleaks/gitleaks), and from then on looks at what
you commit (`pre-commit`) and at every commit you push (`pre-push`). It says the file, the line and what to do.
The hooks are the ones of the branch that is checked out, so read `.githooks/` and `scripts/guard.*` in a branch of
somebody else before you commit on it.

## Before you open a pull request

CI runs these:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
scripts/check-asset-budget.sh                                  # JS up to 5 KB, CSS up to 12 KB, gzipped; the font up to 40 KB
docker build -t feedme . && scripts/smoke-test-image.sh feedme
```

While you work, `cargo test --test board` runs one file of `tests/`.

- Keep a pull request to one change, and title it as a [conventional commit](https://www.conventionalcommits.org):
  `feat: …`, `fix: …`, `docs: …`. The title becomes the line in the history, and CI checks it.
- If it changes something for people who use feedme, write its [changelog entry](#what-goes-in-the-changelog).
- Test what you changed. For a service function, that is at least who may call it, that another workspace
  cannot see it, and the event it records.
- For a change people can see, add a screenshot, in light and dark.
- Never edit a migration that has been merged. Add a new one.
- Nothing secret or internal, in any commit, nor in the title or the description: no keys, addresses of servers, names of
  machines, home directories or people's e-mail addresses. The check `leaks` reads them all and must pass;
  `scripts/guard.sh text <file>` reads a description before you publish it. Invent what an example needs:
  `ana@example.com`, `192.0.2.10`, `/home/ana`. [Exceptions](docs/operations.md#security-checks) have a reason and a date.

Workflows, the Dockerfile, `deploy/` and what else makes a release need the maintainer's approval
([CODEOWNERS](.github/CODEOWNERS)). [docs/operations.md](docs/operations.md#releasing) says how a release is made.

### What the tests do not run

*Coverage* runs apart from CI, and its summary says which lines of `src/` no test runs; every one is in the `coverage`
file of that run. `src/service`, `src/api`, `src/mcp` and `src/web` each have a floor, in `.github/coverage.json`. It is
there so that code without a test is noticed, not as a number to raise: a test that only runs lines proves nothing, and
is not wanted. When a test would be one of those, lower the floor and say why in its `lowered` list.

## What goes in the changelog

[CHANGELOG.md](CHANGELOG.md) is for people who use feedme. Do not edit it: write the entry in the pull request's
description, in the block that the template has, and the next release collects it.

```text
BEGIN_COMMIT_OVERRIDE
feat: `feedme card list` takes `--label`, more than once for cards that have them all.
fix: A claim renewed in its last second is no longer lost.
END_COMMIT_OVERRIDE
```

- Say what people can do now, or what no longer goes wrong, not what the code does. Whole sentences, as many as it
  takes, all on one line: a line is an entry.
- `feat:` is listed under *New*, `fix:` under *Fixed*, `perf:` under *Faster*. The other types are not listed.
- When somebody must do something to upgrade, add a line `BREAKING CHANGE: …` that says what.
- With the block empty, the title is the entry. So a change that nobody who uses feedme would notice, such as the
  site, CI or a refactoring, is titled `docs:`, `ci:`, `refactor:` or `chore:`, never `feat:` or `fix:`.
- An entry can still be corrected after the merge, in the same description, until its release.

[docs/architecture.md](docs/architecture.md) says how the parts fit together. [CLAUDE.md](CLAUDE.md) has the
code layout, how to add a module and the rules that are easy to break. It is written for coding agents, and
useful to humans too.

## Pull requests written with an agent

They are welcome, on the same terms: you have read the change, you have run it, and you can answer questions
about it. Say in the description what you checked yourself.

## Security problems

Not in an issue, please. [SECURITY.md](SECURITY.md) says where.

## Conduct and licence

The [code of conduct](CODE_OF_CONDUCT.md) applies here. Contributions are under the
[MIT licence](LICENSE), like the rest.
