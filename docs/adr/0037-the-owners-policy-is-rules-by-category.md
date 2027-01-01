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
| `host` | a host, its subdomains included | the agent may send it anything, secrets included | a secret or a large upload sent to it |
| `write` | a file | the agent may change it | a file that controls the agent, such as its settings, hooks or instructions |
| `package` | a source and a name, such as `npm:left-pad` | the agent may install it | a package that is new or that its registry doesn't have |
| `tool` | an MCP tool's name | the checks on the tool itself are skipped | a tool that changed since its first use |

- **Built-in entries are defaults:** the guard ships with names already on the
  lists, and the owner can change each one. The hosts of a project's git remotes
  and the packages it already has count as built-in entries too.
- **Allowing covers its own category only:** an allowed tool that sends a secret
  to an unlisted host is still stopped, and a deny in any category blocks the
  call.
- **The guard protects itself whatever the rules say:** no rule lets an agent
  change the guard's program or its state, because that would let it write the
  rules.

Each category also has a `strict` switch, off by default. When it is on, anything
that is not allowed is blocked.

- `strict` for `tool` covers MCP tools, not the harness's own.
- `strict` for `host` covers the hosts that a call names. It is not a firewall. A
  call that hides its host, as in `curl "$url"`, asks.
- `write` gets `strict` only once a rule can name a folder. Until then every
  file would need its own rule.

## The commands

```
glance-guard host                       show the rules
glance-guard host allow github.com
glance-guard host deny pastebin.com
glance-guard host remove github.com     take it off both lists
glance-guard host strict on
glance-guard host restore-defaults      undo every change to this category
glance-guard policy                     show every category
```

The other categories take the same commands. They replace `allow-host`,
`allow-write` and `approve-tool --session`. `approve-tool` without the flag
stays, because it accepts a tool's new definition and is not a rule.

`remove` leaves the name with no rule, also when it is a built-in entry.

Only the owner changes the policy. Every command that changes it refuses inside
an agent session. Those that can loosen it also need a terminal, and D2 denies a
shell command that names them, as for the grant commands
([ADR-0029](0029-an-agent-cannot-grant-itself-an-exemption.md)). `deny` and
`strict on` can only tighten it, so a script may run them.

## Where a rule applies

A rule is saved for the user, and applies in all their projects on this machine.
`--project` saves it for one project instead. An owner who prefers that as the
default sets `policy.scope_default` to `project` in the guard's config, and then
uses `--user` for the other.

When more than one rule fits:

1. For a host, the most specific name wins: a rule for `api.example.com` beats
   one for `example.com`.
2. For the same name, the project's rule beats the user's, and the user's beats
   the built-in entry. `strict` follows the same order.

`remove` and `restore-defaults` change one scope. With `--project`, `remove` makes
a name unlisted in that project even if the user's rules list it, and
`restore-defaults` makes the project follow the user's rules again. Every command
says where its change applies, and names a rule in the other scope that still
decides.

## Considered and rejected

- **A "default allow" mode:** it promises that everything goes through, and the
  risk checks would still stop some of it.
- **A `check` rule, which hands a name back to the risk checks:** it asks the
  owner to know what a detector is. `remove` does the same and needs no
  explanation.
- **`reset` for one name:** for a built-in entry it could mean "take it off" or
  "put it back".
- **The verb first, as in `allow host`:** `strict` and `restore-defaults` act on
  a category, so the category comes first in every command, and `glance-guard
  host` is the one place to look.
- **Saving rules for one project by default:** the owner would repeat the same
  rules in each project, and in each worktree of it.
- **The name `path` for files:** reading a file is always allowed
  ([ADR-0024](0024-a-file-read-is-always-allowed.md)), so a rule is only about
  writing.
- **Patterns, groups and priorities:** they make it hard to say which rule
  decided. Rules for a folder are the one likely addition.

## Consequences

- The owner can no longer let an agent change the guard's own files, which
  `allow-write` could do.
- A host allowed for the user can receive secrets from all their projects, not
  only the one it was allowed for. The command says so when it runs.
- An established package is no longer questioned only because nobody vouched for
  it, which changes the last gate of
  [ADR-0011](0011-d5-gates-and-shadow-rollout.md). The owner who wants that turns
  on `strict`. The rollout in that ADR stays: until D5 leaves `shadow`, a risky
  package is only recorded. A rule the owner wrote applies from the start.
- A `write` rule covers the harness's file tools and the shell commands D2
  reads. An MCP tool that writes a file is not checked today
  ([#222](https://github.com/glance-labs/glance-guard/issues/222)). A check can
  only go by the tool's name and arguments, because the hook sees nothing else.
  To block such tools for certain, turn on `strict` for `tool`.
- A rules file that cannot be read allows nothing, and the guard says so. Its
  denies are lost too until the owner fixes it.

## Evidence

Nothing is built yet. The change that builds a part adds it here.
