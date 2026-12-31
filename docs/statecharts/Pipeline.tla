---- MODULE Pipeline ----
\* One tool call through the guard's pipeline, from the hook payload to the
\* answer Claude Code gets. src/hook.rs (run), src/core.rs (evaluate, offline,
\* with_d5, judge_d2_ask, judge_consequential), src/judge.rs.
VARIABLES phase, mode, key, objection, d5, matters, judged, large
vars == <<phase, mode, key, objection, d5, matters, judged, large>>

Ends == {"allowed", "asked", "denied", "noanswer"}

Init == /\ phase = "arrived"
        /\ mode \in {"default", "dontAsk"}   \* the call's permission_mode
        \* The judge is enabled and its key is set. A key set to "" counts as set:
        \* the judge then cannot answer, and asks.
        /\ key \in BOOLEAN
        /\ objection = "none" /\ d5 = "none" /\ matters = FALSE
        /\ judged = "none" /\ large = FALSE

\* waved_through (paused, disabled, or the tool allowlist) or the prefilter (a file read).
WavedThrough == phase = "arrived" /\ phase' = "allowed"
                /\ UNCHANGED <<mode, key, objection, d5, matters, judged, large>>
\* too_large past max_scanned_arg_bytes: its ask ends the stages, and D5 does
\* not run after it. A shell command past the parse caps is held like any other
\* ask, and is objection = "ask" below.
TooLarge == phase = "arrived" /\ phase' = "asked" /\ large' = TRUE
            /\ UNCHANGED <<mode, key, objection, d5, matters, judged>>
\* A panic caught in core with fail_open_on_guard_error (the default) is an
\* allow from Source::Error, which defers to the harness; so is run() printing
\* nothing after hook_timeout_ms (8 s by default).
GuardStops == phase = "arrived" /\ phase' = "noanswer"
              /\ UNCHANGED <<mode, key, objection, d5, matters, judged, large>>

\* The offline stages D2, D3, D4, D6a, D7, D1 and the consequential check, and
\* D5, which core runs after them. objection is what the offline stages hold:
\* "d2judge" is a D2 ask on a .claude/ class set to ask_judge and no other ask.
Detectors == phase = "arrived"
             /\ objection' \in {"none", "ask", "d2judge", "deny"}
             /\ d5' \in {"none", "ask", "deny"}
             /\ matters' \in BOOLEAN
             /\ phase' = (CASE objection' = "deny" -> "denied"
                            [] objection' = "none" -> "clear"
                            [] OTHER -> "objected")
             /\ UNCHANGED <<mode, key, judged, large>>

\* with_d5: a held ask yields only to D5's deny; a pass takes its ask or deny.
D5Denies == phase \in {"objected", "clear"} /\ d5 = "deny" /\ phase' = "denied"
            /\ UNCHANGED <<mode, key, objection, d5, matters, judged, large>>
D5Asks == phase = "clear" /\ d5 = "ask" /\ phase' = "asked"
          /\ UNCHANGED <<mode, key, objection, d5, matters, judged, large>>
\* An ask stays an ask (ADR-0004). D5's ask or the lack of a key keeps a
\* judge-route D2 ask from the judge: judge_d2_ask returns it as it is.
HoldAsk == phase = "objected" /\ d5 /= "deny"
           /\ ~(objection = "d2judge" /\ d5 = "none" /\ key)
           /\ phase' = "asked"
           /\ UNCHANGED <<mode, key, objection, d5, matters, judged, large>>
ToWriteJudge == phase = "objected" /\ objection = "d2judge" /\ d5 = "none" /\ key
                /\ phase' = "judgingwrite"
                /\ UNCHANGED <<mode, key, objection, d5, matters, judged, large>>
\* Only the judge's allow changes D2's answer; a deny, an ask or a failure leave the ask.
WriteJudged == phase = "judgingwrite" /\ judged' \in {"allow", "deny", "ask", "down"}
               /\ phase' = (IF judged' = "allow" THEN "allowed" ELSE "asked")
               /\ UNCHANGED <<mode, key, objection, d5, matters, large>>
\* Not consequential, or the judge is skipped (no key, or disabled).
Unjudged == phase = "clear" /\ d5 = "none" /\ (~matters \/ ~key) /\ phase' = "allowed"
            /\ UNCHANGED <<mode, key, objection, d5, matters, judged, large>>
ToJudge == phase = "clear" /\ d5 = "none" /\ matters /\ key /\ phase' = "judging"
           /\ UNCHANGED <<mode, key, objection, d5, matters, judged, large>>
\* "down": unreachable, an empty key, a malformed reply, unsafe input, or past
\* judge.timeout_ms.
Judged == phase = "judging" /\ judged' \in {"allow", "deny", "ask", "down"}
          /\ phase' = (CASE judged' = "allow" -> "allowed"
                         [] judged' = "deny" -> "denied"
                         [] OTHER -> "asked")
          /\ UNCHANGED <<mode, key, objection, d5, matters, large>>
Done == phase \in Ends /\ UNCHANGED vars

Next == WavedThrough \/ TooLarge \/ GuardStops \/ Detectors \/ D5Denies \/ D5Asks
        \/ HoldAsk \/ ToWriteJudge \/ WriteJudged \/ Unjudged \/ ToJudge \/ Judged \/ Done

\* What Claude Code receives. ask_policy turns an ask into a deny under dontAsk.
Answer == CASE phase = "allowed" -> "allow"
            [] phase = "denied" -> "deny"
            [] phase = "asked" -> (IF mode = "dontAsk" THEN "deny" ELSE "ask")
            [] OTHER -> "none"
AtEnd == phase \in Ends

\* The owner's rules (docs/SPEC.md, Pipeline).
\* A deny from a detector or from D5 is the answer.
DenyIsFinal == AtEnd /\ (objection = "deny" \/ d5 = "deny") => Answer = "deny"
\* An ask stays an ask: no later stage turns it into an allow (ADR-0004).
AnAskIsNeverAllowed == AtEnd /\ (objection = "ask" \/ d5 = "ask" \/ large) => Answer /= "allow"
\* Only the judge's allow clears D2's ask on a file it leaves to the judge (ADR-0021).
OnlyTheJudgeClearsAWrite == AtEnd /\ objection = "d2judge" /\ Answer = "allow" => judged = "allow"
\* The judge rules only on what every detector let through.
JudgeCannotOverrule == judged /= "none" => (objection \in {"none", "d2judge"} /\ d5 = "none")
\* A missing key never turns an allowed call into a blocked one.
NoKeyAddsNoBlock == AtEnd /\ ~key /\ objection = "none" /\ d5 = "none" /\ ~large
                    => Answer \in {"allow", "none"}
\* Under dontAsk, the owner is never asked (ADR-0004).
DontAskNeverAsks == AtEnd /\ mode = "dontAsk" => Answer /= "ask"
====
