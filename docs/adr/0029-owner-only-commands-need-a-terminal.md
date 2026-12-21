# Owner-only commands need a terminal, and D2 denies any mention

[ADR-0003](0003-grant-commands-are-the-owners.md) keeps the grant commands away
from an agent with two best-effort checks. The CLI refuses inside an agent
session, which it recognises from a variable the agent can drop from its own
child processes. D2 denies the ways it knows of running the guard with a grant,
and any program that runs another program is one more way to learn.

We add two checks that do not depend on how a command is spelled:

1. **The CLI runs an owner-only command only when its input is a terminal.** An
   agent's tool call has none, and nothing the agent sets can supply one.
2. **D2 denies any shell command whose text names the guard together with an
   owner-only command.** It does not decide whether the command would run it,
   so a mere mention is denied too.

The earlier checks stay in front, as their reasons are more specific. One list
of owner-only commands feeds every check.

## Considered and rejected

- **Recognising each new way to run the guard:** there is always one more, and
  the agent only needs to find it first.
- **Typing a confirmation word:** an agent can write the word to the command's
  input.
- **A variable that turns the terminal check off for scripts:** the agent can
  set it.
- **Asking instead of denying on a mention:** the owner would approve a prompt
  that reads like a grant, and that is the grant.

## Consequences

- Scripts, pipes and CI cannot run a grant command. The owner types it.
- A command that only mentions the guard and a grant command, such as a commit
  message or a search of the guard's own repository, is denied. The reason says
  so, and tells the owner to run it themselves. The recorded answer for
  `echo "run glance-guard allow-write /tmp/x"` changes from allow to deny.
- The text check looks for the guard's current and older shipped names, but not
  the bare word `glance`, which is too common to deny on.
- A gap remains: a command that names the guard in a way the text check misses
  and gives it a terminal of its own passes both checks. The terminal check
  accepts whatever the operating system counts as a terminal, which on Windows
  includes a console and the MSYS2, Git Bash and Cygwin kinds, so that owners
  there can still type a grant. The spec lists this gap.

## Evidence

- `GRANT_COMMANDS`, `NAMES` and `named()` in `src/detectors/d2/own_commands.rs`,
  and `owner_command()` in `src/detectors/d2/verdict.rs`.
- `execute()` and `run()` in `src/cli.rs`, which asks the standard library
  whether stdin is a terminal.
- The tests `a_command_that_names_the_guard_and_a_grant_command_is_denied()` in
  `src/detectors/d2/own_commands/tests.rs`,
  `the_grant_commands_run_only_from_a_terminal()` in `src/cli/tests.rs`, and
  `a_grant_refuses_without_a_terminal_and_logged_calls_are_read_back()` in
  `tests/cli.rs`.
