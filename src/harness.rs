//! The harnesses the guard runs in: each one's payload, answer, install and status.
//!
//! Everything that is true of one harness lives in that harness's module. A new
//! harness is a module and an entry in [`HARNESSES`]. `guard status` reads Claude
//! Code alone until a second harness has a status of its own. Nothing here judges
//! a call.

mod claude_code;
mod cursor;
mod json;
mod transcript;

pub(crate) use claude_code::{EnvValue, MOST_NAMES, NOT_CHECKED, Status, Unreadable};

use crate::call::{Call, Decision, Origin, Verdict};
use crate::config::Config;
use crate::install::{Installed, Uninstalled};
use crate::machine::Machine;
use crate::text;
use serde_json::{Map, Value};

/// The harness that sent a payload, which is the one its answer goes back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Harness {
    ClaudeCode,
    Cursor,
}

/// Every harness the guard installs into, in the order `guard install` takes them.
/// Cursor joins when the guard writes its hooks.
pub(crate) const HARNESSES: [Harness; 1] = [Harness::ClaudeCode];

/// Why a harness that is not in [`HARNESSES`] has no install.
const NOT_INSTALLED: &str = "glance-guard: this version does not install into Cursor";

impl Harness {
    /// Registers this binary as the harness's hook. With `managed`, for every user of
    /// the machine.
    pub(crate) fn install(self, machine: &Machine, managed: bool) -> Result<Installed, String> {
        match self {
            Self::ClaudeCode => claude_code::install(machine, managed),
            Self::Cursor => Err(NOT_INSTALLED.to_owned()),
        }
    }

    /// Removes the guard's own hook from the harness's settings, and nothing else.
    pub(crate) fn uninstall(self, machine: &Machine, managed: bool) -> Result<Uninstalled, String> {
        match self {
            Self::ClaudeCode => claude_code::uninstall(machine, managed),
            Self::Cursor => Err(NOT_INSTALLED.to_owned()),
        }
    }

    /// Whether this process runs inside one of the harness's sessions, by what the
    /// harness sets in the tools it starts.
    pub(crate) fn in_session(self, machine: &Machine) -> bool {
        match self {
            Self::ClaudeCode => claude_code::in_session(machine),
            Self::Cursor => false,
        }
    }

    /// The guard's hooks in the harness's settings that `install` writes, the one that
    /// counts first: each one's program, and what its command passes besides `hook`.
    fn installed_hooks(self, machine: &Machine) -> Vec<(String, Vec<String>)> {
        match self {
            Self::ClaudeCode => claude_code::installed_hooks(machine),
            Self::Cursor => Vec::new(),
        }
    }
}

/// The harness that sent a hook's payload, and the call in it when there is one to
/// check. `None` when no harness the guard knows sent it.
pub(crate) fn call(payload: &[u8], config: &Config) -> Option<(Option<Call>, Harness)> {
    let Value::Object(input) = json::parse(&String::from_utf8_lossy(payload))? else {
        return None;
    };
    if claude_code::sent(&input) {
        return Some((claude_code::call(input, config), Harness::ClaudeCode));
    }
    cursor::sent(&input).then(|| (cursor::call(input, config), Harness::Cursor))
}

/// What the hook prints for a verdict. An allow is the harness's "no opinion", so
/// that its own permission flow runs (ADR-0001).
pub(crate) fn answer(verdict: &Verdict, sender: Harness) -> Option<String> {
    if verdict.decision == Decision::Allow {
        return no_opinion(sender);
    }
    let answer = match sender {
        Harness::ClaudeCode => claude_code::answer(verdict),
        Harness::Cursor => cursor::answer(verdict),
    };
    Some(format!("{answer}\n"))
}

/// What the hook prints when it has nothing to say.
pub(crate) fn no_opinion(sender: Harness) -> Option<String> {
    let answer = match sender {
        Harness::ClaudeCode => claude_code::NO_OPINION,
        Harness::Cursor => cursor::NO_OPINION,
    };
    answer.map(|answer| format!("{answer}\n"))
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

/// Claude Code's managed file, when the guard's hook is still in it.
pub(crate) fn claude_code_managed_hook(machine: &Machine) -> Option<String> {
    claude_code::managed_hook(machine)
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

#[cfg(test)]
mod tests;
