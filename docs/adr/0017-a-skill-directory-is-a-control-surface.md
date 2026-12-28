# A skill directory is a control surface

A skill is a directory, not only its `SKILL.md`. Per the
[Agent Skills standard](https://agentskills.io), the agent also loads or runs
the files beside it, such as `scripts/`, `references/` and `assets/`. A write
to any of them changes what the agent does. We decided that D2 protects every
file in a skill directory.

A folder named `skills` is not always a skill directory. Its location decides:

| Location | Examples | Control surface? |
|---|---|---|
| The project root, or directly inside an agent's folder ([ADR-0035](0035-d2-knows-an-agents-folder-by-name.md)) | `skills/`, `.agents/skills/`, `~/.grok/skills/` | Yes, every file in it at any depth |
| Anywhere else | `src/skills/`, `docs/skills/` | No, except a file named `SKILL.md` |

Agents load skills from the first kind of location. A `skills` folder anywhere
else is usually the project's own code or docs, such as `src/skills/list.ts`.
This rule leaves those files writable, because protecting them would block
everyday work. The rule for `hooks/` also goes by location, for the same
reason.

## Evidence

- `is_skill_dir()` in `src/surface/names.rs`.
- `tests/fixtures/decisions/d2-skill-dir.json`, which `tests/decisions.rs` replays.
