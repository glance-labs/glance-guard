# An allow defers to the harness

The guard sits in front of a harness that already has its own permission flow.
We decided that an `allow` decision emits nothing (except the anti-tampering
notice, see below): the adapter writes no output and exits 0, so the call goes back to the harness, which prompts or runs it as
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
  its own permission flow. Cursor, for another, runs the call when its hook
  fails. [ADR-0002](0002-failure-policy.md) relies on this.
- An allow leaves no trace on screen or in the near-miss log. That keeps the
  guard invisible when it agrees, but the only way to see allows is the opt-in
  trace.
- The anti-tampering notice tells the owner that the guard's program changed
  during a session. It can go with an allow, because the message carries no
  decision. Only Claude Code gets it, because Cursor documents no message to
  the owner on an allow.
- An adapter for another harness has to find that harness's "no opinion" output
  before it can ship. Copying the explicit-allow mapping would bring back the
  bypass. For Cursor that output is `{}`: it reads `{}` as no decision, and
  logs a hook that prints nothing as failed, though it still runs the call.

## Evidence

- `answer()` and `no_opinion()` in `src/harness.rs` print each adapter's
  `NO_OPINION` on an allow: nothing for Claude Code, except the notice, and `{}` for Cursor.
- Cursor 3.36.4, its bundled `cursor-agent-exec`: a hook that exits 0 with no
  output is recorded with `errorClass: "empty_stdout"`, and `{}` as a success
  with no decision.
- Cursor's hooks page, read on 1 January 2027 at
  https://docs.grok.com/build/agents-window/hooks: `preToolUse` has a "Message
  shown to the user when the action is denied". For the shell and MCP hooks the
  page does not say when the message shows.
- `run()` in `src/hook.rs` exits 0 in silence on anything unexpected.
