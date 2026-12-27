//! The hosts the guard runs in: each one's payload, answer, install and status.
//!
//! Everything that is true of one host lives in that host's module. A new host is
//! a module and an entry in [`HOSTS`]. Nothing here judges a call.

mod claude_code;
mod cursor;
mod json;

pub(crate) use claude_code::{EnvValue, MOST_NAMES, NOT_CHECKED, Status, Unreadable};
pub(crate) use cursor::CursorStatus;

use crate::call::{Call, CallKind, Decision, Origin, Verdict};
use crate::config::Config;
use crate::install::{Installed, Uninstalled};
use crate::machine::Machine;
use crate::text;
use serde_json::{Map, Value};

/// The host that sent a payload, which is the one its answer goes back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Host {
    ClaudeCode,
    Cursor,
}

/// Every host the guard installs into, in the order `guard install` and `status`
/// take them.
pub(crate) const HOSTS: [Host; 2] = [Host::ClaudeCode, Host::Cursor];

impl Host {
    /// Registers this binary as the host's hook. With `managed`, for every user of
    /// the machine. `None` when the host is not on the machine, or takes no
    /// managed hook.
    pub(crate) fn install(
        self,
        machine: &Machine,
        managed: bool,
    ) -> Result<Option<Installed>, String> {
        match self {
            Self::ClaudeCode => claude_code::install(machine, managed).map(Some),
            Self::Cursor => cursor::install(machine, managed),
        }
    }

    /// Removes the guard's own hook from the host's settings, and nothing else.
    /// `None` as for [`Host::install`].
    pub(crate) fn uninstall(
        self,
        machine: &Machine,
        managed: bool,
    ) -> Result<Option<Uninstalled>, String> {
        match self {
            Self::ClaudeCode => claude_code::uninstall(machine, managed).map(Some),
            Self::Cursor => cursor::uninstall(machine, managed),
        }
    }

    /// Whether this process runs inside one of the host's sessions: the host sets
    /// these in the tools it starts.
    pub(crate) fn in_session(self, machine: &Machine) -> bool {
        match self {
            Self::ClaudeCode => {
                machine.var("CLAUDECODE") == Some("1")
                    || machine.var("CLAUDE_CODE") == Some("1")
                    || machine.var("CLAUDE_TOOL_USE_ID").is_some()
            }
            // ponytail: Cursor marks its agent's shells with no variable it documents.
            Self::Cursor => false,
        }
    }

    /// The guard's hooks in the host's settings that `install` writes, the one that
    /// counts first: each one's program, and what its command passes besides `hook`.
    fn installed_hooks(self, machine: &Machine) -> Vec<(String, Vec<String>)> {
        match self {
            Self::ClaudeCode => claude_code::installed_hooks(machine),
            Self::Cursor => cursor::installed_hooks(machine),
        }
    }
}

/// The host that sent a hook's payload, and the call in it when there is one to
/// check. `None` when no host the guard knows sent it.
pub(crate) fn call(payload: &[u8], config: &Config) -> Option<(Option<Call>, Host)> {
    let Value::Object(input) = json::parse(&String::from_utf8_lossy(payload))? else {
        return None;
    };
    if claude_code::sent(&input) {
        return Some((claude_code::call(input, config), Host::ClaudeCode));
    }
    cursor::sent(&input).then(|| (cursor::call(input), Host::Cursor))
}

/// What the hook prints for a verdict. An allow is the host's "no opinion", so
/// that its own permission flow runs (ADR-0001).
pub(crate) fn answer(verdict: &Verdict, host: Host) -> Option<String> {
    if verdict.decision == Decision::Allow {
        return no_opinion(host);
    }
    let answer = match host {
        Host::ClaudeCode => claude_code::answer(verdict),
        Host::Cursor => cursor::answer(verdict),
    };
    Some(format!("{answer}\n"))
}

/// What the hook prints when it has nothing to say: nothing for Claude Code,
/// which reads a printed allow as an approval, and `{}` for Cursor, which logs
/// no output as a hook that failed.
pub(crate) fn no_opinion(host: Host) -> Option<String> {
    match host {
        Host::ClaudeCode => None,
        Host::Cursor => Some("{}\n".to_owned()),
    }
}

/// The guard's hooks in every host's settings, the hook that counts first.
pub(crate) fn installed_hooks(machine: &Machine) -> Vec<(String, Vec<String>)> {
    HOSTS
        .iter()
        .flat_map(|host| host.installed_hooks(machine))
        .collect()
}

/// [`installed_hooks`]' first: the guard hook that counts.
pub(crate) fn installed_hook(machine: &Machine) -> Option<(String, Vec<String>)> {
    installed_hooks(machine).into_iter().next()
}

/// Whether Cursor will call the guard, or `None` when Cursor is not on the machine.
pub(crate) fn cursor_status(machine: &Machine) -> Option<CursorStatus> {
    cursor::status(machine)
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
