# Code review

An agent that reviews a pull request posts this review to say whether the
change is safe to merge. Post it as a pull request review with the event
`COMMENT`, never `APPROVE` or `REQUEST_CHANGES`: it goes out under a person's
account, and the maintainer decides whether to merge.

## Checks

**Standards.** Does the code follow this repository's documented rules? A
broken rule fails Standards: cite the file that states it. A code smell is a
judgment call: name the smell and the hunk. A documented rule beats a smell.

**Spec (done-when).** Does the code do what the issue or the spec asked for?
Missing requirements, scope creep and a wrong implementation fail Spec, and so
does a change a user would notice with no `CHANGELOG.md` entry
([docs.md](docs.md)). Code that reads as done but nobody has run for real is
`Pass (provisional)`, which does not block.

**Blast radius.** What could this break outside the diff? Name the one fact
the change's safety depends on, and prove it by running a test, a script or
the binary. Pointing at a line is not proof. An unproven fact or a real risk
fails Blast radius. Always ask whether a call the guard stopped before can now
get through, on macOS, Linux and Windows.

## Verdict

The first line is `## CLEARED` or `## Blocked`, with the tip SHA.

- **CLEARED:** Standards and Blast radius pass, and Spec does not fail. The
  maintainer may merge. A soft issue may remain.
- **Blocked:** a hard blocker still stands. Merge is not recommended until it
  is addressed.

Put each open issue under the check that found it, and open its bullet with
its label:

- **Hard blocker:** must be fixed before merge, such as a superseded pull
  request, a regression or a failed check.
- **Soft issue:** a non-blocking follow-up. An otherwise clear review stays
  **CLEARED**.

```
## [CLEARED | Blocked] — tip `<sha>`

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

## Standing rules

- CI is separate from the verdict: the verdict neither waits for it nor lists
  it as a condition.
- Report the tip, the verdicts and what was checked, without local paths or
  artifacts.
- Leave merge and auto-merge to the maintainer.
- Report a way past the guard that is not already public as
  [SECURITY.md](../../SECURITY.md) describes, outside the review.
- Sign at the end, as [writing.md](writing.md) says.
- After a new verdict, minimize your earlier ones on that pull request as
  Outdated, so one current verdict is visible.
