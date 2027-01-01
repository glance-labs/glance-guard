# The owner's policy is rules by resource type

The owner could allow things in three ways, each with its own command and its
own meaning, and could deny nothing. A built-in entry could not be taken off its
list, and every grant was for one folder. We decided on one model for all of it:

> **Allowed** things are trusted. **Denied** things are blocked. For everything
> else, the guard steps in only when something looks risky, and tells you why.

What the guard must do is in the spec, under
[The owner's policy](../SPEC.md#the-owners-policy). This is why it looks the way
it does:

- **Six resource types, each named for the thing itself:** `host`, `path`,
  `protected-path`, `credential-path`, `package` and `mcp`. What is done to the thing
  is not part of the name: it is the `--write` option of `path`. A deny must promise
  no more than the guard does.
- **The same verbs for each type**, and the verb comes first. Each undo names the
  rule it undoes.
- **A deny always wins.** Claude Code's permissions, Cedar and AWS work this way, so
  owners expect it, and nobody has to work out which of two rules is closer.
- **Rules are the user's, not the project's, unless they say so**, and the two add
  up. Most rules are the same in every project.
- **An allow covers its own resource only.** Trust in a tool says nothing about the
  host it sends to. The owner who allows a folder is not thinking of the agent's
  settings inside it.
- **Built-in allows are defaults. A few built-in denies are locked**, because
  lifting one would put more at risk than the thing it names. An agent that could
  change the guard's own files could write its own rules. A credential file opens
  everything it is a key to. The policy still shows them, so that nobody is
  surprised. Each new locked entry is a decision of its own.
- **The decision is one function of our own**, from the rules and the resources a
  call names to an answer. It reads no file, and a policy engine could replace it.

## Considered and rejected

- **An existing policy engine:** the hard part is to work out which resources a
  call touches, and no engine does that. Cedar answers only allow or deny, so "ask"
  would stay ours, and it brings more than 100 crates to the guard's 74. Rego,
  through `regorus`, is a language to write these same rules in, and the slowest to
  start, which every call pays. Policies here do not leave the machine, so a shared
  format gains nothing yet. Globs do come from a library, `globset`.
- **The operating system's permissions:** the agent runs as the owner, and can
  change them back.
- **The operating system's sandbox**, such as Landlock or Seatbelt: it holds inside
  scripts too, but it has to start the command, and a hook only answers before the
  harness does. Claude Code has a sandbox of its own that an owner can turn on as
  well.
- **The most specific rule wins:** it allows an exception inside a deny, but a glob
  has no clear place in it. Nothing says whether `**/*.env` is more specific than
  `~/code/app`. It can be added if owners need exceptions.
- **A "default allow" mode:** it promises that everything goes through, and the
  risk checks would still stop some of it.
- **A `check` rule, which hands a resource back to the risk checks:** it asks the
  owner to know what a detector is. `unallow` and `undeny` say what they undo.
- **`remove` or `reset` for one resource:** `remove` doesn't say from which list, and
  can sound like a deny. For a built-in entry, `reset` could mean "take it off" or
  "put it back".
- **The type first, as in `host allow`:** it suits a tool whose nouns each have their
  own verbs. Here every type takes the same few verbs, so the verb comes first, as
  in `kubectl get pods`.
- **Saving rules for one project by default:** the owner would repeat the same
  rules in each project, and in each worktree of it.
- **One type for every path:** allowing a folder would then open the agent's settings
  in it, unless a special rule said otherwise.
- **The names `agent-file` and `credential-file`:** much of what they cover is
  folders, such as `.claude/` and `~/.ssh`.
- **A type for each access, as in `path-write`:** it reads like a kind of path. Deno,
  Node.js, AWS and Cedar all keep the operation apart from the thing it is done to.
  `write` is their usual word, and AWS's access level of that name also covers
  creating and deleting. A rule with no operation covers all of them, as in Cedar.
- **The name `tool`:** it promises the harness's own tools too, such as its shell,
  and these checks are only about MCP tools.
- **A type for shell commands:** one command can be written in too many ways for a
  deny to hold, and the harnesses have permission rules for them.
- **Every built-in entry open to change:** one rule could then switch off all the
  others.

## Consequences

- The policy replaces `allow-host`, `allow-write`, `approve-tool --session` and the
  `d7_allowlist` setting, so that the owner never allows one thing in two places.
  `approve-tool` without the flag stays, because it accepts a tool's new definition
  and is not a rule.
- The owner cannot open a part of something denied. They deny the other parts
  instead, or turn on `strict` and allow the part.
- The owner can no longer let an agent change the guard's own files, which
  `allow-write` could do. In a plain install the hook is in the harness's own
  settings or hooks file, so an agent cannot be allowed to edit that one either. A
  managed install keeps the hook elsewhere
  ([ADR-0030](0030-a-managed-install-keeps-a-project-from-stopping-the-hook.md)).
- Another settings file can still be allowed, such as a project's, and a setting
  there can stop Claude Code's hooks unless the install is managed.
- An agent can no longer send a credential file to an allowed host, as in
  `scp .env my-server:`. The owner runs that themselves. A secret in a request to an
  allowed host still goes through, because calls to an API need it.
- A denied path cannot be read, so a file read is no longer always allowed
  ([ADR-0024](0024-a-file-read-is-always-allowed.md)). Every other read still is.
- A host allowed for the user can receive secrets from all their projects, not
  only the one it was allowed for.
- An established package is no longer questioned only because nobody vouched for
  it, which changes the last gate of
  [ADR-0011](0011-d5-gates-and-shadow-rollout.md). `strict` blocks every package
  that is not allowed. The rollout in that ADR stays.

## Evidence

Nothing is built yet. The change that builds a part adds it here, and updates the
ADRs it affects.
