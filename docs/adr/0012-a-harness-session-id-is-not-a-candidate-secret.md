# A harness session identifier is not a candidate secret

D3 matches the owner's own secret values rather than patterns. That catches
the owner's actual secret and names the variable in the reason. It almost
never false-positives, because a random outbound call does not contain the
literal bytes of their database password. Candidate values live in memory
only and are never written to disk.

Because D3 gathers candidates by value, anything in the environment that
clears the entropy bar becomes one. `CLAUDE_CODE_SESSION_ID` holds a UUID,
which clears it, and the agent's scratchpad directory is named after that same
UUID. Every shell command touching a scratch file therefore carried a "secret"
value. D3 denied any such command that also mentioned an unfamiliar host,
reading it as exfiltration.

D3 matched a value exactly as specified. The error was calling the value a
secret. A session identifier names a conversation to a process on this machine.
It is not a bearer credential, and it grants nothing. The harness already
writes it into filesystem paths. We decided to exclude a short list of
harness-set identifiers by name. The list stays a list of names rather than a
rule such as a `_SESSION_ID$` suffix. In a web application a session id
often *is* a bearer token, so a suffix rule would stop protecting one. A name
joins the list only when the harness's own documentation says the harness sets
it and what the value is.

## What Claude Code's documentation says

- **The environment-variable reference**, https://code.claude.com/docs/en/env-vars,
  marks `CLAUDE_CODE_SESSION_ID`, `CLAUDE_CODE_BRIDGE_SESSION_ID` and
  `CLAUDE_CODE_REMOTE_SESSION_ID` "set automatically". It tells scripts to read
  the last two to link back to the session from pull request bodies and commit
  messages. That is how the value reaches a `gh pr create` body.
- The bridge id is in `session_` form, the same id as in the session's
  claude.ai/code URL. The remote id is in tagged `cse_` form. The URL shows it
  with `cse_` replaced by `session_`, so a script that pastes the variable
  writes the `cse_` form.
- **The self-hosted runner page**,
  https://code.claude.com/docs/en/self-hosted-environments-configuration, lists
  `CLAUDE_CODE_REMOTE_SESSION_ID` and `CLAUDE_CODE_REMOTE_SESSION_UUID` among
  the variables "the runner sets". The UUID is "the same session ID in
  canonical UUID form, for systems that key on UUIDs".

## Considered options

- **Exclude by prefix, or by prefix plus a session-shaped suffix.** Rejected.
  The same harness also sets `CLAUDE_CODE_SESSION_ACCESS_TOKEN` (a
  session-ingress JWT), `CLAUDE_CODE_SESSIONS_OAUTH_TOKEN` and
  `CLAUDE_CODE_OAUTH_TOKEN`. Either rule sits one word away from a bearer
  credential. It would also cover whatever the harness adds next without anyone
  reading what it is.

## Consequences

- A new harness identifier costs one line in the exclusion list. Reading the
  harness's documentation first is the price of that line. This ADR cites
  documentation for four of the ten names, and not for the others, such as
  `CLAUDE_PID`.
- `CLAUDE_CODE_MESSAGING_TOKEN` is deliberately absent. It is a token, so it
  stays a candidate, and D3 should still block it from leaving.
- A harness identifier the harness does not document stays a candidate
  secret. The first symptom of a new one is therefore a false deny rather than a
  leak.
- The exclusion is only about what counts as a secret. It does not exempt a
  host, a path or a tool, and no grant command writes it.

## Evidence

- `SESSION_NAMES` and `is_secret()` in `src/project/secrets.rs`.
- Cases B40 to B42 and A41 to A44 in `tests/fixtures/decisions/corpus.json`.
