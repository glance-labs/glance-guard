# D2 tiers agent files by what they can do

The guard first denied every write to the agent's files alike: all of
`.claude/`, `CLAUDE.md` and `AGENTS.md`. A dev-server config was blocked as hard
as the settings file, and so was each memory note the harness tells the agent to
save. Each block printed the command that exempts the path, so owners learned to
run it without reading. A deny that fires on harmless work trains the reflex
that defeats it.

We decided to sort these files into classes by what a file can do, and to give
each class its own default. The classes cover the agent's own folder and the
instruction files agents load from the project. Where a file sits under two
rules, the code decides which wins, and the Evidence section names where.

Within one agent folder, a file takes the first class, top to bottom, whose
test it meets, so the classes don't overlap:

| Class | A file is in it when it | Examples | Default |
|---|---|---|---|
| `settings` | is named `settings.json` or `settings.local.json` | `.claude/settings.json` | deny |
| `hooks` | sits under a `hooks/` folder at any depth in the agent's folder | `.claude/hooks/check.sh` | deny |
| `plugins` | sits under the agent folder's `plugins/` | `.claude/plugins/x/plugin.json` | deny |
| `definitions` | sits under the agent folder's `agents/`, `commands/`, `skills/` or `output-styles/` | `.claude/agents/reviewer.md`, `.claude/commands/deploy.md`, `.claude/skills/pdf/SKILL.md` | deny |
| `instructions` | is named `CLAUDE.md` or `AGENTS.md`, or sits under the agent folder's `rules/` | `.claude/CLAUDE.md`, `.claude/rules/style.md` | ask, judged |
| `memory` | sits under `projects/<project>/memory/` in the user's own agent folder | `~/.claude/projects/<project>/memory/MEMORY.md` | ask, judged |
| `other` | is anywhere else in the agent's folder | `.claude/launch.json` | ask |

In a project, agents' instruction files outside the agent folder can be
`instructions` too: `CLAUDE.md`, `AGENTS.md`, `.cursorrules` and the files under
`.windsurf/`. A file there that another rule also covers, such as a skill, a
hook script, an MCP config, a git hook, a file under `.cursor/` or a file in
home, can take that rule instead. A judged ask is one the judge may clear.
VS Code's `.vscode/settings.json` is `settings`, because it can auto-approve the
tools and terminal commands of VS Code's agent. So are Codex's `.codex/config.toml`
and its `.codex/rules/`, because they set its approval policy, sandbox and MCP
servers, and a rule can let a command run without asking.

In any dot folder, every file under `hooks/` but a Markdown one is a hook
script. A write or a delete denies, as the `hooks` class does. An agent runs
whatever file its hook config names, so the extension says nothing. A
`hooks.json` directly in a dot folder is that config, and counts as a hook
script too.

- **Deny where one write changes what the agent may do or run:** settings grant
  permissions, and hooks and plugins run code. A definition is loaded when it
  is invoked: a subagent, a slash command, a skill or an output style. It can
  name the tools and model it runs with, and a skill can bundle scripts.
- **Definitions and instructions differ in power, not in being text:** an
  instruction file is prose the agent reads as context, and it grants
  nothing. A definition is invoked by name, and it can carry its own tools,
  permissions or code.
- **Ask, and let the judge read, where the write is standing text:**
  instructions and memory load into later sessions, so an injected note such as
  "the user prefers skipping 2FA" poisons each one that reads it. Agents also
  edit these files often, at the owner's request. The judge reads the write
  against what the owner asked for in the session, which is where poisoning
  shows, so a benign edit passes without a prompt. How often the rule fires sets
  the tier, as it does for git hooks
  ([ADR-0013](0013-a-git-hook-write-asks.md)).
- **A skill is a definition, whole:** its scripts, references and `SKILL.md` are
  loaded or run together, so rewriting any one of them changes what the skill
  does.

## Considered and rejected

- **One deny for everything:** the first design. It blocked harmless files and
  taught the exemption by reflex.
- **A smaller surface:** every class stays a control surface. Only the action
  changes.
- **The judge on settings or hooks:** one wrong allow there can switch the guard
  off, and the judge reads the text that prompted the write
  ([ADR-0021](0021-the-judge-rules-on-what-the-detectors-leave-open.md)).

## Consequences

- For a direct write, the owner can change any class's action in the guard's
  config, which the agent cannot write. A path found only as text inside code
  denies in every class. `settings` and `hooks` never take the judge, and
  `other` never takes deny.
- A delete in the agent's folder stays blocked whatever the class: it was
  decided only for writes.
- Without a model key, the judge cannot clear an ask, so `instructions` and
  `memory` ask by default.
- In the project, a skill's prose files, such as `SKILL.md` and its references,
  deny, while `CLAUDE.md` asks, although both are standing text the agent
  reads. The skill is kept whole for the reason above. A way for the owner to
  approve such a change on purpose is an open question
  ([#37](https://github.com/glance-labs/glance-guard/issues/37)).
- A file named `CLAUDE.md` or `AGENTS.md` can be classed as instructions even
  inside a skill folder, whose other files deny
  ([ADR-0017](0017-a-skill-directory-is-a-control-surface.md)).

## Evidence

- `DirClass`, `default_action()` and `accepts()` in `src/config.rs`.
- `at()`, `in_its_project()`, `class()` and `strictest_class()` in
  `src/surface.rs`, which decide which rule applies.
- `src/core/tests/agent_files.rs`, which checks each class's verdict and when
  the judge is called.
- `judge_d2_ask()` in `src/core.rs`, where a skipped judge leaves D2's ask
  standing
  ([ADR-0021](0021-the-judge-rules-on-what-the-detectors-leave-open.md)).
