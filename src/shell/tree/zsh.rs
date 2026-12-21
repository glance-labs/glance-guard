//! What zsh reads differently from bash on one command line. Each difference
//! is reported as an [`Unread`], never guessed (ADR-0005).

use super::lower::{self, Node, Piece, Token};
use super::{any_piece, unread};
use crate::shell::Unread;
use crate::shell::words::pattern;
use crate::text;
use regex::Regex;
use std::sync::LazyLock;

type Check = fn(&Token) -> Option<Unread>;

/// One entry per construct that stays visible in a word.
pub(super) const ZSH_WORDS: [Check; 6] = [
    parameter_flags,
    expansion_switch,
    history_modifier,
    subscript,
    glob_qualifier,
    equals_expansion,
];

/// `${(e)x}`: the `(e)` flag runs the value as code.
fn parameter_flags(word: &Token) -> Option<Unread> {
    let flags =
        |piece: &Piece| matches!(piece, Piece::Parameter { text, .. } if text.starts_with("${("));
    any_piece(&word.pieces, &flags).then(|| {
        unread(
            "zsh parameter flags `${(...)...}` (the (e) flag runs code)",
            true,
        )
    })
}

/// `$~x`, `$=x` and `$^x` turn globbing, splitting or brace expansion of the value on.
fn expansion_switch(word: &Token) -> Option<Unread> {
    static SWITCH: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?:^|[^\\])\$\{?[~=^][A-Za-z_]"));
    if !word.text.contains('$') || !SWITCH.is_match(&mask_quotes(&word.text)) {
        return None;
    }
    let why = "a zsh expansion switch (`$~x`, `$=x`, `$^x`) changes how the value expands";
    Some(unread(why, false))
}

/// `$x:h` is a dirname in zsh. bash appends `:h`, or reads `${x:h}` as a substring.
fn history_modifier(word: &Token) -> Option<Unread> {
    static INSIDE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"^\$\{[A-Za-z_][A-Za-z0-9_]*:[aAcehlpqQrstux]"));
    let modifies = |piece: &Piece| match piece {
        Piece::Literal { value, .. } => {
            let mut chars = value.chars();
            let letter = |c: char| "aAcehlpqQrstux&".contains(c);
            chars.next() == Some(':') && chars.next().is_some_and(letter)
        }
        _ => false,
    };
    if let Some(text) = after_variable(word, modifies) {
        let why = format!("a zsh history modifier ({text}) changes the path");
        return Some(unread(why, false));
    }
    let inside =
        |piece: &Piece| matches!(piece, Piece::Parameter { text, .. } if INSIDE.is_match(text));
    any_piece(&word.pieces, &inside)
        .then(|| unread("a zsh history modifier `${x:h}` changes the path", false))
}

/// `$a[2,-1]` is a substring in zsh and a glob in bash.
fn subscript(word: &Token) -> Option<Unread> {
    let text = after_variable(word, |piece| text_of(piece).starts_with('['))?;
    let why = format!("a zsh subscript ({text}) selects part of the value");
    Some(unread(why, false))
}

/// `*(e:'cmd':)` runs code for each match in zsh. bash reads an extended glob.
fn glob_qualifier(word: &Token) -> Option<Unread> {
    let extended = |piece: &Piece| matches!(piece, Piece::ExtendedGlob { .. });
    any_piece(&word.pieces, &extended).then(|| {
        unread(
            "a glob qualifier `*(...)`, which zsh can use to run code",
            true,
        )
    })
}

/// `=tee` is the path of tee in zsh, and plain text in bash.
fn equals_expansion(word: &Token) -> Option<Unread> {
    let mut chars = word.text.chars();
    let named = |c: char| c.is_ascii_alphanumeric() || "_.+-".contains(c);
    (chars.next() == Some('=') && chars.next().is_some_and(named)).then(|| {
        let why = "zsh `=cmd` expansion replaces the word with a command's path";
        unread(why, false)
    })
}

/// The differences in one command line, and whether the parser dropped any code.
pub(super) fn zsh_differences(source: &str, syntax: &lower::Syntax) -> Vec<Unread> {
    static NUMERIC: LazyLock<Regex> = LazyLock::new(|| pattern("<[0-9]*-[0-9]*>"));
    static DISOWN: LazyLock<Regex> = LazyLock::new(|| pattern("&[!|]"));
    static CLOBBER: LazyLock<Regex> = LazyLock::new(|| pattern(">>?!"));
    let mut out = Vec::new();
    let mut seen = [false; ZSH_WORDS.len()];
    // These three leave no trace in the tree, so they are looked for in the text.
    let masked = mask_quotes(source);
    if NUMERIC.is_match(&masked) {
        let why = "a zsh numeric glob `<a-b>`, which bash reads as redirections";
        out.push(unread(why, false));
    }
    let ends_word = |end: usize| masked[end..].chars().next().is_none_or(text::is_space);
    if DISOWN
        .find_iter(&masked)
        .any(|found| ends_word(found.end()))
    {
        out.push(unread("the zsh `&!` / `&|` suffix", false));
    }
    if CLOBBER.is_match(&masked) {
        out.push(unread("the zsh clobbering redirect `>!`", false));
    }
    each_token(Node::Script(&syntax.script), &mut |word| {
        for (check, seen) in ZSH_WORDS.iter().zip(&mut seen) {
            if !*seen && let Some(found) = check(word) {
                *seen = true;
                out.push(found);
            }
        }
    });
    if syntax.hides_code {
        out.push(unread("part of the command does not parse as bash", true));
    }
    out
}

fn each_token(node: Node, visit: &mut dyn FnMut(&Token)) {
    if let Node::Token(token) = node {
        visit(token);
    }
    node.children(&mut |child| each_token(child, visit));
}

/// `$x` and the piece right after it, joined, when `found` picks that piece.
fn after_variable(word: &Token, found: impl Fn(&Piece) -> bool) -> Option<String> {
    word.pieces.windows(2).find_map(|pair| match pair {
        [Piece::Variable { text, .. }, next] if found(next) => {
            Some(format!("{text}{}", text_of(next)))
        }
        _ => None,
    })
}

fn text_of(piece: &Piece) -> &str {
    match piece {
        Piece::Literal { text, .. } | Piece::Glob { text, .. } => text,
        _ => "",
    }
}

/// Blanks out what quotes hold, so that a pattern matches only syntax.
fn mask_quotes(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut quote = None;
    let mut chars = source.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some('"') if c == '\\' => {
                chars.next();
                out.push_str("  ");
            }
            Some(open) if c == open => {
                quote = None;
                out.push(c);
            }
            Some(_) => out.push(' '),
            None => {
                out.push(c);
                match c {
                    '\\' => out.extend(chars.next()),
                    '\'' | '"' => quote = Some(c),
                    _ => {}
                }
            }
        }
    }
    out
}
