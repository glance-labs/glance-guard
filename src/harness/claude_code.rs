//! Claude Code: its `PreToolUse` payload and the answer it reads, and its settings.

mod install;
mod transcript;

pub(crate) use install::{EnvValue, MOST_NAMES, NOT_CHECKED, Status, Unreadable};
pub(super) use install::{install, installed_hooks, status, uninstall};

use super::{arguments, json, origin, text};
use crate::call::{Call, CallKind, Verdict};
use crate::config::Config;
use crate::machine::Machine;
use serde_json::{Map, Value, json};

const EVENT: &str = "PreToolUse";

/// The call in Claude Code's payload. One that names no event is Claude Code's.
pub(super) fn call(mut input: Map<String, Value>, config: &Config) -> Option<Call> {
    if !["", EVENT].contains(&text(&input, "hook_event_name")) {
        return None;
    }
    let args = input.remove("tool_input");
    let text = |key: &str| text(&input, key);
    let tool_name = input.get("tool_name")?.as_str()?;
    let kind = kind_of(tool_name);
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
        origin: origin(&input),
        permission_mode: mode.unwrap_or("default").to_owned(),
        tool_use_id: text("tool_use_id").to_owned(),
        fetched_since_last_user: transcript.fetched,
    })
}

/// The deny or ask as `hookSpecificOutput`. An allow is never printed: Claude Code
/// reads a printed allow as an approval (ADR-0001).
pub(super) fn answer(verdict: &Verdict) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": EVENT,
            "permissionDecision": verdict.decision.name(),
            "permissionDecisionReason": verdict.reason,
        },
    })
}

/// Claude Code sets one of these in every tool it starts.
pub(super) fn in_session(machine: &Machine) -> bool {
    machine.var("CLAUDECODE") == Some("1")
        || machine.var("CLAUDE_CODE") == Some("1")
        || machine.var("CLAUDE_TOOL_USE_ID").is_some()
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
