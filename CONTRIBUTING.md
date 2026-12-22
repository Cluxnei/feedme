# Contributing

Bug reports, fixes and docs are welcome. For a new feature or a change in behaviour, open an issue first:
feedme leaves several things out on purpose, and it is better to find that out before you write the code.

Issues and pull requests can be in English or Portuguese. Code, comments, commits and docs are in English;
the web interface is in English and Brazilian Portuguese, and a new text needs both ([how](CLAUDE.md#adding-a-text)).

## Set up

You need Rust, through [rustup](https://rustup.rs), and a C compiler. `rust-toolchain.toml` picks the
version. There is no Node in the build.

```sh
git clone https://github.com/Cluxnei/feedme && cd feedme
cargo run -- admin init --username ana --workspace home   # once; asks for a password
cargo run -- serve                                        # http://localhost:3000
```

The database is `data/feedme.db`. Delete `data/` to start again. Every component of the interface is at
<http://localhost:3000/design>.

## Before you open a pull request

CI runs these:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
scripts/check-asset-budget.sh                                  # JS up to 5 KB, CSS up to 10 KB, gzipped
docker build -t feedme . && scripts/smoke-test-image.sh feedme
```

While you work, `cargo test --test board` runs one file of `tests/`.

- Keep a pull request to one change, and title it as a [conventional commit](https://www.conventionalcommits.org):
  `feat: …`, `fix: …`, `docs: …`. The title becomes the line in the history.
- Test what you changed. For a service function, that is at least who may call it, that another workspace
  cannot see it, and the event it records.
- For a change people can see, add a screenshot, in light and dark.
- Never edit a migration that has been merged. Add a new one.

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
