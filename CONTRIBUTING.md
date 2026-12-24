# Contributing to Glance guard

How to build, test and send a change.

## Contents

- [Build](#build)
- [Test](#test)
- [Commits and pull request titles](#commits-and-pull-request-titles)
- [D5 is in shadow mode](#d5-is-in-shadow-mode)
- [How a call is decided](#how-a-call-is-decided)

## Build

Install Rust with [rustup](https://rustup.rs). `rust-toolchain.toml` names the
toolchain, and rustup installs it on the first build.

```
cargo build
```

If your hook runs from this checkout, D2 protects the checkout, and an agent's
edits to it are blocked.

## Test

```
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

CI runs the same checks on Linux and Windows. It adds macOS when a maintainer
puts the `ci-macos` label on the pull request, and on every merge to `main`.

Install the git hooks with [pre-commit](https://pre-commit.com), which also
checks spelling, shell and workflows. They need `shellcheck` on your `PATH`:

```
pre-commit install
```

Where a module goes is in [docs/agents/modules.md](docs/agents/modules.md), and
where a test goes is in [docs/agents/tests.md](docs/agents/tests.md).

- **Check that your own guard is on:** with it paused or disabled, the corpus
  still runs, but your agent session is unguarded. `glance-guard guard status`
  says which.
- **Give a test its own home:** the guard keeps its state in `~/.glance`, and a
  test must not touch yours. A unit test passes a scratch home to
  `Machine::new`. A test that runs the binary sets `HOME`, and `USERPROFILE`
  for Windows, to a scratch directory.
- **Try a build by hand with `--state-dir <path>`:** the hook and every command
  take it, and your own `~/.glance` stays as it was. The README's
  [Trying a build apart from your own setup](README.md#trying-a-build-apart-from-your-own-setup)
  has a hook for one Claude Code session.
- **Never assert how long something took in an ordinary test:** a busy machine
  would fail it. Timing tests are separate.
- **An input that crashes or hangs the guard is a vulnerability:** report it as
  [SECURITY.md](SECURITY.md) describes, not in a pull request. It becomes a
  regression test with the fix.

### Optional: keep Claude Code from skipping the hooks

`scripts/refuse-no-verify.sh` is a Claude Code `PreToolUse` hook. It refuses a
`git commit` or `git push` that Claude runs with `--no-verify`, or a commit with
`-n`, and tells Claude to run `pre-commit` and fix what it reports. It does not
affect commands you type yourself.

It is off by default. `.claude/` is gitignored, so each clone turns it on for
itself. Put this in `.claude/settings.json` at the root of your checkout, or
merge it into the `hooks` you already have there:

```json
{
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          {
            "type": "command",
            "command": "bash \"$CLAUDE_PROJECT_DIR\"/scripts/refuse-no-verify.sh"
          }
        ]
      }
    ]
  }
}
```

## Commits and pull request titles

Work on a branch and open a pull request against `main`. CI has to pass.

`main` takes squash merges only, so your commits become one, and the pull
request title is the line that reaches `git log`. Titles follow Conventional
Commits:

```
<type>[optional scope]: <description>
```

The types are `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `ci`, `build`,
`chore` and `revert`.

- **Pick the type by what the change is for:** a fix that ships with its
  documentation is a `fix`, not `docs`.
- **Add a scope only when it narrows something:** such as `d2`, `judge` or
  `install`.
- **Write the description as an imperative sentence:** capitalized, no full
  stop.
- **Mark a breaking change with `!` before the colon:** `feat(cli)!: ...`, and
  say what breaks.

For example:

```
fix(d3): Stop missing secrets past the scan cap
docs: Call pause and disable the owner's off switches
```

The full table is in [docs/agents/git.md](docs/agents/git.md). Fill in the pull
request template: why, what changed, and how to verify it.

If a user of the guard would notice your change, add an entry under
`## Unreleased` in `CHANGELOG.md`: a paragraph that opens with a bold one-sentence
headline. Leave the `version` in `Cargo.toml` and the released sections alone.
Releases are the maintainers' decision.

## D5 is in shadow mode

`d5_mode` defaults to `"shadow"`. D5 evaluates every install command, writes
what it *would* have decided to `trace.jsonl` with `source: "D5"` and
`shadow: true`, and returns no verdict. Zero user-visible effect.

The exceptions are a download that the same command runs, such as `curl … | sh`,
and a command that D5 cannot read to the end. Both are stopped in every mode.

Promotion to `"ask"` and then `"enforce"` is a **data decision**, taken after a
week of real `trace.jsonl` shows a would-have-denied list containing zero
legitimate installs. It is not a code change: `d5_mode` is the only thing that
moves.

[ADR-0011](docs/adr/0011-d5-gates-and-shadow-rollout.md) records why, and
when D5 leaves shadow mode.

## How a call is decided

Every path one tool call can take through the guard. An allow never skips
Claude Code's own permission prompt, so the guard can only add a check, never
remove one.

```mermaid
---
title: "Glance guard: one tool call, from the hook to the answer"
---
stateDiagram-v2
  s0: A tool call arrives
  s1: No detector objects
  s2: Deny, with the rule and the reason
  s3: A detector asks
  s4: Allow: Claude Code's own permissions apply
  s5: Ask you (a deny in dontAsk mode)
  s6: No answer: Claude Code decides alone
  s7: The judge reads the write
  s8: The judge compares the call with your request
  [*] --> s0
  s0 --> s1: the detectors let it through
  s0 --> s2: a detector denies
  s0 --> s3: a detector asks, or the command is too long to parse
  s0 --> s4: the guard is paused or off, the tool is allowlisted, or the call reads a file
  s0 --> s5: the call is too large to scan
  s0 --> s6: the guard fails, or runs past its time limit
  s1 --> s5: D5 asks about the download or install
  s3 --> s5: the ask stays
  s1 --> s2: D5 denies the download or install
  s3 --> s2: D5 denies the download or install
  s1 --> s4: nothing is at stake, or there is no judge key
  s3 --> s7: D2 leaves the write to the judge [judge key]
  s1 --> s8: the call matters [judge key]
  s7 --> s4: the judge allows
  s7 --> s5: the judge does not allow
  s8 --> s4: the judge allows
  s8 --> s5: the judge asks, or cannot answer
  s8 --> s2: the judge denies
```

The chart is drawn from a TLA+ model that TLC, the TLA+ model checker, verifies.
It checks that an ask never turns into an allow and that a deny always stands. A
change to the stages in `src/core.rs` updates the model in
[`docs/statecharts/`](docs/statecharts/README.md) and this chart in the same pull
request. The exact order of the checks is in the
[specification](docs/SPEC.md#pipeline).
