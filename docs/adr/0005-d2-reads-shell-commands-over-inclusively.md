# D2 reads shell commands over-inclusively

D2 has to know which files a shell command writes or deletes, to decide whether
it touches a control surface. A misread can go wrong in two directions. Reading
a target too long, or finding a target that is not there, costs an `ask`.
Reading it too short, or missing it, lets a control-surface write through. We
decided D2 errs toward too long, using two readers:

- **A regex scan of the whole command that ignores quotes on purpose.** A `>`
  inside quotes still counts, because whether a string runs as code depends on
  the program that receives it. A target is never cut short at a quote, because
  the shell joins words across quotes.
- **A parsed syntax tree**, from the parser in
  [ADR-0026](0026-shuck-parser-reads-shell-commands.md). It follows variables
  and literal `bash -c` / `eval` strings to work out which paths each written or
  deleted name can become. If the guard cannot read what will run (a parse
  error, zsh-only syntax, a string it cannot resolve), D2 asks.

## Considered options

- **Make the regex scan quote-aware.** This cut targets short at the closing
  quote, which is the direction that lets a write through.
- **Let the owner switch off the ask on unresolved file names.** The same switch
  would allow a write whose name was hidden in a variable. The tree reader
  removes some of those asks by resolving names rather than by ignoring them.

## Consequences

- D2 raises more asks than a precise reader would, on commands the owner wrote
  for good reasons. The ask rate is measured by a test and has to stay low
  enough that people read the asks.
- A change that makes the regex scan "more correct" by reading less is a
  regression unless it comes with a test showing the tree reader covers the same
  case.
- Neither reader is a shell. A slightly wrong parser gives confident wrong
  answers, which is worse than none, so the regex reader extracts only the
  shapes the detectors need and reports a command too dynamic to reason about
  rather than guessing at it.
- A list of tool names can never be complete. D2 reads the operands of the
  commands on its list, and an attacker picks a name that is not on it.
  `cat x > f` is caught by redirection, but `gcp`, `pax`, `cpio -p`, `tar -x`,
  `unzip -o`, `git checkout -- f`, `patch`, a symlink swap and a directory copy
  that lands a surface file without naming it (`rsync -a /tmp/evil/ ./`) are not.
  More names catch more cases and never all of them. Catching the rest needs the
  effect on disk, not the spelling of the command.
- `chmod` changes the mode of each file it names, so both readers count those files as write targets. The recorded parser answer for `chmod +x scripts/run.sh` was updated to list `scripts/run.sh`, in the test harnesses rather than in the fixtures.
- A delete is matched by the name it spells, so `rm -rf ~` destroys
  `~/.glance` without naming it and is not caught. Matching by ancestry instead
  would flag `rm -rf ~/Downloads` for anyone whose home holds a surface, and a
  false block makes people uninstall. The guard's own running program is the
  exception: deleting any folder above it is denied, because the harness runs
  everything once the program is gone.
- Unpacking an archive or copying a folder into the folder that directly holds
  the running program asks, because one of the files can replace the program
  without being named. Copying one file there under another name does not ask.
- A command name built from a variable this line changed, and whose new value the
  walk could not follow, asks. `$EDITOR cmd` and `$CC -o x` do not, since nothing
  on the line touched them. `CC=$(which gcc); $CC -o x` asks, and that is the same
  shape as `x=$(echo rm); $x -rf /`: one predicate cannot ask on one and allow the
  other, and the guard cannot read either program.
- Where bash and zsh read the same text differently, D2 escalates rather than
  modelling the difference. The guard parses commands as bash, and the harness may
  run the command in the owner's login shell, which is zsh on a default macOS
  install. A divergence leaves the tree free of errors but wrong, so each known
  one is listed with what zsh does instead, and asks. Two divergences are not
  escalated, because the model already covers both shells. zsh's multios
  (`echo x > a > b` writes both files, where bash writes only `b`) is covered
  because every redirect is a target either way and bash still truncates `a`.
  zsh's lack of word splitting and globbing on an unquoted `$x` is covered
  because an unknown value is already a wildcard, and a known one is read with
  bash's splitting and globbing, which is the superset.
- The resolvability predicate allows `${VAR}/known-basename`, so
  `${DIR}/notes.md` is allowed along with `$V/afile.txt`. The two have the same
  shape, and one predicate cannot ask on one and allow the other. Allowing the
  shape cut a real near-miss log from 20 asks to 4. `${DIR}/notes.md` is an
  extraction control instead: the parser must not discard a real
  `> "${DIR}/file"`, even though the predicate then allows it.

## Evidence

- The scan: `src/shell/scan.rs` and `src/shell/words.rs`.
- The tree reader: `src/shell/tree.rs`, and `src/shell/tree/line.rs` for the commands. `src/shell/read.rs` joins the two.
- `READERS` and `zsh_differences()` in `src/shell/tree.rs`.
- `delete()` in `src/detectors/d2/target.rs`.
- The ask rate: `tests/fixtures/decisions/d2-ask-ratio.json`, which `tests/decisions.rs` replays.
- `src/shell/tree/tests.rs`, and `unpacking_or_copying_a_folder_beside_the_program_asks()` in
  `src/detectors/d2/target/tests.rs`.
