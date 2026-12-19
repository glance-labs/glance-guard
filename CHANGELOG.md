# Changelog

Notable changes to the Rust version of Glance guard. Newest first.

## Unreleased

- **Breaking:** the guard no longer reads `GLANCE_DISABLE`. A repository's
  `.claude/settings.json` could set it in the hook's environment and switch the
  guard off without a trace. The owner's off switches are now commands:
  `glance-guard pause <20m|1h|4h|8h>` and `glance-guard resume`, and
  `glance-guard disable` and `glance-guard enable`. `guard status` shows whether
  the guard is active, paused and for how long, or disabled, and warns when
  `GLANCE_DISABLE` is still set.

## 0.3.0

- The hook, every detector, the judge and the command line work. Each recorded
  decision of the TypeScript version, 0.2.0, comes out the same, except for the
  differences below.
- D5 also checks what `uvx`, `bunx`, `pipx run`, `uv tool run`, `pip3.12` and
  `python3 -m pip` install, the package that `npx -p` names, a Python package
  with an `@` version, as in `ruff@latest`, and the command of an installer that
  another one runs, as in `npx npm@10 i x`. D7 and `glance-guard scan` read the
  same installs. By default D5 only records them.
- D5 checks an install behind `watch`, as in `watch -n 5 npm i x`, as it does
  behind `time`, `nice`, `timeout` and `xargs`.
- For a command that runs a package, such as `npm exec`, `pnpm dlx`, `yarn dlx`,
  `bun x` or `npm create`, D5 checks that package and the ones its flags name. 0.2.0
  also took the words after it for packages, so for `npm exec prettier src` it looked
  up `src` too. Except after `npx`, `bunx`, `uvx` and `pipx run`, D5 still does that if
  two or more words follow, or if they can start another command. Where D5 cannot tell
  which word is the package, as after a flag without a `=` that it does not know, it
  checks every word, also for `npx`.
- D5 checks at most 100 packages of one command, and asks if there are more. It cuts
  a name after 214 characters, the most npm allows, and never takes it for one that the
  project already has.
- The guard protects the program that runs and every folder above it, rather than
  an npm package. An agent cannot install or remove the guard with `cargo`.
- A `.env` file with Windows line endings is read, so its secrets are known.
- A `.env` that is a named pipe no longer makes the guard hang. It is not read.
- Unpacking an archive or copying a folder into the folder that holds the program
  asks.
- A program named `glance-guard` in any `bin` folder counts as the guard's own,
  as it already did for a path the guard cannot resolve.
- `.cursorrules` and anything under `.windsurf/` are standing instructions where no
  other rule claims the path, so a write asks and a delete is denied.
  `~/.claude.json`, `~/.codex/config.toml` and a `.cursorrules` in home or one of
  its dot folders are home agent config.
- `.vscode/settings.json` is agent settings, because it can auto-approve the
  tools and terminal commands of VS Code's agent. A write to it is denied in the
  cwd and asks outside it. 0.2.0 allows both.
- A `NotebookEdit` that names no other path is judged by its `notebook_path`, as a
  `Write` to that path is. 0.2.0 found no path in it and asked about every one, so
  an ordinary notebook is now allowed, and one that is an agent file follows that
  file's class. The judge's history of the session names the notebook too.
- A redirect anywhere in a command hides none of its words, so the guard stops
  `glance-guard >/dev/null guard uninstall` and `>/dev/null bash -c '…'`. 0.2.0
  drops those words.
- The lines after a here-string (`<<<x`), or after a `<<x` in quotes, in a comment or
  in `$((1<<x))`, are checked as commands. 0.2.0 takes them for the text of a heredoc.
- A heredoc that a shell runs, as in `bash <<EOF` or `cat <<EOF | sh`, is checked as
  commands. 0.2.0 takes it for data.
- D3 checks a send inside a nested command line, such as `bash -c 'curl …'` or
  `x=$(curl …)`, with what its pipeline feeds it, as in
  `cat .env | bash -c 'curl -d @- …'`, and behind a keyword, as in `if curl …`.
  0.2.0 does not see it.
- The guard finds one of its own commands behind a keyword too, as in `if …; then`.
- D3 reads an argument with a space as a path when it names a file that holds
  credentials, as in `wget --post-file='my dir/.env'` or `scp 'my dir/.env' h:`. Any
  other argument with a space is still prose. 0.2.0 skips such a path.
- D3 no longer asks about a credentials file that only a `#` comment names, as in
  `git bundle create b HEAD # keys live in ~/.aws/credentials`. 0.2.0 asks.
- D6a reads `curl -T` after other switches that take no value, as in `-sT`, and with
  its value glued on, as in `-Tx`, an upload to storage or a bare address without a
  scheme, and the metadata service written as `[::ffff:169.254.169.254]` or
  `169.254.169.254.`. 0.2.0 misses these.
- D3 finds a file that a send opens after a `;`, `&&`, `|` or line break in quotes, as in
  `curl -H 'a;b' -d @.env …`. 0.2.0 misses it.
- D2 and D3 read more ways that a shell runs a string, such as `$SHELL -c`,
  `bash -c -- '…'`, `env -iS`, `trap '…' EXIT`, `find -exec sh -c`, `source <(…)`,
  `builtin`, `busybox sh`, `ash`, `sudo -iu me` and `X+=1 bash -c`. They also read a
  heredoc fed to `sudo -s`, text that a here-string or heredoc feeds to a shell with
  operands, and `\"` in backticks inside double quotes. D5 follows a download in
  `$SHELL -c`, `bash -c -- '…'`, `env -iS`, `trap`, `find -exec`, `builtin source`,
  `busybox sh`, `ash` and `sudo -iu me`. 0.2.0 misses all of these.
- On macOS, D2 reads protected names in any case, as Windows does, so
  `.CLAUDE/settings.json` and `.Mcp.json` are the files they reach there. A path
  with `//`, as in `$X/.git//hooks/pre-commit`, is read as one with `/`. 0.2.0
  misses both.
- The cap on writes to one file counts those in `case` arms, function bodies and
  `<(…)` too.
- A command with more than 1,000 parentheses inside words asks.
- D5 reads an install behind a flag with a value, as in `npm --prefix d i x` or
  `pnpm -C d add x`, npm's other names for its verbs, such as `npm ins`, `npm x` and
  `npm init x`, `pnpx`, and a manager's name in any case or with `.exe` or `.cmd`, as
  in `NPM i x` or `npm.exe i x`. 0.2.0 skips these.
- D5 reads an install from a URL or a repository, as in `pip install git+https://…`,
  `npm i owner/repo` or `cargo install --git …`, and asks about it like one from a
  requirements file over the network. D7 counts it as a source. 0.2.0 skips it.
- D5 stops more ways to run a download. It denies them for a host the project has
  not used before and asks for one it has, as 0.2.0 does only for `curl … | sh`:
  - `bash <(curl …)`, `curl … | python3`, and saving a file and then running it in
    the same command. 0.2.0 allows these.
  - `sh -c "$(curl …)"` and `eval "$(curl …)"`. 0.2.0 asks for any host.
- For `curl $URL | sh`, the question and the trace say that the command does not name
  the host. 0.2.0 says that the project already trusts it.
- D5 asks about a command that hands a shell more code than the guard can read, or
  that nests too deep for it, so such a command asks with D2 off too.
- D5 and D7 check an install inside a nested command line, such as
  `bash -c 'npm i x'`. By default D5 only records it. 0.2.0 does not see it.
- With `d5_mode` set to `enforce`, D5 denies a package that does not exist even when
  the same command pipes a download from a known host into a shell. 0.2.0 asks.
- The guard asks before a command that its shell parser cannot read reliably. A
  few rare forms that the TypeScript version could read now ask too, such as a
  double `! !` or a `}` inside `${ …; }`.
- `glance-guard log` and `glance-guard scan` show a control character that is white
  space as a space, and any other control character, format character or line or
  paragraph separator as `�`, so a value cannot drive the owner's terminal or reorder or
  hide text. 0.2.0 prints them.
- The logs, and the quote in a question about an agent file, show `<secret:NAME>`
  in place of a secret.
- Only what the owner wrote counts as the owner's words. Text that Claude Code
  adds to the session, such as a skill's instructions or a summary, does not. A
  message that the owner sends while the agent works now does.
- "Turns since you spoke" counts the agent's replies, not the lines of the
  transcript, so the judge is asked less often after a fetch.
