# The owner's off switch is a command, not a variable

The guard used to switch off when `GLANCE_DISABLE=1` was in its environment.
Claude Code starts the hook with its own environment, and a repository's
`.claude/settings.json` can add to that environment through its `env` block.
So one line in a checked-out repository switched the guard off, silently and
without a log row, while the guard still looked installed. The owner's off
switch and the repository's were the same variable, so the guard could not
honour one and refuse the other.

We decided that the guard reads its on or off state only from a file in its
own state directory, `~/.glance`, and that four owner commands write it:

- `pause <20m|1h|4h|8h>` switches the guard off for one of those four lengths.
  It switches itself back on, so a pause cannot be forgotten.
- `disable` switches it off until the owner switches it back on.
- `resume` and `enable` switch it back on, from either state.

The commands refuse to run inside an agent session, and D2 denies an agent that
runs `pause` or `disable`, as for the grant commands
([ADR-0003](0003-grant-commands-are-the-owners.md)). It also denies a run of the
guard whose command word only the shell knows, as in `$(echo disable)` or the
input of `xargs`, since that word can be either. D2 also denies a write to
the state directory, so an agent cannot write the file itself. A file that is
missing or cannot be read leaves the guard on. The hook ignores
`GLANCE_DISABLE`, and `guard status` says so when it is set.

## Considered and rejected

- **Keep the variable and refuse it from a project's settings:** the hook
  cannot tell who set a variable. Claude Code merges the user's and the
  project's `env` blocks before it starts the hook.
- **Only `disable`:** an owner who switches the guard off for a task forgets to
  switch it back on. A pause of a fixed length ends by itself.
- **A pause of any length:** a free length invites a pause of a week. Four
  lengths cover a task, a meeting, an afternoon and a working day.
- **A pause for one session:** the command would have to know which session
  the owner meant, and the owner runs it outside any session.

## Consequences

- `GLANCE_DISABLE=1 claude` no longer switches the guard off. A script that
  used it needs `glance-guard pause` or `glance-guard disable` instead.
- The off switch now covers every session on the machine, not one.
- A repository that can run its own hooks can still stop the guard in other
  ways. This removes the quiet one, which looked like configuration.

## Evidence

- `waved_through()` in `src/core.rs`.
- `Switch` and `Project::switch()` in `src/project/switch.rs`, and its tests.
- `pause()`, `disable()` and `switch_on()` in `src/cli.rs`, and the tests
  `the_owner_pauses_disables_and_switches_the_guard_back_on()` and
  `every_command_that_changes_something_is_the_owners_alone()` in
  `src/cli/tests.rs`.
- `SWITCHES_OFF` in `src/detectors/d2/own_commands.rs`, and
  `a_call_that_changes_the_guards_program_or_switch_is_denied()` in
  `src/hook/tests/self_protection.rs`.
- `the_owners_own_switches_come_before_every_check()` in `tests/hook.rs`.
- Recorded case `6n` in `tests/fixtures/decisions/d2-write-channels.json`, a
  command that writes `GLANCE_DISABLE` into a file, now gets an allow: the
  variable no longer switches anything off.
