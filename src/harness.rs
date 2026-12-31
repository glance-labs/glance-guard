//! The harnesses the guard runs in: each one's payload, answer, install and status.
//!
//! Everything that is true of one harness lives in that harness's module. A new
//! harness is a module and an entry in [`HARNESSES`], and `guard status` reads
//! each harness's status by name. Nothing here judges a call.

mod claude_code;
mod cursor;
mod json;
mod transcript;

pub(crate) use claude_code::{EnvValue, MOST_NAMES, NOT_CHECKED, Status, Unreadable};
use cursor::CursorStatus;

use crate::call::{Call, Decision, Origin, Source, Verdict};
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
pub(crate) const HARNESSES: [Harness; 2] = [Harness::ClaudeCode, Harness::Cursor];

impl Harness {
    /// The name `guard install --harness` takes.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Cursor => "cursor",
        }
    }

    /// The name the owner knows it by.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Cursor => "Cursor",
        }
    }

    /// Whether `guard install --managed` can register the hook for every user.
    pub(crate) fn takes_managed(self) -> bool {
        self == Self::ClaudeCode
    }

    /// Whether the harness is on the machine, so that a plain `guard install` takes it.
    pub(crate) fn found(self, machine: &Machine) -> bool {
        match self {
            Self::ClaudeCode => claude_code::found(machine),
            Self::Cursor => cursor::found(machine),
        }
    }

    /// Registers this binary as the harness's hook. With `managed`, for every user of
    /// the machine, which only a harness that [takes managed](Harness::takes_managed) has.
    pub(crate) fn install(self, machine: &Machine, managed: bool) -> Result<Installed, String> {
        match self {
            Self::ClaudeCode => claude_code::install(machine, managed),
            Self::Cursor => cursor::install(machine),
        }
    }

    /// Removes the guard's own hook from the harness's settings, and nothing else.
    /// `None` when the harness is not on the machine, or takes no managed hook.
    pub(crate) fn uninstall(
        self,
        machine: &Machine,
        managed: bool,
    ) -> Result<Option<Uninstalled>, String> {
        match self {
            _ if managed && !self.takes_managed() => Ok(None),
            Self::ClaudeCode => claude_code::uninstall(machine, managed).map(Some),
            Self::Cursor => cursor::uninstall(machine),
        }
    }

    /// The variable that says this process runs inside one of the harness's
    /// sessions, set by the harness in the tools it starts. `None` outside one.
    pub(crate) fn in_session(self, machine: &Machine) -> Option<&'static str> {
        match self {
            Self::ClaudeCode => claude_code::in_session(machine),
            Self::Cursor => cursor::in_session(machine),
        }
    }

    /// The guard's hooks in the harness's settings that `install` writes, the one that
    /// counts first: each one's program, and what its command passes besides `hook`.
    pub(crate) fn installed_hooks(self, machine: &Machine) -> Vec<(String, Vec<String>)> {
        match self {
            Self::ClaudeCode => claude_code::installed_hooks(machine),
            Self::Cursor => cursor::installed_hooks(machine),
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

/// What the hook prints to refuse the call in `payload` when its own command is
/// broken. `None` for a harness that blocks on the hook's exit 2: Cursor reads
/// that as a failed run and lets the call through, so it gets a deny it reads.
pub(crate) fn refusal(payload: &[u8], reason: String) -> Option<String> {
    let Value::Object(input) = json::parse(&String::from_utf8_lossy(payload))? else {
        return None;
    };
    let verdict = Verdict::deny(Source::Prefilter, reason);
    cursor::sent(&input)
        .then(|| answer(&verdict, Harness::Cursor))
        .flatten()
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

/// Whether Cursor will call the guard, or `None` when Cursor is not on the machine.
pub(crate) fn cursor_status(machine: &Machine) -> Option<CursorStatus> {
    cursor::status(machine)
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
