# Soft+Hard review gate

An agent that reviews a pull request posts this gate to say whether the change
is safe to merge. Post it as a pull request review with the event `COMMENT`,
never `APPROVE` or `REQUEST_CHANGES`: it goes out under a person's account, and
the decision to merge is the maintainer's.

## Axes

**Soft (standards).** Does the code follow this repository's documented rules?
A broken rule fails Soft: cite the file that states it. A code smell is a
judgment call: name the smell and the hunk, and do not fail Soft on it alone. A
documented rule beats a smell.

**Spec (done-when).** Does the code do what the issue or the spec asked for?
Missing requirements, scope creep and a wrong implementation fail Spec. So does
a change a user would notice with no `CHANGELOG.md` entry ([docs.md](docs.md)). When the
code reads as done but nobody has run it for real, the verdict is
`Pass (provisional)`, which does not block.

**Hard (blast radius).** What could this break outside the diff? Name the one
fact the change's safety depends on, and prove it by running something: a test,
a script, or the binary. Pointing at a line is not proof. An unproven fact or a
real risk fails Hard. In this repository, always ask whether a call the guard
stopped before can now get through, on macOS, Linux and Windows.

## Verdict

**Cleared** when Soft and Hard pass and Spec does not fail. Otherwise **Not
cleared**.

## Format

```
## Soft+Hard — tip `<sha>` — **[Cleared | Not cleared]**

| Axis | Verdict |
|---|---|
| Soft | [Pass | Fail] |
| Spec | [Pass | Pass (provisional) | Fail] |
| Hard | [Pass | Fail] |
| **Total** | **[Cleared | Not cleared]** |

### Soft — [Pass | Fail]

[No findings | findings as bullets, with the rule or the smell's name]

### Spec — [Pass | Pass (provisional) | Fail]

[No findings | missing, wrong or extra, as bullets that quote the issue]

### Hard — [Pass | Fail]

[none | the safety fact and how it was proven, and each risk as a bullet]

_— [agent], on [@owner](https://github.com/owner)'s behalf._
```

Open a blocking bullet with **Soft-FIX** or **Hard-FIX**:

```
- **Soft-FIX** `docs/agents/modules.md`: `detectors/d5.rs` reads the clock.
  Take the time as an argument.
- **Hard-FIX** The new path check compares an unresolved target with a resolved
  working directory, so a symlinked project is let through on macOS. Unproven:
  no test covers a symlinked root.
```

## Standing rules

- CI is separate. Do not wait for it, and do not list it as a condition.
- Leave out local paths and artifacts: the tip, the verdicts and what was
  checked are enough.
- Agents never merge, and never arm auto-merge. The maintainer merges.
- A way past the guard that is not already public does not go in a review.
  Report it as [SECURITY.md](../../SECURITY.md) describes.
- Sign at the end, as [writing.md](writing.md) says.
- After a new gate, minimize your earlier ones on that pull request as
  Outdated, so one current verdict is visible.
