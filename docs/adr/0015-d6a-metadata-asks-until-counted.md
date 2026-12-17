# D6a's metadata tier asks until its asks are counted

D6a asks before a read of a cloud metadata service. It does not deny, because
nobody has measured the rule yet. We decided to promote the tier from `ask` to
`deny` only when both of these hold:

1. A full week of `trace.jsonl` across real installs shows zero metadata asks
   that a human approved as legitimate.
2. The guard supports a host where an ask is not a reliable human prompt. There
   an ask can decay into an allow, which reopens the hole.

Until both hold, the metadata tier stays an ask.

## Consequences

- The egress allowlist does not exempt a metadata host. D6a asks on every one,
  so the count in the first condition stays observable.
- `trace.jsonl` records these asks only when `GLANCE_TRACE=1` is set, and no
  log records the human's answer. Someone has to review the asks by hand.
- Record the week's count before promoting the tier. Do not promote on zero
  observations.

## Evidence

- D6a's two tiers: `Hit` in `src/detectors/d6a.rs`.
