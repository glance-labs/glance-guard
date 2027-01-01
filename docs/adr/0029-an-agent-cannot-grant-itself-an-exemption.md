# An agent cannot grant itself an exemption

A grant command excuses a path, host, package or tool from the guard's rules. An agent
that could run one could switch off every other rule.
[ADR-0003](0003-grant-commands-are-the-owners.md) keeps the grant commands for
the owner with two checks: the CLI refuses inside an agent session, and D2
denies the ways it knows of running the guard. Both are best effort. The CLI
reads the agent session from a variable that the agent can remove, and a shell
has more ways to start a program than D2 can list.

We add two checks that do not depend on how the command is written:

1. **A grant command runs only when a person types it.** The CLI refuses unless
   its input is a terminal. An agent's tool call has no terminal, and no
   setting turns the check off.
2. **D2 denies any shell command that names both the guard and a grant
   command.** It reads the command as plain text and does not decide whether
   the command would run the grant, so a mention is denied too.

The checks from ADR-0003 stay, and run first, because their reasons say more.

## Considered and rejected

- **Recognising each new way to run the guard:** there is always another, and
  the agent only has to find it first.
- **Asking for a typed confirmation word:** an agent can write the word to the
  command's input.
- **A setting that lets scripts run a grant:** an agent can set it too.
- **Asking the owner, rather than denying, when a command mentions a grant:**
  the prompt would read like a grant, and approving it would be one.

## Consequences

- Scripts, pipes and CI cannot grant an exemption. The owner types each grant.
- `pause` and `disable` switch the guard off, so they get both checks too
  ([ADR-0028](0028-only-the-owner-can-switch-the-guard-off.md)).
- A command that only mentions the guard and a grant command, such as a commit
  message or a search of the guard's source, is denied. The reason says so and
  tells the owner to run the grant themselves.
- The checks are still best effort. A command that names the guard in a way the
  text check misses, and gives it a terminal, passes both. On Windows the
  terminal check also accepts the terminals of Git Bash and similar shells, so
  that owners there can type a grant. The spec lists this gap.

## Evidence

- `OWNER_ONLY_COMMANDS` and `named()` in `src/detectors/d2/own_commands.rs`,
  and `owner_command()` in `src/detectors/d2/verdict.rs`.
- `execute()` and `run()` in `src/cli.rs`, which asks the standard library
  whether stdin is a terminal.
- The tests `a_command_that_names_the_guard_and_a_grant_command_is_denied()` in
  `src/detectors/d2/own_commands/tests.rs`,
  `the_grant_and_switch_off_commands_run_only_from_a_terminal()` in `src/cli/tests.rs`, and
  `a_grant_refuses_without_a_terminal_and_logged_calls_are_read_back()` in
  `tests/cli.rs`.
