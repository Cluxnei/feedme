<!-- Title: a conventional commit, like "fix: keep a claim when its lease is renewed late" -->

## What changes, and why

<!-- Link the issue, if there is one: Fixes #123 -->

## Changelog

<!-- One line per change that people who use feedme will notice: "feat: …" or "fix: …", in whole sentences.
Leave the block empty for the title to be the entry; only feat, fix and perf are listed. CONTRIBUTING.md has more. -->

```text
BEGIN_COMMIT_OVERRIDE

END_COMMIT_OVERRIDE
```

## How you checked it

<!-- Commands, tests, and a screenshot in light and dark if people can see the change -->

- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and the tests I touched pass
- [ ] docs/ says the same as the code
- [ ] I have read and run this change myself, whoever or whatever wrote it
