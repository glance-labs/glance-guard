//! The harnesses the guard runs in: each one's payload, answer, install and status.
//!
//! Everything that is true of one harness lives in that harness's module. A new
//! harness is a module and an entry in [`HARNESSES`]. `guard status` reads Claude
//! Code alone until a second harness has a status of its own. Nothing here judges
//! a call.

mod claude_code;
mod json;

pub(crate) use claude_code::{EnvValue, MOST_NAMES, NOT_CHECKED, Status, Unreadable};

use crate::call::{Call, CallKind, Decision, Origin, Verdict};
use crate::config::Config;
use crate::install::{Installed, Uninstalled};
use crate::machine::Machine;
use crate::text;
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Harness {
    ClaudeCode,
}

/// Every harness the guard supports, in the order `guard install` and `status` take them.
pub(crate) const HARNESSES: [Harness; 1] = [Harness::ClaudeCode];

impl Harness {
    /// Registers this binary as the harness's hook. With `managed`, for every user of
    /// the machine.
    pub(crate) fn install(self, machine: &Machine, managed: bool) -> Result<Installed, String> {
        match self {
            Self::ClaudeCode => claude_code::install(machine, managed),
        }
    }

    /// Removes the guard's own hook from the harness's settings, and nothing else.
    pub(crate) fn uninstall(self, machine: &Machine, managed: bool) -> Result<Uninstalled, String> {
        match self {
            Self::ClaudeCode => claude_code::uninstall(machine, managed),
        }
    }

    /// Whether this process runs inside one of the harness's sessions: the harness sets
    /// these in the tools it starts.
    pub(crate) fn in_session(self, machine: &Machine) -> bool {
        match self {
            Self::ClaudeCode => {
                machine.var("CLAUDECODE") == Some("1")
                    || machine.var("CLAUDE_CODE") == Some("1")
                    || machine.var("CLAUDE_TOOL_USE_ID").is_some()
            }
        }
    }

    /// The guard's hooks in the harness's settings that `install` writes, the one that
    /// counts first: each one's program, and what its command passes besides `hook`.
    fn installed_hooks(self, machine: &Machine) -> Vec<(String, Vec<String>)> {
        match self {
            Self::ClaudeCode => claude_code::installed_hooks(machine),
        }
    }
}

/// The call in a hook's payload and the harness that sent it, or `None` when there is
/// no call to check.
pub(crate) fn call(payload: &[u8], config: &Config) -> Option<(Call, Harness)> {
    let Value::Object(input) = json::parse(&String::from_utf8_lossy(payload))? else {
        return None;
    };
    Some((claude_code::call(input, config)?, Harness::ClaudeCode))
}

/// What the hook prints: nothing for an allow, so that the harness's own permission
/// flow runs (ADR-0001).
pub(crate) fn answer(verdict: &Verdict, harness: Harness) -> Option<String> {
    if verdict.decision == Decision::Allow {
        return None;
    }
    let answer = match harness {
        Harness::ClaudeCode => claude_code::answer(verdict),
    };
    Some(format!("{answer}\n"))
}

/// The guard's hooks in every harness's settings, the hook that counts first.
pub(crate) fn installed_hooks(machine: &Machine) -> Vec<(String, Vec<String>)> {
    HARNESSES
        .iter()
        .flat_map(|harness| harness.installed_hooks(machine))
        .collect()
}

/// [`installed_hooks`]' first: the guard hook that counts.
pub(crate) fn installed_hook(machine: &Machine) -> Option<(String, Vec<String>)> {
    installed_hooks(machine).into_iter().next()
}

/// Whether Claude Code will call the guard from `cwd`, with its symlinks resolved.
pub(crate) fn claude_code_status(machine: &Machine, cwd: &str) -> Status {
    claude_code::status(machine, cwd)
}

/// The text at `key`, or `""` when there is none.
fn text<'a>(input: &'a Map<String, Value>, key: &str) -> &'a str {
    input.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Who made the call. Only a subagent's call has these, and one without the other
/// names nobody.
fn origin(input: &Map<String, Value>) -> Origin {
    match [text(input, "agent_id"), text(input, "agent_type")] {
        ["", _] | [_, ""] => Origin::Parent,
        [agent_id, agent_type] => Origin::Subagent {
            agent_id: agent_id.to_owned(),
            agent_type: agent_type.to_owned(),
        },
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
