# The guard defers on its own errors, and the judge asks on its errors

The guard can fail in three places, and each one fails a different way:

- **The guard itself fails.** The pipeline catches it and returns `allow`
  with source `error`. Per [ADR-0001](0001-allow-defers-to-the-host.md), this
  hands the call back to the host's own permission flow rather than approving
  it. The `fail_open_on_guard_error` setting controls this and defaults to
  `true`. Setting it to `false` turns a crash into a `deny`.
- **No model key is configured.** The judge returns `allow` and marks itself
  skipped. Running detectors-only is a supported way to use the guard, not an
  error. The guard never blocks because the owner did not set up a key, and it
  does not log a skipped judge as a judged call.
- **The judge is reached and fails.** A timeout, a network or API error, a
  reply that is not exactly the required object, or a decision outside the
  closed `allow` / `deny` / `ask` set: each one becomes `ask`. The same goes for
  input the judge cannot safely fence. The judge can never produce an `allow`
  by failing.

The trade-off is between two ways of losing the owner. A guard that blocks when
it crashes, or when no key is set, stops legitimate work and gets uninstalled.
A guard that allows when its model check fails lets an attacker who can make
the model fail win every time.

## Consequences

- When the guard fails, the detectors give no protection for that call,
  though the host's prompt still runs. Any input that can crash a detector is
  therefore a way past every detector. A Rust panic counts, and so does a stack
  overflow, which cannot be caught. The crasher tests, the fuzz targets and the
  arg bound ([ADR-0018](0018-an-argument-too-large-to-scan-asks.md)) exist to
  keep attacker-sized input from causing one.
- An install with no key relies on the detectors alone. The judge adds a layer
  only when the owner configures one.
- A flaky model connection shows up to the owner as extra asks, not as silent
  allows.
- A judge the owner did not choose could answer `allow`, so only the guard's
  own config can change the judge's endpoint. The rule and its known gap are in
  [ADR-0016](0016-only-the-guards-config-changes-the-judge-endpoint.md).
- A missing hook binary is a failure the guard cannot handle itself, because
  none of its code runs. By default the host treats the failed hook as a
  non-blocking error and runs everything (measured under Claude Code 2.1.303).
  So the guard has to stop the agent from removing it, and D2 treats the
  installed binary as a control surface. Claude Code 2.1.295 and later can block
  the call instead, if the hook entry sets `onFailure: "block"`. `guard install`
  does not set it, and whether it should is open: a broken install would then
  block every call, including the one that repairs it.
- A hook command with an argument the hook does not take is the exception: the
  hook blocks every call and names the argument. Deferring would turn the guard
  off unnoticed, and the owner fixes it from their own terminal with
  `guard install`.

## Evidence

- `unavailable()` in `src/judge.rs`, and the no-key path in `judge()` there.
- `guard_error()` in `src/core.rs`.
- `fail_open_on_guard_error` in `src/config.rs`.
- `run_hook()` in `src/cli.rs`, and the test
  `a_hook_command_with_an_argument_the_hook_does_not_take_blocks_every_call()`
  in `tests/hook.rs`.
- The program and the folders that hold it: `depth_of_guard()` in `src/surface.rs`, and the test
  `the_guard_protects_its_own_program_and_the_folders_that_hold_it()` in `src/surface/tests.rs`.
- `answer()` in `src/hook.rs` logs no skipped judge.
- `src/judge/tests.rs`. The strict reading of a reply is
  `a_reply_is_read_only_when_it_is_exactly_the_object()`.
