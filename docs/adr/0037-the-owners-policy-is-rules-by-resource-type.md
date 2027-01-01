# The owner's policy is rules by resource type

The owner could allow things in three ways, each with its own command and
meaning, for one folder at a time, and could deny nothing. We decided on one
model: the owner allows or denies a resource of a resource type, with the same
commands for every type. The rules are in the spec, under
[The owner's policy](../SPEC.md#the-owners-policy).

- **A deny always wins**, as in Claude Code's permissions, Cedar and AWS. Nobody has
  to work out which of two rules is closer.
- **A type names the thing, and never what is done to it.** Writing is the `--write`
  option of `path`.
- **A name promises no more than the guard does.** So there is no "default allow",
  since the risk checks still run, and no type for shell commands, which can be
  written in too many ways for a deny to hold.
- **Rules are the user's unless they say `--project`**, because most are the same in
  every project.
- **A few built-in denies are locked**, where lifting one would put more at risk than
  the thing it names: an agent that could change the guard's own files could write
  its own rules. Each new locked entry is a decision of its own.
- **The decision is one function of our own** that reads no file, so a policy engine
  could replace it.

## Considered and rejected

- **A policy engine, such as Cedar or Rego:** the hard part is to work out which
  resources a call touches, and no engine does that. Cedar has no "ask" and brings
  more than 100 crates.
- **The operating system's permissions or sandbox:** the agent runs as the owner and
  can change permissions back. A sandbox has to start the command, and a hook only
  answers before the harness does.
- **The most specific rule wins:** it allows an exception inside a deny, but nothing
  says whether `**/*.env` is more specific than `~/code/app`. It can be added later.
- **One type for every path:** allowing a folder would open the agent's settings in
  it.

## Consequences

- The owner cannot open a part of something denied.
- An agent can no longer be allowed to change the guard's own files. In a plain
  install that includes the harness's settings file, which holds the hook. A managed
  install avoids it
  ([ADR-0030](0030-a-managed-install-keeps-a-project-from-stopping-the-hook.md)).
- An agent can no longer send a credential file to an allowed host.
- A host allowed for the user can receive secrets from all their projects.
- When their parts are built, a denied path can no longer be read
  ([ADR-0024](0024-a-file-read-is-always-allowed.md)), and an established package is
  no longer questioned only for being unlisted
  ([ADR-0011](0011-d5-gates-and-shadow-rollout.md)).

## Evidence

Nothing is built yet. The change that builds a part adds it here.
