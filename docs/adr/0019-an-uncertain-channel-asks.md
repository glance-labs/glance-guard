# An uncertain channel asks

D3 has to know whether a command opens a network connection before it can
call a credential in that command an exfiltration. For a network-capable tool,
it keeps a list of the subcommands that do. That list can never be complete.
`git` alone has over a hundred subcommands, plus porcelain that ships per
machine. An unrecognized subcommand is therefore a guess. Denying on the guess
cost seven B-corpus cases, and an ask costs one keystroke. We decided that
when D3 cannot tell whether a channel reaches the network, it asks rather than
denies.

## Consequences

- A subcommand missing from the list costs the owner a prompt, not a false
  block.
- Adding a subcommand to the list turns its ask into a deny. Add only one that
  certainly opens a connection.

## Evidence

- `connects()` in `src/shell/egress.rs`.
- `ask()` in `src/detectors/d3.rs`.
