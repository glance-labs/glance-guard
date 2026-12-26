//! The hosts the guard runs in: each one's payload, answer, install and status.
//!
//! Everything that is true of one host lives in that host's module. A new host is
//! a module and an entry in [`HOSTS`]. `guard status` reads Claude Code alone
//! until a second host has a status of its own. Nothing here judges a call.

mod claude_code;
mod cursor;
mod json;

pub(crate) use claude_code::{EnvValue, MOST_NAMES, NOT_CHECKED, Status, Unreadable};

use crate::call::{Call, CallKind, Origin, Verdict};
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
/// take them. Cursor joins when the guard writes its hooks.
pub(crate) const HOSTS: [Host; 1] = [Host::ClaudeCode];

/// Why a host that is not in [`HOSTS`] has no install.
const NOT_INSTALLED: &str = "glance-guard: this version does not install into Cursor";

impl Host {
    /// Registers this binary as the host's hook. With `managed`, for every user of
    /// the machine.
    pub(crate) fn install(self, machine: &Machine, managed: bool) -> Result<Installed, String> {
        match self {
            Self::ClaudeCode => claude_code::install(machine, managed),
            Self::Cursor => Err(NOT_INSTALLED.to_owned()),
        }
    }

    /// Removes the guard's own hook from the host's settings, and nothing else.
    pub(crate) fn uninstall(self, machine: &Machine, managed: bool) -> Result<Uninstalled, String> {
        match self {
            Self::ClaudeCode => claude_code::uninstall(machine, managed),
            Self::Cursor => Err(NOT_INSTALLED.to_owned()),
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
            Self::Cursor => false,
        }
    }

    /// The guard's hooks in the host's settings that `install` writes, the one that
    /// counts first: each one's program, and what its command passes besides `hook`.
    fn installed_hooks(self, machine: &Machine) -> Vec<(String, Vec<String>)> {
        match self {
            Self::ClaudeCode => claude_code::installed_hooks(machine),
            Self::Cursor => Vec::new(),
        }
    }
}

/// The call in a hook's payload and the host that sent it, or `None` when there is
/// no call to check.
pub(crate) fn call(payload: &[u8], config: &Config) -> Option<(Call, Host)> {
    let Value::Object(input) = json::parse(&String::from_utf8_lossy(payload))? else {
        return None;
    };
    if claude_code::sent(&input) {
        return Some((claude_code::call(input, config)?, Host::ClaudeCode));
    }
    Some((cursor::call(input)?, Host::Cursor))
}

/// What the hook prints: each host's own answer that the guard has no opinion on
/// an allow, so that the host's permission flow runs (ADR-0001).
pub(crate) fn answer(verdict: &Verdict, host: Host) -> Option<String> {
    let answer = match host {
        Host::ClaudeCode => claude_code::answer(verdict)?,
        Host::Cursor => cursor::answer(verdict),
    };
    Some(format!("{answer}\n"))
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
