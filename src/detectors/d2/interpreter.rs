//! Code on an interpreter's command line, as in `python -c`.
//!
//! It is read as text, so a path that the code puts together is not seen.

use crate::text::{self, pattern};
use regex::Regex;
use std::sync::LazyLock;

const FOLDER_CALLS: [&str; 6] = [
    "rename",
    "renameSync",
    "rmSync",
    "rmdir",
    "rmdirSync",
    "rmtree",
];

pub(super) fn writes(code: &str) -> bool {
    static WRITES: LazyLock<Regex> = LazyLock::new(|| {
        pattern(concat!(
            r"\b(?:open|writeFile|writeFileSync|writeTextFile|writeTextFileSync|appendFile|",
            r"appendFileSync|write_text|write_bytes|file_put_contents|File\.write|Bun\.write|",
            r"puts|dump|truncate|unlink|unlinkSync|rename|renameSync|replace|chmod|rmSync|rmdir|",
            r"rmdirSync|rmtree|remove)\b",
            r#"|['"][wa]\+?['"]"#,
        ))
    });
    WRITES.is_match(code)
}

/// Read loosely: a wrong yes only keeps the remedy from naming an exemption.
pub(super) fn changes_dir(code: &str) -> bool {
    static CHANGES: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i-u:chdir)|\b(?i-u:cd)\s"));
    CHANGES.is_match(code)
}

pub(super) fn takes_folders(code: &str) -> bool {
    static TAKES: LazyLock<Regex> =
        LazyLock::new(|| pattern(&format!(r"\b(?:{})\b", FOLDER_CALLS.join("|"))));
    TAKES.is_match(code)
}

#[derive(Debug, PartialEq)]
pub(super) struct Quoted<'a> {
    pub(super) text: &'a str,
    /// It is the first argument of a call that removes or moves a folder.
    pub(super) is_taken: bool,
}

/// Every quote is tried as an opening one: pairing them would let one short string
/// shift the pairs, and hide the path after it.
pub(super) fn quoted(code: &str) -> impl Iterator<Item = Quoted<'_>> {
    let strings = between_quotes(code).filter(|(_, text)| can_be_path(text));
    strings.take(5_001).map(|(at, text)| Quoted {
        text,
        is_taken: is_taken(&code[..at]),
    })
}

pub(super) fn paired(code: &str) -> impl Iterator<Item = &str> {
    let mut strings = between_quotes(code);
    std::iter::from_fn(move || {
        let (_, text) = strings.find(|(_, text)| can_be_path(text))?;
        strings.next();
        Some(text)
    })
}

fn between_quotes(code: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut quotes = code.match_indices(['"', '\'']).map(|(at, _)| at).peekable();
    std::iter::from_fn(move || {
        let open = quotes.next()?;
        let close = *quotes.peek()?;
        Some((open, &code[open + 1..close]))
    })
}

fn can_be_path(text: &str) -> bool {
    !text.contains('\n') && (2..=300).contains(&text::length(text))
}

fn is_taken(before: &str) -> bool {
    let call = before.trim_end().strip_suffix('(').map(str::trim_end);
    call.is_some_and(|call| FOLDER_CALLS.iter().any(|name| call.ends_with(name)))
}

#[cfg(test)]
mod tests;
