//! Claude Code's side: its payload becomes a `Call`, and a verdict its answer.
//!
//! The only module that names a field of the payload or the transcript. Nothing
//! here judges a call.

mod json;
mod transcript;

use crate::call::{Call, CallKind, Decision, Origin, Verdict};
use crate::config::Config;
use crate::text;
use serde_json::{Map, Value, json};

const EVENT: &str = "PreToolUse";

/// The call in a hook's payload, or `None` when there is none to check.
pub(crate) fn call(payload: &[u8], config: &Config) -> Option<Call> {
    let Value::Object(mut input) = json::parse(&String::from_utf8_lossy(payload))? else {
        return None;
    };
    let args = input.remove("tool_input");
    let text = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or_default();
    if !["", EVENT].contains(&text("hook_event_name")) {
        return None;
    }
    let tool_name = input.get("tool_name")?.as_str()?;
    let kind = kind_of(tool_name);
    // Only a subagent's call has these. One without the other names nobody.
    let origin = match [text("agent_id"), text("agent_type")] {
        ["", _] | [_, ""] => Origin::Parent,
        [agent_id, agent_type] => Origin::Subagent {
            agent_id: agent_id.to_owned(),
            agent_type: agent_type.to_owned(),
        },
    };
    let transcript = transcript::read(text("transcript_path"), config);
    let mode = Some(text("permission_mode")).filter(|mode| !mode.is_empty());
    Some(Call {
        session_id: text("session_id").to_owned(),
        cwd: text("cwd").to_owned(),
        kind,
        tool_name: tool_name.to_owned(),
        args: arguments(args, kind),
        intent: transcript.intent,
        history: transcript.history,
        origin,
        permission_mode: mode.unwrap_or("default").to_owned(),
        tool_use_id: text("tool_use_id").to_owned(),
        fetched_since_last_user: transcript.fetched,
    })
}

/// What the hook prints: nothing for an allow, unless the owner gets a `notice`.
///
/// Claude Code reads a printed allow as an approval and skips its own prompt, so
/// the guard would approve every call it has no objection to (ADR-0001). A
/// `systemMessage` alone decides nothing.
pub(crate) fn answer(verdict: &Verdict, notice: Option<&str>) -> Option<String> {
    let mut answer = Map::new();
    if verdict.decision != Decision::Allow {
        let decision = json!({
            "hookEventName": EVENT,
            "permissionDecision": verdict.decision.name(),
            "permissionDecisionReason": verdict.reason,
        });
        answer.insert("hookSpecificOutput".to_owned(), decision);
    }
    if let Some(notice) = notice {
        answer.insert("systemMessage".to_owned(), notice.into());
    }
    (!answer.is_empty()).then(|| format!("{}\n", Value::Object(answer)))
}

fn kind_of(tool_name: &str) -> CallKind {
    match tool_name {
        "Bash" => CallKind::Shell,
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => CallKind::FileWrite,
        "Read" => CallKind::FileRead,
        "WebFetch" => CallKind::NetFetch,
        // `Task` is an older name of the same tool.
        "Agent" | "Task" => CallKind::Subagent,
        _ if tool_name.starts_with("mcp__") => CallKind::McpTool,
        _ => CallKind::Other,
    }
}

/// The tool's arguments, with text where a built-in tool takes text.
///
/// A detector finds nothing in a command that is a list, so one that is not text
/// is written out as JavaScript would.
fn arguments(input: Option<Value>, kind: CallKind) -> Map<String, Value> {
    let mut args = match input {
        Some(Value::Object(args)) => args,
        Some(Value::Null) | None => Map::new(),
        Some(other) => Map::from_iter([("input".to_owned(), other)]),
    };
    let names: &[&str] = match kind {
        CallKind::Shell => &["command"],
        CallKind::FileWrite => &["file_path", "path"],
        CallKind::NetFetch => &["url"],
        _ => &[],
    };
    // NotebookEdit names its file `notebook_path`. A call that names another path keeps
    // it, so a milder `notebook_path` never replaces it.
    if kind == CallKind::FileWrite
        && !names.iter().any(|name| args.contains_key(*name))
        && let Some(path) = args.get("notebook_path").cloned()
    {
        args.insert("file_path".to_owned(), path);
    }
    for name in names {
        if let Some(value) = args.get_mut(*name)
            && !value.is_string()
            && !value.is_null()
        {
            *value = Value::String(text::string(value).into_owned());
        }
    }
    args
}

#[cfg(test)]
mod tests;
