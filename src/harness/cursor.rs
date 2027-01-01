//! Cursor: its payloads and the answer it reads, its hooks file, and its agent's shells.
//!
//! A shell command comes through `beforeShellExecution`, where Cursor shows an
//! ask. An MCP call comes through `beforeMCPExecution`, and every other tool
//! through `preToolUse`. There Cursor refuses an ask and drops its reason, so the
//! core makes that ask a deny.

mod install;
mod status;

pub(super) use install::{found, install, installed_hooks, managed_hook_file, uninstall};
pub(super) use status::status;

use super::transcript::{self, Dialect, field};
use super::{Harness, json, origin, text};
use crate::call::{Call, CallKind, Source, Verdict, arguments};
use crate::config::Config;
use crate::machine::Machine;
use serde_json::{Map, Value, json};
use std::path::Path;

/// The events the guard reads.
const EVENTS: [&str; 3] = ["beforeShellExecution", "beforeMCPExecution", "preToolUse"];

/// `{}`, no decision: Cursor logs a hook that prints nothing as one that failed.
pub(super) const NO_OPINION: Option<&str> = Some("{}");

/// Cursor sets this in every shell its agent starts.
pub(super) fn in_session(machine: &Machine) -> Option<&'static str> {
    (machine.var("CURSOR_AGENT") == Some("1")).then_some("CURSOR_AGENT")
}

/// Whether Cursor runs Claude Code's user hook. Cursor takes the hooks in
/// `~/.claude/settings.json` alone, not the managed ones or those in a folder that
/// `CLAUDE_CONFIG_DIR` names. Its own managed hook replaces them.
pub(super) fn runs_claude_codes_hook(machine: &Machine) -> bool {
    let hook_count = Harness::ClaudeCode.installed_hooks(machine).len();
    let is_managed = Harness::ClaudeCode.managed_hook_file(machine).is_some();
    managed_hook_file(machine).is_none()
        && machine.var("CLAUDE_CONFIG_DIR").is_none()
        && hook_count > usize::from(is_managed)
}

/// Cursor also runs Claude Code's hook, which `--harness cursor` does not rewrite.
pub(super) fn reinstall_flag(machine: &Machine, arguments: &[String]) -> &'static str {
    let mut own_hooks = installed_hooks(machine).into_iter();
    match own_hooks.any(|(_, own)| own == arguments) {
        true => " --harness cursor",
        false => "",
    }
}

/// Whether this payload is one of Cursor's that the guard reads.
pub(super) fn sent(input: &Map<String, Value>) -> bool {
    EVENTS.contains(&text(input, "hook_event_name"))
}

const DIALECT: Dialect = Dialect { owner, kind_of };

pub(super) fn call(mut input: Map<String, Value>, config: &Config) -> Option<Call> {
    let (kind, tool_name, args, can_ask) = match text(&input, "hook_event_name") {
        "beforeShellExecution" => {
            let command = input.remove("command").unwrap_or_default();
            let args = json!({ "command": command });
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
            // `beforeShellExecution` and `beforeMCPExecution` answer these.
            if tool == "Shell" || tool.starts_with("MCP:") {
                return None;
            }
            (kind_of(&tool), tool, input.remove("tool_input"), false)
        }
        _ => return None,
    };
    // A hook that has no `cwd` runs in the workspace.
    let root = || input.get("workspace_roots")?.get(0)?.as_str();
    let cwd = Some(text(&input, "cwd")).filter(|cwd| !cwd.is_empty());
    let path = owners_transcript(text(&input, "transcript_path"));
    let transcript = transcript::read(&path, config, &DIALECT);
    Some(Call {
        session_id: text(&input, "conversation_id").to_owned(),
        cwd: cwd.or_else(root).unwrap_or_default().to_owned(),
        kind,
        tool_name,
        args: arguments(args, kind),
        intent: transcript.intent,
        history: transcript.history,
        origin: origin(&input),
        permission_mode: "default".to_owned(),
        can_ask,
        tool_use_id: text(&input, "tool_use_id").to_owned(),
        fetched_since_last_user: transcript.fetched,
    })
}

/// A subagent's transcript opens with its parent agent's prompt as the query, so
/// the owner's words are in the parent's: `<id>/subagents/<sub>.jsonl` is `<id>/<id>.jsonl`.
fn owners_transcript(path: &str) -> String {
    let subagents = Path::new(path)
        .parent()
        .filter(|dir| dir.ends_with("subagents"));
    let parent = subagents.and_then(Path::parent);
    match parent.and_then(|dir| Some((dir, dir.file_name()?.to_str()?))) {
        Some((dir, id)) => dir
            .join(format!("{id}.jsonl"))
            .to_string_lossy()
            .into_owned(),
        None => path.to_owned(),
    }
}

/// Cursor's names, as `preToolUse` and the transcript give them.
fn kind_of(tool_name: &str) -> CallKind {
    match tool_name {
        "Shell" => CallKind::Shell,
        // An edit reaches the hook as the `Write` of the whole file, unless the owner
        // makes StrReplace and EditNotebook raise hooks of their own.
        "Write" | "Delete" | "StrReplace" | "EditNotebook" => CallKind::FileWrite,
        "Read" => CallKind::FileRead,
        "Fetch" | "WebFetch" => CallKind::NetFetch,
        "Task" => CallKind::Subagent,
        _ => CallKind::Other,
    }
}

/// The owner's words, in the `<user_query>` that Cursor wraps them in. A user line
/// without one is text that Cursor added, such as its list of tools. The query
/// ends the line, after attached files that may hold a `<user_query>` of their own.
fn owner(entry: &Value) -> Option<String> {
    if *field(entry, "role") != "user" {
        return None;
    }
    let said = transcript::text(field(entry, "content"));
    let said = crate::text::trim(&said).strip_suffix("</user_query>")?;
    let (_, query) = said.rsplit_once("<user_query>")?;
    Some(crate::text::trim(query).to_owned())
}

/// The deny for a call when the hook's own command is broken. Cursor also blocks on
/// the hook's exit 2, but this is how the hook blocks any other call.
pub(super) fn refusal(reason: String) -> String {
    answer(&Verdict::deny(Source::Prefilter, reason)).to_string()
}

/// A deny or an ask, as Cursor reads it.
pub(super) fn answer(verdict: &Verdict) -> Value {
    json!({
        "permission": verdict.decision.name(),
        "user_message": verdict.reason,
        "agent_message": verdict.reason,
    })
}
