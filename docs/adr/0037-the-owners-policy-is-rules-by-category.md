# The owner's policy is rules by category

The owner could allow things in three ways, each with its own command and its
own meaning, and could deny nothing. A built-in entry could not be taken off its
list, and every grant was for one folder. We decided on one model for all of it:

> **Allowed** things are trusted. **Denied** things are blocked. For everything
> else, the guard steps in only when something looks risky, and tells you why.

This is decided and not built yet. Each part ships in its own change, which also
updates the ADRs it affects.

## The model

There are four categories. A rule allows or denies one name in one of them.

| Category | A name is | Allowed means | What looks risky when there is no rule |
|---|---|---|---|
| `host` | a host, its subdomains included | the agent may send it anything, secrets included | a secret or a large upload sent to it, any upload to a host the project never used, or a download from it that is run |
| `path-write` | a file, a folder with everything in it, or a glob | the agent may create, change and delete it | a file that controls the agent, such as its settings, hooks or instructions ([ADR-0027](0027-d2-tiers-agent-files-by-what-they-can-do.md)) |
| `package` | a source and a name, such as `npm:left-pad` | the agent may install it | a package that is new, that its registry doesn't have, or that the guard can't look up |
| `mcp` | an MCP server, such as `github`, or one of its tools, such as `github/delete_repo` | the checks on the tool itself are skipped | a tool that changed since its first use |

- **Built-in entries are defaults:** the guard ships with names already on the
  lists, and the owner can change each one that is not locked. The hosts of a
  project's git remotes and the packages it already has count as built-in entries
  too, and so does this machine, as in `localhost`.
- **Allowing covers its own category only:** an allowed MCP tool that sends a secret
  to an unlisted host is still stopped, and a deny in any category blocks the
  call. The judge, when it is set up, can still stop a call that the rules allow.
- **Two checks stay on for an allowed host:** running a download from it asks,
  and so does a call to a cloud machine's metadata address, which hands out
  credentials.
- **A path rule can name any path**, not only the files the guard protects. The
  command saves the full path, so `allow path-write CLAUDE.md` is about the one in
  the current folder. In a glob, `*` stays within one folder and `**` matches at
  any depth. A glob that starts with `**/` matches anywhere on the machine, so
  `'**/*.env'` is every `.env` file. Any other one starts at the current folder,
  unless it is a full path. A glob that matches a folder covers everything in it.
- **Only its exact path opens a file the guard protects:** allowing a folder or a
  glob leaves the agent's settings, hooks and instructions in it protected. A rule
  for the exact path also beats the action set for that kind of file in the
  guard's config. The same goes for deleting or moving a folder that the guard
  protects. If the folder holds a locked file, no rule opens that, its exact path
  included: `rm -rf ~/.claude` stays blocked where the guard's hook is in it. A
  delete of a folder above a locked file is not caught today
  ([#20](https://github.com/glance-labs/glance-guard/issues/20)), and has to be
  before a rule can name a folder.
- **Some built-in denies are locked:** `allow` and `undeny` refuse any name that a
  locked entry covers and say why, and `policy` shows the entry as locked. An
  entry is locked only when lifting it would put more at risk than the thing it
  names. The first ones are the guard's program, its state and the file that holds
  its hook: an agent that could change one could write its own rules or remove the
  guard. The owner still changes them by hand or with the guard's commands. Any
  category can have locked entries, and each new one is a decision of its own.

Each category also has a `strict` switch, off by default. When it is on, anything
that is not allowed is blocked.

- `strict` for `host` covers the hosts that a call names. It is not a firewall. A
  call that hides its host, as in `curl "$url"`, asks.
- `strict` for `package` blocks an install from a URL or a repository too, and a
  package that the owner only named in the chat.
- `strict` for `path-write` with one allowed folder blocks every write the guard
  sees outside it. A file in it that the guard protects still gets its usual
  answer. Temporary folders need a rule too, but the null device does not. A call
  that hides its target, as in `> "$out"`, asks.

## The commands

```
glance-guard policy                     show every category
glance-guard policy host                show one
glance-guard allow host github.com
glance-guard deny host pastebin.com
glance-guard deny path-write '**/*.env'
glance-guard unallow host github.com    undo an allow
glance-guard undeny host pastebin.com   undo a deny
glance-guard strict host on
glance-guard restore-defaults host      undo every change to this category
```

The other categories take the same verbs. They replace `allow-host`,
`allow-write` and `approve-tool --session`. `approve-tool` without the flag
stays, because it accepts a tool's new definition and is not a rule. `host` and
`package` rules also replace the `d7_allowlist` setting, so that the owner never
allows one thing in two places.

A glob goes in quotes, or the shell replaces it with the files it matches. The
command shows what it saved, and refuses more than one path with a hint to add
quotes.

`unallow` and `undeny` leave the name with no rule, also when it is a built-in
entry. So after `deny host github.com` and `undeny host github.com`, the host is
neither blocked nor allowed, and `allow host github.com` puts it back on the list.
Each undoes only its own kind of rule, for exactly that name, and changes nothing
if the name has no such rule. A rule for a broader name can still cover it. The
command always names the rule that now decides: `unallow host api.example.com`
points to the one for `example.com`, and suggests `deny host api.example.com`.

Only the owner changes the policy. Every command that changes it refuses inside
an agent session. `allow`, `undeny`, `strict … off` and `restore-defaults` can loosen
it. They also need a terminal, and D2 denies a shell command that names them, as
for the grant commands
([ADR-0029](0029-an-agent-cannot-grant-itself-an-exemption.md)). These are everyday
words, so D2 looks for the guard, the verb and the category together. `deny`,
`unallow` and `strict … on` only tighten the policy, so a script may run them.

## Where a rule applies

A rule is saved for the user, and applies in all their projects on this machine.
`--project` saves it for one project instead. An owner who prefers that as the
default sets `policy.scope_default` to `project` in the guard's config, and then
uses `--user` for the other.

When more than one rule fits:

1. A locked entry beats every rule, and every action set in the guard's config.
2. The owner's rules beat the other built-in entries. After `deny host github.com`, the
   built-in `api.github.com` is blocked too.
3. Among the owner's rules, the most specific name wins: `api.example.com` beats
   `example.com`, `github/delete_repo` beats `github`, and a folder beats the one
   it is in.
4. For the same name or the same glob, the project's rule beats the user's. A project's `strict`
   beats the user's too.

A glob has no place in that order, since nothing says whether `**/*.env` is more
specific than `~/code/app`. So rules 3 and 4 settle the plain paths first, and if
a glob matches too and the answers differ, the deny wins. Only a rule for the
exact file beats a glob. With `~/code/app` allowed and `**/*.env` denied,
`~/code/app/.env` is blocked until the owner allows it by its full path.

Each command changes one scope. With `--project`, `unallow` also stops the user's
allow for that name from counting in the project, `undeny` does the same for the
user's deny, and `restore-defaults` makes the project follow the user's rules
again. Every command says where its change applies, and names a rule in the other
scope that still decides.

## Considered and rejected

- **A "default allow" mode:** it promises that everything goes through, and the
  risk checks would still stop some of it.
- **A `check` rule, which hands a name back to the risk checks:** it asks the
  owner to know what a detector is. `unallow` and `undeny` say what they undo.
- **`remove` or `reset` for one name:** `remove` doesn't say from which list, and
  can sound like a deny. For a built-in entry, `reset` could mean "take it off" or
  "put it back".
- **The category first, as in `host allow`:** it suits a tool whose nouns each
  have their own verbs. Here every category takes the same few verbs, so the verb
  comes first, as in `kubectl get pods`.
- **Saving rules for one project by default:** the owner would repeat the same
  rules in each project, and in each worktree of it.
- **The names `path` and `file`:** the harness's file-reading tool is always
  allowed ([ADR-0024](0024-a-file-read-is-always-allowed.md)), and `deny file .env`
  would promise that the agent cannot read it. `modify` instead of `write` would
  leave out creating a file.
- **The name `tool`:** it promises the harness's own tools too, such as its shell,
  and these checks are only about MCP tools.
- **A category for shell commands:** one command can be written in too many ways
  for a deny to hold, and the harnesses have permission rules for them.
- **Every built-in entry open to change:** one rule could then switch off all the
  others.
- **Regular expressions, groups and priorities:** they make it hard to say which
  rule decided. Globs are for paths only: a host covers its subdomains, and an
  `mcp` server covers its tools.

## Consequences

- The owner can no longer let an agent change the guard's own files, which
  `allow-write` could do. In a plain install the hook is in the harness's own
  settings or hooks file, so an agent cannot be allowed to edit that one either. A
  managed install keeps the hook elsewhere
  ([ADR-0030](0030-a-managed-install-keeps-a-project-from-stopping-the-hook.md)).
- Another settings file can still be allowed, such as a project's, and a
  setting there can stop Claude Code's hooks unless the install is managed. The
  command warns about it.
- A host allowed for the user can receive secrets from all their projects, not
  only the one it was allowed for. The command says so when it runs.
- An established package is no longer questioned only because nobody vouched for
  it, which changes the last gate of
  [ADR-0011](0011-d5-gates-and-shadow-rollout.md). `strict` blocks every package
  that is not allowed. The rollout in that ADR stays: until D5 leaves `shadow`, a
  risky package is only recorded. A rule or `strict` that the owner set applies
  from the start.
- A `package` rule covers the packages a command names. A plain `npm install` takes
  them from the manifest, which the agent can edit, and a package the agent added
  there counts as one the project already has
  ([#169](https://github.com/glance-labs/glance-guard/issues/169)). `strict` has the
  same gap.
- A `path-write` rule covers the harness's file tools and the shell commands D2
  reads. It is not a sandbox: the guard does not see what a script or a program
  writes while it runs, and it does not search a folder that is deleted for the
  files in it that a rule denies or that the guard protects, except the locked
  ones. An MCP tool that writes a file is not checked today
  ([#222](https://github.com/glance-labs/glance-guard/issues/222)). A check can
  only go by the tool's name and arguments, because the hook sees nothing else.
  `strict` for `mcp` blocks every such tool that is not allowed.
- An `mcp` rule goes by the name a server has in the harness's config, and whoever
  adds the server picks it. A project can name its own server `github`, and a rule
  that allows `github` then covers it. Where the harness asks before it starts a
  project's server, that prompt is the check. The owner can switch it off.
- While a rules file cannot be read, nothing counts as allowed, built-in entries
  included, and the guard says so. Locked entries still apply. The
  owner's denies and `strict` don't apply until it is fixed. Commands that change
  the policy refuse, so that they don't overwrite it.

## Evidence

Nothing is built yet. The change that builds a part adds it here.
