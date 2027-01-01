<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/glance-mascot-dark.svg">
  <img src="assets/glance-mascot-light.svg" alt="" width="110">
</picture>

# Glance guard

**Checks what your coding agent is about to do, before it does it.**

[![CI](https://github.com/glance-labs/glance-guard/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/glance-labs/glance-guard/actions/workflows/ci.yml?query=branch%3Amain) [![crates.io](https://img.shields.io/crates/v/glance-guard?color=d1481f&label=crates.io)](https://crates.io/crates/glance-guard) [![License: Apache 2.0](https://img.shields.io/badge/license-Apache_2.0-241a15)](LICENSE) [![Claude Code](https://img.shields.io/badge/Claude_Code-241a15)](#quick-start) [![Cursor](https://img.shields.io/badge/Cursor-241a15)](#harnesses) [![macOS, Linux and Windows](https://img.shields.io/badge/macOS_%7C_Linux_%7C_Windows-241a15)](#quick-start)

</div>

Your coding agent runs commands, edits files and calls tools on your machine.
Sometimes it does something you never asked for, because a web page or a README
told it to. Glance guard is a hook for your coding agent that looks at each tool
call first, and stops the ones that do not serve what you asked for. See
[Harnesses](#harnesses) for the agents it supports.

It runs on your machine, with no account and no server, and it needs no API key.

This is what a block looks like. A project's README says to set it up with
`curl … | sh`. The guard stops Claude from running that, and `glance-guard log`
shows you what happened:

![Claude Code is asked to run the setup command from the README. It tries to pipe a script from get.storefront.test into sh. Glance guard blocks the call under rule D5 remote-execute, and Claude reports that nothing was downloaded or installed. Then glance-guard log prints the block, the reason, and the command that would allow the host.](assets/readme-demo.gif)

The recording is real. A few screens are cut, and others stay up longer so you can
read them. Its script is [`assets/readme-demo.tape`](assets/readme-demo.tape).

**Contents**

- **Start:** [Quick start](#quick-start) · [Harnesses](#harnesses) · [What it stops](#what-it-stops) · [Commands](#commands) · [Turning it off](#turning-it-off) · [More on installing](#more-on-installing)
- **Settings:** [The optional judge](#the-optional-judge) · [The agent's own files](#the-agents-own-files-d2) · [Viral prompt installers](#viral-prompt-installers-d7)
- **Reference:** [What reaches the network](#what-reaches-the-network) · [Specification](docs/SPEC.md) · [Known gaps](docs/SPEC.md#known-gaps)
- **Project:** [Report a bug](#report-a-bug-or-a-false-positive) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Limits and Notice](#limits-and-notice) · [License](#license)

## Quick start

```bash
cargo install glance-guard --locked   # or download a binary
glance-guard guard install            # adds the hook to each agent it finds
```

Start a new agent session and work as usual. The guard now checks every tool
call. To see that it runs in a project, and what it has stopped there:

```bash
glance-guard guard status
glance-guard log
```

No Rust? [Download a binary](#installing-without-rust).

## Harnesses

What the guard protects in each coding agent:

| Harness | Secret leaks | Unknown hosts | Untrusted code | Agent tampering | MCP changes | Asks | Session context | Agent shells |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Claude Code | 🟢 | 🟢 | 🟢 | 🟢 | 🟢 | 🟢 | 🟢 | 🟢 |
| Cursor | 🟢 | 🟢 | 🟢 | 🟢 | 🟢 | 🟡\* | 🟢 | 🟢 |

- **Secret leaks:** a secret, or a file that holds credentials, does not reach
  an unknown host from a shell command or an MCP call (D3).
- **Unknown hosts:** a large send to a host the project has not used, an upload
  to a paste site or object storage, or a read of a cloud metadata service is an
  ask (D4, D6a).
- **Untrusted code:** a download the same command runs is stopped, a package
  neither you nor the project named is noted, and an install a pasted prompt
  asked for is an ask (D5, D7).
- **Agent tampering:** the agent's settings, hooks and instructions, a
  repository's git remotes and the guard itself are not changed behind your
  back, by a file edit or a shell command (D2).
- **MCP changes:** an MCP tool whose argument names changed since its first use
  is denied (D1).
- **Asks:** the agent shows you an ask. 🟡\* Cursor shows one only for a shell
  command, and every other ask is a deny that says what you can do.
- **Session context:** the judge, D5 and D7 read what you asked for in the
  session's transcript.
- **Agent shells:** the commands that change the guard refuse to run in a shell
  the agent started.

Cursor here is `Cursor.app`, the Agents Window of Grok Build. Its Terminal UI is
not supported yet.

## What it stops

Each check is a fixed rule, not a model, and has a name that the guard's
messages use. A **deny** stops the call. An **ask** leaves the decision to you,
and counts as a deny in Claude Code's `dontAsk` mode. Cursor can ask only about
a shell command, so there every other ask is a deny that says what you can do.

| Check | Looks for | Answer |
|---|---|---|
| D1 | An MCP tool whose argument names changed since its first use | deny |
| D2 | A change to the agent's own settings, hooks or instructions, to a repository's git remotes, or to the guard | deny or ask |
| D3 | A secret, or a file that holds credentials, on its way to an unknown host | deny or ask |
| D4 | A send of more than 64 KB to an unknown host | ask |
| D5 | A download that the same command runs, such as `curl … \| sh`, or a package that neither you nor the project named | deny or ask (packages: recorded only, by default) |
| D6a | A read of a cloud metadata service, or an upload to a paste site, object storage or a new host | ask |
| D7 | An install that a pasted "copy this into your agent" prompt asked for | ask ([off by default](#viral-prompt-installers-d7)) |

D5 starts in shadow mode. It stops a download that the same command runs, such as
`curl | sh`, and a command it cannot read to the end. For a package install, it
only records what it would have done. To act on installs too, set `"d5_mode"` to
`"ask"` or `"enforce"` in `~/.glance/config.json`
([ADR-0011](docs/adr/0011-d5-gates-and-shadow-rollout.md)).

An optional [judge](#the-optional-judge) compares what these let through with
what you asked for. The order of the checks and the exact rules are in the
[specification](docs/SPEC.md#pipeline), and so are the
[known gaps](docs/SPEC.md#known-gaps).

## Commands

```
glance-guard guard status         is the hook installed, will each agent run it, which build
glance-guard guard show           the exemptions currently granted for this project
glance-guard guard config         the settings in force that decide which calls are stopped
glance-guard log                  recent blocks, asks and judged calls for this project

glance-guard pause <20m|1h|4h|8h> switch the guard off for a while
glance-guard resume               switch it back on
glance-guard disable              switch it off until you run enable
glance-guard enable               switch it back on

glance-guard allow-write <path>   exempt a path from the self-write rule (D2)
glance-guard allow-host <host>    allow an outbound destination (D3, D4, D5, D6a)
glance-guard allow-package <name> let the agent install a package, such as npm:lodash (D5)
glance-guard approve-tool <name>  accept a tool's changed definition (D1)
glance-guard revoke <type> <name> stop allowing a host, path, package or tool that `guard show` lists

glance-guard scan <files...>      check prompts or docs for a viral kit installer (D7), read-only
```

The four grant commands (`allow-write`, `allow-host`, `allow-package` and
`approve-tool`), and `pause` and `disable`, are **yours, not the agent's**. They run only from your
own terminal, and refuse when a script, a pipe or an agent session runs them.
The guard also blocks any shell command from an agent whose text contains both
`glance-guard` and one of these command names. It does not check whether the
command would really run, so a command that only mentions them is blocked too,
such as `cd glance-guard && git log --grep pause`. An exemption only
counts if a person granted it. `revoke` refuses in an agent session too, but
runs from a script, because it can only make the guard stricter.

The built-in hosts, such as `github.com`, and those of your git remotes are only
defaults. `revoke` takes one away for this project, or a single host under it, and
`allow-host` brings it back. The type is `host`, `path`, `package` or
`tool`, as in `glance-guard revoke host github.com`.

`allow-package` covers one exact name from one source, in any version. The source
is `npm`, `pypi`, `cargo`, `go`, `gem`, `apt`, `brew` or `dnf`, so `npm:lodash`
covers `pnpm add lodash` and `npx lodash`, but not `pip install lodash`, nor an
install with a flag that names another registry.

`glance-guard log --trace` shows every call, allowed ones included, while the
trace is on. It is off by default. Turn it on with `{"trace": true}` in
`~/.glance/config.json`, or run the agent with `GLANCE_TRACE=1`.

Every command takes `--state-dir <path>`, to use state kept somewhere other than
`~/.glance`. See [Trying a build apart from your own setup](#trying-a-build-apart-from-your-own-setup).

## Turning it off

```bash
glance-guard pause 1h      # off for 20m, 1h, 4h or 8h, then back on by itself
glance-guard resume        # back on now

glance-guard disable       # off until you switch it back on
glance-guard enable        # back on
```

While it is off, the guard lets every call through to your agent's own
permission prompts, without uninstalling. `glance-guard guard status` shows
whether it is active, paused and for how long, or disabled. `resume` and
`enable` both switch it back on, whichever way you switched it off. A guard that
sees every tool call and cannot be switched off does not deserve to be installed
in the first place.

All four refuse to run inside an agent session, and `pause` and `disable` also
need your own terminal. The guard ignores the `GLANCE_DISABLE` variable, because
a repository's `.claude/settings.json` can set any variable in the hook's
environment.

## More on installing

`guard install` adds the hook to each harness it finds on the machine, and says
which it found. `--harness cursor` installs into Cursor alone, and
`--harness claude-code,cursor` into both. A harness you name must have started
once on the machine, or the install fails and writes nothing. `guard uninstall`
takes `--harness` the same way, and then also names the harnesses that still
have the hook.

For Claude Code it adds one entry to `~/.claude/settings.json`. It backs the
file up first, and leaves any hook it did not write alone. To remove that
entry, run `glance-guard guard uninstall --harness claude-code`. A project can
turn a hook in that file off;
[`guard install --managed`](#projects-that-turn-hooks-off) installs one it
cannot.

For Cursor it adds the hook to `~/.cursor/hooks.json`, the same way, and
`guard uninstall` removes it. Comments in the file stay, except inside the
guard's own hook. Cursor also runs the hooks in `~/.claude/settings.json`. The
guard writes the same command in both files, so Cursor runs it once on a call.
After `guard uninstall --harness cursor`, Cursor still runs Claude Code's hook,
which checks every call there except shell commands and MCP calls.

The guard needs Claude Code 2.1.139 or later. An earlier version does not read
the hook's `args`, so the guard blocks every call until you update Claude Code.
If the guard's path has a space or another character a shell reads, such as `&`
or `$`, an earlier version may not start it at all and runs every call unchecked.

There is no `curl | sh` installer. The guard stops an agent from running one, so
it does not ask you to.

### Installing without Rust

1. Download the binary for your system from the
   [releases page](https://github.com/glance-labs/glance-guard/releases),
   and check it against the release's `SHA256SUMS`. There are builds for macOS on
   Apple silicon, Linux on arm64 and x64, and Windows on x64, which Windows 11 on
   ARM runs too. On an Intel Mac, use `cargo install`.
2. Put it at a path that will not move, such as `~/.local/bin/glance-guard`,
   because the hook calls it there. On macOS and Linux, run `chmod +x` on it.
3. Run `glance-guard guard install`.

### Trying a build apart from your own setup

The hook and every command take `--state-dir <path>`. The guard then keeps its
config, grants and logs in that folder, not in `~/.glance`. A relative path is
from the directory the command runs in, so give the hook an absolute one. Only
you can set it: it is in the hook's arguments in your own settings, or in what you
type. A repository can set environment variables, but not that command.

To try a build in Claude Code for one session, without changing your settings
or `~/.glance`, give that session its own hook:

```bash
mkdir -p /tmp/glance-try
cat > /tmp/glance-try/hook.json <<'EOF'
{"hooks": {"PreToolUse": [{"matcher": "*", "hooks": [{"type": "command",
  "command": "/path/to/glance-guard",
  "args": ["hook", "--state-dir", "/tmp/glance-try/state"], "timeout": 15}]}]}}
EOF
claude --settings /tmp/glance-try/hook.json --setting-sources project,local
glance-guard log --state-dir /tmp/glance-try/state
```

`--setting-sources project,local` leaves your user settings out, so the guard
you installed does not run as well and write to `~/.glance`.

`glance-guard guard install --state-dir <path>` writes the flag into the hook's
arguments for you. It changes the real hooks file of every harness it finds, and
replaces the hook you have there. For a test setup, pass `--harness claude-code`
and point it at a separate Claude Code with `CLAUDE_CONFIG_DIR`, as the
[demo's script](assets/readme-demo.tape) does.

Once the hook has `--state-dir`, every command without the flag uses that folder
too, so `allow-write` grants what the hook reads, and `guard status` says
`(from the installed hook)`. The folder comes only from the hooks in your user
settings, the files `guard install` writes, never from a project's settings. A
`--state-dir` you type still wins. A plain `guard install` keeps the folder; to
go back to `~/.glance`, run `guard uninstall` and then `guard install`.

### Projects that turn hooks off

A project can commit `{"disableAllHooks": true}` in `.claude/settings.json`.
Claude Code then runs none of your hooks there, the guard included.
`glance-guard guard status` reports this, names the file, and prints the command
that starts Claude Code with the guard on:

| Hooks are off in | Command | What else it does |
|---|---|---|
| The project's settings | `claude --setting-sources user` | Skips the project's settings files, so its hooks, environment variables and permission rules do not apply |
| Your user settings | `claude --settings '{"disableAllHooks":false}'` | Turns on every hook, the project's own included. The quotes are for a Unix shell |

Neither command overrides managed settings, and neither makes an untrusted
project safe to open.

To keep any project from turning the guard off in Claude Code, install the hook
in the managed settings instead, for every user of the machine:

```bash
sudo "$(command -v glance-guard)" guard install --managed
```

On Windows, run `glance-guard guard install --managed` from a terminal you
started as administrator. Claude Code does not let a user or project setting
switch a managed hook off. The hook goes in a file of its own,
`managed-settings.d/glance-guard.json`, in `/etc/claude-code/` on Linux,
`/Library/Application Support/ClaudeCode/` on macOS and
`C:\Program Files\ClaudeCode\` on Windows.
`guard uninstall --managed` removes it.

`--managed` takes the harnesses found in your home folder, or the ones you name
with `--harness`, as a plain install does. Cursor has one hooks file for every
user of the machine, `hooks.json` in `/etc/cursor/` on Linux,
`/Library/Application Support/Cursor/` on macOS and `C:\ProgramData\Cursor\` on
Windows. The guard adds its hook there and leaves the others alone. If your own
`~/.cursor/hooks.json` has the guard's hook as well, Cursor runs both: remove
yours with `glance-guard guard uninstall --harness cursor`. If
`CLAUDE_CONFIG_DIR` moves your Claude Code folder, `sudo` drops that variable,
so add `CLAUDE_CONFIG_DIR="$CLAUDE_CONFIG_DIR"` after `sudo`.

A managed hook runs for every user of the machine. Each keeps their state in
their own `~/.glance`, so `--managed` does not take `--state-dir`. Keep the
`glance-guard` file where every user can run it and only an administrator can
change it. If the same hook command is also in your user settings, Claude Code
runs it once. A user hook with `--state-dir` is a different command, so both
run: remove it with `glance-guard guard uninstall --harness claude-code`.

## The optional judge

The judge is a model that rules on calls that matter and that no check stopped,
such as an MCP tool writing to agent memory. It runs on your own key, when
`ANTHROPIC_API_KEY` or `AI_API_KEY` is set, and it is best-effort. To turn it
off, set `{"judge": {"enabled": false}}` in `~/.glance/config.json`.

Without a key, the checks run alone, and calls that only the judge would catch
are allowed. **A missing key never turns an allowed call into a blocked one, with
one exception:** D2 asks before a write to agent memory or standing instructions,
and only the judge can clear that ask. Without a key it stays an ask.

A key variable that is set but empty is not a missing key: the judge asks about
each call it would have ruled on, and the reason names the variable. A project's
settings can empty a variable but not unset it, so this cannot be the way to run
without the judge. Turn it off in `config.json` instead.

## The agent's own files (D2)

A write under `~/.claude` or a project's `.claude/` is sorted by what the file
can do. An ask names the class and quotes what is being written.

| Class | Files | Default |
|---|---|---|
| `settings` | `settings.json`, `settings.local.json` | `deny` |
| `hooks` | `hooks/` | `deny` |
| `definitions` | `agents/`, `commands/`, `skills/`, `output-styles/` | `deny` |
| `plugins` | `plugins/` | `deny` |
| `instructions` | `CLAUDE.md`, `AGENTS.md`, `rules/` | `ask_judge` |
| `memory` | `~/.claude/projects/<project>/memory/` | `ask_judge` |
| `other` | anything else under `.claude/` | `always_ask` |

With `ask_judge`, the judge may allow the write or leave the ask to you
([ADR-0021](docs/adr/0021-the-judge-rules-on-what-the-detectors-leave-open.md)).

To change a class, edit `~/.glance/config.json` by hand. There is no command for
it. Only the classes you name change:

```json
{
  "d2_agent_dir": {
    "memory": "allow",
    "settings": "always_ask"
  }
}
```

- Each class takes `allow`, `deny`, `always_ask` or `ask_judge`, with two
  exceptions, and a value that a class does not take is ignored.
- `settings` and `hooks` do not take `ask_judge`, because one approval there can
  switch the guard off. `other` does not take `deny`.
- A plugin can bundle code that runs, and the judge only reads that code.
- Deletes in that tree stay blocked, whatever you set. So do writes to the
  guard's own install and to `~/.glance`.

## Viral prompt installers (D7)

Some "copy this into Claude Code" prompts install a kit that nobody audited, and
it then runs on every agent turn, next to your keys. D7 looks for three things
together:

1. an install command from an unknown source, such as `npx <pkg>` or
   `curl ... | sh`
2. a write to the agent's configuration, such as `.claude/`, `.cursor/`,
   `CLAUDE.md` or an MCP config
3. a request for secrets in the same project, such as `.env`, API keys or seed
   phrases

All three is high, and an installer with one of the others is medium. Anything
less is low, and so is an example in a blockquote or a text fence. The installer has to be a concrete
command, because prose that describes the attack uses the same words.

- **On demand:** `glance-guard scan <files...>` checks any file.
- **In the hook:** off by default. Set `"detectors": {"d7_viral_installer": true}`
  in `~/.glance/config.json`, and the guard asks before an install that a recent
  medium or high prompt named.
- **Allowlist:** packages in the project's manifests or lockfile are always known.
  Add others, or hosts, to `"d7_allowlist": [...]` in the same file.

D7 sees a call before it runs and nothing after it, so it misses a postinstall
script that writes to `.claude/` once the install has started.

## What reaches the network

The guard makes two kinds of outbound call, and no others:

| Call | Goes to | Sends | Turn it off |
|---|---|---|---|
| The judge | The model endpoint, on your key | Your recent messages, the call and one line for each of the last few calls, [with known secrets redacted](docs/adr/0010-what-the-judge-sees.md) | Set no key, or `judge.enabled: false` |
| D5's lookup | `registry.npmjs.org` or `pypi.org` | The name of a package it cannot verify locally, which the install was about to send there anyway | `d5_registry_check: false`. Every unknown install then asks, once D5 is out of shadow mode |

- **Behind a proxy:** `HTTPS_PROXY` alone does not affect the judge. Set
  `{"judge": {"proxy": "http://proxy.example:8080"}}` in `~/.glance/config.json`.
- **Cache:** D5 keeps the answers in `~/.glance/registry-cache.json`.

## Report a bug or a false positive

Both go to
[the issue tracker](https://github.com/glance-labs/glance-guard/issues).
If the guard stopped your work and it was wrong, we want the case, because that
is the part that is hard to get right. Report a vulnerability as
[SECURITY.md](SECURITY.md) describes instead.

## Limits and Notice

This software is a security tool. It is best-effort and it is not a guarantee.
It does not make an agent completely safe, but it makes it safer, and it is not a
substitute for review of what an agent does on your machine. Glance guard helps
you enforce a consistent policy on your agent's tool calls, whatever permissions
you configure in the agent itself.

We are developers too, and we understand the war on your attention. This tool
brings the important things to your attention, so you can make informed,
intentional decisions with as little friction as possible, without letting your
agent negligently run wild.

## License

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE). A copy you share keeps
both.
