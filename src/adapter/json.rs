//! Reads the JSON that Claude Code writes, all of it.
//!
//! Claude Code is a JavaScript program, and `serde_json` refuses some of what
//! `JSON.parse` reads: half of a surrogate pair, 128 levels of nesting, a number
//! such as `1e999`. A payload the guard cannot read is a call nobody checks, so
//! those parts are rewritten first.

use serde_json::{Value, value::RawValue};
use std::borrow::Cow;

/// How deep a value can nest before its inner lists are joined. `serde_json` stops
/// at 128, and a value of any depth would overflow the stack of whatever walks it.
const MAX_DEPTH: usize = 100;

/// The value in `text`, or `None` when it is not JSON.
pub(super) fn parse(text: &str) -> Option<Value> {
    serde_json::from_str(&readable(text)).ok()
}

/// `text` with the parts `serde_json` refuses rewritten, and the rest as it is.
///
/// - Half of a surrogate pair becomes U+FFFD, which is also what it is in a file's name.
///   In a key, the unit it was follows.
/// - A number too large for `serde_json` becomes one that is nearly as large.
/// - Past `MAX_DEPTH`, the keys and values below are joined in one flat list, so
///   that every text in them is still checked.
fn readable(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut edits = Edits {
        text,
        out: String::new(),
        kept: 0,
    };
    let (mut at, mut depth) = (0, 0_usize);
    let mut joined = 0;
    while let Some(&byte) = bytes.get(at) {
        let start = at;
        at += 1;
        let flat = depth > MAX_DEPTH;
        match byte {
            b' ' | b'\t' | b'\n' | b'\r' => continue,
            b',' | b':' => {
                if flat {
                    edits.replace(start, at, "");
                }
                continue;
            }
            b'[' | b'{' => {
                depth += 1;
                if flat {
                    edits.replace(start, at, "");
                } else if depth > MAX_DEPTH {
                    edits.replace(start, at, "[");
                    joined = 0;
                }
                continue;
            }
            b']' | b'}' => {
                depth = depth.saturating_sub(1);
                if flat {
                    let end = if depth > MAX_DEPTH { "" } else { "]" };
                    edits.replace(start, at, end);
                }
                continue;
            }
            _ => {}
        }
        if flat {
            edits.replace(start, start, if joined > 0 { "," } else { "" });
            joined += 1;
        }
        if byte == b'"' {
            at = string(bytes, at, &mut edits);
            continue;
        }
        while let Some(byte) = bytes.get(at)
            && !b" \t\n\r,:[]{}\"".contains(byte)
        {
            at += 1;
        }
        if let Some(number) = number(&text[start..at]) {
            edits.replace(start, at, number);
        }
    }
    edits.finish()
}

/// Reads a string from after its opening quote, and returns where it ends.
///
/// Two keys that differ only in half a pair must not become one, because the
/// first one's value would go unchecked. So a key says which unit each U+FFFD was.
fn string(bytes: &[u8], mut at: usize, edits: &mut Edits) -> usize {
    let end = string_end(bytes, at);
    let mut after = bytes[end..].iter();
    let is_key = after.find(|byte| !b" \t\n\r".contains(byte)) == Some(&b':');
    while at < end {
        let (length, unit) = match bytes[at] {
            b'\\' => match escaped_unit(bytes, at) {
                None => (2, None),
                Some(0xD800..=0xDBFF)
                    if matches!(escaped_unit(bytes, at + 6), Some(0xDC00..=0xDFFF)) =>
                {
                    (12, None)
                }
                Some(unit) => (6, Some(unit)),
            },
            0xEF if bytes[at..].starts_with("\u{fffd}".as_bytes()) => (3, Some(0xFFFD)),
            _ => (1, None),
        };
        match unit {
            Some(unit @ (0xD800..=0xDFFF | 0xFFFD)) if is_key => {
                edits.replace(at, at + length, &format!("\u{fffd}{unit:04x}"));
            }
            Some(0xD800..=0xDFFF) => edits.replace(at, at + length, "\u{fffd}"),
            _ => {}
        }
        at += length;
    }
    end
}

fn string_end(bytes: &[u8], mut at: usize) -> usize {
    while let Some(byte) = bytes.get(at) {
        at += match byte {
            b'"' => return at + 1,
            b'\\' => 2,
            _ => 1,
        };
    }
    bytes.len()
}

/// The UTF-16 unit that a `\uXXXX` at `at` stands for.
fn escaped_unit(bytes: &[u8], at: usize) -> Option<u32> {
    let digits = bytes.get(at..at + 6)?.strip_prefix(br"\u")?;
    digits.iter().try_fold(0, |unit, &digit| {
        Some(unit * 16 + char::from(digit).to_digit(16)?)
    })
}

/// A number too large for `serde_json`, as one that is nearly as large.
fn number(token: &str) -> Option<&'static str> {
    let value: f64 = token.parse().ok()?;
    // Rust reads more as a number than JSON has, such as `inf`.
    let is_json = || serde_json::from_str::<&RawValue>(token).is_ok();
    (value.is_infinite() && is_json()).then_some(if value < 0.0 { "-1e308" } else { "1e308" })
}

/// A text and the changes made to it so far, copied only once there is one.
struct Edits<'a> {
    text: &'a str,
    out: String,
    /// Where the part that is not in `out` yet starts.
    kept: usize,
}

impl<'a> Edits<'a> {
    fn replace(&mut self, start: usize, end: usize, with: &str) {
        self.out.push_str(&self.text[self.kept..start]);
        self.out.push_str(with);
        self.kept = end;
    }

    fn finish(mut self) -> Cow<'a, str> {
        if self.kept == 0 && self.out.is_empty() {
            return Cow::Borrowed(self.text);
        }
        self.out.push_str(&self.text[self.kept..]);
        Cow::Owned(self.out)
    }
}

#[cfg(test)]
mod tests;
