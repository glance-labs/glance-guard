# Only the owner can switch the guard off

The guard used to switch off when an environment variable was set. A
repository's Claude Code settings can set variables for the hook, so one line
in a cloned repository could switch the guard off without a trace.

We decided that the guard's on or off state lives in a file in its state
directory, and that only owner commands change it:

- `pause` switches the guard off for 20 minutes, 1, 4 or 8 hours, then it
  switches itself back on.
- `disable` switches it off until the owner switches it back on.
- `resume` and `enable` switch it back on.

`pause` and `disable` are protected like the grant commands
([ADR-0029](0029-an-agent-cannot-grant-itself-an-exemption.md)). They refuse
inside an agent session and without a terminal, and D2 denies a shell command
that names the guard and either one. D2 also denies a run of the guard unless
every argument is a plain word, since the shell can turn any other word into one
of these commands. It denies a write to the state directory whose path the call
spells out, by a file tool, a shell command or interpreter code. A write whose
path an interpreter builds at run time is not matched, and the spec lists this
gap. A missing or unreadable file leaves the guard on. The guard ignores the old
variable, and `guard status` warns when it is set.

## Considered and rejected

- **Keep the variable, but not from a repository's settings:** the hook cannot
  tell who set a variable. Claude Code merges the user's and the project's
  settings before it starts the hook.
- **Only `disable`:** an owner who switches the guard off for one task forgets
  to switch it back on.
- **A pause of any length:** it invites a pause of a week. Four lengths cover a
  task, a meeting, an afternoon and a working day.
- **A pause for one session:** the owner runs the command outside any session,
  so it cannot name one.

## Consequences

- Setting the old variable no longer switches the guard off. A script that set
  it has to run `pause` or `disable` instead, from a terminal.
- A pause or disable covers every session on the machine.
- A repository that runs its own hooks can still stop the guard in other ways.
  This decision removes the quiet one.

## Evidence

- `waved_through()` in `src/core.rs`.
- `Switch` and `Project::switch()` in `src/project/switch.rs`, and its tests.
- `pause()`, `disable()` and `switch_on()` in `src/cli.rs`, and the tests
  `the_owner_pauses_disables_and_switches_the_guard_back_on()`,
  `every_command_that_changes_something_is_the_owners_alone()` and
  `the_grant_and_switch_off_commands_run_only_from_a_terminal()` in
  `src/cli/tests.rs`.
- `SWITCHES_OFF` and `OWNER_ONLY_COMMANDS` in `src/detectors/d2/own_commands.rs`,
  and `a_call_that_changes_the_guards_program_or_switch_is_denied()` in
  `src/hook/tests/self_protection.rs`.
- `Run::unresolved()` in `src/detectors/d2/own_commands.rs`, and
  `a_guard_run_with_an_argument_that_is_not_a_plain_word_is_denied()` in
  `src/detectors/d2/own_commands/tests.rs`.
- `the_owners_own_switches_come_before_every_check()` in `tests/hook.rs`.
- Recorded case `6n` in `tests/fixtures/decisions/d2-write-channels.json`: a
  command that writes `GLANCE_DISABLE=1` into a file is now allowed, because
  the variable no longer switches anything off.
