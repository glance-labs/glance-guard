# Where writing belongs

**Litmus:** if changing it next month leaves the architecture the same, it does
not belong in an ADR.

| Artifact | Holds | Mutable |
|---|---|---|
| `docs/adr/` | One hard-to-reverse decision, why, and the rejected alternatives | Decision no (supersede it), wording yes |
| `docs/SPEC.md` | What the guard must do, its architecture and pipeline | With the product |
| `GLOSSARY.md` | What each term means | Yes |
| `README.md` | What an owner needs to install and use the guard | With the product |
| `CONTRIBUTING.md` | How a person builds, tests and sends a change | Yes |
| `CHANGELOG.md` | What a release changes for the people who use the guard | `## Unreleased` yes, a released section no |
| `docs/agents/` | The rules an agent follows here, one topic per file | Yes |
| `docs/research/` | A dated investigation | No |
| `docs/statecharts/` | The TLA+ model of the pipeline, and the chart `CONTRIBUTING.md` shows | With the pipeline |
| Issue or pull request | Work, acceptance, verification | Yes |
| Code comment | The local why, beside the code ([comments.md](comments.md)) | With the code |

`AGENTS.md` stays short: one or two sentences per topic, and a link.

## The changelog

`CHANGELOG.md` tells a user of the guard what a release changes for them. It is
not a log of the work. Anyone may add to `## Unreleased`, and the maintainers
review each entry with the pull request.

**Add an entry in the same pull request** when a user of the guard would notice
the change. When in doubt, leave it out.

| A user would notice | A user would not |
|---|---|
| A call that gets a different verdict | A refactor, a rename inside the code |
| A command, flag, config key or variable added, removed or changed | A test, a fixture, CI |
| Different output from a command, or a different reason or rule name | A comment, an ADR, agent docs |
| A fix for a bug they could hit | A dependency bump with no effect on them |

- **Four groups, in this order:** `### Breaking`, `### Added`, `### Changed`,
  `### Fixed`. Add the heading when it is missing, and add no other group.
  `Breaking` is for a change that makes the user do something, a removal
  included.
- **An entry is a paragraph that opens with a bold headline:** one sentence that
  stands alone, because the release notes show only the headlines. Then at most
  four lines of detail: what the user sees now, and what to do about it.
- **One entry for one change:** when a later pull request changes something
  that already has an entry under `## Unreleased`, edit that entry.
- **Say what changed for the user, not how:** no module names, no issue or pull
  request numbers.
- **Leave the released sections and the version alone.** Releases are the
  maintainers' ([RELEASING.md](../../RELEASING.md)).

## ADR gates: all three, or skip it

1. **Hard to reverse:** once shipped, it cannot be undone cheaply.
2. **Surprising without context:** a reader a year from now will ask why.
3. **A real trade-off:** something was rejected, for a reason that still matters.

An easy revert, an obvious choice, or a choice with no alternative lives
somewhere else.

## What stays out of an ADR

- API, type and constant names, and file paths, outside the Evidence section
- Verification dates, build logs and work narratives
- How to run, test or reproduce something

## Editing an ADR

An edit that leaves the decision unchanged may be made in place. Filling in the
Evidence section is such an edit ([domain.md](domain.md)). A changed decision
gets a new ADR. The old one is removed, and the new one says
`**Supersedes:** [ADR-NNNN](<link pinned to a commit>) (removed).`

Take the next free number, and check it against `docs/adr/` again before you
commit. The `adr-numbers-unique` hook refuses a repeat.

## Research does not follow `main`

A `docs/research/` document describes the tree it was written against. Name that
commit once, at the top. Do not update its citations later: the number that
looks stale is the record. If a finding has shipped, add a line at the top that
says so.
