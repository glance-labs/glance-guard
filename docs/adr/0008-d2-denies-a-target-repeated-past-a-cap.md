# D2 denies a target repeated past a cap

D2 judges every write and delete target in a shell command, including lines
nested in `eval`, `bash -c` and replayed `printf`. Judging one target again on
each of thousands of nested lines is work that the command's author controls. A
hook that runs past Claude Code's 15 s kill lets the call through
([ADR-0002](0002-failure-policy.md)).

D2 counts the writes and deletes of each target text once over the whole
command, nested lines included. Past `max_writes_per_target` (1,000), it stops
judging that target and denies the call.

It denies rather than asks because no real command repeats a target that
often: in a sample of 24,421 real Bash commands, no target was written or
deleted more than 10 times in one command. Past the cap the repeats aren't
judged, so an ask would turn a deny into a prompt.

At 1,000 the cap is 100 times the most that the sample holds, and time does not
force a lower one. On an Apple silicon Mac, the slowest shape we tried took 0.08 s
at 1,000 repeats and 0.14 s at 2,000.

## Consequences

- The count need not be exact. It counts text, not resolved paths
  (`out.txt` and `./out.txt` count apart).
- It doesn't bound many *distinct* targets. The budget for lookups does
  ([ADR-0020](0020-a-shell-command-too-large-to-parse-asks.md)): one `rm` of
  37,101 names asks after about 3 s.

## Evidence

- `repeated()` in `src/detectors/d2.rs`, and `repeats()` in `src/detectors/d2/verdict.rs`.
- Crashers C10 and C11 in `tests/fixtures/decisions/crashers.json`.
