# An argument too large to scan asks

An argument too large to scan within the hook's budget cannot produce a
confident allow. A detector without a confident allow asks, and never allows
silently. An unbounded scan leaves two ways past the guard. A large enough
argument makes the pipeline fail, and a failure hands the call back to the host
([ADR-0002](0002-failure-policy.md)). A smaller one runs past the hook's 8 s time
limit, with the same result. Padding costs an attacker nothing. We decided that the arg bound asks when the text a detector would scan
is over `max_scanned_arg_bytes`. That text is a shell command, or
every string in the arguments of a web fetch or an MCP call. A file write's
body does not count. No detector scans it, and counting it would ask about
every large legitimate write.

A shell command also has to fit the parse limits, which
[ADR-0020](0020-a-shell-command-too-large-to-parse-asks.md) covers.

## Consequences

- The cap sits far above legitimate use. The largest of 22,208 real Bash
  commands was 17,605 characters, and the guard evaluates 4 MB in
  about 0.15 s on an Apple silicon Mac.
- The ask ends the pipeline. No detector runs on the argument, so a secret in
  it gets an ask rather than D3's deny.
- The stage runs after the allowlist, so the bypass and the owner's own
  approvals still outrank it. It runs before the prefilter, so a cheap early
  allow cannot wave an unscannable argument through.
- Under the bound, D3 still asks about a body too long for it to read in full
  that goes to a host the project has not used.

## Evidence

- `too_large()` and its place in `STAGES` in `src/core.rs`.
- `max_scanned_arg_bytes` in `src/config.rs`.
- Crashers C1 and C2 in `tests/fixtures/decisions/crashers.json`.
- `ask_on_unread_body()` in `src/detectors/d3.rs`, and `d3_scan_cap_bytes`.
  The unread-body rows in `tests/fixtures/decisions/self-security.json` send an
  MCP call's `body`. A web fetch's prompt goes to the model that reads the
  page, not to the host, though D3 reads it as a body today (#76). To an
  allowlisted host, the MCP call goes to the judge, since a body makes it
  consequential.
