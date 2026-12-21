# Lessons already paid for

**Run the corpus on macOS, Linux *and* Windows before claiming a catch rate. Verified in
one environment is not verified.** D2 was silently disabled for symlinked
project paths: the target was resolved to its real path and the working
directory was not, so on macOS `/var/folders` and `/private/var/folders` looked
like different projects, and four A-corpus attacks resolved to `allow`. It was
invisible on Linux. Resolve both sides of every path comparison.

**Any new CLI verb that grants an exemption is an attack surface, and needs the
same treatment as `allow-write`.** `glance-guard allow-write` was invocable by
the agent itself as a Bash call, which is not a write verb, so it bypassed every
deterministic rule. D2 "channel 0" and the `CLAUDECODE` check are not enough on
their own: an agent can unset the variable, and start the CLI in ways D2 does
not parse. The CLI's terminal check and D2's text check cover those (ADR-0029).
