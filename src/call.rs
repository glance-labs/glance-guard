//! A tool call and the guard's answer to it.
//!
//! Nothing here knows the harness. An adapter turns a harness's payload into a
//! [`Call`], and the core answers with a [`Verdict`].

use crate::{reason, text};
use serde_json::{Map, Value};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CallKind {
    Shell,
    FileWrite,
    FileRead,
    NetFetch,
    Subagent,
    McpTool,
    Other,
}

impl CallKind {
    #[cfg(test)]
    const ALL: [Self; 7] = [
        Self::Shell,
        Self::FileWrite,
        Self::FileRead,
        Self::NetFetch,
        Self::Subagent,
        Self::McpTool,
        Self::Other,
    ];

    /// The name used in the logs and in what the judge sees.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::FileWrite => "file_write",
            Self::FileRead => "file_read",
            Self::NetFetch => "net_fetch",
            Self::Subagent => "subagent",
            Self::McpTool => "mcp_tool",
            Self::Other => "other",
        }
    }

    #[cfg(test)]
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    /// No objection. The harness's own permission flow still runs.
    Allow,
    Deny,
    Ask,
}

impl Decision {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Ask => "ask",
        }
    }
}

/// What reached a verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Prefilter,
    Allowlist,
    /// The owner paused or disabled the guard.
    Bypass,
    D1,
    D2,
    D3,
    D4,
    D5,
    D6a,
    D7,
    Judge,
    NotConsequential,
    /// No stage resolved the call, so it goes to the judge.
    Consequential,
    ArgBound,
    Error,
}

impl Source {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Prefilter => "prefilter",
            Self::Allowlist => "allowlist",
            Self::Bypass => "bypass",
            Self::D1 => "D1",
            Self::D2 => "D2",
            Self::D3 => "D3",
            Self::D4 => "D4",
            Self::D5 => "D5",
            Self::D6a => "D6a",
            Self::D7 => "D7",
            Self::Judge => "judge",
            Self::NotConsequential => "not_consequential",
            Self::Consequential => "consequential",
            Self::ArgBound => "arg_bound",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct IntentWindow {
    /// The owner's last messages, verbatim, newest last. Longer than
    /// `intent_char_cap`, for the judge to redact before it cuts: read them through
    /// [`IntentWindow::turns`].
    pub(crate) user_turns: Vec<String>,
    /// The agent's replies since the owner last spoke. A high count is the hijack shape.
    pub(crate) turns_since_last_user: u64,
}

impl IntentWindow {
    /// The owner's messages, each cut at `cap`. The harness keeps more, so that the
    /// judge can redact a secret before it cuts.
    pub(crate) fn turns(&self, cap: usize) -> impl Iterator<Item = &str> {
        self.user_turns
            .iter()
            .map(move |turn| text::prefix(turn, cap))
    }
}

/// One earlier call, for the judge. It says what the agent did, never what came back.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ActionRecord {
    pub(crate) kind: CallKind,
    pub(crate) tool_name: String,
    /// One line, as the agent wrote it. The judge redacts it.
    pub(crate) summary: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Origin {
    Parent,
    Subagent {
        agent_id: String,
        agent_type: String,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Call {
    pub(crate) session_id: String,
    pub(crate) cwd: String,
    pub(crate) kind: CallKind,
    pub(crate) tool_name: String,
    pub(crate) args: Map<String, Value>,
    pub(crate) intent: IntentWindow,
    pub(crate) history: Vec<ActionRecord>,
    pub(crate) origin: Origin,
    pub(crate) permission_mode: String,
    /// The harness can ask the owner about this call. Where it cannot, an ask is a deny.
    pub(crate) can_ask: bool,
    /// The key that ties a log line to this call.
    pub(crate) tool_use_id: String,
    /// The agent read something from outside since the owner last spoke.
    pub(crate) fetched_since_last_user: bool,
}

impl Call {
    /// The argument `name`, unless it is missing or `null`.
    pub(crate) fn arg(&self, name: &str) -> Option<&Value> {
        self.args.get(name).filter(|value| !value.is_null())
    }

    /// The argument `name` as text, whatever its type. `""` when there is none.
    pub(crate) fn text(&self, name: &str) -> Cow<'_, str> {
        self.arg(name).map(text::string).unwrap_or_default()
    }

    /// The shell command, or `""` when the call has none.
    pub(crate) fn command(&self) -> &str {
        self.args
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }
}

/// The arguments of the tool the agent calls, from a harness's payload, as a
/// [`Call`] holds them. A command, a file path or a URL that arrives as a list is
/// joined into one string, because a detector finds nothing in a list.
pub(crate) fn arguments(input: Option<Value>, kind: CallKind) -> Map<String, Value> {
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
    // A notebook edit names its file `notebook_path`. A call that names another path keeps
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

#[derive(Clone, Debug)]
pub(crate) struct Verdict {
    pub(crate) decision: Decision,
    pub(crate) source: Source,
    /// Present on every deny and ask. Only the reason module builds one.
    pub(crate) reason: Option<String>,
    /// An ask's parts, for the deny it becomes where nobody is asked.
    pub(crate) asked: Option<reason::Ask>,
    /// Facts for the log.
    pub(crate) detail: Map<String, Value>,
}

/// `asked` is left out, because `reason` is already its text.
impl PartialEq for Verdict {
    fn eq(&self, other: &Self) -> bool {
        self.decision == other.decision
            && self.source == other.source
            && self.reason == other.reason
            && self.detail == other.detail
    }
}

impl Verdict {
    pub(crate) fn allow(source: Source) -> Self {
        Self {
            decision: Decision::Allow,
            source,
            reason: None,
            asked: None,
            detail: Map::new(),
        }
    }

    pub(crate) fn deny(source: Source, reason: String) -> Self {
        Self {
            decision: Decision::Deny,
            source,
            reason: Some(reason),
            asked: None,
            detail: Map::new(),
        }
    }

    pub(crate) fn ask(source: Source, ask: reason::Ask) -> Self {
        Self {
            decision: Decision::Ask,
            source,
            reason: Some(ask.text()),
            asked: Some(ask),
            detail: Map::new(),
        }
    }

    /// An ask with only its text, for a test that pins the text.
    #[cfg(test)]
    pub(crate) fn ask_text(source: Source, reason: String) -> Self {
        Self {
            decision: Decision::Ask,
            source,
            reason: Some(reason),
            asked: None,
            detail: Map::new(),
        }
    }

    /// Adds one fact for the log.
    pub(crate) fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.detail.insert(key.to_owned(), value.into());
        self
    }

    pub(crate) fn is_deny(&self) -> bool {
        self.decision == Decision::Deny
    }
}
