# Outside the working directory, a verdict softens to an ask

D2 decides whether a path is a surface by where the path sits in its own
project. The working directory decides only the action. Inside the cwd the
verdict stands. Outside it, the guard cannot tell whether another project is
the owner's own work. There every ask or deny becomes an ask, and every allow
stays an allow. One classifier answers both cases.

## Considered options

- **Guess by name outside the cwd.** We did this, and dropped it. The old rule
  had a `settings.json` exception. It also disagreed with the cwd's own rules
  in both directions: `SKILL.md` asked only outside the cwd, and
  `hooks/pre-commit` asked only inside it.

## Consequences

- Agent config in the home folder is the exception. It is a deny from any cwd,
  because every session on the machine loads it.

## Evidence

- `at()` in `src/surface.rs`.
- `tests/fixtures/decisions/d2-out-of-cwd.json`, which `tests/decisions.rs` replays.
- With the maintainer's approval, the two `.vscode/settings.json` cases in
  `tests/fixtures/decisions/d2-out-of-cwd.json` changed from allow to a deny in
  the cwd and an ask outside it, when that file joined the `settings` class
  ([ADR-0027](0027-d2-tiers-agent-files-by-what-they-can-do.md)).
