//! Text measured the way JavaScript measures it, so that the recorded answers in
//! `tests/fixtures/` come out exactly the same.
//!
//! Lengths count UTF-16 units, and whitespace is JavaScript's. A limit or a cut
//! that counts differently changes a decision, and so does an argument spelled
//! differently, because D3 searches that text.

use regex::Regex;
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::HashSet;
use std::hash::Hash;

/// The length in UTF-16 units.
pub(crate) fn length(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    text.chars().map(char::len_utf16).sum()
}

/// The longest prefix of at most `max` UTF-16 units that ends between characters.
pub(crate) fn prefix(text: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &text[..at];
        }
    }
    text
}

/// `text` fit for a terminal. A control character that is white space becomes a
/// space, and any other one, or one that reorders or hides text, a `�`. A file or a
/// logged value can hold them, and the terminal would obey them.
pub(crate) fn printable(text: &str) -> String {
    // Unicode's format characters (Cf) and its line and paragraph separators.
    let hidden = |c: char| {
        matches!(c,
            '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
            | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}'
            | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0001}' | '\u{e0020}'..='\u{e007f}')
    };
    let shown = |c: char| {
        if c.is_control() && is_space(c) {
            ' '
        } else if c.is_control() || hidden(c) {
            '\u{fffd}'
        } else {
            c
        }
    };
    text.chars().map(shown).collect()
}

/// What JavaScript's `\s` and `trim` count as whitespace.
pub(crate) fn is_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

pub(crate) fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// Where JavaScript's `.` stops.
pub(crate) fn ends_line(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Compiles a pattern whose `\s`, `\S`, `\w` and `\b` mean what they do in JavaScript.
pub(crate) fn pattern(source: &str) -> Regex {
    const SPACE: &str =
        r"\t-\r\x20\u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";
    let source = source
        .replace(r"\s", &format!("[{SPACE}]"))
        .replace(r"\S", &format!("[^{SPACE}]"))
        .replace(r"\w", "[0-9A-Za-z_]")
        .replace(r"\b", r"(?-u:\b)");
    // Every pattern is a constant and runs in the tests, so no input reaches this.
    Regex::new(&source).expect("a valid constant pattern")
}

/// What JavaScript's `String(value)` gives.
pub(crate) fn string(value: &Value) -> Cow<'_, str> {
    match value {
        Value::String(text) => Cow::Borrowed(text),
        Value::Array(items) => {
            let text = |item| match item {
                &Value::Null => Cow::Borrowed(""),
                item => string(item),
            };
            Cow::Owned(items.iter().map(text).collect::<Vec<_>>().join(","))
        }
        Value::Object(_) => Cow::Borrowed("[object Object]"),
        Value::Null | Value::Bool(_) | Value::Number(_) => Cow::Owned(json(value)),
    }
}

/// What `JSON.stringify(value)` gives. Like `serde_json`, it needs a stack as
/// deep as the value.
pub(crate) fn json(value: &Value) -> String {
    let mut out = String::new();
    write_json(value, &mut out);
    out
}

/// [`json`] of an object.
pub(crate) fn json_object(map: &Map<String, Value>) -> String {
    let mut out = String::new();
    write_object(map, &mut out);
    out
}

fn write_json(value: &Value, out: &mut String) {
    match value {
        Value::Number(number) => out.push_str(&digits(number.as_f64().unwrap_or_default())),
        Value::Array(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                write_json(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => write_object(map, out),
        Value::Null | Value::Bool(_) | Value::String(_) => out.push_str(&value.to_string()),
    }
}

fn write_object(map: &Map<String, Value>, out: &mut String) {
    // JavaScript moves a key that is an array index to the front, in numeric order.
    let index = |key: &str| {
        let index = key
            .parse()
            .ok()
            .filter(|index: &u32| index.to_string() == key);
        index.unwrap_or(u32::MAX)
    };
    let mut entries: Vec<_> = map.iter().collect();
    entries.sort_by_cached_key(|(key, _)| index(key));
    out.push('{');
    for (at, (key, value)) in entries.into_iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        out.push_str(&Value::from(key.as_str()).to_string());
        out.push(':');
        write_json(value, out);
    }
    out.push('}');
}

/// A number as JavaScript writes it. It has one number type, so `1.0` is `1`.
///
/// Not exact for a tie: of two shortest texts as close, V8 takes the even digit
/// (`…229.2` for `722645755857229.25`) and Rust the higher one.
fn digits(number: f64) -> String {
    if number == 0.0 {
        "0".to_owned()
    } else if (1e-6..1e21).contains(&number.abs()) {
        number.to_string()
    } else {
        let text = format!("{number:e}");
        match text.split_once("e-") {
            Some(_) => text,
            None => text.replace('e', "e+"),
        }
    }
}

/// The first of each, in order.
pub(crate) fn unique<T: Clone + Eq + Hash>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(item.clone()))
        .collect()
}

#[cfg(test)]
mod tests;
