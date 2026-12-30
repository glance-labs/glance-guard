# An allow defers to the harness

The guard sits in front of a harness that already has its own permission flow.
We decided that an `allow` decision emits nothing: the adapter writes no output
and exits 0, so the call goes back to the harness, which prompts or runs it as
it would without the guard. Only `deny` and `ask` produce output. The first
design mapped `allow` to the harness's explicit allow. Testing against a live
harness showed that an explicit allow skips the harness's own prompt, so a
command the harness would have refused ran unprompted in `default` mode. With
that mapping, installing the guard would have left the owner less protected than
not installing it.

## Consequences

- The guard can only take permission away. It can never pre-approve a call
  that the harness would have asked about.
- Every path that ends in "the guard has no opinion" (an empty payload, an
  event other than `PreToolUse`, a timeout, a crash) can use this same exit and
  stay safe, because the harness then decides as it would without the guard.
  Claude Code, for one, takes a hook that exits 0 with no output, a hook that
  times out and a hook that exits with any code but 2 as no decision, and runs
  its own permission flow. [ADR-0002](0002-failure-policy.md) relies on this.
- An allow leaves no trace on screen or in the near-miss log. That keeps the
  guard invisible when it agrees, but the only way to see allows is the opt-in
  trace.
- An adapter for another harness has to find that harness's "no opinion" output
  before it can ship. Copying the explicit-allow mapping would bring back the
  bypass.

## Evidence

- `answer()` in `src/harness.rs` prints nothing on an allow.
- `run()` in `src/hook.rs` exits 0 in silence on anything unexpected.
