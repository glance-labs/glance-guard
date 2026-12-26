//! Cursor's payloads, and the answer it reads.
//!
//! A shell command and an MCP call each come through a hook of their own, where
//! Cursor shows an ask. Every other tool comes through `preToolUse`, where Cursor
//! refuses an ask and drops its reason, so the core makes that ask a deny.

use super::{arguments, json, origin, text};
use crate::call::{Call, CallKind, Decision, IntentWindow, Verdict};
use serde_json::{Map, Value, json};

/// ponytail: no transcript is read, so the judge sees no intent and D5 no history.
/// Cursor's transcript format is not documented; read it once it is.
pub(super) fn call(mut input: Map<String, Value>) -> Option<Call> {
    let (kind, tool_name, args, can_ask) = match text(&input, "hook_event_name") {
        "beforeShellExecution" => {
            let command = input.remove("command").unwrap_or_default();
            let args = Value::Object(Map::from_iter([("command".to_owned(), command)]));
            (CallKind::Shell, "Shell".to_owned(), Some(args), true)
        }
        "beforeMCPExecution" => {
            let name = format!(
                "mcp__{}__{}",
                text(&input, "mcp_server_name"),
                text(&input, "tool_name")
            );
            // Here the arguments are JSON in a string.
            let args = input.remove("tool_input").map(|args| match &args {
                Value::String(json) => json::parse(json).unwrap_or(args),
                _ => args,
            });
            (CallKind::McpTool, name, args, true)
        }
        "preToolUse" => {
            let tool = input.get("tool_name")?.as_str()?.to_owned();
            // Their own hooks answer these, where an ask stays an ask.
            if tool == "Shell" || tool.starts_with("MCP:") {
                return None;
            }
            (kind_of(&tool), tool, input.remove("tool_input"), false)
        }
        _ => return None,
    };
    // A hook that has no `cwd` runs in the workspace.
    let root = || {
        input
            .get("workspace_roots")?
            .get(0)?
            .as_str()
            .map(str::to_owned)
    };
    let cwd = Some(text(&input, "cwd").to_owned()).filter(|cwd| !cwd.is_empty());
    Some(Call {
        session_id: text(&input, "conversation_id").to_owned(),
        cwd: cwd.or_else(root).unwrap_or_default(),
        kind,
        tool_name,
        args: arguments(args, kind),
        intent: IntentWindow::default(),
        history: Vec::new(),
        origin: origin(&input),
        permission_mode: "default".to_owned(),
        can_ask,
        tool_use_id: text(&input, "tool_use_id").to_owned(),
        fetched_since_last_user: false,
    })
}

/// Cursor's names, as `preToolUse` gives them.
fn kind_of(tool_name: &str) -> CallKind {
    match tool_name {
        // Its edit tools take the model's names, and an older model's spell them so.
        "Write" | "Delete" | "StrReplace" | "MultiStrReplace" | "MultiEdit" | "EditNotebook"
        | "ApplyPatch" | "write" | "search_replace" | "edit_notebook" => CallKind::FileWrite,
        "Read" => CallKind::FileRead,
        "Fetch" | "WebFetch" => CallKind::NetFetch,
        "Task" => CallKind::Subagent,
        _ => CallKind::Other,
    }
}

/// The verdict in Cursor's answer. An allow is `{}`, which Cursor reads as no
/// opinion. It would log no output as a hook that failed (ADR-0001).
pub(super) fn answer(verdict: &Verdict) -> Value {
    if verdict.decision == Decision::Allow {
        return json!({});
    }
    json!({
        "permission": verdict.decision.name(),
        "user_message": verdict.reason,
        "agent_message": verdict.reason,
    })
}
