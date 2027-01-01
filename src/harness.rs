//! The harnesses the guard runs in: each one's payload, answer, install and status.
//!
//! Everything that is true of one harness lives in that harness's module. A new
//! harness is a module and an entry in [`HARNESSES`]. Nothing here judges a call.

mod claude_code;
mod cursor;
mod json;
mod transcript;

use crate::call::{Call, Decision, Origin, Verdict};
use crate::config::Config;
use crate::install::{Installed, Uninstalled};
use crate::machine::Machine;
use crate::project::Switch;
use crate::text;
use serde_json::{Map, Value};

/// The harness that sent a payload, which is the one its answer goes back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Harness {
    ClaudeCode,
    Cursor,
}

/// One harness's part of `guard status`.
pub(crate) struct StatusReport {
    /// Each line's label and text.
    pub(crate) lines: Vec<(&'static str, String)>,
    /// The harness will run the guard's hook, and its command is one the guard takes.
    /// The guard may still be switched off.
    pub(crate) hook_works: bool,
    /// Why the guard does not check this harness's calls, and the fix. `None` when it does.
    pub(crate) why_not: Option<String>,
}

/// The reason in a harness's `running` line, which is `yes` or opens with `NO. `.
fn why_not(running: &str) -> Option<String> {
    running.strip_prefix("NO. ").map(str::to_owned)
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

    /// Whether the harness is on the machine, so that a plain `guard install` takes it.
    pub(crate) fn found(self, machine: &Machine) -> bool {
        match self {
            Self::ClaudeCode => claude_code::found(machine),
            Self::Cursor => cursor::found(machine),
        }
    }

    /// Registers this binary as the harness's hook. With `managed`, for every user of
    /// the machine.
    pub(crate) fn install(self, machine: &Machine, managed: bool) -> Result<Installed, String> {
        match self {
            Self::ClaudeCode => claude_code::install(machine, managed),
            Self::Cursor => cursor::install(machine, managed),
        }
    }

    /// Removes the guard's own hook from the harness's settings, and nothing else. With
    /// `managed`, the one for every user of the machine.
    pub(crate) fn uninstall(self, machine: &Machine, managed: bool) -> Result<Uninstalled, String> {
        match self {
            Self::ClaudeCode => claude_code::uninstall(machine, managed),
            Self::Cursor => cursor::uninstall(machine, managed),
        }
    }

    /// The harness's managed file, when the guard's hook is in it.
    pub(crate) fn managed_hook_file(self, machine: &Machine) -> Option<String> {
        match self {
            Self::ClaudeCode => claude_code::managed_hook_file(machine),
            Self::Cursor => cursor::managed_hook_file(machine),
        }
    }

    /// What only this harness's managed hook does, for the owner who installs it.
    pub(crate) fn managed_note(self) -> Option<&'static str> {
        match self {
            Self::ClaudeCode => Some("No project's settings can switch Claude Code's hook off."),
            Self::Cursor => None,
        }
    }

    /// The other harness whose user hook this one runs too, when it has no managed
    /// hook of its own.
    pub(crate) fn whose_hook_it_also_runs(self, machine: &Machine) -> Option<Self> {
        match self {
            Self::ClaudeCode => None,
            Self::Cursor => cursor::runs_claude_codes_hook(machine).then_some(Self::ClaudeCode),
        }
    }

    /// The flag that makes `guard install` rewrite only the hook this harness ran with
    /// `arguments`, or `""` when a plain install is the advice.
    pub(crate) fn reinstall_flag(self, machine: &Machine, arguments: &[String]) -> &'static str {
        match self {
            Self::ClaudeCode => "",
            Self::Cursor => cursor::reinstall_flag(machine, arguments),
        }
    }

    /// Whether the harness will call the guard from `cwd`, which has its symlinks
    /// resolved. `None` when the harness is not on the machine.
    pub(crate) fn status(
        self,
        machine: &Machine,
        cwd: &str,
        switch: Switch,
    ) -> Option<StatusReport> {
        match self {
            Self::ClaudeCode => claude_code::status(machine, cwd, switch),
            Self::Cursor => cursor::status(machine, switch),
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
    let input = read_payload(payload)?;
    let sender = sent_by(&input)?;
    let call = match sender {
        Harness::ClaudeCode => claude_code::call(input, config),
        Harness::Cursor => cursor::call(input, config),
    };
    Some((call, sender))
}

/// The harness that sent a hook's payload. `None` when the guard knows none that did.
pub(crate) fn sender(payload: &[u8]) -> Option<Harness> {
    sent_by(&read_payload(payload)?)
}

fn read_payload(payload: &[u8]) -> Option<Map<String, Value>> {
    match json::parse(&String::from_utf8_lossy(payload))? {
        Value::Object(input) => Some(input),
        _ => None,
    }
}

fn sent_by(input: &Map<String, Value>) -> Option<Harness> {
    if claude_code::sent(input) {
        return Some(Harness::ClaudeCode);
    }
    cursor::sent(input).then_some(Harness::Cursor)
}

/// What the hook prints to refuse a call when its own command is broken. `None` for a
/// harness that the hook answers with exit 2 instead.
pub(crate) fn refusal(sender: Option<Harness>, reason: &str) -> Option<String> {
    match sender? {
        Harness::ClaudeCode => None,
        Harness::Cursor => Some(cursor::refusal(reason.to_owned())),
    }
}

/// What the hook prints for a verdict. An allow is the harness's "no opinion", so
/// that its own permission flow runs (ADR-0001). `notice` is for the owner, and
/// Cursor documents no way to show one on an allow.
pub(crate) fn answer(
    verdict: &Verdict,
    sender: Harness,
    notice: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let answer = match sender {
        Harness::ClaudeCode => claude_code::answer(verdict, notice()),
        Harness::Cursor if verdict.decision == Decision::Allow => None,
        Harness::Cursor => Some(cursor::answer(verdict)),
    };
    let Some(answer) = answer else {
        return no_opinion(sender);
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

/// Whether a harness other than `this` has the guard's hook in its managed file.
fn another_has_managed_hook(this: Harness, machine: &Machine) -> bool {
    let mut others = HARNESSES.iter().filter(|harness| **harness != this);
    others.any(|harness| harness.managed_hook_file(machine).is_some())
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
