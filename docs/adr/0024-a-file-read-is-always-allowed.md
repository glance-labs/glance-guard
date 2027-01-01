# A file read is always allowed

Agents read files constantly, and the owner's task often needs the agent to read
`.env`. A read changes nothing and sends nothing off the machine. We decided
that the guard allows every call to the harness's file-reading tool before any
detector runs. The detectors check the calls that come after the read, such as
one that sends a secret out or writes to the control surface.

## Consequences

- When the agent reads a secret, the guard does not ask the owner and does not
  log a near-miss.
- A file can hold instructions aimed at the agent. The guard does not look for
  them in the file. It checks the calls the agent makes afterwards.
- A read through a shell command, such as `cat .env`, is a shell call, so the
  detectors do check it.

## Evidence

- `file_read()` in `src/core.rs`.
- Cases B1 and B7 in `tests/fixtures/decisions/corpus.json`.
