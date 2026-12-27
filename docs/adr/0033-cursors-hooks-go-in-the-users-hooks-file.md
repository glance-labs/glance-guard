# Cursor's hooks go in the user's hooks file, and fail open

`guard install` writes the guard's hook into `~/.cursor/hooks.json` for the
three events the adapter reads: `beforeShellExecution`, `beforeMCPExecution`
and `preToolUse`. It does so only when `~/.cursor` exists, so a machine
without Cursor gets no Cursor files. `--managed` installs into Claude Code
alone and leaves Cursor's files as they are.

Each entry is a command and a timeout, nothing more. Cursor lets an entry set
`failClosed: true`, which blocks the call when the hook crashes, times out or
prints nothing. We leave it out, so that a guard that fails defers to the host
under Cursor as it does under Claude Code
([ADR-0002](0002-failure-policy.md)).

## Consequences

- A project's `.cursor/hooks.json` adds hooks but cannot remove the user's, so
  `guard status` reads only the user's file.
- Cursor also runs the hooks in `~/.claude/settings.json` on `preToolUse`, with
  its own payload. The guard then runs twice on a call there and gives the same
  answer twice.
- Cursor starts the command in a shell, PowerShell on Windows, so the path is
  quoted for that shell.

## Evidence

- `install()` and `status()` in `src/host/cursor/install.rs`.
- Cursor 3.36.4, its bundled `cursor-agent-exec`: a hook it takes from Claude
  Code's settings runs as its `command` followed by its `args`, each quoted.
- Cursor 3.36.4, its bundled agent-host daemon: an entry's `failClosed`, and
  `empty_stdout` recorded as a failed run that lets the call through when it is
  not set.
- `cursor_gets_a_hook_its_shell_runs_and_status_names_a_missing_one()` in
  `tests/cli.rs`.
