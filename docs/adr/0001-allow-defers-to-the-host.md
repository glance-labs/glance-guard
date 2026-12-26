# An allow defers to the host

The guard sits in front of a host that already has its own permission flow. We
decided that an `allow` decision emits nothing: the adapter writes no output
and exits 0, so the call goes back to the host, which prompts or runs it as it
would without the guard. Only `deny` and `ask` produce output. The first design
mapped `allow` to the host's explicit allow. Testing against a live host showed
that an explicit allow skips the host's own prompt, so a command the host would
have refused ran unprompted in `default` mode. With that mapping, installing
the guard would have left the owner less protected than not installing it.

## Consequences

- The guard can only take permission away. It can never pre-approve a call
  that the host would have asked about.
- Every path that ends in "the guard has no opinion" (an empty payload, an
  event other than `PreToolUse`, a timeout, a crash) can use this same exit and
  stay safe. [ADR-0002](0002-failure-policy.md) relies on this.
- An allow leaves no trace on screen or in the near-miss log. That keeps the
  guard invisible when it agrees, but the only way to see allows is the opt-in
  trace.
- An adapter for another host has to find that host's "no opinion" output
  before it can ship. Copying the explicit-allow mapping would bring back the
  bypass. For Cursor that output is `{}`: it reads `{}` as no decision, and
  logs a hook that prints nothing as failed, though it still runs the call.

## Evidence

- `answer()` in `src/host/claude_code.rs` prints nothing on an allow, and
  `answer()` in `src/host/cursor.rs` prints `{}`.
- Cursor 3.36.4, its bundled `cursor-agent-exec`: a hook that exits 0 with no
  output is recorded with `errorClass: "empty_stdout"`, and `{}` as a success
  with no decision.
- `run()` in `src/hook.rs` exits 0 in silence on anything unexpected.
