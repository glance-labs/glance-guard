# The judge rules on what the detectors leave open

The detectors are deterministic and run on every call. The judge is a model
call on the owner's key. It is slower and costs money. Text an attacker gets
into its context can argue with it. We decided that the judge rules only
on calls no detector has settled, and on two kinds of call only:

- **A consequential call the detectors let through:** every stage passed, and
  the consequential check names why the call matters. A call that is not
  consequential is allowed unjudged, which keeps model cost at cents a day.
- **A D2 write in a `.claude/` class set to `ask_judge`:** `memory` and
  `instructions` default to it. README.md lists which classes accept it.
  `settings` and `hooks` reject it, because one approval there can switch the
  guard off, and the judge reads the text that prompted the write.

The judge runs only when `judge.enabled` is true, its default, and a model key
resolves. Without either, it skips itself and each path decides what a skip
means.

The model answers `allow`, `ask` or `deny`, and the guard accepts nothing
outside that enum. A judge that times out, errors, returns anything else or
cannot fence its input answers `ask` ([ADR-0002](0002-failure-policy.md)). So
a call that reaches the judge can come back as any of the three, on either
path. The path decides what the guard does with the answer.

## On a consequential call

The judge's answer is the verdict:

- `allow` is an allow, which defers to the harness
  ([ADR-0001](0001-allow-defers-to-the-harness.md)).
- `ask` is an ask, which is a deny under `dontAsk`
  ([ADR-0004](0004-an-ask-stays-an-ask.md)). Its reason marks the check as
  best-effort.
- A failed judge is an ask.
- `deny` is a deny. Its reason also marks the check as best-effort.
- A skipped judge, disabled or without a key, is an allow. The detectors alone
  decided the call.

## On an `ask_judge` write

D2 has already asked. Only a judge allow changes the outcome. A judge deny, a
judge ask, a failed judge or a judge skipped for lack of a key all leave D2's
ask standing. When the judge returns an answer, the verdict records it and
its reason. The judge itself still answers `allow`, `ask` or `deny`, and the
guard turns its deny into D2's ask rather than passing it on.

The judge may clear only D2's ask. If another detector would ask about the call
or deny it, that verdict stands and the judge is not called. The guard checks
this before it calls the judge, because D2's ask hides any ask after it
([ADR-0023](0023-a-later-deny-beats-an-earlier-ask.md)).

With `judge.enabled` false, D2's ask stands unless another detector denies the
call.

## Consequences

- A judge allow therefore never clears a call that D1, D3, D4, D5, D6a or D7
  would stop.
- Without a key, a consequential call is allowed on the detectors alone, while
  an `ask_judge` write stays an ask. That is the one exception README.md names
  to "a missing key never turns an allowed call into a blocked one".
- Under `dontAsk`, D2's ask is already a deny when the judge reads it, so there
  a judge allow does turn a deny into an allow.

## Evidence

- `judge_consequential()` and `judge_d2_ask()` in `src/core.rs`.
- `judge()` and `read()` in `src/judge.rs`.
- `default_action()` in `src/config.rs`, and `JudgeConfig` there.
- `the_judge_changes_a_d2_ask_only_by_allowing()` in `src/core/tests.rs`.
