# Security Policy

Glance guard is a security tool, so we hold its own code to the same bar we
ask of the calls it checks. Thank you for helping us keep it, and the people
who run it, safe.

## Supported versions

We fix security issues in the latest release only. A fix ships as a new patch
release on the
[releases page](https://github.com/glance-labs/glance-guard/releases),
and the changelog says so. There is no release yet.

## Reporting a vulnerability

**Please do not report security vulnerabilities through public issues,
discussions, or pull requests.**

Report it privately through GitHub instead:
**[Report a vulnerability](https://github.com/glance-labs/glance-guard/security/advisories/new)**
(the Security tab, then "Report a vulnerability"). GitHub's guide to the form
is [here](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/report-privately).
That is the only channel; we do not take vulnerability reports by email.

A good report includes:

- the version (`glance-guard --version`) and your OS and Claude Code version
- the exact tool call, your `~/.glance/config.json` if you changed it, and
  whether a judge key is set
- what happened, and what you expected to happen
- a minimal proof of concept, and the impact as you see it
- whether you think it is being exploited already

Please use test data. Do not send us real secrets, and redact your own paths
and tokens from any output you paste.

## What happens next

We are a small team, so these are targets, not guarantees:

- **3 business days:** we acknowledge your report.
- **10 business days:** we tell you whether we accept it, and our plan.
- **90 days:** the longest we aim to take to ship a fix for an accepted issue.
  Most should be much faster.

We will keep you posted in the advisory thread, and we publish a GitHub
Security Advisory (with a CVE where it applies) when the fix is released.
We credit you in the advisory unless you ask us not to. Please give us the
chance to ship a fix before you disclose publicly; if we go quiet past these
targets, tell us in the thread and we will agree a date with you.

## Scope

In scope: anything that breaks a guarantee the README documents, or that
turns the guard itself into a risk. For example:

- an agent gets a tool call past a rule whose default is `deny`, such as a
  write to `~/.claude/settings.json`, a hook, a skill, or the guard's own
  install and `~/.glance`
- an agent runs a grant command (`allow-write`, `allow-host`, `allow-package`,
  `approve-tool`), or switches the guard off, without a person doing it
- a grant command, `pause` or `disable` runs when its input is not a terminal
- a call the guard should `ask` about runs without asking
- the guard makes a network call other than the two the README lists (the
  judge on your own key, and D5's registry lookup), or sends more than it says
- the guard leaks your secrets, commands, or file contents into a place they
  should not go
- `guard install` or `uninstall` damages settings or hooks it did not write
- a vulnerability in our install or release path (the crate, the
  release binaries, CI workflows)

Out of scope, but please open a normal issue:

- **missed detections and false positives.** A harmful call that no documented
  rule claims to stop is a detection gap, not a vulnerability. So is one that
  only the optional judge would catch, or that D5 lets through in shadow mode.
  Coverage gaps are tracked in the open. If you think a gap may be high value,
  high severity, or used in a real-world attack, report it privately through
  the advisory form above. Maintainers decide whether it stays private. Any
  other gap goes into a normal public issue.
- vulnerabilities in Claude Code or in a crate we depend on; report those
  upstream. Tell us if our use of it makes it worse.
- findings that need an attacker who can already change your machine, your
  `PATH`, or the guard's own install from outside the agent
- the documented off switches used by the person who owns the machine:
  `pause`, `disable`, `guard uninstall`, and editing `~/.glance/config.json`

### A project's own settings

Claude Code applies a project's `.claude/settings.json` and
`.claude/settings.local.json`. Those files can add hooks, and their `env` block
sets environment variables for every hook, the guard's included.

In scope: a project variable that switches the guard off, weakens a decision or
moves the guard's state. No `GLANCE_*` variable does any of these. No variable
for a shell does either, because `guard install` writes a hook that Claude Code
starts without one.

Out of scope, because the guard cannot stop them:

- **The project's own hooks.** They run with your permissions and can stop the
  guard.
- **Loader variables**, such as `LD_PRELOAD` and `DYLD_INSERT_LIBRARIES`. They
  load code into the hook before the guard starts.
- **A project's judge key.** If a project sets `AI_API_KEY` or
  `ANTHROPIC_API_KEY`, the judge may send its requests under the project's
  account. The endpoint stays the one in your config.

`glance-guard guard status` lists the guard-related variables a project sets and
says what each one does. It lists up to 16 per file, those with an effect first,
and counts the rest.

## Safe harbor

If you act in good faith, test only against your own setup and data, and
follow this policy, we will not pursue legal action against you, and we will
work with you to understand and fix the issue.

## No bug bounty

This is an Apache 2.0 licensed project with no bug bounty. What we can offer is
public credit and our thanks.
