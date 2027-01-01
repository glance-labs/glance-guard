# A manifest vouches only for what is committed

D5 takes a manifest as proof that the project chose a package
([ADR-0011](0011-d5-gates-and-shadow-rollout.md)). An agent edits manifests as
ordinary work. So a package that D5 stops when a command names it went through once
the agent had written it into `package.json`.

We decided that a manifest vouches only for what the last commit has. At an install,
the guard compares the manifests with their versions in `HEAD`. A dependency that is
only in the working copy goes through D5's gates as if the command named it. One
reason names them, up to ten. Everything that is committed passes, so a new session on an
existing project asks about nothing.

## What counts

- **Which installs:** `npm`, `pnpm`, `yarn` and `bun` read the nearest `package.json` and
  the ones of its workspace. `pip` and `uv pip` read the files that `-r` names and those
  they include, and otherwise the nearest `pyproject.toml` with the extras that the
  command names. `npm ci` checks nothing more, because it fails when the lockfile lacks
  a dependency, and neither does `npm i -g`. For a named package, D5 looks in all of
  these manifests.
- **Which directories:** where the call starts, and where a `cd` or a flag such as
  `--prefix` goes.
- **A package that is installed passes:** it is in `node_modules`, or in a virtual
  environment that is active or named `.venv` or `venv`. So D5 asks until the install has
  run, and not at each one after it. A declined install still asks the next time.
- **A package the owner named passes,** as it does in a command.
- **A package of the workspace or from a local path** is not checked, because no registry
  has it. One from a URL or a repository asks.
- **The command writes the manifest and installs from it,** as in `echo x >>
  requirements.txt && pip install -r requirements.txt`: D5 asks, because it runs first.

Where `git` cannot tell, the manifests vouch for all they have, as before: no repository,
no commit yet, no `git`, no answer in time, or one that is too large.

## Starting `git`

The guard starts no `git` for the remotes
([ADR-0031](0031-the-guard-reads-a-repositorys-remotes-from-its-config-file.md)), because
a false answer there lets data out to another host. Reading a commit without it needs a
reader of packed objects. Here a false answer costs one missed check in a detector that
only records by default. So the guard does start it, as `git cat-file --batch`:

- Not `git diff` or `git status`: the repository's config can have these run a program.
- Without the `GIT_` variables, which can name another repository.
- With fetching turned off, because a partial clone would fetch what it lacks.

`PATH` still chooses which `git` runs.

## Considered and rejected

- **Save what each manifest had before the agent's first write:** it asked at every later
  install of the session, counted what a `git pull` brought as new, and needed a reader
  that follows a shell command from one directory to the next.
- **Read the lockfiles for what is installed:** each manager has its own format.
- **Ask at the edit of a manifest:** most edits are not about dependencies, and none of
  them runs code. The install does.

## Consequences

- A package passes once it is committed, also when the agent commits it.
- A dependency moved to a file that is not committed yet counts as gained.
- `git` cannot tell who added a package. One that the owner added asks too, until it is
  installed or committed.
- npm skips an optional dependency that is not for this system, so that one asks until it is
  committed. So does a Python package whose marker leaves this system out.
- Without a virtual environment D5 cannot see that a Python package is installed, and
  with Yarn's Plug'n'Play there is no `node_modules`. Such a package asks until it is
  committed.
- D5 ignores the order of the directory changes and the writes in a command. So
  `cd ui && npm install` also asks about what the first directory's manifest gained, and
  `npm install && echo '{}' > package.json` asks too.
- Known gaps. D5 does not notice:
  - a program that changes a manifest without naming it, as `npm pkg set` does
  - a change in a lockfile alone, or in the manifests of other managers, such as
    `Cargo.toml`
  - a project that `pip install ./app` names by its path
  - a requirements file named by a substitution, as in `-r "$(ls req*.txt)"`
  - what is past the [limits](../SPEC.md#limits) on directories and manifests, or in a
    workspace whose root is more than six directories up
  - an install command that D5 does not know, such as `uv sync` or `poetry install`
  - an extra that a flag or another extra names, as in `uv pip install --extra dev`

## Evidence

- `uncommitted()` in `src/project/manifests/uncommitted.rs`, and `committed()` in
  `src/project/git.rs`.
- `src/detectors/d5/additions.rs`.
- The tests in `src/detectors/d5/tests/uncommitted.rs`.
