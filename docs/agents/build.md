# Build and tests

```
cargo build
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

Run all four before you push. CI runs the same checks on Linux and Windows. If
you change `scripts/release_prep.py`, also run
`python3 scripts/test_release_prep.py`, once its one dependency is installed:
`pip install --require-hashes -r scripts/requirements.txt`.
For now, while GitHub is short of macOS runners, a pull request gets macOS only
with the `ci-macos` label. `main` and releases always run macOS.

- **Add `ci-macos`** when the diff touches behavior that differs on macOS, such
  as paths, symlinks or the file system, unless you ran the tests on a Mac. A
  release pull request needs no label: Prepare Release starts CI and Build on
  it, and those runs include macOS.
- **Do not wait for a macOS job** on any other change.

Run `pre-commit install` once per clone. The hooks cover formatting, Clippy,
spelling, comment length, shell and workflows, and CI runs them on every file.
Run `pre-commit run --files <touched>` before you commit, stage what it fixes,
and never skip it with `--no-verify`. `scripts/refuse-no-verify.sh` is an
optional Claude Code hook that refuses a commit or push that does. Turning it on
is in [CONTRIBUTING.md](../../CONTRIBUTING.md#optional-keep-claude-code-from-skipping-the-hooks).

- **Leave `GLANCE_DISABLE` unset:** with it set to `1` the guard is off, and a
  corpus run reports no catches.
- **Give a test its own home:** the guard keeps its state in `~/.glance`, which a
  test must never read or write. [tests.md](tests.md) says how.
- **Run a build by hand with `--state-dir <path>`:** on the hook's command and
  on every command you type, so your own `~/.glance` stays as it was. The
  README's [Trying a build apart from your own setup](../../README.md#trying-a-build-apart-from-your-own-setup)
  has a hook for one Claude Code session.

## Workflows

`.github/workflows/actions.lock` pins every action to a commit, so a `uses:`
line carries a readable tag.
[gh-actions-lock](https://github.com/github/gh-actions-lock) writes it. Install
it with `gh extension install github/gh-actions-lock`.

- **After adding a workflow or changing a `uses:`:** run `gh actions-lock` and
  commit the lockfile with the workflow. A `uses:` the lockfile does not cover
  keeps that workflow from starting.
- **Review a lockfile diff like a dependency bump:** each changed commit is new
  code that runs in CI.
- **On a `ref-moved` warning or a `tag-commit-mismatch` error:** the tag points
  at a different commit than the locked one. Find out why upstream before you
  run `gh actions-lock --relock`.
- **Never pass `--accept-moved` in a script or workflow:** it accepts a pin
  whose commit is gone upstream, which is the case the lockfile exists to stop.

The Security workflow runs `cargo audit` on every pull request, on `main`, and
nightly.

## What the guard must do

What the guard must do is in [docs/SPEC.md](../SPEC.md). Treat the spec as
intent, the tests as truth.
