//! Cursor's payloads, and the answer it reads.
//!
//! A shell command comes through `beforeShellExecution`, where Cursor shows an
//! ask. An MCP call comes through `beforeMCPExecution`, and every other tool
//! through `preToolUse`. There Cursor refuses an ask and drops its reason, so the
//! core makes that ask a deny.

mod install;

pub(crate) use install::Status as CursorStatus;
pub(super) use install::{install, installed_hooks, status, uninstall};

use super::{arguments, json, origin, text};
use crate::call::{Call, CallKind, IntentWindow, Verdict};
use serde_json::{Map, Value, json};

/// The events the guard reads.
const EVENTS: [&str; 3] = ["beforeShellExecution", "beforeMCPExecution", "preToolUse"];

/// Whether this payload is one of Cursor's that the guard reads.
pub(super) fn sent(input: &Map<String, Value>) -> bool {
    EVENTS.contains(&text(input, "hook_event_name"))
}

/// ponytail: no transcript is read, so the judge sees no intent and D5 no history
/// (#164).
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
            (CallKind::McpTool, name, args, false)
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
        // An edit reaches the hook as the `Write` of the whole file, unless the owner
        // makes StrReplace and EditNotebook raise hooks of their own.
        "Write" | "Delete" | "StrReplace" | "EditNotebook" => CallKind::FileWrite,
        "Read" => CallKind::FileRead,
        "Fetch" | "WebFetch" => CallKind::NetFetch,
        "Task" => CallKind::Subagent,
        _ => CallKind::Other,
    }
}

/// A deny or an ask, as Cursor reads it.
pub(super) fn answer(verdict: &Verdict) -> Value {
    json!({
        "permission": verdict.decision.name(),
        "user_message": verdict.reason,
        "agent_message": verdict.reason,
    })
}
