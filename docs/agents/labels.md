# Labels

Apply these when you create an issue, open a pull request, or take one over.
`gh label list --repo glance-labs/glance-guard` is the tracker. Update this
file when you add or remove a label.

Triage names are in [triage-labels.md](triage-labels.md). Status lives on the
board, not in labels: see [issue-tracker.md](issue-tracker.md).

## How to apply

1. Add each label that matches. `gh issue edit <n> --add-label` on an issue,
   `gh pr edit <n> --add-label` on a pull request, both with
   `--repo glance-labs/glance-guard`.
2. Copy the issue's type and area labels to the pull request that closes it.
   Add any label the diff matches that the issue lacks.
3. Put one of `p0`, `p1`, `p2`, `p3` on an issue once it is triaged.
4. A pull request takes type, area and operating system labels, and `ci-macos`,
   only.
5. Use a name from this file. A skill may still use a name it documents, such
   as `wayfinder:map`. Create a label only when the user asks, and add its row
   here.

Done when every matching label is on the item.

## Issues only

Triage: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`,
`wontfix`.

Priority: one per issue.

| Label | When |
|---|---|
| `p0` | Drop everything: broken for users, or blocking |
| `p1` | Next up: the default for work that should happen |
| `p2` | Eventually: real, but nothing waits on it |
| `p3` | Below `p2` |

Other labels:

| Label | When |
|---|---|
| `question` | A decision or answer is needed before work. May sit with `needs-info`. |
| `suggestion` | A proposal, not yet a decision. |
| `good first issue` | A newcomer can take the issue. |
| `help wanted` | The issue needs extra attention. |
| `umbrella` | The issue links its child issues or pull requests. |

## Issues and pull requests

Type: one per item.

| Label | When |
|---|---|
| `bug` | A `fix`. Shipped behavior misbehaves. |
| `enhancement` | A `feat`. A new capability. |
| `documentation` | Documentation, including comment-only changes. |
| `testing` | The change is tests or verification scenarios. Tests inside a behavior change take that behavior's label. |
| `maintenance` | Dependency or tooling upkeep. Includes a `build` or `ci` change of that kind, and a dependency bump. |
| `refactor` | A `refactor`. Code restructured, behavior unchanged. |

On a pull request, `ci-macos` runs the macOS jobs of `ci.yml` and `build.yml`.
When to add it is in [build.md](build.md). `macos` does not run them: it only
says what the item is about, so a pull request may need both.

Area: any that match.

| Label | When |
|---|---|
| `security` | A security issue or fix in the guard itself, such as a way to switch it off or get past it. |
| `false-positive` | The guard asks about or denies a call it should let through. |
| `distribution` | How the guard is packaged and installed. |
| `corpus` | Running or changing a test corpus, and the numbers it gives. |
| `research` | An investigation whose outcome is a finding, not a change. |
| `accessibility` | A barrier for people with disabilities. |

Operating system: one, when the item is specific to it. An item that concerns
every system takes none.

| Label | When |
|---|---|
| `windows` | The behavior or the fix is specific to Windows. Includes Git Bash, where Claude Code runs commands there. |
| `macos` | Specific to macOS. |
| `linux` | Specific to Linux. Includes WSL. |

Closing:

| Label | When |
|---|---|
| `duplicate` | Close it. Name the surviving item in the close comment. |
| `invalid` | Close it. It is not a real defect or change. |

Dependabot sets `dependencies`, `github_actions` and `rust` on its own
pull requests. Add `maintenance` beside them.
