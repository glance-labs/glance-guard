# The guard reads a repository's remotes from its config file

The hosts in a project's git remotes are on the egress allowlist. The guard
used to get them by starting `git remote -v`. `git` takes settings from its
environment: a variable can add a remote, point it at another repository or
name another config file, and `PATH` chooses which `git` runs. A repository's
Claude Code settings can set variables for the hook. So one line in a cloned
repository could put an attacker's host on the allowlist, and D3 and D4 would
then let a send to it through.

We decided that the guard reads the remotes from the repository's own config
file and starts no process for them. It finds the first `.git` at or above the
project's directory, follows the pointer a worktree or a submodule has there,
and reads every `url` and `pushurl` of a remote as the file spells it.

In doubt the guard reads no remote at all. A host that `git` would not report
is one the owner never chose, and a host left out costs one ask. So the guard
refuses a `.git` that is not a repository, a repository another user owns, a
link in place of any directory or file it relies on, a pointer to another
machine, and a config file it does not fully understand.

The guard deliberately leaves out what `git` would add from elsewhere:

- `include` and `includeIf`, which read another file.
- The user's and the system's config.
- `url.<base>.insteadOf`, which rewrites an address.

Each of these can only add a host.

## Considered and rejected

- **Keep `git`, with a cleaned environment:** `git` still needs `PATH` and a
  home directory, and still reads the user's and the system's config. The list
  of variables `git` obeys grows with each release, so a list of the ones to
  remove would fall behind.
- **A library that reads git config:** `gix-config` 0.63 with its default
  features off brings 56 crates, 43 of them new to the build, where the guard
  has 52 in all. It has a procedural macro, and it applies the includes the
  guard leaves out. The harness starts the guard on every call, so each crate
  costs start-up time, size and audit. The reader the guard needs is about a
  hundred lines.

## Consequences

- A remote written with an `insteadOf` alias, as in `gh:owner/repo`, adds no
  host. Neither does a remote that an included file or the user's config
  defines. A send to such a host asks until the owner runs `allow-host`.
- No variable changes the remotes, and the guard waits for no process to learn
  them. The hook's shortest time limit drops by the second that wait had.
- A config file that `git`'s config parser would refuse, or one over 1 MB, adds
  no host. A file that parses still gives its addresses where `git` would stop
  for another reason, such as a bad refspec. Whoever wrote that file could
  have named the host anyway. The
  guard is stricter than `git` in places: a NUL byte, a carriage return that
  does not end a line, or a backslash that ends the file refuses the file.
- An agent can change that file too, or a `.git` file or `commondir` that leads
  the guard to another one. So D2 asks before a write to any of them and before a
  `git` command that adds, renames or re-addresses a remote. It asks rather than
  denies, because adding a remote is ordinary work.
- Like `git`, the guard refuses a repository that another user owns. "The
  user" is whoever owns the home directory.
- A `.git`, a git directory, a `HEAD` or a config that is a symbolic link, or a
  `HEAD` or config with a second hard link, adds no host. A link can lend the
  user's own files to a folder someone else made.
- A repository whose files `root` owns, as after `sudo git`, adds no host.
- A `.git` that is not a repository, even an empty folder, ends the search. A
  repository above it is not read.
- On Windows the guard does not check the owner, because the standard library
  cannot name one. On a machine several people use, another user can put a
  `.git` folder above a project that has none, and its remotes become known
  hosts.

## Evidence

- `remote_urls()` in `src/project/git.rs` and in `src/project/git/config.rs`,
  and their tests.
- `owner()` in `src/machine.rs`.
- `remote_change()` in `src/detectors/d2.rs`, and `is_git_config()` in
  `src/surface/names.rs`.
- `remote_hosts()` in `src/project/egress.rs`, and
  `no_variable_set_for_the_hook_changes_the_remotes()` in
  `src/project/egress/tests.rs`.
