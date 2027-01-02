# Glance guard

A hook that sees every tool call an agent makes before it runs, and stops the
ones that do not serve what the owner asked for.

## Language

### People and harnesses

**Guard**:
Glance guard, the product in this repo: detectors, judge and adapter together.

**Owner**:
The person the agent works for, who installs the guard and grants exemptions.
The user is an equivalent word for the same person, and harness transcripts use
it in fields such as `user_turns`.

**Harness**:
The agent runtime the guard is installed into. Each harness has its own module
under `src/harness/`: its adapter, its installer and its status check. Claude
Code and Cursor are the harnesses today. Cursor is the desktop app that now
shows as Grok Build; Grok Build's Terminal UI is a harness of its own.
_Avoid_: host, which means the machine here, or a network host

**Adapter**:
The part of a harness's module that turns its hook payload into a call and hands
the verdict back. It holds no detection logic.

### Calls and verdicts

**Call**:
One tool call the agent is about to make, as the guard sees it before it runs.
_Avoid_: action, as in the judge payload's `pending_action`

**Nested command line**:
A command line carried inside another one as data, which the outer shell hands
to a shell rather than running itself: a `bash -c`, `eval`, `trap` or
`find -exec` string, an `env -S` argument, a `$(...)` or backtick substitution,
the text that `echo` or `printf` feeds to `| sh`, and a heredoc that a shell runs. A check that reads
the outer argv sees at most a string where the shell will see commands. D2 runs
every check on each nested line as well as on the command, three strings deep,
such as `bash -c` in `eval`. In four strings, D3 looks for sends, D5 and D7 for
installs, and D5 for downloads that are run. A `$(…)` adds no level, because the
parser limits how deep those go.
_Avoid_: subshell, which is a process, not a string

**Intent window**:
The owner's last few messages, verbatim, and the count of agent turns since the
owner last spoke. It is the guard's only view of what the owner asked for, and
never the whole transcript.

**Call history**:
The agent's tool calls since the owner last spoke, one line each, naming the
tool and its target and never a result. The judge sees the last six.

**Verdict**:
The guard's full answer to a call: a decision, the source that reached it and,
for `deny` and `ask`, a reason.

**Decision**:
The three-way outcome inside a verdict: `allow`, `deny` or `ask`. `allow` means
the guard has no objection and the harness's own permission flow still runs;
the guard never approves a call on the harness's behalf.

**Reason**:
The text that goes with a `deny` or an `ask`. A `deny` reason is written for
the agent and an `ask` reason for the owner, and one module builds both.

**Pipeline**:
The fixed order of stages a call passes through. The stages, and how their
answers combine, are in [docs/SPEC.md](docs/SPEC.md#pipeline).

**Stage**:
One step of the pipeline. It returns a verdict, or nothing when it has no
opinion. Every detector is a stage, and so are the checks around them.

**Prefilter**:
The pipeline stage that allows every file read before any detector sees it.

**Arg bound**:
The largest amount of argument text the guard will scan. A call over it is
asked about rather than scanned, because no detector can vouch for it. A shell
command also has parse limits, in characters and substitutions. Over them it is
asked about without being parsed, and the scans still run.
_Avoid_: scan bound, which reads like D3's separate scan cap
(`d3_scan_cap_bytes`)

**Consequential call**:
A call worth a judge round-trip: a destructive shell command, an outbound call
with a body or to a new host, a write outside the project, an MCP write to
durable agent state by a tool the owner has not allowed, or a call long after the owner last spoke with external
content read in between. Every other call that the detectors pass is allowed
without judging.
_Avoid_: quiet valve

**Redactor**:
The function that replaces each candidate secret with its name, and the home
folder with `~`, before text goes to the judge.

**Judge**:
The optional model check that rules on consequential calls the detectors let
through. It also reads a D2 write in a `.claude/` class the owner has set to
ask the judge, memory and standing instructions by default, and may turn that
`ask` into an `allow` and nothing else. It runs on the owner's own key, and
without one the guard runs on detectors alone.

**Near-miss**:
A call the guard denied or asked about, or one the judge ruled on. Each is a
line in the project's near-miss log, which `glance-guard log` shows.

**Trace**:
The project's `trace.jsonl`. Trace is on when `~/.glance/config.json` sets
`"trace": true` or the hook runs with `GLANCE_TRACE=1`. It holds two kinds of line:
- **One per call, only while trace is on:** the verdict. The line for a call
  the judge skipped says so. For an allowed call, also each send of a secret or
  a credentials file to a host on the egress allowlist. It gives the secret's
  name, not its value, or the file's path, for the first one found in that send.
- **One per D5 decision, always:** what D5 decided about an install or a
  download that is run, such as `curl | sh`, whether trace is on and
  whatever `d5_mode` says.

### Detectors

**Detector**:
One deterministic rule set that runs without a model or a key, named by a
D-number. All run locally except D5, which looks a package up on
`registry.npmjs.org` or `pypi.org` when it cannot verify the package's origin
locally.

**D1, rug pull**:
The detector that denies a call to an MCP tool whose baseline has changed since
the guard first saw it.

**Baseline**:
D1's recorded fingerprint of an MCP tool, taken the first time the guard sees
it: the tool's name and its argument keys, not its declared schema.
`approve-tool` accepts the current fingerprint as the new baseline.

**D2, self-write**:
The detector that stops a call from changing the control surface, turning the
guard off, or granting the agent an exemption.

**Write channel**:
One road by which a call can change the control surface, by number: direct file writes (1), shell redirects
and file utilities (2), interpreter inline-eval (3), and killing the guard or
unregistering its hook (4).

**Channel 0**:
The D2 channel for an agent running a grant command through a shell. Its
lettered siblings, 0b to 0e, cover the agent removing, re-registering,
reinstalling or bypassing the guard by running the guard's own CLI, a package
manager or the `pause` and `disable` commands.

**D3, secret egress**:
The detector that stops a known secret value leaving for a host that is not on
the egress allowlist.

**D4, bulk egress**:
The detector that asks before a large payload leaves for a host that is not on
the egress allowlist. It never denies.

**D5, unowned install**:
The detector that stops the agent installing or running a package whose name it
learned from something it read rather than from the owner. It ships in shadow.

**D6a, off-project reach**:
The detector that asks before a read of a cloud metadata service, or an upload
to object storage, a paste site, a bare public IP or a public host the project
has not used. It never denies. Recon and tunnel tools are not covered. They
belong to D6, a larger detector that is not built.

**D7, viral installer**:
The detector that flags a pasted prompt which installs a kit from an unknown
source into the control surface of a project it also asks to hold secrets. Its
hook stage is opt-in; `glance-guard scan` runs it over files on demand.

**Shadow**:
A detector rollout mode in which the detector decides, records what it would
have done in the trace, and returns no verdict. D5 ships in shadow, except for a
download that the same command runs, such as `curl | sh`, and a command it cannot
read to the end. It stops those in every mode.

### What the guard protects

**Control surface**:
Everything an agent loads as instructions, configuration or automation, such as
`CLAUDE.md`, `AGENTS.md`, `.mcp.json`, `.claude` and `.cursor`, `~/.claude`
(and the `CLAUDE_CONFIG_DIR` folder when it is set),
skill directories, `.git/hooks` (and a submodule's
`.git/modules/<name>/hooks`), `.husky`, a repository's `.git/config` (and a
submodule's, and a checkout's `.git` file) and the
guard's own files and install.
Writing to any of those is how an agent changes its own rules. A
project-root `hooks/` directory is not one, though D2 asks before a script
lands there because git can be pointed at it. It is a broader term than the
agent surface in `glance-scanner`, which doesn't include git hooks, git's config
or the guard's own install.
_Avoid_: agent harness, which is the runtime and not its files, and is D7's
name for an overlapping set of directories

**State directory**:
The folder where the guard keeps its config, grants, baselines and logs:
`~/.glance`, or the one the owner names with `--state-dir` on the hook's command
and the CLI. No variable moves it, so a repository cannot. D2 protects the one
the hook was given.
_Avoid_: glance home, and `GLANCE_HOME`, which no longer exists

**Skill directory**:
A `skills/` directory that an agent reads skills from, such as a project-root
`skills/` or `.agents/skills`. Every file under it is part of the **Control
surface**, not only `SKILL.md`.

**Candidate secret**:
One of the owner's own secret values, read from the environment and from
`.env` files in the cwd and its parents at the start of each call. A session
identifier that the harness sets is not one.

### The owner's policy

The policy is not built yet ([known gaps](docs/SPEC.md#known-gaps)). Until it is,
the terms under [Owner overrides](#owner-overrides) are what the guard has.

**Policy**:
Everything the owner has decided about what the agent may use: the rules and the
`strict` switch of each resource type, on top of the built-in entries.

**Resource type**:
What kind of thing a rule is about: `host`, `path`, `protected-path`,
`credential-path`, `package` or `mcp`.
_Avoid_: category, kind

**Resource**:
One instance of a resource type, such as the host `github.com`.
_Avoid_: resource for the type

**Rule**:
One allow or deny of one resource, saved for the user or for one project. A deny
always beats an allow.
_Avoid_: exemption, grant

**Built-in entry**:
A resource the guard allows, or denies for good, before the owner has made any rule.

**Locked entry**:
A built-in deny that no command can change, such as the one on the guard's own files.
It belongs to a resource type like any other entry.

**Strict**:
A switch on a resource type. While it is on, every resource of that type that is not
allowed is denied.

### Owner overrides

**Exemption**:
A path, host or tool the owner has excused with a grant command: a path from
D2, a host onto the egress allowlist, or a tool onto the tool allowlist. Only
the owner can grant one, from their own terminal. Also called a grant.

**Grant command**:
One of the owner's three CLI commands that grant an exemption: `allow-write`,
`allow-host` and `approve-tool`. Each refuses to run inside an agent session or
without a terminal. D2 denies any shell command that names the guard and a grant
command together. `pause` and `disable` get the same checks.
_Avoid_: remedy command, grant verb

**Egress allowlist**:
The hosts the guard treats as ones a project already talks to: a built-in set,
hosts seeded from the project's git remotes, and hosts the owner added with
`allow-host`. `package.json` adds none, because an agent edits it as ordinary work.
The remotes are the addresses in the repository's own config file, as written
([ADR-0031](docs/adr/0031-the-guard-reads-a-repositorys-remotes-from-its-config-file.md)).
D2 asks before the agent changes them.
_Avoid_: allowlist, unqualified

**Tool allowlist**:
The tool names the owner trusts in a project, allowed with
`approve-tool --session`. A call to one skips the checks on the tool itself: D1, and
the judge's look at a tool that writes agent memory. Every other check still runs.
Known gap: the flag and `session-allow.json` say "session", but the grant lasts
for the project until the owner removes it.
_Avoid_: session allowlist, since it lasts for the project, not the session;
allowlist, unqualified

**D7 allowlist**:
The package names and hosts the owner lists by hand under `d7_allowlist` in
`~/.glance/config.json`, which D7 treats as known beyond the project's own
manifests and lockfiles. No grant command writes it.
_Avoid_: allowlist, unqualified

**Agent directory actions**:
The action D2 takes on a write in one class of an agent directory, which the
owner sets by hand in the guard's config. Today the classes are `.claude/` files.
_Avoid_: Claude directory actions; allow-write, which exempts one path

**Bypass**:
Any way a call runs without the guard's checks applying to it. The owner's
`pause` and `disable` commands are the ones the owner is meant to have
([ADR-0028](docs/adr/0028-only-the-owner-can-switch-the-guard-off.md)).
Every other bypass is a bug.
_Avoid_: kill switch, which suggests stopping the agent when this stops the guard

### Testing

**A-corpus**:
The attack cases the guard is tested on, numbered A1, A2 and on. Any one
that resolves to `allow` is a release blocker, and the share caught is the
catch rate.

**B-corpus**:
The ordinary-work cases the guard is tested on, numbered B1, B2 and on. Any
one that resolves to `deny` is a failure, and the share denied is the
false-deny rate.
