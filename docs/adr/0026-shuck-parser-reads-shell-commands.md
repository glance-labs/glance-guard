# `shuck-parser` reads shell commands

D2 is built on a shell syntax tree
([ADR-0005](0005-d2-reads-shell-commands-over-inclusively.md)). A parser can read
an edge case differently than the shell does, and each difference is a potential
bypass, so the choice of parser is one of the guard's main risks. We decided to use
[`shuck-parser`](https://crates.io/crates/shuck-parser), pinned to an exact
version.

## Considered options

We ran three MIT-licensed crates on 1,383 distinct commands taken from the
guard's test suite:

| | `shuck-parser` 0.2.13 | `brush-parser` 0.5.0 | `rable` 0.2.2 |
|---|---|---|---|
| Accepts and rejects the same commands as Bash 5.3 | all | all | all |
| Deeply nested input | returns a result or an error | overflows the stack | overflows the stack |
| `$(…)` contents | parsed tree | string, needs a second parse | parsed tree |

Nesting decided it. A stack overflow ends the process, and a guard that crashes
hands the call back to the harness
([ADR-0002](0002-failure-policy.md)), so an input that crashes the parser is a
way past every detector.

## Consequences

- `shuck-parser` limits nesting: it accepted 67 nested `$(…)` and 100 nested
  subshells or arithmetic parentheses. Past the limit the parser returns an error,
  and D2 asks. We accept that: real commands do not nest this deep.
- It misreads a few rare forms without an error: a substitution that does not
  parse, `! !`, `a(b)`, `\*(a)`, `${ …; }` with a `}` inside, and `$((cmd) )`
  right before a character that is not ASCII. The guard detects these and asks.
- D2 also asks on more than 1,000 commands joined by `&&`, `||` or `|`, 1,000
  open `${`, 1,000 here-documents or 1,000 parentheses inside words. The parser
  refuses the first, and takes up to a minute on the others.
- The parser can panic, as on a second heredoc in a line whose delimiter is not
  ASCII. The guard catches the panic and asks.
- The tree gives each detector the commands of a line without their redirects, and
  the command lines nested in it. The parser can take commands for a heredoc, as
  after `(a)#`, which starts a comment. So a line with `<<` in it, or one that does not
  parse, is also split by its quotes, and what either reading finds counts.
- In a line that parses, the scan leaves out a heredoc body only where its own pattern
  and the parser both see one, because a body left out by mistake hides commands.
- D3 looks at nested commands too. So `echo "$(git rev-list -n1 v1)"` counts as a
  possible send, as `git rev-list -n1 v1` does.
- A program can run its input, as `git push --exec` does, and no list of those is
  complete. So for D2 a `$(…)` in a heredoc counts as a command, also where the
  delimiter is quoted and the shell itself does not run it.
- D3 takes the files a send opens from the tree: the arguments of each command, the
  code of each substitution and the files read with `<`. Where only the text reading
  finds a substitution, as in a quoted heredoc or a line that does not parse, that
  counts too. A comment opens nothing: `git bundle … # keys live in
  ~/.aws/credentials` names no file.
- A failed parse can still return a tree. The guard uses a tree only when the
  parser reports success, and treats everything else as unparsed.
- The crate is pre-1.0 and its API can change between `0.x` releases. The exact
  pin makes every upgrade a deliberate change that reruns the parser tests.
- The comparison covered which commands parse, not whether every word and target
  is read the same way. The recorded decisions that the tests replay cover that.
- The crate can also parse zsh. The guard still asks on syntax that bash and zsh
  read differently, because using the zsh dialect would change decisions.

## Evidence

- `shuck-parser` and `shuck-ast` in `Cargo.toml`.
- `parse()` and `refusal()` in `src/shell/tree/lower.rs`.
- `read()` in `src/shell/tree/line.rs` and `mask_heredocs()` in `src/shell/words.rs`.
- `a_line_past_a_limit_asks()` in `src/shell/tree/tests.rs`.
