# Cursor's hooks go in the user's hooks file, and fail open

`guard install` writes the guard's hook into `~/.cursor/hooks.json` for the
three events the adapter reads: `beforeShellExecution`, `beforeMCPExecution`
and `preToolUse`. It does so only when `~/.cursor` exists, and
`--harness cursor` fails without it. Cursor makes that folder on its first
start, so the guard never sets up Cursor's files before Cursor does.
`--managed` writes another file
([ADR-0036](0036-a-managed-cursor-install-edits-the-machines-hooks-file.md)).

Each entry is a command and a timeout, nothing more. Cursor lets an entry set
`failClosed: true`, which blocks the call when the hook crashes, times out or
prints nothing. We leave it out, so that a guard that fails defers to the
harness under Cursor as it does under Claude Code
([ADR-0002](0002-failure-policy.md)).

## Consequences

- A project's `.cursor/hooks.json` adds hooks but cannot remove the user's, so
  `guard status` never reads it.
- Cursor also runs the hooks in `~/.claude/settings.json` on `preToolUse`, with
  its own payload. It drops one when the user's hooks file holds the same
  command for the same event, so the guard writes its command as Cursor writes
  Claude Code's hook, and runs once on a call.
- Cursor starts the command in a shell, PowerShell on Windows, and puts the `&`
  PowerShell needs before a quoted path. A path holding both `'` and `$` takes
  PowerShell's quoting there, so it runs twice, with the same answer.
- A hook command the hook cannot read still blocks every call, as SPEC FR-1
  says. Under Cursor the hook exits 0 and prints Cursor's deny, as it does for
  any other call it blocks. Cursor 3.36.19 also blocks on exit 2, but we did not
  check that in an earlier version, where a wrong guess would let the call
  through.

## Evidence

- `install()` and `status()` in `src/harness/cursor/install.rs`.
- Cursor 3.36.4, its bundled agent-host daemon: `joinShellCommand`, which
  quotes a hook it takes from Claude Code's settings,
  `dedupeClaudeHooksAgainstCursorHooks`, and `ensureCallOperatorForQuotedPath`,
  which adds PowerShell's `&`.
- Cursor 3.36.4, its bundled agent-host daemon: `diskHooksSources`, which drops
  a project's hooks in a workspace that is not trusted, and Claude Code's when
  third-party extensibility is off, but never the user's hooks file.
- `the_command_is_the_one_cursor_makes_of_claude_codes_hook_so_the_guard_runs_once()`
  in `src/harness/cursor/install/tests.rs`.
- Cursor 3.36.4, its bundled agent-host daemon: an entry's `failClosed`, and
  `empty_stdout` recorded as a failed run that lets the call through when it is
  not set.
- `cursor_gets_a_hook_its_shell_runs_and_status_names_a_missing_or_broken_one()` in
  `tests/cli.rs`.
- The bundled agent-host daemon of Cursor 3.36.19 and 3.37.9, and both windows of
  3.37.9: a hook that exits 2 blocks the call, with stderr as the reason
  (`HOOK_BLOCK_EXIT_CODE` and `getBlockReason` in the daemon).
- `refusal()` in `src/harness/cursor.rs`, and
  `a_hook_command_with_an_argument_the_hook_does_not_take_blocks_every_call()`
  in `tests/hook.rs`.
