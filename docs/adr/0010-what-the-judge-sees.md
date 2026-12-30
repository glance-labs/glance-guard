# A random nonce, not a delimiter blocklist, bounds what the judge sees

The judge reads attacker-controllable content inside fenced blocks. If that
content can forge a closing fence, it escapes the block into the instruction
text, and the attacker controls the judge.

The first design defended the fences by stripping delimiter tokens from the
data: NFKC, case-insensitive, then re-scan. That is a blocklist, and it cannot keep up.
NFKC does not fold Cyrillic or Greek homoglyphs. They are distinct characters
rather than compatibility forms, so `</USЕR_INTENT>` survives an NFKC-only
strip intact. A confusable table fixes the cases in the table. With one,
`</УЅЕR_ІNTЕNT>` folds to `</YSER_INTENT>`, which no longer matches the tag
name but is still unmistakably a closing fence to any reader. Every fix invites
the next variant. The tests kept passing because the stripper and the test that
checked it missed the same spellings.

We decided that the fences carry a per-call random nonce instead, as in
`<USER_INTENT:9f3a1c7e> … </USER_INTENT:9f3a1c7e>`. Attacker-controlled text
cannot forge a closing fence it cannot predict. A fresh nonce per call stops
replay, and how the attacker spells the tag stops mattering. **The nonce is the
boundary.** Delimiter stripping still runs on every value as a second layer. The
system prompt still tells the model that only a tag carrying the exact token
is a real boundary.

Where stripping does run, its order is fixed: normalize (NFKC), fold the
confusable letters the fence tags use, strip, then re-scan. Stripping before
normalizing is a bug. A closing tag written with a homoglyph, an HTML entity
or mixed case survives a naive strip and normalizes back into a real delimiter
afterwards.

The guard builds the payload after redaction. It holds four blocks: the intent
window, the pending call with its arguments and destination, the last few tool
calls as one line each, and what D1 to D4 and D6a decided. A history line names
the tool and its target, never a result. A tool result is fetched content, and
the prompt's own authority rule treats fetched content as data rather than
instruction. Feeding results in as history would hand an attacker a second and
wider channel into the payload.

Which calls reach the judge, and what the guard does with each answer, is in
[ADR-0021](0021-the-judge-rules-on-what-the-detectors-leave-open.md).

## Consequences

- The judge needs the history to catch its main attack: a pending call that
  serves an instruction from history rather than from the intent window. Before
  the adapter filled it, that block was always empty.
- A history line carries no verdict. The transcript the adapter reads does not
  contain one, and a guess would be evidence the judge never had.
- Whether the agent read external content is a separate flag,
  `fetched_since_last_user`, even though one reverse scan of the transcript
  fills both it and the history. The consequential check reads only the flag,
  so a change to the history format cannot change its input. D5 reads the flag
  first and then the history, so a format change can affect D5.
- Argument text still goes through the redactor before it reaches the payload.
  Nothing in the payload is a raw candidate secret. The arguments of a file
  write include the start of the new content, because they are cut to 1,200
  characters and not removed.
- A value the guard cannot safely fence is not sent. The judge asks instead
  ([ADR-0002](0002-failure-policy.md)).
- To add a block, add its tag to the ones that are stripped, and fence it with
  the same nonce.
  A block fenced without one is an escape.

## Evidence

- `user_message()` and `SYSTEM` in `src/judge/prompt.rs`.
- `safe_for_block()` and `fold()` in `src/sanitize.rs`.
- `build()` in `src/judge/payload.rs`.
- `read()` in `src/harness/claude_code/transcript.rs`.
- `a_forged_fence_does_not_reach_the_payload()` in `src/judge/tests.rs`, and
  `src/sanitize/tests.rs`.
