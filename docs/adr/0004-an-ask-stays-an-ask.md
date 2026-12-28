# An ask stays an ask

The guard's `ask` decision is the harness's confirmation prompt. If a permissive
harness mode silently answered it, every ask-tier rule would be decoration. The
guard could turn an `ask` into a `deny` under permissive modes to prevent that.
But testing in a real terminal under `bypassPermissions` showed that the harness
still prompts on a hook `ask`. Turning a recoverable question into a hard block
creates false blocks, and the false-block rate decides whether anyone keeps the
guard installed. So we decided that an `ask` stays an `ask` in every mode except
`dontAsk`, which has not been tested. Under `dontAsk` the guard turns an `ask`
into a `deny` until someone runs the same test.

`permission_mode` changes a verdict in this one place only. Everywhere else it
is only recorded in the logs.

## Consequences

- A detector can rely on `ask` to stop the agent until the owner answers. This
  is why some detectors ask and never deny: D4, because legitimate large
  uploads happen, and D7, because the owner may have pasted the prompt on
  purpose. The scan bound and a judge failure also only ask
  ([ADR-0002](0002-failure-policy.md)).
- Under `dontAsk`, every one of those asks becomes a hard block, an oversized
  argument included ([ADR-0018](0018-an-argument-too-large-to-scan-asks.md)).
- If `dontAsk` turns out to prompt as well, this conversion can be deleted. If a
  future harness mode does answer asks silently, the ask-only detectors stop
  protecting that mode.
- D3 asks when it cannot tell whether a channel reaches the network
  ([ADR-0019](0019-an-uncertain-channel-asks.md)).

## Evidence

- `ask_policy()` in `src/core.rs`.
- `call()` in `src/harness/claude_code.rs` reads `permission_mode`. `log_near_miss()` and `log_trace()` in
  `src/project/log.rs` record it.
- `check()` in `src/detectors/d4.rs` and in `src/detectors/d7.rs`.
