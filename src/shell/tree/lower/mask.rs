//! Rewrites what the parser gets wrong into text it reads right.
//!
//! The parser splits `{a,b}$(x)` into two words and loses count of the escapes in
//! `"\"$(x)"`. So each brace that belongs to a word and each escaped character
//! that matters becomes a comma. Only text changes, and the length stays: a place
//! in one is a place in the other, and what a word holds is read from the source.

/// How many `${` can be open at once, and how many here-documents and `(` in the
/// middle of a word there can be. The parser reads to the end of the line or the
/// word for each, which can take a minute.
const MAX_COUNT: usize = 1_000;

/// The text the parser gets. None for more than [`MAX_COUNT`].
pub(super) fn mask(source: &str) -> Option<String> {
    struct Open {
        kind: u8,
        /// `"…"` was open around it.
        double: bool,
        /// It is part of a word, as `$(…)` is and a subshell is not.
        in_word: bool,
        /// It follows another `(`, so a `<<` in it is most likely a shift.
        arithmetic: bool,
    }
    let mut bytes = source.as_bytes().to_vec();
    let mut open: Vec<Open> = Vec::new();
    let mut groups = 0_usize;
    let mut double = false;
    // A `'…'` is open, and whether it is `$'…'`, where a backslash can quote a `'`.
    let mut single: Option<bool> = None;
    let mut heredocs: Vec<Heredoc> = Vec::new();
    let mut all_heredocs = 0_usize;
    let mut in_words = 0_usize;
    // Each `[` inside a word of this line, as in `$[ 1 ]` and `a[ 1 ]=b`.
    let mut subscripts = 0_usize;
    // The character before, as far as it tells whether a word goes on.
    let mut last = b' ';
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        let next = bytes.get(i + 1).copied().unwrap_or(b' ');
        let mut width = 1;
        match byte {
            b'\\' => {
                // Also inside `'…'`, where it quotes nothing: the pairs stay in
                // step, so an escape after the quote is seen as one.
                let matters = b"{}\"\\$`".contains(&next)
                    || (next == b'\n' && double)
                    || (next == b'\'' && single == Some(true));
                if matters && i + 1 < bytes.len() {
                    bytes[i + 1] = b',';
                }
                if matters || single != Some(false) {
                    width = 2;
                }
            }
            b'\'' if single.is_some() => single = None,
            _ if single.is_some() => {}
            b'\'' if !double => single = Some(last == b'$'),
            b'"' => double = !double,
            b'\n' if !double && !heredocs.is_empty() => {
                for heredoc in heredocs.drain(..) {
                    let end = heredoc.end(source.as_bytes(), i + 1);
                    mask_escapes(&mut bytes[i + 1..end]);
                    if !heredoc.quoted {
                        in_words += unclosed_opens(&bytes[i + 1..end]);
                    }
                    if in_words > MAX_COUNT {
                        return None;
                    }
                    i = end - 1;
                }
            }
            b'#' if !double && ends_word(last) => {
                let line = bytes[i..].iter().take_while(|b| **b != b'\n');
                width = line.count();
                bytes[i..i + width].fill(b' ');
            }
            b'<' if bytes[i..].starts_with(b"<<<") => width = 3,
            b'<' if next == b'<' && !double && open.last().is_none_or(|top| !top.arithmetic) => {
                let (heredoc, length) = Heredoc::new(&bytes[i..]);
                heredocs.push(heredoc);
                all_heredocs += 1;
                if all_heredocs > MAX_COUNT {
                    return None;
                }
                width = length;
            }
            b'$' if next == b'{' => {
                if open.len() - groups > MAX_COUNT {
                    return None;
                }
                open.push(Open {
                    kind: b'{',
                    double,
                    in_word: true,
                    arithmetic: false,
                });
                width = 2;
            }
            b'(' if !double || last == b'$' => {
                let goes_on = last == b')' || !ends_word(last);
                in_words += usize::from(goes_on && !b"$<>(".contains(&last));
                if in_words > MAX_COUNT {
                    return None;
                }
                open.push(Open {
                    kind: b'(',
                    double,
                    in_word: b"$<>?*+@!(".contains(&last),
                    arithmetic: last == b'(',
                });
                groups += 1;
                double = false;
            }
            b')' if !double && groups > 0 => {
                while let Some(closed) = open.pop() {
                    if closed.kind == b'(' {
                        double = closed.double;
                        groups -= 1;
                        last = if closed.in_word { b'_' } else { b')' };
                        break;
                    }
                }
                i += 1;
                continue;
            }
            b'[' if !double && !ends_word(last) && last != b'[' => subscripts += 1,
            b']' if !double && subscripts > 0 => subscripts -= 1,
            // The parser makes a word of its own of a leading `]`.
            b']' if ends_word(last) => {
                let pair = usize::from(next == b']');
                if bytes.get(i + pair + 1).is_some_and(|b| !ends_word(*b)) {
                    bytes[i..=i + pair].fill(b',');
                    width = pair + 1;
                }
            }
            b'{' => match descriptor(&bytes[i..]) {
                0 if ends_word(next) => {}
                0 => bytes[i] = b',',
                length => width = length,
            },
            b'}' => {
                let closes = open.pop_if(|top| top.kind == b'{' && top.double == double);
                let before = bytes[..i].trim_ascii_end();
                let is_word = !ends_word(last)
                    || !ends_word(next)
                    || before.ends_with(b">")
                    || before.ends_with(b"<");
                if closes.is_none() && is_word {
                    bytes[i] = b',';
                }
            }
            _ => {}
        }
        if matches!(byte, b'\n' | b';') {
            subscripts = 0;
        }
        last = if width == 1 { byte } else { b'_' };
        i += width;
    }
    // Only ASCII took the place of ASCII, so this does not fail.
    String::from_utf8(bytes).ok()
}

fn unclosed_opens(body: &[u8]) -> usize {
    let mut braces = 0_usize;
    let mut parens = 0_usize;
    let mut i = 0;
    while i < body.len() {
        if body[i] == b'$' && body.get(i + 1) == Some(&b'{') {
            braces += 1;
            i += 2;
            continue;
        }
        match body[i] {
            b'}' => braces = braces.saturating_sub(1),
            b'(' => parens += 1,
            b')' => parens = parens.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    braces + parens
}

/// Masks what a backslash quotes in the body of a here-document.
fn mask_escapes(body: &mut [u8]) {
    let mut i = 0;
    while i + 1 < body.len() {
        let escape = body[i] == b'\\';
        if escape && b"\\$`".contains(&body[i + 1]) {
            body[i + 1] = b',';
        }
        i += if escape { 2 } else { 1 };
    }
}

/// A here-document whose body has yet to come.
struct Heredoc {
    delimiter: Vec<u8>,
    /// `<<-`, which drops the tabs that start a line.
    indented: bool,
    /// The delimiter is quoted, so the body is not expanded.
    quoted: bool,
}

impl Heredoc {
    /// Reads `<<WORD`, and returns its length too.
    fn new(bytes: &[u8]) -> (Self, usize) {
        let indented = bytes.get(2) == Some(&b'-');
        let mut i = if indented { 3 } else { 2 };
        while matches!(bytes.get(i), Some(b' ' | b'\t')) {
            i += 1;
        }
        let mut delimiter = Vec::new();
        let mut quote = None;
        let mut quoted = false;
        while let Some(&byte) = bytes.get(i) {
            match byte {
                _ if quote == Some(byte) => quote = None,
                b'\'' | b'"' if quote.is_none() => {
                    quoted = true;
                    quote = Some(byte);
                }
                b'\\' if quote != Some(b'\'') => {
                    quoted = true;
                    i += 1;
                    delimiter.extend(bytes.get(i));
                }
                _ if quote.is_none() && ends_word(byte) => break,
                _ => delimiter.push(byte),
            }
            i += 1;
        }
        let heredoc = Self {
            delimiter,
            indented,
            quoted,
        };
        (heredoc, i.min(bytes.len()))
    }

    /// Where the line of the delimiter ends, its line break included.
    fn end(&self, bytes: &[u8], from: usize) -> usize {
        let mut end = from;
        for line in bytes[from..].split_inclusive(|b| *b == b'\n') {
            end += line.len();
            let line = line.strip_suffix(b"\n").unwrap_or(line);
            let tabs = line.iter().take_while(|b| self.indented && **b == b'\t');
            if line[tabs.count()..] == *self.delimiter {
                break;
            }
        }
        end
    }
}

pub(super) fn ends_word(byte: u8) -> bool {
    b" \t\n;&|()<>".contains(&byte)
}

/// The length of a `{fd}` right before a redirect, or 0.
fn descriptor(bytes: &[u8]) -> usize {
    let name = bytes.iter().skip(1);
    let name = name.take_while(|b| b.is_ascii_alphanumeric() || **b == b'_');
    let end = name.count() + 1;
    match bytes.get(end..) {
        Some([b'}', b'<' | b'>', ..]) if end > 1 => end + 1,
        _ => 0,
    }
}
