//! Which lines of Claude Code's transcript hold the owner's words.

use super::super::transcript::{Dialect, blocks, field, text};
use super::kind_of;
use serde_json::Value;

pub(in crate::harness) const DIALECT: Dialect = Dialect {
    owner,
    kind_of,
    shell: "Bash",
};

/// Around the output of a command that the owner ran. It has no other mark.
const OUTPUT_TAGS: [&str; 4] = [
    "<local-command-stdout>",
    "<local-command-stderr>",
    "<bash-stdout>",
    "<bash-stderr>",
];

/// Tool results, and text that the harness adds, also come in as the user.
/// What the owner sends while the agent works comes in as a queued prompt instead.
fn owner(entry: &Value) -> Option<String> {
    let attached = &entry["attachment"];
    let (entry, role, content) = match attached["type"] == "queued_command" {
        true => (attached, &Value::Null, &attached["prompt"]),
        false => (entry, field(entry, "role"), field(entry, "content")),
    };
    let origin = &entry["origin"]["kind"];
    let is_queued = entry["commandMode"] == "prompt" && origin == "human";
    let is_sent = role == "user" && (origin.is_null() || origin == "human");
    let said = text(content);
    let is_output = || OUTPUT_TAGS.iter().any(|tag| said.contains(tag));
    let is_owners = (is_queued || is_sent)
        && entry["isMeta"] != true
        && entry["isCompactSummary"] != true
        && blocks(content, "tool_result").next().is_none()
        && (origin == "human" || !is_output());
    is_owners.then_some(said)
}
