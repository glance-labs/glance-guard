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
| `write` | a file | the agent may change it | a file that controls the agent, such as its settings, hooks or instructions ([ADR-0027](0027-d2-tiers-agent-files-by-what-they-can-do.md)) |
| `package` | a source and a name, such as `npm:left-pad` | the agent may install it | a package that is new, that its registry doesn't have, or that the guard can't look up |
| `tool` | an MCP tool's name | the checks on the tool itself are skipped | a tool that changed since its first use |

- **Built-in entries are defaults:** the guard ships with names already on the
  lists, and the owner can change each one that is not locked. The hosts of a
  project's git remotes and the packages it already has count as built-in entries
  too, and so does this machine, as in `localhost`.
- **Allowing covers its own category only:** an allowed tool that sends a secret
  to an unlisted host is still stopped, and a deny in any category blocks the
  call. The judge, when it is set up, can still stop a call that the rules allow.
- **Two checks stay on for an allowed host:** running a download from it asks,
  and so does a call to a cloud machine's metadata address, which hands out
  credentials.
- **A rule for a file beats the action set for its kind** in the guard's config.
  The command saves the full path, so `allow write CLAUDE.md` is about the one in
  the current folder.
- **Some built-in denies are locked:** `allow` and `undeny` refuse any name that a
  locked entry covers and say why, and `policy` shows the entry as locked. An
  entry is locked only when lifting it would put more at risk than the thing it
  names. The first ones are the guard's program, its state and the file that holds
  its hook: an agent that could change one could write its own rules or remove the
  guard. The owner still changes them by hand or with the guard's commands. Any
  category can have locked entries, and each new one is a decision of its own.

Each category also has a `strict` switch, off by default. When it is on, anything
that is not allowed is blocked.

- `strict` for `tool` covers MCP tools, not the harness's own.
- `strict` for `host` covers the hosts that a call names. It is not a firewall. A
  call that hides its host, as in `curl "$url"`, asks.
- `strict` for `package` blocks an install from a URL or a repository too, and a
  package that the owner only named in the chat.
- `write` gets `strict` only once a rule can name a folder. Until then every
  file would need its own rule.

## The commands

```
glance-guard policy                     show every category
glance-guard policy host                show one
glance-guard allow host github.com
glance-guard deny host pastebin.com
glance-guard unallow host github.com    undo an allow
glance-guard undeny host pastebin.com   undo a deny
glance-guard strict host on
glance-guard restore-defaults host      undo every change to this category
```

The other categories take the same verbs. They replace `allow-host`,
`allow-write` and `approve-tool --session`. `approve-tool` without the flag
stays, because it accepts a tool's new definition and is not a rule.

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
3. Among the owner's rules for a host, the most specific name wins: a rule for
   `api.example.com` beats one for `example.com`.
4. For the same name, the project's rule beats the user's. A project's `strict`
   beats the user's too.

Each command changes one scope. With `--project`, `unallow` also stops the user's
allow for that name from counting in the project, `undeny` does the same for the
user's deny, and `restore-defaults` makes the project follow the user's rules again. Every command
says where its change applies, and names a rule in the other scope that still
decides.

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
- **The name `path` for files:** reading a file is always allowed
  ([ADR-0024](0024-a-file-read-is-always-allowed.md)), so a rule is only about
  writing.
- **Every built-in entry open to change:** one rule could then switch off all the
  others.
- **Patterns, groups and priorities:** they make it hard to say which rule
  decided. Rules for a folder are the one likely addition.

## Consequences

- The owner can no longer let an agent change the guard's own files, which
  `allow-write` could do. In a plain install the hook is in the harness's own
  settings or hooks file, so an agent cannot be allowed to edit that one either. A managed
  install keeps the hook elsewhere
  ([ADR-0030](0030-a-managed-install-keeps-a-project-from-stopping-the-hook.md)).
- Another settings file can still be allowed, such as a project's, and a
  setting there can stop Claude Code's hooks unless the install is managed. The
  command warns about it.
- A host allowed for the user can receive secrets from all their projects, not
  only the one it was allowed for. The command says so when it runs.
- An established package is no longer questioned only because nobody vouched for
  it, which changes the last gate of
  [ADR-0011](0011-d5-gates-and-shadow-rollout.md). `strict` blocks
  every package that is not allowed. The rollout in that ADR stays: until D5 leaves `shadow`, a risky
  package is only recorded. A rule or `strict` that the owner set applies from the
  start.
- A `package` rule covers the packages a command names. A plain `npm install` takes
  them from the manifest, which the agent can edit, and a package the agent added
  there counts as one the project already has
  ([#169](https://github.com/glance-labs/glance-guard/issues/169)). `strict` has the
  same gap.
- A `write` rule covers the harness's file tools and the shell commands D2
  reads. An MCP tool that writes a file is not checked today
  ([#222](https://github.com/glance-labs/glance-guard/issues/222)). A check can
  only go by the tool's name and arguments, because the hook sees nothing else.
  To block such tools for certain, turn on `strict` for `tool`.
- While a rules file cannot be read, nothing counts as allowed, built-in entries
  included, and the guard says so. Locked entries still apply. The
  owner's denies and `strict` don't apply until it is fixed. Commands that change
  the policy refuse, so that they don't overwrite it.

## Evidence

Nothing is built yet. The change that builds a part adds it here.
