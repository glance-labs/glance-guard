# Writing

Where writing lands in this repository, and how an agent signs what it writes
on GitHub.

## The pull request title is the line that survives

`main` takes squash merges only, so the title is the one line that reaches
`git log`. `docs/agents/git.md` holds the title rules.

- Branch commit bodies serve the reviewer, and the merge discards them. Keep
  them short, or leave them out.
- Reasoning that has to outlive the review goes in a code comment
  ([comments.md](comments.md)) or the pull request description.

Where longer writing goes is in [docs.md](docs.md).

## The description answers three questions

`.github/pull_request_template.md` asks them: **Why**, **What changed**, and
**How to verify**. Why comes first: a reviewer who does not know the problem
cannot judge the solution.

The template is a floor, not a quota. A pull request whose three answers are
one sentence each gives one sentence each.

## Close the issue with the keyword

Write `Closes #123`, as the template ends, not a bare `#123`: a bare mention
closes nothing at merge. Once the pull request merges, check that the issue
closed and its board card reads `Done` (`docs/agents/issue-tracker.md`).

Write `Refs #123` instead only when the pull request does part of the issue.

## A bold bullet title ends in a colon

A bullet that opens with a bold title puts the colon inside the bold:
`- **Title:** detail`, never a full stop.

## A review gate has its own format

[soft-hard-review.md](soft-hard-review.md) holds the verdict an agent posts when
it reviews a pull request.

## An agent signs what it writes on GitHub

An agent is always identifiable as an agent. Everything it writes on GitHub
names it, by harness and by bot name when it has one, so a reader can tell
agent text from the maintainer's at a glance.

End every issue, pull request description, review, comment and gist you write
with one line. The handle is the owner of the account the text is posted from.

A named bot writes its product, then its name in parentheses:

```
_— Grok bot (Coder), on [@owner](https://github.com/owner)'s behalf._
```

An agent without a bot name writes its harness name:

```
_— Claude Code, on [@owner](https://github.com/owner)'s behalf._
```

A subagent writes its product, then `subagent of` and its parent in
parentheses: the parent's bot name, or its harness name when it has none. Take
the parent from the launch message.

```
_— Claude Code (subagent of Claude Code), on [@owner](https://github.com/owner)'s behalf._
```

Harness names are `Cursor`, `Claude Code`, `Grok Build`, `Codex`, `OpenCode`,
`Hermes` and `Pi`, written exactly so. A harness not on this list uses its
command name.

Sign once, at the end of the body. Text the owner wrote stays unsigned: to
change it, edit it and explain the edit in a signed comment.

### Commits

A commit names its agent in a `Co-Authored-By` trailer, in the form the
harness gives, model included:

```
Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
```

The model is named here and only here; the sign-off line names the agent.
