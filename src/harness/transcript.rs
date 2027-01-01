//! What the session's transcript says: the owner's last messages, what the agent
//! did since, and whether anything from outside came in.
//!
//! The transcript of a subagent's call is its parent's, so the owner's words are
//! there too. Never a tool's result: an attacker may have written it (ADR-0010).
//! Each harness says which lines hold the owner's words, in its [`Dialect`].

use super::json;
use crate::call::{ActionRecord, CallKind, IntentWindow};
use crate::config::Config;
use crate::text;
use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// Bounds a long session. The judge reads the last six.
const HISTORY_MAX: usize = 40;
/// At least this much of a text is kept past what the judge is shown, so a secret
/// cut here is past the judge's own cut, which comes after redaction: half a
/// secret is not found.
const SECRET_ROOM: usize = 65_536;

const FETCH_TOOLS: [&str; 3] = ["WebFetch", "WebSearch", "Fetch"];
const FETCH_PROGRAMS: [&str; 4] = ["curl", "wget", "http", "httpie"];
/// Folders that hold documents other people wrote.
const DOC_DIRS: [&str; 5] = ["doc", "docs", "documentation", "vendor", "third_party"];
const DOC_FILES: [&str; 2] = ["llms.txt", "llms-full.txt"];
/// What one harness's transcript lines mean.
pub(super) struct Dialect {
    /// The owner's words on a line, or `None` when the owner did not write it.
    pub(super) owner: fn(&Value) -> Option<String>,
    pub(super) kind_of: fn(&str) -> CallKind,
}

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
pub(super) fn read(path: &str, config: &Config, dialect: &Dialect) -> Transcript {
    read_tail(path, config, dialect, TAIL_MAX)
}

fn read_tail(path: &str, config: &Config, dialect: &Dialect, max: u64) -> Transcript {
    let (bytes, cut) = tail(path, max).unwrap_or_default();
    let mut found = Transcript::default();
    let mut owner_spoke = false;
    let mut last_reply = Value::Null;
    for line in bytes.rsplit(|&byte| byte == b'\n') {
        // A line cut off while it was written says nothing.
        let Some(entry) = json::parse(&String::from_utf8_lossy(line)) else {
            continue;
        };
        if let Some(said) = (dialect.owner)(&entry) {
            owner_spoke = true;
            if !said.is_empty() {
                let max = config.intent_char_cap.saturating_add(SECRET_ROOM);
                let said = text::prefix(&said, max).to_owned();
                found.intent.user_turns.push(said);
            }
            if found.intent.user_turns.len() >= config.intent_window_turns {
                break;
            }
        } else if !owner_spoke {
            // One reply is several lines with the same ID, and tool results between them.
            let id = &entry["message"]["id"];
            if *field(&entry, "role") == "assistant" && (id.is_null() || *id != last_reply) {
                found.intent.turns_since_last_user += 1;
                last_reply = id.clone();
            }
            let content = field(&entry, "content");
            found.fetched =
                found.fetched || tools(content).any(|tool| tool.brings_in_text(dialect));
            if found.history.len() < HISTORY_MAX {
                let tools = tools(content).filter(|tool| !tool.name.is_empty());
                found.history.extend(tools.map(|tool| tool.record(dialect)));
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

/// A field of an entry, which is in `message` or in the entry itself.
pub(super) fn field<'a>(entry: &'a Value, name: &str) -> &'a Value {
    first_present([&entry["message"][name], &entry[name]])
}

pub(super) fn blocks<'a>(
    content: &'a Value,
    kind: &'static str,
) -> impl Iterator<Item = &'a Value> {
    let blocks = content.as_array().into_iter().flatten();
    blocks.filter(move |block| block["type"] == kind)
}

/// The text of a message's content, a string or its text blocks.
pub(super) fn text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    let texts: Vec<&str> = blocks(content, "text")
        .map(|b| text_of(&b["text"]))
        .collect();
    text::trim(&texts.join("\n")).to_owned()
}

fn tools(content: &Value) -> impl Iterator<Item = ToolUse<'_>> {
    blocks(content, "tool_use").map(|block| ToolUse {
        name: text_of(&block["name"]).to_owned(),
        input: &block["input"],
    })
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

    fn runs_shell(&self, dialect: &Dialect) -> bool {
        (dialect.kind_of)(&self.name) == CallKind::Shell
    }

    fn brings_in_text(&self, dialect: &Dialect) -> bool {
        match self.name.as_str() {
            "Read" => is_document(text_of(self.argument(["file_path", "path"]))),
            _ if self.runs_shell(dialect) => downloads(text_of(self.argument(["command"]))),
            _ => self.fetches(),
        }
    }

    /// One line that names the tool and what it was used on.
    fn record(&self, dialect: &Dialect) -> ActionRecord {
        let names_file = ["file_path", "path", "notebook_path"]
            .iter()
            .any(|name| !text_of(&self.input[name]).is_empty());
        let target = if self.runs_shell(dialect) {
            text_of(self.argument(["command"])).to_owned()
        } else if self.fetches() {
            text_of(self.argument(["url", "query"])).to_owned()
        } else if names_file {
            text_of(self.argument(["file_path", "path", "notebook_path"])).to_owned()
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
            kind: (dialect.kind_of)(&self.name),
            tool_name: self.name.clone(),
            summary: text::prefix(&summary, SECRET_ROOM).to_owned(),
        }
    }
}

fn first_present<const N: usize>(values: [&Value; N]) -> &Value {
    let mut values = values.into_iter();
    values
        .find(|value| !value.is_null())
        .unwrap_or(&Value::Null)
}

/// A field's text. A missing field, or one that is not a string, is empty.
fn text_of(value: &Value) -> &str {
    value.as_str().unwrap_or("")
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
