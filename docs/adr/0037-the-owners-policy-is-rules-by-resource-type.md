# The owner's policy is rules by resource type

The owner could allow things in three ways, each with its own command and
meaning, for one folder at a time. They could deny nothing. We decided on one model:
the owner allows or denies a resource of a resource type, with the same commands for
every type. The rules are in the spec, under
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

What each detector does with a rule is in
[FR-28](../SPEC.md#the-owners-policy). Compared with the guard without a policy:

- **Tighter, before the owner makes any rule:**
  - A credential file is no longer sent to an allowed host.
  - Nothing can open the guard's own files to an agent. In a plain install that
    includes the harness's settings file, which holds the hook. A managed install keeps
    the hook elsewhere, so the settings file stays free
    ([ADR-0030](0030-a-managed-install-keeps-a-project-from-stopping-the-hook.md)).
  - A folder that holds the guard's state or hook file cannot be deleted.
- **Looser, before the owner makes any rule:**
  - An established package is no longer questioned only for being unlisted
    ([ADR-0011](0011-d5-gates-and-shadow-rollout.md)).
  - A credential file may be used with any host when it is not sent, as in a login.
- **Only once the owner makes a rule or turns `strict` on:**
  - A deny and `strict` stop calls that no detector stops. A denied path cannot even
    be read ([ADR-0024](0024-a-file-read-is-always-allowed.md)).
  - A host allowed for the user can receive secrets from all their projects.
  - An allow of an MCP server covers every tool it has, and the ones it adds later.
- **Given up:** the owner cannot open a part of something denied, and a script cannot
  set up the policy, because every change needs a terminal.

## Evidence

Nothing is built yet. The change that builds a part adds it here.
