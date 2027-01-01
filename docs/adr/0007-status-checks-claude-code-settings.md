# `guard status` checks whether Claude Code will call the hook

Claude Code stops calling hooks when a settings file sets `disableAllHooks`, or
when a managed settings file sets `allowManagedHooksOnly`. The session shows no
sign of it. A `guard status` that read only the user settings file would say the
hook is installed when Claude Code never calls it.

We decided that `guard status` reads every settings file Claude Code reads for
the current directory, in Claude Code's order, and reports the key and file
that stop the hook. We copied the file list, the order and the keys from
Claude Code's documentation, and did not infer them. The check lives in one
module, written for Claude Code only. Cursor has no setting that stops the
hooks in the user's hooks file: workspace trust and its third-party switch drop
only a project's hooks and the ones it imports from Claude Code (ADR-0033).

## What Claude Code's documentation says

Read on 23 November 2026.

- **Files and precedence**, https://code.claude.com/docs/en/settings:
  "Settings precedence, highest first: managed settings, command line, project
  local, shared project, user." The files are `~/.claude/settings.json` (user),
  `.claude/settings.json` (shared project) and `.claude/settings.local.json`
  (project local).
- **Where the local file is read**, same page, "Where Claude Code keeps the
  local file in a git repository": "If you start Claude Code in a subdirectory
  of a git repository, it reads and writes that file at the repository root",
  except "outside a git repository, when the repository root is your home
  directory, on Windows, or when the repository root or its `.git` or `.claude`
  entry isn't owned by your user." And: "It still reads a file an earlier
  version left there alongside the root file; where both set the same key, the
  root's value applies."
- **Managed files**, https://code.claude.com/docs/en/managed-settings:
  "`managed-settings.json`, an optional `managed-settings.d/` directory, and
  `managed-mcp.json` in the system directory: `/Library/Application
  Support/ClaudeCode/` on macOS, `/etc/claude-code/` on Linux and WSL, and
  `C:\Program Files\ClaudeCode\` on Windows." And: "Claude Code merges
  `managed-settings.json` first, then every `*.json` file in the directory in
  alphabetical order."
- **The keys**, https://code.claude.com/docs/en/hooks: "the `disableAllHooks`
  setting can't disable managed hooks from outside managed settings." The guard
  installs a user hook, so this key turns it off from any settings file. And:
  "Administrators can use `allowManagedHooksOnly` in managed settings to
  restrict which hooks run: Your user, project, local, and plugin hooks are
  blocked."
- **`CLAUDE_CONFIG_DIR`**: when it is set, Claude Code reads user settings from
  that folder and ignores `~/.claude`. `install`, `uninstall` and status follow
  it.

## Consequences

- `guard status` exits 3 when the guard will not run, because the hook is
  missing or a setting stops it. 3 is the LSB status code for "program is not
  running". A command that itself fails exits 1, so a script can tell the cases
  apart.
- Status cannot read settings passed with `--settings`, server-managed
  settings, or MDM and registry policy. Its last line names them.
- Status reports a project that turns the guard off, but does not turn the guard
  back on. It prints a command that does, for one session:
  - `claude --setting-sources user` when a project file stops the hook. Claude
    Code then skips the project's settings files. On Claude Code 2.1.347, the
    user's hooks ran, and the project's hooks and `env` block did not apply.
  - `claude --settings '{"disableAllHooks":false}'` when the user file turns
    hooks off, alone or together with the project. Skipping the project's files
    would not help there. This command turns on the project's hooks too, and
    its `env` block applies.
  - No command when a managed file stops the hook, because the command line
    cannot override it.
- The first command works because a plain `guard install` writes the hook to
  the user file. Installing the hook anywhere else means changing both the check
  and the command.
- Neither command stops a project's `env` block from reaching the guard in
  other sessions. The first avoids it for the session it starts.
- We decided against a `glance-guard` command that starts Claude Code with
  these flags. The owner would have to start Claude Code through the guard, and
  the command would work for one harness only.
- When both keys stop the hook, status names `allowManagedHooksOnly`, because
  the command line cannot override it.
- Installing the guard as a managed hook keeps `disableAllHooks` from stopping
  it in any session. `guard install --managed` does this
  ([ADR-0030](0030-a-managed-install-keeps-a-project-from-stopping-the-hook.md)),
  and status then lets only a managed file stop the hook.
- When Claude Code changes these rules, the module and this ADR both need
  updating. Re-read the pages above first.

## Evidence

- `src/harness/claude_code/install/hooks_off.rs`, and `status()` in
  `src/harness/claude_code/status.rs`.
- `status_says_whether_the_hook_runs_and_which_file_stops_it()` in `tests/cli.rs`, and
  `src/harness/claude_code/install/hooks_off/tests.rs`.
