# A managed Cursor install edits the machine's hooks file

Cursor reads one hooks file for every user of the machine, `hooks.json` in a
system folder, besides each user's own. We decided that `guard install
--managed` adds the guard's hooks there, as it does in Claude Code's managed
settings ([ADR-0030](0030-a-managed-install-keeps-a-project-from-stopping-the-hook.md)).
An owner then guards both harnesses for every user with one command.

Claude Code has a folder where the guard keeps a file of its own. Cursor has
none, so the guard edits a file that an administrator may also use. It treats
that file as it treats a user's: it keeps every other hook and every
comment outside its own, and backs the file up before an install. `guard
uninstall --managed` takes out only the guard's hooks.

## Consequences

- `--managed` takes the harnesses found on the machine, or the ones `--harness`
  names, and fails for one that is not there, as a plain install does. Under
  `sudo` it looks in the home of the person who typed the command, not root's.
  So someone who has not started a harness cannot install into it, even when
  other users of the machine have.
- `guard uninstall --managed` does not look for the harness, so a hook can still
  be removed once its harness is gone.
- A tool that deploys Cursor's file can overwrite the guard's hook. `guard
  status` then says the hook is not there.
- Cursor does not drop a hook that is in both the machine's and the user's file,
  so the guard runs twice on a call, and the judge with it. The answers agree,
  unless the judge rules differently or the user's hook has its own
  `--state-dir`, and with it other grants. Cursor takes the stricter one.
  The install cannot remove the user's hook, which under `sudo` may not be in
  the home it sees. Status names the user's file and the command that removes it.
- Cursor still drops the copy it takes from `~/.claude/settings.json` when the
  command is the same.
- A new file can be read by every user. One that exists keeps its owner and
  permissions.
- When both files hold a hook, the managed one counts, as for Claude Code.
- Being managed does not stop a trusted project's `sessionStart` hook from
  setting a variable that stops the hook's shell. That gap is the same for both
  files.

## Considered and rejected

- **Leave Cursor out of `--managed`:** each user would have to install into
  Cursor, and one who does not is unguarded there with nobody told.

## Evidence

- `install_in()`, `uninstall_from()` and `status_in()` in
  `src/harness/cursor/install.rs`, and `save_managed_settings()` in
  `src/install.rs`.
- `a_managed_install_keeps_an_administrators_hooks_and_counts_before_the_users()`
  in `src/harness/cursor/install/tests.rs`.
- Cursor 3.36.19, its bundled agent-host daemon: `getEnterpriseHooksPath` names
  the file on each system, `diskHooksSources` reads it in any workspace,
  `dedupeClaudeHooksAgainstCursorHooks` drops only hooks that come from Claude
  Code, and `addScriptsFromSource` adds the hooks of both files to one call.
