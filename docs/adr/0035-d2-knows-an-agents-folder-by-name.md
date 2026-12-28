# D2 knows an agent's folder by name

An agent keeps its config in a dot folder, such as `.claude`, `.codex` or
`.agents`. Three of the things D2 guards there have no name of their own to go
by: a `skills/` directory, the files under `hooks/`, and a `hooks.json`
([ADR-0017](0017-a-skill-directory-is-a-control-surface.md),
[ADR-0027](0027-d2-tiers-agent-files-by-what-they-can-do.md)). The same names
anywhere else are a project's own files. So D2 has to tell an agent's folder
from every other one.

We decided that D2 keeps a list of the folders agents read their config from,
and matches a folder's name against it, in any case. A dot folder that is not
on the list gets no verdict from these rules, in a project and in home.

Most dot folders belong to a tool that is not an agent, such as `.cache` and
`.venv`. A write to `.cache/hooks/run.sh` or `.venv/skills/a.md` is ordinary
work, and a deny there blocks it. A deny that fires on harmless work also
trains the owner to exempt a path without reading. The folders that agents
read are few, and each agent documents its own, so they can be listed.

## Considered and rejected

- **Any dot folder is an agent's:** there is no list to keep, and it covers an
  agent that nobody has listed. The price is a false deny in the dot folder of
  every other tool, and there are far more of those than of agents.

## Consequences

- An agent whose folder is not on the list is not covered until its name is
  added. A write to its hooks or its skills gets no verdict from these rules.
- The list ships with the guard, and no setting adds a name to it. A new agent
  is covered from the release that names its folder.
- Where D2 cannot read a folder's name, it does not assume the name is off the
  list. A glob, or a name with a part only the shell knows, counts as an
  agent's folder when it opens with `.`
  ([ADR-0005](0005-d2-reads-shell-commands-over-inclusively.md)).
- A file that D2 knows by its own name does not depend on the list: `SKILL.md`,
  `CLAUDE.md`, `AGENTS.md` and `.mcp.json` are surfaces in any folder, and so is
  a `skills/` directory at a project's root.
- `.git` and `.husky` are not on the list. Their hooks are git's
  ([ADR-0013](0013-a-git-hook-write-asks.md)).

## Evidence

- `AGENT_DIRS`, `is_agent_dir()` and `in_agent_dir_skills()` in
  `src/surface/names.rs`.
- `at()`, `in_its_project()` and `is_home_config_file()` in `src/surface.rs`,
  which ask for the list.
- `holds_skills()` in `src/surface/pattern.rs` and `or_agent_dir()` in
  `src/surface/risk.rs`, for a name D2 cannot read.
- `only_a_known_agents_folder_holds_hooks_and_skills()` in
  `src/surface/tests.rs`.
- `tests/fixtures/decisions/d2-skill-dir.json` and
  `tests/fixtures/decisions/hooks-segment.json`, which `tests/decisions.rs`
  replays.
