//! Which control surface a shell word can name when parts of it are unknown.

use super::names::{self, GIT_DIR, GLANCE_DIR, HOOKS_DIR, SKILL_DIR, SURFACE_DIRS, SURFACE_FILES};
use crate::shell::{Part, Word};

/// Extensions no control surface ends in, and no agent loads as code or
/// instructions. The guard's own state must never use one of these.
const INERT: [&str; 7] = ["txt", "log", "out", "csv", "diff", "patch", "tmp"];

/// The word with a placeholder for its unknown file name, when that name ends in
/// a harmless extension and so cannot be a surface itself.
///
/// The folder still can be one, so it stays: `.claude/commands/$R.txt` is
/// judged as a file in `.claude/commands/`.
pub(crate) fn with_inert_name(word: &Word) -> Option<Word> {
    let parts = &word.0;
    if parts.contains(&Part::Unknown { splits: true }) {
        return None;
    }
    let is_open = |part: &Part| !matches!(part, Part::Literal(_));
    let (open, ending) = parts.split_at(parts.iter().rposition(is_open)? + 1);
    let ending: String = ending.iter().filter_map(literal).collect();
    if ending.contains('/') || !names::has_extension(&ending, &INERT) {
        return None;
    }
    // Without a written `/` nothing separates folder from name: `$R.txt` can be any path.
    let (at, folder) = (open.iter().enumerate().rev())
        .find_map(|(at, part)| Some((at, literal(part)?.rsplit_once('/')?.0)))?;
    let mut named: Vec<Part> = open.iter().take(at).cloned().collect();
    named.push(Part::Literal(format!("{folder}/")));
    named.push(Part::Literal(format!("__glance_inert__{ending}")));
    Some(Word(named))
}

fn literal(part: &Part) -> Option<&str> {
    match part {
        Part::Literal(text) => Some(text),
        _ => None,
    }
}

/// The first control-surface name that a glob in this word can match.
///
/// Dotfiles count as matched: `dotglob` or zsh's `GLOB_DOTS` may be on.
pub(crate) fn glob_surface(word: &Word) -> Option<&'static str> {
    let is_glob = |component: &[&Part]| component.iter().any(|p| matches!(p, Part::Glob(_)));
    let pieces = split_at_slashes(word);
    let mut parent: Option<Vec<&Part>> = None;
    for component in components(&pieces) {
        let globs = is_glob(&component);
        if globs || parent.as_deref().is_some_and(is_glob) {
            let pattern: Vec<Token> = component.iter().flat_map(|part| tokens(part)).collect();
            let folders = [GIT_DIR, GLANCE_DIR, HOOKS_DIR];
            let files = SURFACE_FILES.map(|(file, ..)| file);
            let mut probes = SURFACE_DIRS.into_iter().chain(folders).chain(files);
            if let Some(name) = probes.find(|name| globs && matches(&pattern, name)) {
                return Some(name);
            }
            // `skills` only counts where an agent reads it: `src/skill*` is source.
            if matches(&pattern, SKILL_DIR) && holds_skills(parent.as_deref()) {
                return Some(SKILL_DIR);
            }
        }
        parent = Some(component);
    }
    None
}

/// The word's parts with every literal cut at its slashes. `None` stands for a slash.
fn split_at_slashes(word: &Word) -> Vec<Option<Part>> {
    let mut out = Vec::new();
    for part in &word.0 {
        let Part::Literal(text) = part else {
            out.push(Some(part.clone()));
            continue;
        };
        for (at, piece) in text.split('/').enumerate() {
            if at > 0 {
                out.push(None);
            }
            if !piece.is_empty() {
                out.push(Some(Part::Literal(piece.to_owned())));
            }
        }
    }
    out
}

/// The path's components, without `.`: `./sk*` is `sk*`.
fn components(pieces: &[Option<Part>]) -> impl Iterator<Item = Vec<&Part>> {
    pieces
        .split(Option::is_none)
        .map(|component| component.iter().flatten().collect::<Vec<_>>())
        .filter(|component| !matches!(component[..], [Part::Literal(name) | Part::Glob(name)] if name == "."))
}

/// Can `skills/` sit here: at the root, or directly in an agent folder?
fn holds_skills(parent: Option<&[&Part]>) -> bool {
    let Some(parent) = parent else {
        return true;
    };
    let read = parent.iter().map(|part| match part {
        Part::Literal(text) | Part::Glob(text) => Some(text.as_str()),
        Part::Unknown { .. } => None,
    });
    match (read.collect::<Option<String>>(), parent.first()) {
        (Some(name), _) => names::is_agent_folder(&name),
        // A name with a part only the shell knows may be any agent folder.
        (None, Some(Part::Literal(text) | Part::Glob(text))) => text.starts_with('.'),
        _ => false,
    }
}

/// One step of a glob, matched against a name without a slash in it.
#[derive(Debug, PartialEq)]
enum Token {
    /// Any text, or none.
    Run,
    /// Any one character.
    One,
    Char(char),
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

impl Token {
    fn accepts(&self, c: char) -> bool {
        // Windows ignores the case of a name.
        let spellings = match cfg!(windows) {
            true => [c.to_ascii_lowercase(), c.to_ascii_uppercase()],
            false => [c; 2],
        };
        match self {
            Self::Run | Self::One => true,
            Self::Char(one) => spellings.contains(one),
            Self::Class { negated, ranges } => {
                let within = |c: &char| ranges.iter().any(|(from, to)| (from..=to).contains(&c));
                spellings.iter().any(within) != *negated
            }
        }
    }
}

fn tokens(part: &Part) -> Vec<Token> {
    let text = match part {
        Part::Literal(text) => return text.chars().map(Token::Char).collect(),
        Part::Unknown { .. } => return vec![Token::Run],
        // An extended glob, or a negated class, is not read: it can be anything.
        Part::Glob(text) if text.contains(['(', ')', '@', '!', '+']) => return vec![Token::Run],
        Part::Glob(text) => text,
    };
    let mut out = Vec::new();
    let mut rest = text.as_str();
    // False once no `]` is left, so a run of `[` is not searched again for each one.
    let mut can_close = true;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        out.push(match c {
            '*' => Token::Run,
            '?' => Token::One,
            '[' if can_close => match class(rest) {
                Some((class, tail)) => {
                    rest = tail;
                    class
                }
                None => {
                    can_close = false;
                    Token::Char('[')
                }
            },
            c => Token::Char(c),
        });
    }
    out
}

/// Reads a class after its `[`, and the text after its `]`.
fn class(rest: &str) -> Option<(Token, &str)> {
    // The first character belongs to the class even when it is a `]`.
    let first = rest.chars().next()?.len_utf8();
    let close = first + rest[first..].find(']')?;
    let (inside, tail) = (&rest[..close], &rest[close + 1..]);
    // Only this case opens with `]`. The recorded decisions read it as an empty class.
    if inside.starts_with(']') {
        let nothing = Token::Class {
            negated: false,
            ranges: Vec::new(),
        };
        return Some((nothing, tail));
    }
    let (negated, inside) = match inside.strip_prefix('^') {
        Some(inside) => (true, inside),
        None => (false, inside),
    };
    let mut ranges = Vec::new();
    let mut chars = inside.chars().peekable();
    while let Some(from) = chars.next() {
        let mut ahead = chars.clone();
        let to = match (ahead.next(), ahead.next()) {
            (Some('-'), Some(to)) => {
                chars = ahead;
                to
            }
            _ => from,
        };
        // A backward range has no meaning the guard can rely on, so it can be anything.
        if from > to {
            return Some((Token::Run, tail));
        }
        ranges.push((from, to));
    }
    Some((Token::Class { negated, ranges }, tail))
}

pub(super) fn glob_fits(text: &str, name: &str) -> bool {
    if !text.contains(['*', '?', '[']) {
        return false;
    }
    // These mean something only before a `(`, and `foo@*` fits few names.
    let text = match text.contains('(') {
        true => text.to_owned(),
        false => text.replace("[!", "[^").replace(['@', '+', '!'], "?"),
    };
    matches(&tokens(&Part::Glob(text)), name)
}

/// Does the whole `name` fit the pattern? Keeps every place a match can be at,
/// so no pattern makes it start over.
fn matches(pattern: &[Token], name: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    let mut places = vec![false; name.len() + 1];
    places[0] = true;
    for token in pattern {
        let Some(first) = places.iter().position(|&here| here) else {
            return false;
        };
        if *token == Token::Run {
            places[first..].fill(true);
            continue;
        }
        for at in (0..name.len()).rev() {
            places[at + 1] = places[at] && token.accepts(name[at]);
        }
        places[0] = false;
    }
    places[name.len()]
}

#[cfg(test)]
mod tests;
