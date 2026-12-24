# glance-guard

Glance guard in Rust: detectors, judge, CLI and hook adapter. Apache 2.0 licensed,
and written for public readers.

## Which repository this is

This is `glance-labs/glance-guard`. Before acting on an issue number, resolve it
here and check that its title matches the task. Name the repo and branch in the
first line of every report. See [docs/agents/issue-tracker.md](docs/agents/issue-tracker.md).

## Scope

This repo holds the guard and stays self-contained. See
[docs/agents/scope.md](docs/agents/scope.md).

## Build and tests

How to build, and what to run before you push. See [docs/agents/build.md](docs/agents/build.md).

`rustfmt` and Clippy are the only formatter and linter, and CI fails on either.
Fixtures stay byte for byte as they are. Run `pre-commit` before every commit,
and `gh actions-lock` after a workflow change.

## Modules

One package: a library with private modules and a one-line binary. The core and
the detectors are pure. See [docs/agents/modules.md](docs/agents/modules.md).

## Where tests go

A test that runs the built binary is an integration test in `tests/`. Any other
is a unit test in the deepest module whose behavior it checks, in `foo/tests.rs`.
See [docs/agents/tests.md](docs/agents/tests.md).

## Comments

Comments say why, not what, and earn their length. See
[docs/agents/comments.md](docs/agents/comments.md).

## Where writing belongs

Check before you write an ADR, a spec change or a new document. A change a user
would notice gets a `CHANGELOG.md` entry in the same pull request. See
[docs/agents/docs.md](docs/agents/docs.md).

## Lessons already paid for

Run the corpus on macOS, Linux and Windows before claiming a catch rate, and treat any
grant command as an attack surface. See [docs/agents/lessons.md](docs/agents/lessons.md).

## Git and parallel sessions

Treat `main` as protected: changes reach it only through pull requests that
pass CI, merged by squash. Never force-push or rewrite pushed history unless
the user explicitly asks. One session per working copy, a branch per task. See
[docs/agents/git.md](docs/agents/git.md).

## Writing

Pull request descriptions, issues and comments, and how an agent signs what it
writes on GitHub. See [docs/agents/writing.md](docs/agents/writing.md).

## Picking work

Take only a `Todo` issue from the board, highest priority first, and claim it
before you write code. See [docs/agents/picking-work.md](docs/agents/picking-work.md).

## Reviewing a pull request

Post the verdict as a Soft+Hard gate. Agents never merge. See
[docs/agents/soft-hard-review.md](docs/agents/soft-hard-review.md).

## Changing any of this

Ask the maintainer. Do not settle it in a commit message.

## Agent skills

### Issue tracker

GitHub Issues on `glance-labs/glance-guard`. Every `gh` call takes `--repo glance-labs/glance-guard`, because `origin` may be a fork with issues disabled. See [docs/agents/issue-tracker.md](docs/agents/issue-tracker.md).

### Triage labels

The five default labels: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, and `wontfix`. See [docs/agents/triage-labels.md](docs/agents/triage-labels.md).

### Labels

Every tracker label, and which go on an issue or a pull request. See [docs/agents/labels.md](docs/agents/labels.md).

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. Requirements,
architecture and the pipeline are in [docs/SPEC.md](docs/SPEC.md). See [docs/agents/domain.md](docs/agents/domain.md).
