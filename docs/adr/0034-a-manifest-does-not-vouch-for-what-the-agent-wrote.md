# A manifest does not vouch for what the agent wrote into it

D5 takes a manifest as proof that the project chose a package
([ADR-0011](0011-d5-gates-and-shadow-rollout.md)). An agent edits manifests as
ordinary work. So a package that D5 stops when a command names it went through once
the agent had written it into `package.json`.

We decided that a manifest vouches only for what it had before the agent first wrote
it in the session. Just before that write, the guard saves the names in the manifest.
A dependency that the manifest declares later, and that the project did not have, is
**gained**. It goes through D5's gates as if the command named it, at every install
that reads the manifest. So `npm i a` also checks what `package.json` gained.

## What counts

- **Which manifests are saved:** `package.json`, `pyproject.toml`, `Pipfile`,
  `go.mod`, `Cargo.toml`, `Gemfile` and requirements files. For all of them a gained
  name no longer passes gate 1. Only npm's manifest, `pyproject.toml` and
  requirements files are also read at an install that names no package, because D5
  knows no such install for the others.
- **When:** at an edit of the file, or at a shell command that can write it. A
  command that only reads it, such as `cat` or `git diff`, saves nothing, because
  the owner can still change the file afterwards. The guard cannot tell what an MCP
  tool or a program it does not know does with a path, so a call that gives one a
  manifest saves it.
- **Which installs read it:** `npm install` reads the nearest `package.json`, and those
  of the whole workspace if that one is part of one, within the limits below. pip reads
  the files that `-r` names, and the dependencies and the named extras of a local
  project that the command or such a file names, as in `pip install -e '.[dev]'`. `npm i
  -g` reads none. `npm ci` checks nothing more, because it fails when the lockfile lacks
  a dependency.

These do not count as gained:

- A name that a lockfile has, or a manifest the agent did not write. A package
  manager has installed it, or the project chose it. `Pipfile.lock` is not read.
- A dependency from the workspace or a local path, because no registry has it. The
  name of another part of the project is one of these.

A dependency from a URL or a repository asks, as it does in a command. If the command
that installs also changes the manifest first, as in
`echo x >> requirements.txt && pip install -r requirements.txt`, D5 asks. It reads
the file before the command runs. Here it has to be plain that the command writes the
manifest: asking after every program that is given one would stop ordinary checks.

## Considered and rejected

- **Compare with the last commit:** it needs `git`, which a cloned repository's
  settings can point elsewhere
  ([ADR-0031](0031-the-guard-reads-a-repositorys-remotes-from-its-config-file.md)),
  and an agent that commits first would pass.
- **Ask at every edit of a manifest:** most edits are not about dependencies, and
  none of them runs code. The install does.
- **Save every manifest when the session starts:** the guard would read the whole
  project for sessions that never install anything, and would not know a project the
  agent enters later.

## Consequences

- What the owner or a `git pull` adds after the agent's first write counts as gained
  too. It asks unless a lockfile has it or the owner named it.
- pip has no lockfile. So a gained package in a requirements file asks at every
  install in that session, unless the owner named it in the recent conversation. So does a
  gained dependency from a URL or a repository, because D5 does not look for one in a
  lockfile.
- An edit with no other effect now writes a file in the guard's state, one for each
  session. It holds each manifest's path and names. A URL or a repository in one is
  kept only as a hash, because it can hold a token.
- D5 follows a limited number of directories and manifests in one command, and the files
  it reads have a size limit ([Limits table](../SPEC.md#limits)). Past them a package is
  missed. The reading also has a time limit, and past it D5 asks. A hook that runs too
  long gives no verdict at all, and that would be worse.
- Known gaps. D5 does not notice:
  - a name the agent writes into a lockfile
  - a write that does not name the manifest, as when a script builds the file's name,
    a patch has it, `find` or a glob matches it, `npm pkg set -w ui` picks the member, or
    a shell variable holds the path or the directory
  - an install in a directory, or of a path, that a variable or a substitution names
  - an install in a later session, since each one trusts the manifests it finds
  - a requirements file under another name, as in `pip install -r deps.txt`, and
    `setup.py` or `setup.cfg`
  - an npm `overrides` or yarn `resolutions` entry, and the manifest of a local package
    that a `package.json` names with `file:`
  - pip's `--group`, and an extra that another extra or a flag such as
    `uv pip install --all-extras` names
  - a workspace member that a pattern with braces, brackets or `?` names, as in
    `packages/{a,b}`, or a list on one line in `pnpm-workspace.yaml`
  - a write by a program that is given the manifest, if the same command then
    installs, as in `node bump.js package.json && npm install`. The next command that
    installs is checked.
  - `uv sync`, `poetry install`, `cargo build`, `uvx --from .` and the like, which are no
    installs to D5

## Evidence

- The history and what a manifest gained: `src/project/history.rs`.
- What a manifest declares: `src/project/dependencies.rs`.
- Which manifests a command writes, and which an install reads:
  `src/detectors/d5/manifests.rs`. Where and when each part of a command runs:
  `src/detectors/d5/manifests/walk.rs`.
- The gates: `check_offline()` and `check_gained()` in `src/detectors/d5.rs`.
- Its tests, with one for each gap: `src/detectors/d5/tests/gained.rs`. The time limits
  are T13 to T26 in `tests/timings.rs`.
