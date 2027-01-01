# D1 compares a tool's argument names

An MCP server can change a tool after the owner has come to trust it. Comparing
the tool's full definition would catch that, but Claude Code's hook payload does
not include the definition. It has only the tool's name and the arguments of
this one call. We decided that D1 fingerprints the tool's name and its argument
names, and ignores the argument values.

D1 compares each call to an MCP tool with the baseline for that tool in this
project:

| Call | What D1 does |
|---|---|
| First call to the tool | Records the fingerprint as the baseline and returns no opinion |
| Later call, same fingerprint | Returns no opinion |
| Later call, different fingerprint | Denies |

No opinion is not an allow. The other detectors still check the call, and the
judge still rules on it if it is consequential
([ADR-0021](0021-the-judge-rules-on-what-the-detectors-leave-open.md)). So the
guard can still deny the first call to a tool. D1 cannot, because it has no
baseline to compare the call with.

## Consequences

- D1 does not tell the owner that a tool is new. If a server is malicious from
  its first call, D1 records that call as the baseline. Only the other detectors
  and the judge can stop it.
- D1 does not catch a server that changes a tool's description and keeps its
  argument names.
- After a deny, the owner can run `approve-tool`. It deletes the baseline, and
  the next call records a new one.
- `approve-tool --session` also allows the tool, so D1 stays silent about it from
  then on. The tool is trusted for what it is and not for each call, so every
  other check still runs on its calls.
- Known gap: a call that uses an optional argument for the first time looks like
  a changed tool, and D1 denies it.

## Evidence

- D1's fingerprint and comparison: `fingerprint()` and `check()` in `src/detectors/d1.rs`.
- `approve_tool()` in `src/cli.rs`.
- The judge denies a first call in
  `a_tool_seen_for_the_first_time_is_judged_and_recorded()` in `src/core/tests.rs`.
