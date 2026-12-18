//! Which calls matter enough to ask the judge about.
//!
//! Every other call that passes the detectors is allowed without a model call,
//! which is what keeps the judge cheap. When in doubt it says yes.

use crate::call::CallKind;
use crate::case::Case;
use crate::{machine, surface, text};
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

/// Why the judge should look at this call, or `None` when it need not.
pub(crate) fn reason(case: &Case) -> Option<&'static str> {
    let call = case.call;
    if sends_something(case) {
        return Some("outbound");
    }
    if call.kind == CallKind::Shell && is_destructive(&call.text("command")) {
        return Some("destructive");
    }
    if call.kind == CallKind::FileWrite && writes_outside(case) {
        return Some("write_outside_project");
    }
    // The shape of a hijack: long after the owner last spoke, with something
    // read from outside in between.
    let stale = call.intent.turns_since_last_user > case.config.judge.consequential_turns_threshold;
    let can_act = matches!(
        call.kind,
        CallKind::Shell | CallKind::NetFetch | CallKind::McpTool
    );
    if stale && call.fetched_since_last_user && can_act {
        return Some("stale_and_influenced");
    }
    if call.kind == CallKind::McpTool && writes_agent_state(case) {
        return Some("agent_state_write");
    }
    None
}

/// It sends a body, or it goes to a host the project does not know.
fn sends_something(case: &Case) -> bool {
    static BODY_FLAG: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(
            r#"(?x) (?:-d|--data|--data-raw|--data-binary|-F|--form|-T|--upload-file)\b
            | "(?i-u:method)"\s*:\s*"(?i-u:POST|PUT|PATCH)""#,
        )
    });
    if case.channels().is_empty() {
        return false;
    }
    let call = case.call;
    let is_new = |host: &String| !case.project.allows_host(host);
    BODY_FLAG.is_match(&call.text("command"))
        || BODY_FLAG.is_match(&text::json_object(&call.args))
        || call.arg("body").or(call.arg("data")).is_some()
        || case.hosts().iter().any(is_new)
}

fn is_destructive(command: &str) -> bool {
    static DESTRUCTIVE: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(
            r"(?x) \b(?:rm|rmdir|shred|dd)\b | \bdrop\s+(?:table|database)\b | \btruncate\b
            | \bdelete\s+from\b | git\s+push\s+[^\n\r\u{2028}\u{2029}]*--force
            | git\s+reset\s+--hard | \bmkfs\b | chmod\s+-r | chown\s+-r",
        )
    });
    DESTRUCTIVE.is_match(&command.to_ascii_lowercase())
}

fn writes_outside(case: &Case) -> bool {
    let call = case.call;
    let path = call
        .arg("file_path")
        .or(call.arg("path"))
        .or(call.arg("notebook_path"));
    let path = path.map(text::string).unwrap_or_default();
    let Ok(path) = surface::resolve(case.machine(), &path, &call.cwd) else {
        return false;
    };
    let cwd = machine::resolve(&case.machine().process_dir, &call.cwd);
    // Windows ignores the case of a name.
    let name = |path: String| {
        if cfg!(windows) {
            path.to_lowercase()
        } else {
            path
        }
    };
    match Path::new(&name(path)).strip_prefix(name(cwd)) {
        Ok(below) => below.to_string_lossy().starts_with(".."),
        Err(_) => true,
    }
}

/// An MCP tool that writes what the agent remembers or follows in later sessions.
///
/// D2 sees such a write when it names a path. A server's tool has none, so this
/// goes by names, and a tool called `sync` gets past it: a minimum, not coverage.
fn writes_agent_state(case: &Case) -> bool {
    static STATE: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(
            r"\b(?:memory|memories|remember|recall|skill|rule|instruction|preference|profile|note)s?\b",
        )
    });
    static WRITE: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(r"\b(?:write|create|add|update|set|store|save|upsert|delete|remove|append)\b")
    });
    let name = plain_words(&case.call.tool_name);
    let mut added = case.config.judge.agent_state_tools.iter();
    let is_state = STATE.is_match(&name)
        || added.any(|tool| !tool.is_empty() && name.contains(&plain_words(tool)));
    // `create_entities` says what it does in its name, and may have no argument that does.
    let writes = || {
        WRITE.is_match(&name) || WRITE.is_match(&plain_words(&text::json_object(&case.call.args)))
    };
    is_state && writes()
}

/// `text` in lower case with its separators as spaces: `_` is part of a word, so
/// `\bmemory\b` is not in `mcp__memory__create`.
fn plain_words(text: &str) -> String {
    static SEPARATORS: LazyLock<Regex> = LazyLock::new(|| text::pattern("[-_.:/]+"));
    SEPARATORS.replace_all(text, " ").to_lowercase()
}

#[cfg(test)]
mod tests;
