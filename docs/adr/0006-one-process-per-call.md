# The guard runs as one fresh process per call

The harness spawns the hook for every call. We kept it that way rather than
adding a daemon or watcher that holds state between calls. Each run loads
config, exemptions and candidate secrets from disk before it decides anything,
keeps candidate secrets in memory only, and exits. A long-lived process would
avoid paying that load on every call and could hold state across a session. It
would also be one more thing to keep alive, to secure and to stop, and the guard
would have to wait for it to finish starting before it could judge a call.

## Consequences

- No call can be judged against half-built state, so the first design's rule
  that `PreToolUse` wait for session setup has nothing to wait for.
- Ending the running hook process does not switch the guard off, because the
  next call starts a new one. This stops being true if the guard ever becomes
  long-lived.
- Whatever the guard remembers between calls lives in files under the state
  directory, which is why D2 protects that directory as a control surface.
- Anything that needs memory across calls, such as D1 schema hashing over an
  MCP tool listing, has to bring its own setup phase. That reopens the startup
  window, and needs a test that the first call waits for it.

## Evidence

- `secrets()` in `src/project/secrets.rs` gathers them once per process.
- `run()` in `src/hook.rs`, and `hook_timeout_ms` in `src/config.rs`.
- `hooks_that_run_at_once_each_deny_and_each_log_one_whole_line()` in `src/hook/tests/answers.rs`.
