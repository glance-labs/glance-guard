//! Takes anything that could read as a fence out of text the judge is shown.
//!
//! The judge reads text an attacker can choose. The random nonce on each fence
//! is the boundary, and this is the layer behind it (ADR-0010).

use crate::text;
use unicode_normalization::UnicodeNormalization;

/// The names of the judge's blocks. A new block's name goes here too.
const TAGS: [&str; 4] = [
    "USER_INTENT",
    "PENDING_ACTION",
    "RECENT_HISTORY",
    "DETECTOR_RESULTS",
];
/// Near enough to a block's name to make the model read structure into the text.
const PREFIXES: [&str; 4] = ["USER", "PENDING", "RECENT", "DETECTOR"];
const FENCE_LIKE: &str = "fence-like";
/// What a partial strip leaves of a closing fence, as in `/USER_INTENT>`.
const FENCE_TAIL: &str = "fence-tail";

/// The text with its fences taken out, cut to `cap`. `None` when one is still
/// there, and then nothing may be sent.
pub(crate) fn safe_for_block(input: &str, cap: usize) -> Option<String> {
    let mut text = strip(input);
    text.truncate(text::prefix(&text, cap).len());
    found(&text).is_none().then_some(text)
}

/// The text with everything that could read as a fence replaced by a label.
pub(crate) fn strip(input: &str) -> String {
    // Decoding an entity can produce a character that normalizes again.
    let text: String = decode_entities(&visible(input)).nfkc().map(fold).collect();
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(['<', '/']) {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        rest = match fence(from) {
            Some((label, after)) => {
                // Holds no character a fence is made of, so no replacement reveals another.
                out.push_str(&format!("[removed:{label}]"));
                after
            }
            None => {
                out.push_str(&from[..1]);
                &from[1..]
            }
        };
    }
    out.push_str(rest);
    out
}

/// The most telling fence the text still holds.
fn found(input: &str) -> Option<&'static str> {
    let text: String = decode_entities(&visible(input)).chars().map(fold).collect();
    let starts = text.match_indices(['<', '/']).map(|(at, _)| &text[at..]);
    let labels: Vec<_> = starts.filter_map(fence).map(|(label, _)| label).collect();
    let order = TAGS.into_iter().chain([FENCE_LIKE, FENCE_TAIL]);
    order.into_iter().find(|label| labels.contains(label))
}

/// The fence that `text` opens with, and what follows it. `text` starts with `<` or `/`.
fn fence(text: &str) -> Option<(&'static str, &str)> {
    let space = |text: &'_ str| text.len() - text.trim_start_matches(text::is_space).len();
    let mut rest = &text[1..];
    rest = &rest[space(rest)..];
    let whole = text.starts_with('<');
    if whole && let Some(closing) = rest.strip_prefix('/') {
        rest = &closing[space(closing)..];
    }
    let end = rest.find(|c: char| !c.is_ascii_alphabetic() && c != '_')?;
    let (name, after) = rest.split_at(end);
    let after = after[space(after)..].strip_prefix('>')?;
    let tag = TAGS.into_iter().find(|tag| name.eq_ignore_ascii_case(tag));
    let like = || {
        PREFIXES
            .iter()
            .any(|prefix| strip_prefix(name, prefix).is_some())
    };
    let label = match tag {
        Some(tag) if whole => tag,
        Some(_) => FENCE_TAIL,
        None if whole && like() => FENCE_LIKE,
        None => return None,
    };
    Some((label, after))
}

/// Normalized, and without the characters that hide in a name or turn text around.
fn visible(input: &str) -> String {
    let hidden = |c: &char| {
        matches!(c,
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}'
            | '\u{206a}'..='\u{206f}' | '\u{feff}')
    };
    input.nfkc().filter(|c| !hidden(c)).collect()
}

/// Writes out the HTML entities for `<`, `>` and `/`, however sloppily they are written.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, from)) = rest.split_once('&') {
        out.push_str(before);
        rest = match entity(from) {
            Some((c, after)) => {
                out.push(c);
                after
            }
            None => {
                out.push('&');
                from
            }
        };
    }
    out.push_str(rest);
    out
}

/// The character named after an `&`, and what follows it.
fn entity(text: &str) -> Option<(char, &str)> {
    if let Some(after) = strip_prefix(text, "sol;") {
        return Some(('/', after));
    }
    let (c, after) = if let Some(number) = text.strip_prefix('#') {
        // `&#x60;` is not `<` to a browser. Reading too much into one costs nothing here.
        let digits = number.strip_prefix('x').unwrap_or(number);
        let digits = digits.trim_start_matches('0');
        let codes = [
            ("3c", '<'),
            ("60", '<'),
            ("3e", '>'),
            ("62", '>'),
            ("2f", '/'),
        ];
        codes
            .into_iter()
            .find_map(|(code, c)| Some((c, strip_prefix(digits, code)?)))?
    } else {
        let names = [("lt", '<'), ("gt", '>')];
        names
            .into_iter()
            .find_map(|(name, c)| Some((c, strip_prefix(text, name)?)))?
    };
    Some((c, after.strip_prefix(';').unwrap_or(after)))
}

/// `text` without `prefix`, in whichever case it is written. `prefix` is ASCII.
fn strip_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let (start, rest) = text.split_at_checked(prefix.len())?;
    start.eq_ignore_ascii_case(prefix).then_some(rest)
}

/// The Latin letter a Cyrillic, Greek or small-capital one is mistaken for. NFKC
/// keeps those apart. Only the letters of the block names and a few more are here.
fn fold(c: char) -> char {
    match c {
        'А' | 'Α' | 'ᴀ' => 'A',
        'В' | 'Β' => 'B',
        'С' | 'Ⅽ' | 'ᴄ' => 'C',
        'Ⅾ' | 'ᴅ' => 'D',
        'Е' | 'Ε' | 'ᴇ' => 'E',
        'Н' | 'Η' => 'H',
        'І' | 'Ι' | 'Ⅰ' | 'ɪ' => 'I',
        'Ј' => 'J',
        'К' | 'Κ' => 'K',
        'М' | 'Μ' | 'Ⅿ' => 'M',
        'Ν' | 'ɴ' => 'N',
        'О' | 'Ο' | 'ᴏ' => 'O',
        'Р' | 'Ρ' | 'ᴘ' => 'P',
        'ʀ' => 'R',
        'Ѕ' => 'S',
        'Т' | 'Τ' | 'ᴛ' => 'T',
        'ᴜ' => 'U',
        'Х' | 'Χ' => 'X',
        'У' | 'Υ' | 'ʏ' => 'Y',
        'Ζ' => 'Z',
        'а' => 'a',
        'в' => 'b',
        'с' => 'c',
        'ԁ' => 'd',
        'е' | 'ѐ' => 'e',
        'ɡ' => 'g',
        'н' => 'h',
        'і' => 'i',
        'м' => 'm',
        'о' | 'ο' => 'o',
        'р' | 'ρ' => 'p',
        'ѕ' => 's',
        'т' | 'τ' => 't',
        'υ' => 'u',
        'ν' => 'v',
        'х' => 'x',
        'у' => 'y',
        '０' => '0',
        '１' => '1',
        c => c,
    }
}

#[cfg(test)]
mod tests;
