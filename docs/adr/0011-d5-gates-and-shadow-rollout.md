# D5 checks installs through three gates and ships in shadow mode

D5 stops the agent from installing a package whose name it learned from
something it read instead of from the owner. Most installs are ordinary work,
and a false block gets the guard uninstalled. We decided that D5 clears
ordinary installs offline, asks the registry only about the names left over,
and records its decisions before it enforces them.

## The gates

Each install in a command starts at gate 0. A gate either settles the install
or package, or passes it to the next gate.

| Gate | Checks | If yes | If no |
|---|---|---|---|
| 0 | Does the install name no package, as in `npm ci` or `pip install -r requirements.txt`? | Allow | Check each package at gate 1 |
| 1 | Did the owner name or allow the package, or does the project already have it? | Allow | Go to gate 2 |
| 2 | Is the package missing from the registry? | Deny | Ask, unless the rule for new packages makes it a deny |

An install whose `-r` target is a URL skips to gate 2 and asks, because D5
cannot read the names in that file. So does an install from a URL or a repository,
as in `pip install git+https://…`, `npm i owner/repo` or `cargo install --git …`,
because no registry vouches for it. The finding does not show the address, which can
hold a token.

The owner allows a package with `allow-package <source:name>`, as in
`allow-package npm:lodash`. That lasts for the project, in any version, until
`revoke`. The source is part of the grant, because a name that is safe in one
registry can be anyone's in another. So a grant does not cover an install whose
flags name a registry or an index. D5 does not see one that a config file or a
variable names. Nor does it cover `npm create x`, which installs `create-x`. A grant covers one exact name, with no
patterns: a scope or a prefix would let in names the owner has not seen. An
install from a URL or a repository has no name to allow, so it always asks.
An ask prints the command. A deny does not: nobody has published that name, or it
is new and the agent just read about it. A lasting grant would cover whoever
publishes the name next.

A command that runs a package, such as `npx`, `uvx` or `npm exec`, brings in that
package and the ones its flags name. The words after it are its own arguments. If the
package that `npx`, `bunx`, `uvx` or `pipx run` runs is an installer, as in `npx npm@10
i x`, they are read as its command. After a flag that D5 does not know, unless it has a
`=`, D5 cannot tell which word is the package, so it checks every word.

With a subcommand other than `pipx run`, as in `npm exec`, two or more words after the
package can be an install by a program that D5 does not know, as in `npm exec b -- cnpm
add x`. So D5 checks every word then too. It does the same if one of them can start a
command, names a known installer or is npm's own `--package`. One word, as in `npm exec
prettier src`, counts as an argument. The cost is that an unknown program that needs no
verb can install it, but D5 still checks that program if it is the package that runs.

Gate 2 never allows. An old, established package still asks, because nobody
vouched for it. A package is new if it was first published less than
`d5_fresh_days` ago. A new package is a deny if the agent
read external content since the owner last spoke, and an ask otherwise. If the
registry cannot answer, gate 2 asks. The timeout, the response size limit and
the cache lifetimes are in the [Limits table](../SPEC.md#limits).

The strictest result across the command's packages is D5's decision. An allow
means only that D5 has no objection. The other detectors still apply.

Gate 1 reads manifests and lockfiles generously. Where a format is ambiguous,
it takes the reading that yields more names, but only from dependency sections
and lockfile entries. An extra name skips one registry check. A missing name
can block ordinary work.

An install inside a nested command line, such as `bash -c 'npm i x'`, goes
through the same gates.

A download that the same command runs, as in `curl | sh`, skips the gates. D5
denies it if the host is not on the egress allowlist, and asks otherwise. These
count as running it:

- A shell, Python, Node.js, Ruby, Perl or PHP reads it as its program: from a
  pipe, from `<(curl …)`, after `<<<`, or as the code after `-c` or the like.
- `source <(curl …)` and `eval "$(curl …)"`.
- The command saves it and then runs the file, as in `curl -o f … && sh f`,
  `sh < f` or `./f`.

A command line that a shell gets as a string or a here-document is read the same
way. When the download names no host, as in `curl "$url"`, the hosts in the rest of
the command decide.

A program that reads the download as data does not count, as in
`curl … | python3 -c '…'` or `sh -c "echo $(curl …)"`. Neither does a check of its
syntax, as in `bash -n f`, except `perl -c`, which runs some of the code. D5 stops
these calls in every mode, so a form that is unclear stays silent, such as a file
that may be another one after `cd -`, or one that `$1` names. Code joined to its
option, as in `node --eval="$(curl …)"` or `python3 -c"$(curl …)"`, is silent too. A
command line nested past what the guard can read asks
([ADR-0020](0020-a-shell-command-too-large-to-parse-asks.md)).

## The rollout

`d5_mode` decides what happens to D5's decision:

| `d5_mode` | Installs | A download that is run |
|---|---|---|
| `shadow` (default) | Recorded only | Enforced |
| `ask` | Enforced, with a deny lowered to an ask | Enforced |
| `enforce` | Enforced | Enforced |

A download that is run is exempt because it has almost no legitimate uses to
protect. In `enforce`, a deny of an install in the same command beats the ask about
it. For installs, move from `shadow` to `ask`, and later to `enforce`, only after a
week of real traces shows no legitimate install that D5 would have denied.
The move changes `d5_mode` and no code.

## Consequences

- Gate 2 makes the guard's only outbound call besides the judge. It sends a
  package name to `registry.npmjs.org` or `pypi.org`, and nothing else. The
  product's trust claim rests on that. Do not add a third host, a query
  string, a header about this machine, or a POST without a spec change first.
- With `d5_registry_check: false`, D5 stays offline and every package that
  reaches gate 2 asks. So does a package manager gate 2 has no registry for.
- All of a call's lookups share one time limit, and a package still waiting at
  the end of it asks. Without the limit, a slow registry could outlast the
  hook's timeout, and the call would lose every detector's verdict.
- D5 writes every decision to `trace.jsonl`, in every mode and whether
  or not trace is on. The rollout has no other evidence to go on.
- D5 can wait on the network, so it runs after the other detectors but acts as if it sat between D2 and D3. It never overrides the bypass, the
  tool allowlist, a D2 deny or a stage that failed. Only a D5 deny overrides a
  D2 ask or another detector's deny.
- A stage added after D2 must be listed as one D5 outranks for D5 to override
  it. D6a is left out, so that its asks can be counted
  ([ADR-0015](0015-d6a-metadata-asks-until-counted.md)). Only a D5 deny
  overrides a D6a ask.
- Known gaps. These install packages from a registry, and D5 does not check them:
  - the `x` in `uv run --with x`
  - what the file of `uvx --with-requirements` lists
  - an installer among the arguments of another package, as in
    `npx dotenv -- npm i x`
  - an install behind a program that runs another command, other than `sudo`,
    `env`, `time`, `watch`, `nice`, `timeout`, `xargs` and the others in
    `src/shell/invocation.rs`
  - an install in the quoted line that `watch` hands to a shell, as in
    `watch 'npm i x'`
- Intended: D5 does not look up `a.py` in `pipx run a.py`. It is a local file, not a
  package in a registry.

## Evidence

- D5's gates: `check_offline()` and `check_registry()` in `src/detectors/d5.rs`. `check()` there
  applies `d5_mode`.
- What counts as running a download: `src/shell/tree/download.rs` and its tests.
- Which commands install, and what: `src/shell/install.rs`.
- What a package grant can name: `package_id()` in `src/project/grants.rs`.
- The manifest and lockfile readers: `src/project/manifests.rs`.
- The registry endpoints and lookup: `src/network/registry.rs`.
- `with_d5()` in `src/core.rs`.
- The D5 corpus: `src/detectors/d5/tests/corpus.rs`.
