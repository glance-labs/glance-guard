# Git and parallel sessions

More than one session can work on this tree at once. These rules keep one
session from sweeping in or dropping another's work.

## Parallel sessions

- **One session per working copy:** need two? Run
  `git worktree add .worktrees/<topic> -b <topic>` from the repo root. Always
  put worktrees under `.worktrees/`, which is gitignored.
- **Commit before going idle:** untracked work is what gets swept in or dropped.
- **Before any destructive op:** run `git status --porcelain | grep '^??'`. If it
  lists files you did not create, another session is live. Stop.
- **Never force past a rejected push:** rejection means someone moved; merge.
- **Work on a branch, never commit to `main` directly:** name it for your task:
  `d2/windows-paths`, `docs/setup`. Open a PR, let CI go green, then merge.
- **Claim the tree:** append a line to `.WORKING` (gitignored) when you start,
  read it before destroying anything, clear it when done. This is advisory; git
  has no real file locking, so it only works if both sessions honor it.
- **If the tree is in a state you did not create:** say so and stop. Do not
  reconcile it silently.

## `main`

Treat `main` as protected. Changes reach it only through pull requests, which
must pass CI and may need review, at the maintainer's discretion.

`main` takes squash merges only, so the pull request title is the one line that
reaches `git log`. Write it as the summary a reader should find a year from now.

### The title carries its type

Titles follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/):

```
<type>[optional scope]: <description>
```

The type tells a reader scanning `git log` whether a line is a new capability,
a repair, or housekeeping they can skip. No version is derived from it.
Releases stay the owner's decision.

| Type | For |
|---|---|
| `feat` | A new capability |
| `fix` | A repair to one that misbehaves |
| `docs` | Documentation only, including `GLOSSARY.md` and `docs/adr/` |
| `test` | Tests and test tooling, with no change to what ships |
| `refactor` | A change that keeps behavior and alters structure |
| `perf` | A change made for speed or footprint |
| `ci` | Workflows, hooks, and the checks that gate a merge |
| `build` | Dependencies and packaging |
| `chore` | Everything else that touches no behavior |
| `revert` | Undoing a merged change |

- **Classify by what the change is for, not by which files it touches:** a fix
  that ships with the documentation correcting it is a `fix`. Tests for
  behavior landing in the same pull request are part of that `feat`. `test` is
  for a pull request whose product is the test.
- **Add a scope only when it narrows something:** such as `d2`, `judge` or
  `install`. Skip it when the description already says where the change
  lives.
- **Keep the description an imperative sentence:** capitalized, no full stop,
  as this repository has always written it.
- **Mark a breaking change with `!` before the colon:** `feat(cli)!: ...`, and
  say what breaks in the description.

Never force-push, amend or otherwise rewrite history that is already pushed,
unless the user explicitly asks. Roll back a bad merge with
`git revert <merge-sha>`. When you are asked to rewrite history, run
`git status --porcelain | grep '^??'` first to see what would be swept in.
