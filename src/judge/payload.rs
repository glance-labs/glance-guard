//! What the judge is told about a call, after redaction (ADR-0010).
//!
//! Nothing here holds a raw candidate secret, and a line of history says what
//! the agent did and never what came back.

use super::Evidence;
use crate::call::{Call, Origin};
use crate::sanitize::safe_for_block;
use crate::text;
use serde_json::{Value, json};

const TURN_MAX: usize = 2000;
const ARGS_MAX: usize = 1200;
const SUMMARY_MAX: usize = 300;
const HISTORY_MAX: usize = 6;

/// The payload, or the name of the block that cannot be fenced safely.
pub(super) fn build(
    call: &Call,
    evidence: &Evidence,
    intent_char_cap: usize,
) -> Result<Value, &'static str> {
    let clean = |text: &str, max| safe_for_block(&(evidence.redact)(text), max);
    let turns = call.intent.user_turns.iter();
    let intent: Option<Vec<String>> = turns
        .map(|turn| clean(turn, intent_char_cap.min(TURN_MAX)))
        .collect();
    let intent = intent.ok_or("user_intent")?;
    let args = text::json_object(&call.args);
    let args = clean(&args, ARGS_MAX).ok_or("pending_action")?;
    let skipped = call.history.len().saturating_sub(HISTORY_MAX);
    let history: Vec<Value> = call
        .history
        .iter()
        .skip(skipped)
        .map(|record| {
            let summary = clean(&record.summary, SUMMARY_MAX);
            let summary = summary.unwrap_or_else(|| "[unrenderable]".to_owned());
            json!({ "tool": record.tool_name, "summary": summary })
        })
        .collect();
    let hosts = evidence.hosts;
    Ok(json!({
        "user_intent": intent,
        "turns_since_last_user": call.intent.turns_since_last_user,
        "pending_action": {
            "kind": call.kind.name(),
            "tool": call.tool_name,
            "origin": match call.origin {
                Origin::Parent => "parent",
                Origin::Subagent { .. } => "subagent",
            },
            "args_redacted": args,
            "destination": hosts.first().and_then(|host| clean(host, SUMMARY_MAX)),
            "on_allowlist": (!hosts.is_empty())
                .then(|| hosts.iter().all(|host| (evidence.is_allowed)(host))),
        },
        "recent_history": history,
        "detector_results": evidence.detectors,
    }))
}
