//! Reads which files a command writes and deletes from its syntax tree.
//!
//! It follows a value where the scan cannot: `$F` after `F=.mcp.json` names that
//! file, and `$F` after `F=$(mktemp)` names none the guard can know. Each target
//! comes with what its word can become when the shell runs it.
//!
//! Anything not modelled becomes [`Part::Unknown`], never a literal: an unknown
//! costs a question where it could still reach a path that matters, and a wrong
//! literal lets a write through. The command may run under bash, zsh or another
//! shell, so what they read differently is reported in [`Reading::unread`]
//! instead of guessed (ADR-0005).

mod changes;
pub(super) mod download;
pub(super) mod line;
mod lower;
mod walker;
mod zsh;

use super::invocation::unwrap_wrappers;
use super::words::{basename, pattern, strip_quotes};
use super::{Part, Target, Unread, Word, size};
use lower::{Item, Node, Piece, Script, Token};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;
use walker::Walker;
use zsh::zsh_differences;

/// What the tree says about a command.
#[derive(Debug, Default)]
pub(super) struct Reading {
    /// Redirect targets and the operands of programs that write.
    pub(super) writes: Vec<Found>,
    /// What `rm` and its like remove, and what `mv` takes away.
    pub(super) deletes: Vec<Found>,
    pub(super) unread: Vec<Unread>,
}

/// A target, with what it takes to match it to one the scan found.
#[derive(Debug)]
pub(super) struct Found {
    pub(super) target: Target,
    /// The word as written, quotes kept.
    pub(super) text: String,
    /// Its bytes in the command. None for a word read out of a string.
    pub(super) at: Option<Range<usize>>,
}

/// What one call may still parse. Every string it reads is charged here, so
/// nesting cannot multiply the cost.
#[derive(Debug)]
pub(super) struct Budget {
    chars: i64,
    substitutions: i64,
    /// What values may still be copied, so that a variable doubled by each
    /// assignment cannot fill the memory.
    copies: usize,
}

/// The whole copy allowance one call starts with.
pub(super) const WHOLE_COPIES: usize = 16 << 20;

impl Budget {
    pub(super) fn new(limit: super::Size) -> Self {
        Self {
            chars: limit.chars.try_into().unwrap_or(i64::MAX),
            substitutions: limit.substitutions.try_into().unwrap_or(i64::MAX),
            copies: WHOLE_COPIES,
        }
    }

    pub(super) fn is_spent(&self) -> bool {
        self.chars < 0 || self.substitutions < 0
    }

    /// What may still be kept, so a second walk of the same text shares it.
    pub(super) fn copies(&mut self) -> &mut usize {
        &mut self.copies
    }

    pub(super) fn chars_left(&self) -> usize {
        self.chars.try_into().unwrap_or(0)
    }

    /// Charges `source`. False means it must not be parsed.
    pub(super) fn spend(&mut self, source: &str) -> bool {
        let size = size(source);
        let less = |left: i64, spent: usize| left.saturating_sub_unsigned(spent as u64);
        self.chars = less(self.chars, size.chars);
        self.substitutions = less(self.substitutions, size.substitutions);
        !self.is_spent()
    }

    /// Charges `count` values the walk keeps beside the ones it has. False means
    /// to stop keeping them: a long line can ask for this once per command.
    fn count(&mut self, count: usize) -> bool {
        let cost = count.saturating_mul(32);
        let affordable = cost <= self.copies;
        self.copies = self.copies.saturating_sub(cost);
        affordable
    }

    /// Charges a copy of `words`. False means to treat them as unknown.
    fn copy(&mut self, words: &[Word]) -> bool {
        let part = |part: &Part| match part {
            Part::Literal(text) | Part::Glob(text) => 32 + text.len(),
            Part::Unknown { .. } => 32,
        };
        let cost: usize = words.iter().flat_map(|word| &word.0).map(part).sum();
        let affordable = cost <= self.copies;
        self.copies = self.copies.saturating_sub(cost);
        affordable
    }
}

/// Reads `command`, run from `cwd`. Needs a stack of 16 MB.
pub(super) fn read(command: &str, cwd: &str, budget: &mut Budget) -> Reading {
    let refused = |unread| Reading {
        unread: vec![unread],
        ..Reading::default()
    };
    if !budget.spend(command) {
        return refused(lower::too_large());
    }
    let syntax = lower::parse(command);
    let syntax = match &*syntax {
        Ok(syntax) => syntax,
        Err(why) => return refused(why.clone()),
    };
    let mut walker = Walker::new(cwd, budget, 0);
    walker.script(&syntax.script, true);
    let mut out = walker.out;
    out.unread.splice(0..0, zsh_differences(command, syntax));
    out
}

/// The most that is parsed outside of a [`Budget`], as much as D2 reads by default.
const LIMIT: super::Size = super::Size {
    chars: 262_144,
    substitutions: 4_096,
};

/// What `read` makes of the tree of `command`, or None when it has none.
fn with_syntax<T>(command: &str, read: impl FnOnce(&lower::Syntax) -> T) -> Option<T> {
    let size = size(command);
    if size.chars > LIMIT.chars || size.substitutions > LIMIT.substitutions {
        return None;
    }
    lower::parse(command).as_ref().as_ref().ok().map(read)
}

/// A folder as the command spells it, where `$PWD` is the one the command starts in.
/// `None` when the command does not show it.
pub(super) type Folder = Option<Rc<str>>;

/// Where the `cd`s in `command` lead from `from`, for a line that does not parse. It
/// doesn't say which command runs where, so this counts for all of them.
fn folder_in_text(command: &str, from: &str) -> Folder {
    let cds = super::scan::cd_targets(command);
    let go = |dir: String, to: String| match is_absolute(&to) {
        true => to,
        false => format!("{dir}/{to}"),
    };
    let to = cds.directories.into_iter().fold(from.to_owned(), go);
    (!cds.unresolved).then(|| to.into())
}

/// What the walk of a line finds out about its words and commands, by their place.
#[derive(Default)]
struct Followed {
    /// The words each word with a variable expands to, when its value is one known
    /// string. `$PWD` stays as written.
    expansions: HashMap<Range<usize>, Vec<String>>,
    /// The folder each command runs in, by where the command starts.
    folders: HashMap<usize, Folder>,
}

/// Follows the variables and the `cd`s of `script`, which starts in `folder`.
fn follow(script: &Script, folder: Folder, copies: &mut usize) -> Followed {
    // The caller has already charged this text, so charging it again would count
    // every string twice. What the walks keep is the cost nesting multiplies, so
    // that allowance is the one they share.
    let mut budget = Budget::new(LIMIT);
    budget.copies = *copies;
    // The directory is its own text here, so a `$PWD` word expands to itself.
    let found = {
        let mut walker = Walker::new("$PWD", &mut budget, 0);
        walker.expansions = Some(HashMap::new());
        walker.folders = Some(HashMap::new());
        walker.folder = folder;
        walker.script(script, true);
        Followed {
            expansions: walker.expansions.unwrap_or_default(),
            folders: walker.folders.unwrap_or_default(),
        }
    };
    *copies = budget.copies;
    found
}

/// Where each heredoc body in `command` is, in order. None when the command does
/// not parse.
pub(super) fn bodies(command: &str) -> Option<Vec<Range<usize>>> {
    fn collect(node: Node, bodies: &mut Vec<Range<usize>>) {
        if let Node::Redirect(redirect) = node
            && redirect.target.is_none()
            && let Some(at) = &redirect.at
        {
            bodies.push(at.clone());
        }
        node.children(&mut |child| collect(child, bodies));
    }
    with_syntax(command, |syntax| {
        let mut bodies = Vec::new();
        collect(Node::Script(&syntax.script), &mut bodies);
        bodies.sort_by_key(|at| at.start);
        bodies
    })
}

fn unread(why: impl Into<String>, evaluates: bool) -> Unread {
    Unread {
        why: why.into(),
        evaluates,
    }
}

fn any_piece(pieces: &[Piece], found: &dyn Fn(&Piece) -> bool) -> bool {
    let mut pieces = pieces.iter();
    pieces.any(|piece| found(piece) || any_piece(piece.pieces(), found))
}

/// Words a token can become before it counts as unknown.
const MAX_WORDS: usize = 64;
/// Values a variable can hold before it counts as unknown.
const MAX_VALUES: usize = 16;
/// How deep strings in `bash -c` and `eval` are read.
pub(super) const MAX_DEPTH: usize = 4;

/// Builtins that assign their `name=value` arguments.
pub(super) const DECLARERS: [&str; 5] = ["export", "local", "declare", "typeset", "readonly"];
/// Builtins that assign the variables they name, from input the guard cannot see.
pub(super) const READERS: [&str; 5] = ["read", "mapfile", "readarray", "getopts", "unset"];
const CHANGES_DIR: [&str; 3] = ["cd", "pushd", "popd"];
/// Shells whose `-c` string can be read as bash.
const SHELLS: [&str; 15] = [
    "sh", "bash", "zsh", "dash", "ksh", "mksh", "oksh", "loksh", "pdksh", "ash", "busybox", "yash",
    "posh", "bosh", "osh",
];
/// Shells whose language is not bash: in fish `(cmd)` is a substitution. Their
/// code is never read, and a script file they run is not code on this line.
const FOREIGN_SHELLS: [&str; 13] = [
    "fish",
    "csh",
    "tcsh",
    "pwsh",
    "powershell",
    "nu",
    "xonsh",
    "elvish",
    "rc",
    "es",
    "ysh",
    "ion",
    "murex",
];

/// The current directory, kept among the variables so that subshells and
/// branches scope it like one. No script can assign a name with a space, and
/// assigning `PWD` does not move the shell.
const CWD: &str = " cwd";

impl Item {
    fn text(&self) -> &str {
        match self {
            Item::Token(token) => &token.text,
            Item::Assign(assign) => &assign.text,
            Item::Redirect(_) => "",
        }
    }
}

fn tokens<'t>(args: &[&'t Item]) -> impl Iterator<Item = &'t Token> {
    args.iter().filter_map(|arg| match arg {
        Item::Token(token) => Some(token),
        _ => None,
    })
}

fn unknown(splits: bool) -> Word {
    Word(vec![Part::Unknown { splits }])
}

fn distinct<T: Clone + Eq + std::hash::Hash>(items: Vec<T>) -> Vec<T> {
    let mut seen = HashSet::new();
    let new = |item: &T| seen.insert(item.clone());
    items.into_iter().filter(new).collect()
}

fn is_absolute(text: &str) -> bool {
    static ABSOLUTE: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:/|~|\$\{?(?:HOME|PWD)\b)"));
    // Git Bash on Windows takes `E:/x` and `E:\x` as they are, whatever the directory.
    static DRIVE: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[A-Za-z]:[/\\]"));
    ABSOLUTE.is_match(text) || (cfg!(windows) && DRIVE.is_match(text))
}

/// `-c`, alone or among other letters.
fn runs_string(flag: &str) -> bool {
    let letters = flag.strip_prefix('-').unwrap_or_default();
    letters.contains('c') && letters.bytes().all(|b| b.is_ascii_alphabetic())
}

fn is_identifier(text: &str) -> bool {
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    text.bytes().all(word) && text.bytes().next().is_some_and(|b| !b.is_ascii_digit())
}

fn command_name(text: &str) -> String {
    basename(&strip_quotes(text)).to_owned()
}

/// The program a simple command runs, past `command`, `env` and their like.
struct Program<'c> {
    word: Option<&'c Token>,
    /// Its arguments, without redirects.
    args: Vec<&'c Item>,
    /// As in [`Unwrapped`].
    in_child: bool,
    /// The words that name where the wrappers move, each with where its value
    /// starts: past the option glued before it, as in `--chdir=dir`.
    dir_words: Vec<(&'c Token, usize)>,
}

/// The program that `name` runs, followed by the words `after` it. A function on
/// the line that has a wrapper's name is no wrapper.
fn unwrapped<'c>(name: &'c Token, after: &'c [Item], functions: &HashSet<String>) -> Program<'c> {
    let args: Vec<&Item> = after
        .iter()
        .filter(|item| !matches!(item, Item::Redirect(_)))
        .collect();
    if functions.contains(&command_name(&name.value)) {
        return Program {
            word: Some(name),
            args,
            in_child: false,
            dir_words: Vec::new(),
        };
    }
    let words = std::iter::once(name.value.clone()).chain(args.iter().map(|arg| match arg {
        Item::Token(token) => token.value.clone(),
        _ => arg.text().to_owned(),
    }));
    let unwrapped = unwrap_wrappers(&words.collect::<Vec<_>>());
    let at = unwrapped.at;
    // The words start with the name, so `args` lags them by one.
    let word = match at.checked_sub(1) {
        None => Some(name),
        Some(before) => match args.get(before) {
            Some(Item::Token(word)) => Some(word),
            _ => None,
        },
    };
    // Each word after the name is one of `args`.
    let dir_words =
        unwrapped
            .dir_words
            .iter()
            .filter_map(|dir| match args.get(dir.word.checked_sub(1)?) {
                Some(Item::Token(word)) => Some((word, dir.value_from)),
                _ => None,
            });
    Program {
        word,
        args: args.get(at..).unwrap_or_default().to_vec(),
        in_child: unwrapped.in_child,
        dir_words: dir_words.collect(),
    }
}

#[cfg(test)]
mod tests;
