# Pull request review verdict

An agent that reviews a pull request posts this verdict to say whether the
change is safe to merge. Post it as a pull request review with the event
`COMMENT`, never `APPROVE` or `REQUEST_CHANGES`: it goes out under a person's
account, and the decision to merge is the maintainer's.

## Checks

**Standards.** Does the code follow this repository's documented rules?
A broken rule fails Standards: cite the file that states it. A code smell is a
judgment call: name the smell and the hunk, and do not fail Standards on it
alone. A documented rule beats a smell.

**Spec (done-when).** Does the code do what the issue or the spec asked for?
Missing requirements, scope creep and a wrong implementation fail Spec. So does
a change a user would notice with no `CHANGELOG.md` entry ([docs.md](docs.md)). When the
code reads as done but nobody has run it for real, the verdict is
`Pass (provisional)`, which does not block.

**Blast radius.** What could this break outside the diff? Name the one
fact the change's safety depends on, and prove it by running something: a test,
a script, or the binary. Pointing at a line is not proof. An unproven fact or a
real risk fails Blast radius. In this repository, always ask whether a call the
guard stopped before can now get through, on macOS, Linux and Windows.

## Verdict

The first line is the verdict, and it is one of two signals:

- **CLEARED** when Standards and Blast radius pass and Spec does not fail.
  The review is finished and the maintainer may merge. A non-blocking follow-up
  may remain; list it under **Soft issues**.
- **Blocked** when a named issue still stands and merge is not recommended
  until it is addressed.

Say whether each open issue is a **hard blocker** or a **soft issue**. A
superseded pull request, a regression, or a failed check that must be fixed
before merge is a hard blocker. Do not call a hard blocker soft. A soft issue
does not by itself block merge, and a review that is otherwise clear stays
**CLEARED**.

## Format

```
## [CLEARED | Blocked] — tip `<sha>`

### Hard blockers

[None | each issue that blocks merge, as a bullet]

### Soft issues

[None | each non-blocking follow-up, as a bullet]

| Check | Verdict |
|---|---|
| Standards | [Pass | Fail] |
| Spec | [Pass | Pass (provisional) | Fail] |
| Blast radius | [Pass | Fail] |

### Standards — [Pass | Fail]

[No findings | findings as bullets, with the rule or the smell's name]

### Spec — [Pass | Pass (provisional) | Fail]

[No findings | missing, wrong or extra, as bullets that quote the issue]

### Blast radius — [Pass | Fail]

[none | the safety fact and how it was proven, and each risk as a bullet]

_— [agent], on [@owner](https://github.com/owner)'s behalf._
```

Open each issue bullet with **Hard blocker** or **Soft issue**:

```
- **Hard blocker:** `docs/agents/modules.md`: `detectors/d5.rs` reads the clock.
  Take the time as an argument.
- **Soft issue:** The new helper's name does not say what it returns. Rename it
  in a follow-up; this does not block merge.
- **Hard blocker:** The new path check compares an unresolved target with a
  resolved working directory, so a symlinked project is let through on macOS.
  Unproven: no test covers a symlinked root.
```

## Standing rules

- CI is separate. Do not wait for it, and do not list it as a condition.
- Leave out local paths and artifacts: the tip, the verdicts and what was
  checked are enough.
- Agents never merge, and never arm auto-merge. The maintainer merges.
- A way past the guard that is not already public does not go in a review.
  Report it as [SECURITY.md](../../SECURITY.md) describes.
- Sign at the end, as [writing.md](writing.md) says.
- After a new verdict, minimize your earlier ones on that pull request as
  Outdated, so one current verdict is visible.
