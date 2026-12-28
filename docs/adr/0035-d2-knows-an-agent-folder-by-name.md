# D2 knows an agent folder by name

An agent keeps its config in a dot folder of its own, such as `.claude`,
`.codex` or `.agents`. Three of the things D2 guards there have no name of
their own to go by: a `skills/` directory, the files under `hooks/`, and a
`hooks.json`
([ADR-0017](0017-a-skill-directory-is-a-control-surface.md),
[ADR-0027](0027-d2-tiers-agent-files-by-what-they-can-do.md)). The same names
anywhere else are a project's own files. So D2 has to tell an agent folder from
every other one.

We decided that D2 keeps a list of the folders agents read their config from,
and matches a folder's name against it, whatever its case. A dot folder that is
not on the list gets no verdict from these rules, in a project and in home.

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
- The list ships with the guard. A new agent is covered from the release that
  names its folder.
- A dot name that D2 cannot read as a plain name counts as an agent folder,
  because it may be any of them
  ([ADR-0005](0005-d2-reads-shell-commands-over-inclusively.md)): one with a
  glob, a quote, a part only the shell knows, or any other character that is
  not an ASCII letter, a digit, `.`, `-` or `_`.
- A listed name with a trailing dot counts as the name, because Windows opens
  the same folder for both.
- A file that D2 knows by its own name is a surface in any folder: `SKILL.md`,
  `CLAUDE.md`, `AGENTS.md` and `.mcp.json`. So is a `skills/` directory at a
  project's root. In home, the list decides how strict D2 is with such a file.
  Directly in an agent folder it is agent config in the home folder, a deny
  from any directory
  ([ADR-0014](0014-outside-the-cwd-a-verdict-softens-to-an-ask.md)). Directly
  in any other folder it gets the verdict of its name, which is an ask outside
  the working directory.
- `.git` and `.husky` are not on the list. Their hooks are git's
  ([ADR-0013](0013-a-git-hook-write-asks.md)).

## Evidence

- `AGENT_FOLDERS`, `is_agent_folder()` and `in_agent_folder_skills()` in
  `src/surface/names.rs`.
- `at()`, `in_its_project()` and `is_home_config_file()` in `src/surface.rs`,
  which ask for the list.
- `holds_skills()` in `src/surface/pattern.rs` and `in_agent_hooks()` in
  `src/surface/risk.rs`, for a path D2 cannot resolve.
- `only_an_agent_folder_holds_hooks_and_skills()` in `src/surface/tests.rs`,
  for folders on the list and off it.
- `tests/fixtures/decisions/d2-skill-dir.json` and
  `tests/fixtures/decisions/hooks-segment.json`, which `tests/decisions.rs`
  replays. Every agent folder in them is on the list.
