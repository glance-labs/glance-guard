# Issue tracker: GitHub

Issues and PRDs for this repo live as GitHub issues on `glance-labs/glance-guard`. Use the `gh` CLI for all operations.

## Which repository this is

| | |
|---|---|
| Remote | `glance-labs/glance-guard` |
| Local path | any checkout or worktree whose remotes include `glance-labs/glance-guard` |
| Issue references | always `glance-labs/glance-guard#NN`, never a bare `#NN` |

## Before acting on any issue or backlog number

A number that arrives from a chat message, a work order or a handoff is a claim,
not an address. The same number exists in every other repo. Resolve it here
before you touch code:

1. Confirm `git remote -v` in your working directory lists `glance-labs/glance-guard`.
   If it does not, stop and say which tree you are actually in.
2. Run `gh issue view NN --repo glance-labs/glance-guard` and read the title.
3. Compare that title to how the task was described to you. If they do not
   describe the same defect, stop and ask. Matching numbers are not a match.

Skipping step 2 is how a session's work lands in the wrong repository.

## When you report back

Name the repo and the branch in the first line of every report, in the
`glance-labs/glance-guard` form. A report that says only "#52 is done" is not reviewable.

## The board

Work is tracked on the `glance-labs` project board **Glance Guard**, org
project `2`. Its `Status` field holds `Ice Box`, `Human Triage`, `Todo`,
`In Progress` and `Done`. Status lives on the board, not on the issue, so
`gh issue list` cannot see it; `gh project item-list 2 --owner glance-labs` can.
Writing to the board needs a token with the `project` scope.

- **An issue you file goes on the board:** `Human Triage` while it is
  `needs-triage`, `Todo` once it is scoped. An issue missing from the board is
  invisible to whoever picks work from it.
- **Closing an issue moves its card to `Done`.** Check it did.

## Conventions

- **Create an issue**: `gh issue create --repo glance-labs/glance-guard --title "..." --body "..."`. Use a heredoc for multi-line bodies.
- **Read an issue**: `gh issue view <number> --repo glance-labs/glance-guard --comments`, filtering comments by `jq` and also fetching labels.
- **List issues**: `gh issue list --repo glance-labs/glance-guard --state open --json number,title,body,labels,comments --jq '[.[] | {number, title, body, labels: [.labels[].name], comments: [.comments[].body]}]'` with appropriate `--label` and `--state` filters.
- **Comment on an issue**: `gh issue comment <number> --repo glance-labs/glance-guard --body "..."`
- **Apply / remove labels**: `gh issue edit <number> --repo glance-labs/glance-guard --add-label "..."` / `--remove-label "..."`. Which names go on an issue or a pull request is [labels.md](labels.md).
- **Close**: `gh issue close <number> --repo glance-labs/glance-guard --comment "..."`

Do not infer the repo from `git remote -v`. A checkout's `origin` may be a fork, which has issues disabled. Always pass `--repo glance-labs/glance-guard`, and refer to issues as `glance-labs/glance-guard#NN`, per `AGENTS.md`.

## Pull requests as a triage surface

**PRs as a request surface: no.** _(Set to `yes` if this repo treats external PRs as feature requests; `/triage` reads this flag.)_

When set to `yes`, PRs run through the same labels and states as issues, using the `gh pr` equivalents (each with `--repo glance-labs/glance-guard`):

- **Read a PR**: `gh pr view <number> --repo glance-labs/glance-guard --comments` and `gh pr diff <number> --repo glance-labs/glance-guard` for the diff.
- **List external PRs for triage**: `gh pr list --repo glance-labs/glance-guard --state open --json number,title,body,labels,author,authorAssociation,comments` then keep only `authorAssociation` of `CONTRIBUTOR`, `FIRST_TIME_CONTRIBUTOR`, or `NONE` (drop `OWNER`/`MEMBER`/`COLLABORATOR`).
- **Comment / label / close**: `gh pr comment --repo glance-labs/glance-guard`, `gh pr edit --repo glance-labs/glance-guard --add-label`/`--remove-label`, `gh pr close --repo glance-labs/glance-guard`.

GitHub shares one number space across issues and PRs, so a bare `#42` may be either — resolve with `gh pr view 42 --repo glance-labs/glance-guard` and fall back to `gh issue view 42 --repo glance-labs/glance-guard`.

## When a skill says "publish to the issue tracker"

Create a GitHub issue on `glance-labs/glance-guard`.

## When a skill says "fetch the relevant ticket"

Run `gh issue view <number> --repo glance-labs/glance-guard --comments`.

## Wayfinding operations

Used by `/wayfinder`. The **map** is a single issue with **child** issues as tickets. All commands take `--repo glance-labs/glance-guard`; all `gh api` paths use `repos/glance-labs/glance-guard/...`.

- **Map**: a single issue labelled `wayfinder:map`, holding the Notes / Decisions-so-far / Fog body. `gh issue create --repo glance-labs/glance-guard --label wayfinder:map`.
- **Child ticket**: an issue linked to the map as a GitHub sub-issue (`gh api` on the sub-issues endpoint). Where sub-issues aren't enabled, add the child to a task list in the map body and put `Part of #<map>` at the top of the child body. Labels: `wayfinder:<type>` (`research`/`prototype`/`grilling`/`task`). Once claimed, the ticket is assigned to the driving dev.
- **Blocking**: GitHub's **native issue dependencies** — the canonical, UI-visible representation. Add an edge with `gh api --method POST repos/glance-labs/glance-guard/issues/<child>/dependencies/blocked_by -F issue_id=<blocker-db-id>`, where `<blocker-db-id>` is the blocker's numeric **database id** (`gh api repos/glance-labs/glance-guard/issues/<n> --jq .id`, _not_ the `#number` or `node_id`). GitHub reports `issue_dependencies_summary.blocked_by` (open blockers only — the live gate). Where dependencies aren't available, fall back to a `Blocked by: #<n>, #<n>` line at the top of the child body. A ticket is unblocked when every blocker is closed.
- **Frontier query**: list the map's open children (`gh issue list --repo glance-labs/glance-guard --state open`, scoped to the map's sub-issues / task list), drop any with an open blocker (`issue_dependencies_summary.blocked_by > 0`, or an open issue in the `Blocked by` line) or an assignee; first in map order wins.
- **Claim**: `gh issue edit <n> --repo glance-labs/glance-guard --add-assignee @me` — the session's first write.
- **Resolve**: `gh issue comment <n> --repo glance-labs/glance-guard --body "<answer>"`, then `gh issue close <n> --repo glance-labs/glance-guard`, then append a context pointer (gist + link) to the map's Decisions-so-far.
