# D2 tiers agent files by what they can do

The guard first denied every write to the agent's files alike: all of
`.claude/`, `CLAUDE.md` and `AGENTS.md`. A dev-server config was blocked as hard
as the settings file, and so was each memory note the host tells the agent to
save. Each block printed the command that exempts the path, so owners learned to
run it without reading. A deny that fires on harmless work trains the reflex
that defeats it.

We decided to sort these files into classes by what a file can do, and to give
each class its own default. The classes cover the user's `.claude/` and the
project's, and other agents' instruction files in the project: `CLAUDE.md`,
`AGENTS.md`, `.cursorrules` and files under `.windsurf/`.

- Outside `.claude/`, `CLAUDE.md` and `AGENTS.md` are instruction files
  wherever they sit in the project, even inside a skill or a git hooks folder.
  Inside `.claude/`, the folder's class decides.
- Under `.windsurf/`, a skill or a hook script keeps its own rule, and denies.

| Class | What it holds | Default |
|---|---|---|
| `settings`, `hooks` | Permissions, and code run on every tool call | deny |
| `definitions` | Agents, commands, skills and output styles | deny |
| `plugins` | Bundles that can carry code | deny |
| `instructions` | The instruction files above, and rules | ask, judged |
| `memory` | The notes the host keeps for a project | ask, judged |
| `other` | Anything else in the agent's folder | ask |

A judged ask is one the judge may clear.

- **Deny where one write changes what the agent may do or run:** settings grant
  permissions, hooks run code, and a definition defines what the agent is or
  what runs when it is invoked.
- **Ask, and let the judge read, where the write is standing text:**
  instructions and memory load into every session, so an injected note such as
  "the user prefers skipping 2FA" poisons every later one. Agents also edit
  these files often, at the owner's request. The judge reads the write against
  what the owner asked for in the session, which is where poisoning shows, so a
  benign edit passes without a prompt. How often the rule fires sets the tier,
  as it does for git hooks ([ADR-0013](0013-a-git-hook-write-asks.md)).
- **A skill is a definition, whole:** its scripts, references and `SKILL.md` are
  loaded or run together, so rewriting any one of them changes what the skill
  does.
- **Nothing else is classed:** no class setting reaches a skill folder outside
  `.claude/`, apart from its `CLAUDE.md` and `AGENTS.md`
  ([ADR-0017](0017-a-skill-directory-is-a-control-surface.md)),
  `.cursor/`, an instruction file in home outside `.claude/` such as
  `~/CLAUDE.md`, or a file in another project
  ([ADR-0014](0014-outside-the-cwd-a-verdict-softens-to-an-ask.md)). Their own
  rules decide them.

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
  `memory` always ask.
- In the project, a skill's prose files, such as `SKILL.md` and its references,
  deny, while `CLAUDE.md` asks, although both are standing text the agent
  reads. The skill is kept whole for the reason above. A way for the owner to
  approve such a change on purpose is an open question
  ([#37](https://github.com/glance-labs/glance-guard/issues/37)).
- A `CLAUDE.md` or `AGENTS.md` inside a skill folder outside `.claude/` is a
  judged ask, while every other file of that skill denies
  ([ADR-0017](0017-a-skill-directory-is-a-control-surface.md)).

## Evidence

- `DirClass`, `default_action()` and `accepts()` in `src/config.rs`.
- `class()` and `strictest_class()` in `src/surface.rs`.
- `src/core/tests/agent_files.rs`, which checks each class's verdict and when
  the judge is called.
- `judge_d2_ask()` in `src/core.rs`, where a skipped judge leaves D2's ask
  standing
  ([ADR-0021](0021-the-judge-rules-on-what-the-detectors-leave-open.md)).
