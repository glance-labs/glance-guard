# A managed install keeps a project from stopping the hook

A repository can commit `{"disableAllHooks": true}` in `.claude/settings.json`.
Claude Code then runs none of the owner's hooks there, the guard included, and
the session shows no sign of it. `guard status` reports it
([ADR-0007](0007-status-checks-claude-code-settings.md)), but
only to an owner who thinks to ask.

We decided that `guard install --managed` registers the hook in Claude Code's
managed settings. Claude Code's documentation says that `disableAllHooks` cannot
disable a managed hook from outside the managed settings, and that
`allowManagedHooksOnly` leaves managed hooks running. So no project file can
stop a hook that is installed this way.

The hook goes in a file of the guard's own,
`managed-settings.d/glance-guard.json` in the system's managed settings folder.
Claude Code merges every file in that folder. The guard writes its file whole
and `guard uninstall --managed` deletes it, so neither touches what an
administrator wrote.

## What Claude Code's documentation says

Read on 21 December 2026.

- **A managed hook and `disableAllHooks`**, https://code.claude.com/docs/en/hooks:
  "Hook entries merge across settings levels rather than replacing each other:
  user, project, and local settings add their own hooks without removing managed
  ones, and the `disableAllHooks` setting can't disable managed hooks from
  outside managed settings."
- **The same hook in two files**, same page: "If you define the same handler in
  more than one settings file, it runs once."
- **The folder**, https://code.claude.com/docs/en/managed-settings: "Claude Code
  merges `managed-settings.json` first, then every `*.json` file in the
  directory in alphabetical order."

## Consequences

- The managed settings folder belongs to the administrator, so the command needs
  `sudo`, or an administrator's terminal on Windows. When it lacks the rights,
  it prints the command to run.
- It is opt-in. A plain `guard install` still writes the user's settings and
  needs no rights.
- The managed install writes nothing but its own file, and the folders for it
  when they are missing. It does not create the state directory, which under
  `sudo` would be root's, and it leaves a hook in the user's settings alone.
  Claude Code runs the same command once.
- A managed hook runs for every user of the machine. So its command names no
  state directory, `--managed` refuses `--state-dir`, and each user's state is
  in their own `~/.glance`. A user hook with `--state-dir` is another command
  and runs as well, and status warns about the two.
- The hook names the copy of the guard that ran the install. On a shared
  machine that file must be one every user can run and only an administrator
  can change. The guard says so and does not check it.
- When both files hold a hook, the managed one counts: status names it, and the
  commands take the state directory from it.
- With a managed hook, status ignores `disableAllHooks` in the user's and the
  project's files and ignores `allowManagedHooksOnly`. Only `disableAllHooks` in
  a managed file stops the hook.
- D2 treats the managed settings folder as settings, so an agent's write there
  is denied like a write to `~/.claude/settings.json`.
- A project's `env` block still reaches a managed hook. The guard takes nothing
  that weakens a decision from its environment
  ([ADR-0028](0028-only-the-owner-can-switch-the-guard-off.md)), and
  `SECURITY.md` lists what remains. No shell starts the hook, because
  `BASH_ENV` (Git Bash) or `SHELLOPTS` (where `sh` is bash) in that block can
  stop a shell before it reaches the guard.
- Server-managed settings, an MDM profile or a registry policy can still turn
  managed hooks off. Status cannot read those and says so.

## Considered and rejected

- **Make it the default:** a first install that needs `sudo` is a worse start,
  and many owners never open a repository they do not trust.
- **Write into `managed-settings.json`:** the guard would have to edit a file an
  administrator deploys, and a later deployment would overwrite the hook.
- **Remove the user's hook on a managed install:** under `sudo` the user's
  settings may be root's, and the same command runs once anyway.

## Evidence

- `install_managed()` and `status_in()` in `src/harness/claude_code/install.rs`,
  and `check()` in `src/harness/claude_code/install/hooks_off.rs`.
- `a_managed_install_writes_only_the_guards_own_file_and_uninstall_removes_it()`
  and `a_managed_hook_counts_before_the_users_and_no_project_can_stop_it()` in
  `src/harness/claude_code/install/tests.rs`, and
  `only_a_managed_file_stops_a_managed_hook()` in
  `src/harness/claude_code/install/hooks_off/tests.rs`.
