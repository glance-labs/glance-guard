# A shell command too large to parse asks

D2 parses a shell command to find the files it writes. The parse is
synchronous, so the hook's timeout cannot fire during it. A command built to
make the parser slow would run the hook out of time, and the harness would then
run the call unguarded. Unclosed `$(` that pile up are one way to slow a parser
sharply. We decided that the arg bound asks,
without parsing, on a shell command over `max_parsed_shell_bytes`
characters or `max_parsed_shell_substitutions` substitution openers. D2 spends
the same two limits as one budget over the command and every nested line it
parses, so nesting cannot multiply the parse work.

## Consequences

- The limits sit far above real use. Measured: the largest of 22,208 real Bash
  commands was 17,605 characters with 254 openers.
- The ask does not end the pipeline. The other detectors still scan the
  command, and a later deny wins. The scan cap's ask does end it
  ([ADR-0018](0018-an-argument-too-large-to-scan-asks.md)).
- Moving a limit changes which commands ask, so it is a new decision.
- The limits bound the parse work in one call, not how often D2 judges a
  target. Repeats of one target have their own cap
  ([ADR-0008](0008-d2-denies-a-target-repeated-past-a-cap.md)).
- A command within the limits can still name more files and directories than D2
  can look up in time, so the lookups have a budget. When it is spent, D2 checks
  once more with only the call's own directory, so that filler does not hide a
  plain deny. If that finds none, it asks.

## Evidence

- `too_large()` in `src/core.rs`.
- `max_parsed_shell_bytes` and `max_parsed_shell_substitutions` in `src/config.rs`. `read()` in
  `src/shell/read.rs` spends them as one budget.
- Crasher C8 in `tests/fixtures/decisions/crashers.json`.
