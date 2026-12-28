//! How a line of the near-miss log looks in a terminal.
//!
//! People screenshot the card, so every value on it is the line's own, and one
//! the line does not have is left out. The colors are the product's palette,
//! which the terminal's 256 colors would turn gray.

use crate::call::Decision;
use crate::machine::Machine;
use crate::{reason, text};
use serde_json::Value;
use std::fmt::Write;

const PAPER: &str = "\x1b[48;2;255;248;244m";
const INK: &str = "\x1b[38;2;36;26;21m";
const DIM: &str = "\x1b[38;2;107;87;77m";
const LINE: &str = "\x1b[38;2;232;191;169m";
const CLAY: &str = "\x1b[38;2;209;72;31m";
const BLOOD: &str = "\x1b[38;2;184;42;34m";
const AMBER: &str = "\x1b[38;2;138;90;12m";
const MOSS: &str = "\x1b[38;2;23;114;74m";
const BOLD: &str = "\x1b[1m";
const RESET: &str = "\x1b[0m";

/// The columns between the two borders.
const INNER: usize = 66;

/// Are colors wanted? `terminal`: stdout is one.
pub(super) fn wants_color(machine: &Machine, terminal: bool) -> bool {
    if machine.var("NO_COLOR").is_some() {
        return false;
    }
    // The old Windows console prints the codes as text, and sets neither of these.
    let shows_codes =
        !cfg!(windows) || machine.var("WT_SESSION").is_some() || machine.var("TERM").is_some();
    machine.var("GLANCE_FORCE_COLOR") == Some("1")
        || (terminal && shows_codes && machine.var("TERM") != Some("dumb"))
}

/// The whole line as a card.
pub(super) fn card(row: &Value, color: bool) -> String {
    let row = &printable(row);
    let paint = |code: &'static str| if color { code } else { "" };
    let [paper, ink, dim, line] = [PAPER, INK, DIM, LINE].map(paint);
    let [clay, bold, reset] = [CLAY, BOLD, RESET].map(paint);
    let (decision, label, tint) = match field(row, "decision") {
        "deny" => (Decision::Deny, "BLOCKED", BLOOD),
        "ask" => (Decision::Ask, "ASKED", AMBER),
        _ => (Decision::Allow, "ALLOWED", MOSS),
    };
    let tint = paint(tint);
    let mut rows = Vec::new();
    // `width` is what `content` takes up without its color codes.
    let mut body = |content: &str, width: usize| {
        let pad = " ".repeat(INNER.saturating_sub(width));
        rows.push(format!(
            "{line}│{reset}{paper}{content}{pad}{reset}{line}│{reset}"
        ));
    };

    let mark = reason::mark(decision);
    let time = match row["ts"].as_f64().unwrap_or_default() {
        0.0 => String::new(),
        // The near-miss log has seconds and the trace milliseconds.
        ts if ts > 1e11 => clock(ts / 1000.0),
        ts => clock(ts),
    };
    // Each emoji in the mark is two columns wide.
    let left = 2 + mark.chars().count() * 2 + 2 + label.len() + "   glance guard".len();
    let gap = " ".repeat(INNER.saturating_sub(left + time.len() + 2).max(1));
    body(
        &format!(
            "{paper}  {tint}{bold}{mark}  {label}{reset}{paper}{dim}   glance guard{reset}{paper}\
             {gap}{dim}{time}{reset}{paper}  "
        ),
        INNER,
    );
    body("", 0);

    let tool = ["tool", "kind"].map(|key| field(row, key));
    let tool = tool.into_iter().find(|name| !name.is_empty());
    let tool = tool.unwrap_or("unknown");
    let rule = match field(row, "source") {
        "" => String::new(),
        // No model read a call the judge skipped, so the card must not credit one.
        source if !field(row, "judge_skipped").is_empty() => format!("rule: {source} (skipped)"),
        source => format!("rule: {source}"),
    };
    let used = text::length(tool) + text::length(&rule) + 4;
    let gap = " ".repeat(INNER.saturating_sub(used).max(1));
    body(
        &format!("  {ink}{bold}{tool}{reset}{paper}{gap}{clay}{rule}{reset}{paper}  "),
        INNER,
    );

    let why = field(row, "reason");
    if !why.is_empty() {
        body("", 0);
    }
    for text in wrap(why, INNER - 4) {
        body(
            &format!("{paper}  {ink}{text}{reset}{paper}"),
            2 + text::length(&text),
        );
    }

    let facts = facts(row).join("  ·  ");
    if !facts.is_empty() {
        body("", 0);
        body(
            &format!("{paper}  {dim}{facts}{reset}{paper}"),
            2 + text::length(&facts),
        );
    }
    body("", 0);

    let edge = "─".repeat(INNER);
    format!(
        "{line}┌{edge}┐{reset}\n{}\n{line}└{edge}┘{reset}",
        rows.join("\n")
    )
}

/// The line in one row of text, and its reason in a second one.
pub(super) fn compact(row: &Value) -> String {
    let row = &printable(row);
    let when = date_time(row["ts"].as_i64().unwrap_or_default());
    let who = match subagent(row) {
        Some(name) => name,
        None => "parent".to_owned(),
    };
    let [decision, source, tool, why] =
        ["decision", "source", "tool", "reason"].map(|key| field(row, key));
    let mut out = format!("{when}  {decision:<5} {source:<9} {tool:<14} {who}");
    if !why.is_empty() && decision != "allow" {
        let _ = write!(out, "\n        {}", text::prefix(&one_line(why), 160));
    }
    out
}

/// `row` with each text [`text::printable`].
fn printable(row: &Value) -> Value {
    match row {
        Value::String(shown) => Value::String(text::printable(shown)),
        Value::Array(items) => items.iter().map(printable).collect(),
        Value::Object(fields) => {
            let fields = fields
                .iter()
                .map(|(key, value)| (key.clone(), printable(value)));
            Value::Object(fields.collect())
        }
        other => other.clone(),
    }
}

fn field<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default()
}

fn subagent(row: &Value) -> Option<String> {
    let origin = &row["origin"];
    (field(origin, "kind") == "subagent").then(|| match field(origin, "agent_type") {
        "" => "subagent:?".to_owned(),
        name => format!("subagent:{name}"),
    })
}

/// Who made the call, in which mode, and how long after the owner's last message.
fn facts(row: &Value) -> Vec<String> {
    let mut facts = Vec::new();
    match subagent(row) {
        Some(name) => facts.push(name),
        None if !field(&row["origin"], "kind").is_empty() => facts.push("parent".to_owned()),
        None => {}
    }
    match field(row, "permission_mode") {
        "" => {}
        mode => facts.push(mode.to_owned()),
    }
    if let Value::Number(turns) = &row["turns_since_last_user"] {
        let plural = if turns.as_u64() == Some(1) { "" } else { "s" };
        facts.push(format!("{turns} turn{plural} since you spoke"));
    }
    if let Value::Number(elapsed) = &row["elapsed_ms"] {
        facts.push(format!("{elapsed}ms"));
    }
    facts
}

/// Each run of whitespace as one space.
fn one_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if !text::is_space(c) {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

/// The words of `text` in lines of at most `width`, unless one word is longer.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut room = 0;
    for word in text.split(text::is_space).filter(|word| !word.is_empty()) {
        let needs = text::length(word) + 1;
        match lines.last_mut() {
            Some(line) if needs <= room => {
                line.push(' ');
                line.push_str(word);
                room -= needs;
            }
            _ => {
                lines.push(word.to_owned());
                room = (width + 1).saturating_sub(needs);
            }
        }
    }
    lines
}

fn clock(seconds: f64) -> String {
    let moment = date_time(seconds as i64);
    let time = moment.split_once(' ').map_or("", |(_, time)| time);
    format!("{time} UTC")
}

/// `2026-01-31 23:59:59` in UTC, because the standard library knows no time zone.
fn date_time(seconds: i64) -> String {
    // Past the year 9999 is not a time the guard wrote.
    let seconds = seconds.clamp(0, 253_402_300_799);
    let (day, time) = (seconds / 86_400, seconds % 86_400);
    // Counted from 1 March of the year 0, so that a leap day ends its year.
    // https://howardhinnant.github.io/date_algorithms.html#civil_from_days
    let day = day + 719_468;
    let era = day / 146_097;
    let day = day % 146_097;
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let date = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    let (hour, minute, second) = (time / 3_600, time / 60 % 60, time % 60);
    format!("{year:04}-{month:02}-{date:02} {hour:02}:{minute:02}:{second:02}")
}

#[cfg(test)]
mod tests;
