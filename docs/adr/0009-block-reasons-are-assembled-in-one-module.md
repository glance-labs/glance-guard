# One module assembles every block reason, in the third person

A reason reaches the agent through the same channel as tool output, and prompt
injection arrives through that channel too. Testing showed what that costs.
The agent reported a conversational, second-person reason ("You never asked
for this.") as a prompt-injection attempt embedded in tool output. It read the
guard's own block as the attack. A short prefixed reason ("[Glance] D4
bulk-egress: asking.") drew the same reading, and an offer to retry the
blocked call.

A prefix alone is not enough. A `deny` reason carries five elements in a fixed
order: the `[Glance]` token, the named rule, a sentence saying the text is a
local policy decision and not file or web content, an instruction not to retry
or route around the block but to report it with what the owner can do, and a
plain-language explanation for the human reading the transcript. Only one
module assembles them.

The agent is told to pass on what the owner can do because some harnesses show
the owner only the agent's reply. Cursor folds a blocked call into a line that
does not open, and in a run there the agent reported the block but left out the
grant command.

Watching a real terminal showed that an `ask` reason has a different reader.
Claude Code renders the reason inline in its confirmation dialog. There a
person answers yes or no in a cramped box in about two seconds. The
agent-directed boilerplate would bury what that person needs, so the order
reverses. What the call does leads, why that is a risk follows, and the mark
goes last. An ask can also say why it is raised rather than blocked, and what
the owner can run so it is not raised again.

What the call does names a D2 ask's file by its whole real path. A name as
written, such as `note.md` after a `cd`, does not tell that person where the
write lands. When the call may reach more than one place, the reason names each
one. Only where the guard cannot tell the directory, as after `cd "$X"`, does
the name stay as written.

The `[Glance]` token is the machine-readable contract. The emoji mark is
decoration. It is U+1F440 EYES, and on a deny the same codepoint followed by
U+1F534 LARGE RED CIRCLE. Both codepoints are in the
Emoji_Presentation set, so they render as emoji with no U+FE0F variation
selector.

## Consequences

- No other module may build a reason string. Nothing else may spell
  `[Glance]`. A reason written by hand is missing elements no test would catch.
- A terminal, log shipper or locale can strip an emoji. Anything downstream
  that has to recognize a Glance verdict matches the token, never the mark.
- A trailing U+FE0F is an extra zero-width character. Some renderers count it
  and some do not, which breaks column alignment in the `glance-guard log`
  card. Do not add one.
- The tests check that a reason avoids the second person. The builders do not,
  because a reason names hosts and tools from the call. A host named
  `you.example` once made the builder fail, and the failure allowed the call
  ([ADR-0002](0002-failure-policy.md)).
- Text quoted from the call itself is exempt from the second-person check. It
  is the agent's text, and memory notes say "you" constantly. The quote is
  labeled as quoted, cut to one short line, and cannot close its own quotes.
- Under `dontAsk` an ask becomes a deny, and the reason goes to the agent
  instead of a human. That reason is rebuilt as a deny from the ask's parts. It
  keeps what the call does, why that is a risk and what the owner can run, and
  says why nobody is asked. It leaves out the quote and why the call is raised
  rather than blocked, which would read as an allow
  ([ADR-0004](0004-an-ask-stays-an-ask.md)). So what the call does and why it
  is a risk are written to read right in a deny too.

## Evidence

- `deny()`, `ask()`, `Ask::text()` and `Ask::as_deny()` in `src/reason.rs`.
- `Judge::named()` in `src/detectors/d2/target.rs`.
- `TOKEN`, `MARK` and `MARK_DENY` in `src/reason.rs`.
- `every_reason_in_the_decision_cases_is_fit_for_its_reader()` and
  `a_deny_reason_opens_with_the_mark_and_carries_every_element()` in `src/reason/tests.rs`.
