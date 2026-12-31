# An ask that Cursor cannot show is a deny

Cursor shows an ask only from `beforeShellExecution`, the hook for shell
commands. An MCP call comes through `beforeMCPExecution`, and every other tool,
a file write or a delete among them, through `preToolUse`. Its documentation
says an ask from `preToolUse` is accepted but not enforced. In practice Cursor
refuses the call from either hook with its own message, and the guard's reason
is dropped.

We decided that an ask the harness cannot show becomes a deny, with the guard's
reason, as an ask under `dontAsk` does
([ADR-0004](0004-an-ask-stays-an-ask.md)). A shell command comes through its
own hook, where an ask stays an ask. Cursor sends a shell command to
`preToolUse` too, and there the guard answers that it has no opinion. We
rejected two alternatives:

- **Sending the ask anyway.** It ends in the same refusal, without the reason,
  so neither the owner nor the agent learns which rule stopped the call. A
  Cursor that learns to ask would show it, but nothing says when, and a later
  Cursor that read an unknown answer as an allow would let the call through.
- **Reading the ask as an allow.** Every ask-only rule would then do nothing
  for Cursor's writes, which is the bypass ADR-0004 exists to prevent.

## Consequences

- A write that asks under Claude Code is blocked under Cursor. That covers a
  write outside the working directory
  ([ADR-0014](0014-outside-the-cwd-a-verdict-softens-to-an-ask.md)), a git hook
  ([ADR-0013](0013-a-git-hook-write-asks.md)) and an argument too large to scan
  ([ADR-0018](0018-an-argument-too-large-to-scan-asks.md)). The owner can make
  the change themselves, or grant it with `allow-write`.
- The agent reads the deny's reason, so it is built as under `dontAsk`: it
  opens as a deny, gives what the call does and why that is a risk, and says
  that the harness could not ask. The owner does not see that reason: Cursor
  folds the blocked call into a line that does not open, so the owner learns of
  the block only from the agent's reply.
- A shell ask shows in Cursor's own approval card as plain text on one line,
  after "Hook requested approval:". The card renders no Markdown and drops line
  breaks.
- When Cursor shows an ask from `preToolUse`, the adapter can mark those calls
  as able to ask, and this conversion stops for them.

## Evidence

- Cursor's hooks page, read on 26 December 2026 at
  https://docs.grok.com/build/agents-window/hooks, where cursor.com/docs now
  leads: "`"ask"` is accepted by the schema but not enforced for `preToolUse`
  today."
- Cursor 3.36.4, its bundled `cursor-agent-exec` and agent-host daemon: an ask
  from `preToolUse` or `beforeMCPExecution` ends in "The tool didn't run: a
  <hook> hook asked for approval, which this host's hooks can't do yet."
  Only a `preToolUseAsk: "forcesPrompt"` policy, for the Shell tool alone, would
  show it, and nothing in the app sets one.
- The same bundle shows a deny's `user_message` in the call's result and hands
  the agent "<action> was blocked by a hook: <user_message>", followed by "Agent
  note: Do not suggest workarounds to the blocked tool."
- A run in Cursor 3.36.4 on 28 December 2026: a shell write to `AGENTS.md`
  showed the guard's ask in the approval card, and a file-edit write to it and
  one under `.cursor/rules/` were blocked, with the reason only in the agent's
  reply.
- `ask_policy()` in `src/core.rs` and `Ask::as_deny()` in `src/reason.rs`.
- `call()` in `src/harness/cursor.rs` sets `can_ask`.
- `an_ask_the_harness_cannot_show_is_a_deny_worded_as_one()` in
  `src/core/tests.rs`, and
  `every_other_tool_comes_through_pre_tool_use_where_cursor_cannot_ask()` in
  `src/harness/tests/cursor.rs`.
