# State chart

How one tool call moves through the guard, from the hook payload to the answer
Claude Code gets. The order of the stages and how their answers combine are in
the [specification](../SPEC.md#pipeline). This chart draws the paths that
order allows.

The chart is drawn from a TLA+ model of `src/core.rs` and `src/hook.rs`,
checked with TLC, the TLA+ model checker. TLC visits every reachable state and
tests each rule there. The model is [`Pipeline.tla`](Pipeline.tla), and
[`pipeline-view.ts`](pipeline-view.ts) names its states. Each rule is an
invariant in the model, and all of them hold:

- `DenyIsFinal`: a deny from a detector or from D5 is the answer.
- `AnAskIsNeverAllowed`: no later stage turns an ask into an allow
  ([ADR-0004](../adr/0004-an-ask-stays-an-ask.md)), the ask on a call too large
  to scan included.
- `OnlyTheJudgeClearsAWrite`: D2's ask on a file it leaves to the judge becomes
  an allow only when the judge allows it
  ([ADR-0021](../adr/0021-the-judge-rules-on-what-the-detectors-leave-open.md)).
- `JudgeCannotOverrule`: the judge rules only on a call that every detector and
  D5 let through, or on that one D2 ask.
- `NoKeyAddsNoBlock`: without a judge key, a call that no detector stopped is
  allowed. A key set to an empty value counts as a key the judge cannot use,
  so the judge asks.
- `DontAskNeverAsks`: in `dontAsk` mode the answer is never an ask.

```mermaid
---
title: "Glance guard: one tool call, from the hook to the answer"
---
stateDiagram-v2
  s0: A tool call arrives
  s1: No detector objects
  s2: Deny, with the rule and the reason
  s3: A detector asks
  s4: Allow: Claude Code's own permissions apply
  s5: Ask you (a deny in dontAsk mode)
  s6: No answer: Claude Code decides alone
  s7: The judge reads the write
  s8: The judge compares the call with your request
  [*] --> s0
  s0 --> s1: the detectors let it through
  s0 --> s2: a detector denies
  s0 --> s3: a detector asks, or the command is too long to parse
  s0 --> s4: the guard is paused or off, the tool is allowlisted, or the call reads a file
  s0 --> s5: the call is too large to scan
  s0 --> s6: the guard fails, or runs past its time limit
  s1 --> s5: D5 asks about the download or install
  s3 --> s5: the ask stays
  s1 --> s2: D5 denies the download or install
  s3 --> s2: D5 denies the download or install
  s1 --> s4: nothing is at stake, or there is no judge key
  s3 --> s7: D2 leaves the write to the judge [judge key]
  s1 --> s8: the call matters [judge key]
  s7 --> s4: the judge allows
  s7 --> s5: the judge does not allow
  s8 --> s4: the judge allows
  s8 --> s5: the judge asks, or cannot answer
  s8 --> s2: the judge denies
```

## What the model leaves out

- Which detector objects, and why. The model lets the detectors choose any
  answer, so it checks how answers combine, not what each detector catches.
- Which of several asks the owner sees. A later ask can replace the reason of an
  earlier one, and the answer stays an ask.
- `fail_open_on_guard_error: false`, which turns a guard failure into a deny.
  The model has the default, where the call goes back to Claude Code.
- The near-miss log and the trace, which record the answer and do not change it.
- The chart hides each answer's step back to itself.

## Drawing it again

With the pstack `statechart` skill, from a copy of this folder:

```sh
statechart Pipeline.tla --config Pipeline.cfg --view pipeline-view.ts --out /tmp/pipeline
```

The chart above is `chart.mmd`. Update the model in the same pull request as a
change to the stages in `src/core.rs`, and paste the new chart here and in
[CONTRIBUTING.md](../../CONTRIBUTING.md#how-a-call-is-decided).
