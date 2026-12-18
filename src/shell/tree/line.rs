//! What one command line runs, split where the shell splits it: its commands
//! without their redirects, and the command lines nested in it.
//!
//! The syntax tree says so. The parser can take commands for a heredoc, and some
//! text does not parse, so then the text is split by its quotes as well (ADR-0026).

use super::lower::{Command, Flow, Inside, Item, Node, Piece, Redirect, Simple, Token};
use super::{MAX_DEPTH, download};
use crate::shell::invocation::{Invocation, name};
use crate::shell::nested::{SHELLS, echo, in_words, pipes_to_shell, printf, substitutions};
use crate::shell::words::{
    KEYWORDS, basename, delete_targets, mask_possible_heredocs, pattern, simple_commands, tokenize,
    write_targets,
};
use regex::Regex;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Default)]
pub(in crate::shell) struct Line {
    /// Each command it runs, but not those in a substitution.
    pub(in crate::shell) commands: Vec<Invocation>,
    /// Every file it writes or deletes itself, repeats kept. A nested line counts
    /// its own (ADR-0008).
    pub(in crate::shell) targets: Vec<String>,
    /// Every file it reads with `<`.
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
}

/// Reads `command`. What `printf` writes is cut off once it is longer than
/// `chars`, so a line that was cut always overruns the budget that is left.
pub(in crate::shell) fn read(command: &str, chars: usize) -> Line {
    let mut reader = Reader::new(chars, false);
    let parsed = super::with_syntax(command, |syntax| {
        reader.visit(Node::Script(&syntax.script));
    });
    let mut line = reader.line;
    line.parsed = parsed.is_some();
    if line.parsed && !command.contains("<<") {
        return line;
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
    line
}

/// Reads `command` and the command lines nested in it, the outer ones first. `visit`
/// gets each with its text. A `$(…)` is as deep as the line it is in, because the
/// parser limits those.
pub(in crate::shell) fn walk(command: &str, mut visit: impl FnMut(&str, &Line)) {
    let mut lines = VecDeque::from([(0, command.to_owned())]);
    while let Some((depth, text)) = lines.pop_front() {
        // With no room for what `printf` repeats, a line is never longer than its source.
        let line = read(&text, 0);
        visit(&text, &line);
        lines.extend(line.substitutions.into_iter().map(|code| (depth, code)));
        if depth < MAX_DEPTH {
            lines.extend(line.strings.into_iter().map(|text| (depth + 1, text)));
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
    /// Text printed by simple function definitions, emitted when invoked.
    functions: HashMap<String, Vec<String>>,
    /// Simple literal variable assignments for expanding `$x`/`${x}`.
    vars: HashMap<String, String>,
    /// Heredoc bodies written to a file, fed as code if a later command runs that file.
    written_bodies: HashMap<String, String>,
    /// Inside a part that may not run, or that runs in a subshell: assignments there
    /// are not kept.
    may_not_assign: bool,
    /// Names assigned in a branch, which may or may not have run.
    branch_assigns: Option<Vec<String>>,
}

impl Reader {
    fn new(chars: usize, in_pipeline: bool) -> Self {
        Self {
            line: Line::default(),
            chars,
            fed: Vec::new(),
            in_pipeline,
            functions: HashMap::new(),
            vars: HashMap::new(),
            written_bodies: HashMap::new(),
            may_not_assign: false,
            branch_assigns: None,
        }
    }

    /// Runs a part in a subshell: its assignments do not outlive it.
    fn subshell<T>(&mut self, visit: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.vars.clone();
        let done = self.uncertain(visit);
        self.vars = saved;
        done
    }

    /// Runs a part whose assignments do not outlive it, or may not happen.
    fn uncertain<T>(&mut self, visit: impl FnOnce(&mut Self) -> T) -> T {
        let outer = std::mem::replace(&mut self.may_not_assign, true);
        let done = visit(self);
        self.may_not_assign = outer;
        done
    }

    fn visit(&mut self, node: Node) {
        match node {
            Node::Script(script) => {
                for statement in &script.0 {
                    let mark = self.fed.len();
                    // A background statement runs in a subshell.
                    match statement.background {
                        true => self.subshell(|r| r.visit(Node::Command(&statement.command))),
                        false => self.visit(Node::Command(&statement.command)),
                    }
                    if !self.in_pipeline {
                        self.fed.truncate(mark);
                    }
                }
            }
            Node::Command(command @ (Command::Simple(_) | Command::Pipeline(_))) => {
                let first = self.line.commands.len();
                let outer = std::mem::replace(&mut self.in_pipeline, true);
                match command {
                    Command::Simple(simple) => self.simple(simple),
                    // Each stage of a pipeline runs in a subshell.
                    Command::Pipeline(stages) if stages.len() > 1 => {
                        self.subshell(|reader| node.children(&mut |stage| reader.visit(stage)));
                    }
                    _ => node.children(&mut |stage| self.visit(stage)),
                }
                self.in_pipeline = outer;
                if !outer && let Some(at) = place(node) {
                    let commands = first..self.line.commands.len();
                    self.line.pipelines.push((at, commands));
                }
            }
            Node::Command(Command::Repeats {
                binds: None,
                inside,
            }) if matches!(inside.first(), Some(Inside::Token(_))) => {
                let mut names = Vec::new();
                for part in inside {
                    match part {
                        Inside::Token(token) => names.push(value(token)),
                        Inside::Script(script) => {
                            let mark = self.fed.len();
                            let outer = std::mem::replace(&mut self.in_pipeline, true);
                            // Defining a function runs nothing.
                            self.subshell(|r| r.visit(Node::Script(script)));
                            self.in_pipeline = outer;
                            let printed: Vec<String> = self.fed.drain(mark..).collect();
                            if !printed.is_empty() {
                                for name in &names {
                                    self.functions.insert(name.clone(), printed.clone());
                                }
                            }
                        }
                        Inside::Pieces(_) => node.children(&mut |child| self.visit(child)),
                    }
                }
            }
            // A loop body may run any number of times, and a `for` binds its variable.
            Node::Command(Command::For { .. } | Command::Repeats { .. })
                if !matches!(node, Node::Command(Command::Repeats { binds: None, inside })
                    if matches!(inside.first(), Some(Inside::Token(_)))) =>
            {
                if let Node::Command(Command::For { name, .. }) = node {
                    self.forget(Some(name.clone()));
                }
                if let Node::Command(Command::Repeats {
                    binds: Some(name), ..
                }) = node
                {
                    self.forget(Some(name.clone()));
                }
                let outer = self.branch_assigns.replace(Vec::new());
                self.uncertain(|reader| node.children(&mut |child| reader.visit(child)));
                self.forget_branch(outer);
            }
            Node::Command(Command::Subshell(_)) => {
                self.subshell(|reader| node.children(&mut |child| reader.visit(child)));
            }
            Node::Command(Command::Chain(_) | Command::Branches(_)) => {
                let outer = self.branch_assigns.replace(Vec::new());
                self.uncertain(|reader| node.children(&mut |child| reader.visit(child)));
                self.forget_branch(outer);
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

    /// Names a command or loop may have set become unknown, unless the command may
    /// not run here. A branch around it drops them afterwards.
    fn forget<I: IntoIterator<Item = String>>(&mut self, names: I) {
        for name in names {
            self.vars.remove(&name);
            if let Some(branch) = &mut self.branch_assigns {
                branch.push(name.clone());
            }
        }
    }

    /// Ends a branch or loop: names assigned in it become unknown afterwards.
    fn forget_branch(&mut self, outer: Option<Vec<String>>) {
        let assigned = std::mem::replace(&mut self.branch_assigns, outer).unwrap_or_default();
        self.forget(assigned);
    }

    fn simple(&mut self, simple: &Simple) {
        let mut words = Vec::new();
        let records_vars = simple.name.as_ref().is_none_or(|name| {
            matches!(
                name.value.as_str(),
                "export" | "local" | "declare" | "typeset" | "readonly"
            )
        });
        let name = simple.name.iter();
        let before = simple.before.iter().map(Item::node);
        let nodes = before.chain(name.map(Node::Token));
        for node in nodes.chain(simple.after.iter().map(Item::node)) {
            match node {
                Node::Redirect(redirect) => {
                    self.redirect(redirect);
                    continue;
                }
                Node::Token(token) => words.extend(expand(token, &self.vars)),
                Node::Assign(assign) => {
                    if let Some(assigned) = &mut self.branch_assigns {
                        assigned.push(assign.name.clone());
                    }
                    if records_vars && self.may_not_assign {
                        // The assignment may change the name, but its new value is not known.
                        self.vars.remove(&assign.name);
                    } else if records_vars {
                        match &assign.value {
                            Some(token) if is_literal_token(token) => {
                                self.vars.insert(assign.name.clone(), value(token));
                            }
                            _ => {
                                self.vars.remove(&assign.name);
                            }
                        }
                    }
                    words.push(match &assign.value {
                        Some(value) => format!("{}={}", assign.name, value.value),
                        None => assign.text.clone(),
                    });
                }
                _ => {}
            }
            self.visit(node);
        }
        self.record_written_bodies(simple);
        if words.is_empty() {
            return;
        }
        let strings = in_words(&words);
        let command = Invocation::without_redirects(words);
        let args = &command.args;
        // These commands set variables from their input or from code they run.
        let mut operands = args.iter().filter(|word| !word.starts_with('-'));
        match command.name() {
            "unset" | "read" | "mapfile" | "readarray" => self.forget(operands.cloned()),
            "printf" if args.iter().any(|word| word == "-v") => {
                let target = args.iter().skip_while(|word| *word != "-v").nth(1);
                self.forget(target.cloned());
            }
            "getopts" => self.forget(operands.nth(1).cloned()),
            name @ ("eval" | "source" | ".")
                if operands.clone().next().is_some() || name == "eval" =>
            {
                self.forget(self.vars.keys().cloned().collect::<Vec<_>>());
            }
            _ => {}
        }
        if !command.program.is_empty() {
            let raw_program = &command.program;
            let written = write_targets(basename(raw_program), args);
            if basename(raw_program) == "tee" && !self.fed.is_empty() {
                let body = self.fed.join("\n");
                for target in &written {
                    self.written_bodies
                        .insert(norm_script_path(target).to_owned(), body.clone());
                }
            }
            let targets = &mut self.line.targets;
            targets.extend(written);
            targets.extend(delete_targets(basename(raw_program), args));
            let program = command.name();
            // `eval "$(cat <<EOF …)"` and `bash <(cat <<EOF …)` run what it prints.
            if matches!(program, "eval" | "source" | ".") || SHELLS.contains(&program) {
                let words = simple.after.iter().filter_map(|item| match item {
                    Item::Token(word) => Some(word),
                    _ => None,
                });
                words.for_each(|word| self.printed(word));
            }
            if let Some(body) = self.written_bodies.get(norm_script_path(raw_program)) {
                self.line.strings.push(body.clone());
            } else if (matches!(program, "source" | ".") || SHELLS.contains(&program))
                && let Some(file) = args.iter().find(|word| !word.starts_with('-'))
                && let Some(body) = self.written_bodies.get(norm_script_path(file))
            {
                self.line.strings.push(body.clone());
            }
            let git_execs = git_exec_values(program, args);
            // A shell given code of its own reads its input only if that code runs it.
            let reads_input = strings.is_empty() || strings.iter().any(|code| runs_stdin(code));
            if download::reads_code(program, args)
                || (SHELLS.contains(&program) && reads_input)
                || !git_execs.is_empty()
            {
                self.line.strings.append(&mut self.fed);
            }
            self.line.strings.extend(git_execs);
            if let Some(printed) = self.functions.get(program) {
                self.fed.extend(printed.iter().cloned());
            }
            self.fed.extend(prints(program, args, self.chars));
        } else if runs_a_shell(&command.before) {
            // With no command, `sudo -s` reads commands from its input.
            self.line.strings.append(&mut self.fed);
        }
        self.line.strings.extend(strings);
        self.line.commands.push(command);
    }

    /// Remembers a here-document or here-string that a command writes to a file.
    fn record_written_bodies(&mut self, simple: &Simple) {
        let items = simple.before.iter().chain(&simple.after);
        let redirects = items.filter_map(|item| match item {
            Item::Redirect(redirect) => Some(redirect),
            _ => None,
        });
        let mut body: Option<String> = None;
        let mut outputs: Vec<String> = Vec::new();
        for redirect in redirects {
            if let Some(target) = redirect.target.as_ref().filter(|_| redirect.writes) {
                outputs.push(target.value.clone());
            }
            match (&redirect.flow, &redirect.target) {
                (Flow::Body(text), _) => body = Some(text.clone()),
                (Flow::Text, Some(text)) => body = Some(text.value.clone()),
                _ => {}
            }
        }
        if let Some(body) = body {
            for target in outputs {
                self.written_bodies
                    .insert(norm_script_path(&target).to_owned(), body.clone());
            }
        }
    }

    fn redirect(&mut self, redirect: &Redirect) {
        if let Some(target) = redirect.target.as_ref().filter(|_| redirect.writes) {
            self.line.targets.push(target.value.clone());
        }
        match (&redirect.flow, &redirect.target) {
            (Flow::Input, Some(file)) => self.line.inputs.push(file.value.clone()),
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
                let mut inside = Reader::new(self.chars, true);
                inside.visit(Node::Script(script));
                self.line.strings.append(&mut inside.fed);
            }
        }
    }
}

/// Whether this is `sudo -s`, `sudo -i` or `doas -s`, which start the user's shell.
fn runs_a_shell(before: &[String]) -> bool {
    let is_sudo = before
        .first()
        .is_some_and(|word| matches!(name(word), "sudo" | "doas"));
    let letters = before.iter().filter_map(|word| word.strip_prefix('-'));
    is_sudo
        && letters
            .filter(|word| !word.starts_with('-'))
            .any(|word| word.contains(['s', 'i']))
}

/// A `$'…'` word is decoded as the scan does it, so that both find the same word.
fn value(token: &Token) -> String {
    match token.pieces[..] {
        [Piece::Quoted(_)] if token.text.starts_with('$') => tokenize(&token.text).concat(),
        _ => token.value.clone(),
    }
}

/// From the first word under `node` to the last, with its heredocs.
fn place(node: Node) -> Option<Range<usize>> {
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

/// Whether a shell that is given this code also runs what arrives on its input: the
/// code runs a shell that reads its input, or eval of what it reads.
fn runs_stdin(code: &str) -> bool {
    const INPUT: [&str; 4] = ["-", "/dev/stdin", "/dev/fd/0", "/proc/self/fd/0"];
    read(code, 0).commands.iter().any(|command| {
        let program = command.name();
        let args: Vec<&str> = command.args.iter().map(String::as_str).collect();
        // `$(cat)` as the command runs what arrives on the input.
        if command.program == "$(cat)" {
            return true;
        }
        if program == "eval" {
            return args
                .iter()
                .any(|word| word.contains("cat") || word.contains("/dev/"));
        }
        let shell = SHELLS.contains(&program);
        if !(shell || matches!(program, "source" | ".")) {
            return false;
        }
        let mut rest = args
            .iter()
            .skip_while(|arg| arg.starts_with(['-', '+']) && !matches!(**arg, "-" | "--"));
        // `-s` reads the input only while it is still a shell option, before the script.
        // With `-c`, bash runs only the command string and not its input.
        let option = |letter: char| {
            args.iter()
                .take_while(|arg| arg.starts_with(['-', '+']) && **arg != "--")
                .any(|arg| arg.starts_with('-') && !arg.starts_with("--") && arg.contains(letter))
        };
        let bash_command_string = program == "bash" && option('c');
        let reads_stdin_option = shell
            && !bash_command_string
            && args
                .iter()
                .take_while(|arg| arg.starts_with(['-', '+']) && **arg != "--")
                .any(|arg| arg.starts_with('-') && !arg.starts_with("--") && arg.contains('s'));
        if reads_stdin_option {
            return true;
        }
        match rest.next() {
            // `sh -s` reads its input, and so does a shell with no operand.
            None => !args.iter().any(|arg| arg.starts_with('-')),
            Some(script) if shell && option('c') => runs_stdin(script),
            // After `--`, no operand or a stdin operand reads the input.
            Some(&"--") => rest.next().is_none_or(|file| INPUT.contains(file)),
            Some(file) => INPUT.contains(file),
        }
    })
}

fn norm_script_path(path: &str) -> &str {
    path.strip_prefix("./")
        .filter(|rest| !rest.is_empty())
        .unwrap_or(path)
}

fn git_exec_values(program: &str, args: &[String]) -> Vec<String> {
    if program != "git" {
        return Vec::new();
    }
    const FLAGS: [&str; 3] = ["--exec", "--upload-pack", "--receive-pack"];
    let mut values = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if FLAGS.contains(&arg.as_str()) {
            if let Some(val) = iter.next() {
                values.push(val.clone());
            }
        } else if let Some((flag, val)) = arg.split_once('=')
            && FLAGS.contains(&flag)
        {
            values.push(val.to_owned());
        }
    }
    values
}

fn is_literal_token(token: &Token) -> bool {
    token.pieces.iter().all(is_literal_piece)
}

fn is_literal_piece(piece: &Piece) -> bool {
    match piece {
        Piece::Literal { .. } | Piece::Quoted(_) => true,
        Piece::Double(inner) => inner.iter().all(is_literal_piece),
        _ => false,
    }
}

fn simple_param_name(text: &str) -> Option<&str> {
    let name = text.strip_prefix("${")?.strip_suffix('}')?;
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .then_some(name)
}

/// The words a token becomes: its variables replaced by known literal values, and an
/// unquoted comma brace expanded, as the shell does before it runs the command.
fn expand(token: &Token, vars: &HashMap<String, String>) -> Vec<String> {
    let pieces = &token.pieces;
    let comma = |piece: &Piece| matches!(piece, Piece::Literal { value, .. } if value == ",");
    let brace = pieces
        .iter()
        .position(|piece| matches!(piece, Piece::Brace { inside, .. } if inside.iter().any(comma)));
    let unchanged = || vec![value(token)];
    match brace {
        Some(at) => {
            let Piece::Brace { inside, .. } = &pieces[at] else {
                unreachable!()
            };
            let mut words = Vec::new();
            for alt in inside.split(comma) {
                let parts = pieces[..at].iter().chain(alt).chain(&pieces[at + 1..]);
                match expand_pieces(parts, vars) {
                    Some(word) => words.push(word),
                    None => return unchanged(),
                }
            }
            words
        }
        None if vars.is_empty() => unchanged(),
        None => expand_pieces(pieces.iter(), vars).map_or_else(unchanged, |word| vec![word]),
    }
}

/// The text of these pieces with known variables replaced. None when a piece is not
/// literal text, a quote, a brace or a known variable.
fn expand_pieces<'a>(
    pieces: impl Iterator<Item = &'a Piece>,
    vars: &HashMap<String, String>,
) -> Option<String> {
    let mut out = String::new();
    for piece in pieces {
        let known = |name: Option<&str>| name.and_then(|name| vars.get(name));
        match piece {
            Piece::Literal { value, .. } | Piece::Brace { text: value, .. } => out.push_str(value),
            Piece::Quoted(text) if text.starts_with("$'") => out.push_str(&tokenize(text).concat()),
            Piece::Quoted(text) => out.push_str(text.trim_matches('\'')),
            Piece::Double(inner) => out.push_str(&expand_pieces(inner.iter(), vars)?),
            Piece::Variable(text) => out.push_str(known(text.strip_prefix('$')).unwrap_or(text)),
            Piece::Parameter { text, .. } => {
                out.push_str(known(simple_param_name(text)).unwrap_or(text));
            }
            _ => return None,
        }
    }
    Some(out)
}
#[cfg(test)]
mod tests;
