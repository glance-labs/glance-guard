//! Reads the text of a word: what a backslash quotes, and the globs, braces and
//! extended globs outside quotes.

use super::{Known, Piece, literal, opens_code};
use std::ops::Range;

/// Removes each backslash before a character `special` names. A line break goes
/// with its backslash. Any other backslash stays.
pub(super) fn unescape(text: &str, special: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match if c == '\\' { chars.next() } else { None } {
            Some('\n') if special('\n') => {}
            Some(next) if special(next) => out.push(next),
            next => {
                out.push(c);
                out.extend(next);
            }
        }
    }
    out
}

/// What `$'…'` stands for. The parser's own reading drops escapes it does not
/// know, and bash keeps them.
pub(super) fn ansi_c(text: &str) -> String {
    // UTF-16, because two `\u` escapes can spell the halves of one character.
    let mut out: Vec<u16> = Vec::new();
    // `\xHH` and `\NNN` are bytes, and a run of them can spell one character.
    let mut bytes: Vec<u8> = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let number = |skip: usize, most: usize, radix: u32| {
            let digits = rest.get(skip..).unwrap_or_default().bytes().take(most);
            let end = skip
                + digits
                    .take_while(|b| char::from(*b).is_digit(radix))
                    .count();
            let value = u32::from_str_radix(rest.get(skip..end)?, radix).ok()?;
            Some((value, &rest[end..]))
        };
        let escape = rest.strip_prefix('\\').and_then(|rest| rest.chars().next());
        let byte = match escape {
            Some('x') => number(2, 2, 16),
            Some('0'..='7') => number(1, 3, 8),
            _ => None,
        };
        if let Some((value, after)) = byte {
            let [value, ..] = value.to_le_bytes();
            if value == 0 {
                break;
            }
            bytes.push(value);
            rest = after;
            continue;
        }
        out.extend(String::from_utf8_lossy(&std::mem::take(&mut bytes)).encode_utf16());
        let after = |length: usize| rest.get(length..).unwrap_or_default();
        let (written, after) = match escape {
            None => (u32::from(c), after(c.len_utf8())),
            Some('a') => (7, after(2)),
            Some('b') => (8, after(2)),
            Some('e' | 'E') => (27, after(2)),
            Some('f') => (12, after(2)),
            Some('n') => (10, after(2)),
            Some('r') => (13, after(2)),
            Some('t') => (9, after(2)),
            Some('v') => (11, after(2)),
            Some(same @ ('\\' | '\'' | '"' | '?')) => (u32::from(same), after(2)),
            Some('\n') => {
                rest = after(2);
                continue;
            }
            Some('c') => match after(2).chars().next() {
                // A backslash is the one operand written as a pair.
                Some('\\') => {
                    let pair = after(3).starts_with('\\');
                    (28, after(3 + usize::from(pair)))
                }
                Some('?') => (127, after(3)),
                Some(key) => (u32::from(key) & 31, after(2 + key.len_utf8())),
                None => {
                    out.extend("\\c".encode_utf16());
                    break;
                }
            },
            Some(letter) => {
                let most = match letter {
                    'u' => 4,
                    'U' => 8,
                    _ => 0,
                };
                let code = number(2, most, 16).filter(|(code, _)| *code <= 0x10_FFFF);
                code.unwrap_or_else(|| {
                    // Not an escape, so the backslash is text.
                    (u32::from('\\'), after(1))
                })
            }
        };
        // bash ends the string at a NUL.
        if written == 0 {
            break;
        }
        match char::from_u32(written) {
            Some(written) => out.extend_from_slice(written.encode_utf16(&mut [0; 2])),
            None => out.extend(u16::try_from(written)),
        }
        rest = after;
    }
    out.extend(String::from_utf8_lossy(&bytes).encode_utf16());
    String::from_utf16_lossy(&out)
}

/// One character that is syntax outside quotes, or a stretch that is not.
struct Unit {
    at: Range<usize>,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Characters with no meaning here, or one a backslash quotes.
    Plain,
    /// Already a piece.
    Known,
    Syntax(u8),
}

/// The unquoted text of one word, cut into units, with every bracket matched in
/// one pass so that a word of nothing but brackets costs no more than another.
pub(super) struct Scan<'a> {
    source: &'a str,
    units: Vec<Unit>,
    /// For a `{`, `(` or `[` that opens a group: the unit that closes it.
    closes: Vec<Option<usize>>,
    extended: bool,
    /// Code is in it that no piece holds.
    pub(super) hides_code: bool,
}

impl<'a> Scan<'a> {
    pub(super) fn new(
        source: &'a str,
        parsed: &str,
        at: Range<usize>,
        known: &Known,
        extended: bool,
    ) -> Self {
        let bytes = source.as_bytes();
        let end = at.end.min(bytes.len());
        let mut units: Vec<Unit> = Vec::new();
        let mut hides_code = false;
        let mut known = known.iter().map(|(at, _)| at).peekable();
        let mut i = at.start;
        while i < end {
            if let Some(piece) = known.next_if(|piece| piece.start <= i) {
                let at = i..piece.end.max(i);
                i = at.end;
                let kind = Kind::Known;
                units.push(Unit { at, kind });
                continue;
            }
            // [`mask`] took a line break between two words for one in quotes.
            let joined = extended
                && bytes[i..].starts_with(b"\\\n")
                && parsed.as_bytes().get(i + 1) != Some(&b'\n');
            let process = matches!(bytes[i..], [b'<' | b'>', b'(', ..]);
            hides_code |= joined || process || opens_code(bytes, i);
            let syntax = b"{},.()*?[]!^:=+@".contains(&bytes[i]);
            let next = match bytes[i] {
                b'\\' => {
                    let width = source.get(i + 1..).and_then(|rest| rest.chars().next());
                    i + 1 + width.map_or(0, char::len_utf8)
                }
                _ => i + 1,
            };
            let kind = match bytes[i] {
                byte if syntax => Kind::Syntax(byte),
                _ => Kind::Plain,
            };
            match units.last_mut() {
                Some(last) if kind == Kind::Plain && last.kind == Kind::Plain => last.at.end = next,
                _ => units.push(Unit { at: i..next, kind }),
            }
            i = next;
        }
        let mut scan = Self {
            source,
            extended,
            closes: vec![None; units.len()],
            units,
            hides_code,
        };
        scan.match_groups();
        scan.match_brackets();
        // bash has no other `(` in a word, and in zsh it can run code: `a(e:b:)`.
        let grouped = |unit: usize| {
            let before = unit
                .checked_sub(1)
                .and_then(|before| scan.units.get(before));
            scan.closes[unit].is_some()
                && before.is_some_and(|before| {
                    let operator = scan
                        .slice(before.at.clone())
                        .ends_with(['?', '*', '+', '@', '!']);
                    operator && before.kind != Kind::Plain
                })
        };
        let stray = (0..scan.units.len()).any(|unit| scan.is(unit, b'(') && !grouped(unit));
        scan.hides_code |= extended && stray;
        scan
    }

    fn is(&self, unit: usize, byte: u8) -> bool {
        self.units
            .get(unit)
            .is_some_and(|unit| unit.kind == Kind::Syntax(byte))
    }

    /// A `(` is a group only behind one of these.
    fn is_operator(&self, unit: usize) -> bool {
        b"?*+@!".iter().any(|&byte| self.is(unit, byte))
    }

    fn match_groups(&mut self) {
        // Each open group, and whether a `,` or `..` makes it a brace expansion.
        let mut open: Vec<(usize, bool)> = Vec::new();
        for unit in 0..self.units.len() {
            let Kind::Syntax(byte) = self.units[unit].kind else {
                continue;
            };
            match byte {
                b'{' | b'(' => open.push((unit, false)),
                b',' => open.last_mut().into_iter().for_each(|o| o.1 = true),
                b'.' if self.is(unit + 1, b'.') => {
                    open.last_mut().into_iter().for_each(|o| o.1 = true);
                }
                b'}' => {
                    if let Some((start, expands)) = open.pop_if(|(at, _)| self.is(*at, b'{')) {
                        self.closes[start] = expands.then_some(unit);
                    }
                }
                b')' => {
                    while let Some((start, _)) = open.pop() {
                        if self.is(start, b'(') {
                            self.closes[start] = Some(unit);
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Where each `[…]` pattern ends, worked out from the right.
    fn match_brackets(&mut self) {
        let count = self.units.len();
        // `ends[i]`: the `]` that closes a pattern whose next member is unit `i`.
        let mut ends: Vec<Option<usize>> = vec![None; count + 1];
        // The nearest `]` at or after the unit.
        let mut nearest: Vec<Option<usize>> = vec![None; count + 2];
        for unit in (0..count).rev() {
            let here = self.is(unit, b']').then_some(unit);
            nearest[unit] = here.or(nearest[unit + 1]);
            let after = |unit: usize| ends.get(unit).copied().flatten();
            ends[unit] = match self.units[unit].kind {
                Kind::Syntax(b']') => Some(unit),
                Kind::Syntax(b'[') => {
                    // `[:alpha:]`, `[=a=]` or `[.a.]` inside a pattern is one member.
                    let class = nearest.get(unit + 2).copied().flatten().filter(|&close| {
                        let kind = self.units[unit + 1].kind;
                        close > unit + 2
                            && self.units[close - 1].kind == kind
                            && b":=.".iter().any(|&byte| kind == Kind::Syntax(byte))
                    });
                    after(class.unwrap_or(unit) + 1)
                }
                _ => after(self.closes[unit].unwrap_or(unit) + 1),
            };
            if self.is(unit, b'[') {
                let negated = self.is(unit + 1, b'!') || self.is(unit + 1, b'^');
                let first = unit + 1 + usize::from(negated);
                // A `]` in first place is a member.
                let first = first + usize::from(self.is(first, b']'));
                self.closes[unit] = ends.get(first).copied().flatten();
            }
        }
    }

    /// The pieces of the word. `known` yields the ones already made, in order.
    pub(super) fn pieces(
        &self,
        known: &mut impl Iterator<Item = (Range<usize>, Piece)>,
    ) -> Vec<Piece> {
        let mut out = Vec::new();
        // Where the text not yet in a piece starts.
        let mut from = self.units.first().map_or(0, |unit| unit.at.start);
        let mut i = 0;
        while let Some(unit) = self.units.get(i) {
            let extended = self.extended_glob(i);
            let last = match unit.kind {
                Kind::Known => Some(i),
                _ if extended.is_some() => extended,
                Kind::Syntax(b'{' | b'[') => self.closes[i],
                _ if self.is(i + 1, b'(') => None,
                Kind::Syntax(b'?') => Some(i),
                Kind::Syntax(b'*') => {
                    let next = |&next: &usize| self.is(next, b'*') && !self.is(next + 1, b'(');
                    Some(i + (i + 1..self.units.len()).take_while(next).count())
                }
                _ => None,
            };
            let Some(last) = last else {
                i += 1;
                continue;
            };
            self.literal(from..unit.at.start, &mut out);
            from = self.units[last].at.end;
            let text = || self.slice(unit.at.start..from).to_owned();
            match unit.kind {
                Kind::Known => {
                    let piece = known.next().map(|(_, piece)| piece);
                    let operator = match &piece {
                        Some(Piece::Variable { text, .. }) if self.extended => {
                            text.get(1..).filter(|n| ["?", "*", "@", "!"].contains(n))
                        }
                        _ => None,
                    };
                    let operator = operator.map(str::to_owned);
                    out.extend(piece);
                    // In `$*(.)` the parentheses are a glob qualifier of the value.
                    if let Some(operator) = operator
                        && self.is(i + 1, b'(')
                        && let Some(close) = self.closes[i + 1]
                    {
                        let group = from..self.units[close].at.end;
                        from = group.end;
                        out.push(Piece::ExtendedGlob {
                            text: operator + self.slice(group),
                            inside: self.inside(i + 2..close, known),
                        });
                        i = close + 1;
                        continue;
                    }
                }
                Kind::Syntax(b'{') => out.push(Piece::Brace {
                    text: text(),
                    inside: self.inside(i + 1..last, known),
                }),
                _ if extended.is_some() => out.push(Piece::ExtendedGlob {
                    text: text(),
                    inside: self.inside(i + 2..last, known),
                }),
                _ => out.push(Piece::Glob {
                    text: text(),
                    inside: self.inside(i + 1..last, known),
                }),
            }
            i = last + 1;
        }
        self.literal(
            from..self.units.last().map_or(0, |unit| unit.at.end),
            &mut out,
        );
        out
    }

    /// The unit that closes an extended glob starting here.
    fn extended_glob(&self, unit: usize) -> Option<usize> {
        let starts = self.extended && self.is_operator(unit) && self.is(unit + 1, b'(');
        self.closes
            .get(unit + 1)
            .copied()
            .flatten()
            .filter(|_| starts)
    }

    /// What a group holds, flat: groups nest as deep as the word is long, and
    /// only what is in them matters.
    fn inside(
        &self,
        units: Range<usize>,
        known: &mut impl Iterator<Item = (Range<usize>, Piece)>,
    ) -> Vec<Piece> {
        let mut out = Vec::new();
        for unit in units {
            let at = self.units[unit].at.clone();
            if self.units[unit].kind == Kind::Known {
                out.extend(known.next().map(|(_, piece)| piece));
                continue;
            }
            if self.extended_glob(unit).is_some() {
                let (text, inside) = Default::default();
                out.push(Piece::ExtendedGlob { text, inside });
            }
            self.literal(at, &mut out);
        }
        out
    }

    fn slice(&self, at: Range<usize>) -> &str {
        self.source.get(at).unwrap_or_default()
    }

    fn literal(&self, at: Range<usize>, out: &mut Vec<Piece>) {
        let text = self.slice(at);
        if !text.is_empty() {
            out.push(literal(text.to_owned(), unescape(text, |_| true)));
        }
    }
}
