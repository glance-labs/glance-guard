//! What one command line runs, split where the shell splits it: its commands
//! without their redirects, and the command lines nested in it.
//!
//! The syntax tree says so. The parser can take commands for a heredoc, and some
//! text does not parse, so then the text is split by its quotes as well (ADR-0026).

use super::lower::{Command, Flow, Item, Node, Piece, Redirect, Script, Simple, Token};
use super::{Folder, Followed, MAX_DEPTH, WHOLE_COPIES, download};
use crate::shell::invocation::Invocation;
use crate::shell::nested::{
    SHELLS, echo, in_words, pipes_to_shell, printf, runs_printed, substitutions,
};
use crate::shell::words::{
    KEYWORDS, basename, delete_targets, mask_possible_heredocs, pattern, simple_commands, tokenize,
    write_targets,
};
use regex::Regex;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;

/// Where a command or a pipeline stands in a call.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Place {
    /// The number of its line: 0 for the call's own, then as [`walk`] meets them.
    line: usize,
    range: Range<usize>,
    /// The command that its line is nested in.
    outer: Option<Rc<Place>>,
}

impl Place {
    pub(in crate::shell) fn new(line: usize, range: Range<usize>) -> Self {
        Self {
            line,
            range,
            outer: None,
        }
    }

    /// Whether this, or a command it is nested in, is a part of one of `others`.
    pub(crate) fn is_in(&self, others: &[Self]) -> bool {
        let holds = |other: &Self, one: &Self| {
            let (start, end) = (one.range.start, one.range.end);
            other.line == one.line && other.range.start <= start && end <= other.range.end
        };
        let mut around = std::iter::successors(Some(self), |one| one.outer.as_deref());
        around.any(|one| others.iter().any(|other| holds(other, one)))
    }
}

/// Where a part of a line comes from.
#[derive(Clone)]
pub(in crate::shell) struct Origin {
    /// The folder it runs in.
    pub(in crate::shell) folder: Folder,
    /// The innermost command it is in. `None` for what only the text reading finds.
    pub(in crate::shell) place: Option<Rc<Place>>,
}

impl Origin {
    fn start() -> Self {
        Self {
            folder: Some("$PWD".into()),
            place: None,
        }
    }
}

/// The origin of each item in the lists of a [`Line`] with the same names.
#[derive(Default)]
struct Origins {
    commands: Vec<Origin>,
    inputs: Vec<Origin>,
    strings: Vec<Origin>,
    substitutions: Vec<Origin>,
}

#[derive(Default)]
pub(in crate::shell) struct Line {
    /// As in [`Place`].
    pub(in crate::shell) number: usize,
    /// Each command it runs, but not those in a substitution.
    pub(in crate::shell) commands: Vec<Invocation>,
    /// Every file it writes or deletes itself, repeats kept. A nested line counts
    /// its own (ADR-0008).
    pub(in crate::shell) targets: Vec<String>,
    /// Every file it reads with `<`, and each word a `for` goes through: its body can
    /// read them as files.
    pub(in crate::shell) inputs: Vec<String>,
    /// What it hands to a shell: `bash -c`, `eval`, `echo … | sh`, `bash <<EOF`.
    pub(in crate::shell) strings: Vec<String>,
    /// The code in each outermost `$(…)`, `<(…)` and backticks.
    pub(in crate::shell) substitutions: Vec<String>,
    /// What looks like one to the text reading alone, as in a heredoc that the shell
    /// does not expand. A program can run its input, as `git push --exec` does.
    pub(in crate::shell) in_data: Vec<String>,
    /// Where each pipeline is, and its commands by their place in `commands`. All of
    /// a line that does not parse counts as one.
    pub(in crate::shell) pipelines: Vec<(Range<usize>, Range<usize>)>,
    pub(in crate::shell) parsed: bool,
    pub(in crate::shell) defines_function: bool,
    origins: Origins,
    /// For a command by its place in `commands`: the strings that a word of it can be, as
    /// `$f` in a loop over several files.
    choices: HashMap<usize, HashMap<String, Vec<String>>>,
}

impl Line {
    /// Each command with its origin.
    pub(in crate::shell) fn placed_commands(&self) -> impl Iterator<Item = (&Invocation, &Origin)> {
        self.commands.iter().zip(&self.origins.commands)
    }

    /// Each of its `inputs` with its origin.
    pub(in crate::shell) fn placed_inputs(&self) -> impl Iterator<Item = (&String, &Origin)> {
        self.inputs.iter().zip(&self.origins.inputs)
    }

    /// Every string that `word` of the command at `at` can be.
    pub(in crate::shell) fn values(&self, at: usize, word: &str) -> Vec<String> {
        let values = self.choices.get(&at).and_then(|words| words.get(word));
        values.map_or_else(|| vec![word.to_owned()], Clone::clone)
    }

    /// Gives `origin` to each item that has none yet.
    fn set_origins(&mut self, origin: &Origin) {
        let origins = &mut self.origins;
        origins.commands.resize(self.commands.len(), origin.clone());
        origins.inputs.resize(self.inputs.len(), origin.clone());
        origins.strings.resize(self.strings.len(), origin.clone());
        let substitutions = self.substitutions.len();
        origins.substitutions.resize(substitutions, origin.clone());
    }
}

/// Reads `command`. What `printf` writes is cut off once it is longer than
/// `chars`, so a line that was cut always overruns the budget that is left.
pub(in crate::shell) fn read(command: &str, chars: usize, copies: &mut usize) -> Line {
    read_from(command, 0, Origin::start(), chars, copies)
}

/// [`read`] for the line with this `number`, which `start` runs.
fn read_from(
    command: &str,
    number: usize,
    start: Origin,
    chars: usize,
    copies: &mut usize,
) -> Line {
    let mut reader = Reader::new(chars, false, command.len());
    reader.line.number = number;
    reader.folder = start.folder;
    reader.outer = start.place;
    let parsed = super::with_syntax(command, |syntax| {
        reader.followed = super::follow(&syntax.script, reader.folder.clone(), copies);
        reader.visit(Node::Script(&syntax.script));
    });
    let mut origin = Origin {
        folder: reader.folder,
        place: None,
    };
    let mut line = reader.line;
    line.parsed = parsed.is_some();
    if line.parsed && !command.contains("<<") {
        return line;
    }
    if !line.parsed {
        origin.folder = origin
            .folder
            .and_then(|from| super::folder_in_text(command, &from));
        // The scan finds the sends of the call's own line, and they can be anywhere.
        origin.place = (number > 0).then(|| {
            let range = 0..command.len();
            Rc::new(Place {
                line: number,
                range,
                outer: reader.outer,
            })
        });
    }
    let text = split(command, chars);
    add_reading(&mut line.commands, text.commands);
    if !line.parsed {
        line.pipelines
            .push((0..command.len(), 0..line.commands.len()));
    }
    add_reading(&mut line.targets, text.targets);
    add_reading(&mut line.inputs, text.inputs);
    add_reading(&mut line.strings, text.strings);
    let mut substitutions = line.substitutions.clone();
    add_reading(&mut substitutions, text.substitutions);
    line.in_data = substitutions.split_off(line.substitutions.len());
    line.set_origins(&origin);
    line
}

/// Reads `command` and the command lines nested in it, the outer ones first. `visit`
/// gets each with its text. A `$(…)` is as deep as the line it is in, because the
/// parser limits those.
pub(in crate::shell) fn walk(command: &str, mut visit: impl FnMut(&str, &Line)) {
    // One allowance for every line, so nesting cannot multiply what they keep.
    let mut copies = WHOLE_COPIES;
    let mut lines = VecDeque::from([(0, command.to_owned(), Origin::start())]);
    let mut number = 0;
    while let Some((depth, text, origin)) = lines.pop_front() {
        // With no room for what `printf` repeats, a line is never longer than its source.
        let line = read_from(&text, number, origin, 0, &mut copies);
        number += 1;
        visit(&text, &line);
        let code = line
            .substitutions
            .into_iter()
            .zip(line.origins.substitutions);
        lines.extend(code.map(|(code, origin)| (depth, code, origin)));
        if depth < MAX_DEPTH {
            let strings = line.strings.into_iter().zip(line.origins.strings);
            lines.extend(strings.map(|(text, origin)| (depth + 1, text, origin)));
        }
    }
}

/// Adds what another reading of the same text found, so that each item is there
/// as often as in the reading that has more of it.
pub(in crate::shell) fn add_reading<T: Eq + Hash + Clone>(found: &mut Vec<T>, other: Vec<T>) {
    let mut counts: HashMap<T, usize> = HashMap::new();
    for item in &*found {
        *counts.entry(item.clone()).or_default() += 1;
    }
    found.extend(other.into_iter().filter(|item| {
        let left = counts.get_mut(item).filter(|left| **left > 0);
        left.map(|left| *left -= 1).is_none()
    }));
}

/// Reads `command` by its quotes, with all that looks like a heredoc left out.
fn split(command: &str, chars: usize) -> Line {
    static REDIRECT: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"^(?:[0-9]*|&)(<<<|<>|<|>>?\|?)([^\n\r\x{2028}\x{2029}]*)$"));
    let mut line = Line {
        substitutions: substitutions(command),
        ..Line::default()
    };
    let is_fed = pipes_to_shell(command);
    for mut words in simple_commands(&mask_possible_heredocs(command).text) {
        let keywords = words.iter().take_while(|word| KEYWORDS.contains(&&***word));
        words.drain(..keywords.count());
        let mut plain = Vec::new();
        let mut words = words.into_iter();
        while let Some(word) = words.next() {
            let Some(found) = REDIRECT.captures(&word) else {
                plain.push(word);
                continue;
            };
            let target = match &found[2] {
                "" => words.next().unwrap_or_default(),
                glued => glued.to_owned(),
            };
            // `2>&1` duplicates a descriptor and names no file.
            let names_file = !target.is_empty() && !target.starts_with('&');
            match &found[1] {
                "<" if names_file => line.inputs.push(target),
                kind if kind.contains('>') && names_file => line.targets.push(target),
                _ => {}
            }
        }
        line.strings.extend(in_words(&plain));
        let command = Invocation::without_redirects(plain);
        let program = basename(&command.program);
        line.targets.extend(write_targets(program, &command.args));
        line.targets.extend(delete_targets(program, &command.args));
        let printed = prints(program, &command.args, chars);
        line.strings.extend(printed.filter(|_| is_fed));
        line.commands.push(command);
    }
    line
}

fn prints(program: &str, args: &[String], chars: usize) -> Option<String> {
    match program {
        "echo" => Some(echo(args)),
        "printf" => Some(printf(args, chars)),
        _ => None,
    }
}

static BACKSLASHED: LazyLock<Regex> = LazyLock::new(|| pattern(r#"\\([`$\\"])"#));

struct Reader {
    line: Line,
    chars: usize,
    /// Text that a shell further on in this pipeline can read as its input.
    fed: Vec<String>,
    in_pipeline: bool,
    followed: Followed,
    /// Where the line is, and the command it is nested in.
    folder: Folder,
    outer: Option<Rc<Place>>,
    /// The innermost command being read.
    place: Option<Rc<Place>>,
    /// What the statements of the function body being read print outside a pipeline.
    output: Option<Vec<String>>,
    /// What each function defined so far prints, in any of its definitions.
    functions: HashMap<String, Vec<String>>,
    /// How much text calls to functions may still copy, so that calling one
    /// again and again cannot fill the memory.
    copies: usize,
}

impl Reader {
    fn new(chars: usize, in_pipeline: bool, copies: usize) -> Self {
        Self {
            line: Line::default(),
            chars,
            fed: Vec::new(),
            in_pipeline,
            followed: Followed::default(),
            folder: None,
            outer: None,
            place: None,
            output: None,
            functions: HashMap::new(),
            copies,
        }
    }

    fn visit(&mut self, node: Node) {
        let Node::Command(_) = node else {
            return self.visit_inside(node);
        };
        self.set_origins();
        let range = place(node);
        let folder = range
            .as_ref()
            .and_then(|at| self.followed.folders.get(&at.start));
        if let Some(folder) = folder {
            self.folder = folder.clone();
        }
        let place = range.map(|range| {
            let (line, outer) = (self.line.number, self.outer.clone());
            Rc::new(Place { line, range, outer })
        });
        let around = std::mem::replace(&mut self.place, place);
        self.visit_inside(node);
        self.set_origins();
        self.place = around;
    }

    /// Gives what was read since the last call the command and the folder it is in.
    fn set_origins(&mut self) {
        let (folder, place) = (self.folder.clone(), self.place.clone());
        self.line.set_origins(&Origin { folder, place });
    }

    fn visit_inside(&mut self, node: Node) {
        match node {
            Node::Script(script) => {
                for statement in &script.0 {
                    let mark = self.fed.len();
                    self.visit(Node::Command(&statement.command));
                    if !self.in_pipeline {
                        let printed = self.fed_since(mark);
                        if let Some(output) = &mut self.output {
                            output.extend(printed);
                        }
                    }
                }
            }
            Node::Command(command @ (Command::Simple(_) | Command::Pipeline(_))) => {
                let first = self.line.commands.len();
                let outer = std::mem::replace(&mut self.in_pipeline, true);
                match command {
                    Command::Simple(simple) => self.simple(simple),
                    _ => node.children(&mut |stage| self.visit(stage)),
                }
                self.in_pipeline = outer;
                if !outer && let Some(at) = place(node) {
                    let commands = first..self.line.commands.len();
                    self.line.pipelines.push((at, commands));
                }
            }
            // A call prints what the body prints.
            Node::Command(Command::Function { names, .. }) if let Some(name) = names.first() => {
                self.line.defines_function = true;
                let mark = self.fed.len();
                let outer = self.output.replace(Vec::new());
                node.children(&mut |child| self.visit(child));
                let mut printed = std::mem::replace(&mut self.output, outer).unwrap_or_default();
                // Defining runs nothing, so in a pipeline the body's text leaves `fed`.
                printed.append(&mut self.fed_since(mark));
                let known = self.functions.entry(value(name)).or_default();
                known.extend(printed);
            }
            Node::Command(Command::For { words, .. }) => {
                let words = words.iter().flatten();
                self.line.inputs.extend(words.map(value));
                node.children(&mut |child| self.visit(child));
            }
            Node::Command(Command::Redirected(command, redirects)) => {
                redirects
                    .iter()
                    .for_each(|redirect| self.redirect(redirect));
                self.visit(Node::Command(command));
            }
            Node::Piece(Piece::Commands { text, .. }) => {
                let code = text.trim_start_matches(['$', '<', '>']);
                let inner = code.get(1..code.len() - 1).unwrap_or_default();
                // Inside backticks, `\``, `\$` and `\\` stand for the character itself.
                // Inside double quotes, so does `\"`. Reading `\"` that way everywhere errs
                // toward finding more code.
                let code = match code.starts_with('`') {
                    true => BACKSLASHED.replace_all(inner, "$1").into_owned(),
                    false => inner.to_owned(),
                };
                self.line.substitutions.push(code);
            }
            _ => node.children(&mut |child| self.visit(child)),
        }
    }

    fn simple(&mut self, simple: &Simple) {
        let mut words = Vec::new();
        let mut choices = HashMap::new();
        let name = simple.name.iter();
        let before = simple.before.iter().map(Item::node);
        let nodes = before.chain(name.map(Node::Token));
        for node in nodes.chain(simple.after.iter().map(Item::node)) {
            match node {
                Node::Redirect(redirect) => {
                    self.redirect(redirect);
                    continue;
                }
                Node::Token(token) => {
                    words.extend(self.expanded(token));
                    let at = token.at.as_ref();
                    if let Some(values) = at.and_then(|at| self.followed.choices.get(at)) {
                        choices.insert(value(token), values.clone());
                    }
                }
                Node::Assign(assign) => words.push(match &assign.value {
                    Some(value) => format!("{}={}", assign.name, value.value),
                    None => assign.text.clone(),
                }),
                _ => {}
            }
            self.visit(node);
        }
        if words.is_empty() {
            return;
        }
        let strings = in_words(&words);
        let command = Invocation::without_redirects(words);
        let args = &command.args;
        if !command.program.is_empty() {
            let program = &command.program;
            let targets = &mut self.line.targets;
            targets.extend(write_targets(basename(program), args));
            targets.extend(delete_targets(basename(program), args));
            let program = command.name();
            // `eval "$(cat <<EOF …)"` and `bash <(cat <<EOF …)` run what it prints.
            if runs_printed(program) {
                let words = simple.after.iter().filter_map(|item| match item {
                    Item::Token(word) => Some(word),
                    _ => None,
                });
                words.for_each(|word| self.printed(word));
            }
            if download::reads_code(program, args) {
                self.line.strings.append(&mut self.fed);
            } else if SHELLS.contains(&program) && strings.is_empty() {
                // An operand can be empty or name the shell's input, as in `| sh $OPTIONS`.
                self.line.strings.append(&mut self.fed);
            }
            self.call(program);
            self.fed.extend(prints(program, args, self.chars));
        } else if command.starts_a_shell {
            // With no command, `sudo -s` reads commands from its input.
            self.line.strings.append(&mut self.fed);
        }
        self.line.strings.extend(strings);
        if !choices.is_empty() {
            self.line.choices.insert(self.line.commands.len(), choices);
        }
        self.line.commands.push(command);
    }

    /// The words that `token` expands to, or `token` as written when that is not known.
    fn expanded(&self, token: &Token) -> Vec<String> {
        let at = token.at.as_ref();
        let expanded = at.and_then(|at| self.followed.expansions.get(at));
        expanded.map_or_else(|| vec![value(token)], Clone::clone)
    }

    /// What was fed from `mark` on. A shell in between may have read more than that.
    fn fed_since(&mut self, mark: usize) -> Vec<String> {
        self.fed.split_off(mark.min(self.fed.len()))
    }

    /// Adds what `program` prints if it is a function. Past the budget its text is
    /// handed to a shell once and the function forgotten, so that it is still checked.
    fn call(&mut self, program: &str) {
        let Some(printed) = self.functions.remove(program) else {
            return;
        };
        // An empty line costs one, so that doubling `echo` with no words stays bounded.
        let size = printed.iter().map(|text| text.len() + 1).sum();
        match self.copies.checked_sub(size) {
            Some(left) => {
                self.copies = left;
                self.fed.extend_from_slice(&printed);
                self.functions.insert(program.to_owned(), printed);
            }
            None => {
                self.copies = 0;
                self.line.strings.extend(printed);
            }
        }
    }

    fn redirect(&mut self, redirect: &Redirect) {
        if let Some(target) = redirect.target.as_ref().filter(|_| redirect.writes) {
            self.line.targets.push(target.value.clone());
        }
        match (&redirect.flow, &redirect.target) {
            (Flow::Input, Some(file)) => {
                let at = file.at.as_ref();
                let values = at.and_then(|at| self.followed.choices.get(at));
                let files = values.cloned().unwrap_or_else(|| self.expanded(file));
                self.line.inputs.extend(files);
            }
            (Flow::Text, Some(text)) => self.fed.push(text.value.clone()),
            (Flow::Body(body), _) => self.fed.push(body.clone()),
            _ => {}
        }
        Node::Redirect(redirect).children(&mut |child| self.visit(child));
    }

    /// Adds the text that the substitutions in `word` print.
    fn printed(&mut self, word: &Token) {
        let mut pieces: Vec<&Piece> = word.pieces.iter().collect();
        while let Some(piece) = pieces.pop() {
            pieces.extend(piece.pieces());
            if let Piece::Commands { script, .. } = piece {
                let text = printed_text(script, self.chars, &mut self.copies);
                self.line.strings.extend(text);
            }
        }
    }
}

/// The text that `script` prints with `echo`, `printf`, a here-document or a function,
/// as `bash <(echo '…')` reads it. Its calls to functions spend `copies`.
pub(super) fn printed_text(script: &Script, chars: usize, copies: &mut usize) -> Vec<String> {
    let mut inside = Reader::new(chars, true, *copies);
    inside.visit(Node::Script(script));
    *copies = inside.copies;
    let mut text = inside.fed;
    // Past the budget, what its functions print is only in its strings.
    if *copies == 0 {
        text.append(&mut inside.line.strings);
    }
    text
}

/// A `$'…'` word is decoded as the scan does it, so that both find the same word.
fn value(token: &Token) -> String {
    match token.pieces[..] {
        [Piece::Quoted(_)] if token.text.starts_with('$') => tokenize(&token.text).concat(),
        _ => token.value.clone(),
    }
}

/// From the first word under `node` to the last, with its heredocs.
pub(super) fn place(node: Node) -> Option<Range<usize>> {
    let mut place = match node {
        Node::Token(token) => return token.at.clone(),
        Node::Redirect(redirect) => redirect.at.clone(),
        _ => None,
    };
    node.children(&mut |child| {
        place = match (place.take(), self::place(child)) {
            (Some(a), Some(b)) => Some(a.start.min(b.start)..a.end.max(b.end)),
            (a, b) => a.or(b),
        };
    });
    place
}

#[cfg(test)]
mod tests;
