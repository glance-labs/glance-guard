# The owner's policy is rules by category

The owner could allow things in three ways, each with its own command and its
own meaning, and could deny nothing. A built-in entry could not be taken off its
list, and every grant was for one folder. We decided on one model for all of it:

> **Allowed** things are trusted. **Denied** things are blocked. For everything
> else, the guard steps in only when something looks risky, and tells you why.

What the guard must do is in the spec, under
[The owner's policy](../SPEC.md#the-owners-policy). This is why it looks the way
it does:

- **Four categories, named for what a rule controls:** `host`, `path-write`,
  `package` and `mcp`. "Deny" plus a category's name must promise no more than the
  guard does.
- **The same verbs in each category**, and the verb comes first. Each undo names
  the rule it undoes.
- **An allow covers its own category only.** Trust in a tool says nothing about
  the host it sends to.
- **Rules are the user's, not the project's, unless they say so.** Most of them
  are the same in every project.
- **Built-in entries are defaults, except a few that are locked.** An entry is
  locked only when lifting it would put more at risk than the thing it names. An
  agent that could change the guard's own files could write its own rules. Each new
  locked entry is a decision of its own.
- **The most specific name wins, but with a glob the deny wins.** Nothing says
  whether `**/*.env` is more specific than `~/code/app`, so the safer answer does.
- **A broad allow does not open a protected file.** The owner who allows their
  projects folder is not thinking of the agent's settings inside it.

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

- The policy replaces `allow-host`, `allow-write`, `approve-tool --session` and the
  `d7_allowlist` setting, so that the owner never allows one thing in two places.
  `approve-tool` without the flag stays, because it accepts a tool's new definition
  and is not a rule.
- The owner can no longer let an agent change the guard's own files, which
  `allow-write` could do. In a plain install the hook is in the harness's own
  settings or hooks file, so an agent cannot be allowed to edit that one either. A
  managed install keeps the hook elsewhere
  ([ADR-0030](0030-a-managed-install-keeps-a-project-from-stopping-the-hook.md)).
- Another settings file can still be allowed, such as a project's, and a setting
  there can stop Claude Code's hooks unless the install is managed. The command
  warns about it.
- A host allowed for the user can receive secrets from all their projects, not
  only the one it was allowed for. The command says so when it runs.
- An established package is no longer questioned only because nobody vouched for
  it, which changes the last gate of
  [ADR-0011](0011-d5-gates-and-shadow-rollout.md). `strict` blocks every package
  that is not allowed. The rollout in that ADR stays.
- `strict` is not a firewall or a sandbox. It covers what the guard can read in a
  call, and the spec lists what it cannot.

## Evidence

Nothing is built yet. The change that builds a part adds it here, and updates the
ADRs it affects.
