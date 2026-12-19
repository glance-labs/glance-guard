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

pub(super) mod download;
pub(super) mod line;
mod lower;

use super::invocation::unwrap_wrappers;
use super::words::{basename, delete_targets, pattern, strip_quotes, write_targets};
use super::{Dirs, Part, SeenBy, Target, Unread, Word, size};
use crate::text;
use lower::{Assign, Assigns, Command, Item, Node, Piece, Reads, Redirect, Script, Simple, Token};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;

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

/// The words each word with a variable in `script` expands to, by its place, when
/// its value is one known string. `$PWD` stays as written.
fn expansions(script: &Script, copies: &mut usize) -> HashMap<Range<usize>, Vec<String>> {
    // The caller has already charged this text, so charging it again would count
    // every string twice. What the walks keep is the cost nesting multiplies, so
    // that allowance is the one they share.
    let mut budget = Budget::new(LIMIT);
    budget.copies = *copies;
    // The directory is its own text here, so a `$PWD` word expands to itself.
    let found = {
        let mut walker = Walker::new("$PWD", &mut budget, 0);
        walker.expansions = Some(HashMap::new());
        walker.script(script, true);
        walker.expansions.unwrap_or_default()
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

type Check = fn(&Token) -> Option<Unread>;

/// One entry per construct that stays visible in a word.
const ZSH_WORDS: [Check; 6] = [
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
fn zsh_differences(source: &str, syntax: &lower::Syntax) -> Vec<Unread> {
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

fn any_piece(pieces: &[Piece], found: &dyn Fn(&Piece) -> bool) -> bool {
    let mut pieces = pieces.iter();
    pieces.any(|piece| found(piece) || any_piece(piece.pieces(), found))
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

/// Words a token can become before it counts as unknown.
const MAX_WORDS: usize = 64;
/// Values a variable can hold before it counts as unknown.
const MAX_VALUES: usize = 16;
/// How deep strings in `bash -c` and `eval` are read.
pub(super) const MAX_DEPTH: usize = 4;

/// Builtins that assign their `name=value` arguments.
const DECLARERS: [&str; 5] = ["export", "local", "declare", "typeset", "readonly"];
/// Builtins that assign the variables they name, from input the guard cannot see.
const READERS: [&str; 5] = ["read", "mapfile", "readarray", "getopts", "unset"];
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

/// What a variable can hold. None when nothing is known. A value can be partly
/// known, so a `..` the command spells out still reaches the target.
type Value = Option<Rc<[Word]>>;

struct Walker<'a> {
    out: Reading,
    vars: HashMap<String, Value>,
    /// Each change to `vars` with what it replaced, so that leaving a subshell
    /// undoes its changes without a copy of every variable.
    log: Vec<(String, Option<Value>)>,
    /// After an unreadable `eval`, a `source` or a change of `IFS`, nothing is known.
    tainted: bool,
    /// Where the command just walked goes, if it was a `cd` that ran for certain.
    moved: Option<Value>,
    /// After `declare -n`, an assignment can change another variable.
    references: bool,
    /// The names of the functions defined so far.
    functions: HashSet<String>,
    /// What their bodies change, since a call can run any of them. None: one of
    /// them can change any name.
    changed_by_calls: Option<Vec<String>>,
    /// The words each word with a variable expands to, by its place. Some only in
    /// the walk [`line`] asks for, and None inside a function body, whose words
    /// expand at the call with values this walk does not have.
    expansions: Option<HashMap<Range<usize>, Vec<String>>>,
    cwd: &'a str,
    budget: &'a mut Budget,
    depth: usize,
}

impl<'a> Walker<'a> {
    fn new(cwd: &'a str, budget: &'a mut Budget, depth: usize) -> Self {
        Self {
            out: Reading::default(),
            vars: HashMap::new(),
            log: Vec::new(),
            tainted: false,
            moved: None,
            references: false,
            functions: HashSet::new(),
            changed_by_calls: Some(Vec::new()),
            expansions: None,
            cwd,
            budget,
            depth,
        }
    }

    /// `definite`: it runs exactly once, in order, in this shell. Anything else
    /// may not run or may run often, so an assignment there adds a value
    /// instead of replacing it.
    fn visit(&mut self, node: Node, definite: bool) {
        match node {
            Node::Script(script) => self.script(script, definite),
            Node::Command(command) => self.command(command, definite),
            Node::Piece(Piece::Commands { script, .. }) => {
                self.scoped(|walker| walker.script(script, true));
            }
            Node::Piece(Piece::Arithmetic { names, .. }) => {
                self.forget(names.clone());
                self.children(node);
            }
            // `${x:=…}` assigns, and keeps a value that is known and not empty.
            Node::Piece(Piece::Parameter {
                assigns: Some(assigns),
                ..
            }) => {
                let full = |word: &Word| word.is_known() && !word.render().is_empty();
                let known = |value: Option<Rc<[Word]>>| value.is_some_and(|w| w.iter().all(full));
                match assigns {
                    Assigns::Name(name) if known(self.lookup(name)) => {}
                    Assigns::Name(name) => self.keep_either(name, None),
                    Assigns::Indirect => self.unsure(None),
                }
                self.children(node);
            }
            _ => self.children(node),
        }
    }

    /// Walks what may or may not run.
    fn children(&mut self, node: Node) {
        node.children(&mut |child| self.visit(child, false));
    }

    fn script(&mut self, script: &Script, definite: bool) {
        for statement in &script.0 {
            self.command(&statement.command, definite && !statement.background);
        }
    }

    fn command(&mut self, command: &Command, definite: bool) {
        match command {
            Command::Simple(simple) => self.simple(simple, definite),
            Command::Chain(chain) => self.chain(chain, definite),
            // bash runs each stage in a subshell, but zsh runs the last one in
            // this shell, so what a stage assigns may or may not stay.
            Command::Pipeline(stages) => {
                stages.iter().for_each(|stage| self.command(stage, false));
            }
            Command::Group(body) => self.script(body, definite),
            Command::Subshell(body) => self.scoped(|walker| walker.script(body, definite)),
            Command::Redirected(command, redirects) => {
                self.command(command, definite);
                redirects.iter().for_each(|r| self.redirect(r));
            }
            Command::For {
                name, words, body, ..
            } => {
                self.may_run(changed_in(Node::Script(body), &self.functions));
                let values = words.as_ref().and_then(|words| self.loop_values(words));
                self.set(name, values);
                self.script(body, false);
            }
            // A function body runs where it is called, not here, so what it changes
            // is unknown from the definition on and again at each call.
            Command::Function { names, body } => {
                let changed = changed_in(Node::Script(body), &self.functions);
                // A call widens every name, so both kinds of change go in together.
                self.changed_by_calls = match (self.changed_by_calls.take(), &changed) {
                    (Some(mut all), Some(changed)) => {
                        all.extend(changed.lost.iter().chain(&changed.kept).cloned());
                        Some(all)
                    }
                    _ => None,
                };
                self.may_run(changed);
                let outer = self.expansions.take();
                self.children(Node::Command(command));
                self.expansions = outer;
                self.functions
                    .extend(names.iter().map(|name| name.value.clone()));
            }
            // What the body assigns is unknown everywhere after this point.
            Command::Repeats { .. } => {
                self.may_run(changed_in(Node::Command(command), &self.functions));
                self.children(Node::Command(command));
            }
            Command::Arithmetic { names, .. } => {
                self.forget(names.clone());
                self.children(Node::Command(command));
            }
            Command::Branches(_) => self.children(Node::Command(command)),
        }
    }

    /// Inside the chain an assignment is certain for what follows it by `&&`.
    /// After it any part may not have run, so each value keeps the old one too.
    /// A `cd` can fail, so only what follows it by `&&` is in the new one alone.
    fn chain(&mut self, chain: &[(bool, Command)], definite: bool) {
        let mark = self.log.len();
        let start = self.lookup(CWD);
        let mut moved = None;
        for (i, (if_succeeded, command)) in chain.iter().enumerate() {
            let runs = definite && *if_succeeded;
            if i > 0 {
                if !runs {
                    let here = self.lookup(CWD);
                    let either = self.widen(&start, &here);
                    self.set(CWD, either);
                } else if let Some(to) = moved.take() {
                    self.set(CWD, to);
                }
            }
            self.moved = None;
            self.command(command, runs);
            // Only a `cd` that is this command counts, not one in a group.
            moved = self.moved.take();
            if !matches!(command, Command::Simple(_)) {
                moved = None;
            }
        }
        let mut seen = HashSet::new();
        let changes = self.log[mark..].iter();
        let changes: Vec<_> = changes
            .filter(|(name, _)| seen.insert(name.clone()))
            .cloned()
            .collect();
        for (name, old) in changes {
            let old = match old {
                _ if self.tainted => None,
                Some(value) => value,
                None => self.initial(&name),
            };
            let new = self.vars.get(&name).cloned().flatten();
            let either = self.widen(&old, &new);
            self.set(&name, either);
        }
    }

    /// Runs `walk` in a child shell: what it assigns is gone afterwards.
    fn scoped(&mut self, walk: impl FnOnce(&mut Self)) {
        let mark = self.log.len();
        let (tainted, references) = (self.tainted, self.references);
        walk(self);
        while self.log.len() > mark
            && let Some((name, old)) = self.log.pop()
        {
            match old {
                Some(value) => self.vars.insert(name, value),
                None => self.vars.remove(&name),
            };
        }
        (self.tainted, self.references) = (tainted, references);
    }

    fn simple(&mut self, command: &Simple, definite: bool) {
        // Through a name reference, the command before this one could change any
        // variable.
        if self.references {
            self.unsure(None);
        }
        // What its words run comes first: `x=$(echo y > f)`.
        if let Some(name) = &command.name {
            self.visit(Node::Token(name), false);
        }
        let items = || command.before.iter().chain(&command.after);
        items().for_each(|item| self.visit(item.node(), false));
        for item in items() {
            if let Item::Redirect(redirect) = item {
                self.redirect(redirect);
            }
        }
        let assigns = command.before.iter().filter_map(|item| match item {
            Item::Assign(assign) => Some(assign),
            _ => None,
        });
        let Some(name) = &command.name else {
            self.moved = None;
            assigns.for_each(|a| self.assign(a, definite));
            return;
        };

        let program = unwrapped(name, &command.after, &self.functions);
        let (args, in_child) = (&program.args[..], program.in_child);
        let heads = program
            .word
            .map_or_else(Vec::new, |word| self.command_names(word));
        // A `bash -c` or `eval` string is a line of its own, read without these values.
        if self.expansions.is_some() && self.depth == 0 {
            let words: Vec<&Item> = items().collect();
            let words = command.name.iter().chain(tokens(&words));
            words.for_each(|word| self.expand(word));
        }
        let run = |walker: &mut Self| {
            for head in &heads {
                // A call runs the body of a function defined on the line, and the
                // walk cannot tell which body that is.
                if walker.functions.contains(head) {
                    walker.unsure(walker.changed_by_calls.clone());
                }
                walker.effects(head, args, definite);
            }
        };
        if in_child {
            self.scoped(run);
        } else {
            run(self);
        }

        // A `cd` inside an `eval` is not this command.
        self.moved = None;
        // Its own words are expanded by now, so its assignments can land.
        assigns.for_each(|a| self.set(&a.name, None));
        if in_child {
            return;
        }
        let head = match heads.as_slice() {
            [head] => head.as_str(),
            _ => "",
        };
        match assigned_by(command, head, args) {
            // `wait -f`, `-n` and `-p` are bash 5. The bash macOS ships refuses the
            // option, runs none of the call and leaves the value alone, so the old
            // one stays possible wherever the host's shell is not known.
            Some(names) if head == "wait" => {
                names.iter().for_each(|name| self.keep_either(name, None));
            }
            Some(names) => self.forget(names),
            // Such a declarer can declare a name reference too.
            None => {
                self.references |= DECLARERS.contains(&head);
                self.unsure(None);
            }
        }
        if DECLARERS.contains(&head) {
            let flagged = command.declarer.as_ref().is_some_and(|it| it.flagged);
            for arg in args {
                match arg {
                    Item::Assign(assign) if flagged => self.set(&assign.name, None),
                    // `local` assigns only inside a function, which may not be running.
                    Item::Assign(assign) if head == "local" => {
                        let old = self.lookup(&assign.name);
                        self.assign(assign, true);
                        self.keep_either(&assign.name, old);
                    }
                    Item::Assign(assign) => self.assign(assign, definite),
                    _ => {}
                }
            }
        } else if CHANGES_DIR.contains(&head) {
            self.forget(["PWD".to_owned(), "OLDPWD".to_owned()]);
            let to = self.change_dir(head, args);
            let here = self.lookup(CWD);
            let either = self.widen(&here, &to);
            self.set(CWD, either);
            self.moved = definite.then_some(to);
        }
    }

    /// Where a `cd` goes if it succeeds. None is a move it does not model:
    /// `cd -`, `popd`, two operands. `cd name` never looks in `CDPATH`.
    fn change_dir(&mut self, head: &str, args: &[&Item]) -> Value {
        if head == "popd" || tokens(args).any(|word| word.text == "-") {
            return None;
        }
        let is_flag = |text: &str| {
            let rest = text.strip_prefix('-');
            text == "--"
                || rest.is_some_and(|r| r.bytes().all(|b| b.is_ascii_alphabetic() || b == b'@'))
        };
        let mut operands = tokens(args).filter(|word| !is_flag(&word.text));
        let Some(operand) = operands.next() else {
            let home = (head == "cd").then(|| self.tilde("~"))?;
            return Some(home.into());
        };
        if operands.next().is_some() {
            return None;
        }
        let from = self.lookup(CWD)?;
        let mut to = Vec::new();
        for dir in self.resolve(operand, true) {
            let relative = matches!(dir.0.first(), Some(Part::Literal(text)) if !is_absolute(text));
            if !relative {
                to.push(dir);
                continue;
            }
            for base in from.iter() {
                let slash = Part::Literal("/".to_owned());
                let parts = base.0.iter().cloned().chain([slash]);
                to.push(Word(parts.chain(dir.0.iter().cloned()).collect()));
            }
        }
        self.capped(to)
    }

    /// The programs a command word can name: `c=tee; $c f` runs tee. A value the
    /// walk could not follow leaves the word as written beside the names it knows.
    fn command_names(&mut self, word: &Token) -> Vec<String> {
        let values = self.resolve(word, false);
        let plain = |value: &Word| {
            let name = value.render();
            command_name(name.strip_prefix('=').unwrap_or(&name))
        };
        let known = values.iter().filter(|value| value.is_known());
        let mut names: Vec<String> = known.map(plain).collect();
        if values.iter().all(Word::is_known) && names.len() <= MAX_VALUES {
            return distinct(names);
        }
        names.truncate(MAX_VALUES);
        // A known value that splits, zsh syntax, or a value the line changed out of
        // the walk's reach hides the program. A variable the line never changed
        // (`$CC -o x`) does not ask for its name alone.
        let splits = |word: &Word| word.is_known() && word.render().contains(text::is_space);
        if self.resolve(word, true).iter().any(splits)
            || ZSH_WORDS.iter().any(|check| check(word).is_some())
            || self.reads_lost_value(word)
        {
            let text = &word.text;
            let why = format!("the command name {text} expands to a program the guard cannot read");
            self.unread(why, true);
        }
        names.push(command_name(&word.text));
        distinct(names)
    }

    /// Whether `word` reads a variable the line changed in a way the walk could
    /// not follow, so the word can name any program. A name the line never
    /// changed is not one of those.
    ///
    /// Any value that is not known counts, a whole one included: asking only
    /// about a value that is partly known would allow `x=$(echo rm); $x -rf /`,
    /// which is the less readable of the two.
    fn reads_lost_value(&self, word: &Token) -> bool {
        let lost = |name: &str| {
            let known = |it: Rc<[Word]>| it.iter().all(Word::is_known);
            self.vars.contains_key(name) && !self.lookup(name).is_some_and(known)
        };
        let reads_lost = |piece: &Piece| piece.reads().is_some_and(|reads| lost(reads.name()));
        any_piece(&word.pieces, &reads_lost)
    }

    /// The files a program writes or deletes, and the code it runs.
    fn effects(&mut self, head: &str, args: &[&Item], definite: bool) {
        if !head.is_empty() {
            let texts: Vec<String> = args.iter().map(|arg| arg.text().to_owned()).collect();
            let writes = write_targets(head, &texts);
            let deletes = delete_targets(head, &texts);
            if !writes.is_empty() || !deletes.is_empty() {
                // Only operands that are a word. The scan judges a made-up `dir/<name>`.
                let mut words: HashMap<String, &Token> = HashMap::new();
                for word in tokens(args) {
                    words.entry(word.text.clone()).or_insert(word);
                    words.entry(word.value.clone()).or_insert(word);
                    words.entry(strip_quotes(&word.text)).or_insert(word);
                }
                for word in writes.iter().filter_map(|name| words.get(name)) {
                    let found = self.found(word, false);
                    self.out.writes.push(found);
                }
                for word in deletes.iter().filter_map(|name| words.get(name)) {
                    let found = self.found(word, false);
                    self.out.deletes.push(found);
                }
            }
        }

        if SHELLS.contains(&head) {
            let is_flag = |arg: &&Item| matches!(arg, Item::Token(word) if runs_string(&word.text));
            let flag = args.iter().position(is_flag);
            match flag.and_then(|at| args.get(at + 1)) {
                Some(Item::Token(word)) => self.shell_string(word, definite),
                Some(other) => self.unread_string(other.text()),
                None => {}
            }
        } else if FOREIGN_SHELLS.contains(&head) {
            static CODE_FLAG: LazyLock<Regex> = LazyLock::new(|| {
                pattern(r"(?i-u)^(?:-[a-z]*c|--command|-command|-encodedcommand|-ec)$")
            });
            if tokens(args).any(|word| CODE_FLAG.is_match(&word.text)) {
                let why =
                    format!("{head} runs a code string in a language the guard does not read");
                self.unread(why, true);
            }
        } else if head == "eval" {
            self.eval(args, definite);
        } else if head == "source" || head == "." {
            self.tainted = true;
            self.unread("`source` runs a file the guard cannot read", false);
        } else if head == "alias" {
            self.unread("an alias can redefine any later command", true);
        }
    }

    fn unread(&mut self, why: impl Into<String>, evaluates: bool) {
        self.out.unread.push(unread(why, evaluates));
    }

    fn unread_string(&mut self, text: &str) {
        let why = format!("a shell runs a command string the guard cannot read ({text})");
        self.unread(why, true);
    }

    /// `bash -c STRING`: a new process. Which variables are exported is not
    /// followed, so it starts with none known.
    fn shell_string(&mut self, word: &Token, definite: bool) {
        match self.known_strings(word, true) {
            Some(sources) => {
                for source in sources {
                    self.string(&source, true, definite);
                }
            }
            None => self.unread_string(&word.text),
        }
    }

    /// `eval ARGS`: the arguments joined by spaces, run in this shell.
    fn eval(&mut self, args: &[&Item], definite: bool) {
        let mut words = Vec::new();
        for arg in args {
            let strings = match arg {
                Item::Token(word) => self.known_strings(word, false),
                _ => None,
            };
            let Some([word]) = strings.as_deref() else {
                self.tainted = true;
                self.unread("`eval` runs a string the guard cannot read", true);
                return;
            };
            words.push(word.clone());
        }
        self.string(&words.join(" "), false, definite);
    }

    fn string(&mut self, source: &str, child: bool, definite: bool) {
        let readable = self.depth < MAX_DEPTH && self.budget.spend(source);
        let syntax = readable.then(|| lower::parse(source));
        let Some(Ok(syntax)) = syntax.as_deref() else {
            self.tainted |= !child;
            let why = "a command string does not parse as bash, nests too deep, or is too large";
            self.unread(why, true);
            return;
        };
        self.out.unread.extend(zsh_differences(source, syntax));
        if !child {
            self.depth += 1;
            self.script(&syntax.script, definite);
            self.depth -= 1;
            return;
        }
        let cwd = self.lookup(CWD);
        let mut walker = Walker::new(self.cwd, self.budget, self.depth + 1);
        walker.set(CWD, cwd);
        walker.script(&syntax.script, true);
        let out = walker.out;
        self.out.writes.extend(out.writes);
        self.out.deletes.extend(out.deletes);
        self.out.unread.extend(out.unread);
    }

    fn redirect(&mut self, redirect: &Redirect) {
        if let Some(target) = redirect.target.as_ref().filter(|_| redirect.writes) {
            let found = self.found(target, true);
            self.out.writes.push(found);
        }
        // Only after the target: `exec {F}>$F` opens the old `$F`. A program of
        // its own opens it in its own process, so the old value may stay.
        if let Some(name) = &redirect.fd_var {
            self.keep_either(name, None);
        }
    }

    /// `redirect`: a redirect target is never split into several files.
    fn found(&mut self, word: &Token, redirect: bool) -> Found {
        let dirs = self.lookup(CWD).filter(|dirs| self.budget.copy(dirs));
        Found {
            target: Target {
                raw: word.value.clone(),
                can_be: self.resolve(word, redirect),
                dirs: dirs.map_or_else(Dirs::visited, |dirs| Dirs {
                    known: dirs.to_vec(),
                    visited: false,
                }),
                seen_by: SeenBy::Tree,
            },
            text: word.text.clone(),
            at: word.at.clone().filter(|_| self.depth == 0),
        }
    }

    fn assign(&mut self, assign: &Assign, definite: bool) {
        if assign.name == "IFS" {
            self.tainted = true;
            return;
        }
        let word = assign.value.as_ref();
        let mut value = word.and_then(|word| {
            let values = self.resolve(word, true);
            self.capped(values)
        });
        if !definite {
            let old = self.lookup(&assign.name);
            value = self.widen(&old, &value);
        }
        self.set(&assign.name, value);
    }

    fn set(&mut self, name: &str, value: Value) {
        let old = self.vars.insert(name.to_owned(), value);
        self.log.push((name.to_owned(), old));
    }

    fn forget(&mut self, names: impl IntoIterator<Item = String>) {
        names.into_iter().for_each(|name| self.set(&name, None));
    }

    /// Follows a body that may run, without walking it: a name it assigns is
    /// unknown afterwards, unless it can assign one the walk cannot name.
    fn may_run(&mut self, changes: Option<Changes>) {
        match changes {
            Some(changes) => {
                self.forget(changes.lost);
                self.unsure(Some(changes.kept));
            }
            None => self.unsure(None),
        }
    }

    /// Where a change is not followed: each name keeps its value beside one that
    /// is not known, so a check that matched it still matches. None is any name.
    fn unsure(&mut self, names: Option<Vec<String>>) {
        let names = match names {
            Some(names) => names,
            // Nothing is known already, so widening every name changes nothing.
            None if self.tainted => return,
            // One command can ask this of every name, and a line can hold many of
            // both. Past the budget nothing is known, so the line is raised
            // instead of read with values a later command may have replaced.
            None if !self.budget.count(self.vars.len()) => {
                self.tainted = true;
                self.unread("more variables than the guard can follow", false);
                return;
            }
            None => self.vars.keys().cloned().collect(),
        };
        names.iter().for_each(|name| self.keep_either(name, None));
    }

    /// Keeps the value of `name` possible beside `other`, or beside one that is
    /// not known when `other` is None, so a check that matched it still matches.
    fn keep_either(&mut self, name: &str, other: Value) {
        let other = other.or_else(|| Some(vec![unknown(true)].into()));
        let old = self.lookup(name);
        let either = self.widen(&old, &other);
        self.set(name, either);
    }

    fn lookup(&self, name: &str) -> Value {
        if self.tainted {
            return None;
        }
        let value = self.vars.get(name).cloned();
        value.unwrap_or_else(|| self.initial(name))
    }

    /// What is known of a variable before the command changes it.
    fn initial(&self, name: &str) -> Value {
        let value = match name {
            "HOME" => "$HOME",
            "PWD" | CWD => self.cwd,
            _ => return None,
        };
        Some(Rc::new([Word(vec![Part::Literal(value.to_owned())])]))
    }

    /// Either value, where a change may not have happened.
    fn widen(&mut self, a: &Value, b: &Value) -> Value {
        let (a, b) = (a.as_ref()?, b.as_ref()?);
        if !self.budget.copy(a) || !self.budget.copy(b) {
            return None;
        }
        self.capped(a.iter().chain(b.iter()).cloned().collect())
    }

    fn capped(&mut self, words: Vec<Word>) -> Value {
        if !self.budget.copy(&words) {
            return None;
        }
        let words = distinct(words);
        (words.len() <= MAX_VALUES).then(|| words.into())
    }

    fn loop_values(&mut self, words: &[Token]) -> Value {
        let values: Vec<_> = words.iter().flat_map(|w| self.resolve(w, false)).collect();
        let splits = values.iter().any(Word::can_split);
        (!splits).then(|| self.capped(values)).flatten()
    }

    /// Keeps the words `word` expands to, when it has a variable and one known
    /// value. A word the parser read with no quoted part is split on the default
    /// `IFS`, as bash splits one: a command that changes `IFS` taints the walk.
    fn expand(&mut self, word: &Token) {
        let variable =
            |piece: &Piece| matches!(piece, Piece::Variable { .. } | Piece::Parameter { .. });
        let Some(at) = word.at.clone() else { return };
        if !any_piece(&word.pieces, &variable) {
            return;
        }
        // Splitting the whole value would split a quoted part too, which bash
        // keeps whole, so a word that holds one is left as one word.
        let quoted = |piece: &Piece| matches!(piece, Piece::Quoted(_) | Piece::Double(_));
        let unquoted = word.pieces.iter().any(variable) && !word.pieces.iter().any(quoted);
        // Unsplit, so a value with a space is still one known string to split here.
        let values = self.known_strings(word, true);
        if let (Some([value]), Some(found)) = (values.as_deref(), &mut self.expansions) {
            // The default `IFS`, not every space character. The value is a string
            // the parser handed back, not shell text.
            let fields = value
                .split([' ', '\t', '\n'])
                .filter(|part| !part.is_empty());
            let words = match unquoted {
                true => fields.map(str::to_owned).collect(),
                false => vec![value.clone()],
            };
            found.insert(at, words);
        }
    }

    /// The strings a word can be, when every one is fully known.
    fn known_strings(&mut self, word: &Token, no_split: bool) -> Option<Vec<String>> {
        let words = self.resolve(word, no_split);
        let known = words.len() <= MAX_VALUES && words.iter().all(Word::is_known);
        known.then(|| distinct(words.iter().map(Word::render).collect()))
    }

    /// `no_split`: a redirect target or an assigned value, which is never split.
    fn resolve(&mut self, word: &Token, no_split: bool) -> Vec<Word> {
        let mut words = vec![Word::default()];
        for (i, piece) in word.pieces.iter().enumerate() {
            let next = match piece {
                Piece::Literal { value, .. }
                    if i == 0 && (value == "~" || value.starts_with("~/")) =>
                {
                    self.tilde(value)
                }
                _ => self.piece(piece, false, no_split),
            };
            match self.product(words, next) {
                Some(next) => words = next,
                None => return vec![unknown(!no_split)],
            }
        }
        words
    }

    /// Each word followed by each ending. None when that is too many.
    fn product(&mut self, mut words: Vec<Word>, endings: Vec<Word>) -> Option<Vec<Word>> {
        if let [ending] = endings.as_slice() {
            for _ in 1..words.len() {
                self.budget.copy(&endings).then_some(())?;
            }
            for word in &mut words {
                word.0.extend_from_slice(&ending.0);
            }
            return Some(words);
        }
        if words.len() * endings.len() > MAX_WORDS {
            return None;
        }
        let mut out = Vec::new();
        for word in &words {
            for ending in &endings {
                let all = [&word.0[..], &ending.0[..]].concat();
                out.push(Word(all));
            }
        }
        self.budget.copy(&out).then_some(out)
    }

    /// A leading `~`, which is `$HOME` once the command assigns that.
    fn tilde(&mut self, value: &str) -> Vec<Word> {
        if !self.tainted && !self.vars.contains_key("HOME") {
            return vec![Word(vec![Part::Literal(value.to_owned())])];
        }
        let home = self.lookup("HOME");
        let mut words = self.value(&home, true, true);
        let rest = value.strip_prefix('~').unwrap_or(value);
        for word in &mut words {
            word.0.push(Part::Literal(rest.to_owned()));
        }
        words
    }

    fn piece(&mut self, piece: &Piece, quoted: bool, no_split: bool) -> Vec<Word> {
        let splits = !quoted && !no_split;
        let one = |part: Part| vec![Word(vec![part])];
        match piece {
            Piece::Literal { value, .. } | Piece::Quoted(value) => {
                one(Part::Literal(value.clone()))
            }
            Piece::Double(inside) => {
                let mut words = vec![Word::default()];
                for piece in inside {
                    let next = self.piece(piece, true, no_split);
                    match self.product(words, next) {
                        Some(next) => words = next,
                        None => return vec![unknown(!no_split)],
                    }
                }
                words
            }
            Piece::Variable { reads, .. } | Piece::Parameter { reads, .. } => {
                let Some(Reads::Whole(name)) = reads else {
                    return vec![unknown(splits)];
                };
                let value = self.lookup(name);
                self.value(&value, quoted, no_split)
            }
            // Flat lists of plain text only. A range or a nested list stays unknown.
            Piece::Brace { text, .. } => {
                let list = text.strip_prefix('{').and_then(|t| t.strip_suffix('}'));
                let flat = |list: &&str| {
                    list.contains(',') && !list.contains(['{', '}', '$', '`', '\\', '\'', '"'])
                };
                let Some(list) = list.filter(flat) else {
                    return vec![unknown(true)];
                };
                let word = |text: &str| Word(vec![Part::Literal(text.to_owned())]);
                list.split(',').map(word).collect()
            }
            Piece::Glob { text, .. } | Piece::ExtendedGlob { text, .. } => {
                one(Part::Glob(text.clone()))
            }
            Piece::Commands { .. } | Piece::Arithmetic { .. } | Piece::Operand(_) => {
                vec![unknown(splits)]
            }
        }
    }

    /// A variable's value as it lands in a word: split and globbed again when unquoted.
    fn value(&mut self, value: &Value, quoted: bool, no_split: bool) -> Vec<Word> {
        let splits = !quoted && !no_split;
        let Some(words) = value.as_ref().filter(|words| self.budget.copy(words)) else {
            return vec![unknown(splits)];
        };
        let part = |part: &Part| match part {
            Part::Unknown { .. } => Part::Unknown { splits },
            Part::Literal(text) | Part::Glob(text) => {
                if splits && text.contains(text::is_space) {
                    Part::Unknown { splits: true }
                } else if !quoted && text.contains(['*', '?', '[']) {
                    Part::Glob(text.clone())
                } else {
                    Part::Literal(text.clone())
                }
            }
        };
        let word = |word: &Word| Word(word.0.iter().map(part).collect());
        words.iter().map(word).collect()
    }
}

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
    static ABSOLUTE: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:/|~|\$\{?HOME\b)"));
    ABSOLUTE.is_match(text)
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

/// The variables a `read` or its like assigns: those it names, and its defaults.
fn names_read<'t>(args: impl Iterator<Item = &'t Token>) -> Vec<String> {
    let named = args.filter(|word| is_identifier(&word.value));
    let defaults = ["REPLY", "MAPFILE", "OPTARG"].map(str::to_owned);
    let named = named.map(|word| word.value.clone());
    defaults.into_iter().chain(named).collect()
}

/// The program a simple command runs, past `command`, `env` and their like.
struct Program<'c> {
    word: Option<&'c Token>,
    /// Its arguments, without redirects.
    args: Vec<&'c Item>,
    /// As in [`Unwrapped`].
    in_child: bool,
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
    Program {
        word,
        args: args.get(at..).unwrap_or_default().to_vec(),
        in_child: unwrapped.in_child,
    }
}

/// The variables a builtin assigns from what the guard cannot see. None when it
/// can assign a name the walk cannot name, so that may be any variable.
fn assigned_by(command: &Simple, head: &str, args: &[&Item]) -> Option<Vec<String>> {
    // An option of `command` or `env` stands where the program would.
    if head.starts_with('-') {
        return None;
    }
    if DECLARERS.contains(&head) {
        // Quoted or behind `command`, the parser read it as a plain command, so
        // its operands are words and it can assign a name of its own making.
        let named = command.declarer.as_ref().is_some_and(|it| !it.dynamic);
        return named.then(Vec::new);
    }
    // `unset $y` and `read "$y"` name a variable only once they run.
    let expanding = || tokens(args).any(|word| any_piece(&word.pieces, &expands));
    match head {
        "printf" => named_after(args, 'v', "v"),
        "wait" => named_after(args, 'p', "fnp"),
        // `let` takes arithmetic in plain words, which the parser does not read, so
        // the names it assigns cannot be told from those it only reads.
        "let" => None,
        _ if !READERS.contains(&head) => Some(Vec::new()),
        _ if expanding() => None,
        _ => Some(names_read(tokens(args))),
    }
}

/// The variable that `printf -v` or `wait -p` assigns: the name after `letter`,
/// among the `options` the builtin takes, in that word or the next. None when it
/// is not plain text. These letters are the builtin's syntax, not the shell's.
fn named_after(args: &[&Item], letter: char, options: &str) -> Option<Vec<String>> {
    let taken = |letters: &str| letters.chars().all(|letter| options.contains(letter));
    let words: Vec<&Token> = tokens(args).collect();
    for (at, word) in words.iter().enumerate() {
        // `printf -- -v x` and `printf %s -v x` print their words and assign none.
        let option = word.value.strip_prefix('-').filter(|rest| *rest != "-");
        let Some(letters) = option else { break };
        // A letter the builtin does not take makes bash refuse the whole call.
        let Some((before, glued)) = letters.split_once(letter) else {
            match taken(letters) {
                true => continue,
                false => break,
            }
        };
        if !taken(before) {
            break;
        }
        let (word, name) = match glued {
            "" => {
                let next = *words.get(at + 1)?;
                (next, next.value.as_str())
            }
            name => (*word, name),
        };
        let plain = !any_piece(&word.pieces, &expands) && is_identifier(name);
        return plain.then(|| vec![name.to_owned()]);
    }
    Some(Vec::new())
}

/// Whether the shell expands the piece into something other than its text.
fn expands(piece: &Piece) -> bool {
    !matches!(
        piece,
        Piece::Literal { .. } | Piece::Quoted(_) | Piece::Double(_)
    )
}

/// What `node` changes when it runs, read without walking it.
#[derive(Clone, Default)]
struct Changes {
    /// Names whose old value is gone once it has run.
    lost: Vec<String>,
    /// Names a `${x:=…}` assigns. It leaves a value that is set and not empty
    /// alone, so the old one is still possible after it.
    kept: Vec<String>,
}

/// What `node` changes when it runs, read without walking it. None when it can
/// change any name: a builtin can take a name that is not plain text, and a call
/// or a string run as code can change anything.
fn changed_in(node: Node, functions: &HashSet<String>) -> Option<Changes> {
    fn collect(node: Node, functions: &HashSet<String>, found: &mut Option<Changes>) {
        // `kept`: the value it leaves can be the one the name already has.
        let (names, kept) = match node {
            Node::Assign(assign) => (Some(vec![assign.name.clone()]), false),
            Node::Command(Command::For { name, .. }) => (Some(vec![name.clone()]), false),
            Node::Command(Command::Repeats { binds, .. }) => {
                (Some(binds.iter().cloned().collect()), false)
            }
            Node::Command(Command::Arithmetic { names, .. })
            | Node::Piece(Piece::Arithmetic { names, .. }) => (Some(names.clone()), false),
            Node::Redirect(Redirect {
                fd_var: Some(name), ..
            }) => (Some(vec![name.clone()]), true),
            Node::Command(Command::Simple(simple)) => (changed_by(simple, functions), false),
            Node::Piece(Piece::Parameter {
                assigns: Some(assigns),
                ..
            }) => match assigns {
                Assigns::Name(name) => (Some(vec![name.clone()]), true),
                Assigns::Indirect => (None, false),
            },
            _ => (Some(Vec::new()), false),
        };
        match (names, found.as_mut()) {
            (Some(names), Some(found)) => match kept {
                true => found.kept.extend(names),
                false => found.lost.extend(names),
            },
            (None, _) => *found = None,
            _ => {}
        }
        node.children(&mut |child| collect(child, functions, found));
    }
    let mut found = Some(Changes::default());
    collect(node, functions, &mut found);
    found
}

/// The names one command changes, as [`changed_in`] reports them.
fn changed_by(simple: &Simple, functions: &HashSet<String>) -> Option<Vec<String>> {
    let Some(name) = &simple.name else {
        return assigned_by(simple, "", &[]);
    };
    let program = unwrapped(name, &simple.after, functions);
    if program.in_child {
        return Some(Vec::new());
    }
    let rest = &program.args[..];
    let program = program.word;
    let head = program.map_or_else(String::new, |word| command_name(&word.value));
    // A name that expands, a string run as code, and a call to a function can run
    // any body and change any variable.
    let hidden = program.is_some_and(|word| any_piece(&word.pieces, &expands))
        || ["eval", "source", "."].contains(&head.as_str())
        || functions.contains(&head);
    if hidden {
        return None;
    }
    let mut names = assigned_by(simple, &head, rest)?;
    if CHANGES_DIR.contains(&head.as_str()) {
        names.push(CWD.to_owned());
    }
    Some(names)
}

#[cfg(test)]
mod tests;
