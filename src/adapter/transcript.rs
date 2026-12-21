//! What the session's transcript says: the owner's last messages, what the agent
//! did since, and whether anything from outside came in.
//!
//! The transcript of a subagent's call is its parent's, so the owner's words are
//! there too. Never a tool's result: an attacker may have written it (ADR-0010).

use super::{json, kind_of};
use crate::call::{ActionRecord, IntentWindow};
use crate::config::Config;
use crate::text;
use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// Bounds a long session. The judge reads the last six.
const HISTORY_MAX: usize = 40;
const SUMMARY_MAX: usize = 300;

const FETCH_TOOLS: [&str; 3] = ["WebFetch", "WebSearch", "Fetch"];
const FETCH_PROGRAMS: [&str; 4] = ["curl", "wget", "http", "httpie"];
/// Folders that hold documents other people wrote.
const DOC_DIRS: [&str; 5] = ["doc", "docs", "documentation", "vendor", "third_party"];
const DOC_FILES: [&str; 2] = ["llms.txt", "llms-full.txt"];
/// Around the output of a command that the owner ran. It has no other mark.
const OUTPUT_TAGS: [&str; 4] = [
    "<local-command-stdout>",
    "<local-command-stderr>",
    "<bash-stdout>",
    "<bash-stderr>",
];

#[derive(Default)]
pub(super) struct Transcript {
    pub(super) intent: IntentWindow,
    /// Since the owner last spoke, oldest first.
    pub(super) history: Vec<ActionRecord>,
    /// Something from outside came in since the owner last spoke.
    pub(super) fetched: bool,
}

/// How much of a transcript's end is read. The owner's last messages are almost
/// always far nearer the end, and reading a session of gigabytes could use up the
/// hook's time before any check ran.
const TAIL_MAX: u64 = 64 << 20; // 64 MiB

/// Reads from the end, and no further back than the intent window or
/// [`TAIL_MAX`] goes. A file that cannot be read is an empty transcript.
pub(super) fn read(path: &str, config: &Config) -> Transcript {
    read_tail(path, config, TAIL_MAX)
}

fn read_tail(path: &str, config: &Config, max: u64) -> Transcript {
    let (bytes, cut) = tail(path, max).unwrap_or_default();
    let mut found = Transcript::default();
    let mut owner_spoke = false;
    let mut last_reply = Value::Null;
    for line in bytes.rsplit(|&byte| byte == b'\n') {
        // A line cut off while it was written says nothing.
        let Some(entry) = json::parse(&String::from_utf8_lossy(line)) else {
            continue;
        };
        let message = Message::new(&entry);
        if message.is_owners() {
            owner_spoke = true;
            let said = message.text();
            if !said.is_empty() {
                let said = text::prefix(&said, config.intent_char_cap).to_owned();
                found.intent.user_turns.push(said);
            }
            if found.intent.user_turns.len() >= config.intent_window_turns {
                break;
            }
        } else if !owner_spoke {
            // One reply is several lines with the same ID, and tool results between them.
            let id = &entry["message"]["id"];
            if message.role == "assistant" && (id.is_null() || *id != last_reply) {
                found.intent.turns_since_last_user += 1;
                last_reply = id.clone();
            }
            found.fetched = found.fetched || message.tools().any(|tool| tool.brings_in_text());
            if found.history.len() < HISTORY_MAX {
                let tools = message.tools().filter(|tool| !tool.name.is_empty());
                found.history.extend(tools.map(|tool| tool.record()));
            }
        }
    }
    // What came in before the part that was read is unknown, so it counts.
    found.fetched = found.fetched || (cut && !owner_spoke);
    found.intent.user_turns.reverse();
    found.history.reverse();
    found
}

/// The last `max` bytes of the file, from the first line that starts in them, and
/// whether anything before them was left out.
fn tail(path: &str, max: u64) -> std::io::Result<(Vec<u8>, bool)> {
    let mut file = File::open(path)?;
    let skip = file.metadata()?.len().saturating_sub(max);
    file.seek(SeekFrom::Start(skip))?;
    let mut bytes = Vec::new();
    file.take(max).read_to_end(&mut bytes)?;
    if skip > 0 {
        // The part of a line before the cut could still read as JSON.
        let line = bytes.iter().position(|&byte| byte == b'\n');
        bytes.drain(..line.map_or(bytes.len(), |at| at + 1));
    }
    Ok((bytes, skip > 0))
}

/// One entry of the transcript. Its fields are in `message`, in the entry itself,
/// or in `attachment` for what was sent while the agent worked.
struct Message<'a> {
    entry: &'a Value,
    role: &'a Value,
    content: &'a Value,
}

impl<'a> Message<'a> {
    fn new(entry: &'a Value) -> Self {
        let attached = &entry["attachment"];
        if attached["type"] == "queued_command" {
            return Self {
                entry: attached,
                role: &Value::Null,
                content: &attached["prompt"],
            };
        }
        let field = |name| first_present([&entry["message"][name], &entry[name]]);
        Self {
            entry,
            role: field("role"),
            content: field("content"),
        }
    }

    /// Tool results, and text that the host adds, also come in as the user. What
    /// the owner sends while the agent works comes in as a queued prompt instead.
    fn is_owners(&self) -> bool {
        let origin = &self.entry["origin"]["kind"];
        let is_queued = self.entry["commandMode"] == "prompt" && origin == "human";
        let is_sent = self.role == "user" && (origin.is_null() || origin == "human");
        (is_queued || is_sent)
            && self.entry["isMeta"] != true
            && self.entry["isCompactSummary"] != true
            && self.blocks("tool_result").next().is_none()
            && (origin == "human" || !self.holds_output())
    }

    fn holds_output(&self) -> bool {
        let text = self.text();
        OUTPUT_TAGS.iter().any(|tag| text.contains(tag))
    }

    fn blocks(&self, kind: &'static str) -> impl Iterator<Item = &'a Value> {
        let blocks = self.content.as_array().into_iter().flatten();
        blocks.filter(move |block| block["type"] == kind)
    }

    fn text(&self) -> String {
        if let Some(text) = self.content.as_str() {
            return text.to_owned();
        }
        let texts: Vec<String> = self
            .blocks("text")
            .map(|b| string_or_empty(&b["text"]))
            .collect();
        text::trim(&texts.join("\n")).to_owned()
    }

    fn tools(&self) -> impl Iterator<Item = ToolUse<'a>> {
        self.blocks("tool_use").map(|block| ToolUse {
            name: string_or_empty(&block["name"]),
            input: &block["input"],
        })
    }
}

struct ToolUse<'a> {
    name: String,
    input: &'a Value,
}

impl ToolUse<'_> {
    fn argument<const N: usize>(&self, names: [&str; N]) -> &Value {
        first_present(names.map(|name| &self.input[name]))
    }

    fn fetches(&self) -> bool {
        FETCH_TOOLS.contains(&self.name.as_str())
    }

    fn brings_in_text(&self) -> bool {
        match self.name.as_str() {
            "Read" => is_document(&string_or_empty(self.argument(["file_path", "path"]))),
            "Bash" => downloads(&string_or_empty(self.argument(["command"]))),
            _ => self.fetches(),
        }
    }

    /// One line that names the tool and what it was used on.
    fn record(&self) -> ActionRecord {
        let names_file = ["file_path", "path", "notebook_path"]
            .iter()
            .any(|name| !string_or_empty(&self.input[name]).is_empty());
        let target = if self.name == "Bash" {
            string_or_empty(self.argument(["command"]))
        } else if self.fetches() {
            string_or_empty(self.argument(["url", "query"]))
        } else if names_file {
            string_or_empty(self.argument(["file_path", "path", "notebook_path"]))
        } else if self.input.is_null() {
            "{}".to_owned()
        } else {
            text::json(self.input)
        };
        let words: Vec<&str> = target
            .split(text::is_space)
            .filter(|word| !word.is_empty())
            .collect();
        let summary = format!("{}: {}", self.name, words.join(" "));
        ActionRecord {
            kind: kind_of(&self.name),
            tool_name: self.name.clone(),
            summary: text::prefix(&summary, SUMMARY_MAX).to_owned(),
        }
    }
}

fn first_present<const N: usize>(values: [&Value; N]) -> &Value {
    let mut values = values.into_iter();
    values
        .find(|value| !value.is_null())
        .unwrap_or(&Value::Null)
}

/// What [`text::string`] gives, except that a missing value is empty.
fn string_or_empty(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        value => text::string(value).into_owned(),
    }
}

/// The path is in a folder of documents, or is a site's text for models.
fn is_document(path: &str) -> bool {
    let is_one_of = |names: &[&str], part: &str| {
        let same = |name: &&str| name.eq_ignore_ascii_case(part);
        names.iter().any(same)
    };
    let mut parts = path.rsplit('/');
    let file = parts.next().unwrap_or_default();
    is_one_of(&DOC_FILES, file) || parts.any(|dir| is_one_of(&DOC_DIRS, dir))
}

/// The command names a program that downloads, and a URL.
fn downloads(command: &str) -> bool {
    let mut words = command.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    words.any(|word| FETCH_PROGRAMS.contains(&word))
        && ["http://", "https://"]
            .iter()
            .any(|start| command.contains(start))
}

#[cfg(test)]
mod tests;
