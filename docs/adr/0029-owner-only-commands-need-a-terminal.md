# Owner-only commands need a terminal, and D2 denies any mention

[ADR-0003](0003-grant-commands-are-the-owners.md) stops an agent from running a
grant command in two ways: the CLI refuses inside an agent session, and D2
denies a command it reads as running the guard with a grant. Both failed. The
CLI read `CLAUDECODE`, which the agent can remove from its own child's
environment. D2 read the command shape by shape, and every program that runs
another program is a new shape: `find -exec`, `parallel`, `script -c`, a copy
of the binary under another name, or a `subprocess` call in Python or Node.

We added a check to each layer that does not depend on how the command is
spelled:

1. **The CLI runs an owner-only command only when its stdin is a terminal.** An
   agent's tool call has no terminal, and a variable cannot give it one. The
   agent-session refusal stays, because inside Claude Code its message is the
   clearer one.
2. **D2 denies any shell command whose text names the guard together with an
   owner-only command.** It reads the raw text, quotes, interpreter code and
   heredocs included, and does not ask whether the command would run it. The
   shape-by-shape reading stays in front, because its reason says how the
   command runs the guard.

One list names the owner-only commands, and both checks read it.

## Considered and rejected

- **Patching each new shape:** the next program that runs another one is
  missed, and the agent only has to find it before we do.
- **Typing a confirmation word:** an agent can write the word to the command's
  stdin, so the check would stop nothing the terminal check does not.
- **A variable that switches the terminal check off for scripts:** the agent
  can set it.
- **Asking instead of denying on a mention:** the owner would approve a prompt
  whose command reads like a grant, and that is the grant.

## Consequences

- A script, a pipe or a CI job cannot run `allow-write`, `allow-host` or
  `approve-tool`. The owner types them.
- A command that only mentions the guard and a grant, as a commit message or a
  `grep` can, is denied. The most common case is the repository's own name, as
  in a `gh` call on `glance-labs/glance-guard` piped to a search for a grant.
  The reason names that case and tells the owner to run it from their own
  terminal. The recorded case that allowed
  `echo "run glance-guard allow-write /tmp/x"` now expects this deny.
- The text check finds the guard by its name and by its older name
  `glance-scanner`. It does not look for the older bare name `glance`, which
  is in the organization's name and in the guard's home folder. The
  shape-by-shape reading still knows it.
- A command that names the guard by a name the text check does not look for
  passes the text check. Such a name is one built at run time, as in interpreter
  code that joins two halves, or an older or renamed copy of the binary on the
  path. The terminal check stops it, unless the same command also opens a
  pseudo-terminal for the guard, as `script`, `expect` or a pseudo-terminal
  library can. Such a command passes both checks, and is a known gap in the spec.
- On Windows, the system counts more kinds of input as a terminal: a console,
  and a named pipe of the kind the MSYS2, Git Bash or Cygwin terminals use.
  Either one passes the terminal check, as a pseudo-terminal does, and a command
  that also names the guard by a name the text check does not look for passes
  both checks. We keep the wider
  check because owners in Git Bash and mintty must still be able to type a
  grant, and the text check is the main barrier. The spec lists this gap too.

## Evidence

- `GRANT_COMMANDS`, `NAMES` and `named()` in `src/detectors/d2/own_commands.rs`, and
  `owner_command()` in `src/detectors/d2/verdict.rs`.
- `execute()` and `run()` in `src/cli.rs`, which asks the standard library
  whether stdin is a terminal.
- The tests `a_command_that_names_the_guard_and_a_grant_command_is_denied()`
  in `src/detectors/d2/own_commands/tests.rs`,
  `the_grant_commands_run_only_from_a_terminal()` in `src/cli/tests.rs`, and
  `a_grant_refuses_without_a_terminal_and_logged_calls_are_read_back()` in
  `tests/cli.rs`.
