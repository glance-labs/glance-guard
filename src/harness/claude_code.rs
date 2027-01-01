//! Claude Code: its `PreToolUse` payload and the answer it reads, and its settings.

mod install;
mod status;
mod transcript;

pub(super) use install::{found, install, installed_hooks, managed_hook_file, uninstall};
pub(super) use status::status;

use super::{origin, text};
use crate::call::{Call, CallKind, Decision, Verdict, arguments};
use crate::config::Config;
use crate::machine::Machine;
use serde_json::{Map, Value, json};

const EVENT: &str = "PreToolUse";

/// Nothing: Claude Code reads a printed allow as an approval (ADR-0001).
pub(super) const NO_OPINION: Option<&str> = None;

/// Whether this payload is Claude Code's. One that names no event is.
pub(super) fn sent(input: &Map<String, Value>) -> bool {
    ["", EVENT].contains(&text(input, "hook_event_name"))
}

/// The call in Claude Code's payload.
pub(super) fn call(mut input: Map<String, Value>, config: &Config) -> Option<Call> {
    let args = input.remove("tool_input");
    let text = |key: &str| text(&input, key);
    let tool_name = input.get("tool_name")?.as_str()?;
    let kind = kind_of(tool_name);
    let transcript = super::transcript::read(text("transcript_path"), config, &transcript::DIALECT);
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
        can_ask: true,
        tool_use_id: text("tool_use_id").to_owned(),
        fetched_since_last_user: transcript.fetched,
    })
}

/// A deny or an ask, as `hookSpecificOutput`, and the owner's notice, as a
/// `systemMessage`, which decides nothing.
pub(super) fn answer(verdict: &Verdict, notice: Option<String>) -> Option<Value> {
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
    (!answer.is_empty()).then_some(Value::Object(answer))
}

/// Claude Code sets one of these in every tool it starts.
pub(super) fn in_session(machine: &Machine) -> Option<&'static str> {
    let set = |name: &&str| match *name {
        "CLAUDE_TOOL_USE_ID" => machine.var(name).is_some(),
        _ => machine.var(name) == Some("1"),
    };
    ["CLAUDECODE", "CLAUDE_CODE", "CLAUDE_TOOL_USE_ID"]
        .into_iter()
        .find(set)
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
