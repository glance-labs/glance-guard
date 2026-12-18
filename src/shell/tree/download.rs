//! Follows what `curl` and the like download, through pipes, files and
//! substitutions, to see whether the command runs it, as in `bash <(curl …)`.
//!
//! D5 stops that in every mode, so this errs towards silence: what the download
//! is handed to has to read it as code, and a file has to be the same for certain.

use super::lower::{
    self, Command, Flow, Inside, Item, Node, Piece, Redirect, Script, Simple, Token,
};
use super::{Budget, MAX_DEPTH, READERS};
use crate::shell::invocation::{name, start};
use crate::shell::nested::{self, SHELLS};
use crate::shell::{Size, scan};
use crate::text::{self, pattern};
use regex::{Captures, Regex};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Found {
    /// The hosts of every download it runs. `None` when it runs none.
    pub(crate) run: Option<Vec<String>>,
    /// What it hands to a shell is too much, or nests too deep, to read. Not set
    /// when the command alone is over the limit: the arg bound asks about that.
    pub(crate) unread: bool,
}

/// Reads `command` and the strings it hands to a shell, up to `limit` together.
/// `hosts` stand for those of a download that names none, as in `curl "$url"`.
/// Needs a stack of 16 MB.
pub(in crate::shell) fn find(command: &str, hosts: &[String], limit: Size) -> Found {
    let unnamed = Stream {
        hosts: hosts.to_vec(),
        from: None,
    };
    let mut walk = Walk {
        budget: Budget::new(limit),
        depth: 0,
        found: Found::default(),
        streams: vec![unnamed],
        files: HashMap::new(),
        paths: Paths::new(),
        dir: START,
        may_not_run: false,
        vars: HashMap::new(),
    };
    walk.read(command, Input::default());
    if let Some(hosts) = &mut walk.found.run {
        let mut seen = HashSet::new();
        hosts.retain(|host| seen.insert(host.clone()));
    }
    walk.found
}

/// Data with a download in it, by its place in [`Walk::streams`].
type Id = usize;

/// A download whose URL names no host.
const UNNAMED: Id = 0;

/// Emptied once it is run. Two streams that meet make a third, so that following
/// one costs the same however many hosts it has.
#[derive(Default)]
struct Stream {
    hosts: Vec<String>,
    from: Option<[Id; 2]>,
}

struct Walk {
    budget: Budget,
    /// How many strings handed to a shell this one is in.
    depth: usize,
    found: Found,
    streams: Vec<Stream>,
    /// The files that hold a download.
    files: HashMap<PathId, Id>,
    paths: Paths,
    dir: PathId,
    /// In a part that may not run, so a file it writes may also be as it was.
    may_not_run: bool,
    /// Simple literal variable assignments for resolving `$c` in program words.
    vars: HashMap<String, String>,
}

#[derive(Clone, Copy, Default)]
struct Input<'t> {
    download: Option<Id>,
    /// What `<<<` or a here-document spells out.
    text: Option<&'t str>,
    /// Several commands have it, and it is unclear which of them reads it.
    is_shared: bool,
}

/// A word that is one substitution and nothing else.
#[derive(Clone)]
struct Substitution {
    /// `<(…)`, which is a file. Otherwise `$(…)` or backticks, which are text.
    is_file: bool,
    prints: Option<Id>,
    /// Literal text printed by `echo`/`printf` inside `<(…)`.
    printed_text: Option<String>,
}

/// The words of one command, with the substitution each one is.
#[derive(Default)]
struct Words {
    values: Vec<String>,
    substitutions: Vec<Option<Substitution>>,
}

/// Each function that walks a part of the command returns the download it prints.
impl Walk {
    /// A whole command line.
    fn read(&mut self, source: &str, input: Input) -> Option<Id> {
        if self.depth > MAX_DEPTH || !self.budget.spend(source) {
            self.found.unread |= self.depth > 0;
            return None;
        }
        let syntax = lower::parse(source);
        let script = match &*syntax {
            Ok(syntax) => &syntax.script,
            Err(why) => {
                // Past one of the parser's own limits. Otherwise no shell runs it.
                self.found.unread |= why.evaluates;
                return None;
            }
        };
        let prints = self.script(script, input);
        // `eval "$(curl …)"`: what it prints was put in the line before the shell
        // reads it. On the command's own line it names a program, not code.
        for statement in &script.0 {
            if self.depth > 0
                && let Command::Simple(simple) = &statement.command
                && let (Some(word), [], []) = (&simple.name, &*simple.before, &*simple.after)
                && let Some(code) = self.token(word)
            {
                self.run(code.prints);
            }
        }
        prints
    }

    /// A string that this command hands to a shell.
    fn nested(&mut self, source: &str, input: Input) -> Option<Id> {
        self.depth += 1;
        let prints = self.scoped(|walk| walk.read(source, input));
        self.depth -= 1;
        prints
    }

    /// Where a `cd` does not outlive `walk`.
    fn scoped<T>(&mut self, walk: impl FnOnce(&mut Self) -> T) -> T {
        let dir = self.dir;
        let vars = self.vars.clone();
        let done = walk(self);
        self.dir = dir;
        self.vars = vars;
        done
    }

    fn script(&mut self, script: &Script, mut input: Input) -> Option<Id> {
        input.is_shared |= script.0.len() > 1;
        self.statements(script, input)
    }

    fn statements(&mut self, script: &Script, input: Input) -> Option<Id> {
        script.0.iter().fold(None, |prints, statement| {
            let walk = |walk: &mut Self| walk.command(&statement.command, input);
            let next = match statement.background {
                true => self.scoped(walk),
                false => walk(self),
            };
            self.join(prints, next)
        })
    }

    fn command(&mut self, command: &Command, input: Input) -> Option<Id> {
        let certain = !self.may_not_run;
        let shared = Input {
            is_shared: true,
            ..input
        };
        let prints = match command {
            Command::Simple(simple) => return self.simple(simple, input),
            Command::Group(body) => return self.statements(body, input),
            Command::Subshell(body) => return self.scoped(|walk| walk.script(body, input)),
            Command::Pipeline(stages) => {
                let mut input = input;
                for stage in stages {
                    let download = self.scoped(|walk| walk.command(stage, input));
                    input = Input {
                        download,
                        text: heredoc(stage),
                        ..Input::default()
                    };
                }
                return input.download;
            }
            Command::Redirected(command, redirects) => {
                let input = self.input(redirects, input);
                let prints = self.command(command, input);
                return self.output(redirects, prints);
            }
            Command::Chain(parts) => {
                let mut prints = None;
                for (_, part) in parts {
                    let next = self.command(part, shared);
                    prints = self.join(prints, next);
                    self.may_not_run = true;
                }
                prints
            }
            Command::For {
                name, words, body, ..
            } => {
                for word in words.iter().flatten() {
                    self.token(word);
                }
                self.paths.assign(name);
                self.vars.remove(name);
                self.may_not_run = true;
                self.scoped(|walk| walk.script(body, shared))
            }
            Command::Repeats { inside, .. } | Command::Branches(inside) => {
                self.may_not_run = true;
                // A function, `select` or `for ((…))`.
                let sets_variables = matches!(command, Command::Repeats { .. })
                    && !matches!(inside[..], [Inside::Script(_), ..]);
                self.paths.forget(sets_variables);
                if sets_variables {
                    self.vars.clear();
                }
                let prints = self.scoped(|walk| {
                    inside.iter().fold(None, |prints, part| {
                        let next = match part {
                            Inside::Script(script) => walk.script(script, shared),
                            Inside::Token(token) => walk.pieces(&token.pieces).and(None),
                            Inside::Pieces(pieces) => walk.pieces(pieces).and(None),
                        };
                        walk.join(prints, next)
                    })
                });
                self.paths.forget(sets_variables);
                prints
            }
            Command::Arithmetic(text, pieces) => {
                if assigns(text) {
                    self.vars.clear();
                }
                self.paths.forget(assigns(text));
                self.pieces(pieces).and(None)
            }
        };
        self.may_not_run = !certain;
        prints
    }

    fn simple(&mut self, simple: &Simple, input: Input) -> Option<Id> {
        let mut words = Words::default();
        let mut redirects = Vec::new();
        let records_vars = simple.name.as_ref().is_none_or(|name| {
            matches!(
                name.value.as_str(),
                "export" | "local" | "declare" | "typeset" | "readonly"
            )
        });
        for item in &simple.before {
            match item {
                Item::Redirect(redirect) => redirects.push(redirect),
                _ => self.children(item.node()),
            }
            // Before a program it is only for that program.
            if let (Item::Assign(assign), None) = (item, &simple.name) {
                self.paths.assign(&assign.name);
                match &assign.value {
                    Some(token) if super::line::is_literal_token(token) => {
                        self.vars.insert(assign.name.clone(), token.value.clone());
                    }
                    _ => {
                        self.vars.remove(&assign.name);
                    }
                }
            }
        }
        if let Some(name) = &simple.name {
            let expanded = super::line::expand_token(name, &self.vars);
            words.push(&expanded, self.token(name));
        }
        for item in &simple.after {
            match item {
                Item::Token(token) => {
                    let expanded = super::line::expand_token(token, &self.vars);
                    words.push(&expanded, self.token(token));
                }
                Item::Redirect(redirect) => redirects.push(redirect),
                Item::Assign(assign) => {
                    self.children(item.node());
                    self.paths.assign(&assign.name);
                    if records_vars {
                        match &assign.value {
                            Some(token) if super::line::is_literal_token(token) => {
                                self.vars.insert(assign.name.clone(), token.value.clone());
                            }
                            _ => {
                                self.vars.remove(&assign.name);
                            }
                        }
                    }
                    words.push(&assign.text, None);
                }
            }
        }
        let input = self.input(redirects.iter().copied(), input);
        let prints = self.program(&words, input);
        self.output(redirects, prints)
    }

    fn program(&mut self, words: &Words, mut input: Input) -> Option<Id> {
        let at = start(&words.values);
        let (before, rest) = words.values.split_at(at);
        // It hands its input over as arguments.
        if before.iter().any(|word| name(word) == "xargs") {
            input = Input::default();
        }
        let mut prints = None;
        let lines = nested::in_words(&words.values);
        for line in &lines {
            let next = self.nested(line, input);
            prints = self.join(prints, next);
        }
        let Some((program, args)) = rest.split_first() else {
            if super::line::runs_a_shell(before) {
                self.run(input.download);
                if let Some(text) = input.text {
                    let next = self.nested(text, Input::default());
                    prints = self.join(prints, next);
                }
            }
            return prints;
        };
        let first = at + 1;
        if program.contains('/') {
            let file = self.file(words, at);
            self.run(file);
        }
        let program = name(program);
        let program = program.strip_suffix(".exe").unwrap_or(program);
        let operands = || args.iter().filter(|word| !word.starts_with('-'));
        let reads = match program {
            "tee" => true,
            "cat" => operands().next().is_none() || args.iter().any(is_stdin),
            "echo" | "printf" | "read" | "true" | "false" | ":" => false,
            // Most programs pass on something of what they read.
            _ => !input.is_shared && lines.is_empty(),
        };
        prints = self.join(input.download.filter(|_| reads), prints);
        let language = language(program);
        let code = match program {
            "cd" | "pushd" | "popd" => {
                self.dir = self.change_dir(program, args);
                Code::None
            }
            "source" | "." if !args.is_empty() => Code::File(0),
            "tee" => {
                let appends = args.iter().any(|word| word == "-a" || word == "--append");
                for file in operands() {
                    self.save(self.dir, file, prints, appends);
                }
                Code::None
            }
            "cp" | "mv" => {
                // Over a file, which no longer holds the download.
                if let [_, to] = operands().collect::<Vec<_>>()[..] {
                    self.save(self.dir, to, None, false);
                }
                Code::None
            }
            "cat" => {
                for at in 0..args.len() {
                    let file = self.file(words, first + at);
                    prints = self.join(prints, file);
                }
                Code::None
            }
            _ => language.as_ref().map_or(Code::None, |of| of.code(args)),
        };
        match code {
            Code::File(at) if !is_stdin(&args[at]) => {
                let file = self.file(words, first + at);
                self.run(file);
                if SHELLS.contains(&program) && args[at].contains(['$', '`']) {
                    self.run(input.download);
                    if let Some(text) = input.text {
                        let next = self.nested(text, Input::default());
                        prints = self.join(prints, next);
                    }
                }
                if (matches!(program, "source" | ".") || SHELLS.contains(&program))
                    && let Some(text) = words.substitutions[first + at]
                        .as_ref()
                        .filter(|one| one.is_file)
                        .and_then(|one| one.printed_text.as_deref())
                {
                    let next = self.nested(text, Input::default());
                    prints = self.join(prints, next);
                }
            }
            Code::Stdin | Code::File(_) => {
                self.run(input.download);
                if let Some(text) = input.text.filter(|_| SHELLS.contains(&program)) {
                    let next = self.nested(text, Input::default());
                    prints = self.join(prints, next);
                }
            }
            Code::Inline(Some(at)) => {
                let code = words.substitutions[first + at]
                    .as_ref()
                    .filter(|one| !one.is_file);
                self.run(code.and_then(|one| one.prints));
            }
            Code::Inline(None) | Code::None => {}
        }
        let forgets = match program {
            "source" | "." | "eval" | "let" => true,
            "printf" => args.first().is_some_and(|word| word == "-v"),
            _ => READERS.contains(&program),
        };
        if forgets {
            self.vars.clear();
        }
        self.paths.forget(forgets);

        let Some(download) = Download::new(program, args) else {
            return prints;
        };
        let hosts = scan::hosts(&args.join(" "));
        let id = match hosts.is_empty() {
            true => Some(UNNAMED),
            false => self.stream(Stream { hosts, from: None }),
        };
        let dir = self.paths.find(self.dir, download.dir);
        for file in &download.files {
            self.save(dir, file, id, false);
        }
        self.join(prints, id).filter(|_| download.prints)
    }

    fn change_dir(&mut self, program: &str, args: &[String]) -> PathId {
        let mut to = args.iter().map(String::as_str);
        let to = to.find(|word| *word == "-" || !word.starts_with('-'));
        match (program, to) {
            ("popd", _) | (_, Some("-")) | ("pushd", None) => self.paths.unknown(),
            (_, to) => self.paths.find(self.dir, to.unwrap_or("~")),
        }
    }

    /// What the command reads, after its redirects. Walks their words.
    fn input<'t>(
        &mut self,
        redirects: impl IntoIterator<Item = &'t Redirect>,
        mut input: Input<'t>,
    ) -> Input<'t> {
        for redirect in redirects {
            self.pieces(&redirect.inside);
            let target = redirect.target.as_ref();
            let word = target.and_then(|target| self.token(target));
            let value = target.map(|target| &*target.value);
            input = match (&redirect.flow, value) {
                (Flow::Input, Some(value)) => Input {
                    download: self.contents(word.as_ref(), value),
                    ..Input::default()
                },
                (Flow::Text, text) => Input {
                    download: word.as_ref().and_then(|one| one.prints),
                    text,
                    is_shared: false,
                },
                (Flow::Body(body), _) => Input {
                    text: Some(body),
                    ..Input::default()
                },
                _ => input,
            };
        }
        input
    }

    /// What is left to print once the redirects took theirs.
    fn output<'t>(
        &mut self,
        redirects: impl IntoIterator<Item = &'t Redirect>,
        prints: Option<Id>,
    ) -> Option<Id> {
        let mut left = prints;
        for redirect in redirects {
            if let (Flow::Output { appends }, Some(file)) = (&redirect.flow, &redirect.target) {
                self.save(self.dir, &file.value, prints, *appends);
                left = None;
            }
        }
        left
    }

    fn token(&mut self, token: &Token) -> Option<Substitution> {
        self.pieces(&token.pieces)
    }

    /// Walks the code in `pieces`. Returns the substitution they are, if they are
    /// nothing else: code with a download somewhere in it mostly reads it as data.
    fn pieces(&mut self, pieces: &[Piece]) -> Option<Substitution> {
        let is_blank = |piece: &Piece| matches!(piece, Piece::Literal { value, .. } if text::trim(value).is_empty());
        let mut only = None;
        let mut count = 0;
        for piece in pieces.iter().filter(|piece| !is_blank(piece)) {
            count += 1;
            only = match piece {
                Piece::Double(inside) => self.pieces(inside),
                Piece::Commands { text, script } => {
                    let is_file = text.starts_with('<');
                    let prints = self.scoped(|walk| walk.script(script, Input::default()));
                    let printed_text = is_file.then(|| printed_literal(script)).flatten();
                    Some(Substitution {
                        is_file,
                        prints: prints.filter(|_| !text.starts_with('>')),
                        printed_text,
                    })
                }
                _ => {
                    if let Piece::Arithmetic { text, .. } = piece {
                        self.paths.forget(assigns(text));
                    }
                    self.children(Node::Piece(piece));
                    None
                }
            };
        }
        only.filter(|_| count == 1)
    }

    /// Walks the code under a node that runs none itself.
    fn children(&mut self, node: Node) {
        node.children(&mut |child| match child {
            Node::Token(token) => drop(self.token(token)),
            Node::Piece(piece) => drop(self.pieces(std::slice::from_ref(piece))),
            Node::Script(script) => {
                self.scoped(|walk| walk.script(script, Input::default()));
            }
            _ => self.children(child),
        });
    }

    fn stream(&mut self, stream: Stream) -> Option<Id> {
        self.streams.push(stream);
        Some(self.streams.len() - 1)
    }

    fn join(&mut self, a: Option<Id>, b: Option<Id>) -> Option<Id> {
        match (a, b) {
            (Some(a), Some(b)) if a != b => self.stream(Stream {
                hosts: Vec::new(),
                from: Some([a, b]),
            }),
            _ => a.or(b),
        }
    }

    fn run(&mut self, download: Option<Id>) {
        let Some(id) = download else { return };
        let hosts = self.found.run.get_or_insert_default();
        let mut left = vec![id];
        while let Some(id) = left.pop() {
            let stream = std::mem::take(&mut self.streams[id]);
            hosts.extend(stream.hosts);
            left.extend(stream.from.into_iter().flatten().rev());
        }
    }

    /// Notes that `file` now holds `download`, or that it holds none.
    fn save(&mut self, dir: PathId, file: &str, download: Option<Id>, appends: bool) {
        // `/dev/null` keeps nothing.
        if file.starts_with("/dev/") {
            return;
        }
        let file = self.paths.find(dir, file);
        let old = self.files.get(&file).copied();
        let old = old.filter(|_| appends || self.may_not_run);
        match self.join(old, download) {
            Some(id) => self.files.insert(file, id),
            None => self.files.remove(&file),
        };
    }

    /// The download in the file that a word names.
    fn file(&mut self, words: &Words, at: usize) -> Option<Id> {
        self.contents(words.substitutions[at].as_ref(), &words.values[at])
    }

    fn contents(&mut self, word: Option<&Substitution>, value: &str) -> Option<Id> {
        if let Some(one) = word.filter(|one| one.is_file) {
            return one.prints;
        }
        let file = self.paths.find(self.dir, value);
        self.files.get(&file).copied()
    }
}

impl Words {
    fn push(&mut self, value: &str, substitution: Option<Substitution>) {
        self.values.push(value.to_owned());
        self.substitutions.push(substitution);
    }
}

/// Arithmetic that can change a variable.
fn assigns(code: &str) -> bool {
    ["=", "++", "--"].iter().any(|sign| code.contains(sign))
}

type PathId = usize;

const ROOT: PathId = 0;
/// Where a path starts that opens with `~` or a variable.
const ELSEWHERE: PathId = 1;
/// Where the command started.
const START: PathId = 2;

/// Paths as a tree, so that a file in a long folder costs only its own name.
struct Paths {
    names: HashMap<(PathId, String), PathId>,
    /// What `..` leads to, where that is known.
    parents: Vec<Option<PathId>>,
    /// How often each variable was assigned. A name with a variable in it is
    /// another file after that.
    assigned: HashMap<String, usize>,
    /// How often any of them may have changed in a way that is not followed.
    changes: usize,
}

impl Paths {
    fn new() -> Self {
        Self {
            names: HashMap::new(),
            parents: vec![Some(ROOT), None, None],
            assigned: HashMap::new(),
            changes: 0,
        }
    }

    fn assign(&mut self, name: &str) {
        *self.assigned.entry(name.to_owned()).or_default() += 1;
    }

    /// Any variable may have changed, if `may_change`.
    fn forget(&mut self, may_change: bool) {
        self.changes += usize::from(may_change);
    }

    /// A file or folder the text does not name.
    fn unknown(&mut self) -> PathId {
        self.parents.push(None);
        self.parents.len() - 1
    }

    fn find(&mut self, dir: PathId, path: &str) -> PathId {
        let here = ["$PWD", "${PWD}", "$(pwd)"].iter().find_map(|pwd| {
            let rest = path.strip_prefix(pwd)?;
            (rest.is_empty() || rest.starts_with('/')).then_some(rest)
        });
        let mut at = match path.chars().next() {
            _ if here.is_some() => dir,
            Some('/') => ROOT,
            Some('~' | '$' | '`') => ELSEWHERE,
            _ => dir,
        };
        for part in here.unwrap_or(path).split('/') {
            at = match (part, self.parents[at]) {
                ("" | ".", _) => at,
                ("..", Some(parent)) => parent,
                _ => self.child(at, part),
            };
        }
        at
    }

    fn child(&mut self, dir: PathId, name: &str) -> PathId {
        static VARIABLE: LazyLock<Regex> =
            LazyLock::new(|| pattern(r"\$(?:([A-Za-z_]\w*)|\{([A-Za-z_]\w*)\}|\$)"));
        // A shell's word holds no NUL.
        let value = VARIABLE.replace_all(name, |found: &Captures| {
            let name = found.get(1).or(found.get(2));
            let name = name.map_or("", |name| name.as_str());
            let assigned = self.assigned.get(name).copied().unwrap_or(0);
            format!("\0{name}={}\0", assigned + self.changes)
        });
        // `$1`, `$(…)`, `${a%b}`, or what `xargs` fills in.
        if value.contains(['$', '`']) || value.contains("{}") {
            return self.unknown();
        }
        let fixed = dir != ELSEWHERE && name != ".." && !value.contains('\0');
        let new = self.parents.len();
        let at = *self.names.entry((dir, value.into_owned())).or_insert(new);
        if at == new {
            self.parents.push(fixed.then_some(dir));
        }
        at
    }
}

/// Where an interpreter takes its code from.
///
/// A number is the place of a word among the arguments.
#[derive(Clone, Copy)]
enum Code {
    Stdin,
    File(usize),
    /// `None` when it is part of a word, or missing.
    Inline(Option<usize>),
    /// It runs none, as with `--version`.
    None,
}

/// The options of an interpreter that say where its code is.
#[derive(Default)]
struct Language {
    /// Their value is the code, or names a module to run in place of a file.
    code: &'static str,
    /// They take a value, glued or as the next word.
    valued: &'static str,
    /// The rest of the word belongs to them.
    glued: &'static str,
    long_code: &'static [&'static str],
    long_valued: &'static [&'static str],
    /// With one of these it runs nothing: it checks the syntax, or prints a version.
    inert: &'static str,
    /// With one of these it runs a file, but not its input.
    only_file: &'static str,
    is_shell: bool,
    /// What follows `--` is for the program, and never names its file.
    only_args_after_dashes: bool,
}

/// The text of a here-document that `command` reads, as in `cat <<EOF`. Most
/// programs pass on something of it.
fn heredoc(command: &Command) -> Option<&str> {
    let redirects: Vec<&Redirect> = match command {
        Command::Redirected(_, redirects) => redirects.iter().collect(),
        Command::Simple(simple) => {
            let items = simple.before.iter().chain(&simple.after);
            let redirects = items.filter_map(|item| match item {
                Item::Redirect(redirect) => Some(redirect),
                _ => None,
            });
            redirects.collect()
        }
        _ => return None,
    };
    redirects.iter().find_map(|redirect| match &redirect.flow {
        Flow::Body(body) => Some(&**body),
        _ => None,
    })
}

fn is_stdin(word: &String) -> bool {
    matches!(&**word, "-" | "/dev/stdin" | "/dev/fd/0")
}

/// It runs its standard input as shell code.
pub(super) fn reads_code(program: &str, args: &[String]) -> bool {
    match program {
        // Its operand is a user.
        "su" => nested::in_words(&[&["su".to_owned()], args].concat()).is_empty(),
        "source" | "." => args.first().is_some_and(is_stdin),
        _ if !SHELLS.contains(&program) => false,
        _ => language(program).is_some_and(|shell| match shell.code(args) {
            Code::Stdin => true,
            Code::File(at) => is_stdin(&args[at]),
            _ => false,
        }),
    }
}

fn language(program: &str) -> Option<Language> {
    if SHELLS.contains(&program) {
        return Some(Language {
            code: "c",
            valued: "oO",
            long_valued: &["--rcfile", "--init-file"],
            inert: "n",
            is_shell: true,
            ..Language::default()
        });
    }
    // `python3.12`
    let version = |c: char| c.is_ascii_digit() || c == '.';
    Some(match program.trim_end_matches(version) {
        "python" | "pypy" => Language {
            code: "cm",
            valued: "WX",
            inert: "hV",
            ..Language::default()
        },
        "node" | "nodejs" => Language {
            code: "ep",
            valued: "rC",
            inert: "chv",
            long_code: &["--eval", "--print"],
            long_valued: &[
                "--require",
                "--import",
                "--loader",
                "--conditions",
                "--env-file",
            ],
            ..Language::default()
        },
        "ruby" => Language {
            code: "e",
            valued: "rIC",
            glued: "EFKTWxi",
            inert: "ch",
            only_file: "v",
            ..Language::default()
        },
        "perl" => Language {
            code: "eE",
            valued: "I",
            glued: "MmCDFdxi",
            // Not `c`: it runs `BEGIN` blocks.
            inert: "hvV",
            ..Language::default()
        },
        "php" => Language {
            code: "rBRE",
            valued: "dcz",
            inert: "hilv",
            only_args_after_dashes: true,
            ..Language::default()
        },
        _ => return None,
    })
}

impl Language {
    fn code(&self, args: &[String]) -> Code {
        let mut without_file = Code::Stdin;
        let signs: &[char] = if self.is_shell { &['-', '+'] } else { &['-'] };
        // `+n` takes a shell's `-n` back.
        let is_undone = self.is_shell && args.iter().any(|word| word.starts_with('+'));
        let mut words = args.iter().map(String::as_str).enumerate().peekable();
        while let Some((at, word)) = words.next() {
            // A shell reads a lone `-` as `--`.
            if word == "--" || (self.is_shell && word == "-") {
                let file = words.next().filter(|_| !self.only_args_after_dashes);
                return file.map_or(without_file, |(at, _)| Code::File(at));
            }
            match word {
                "--version" | "--help" | "--check" | "--syntax-check" => return Code::None,
                // Node.js runs the files it names or finds.
                "--test" => without_file = Code::None,
                _ => {}
            }
            if self.long_code.contains(&word) {
                return Code::Inline(words.next().map(|(at, _)| at));
            }
            let flag = word.split_once('=').map(|(flag, _)| flag);
            if flag.is_some_and(|flag| self.long_code.contains(&flag)) {
                return Code::Inline(None);
            }
            if self.long_valued.contains(&word) {
                words.next();
                continue;
            }
            if word.starts_with("--") {
                continue;
            }
            let Some(letters) = word.strip_prefix(signs).filter(|rest| !rest.is_empty()) else {
                return Code::File(at);
            };
            for (at, letter) in letters.char_indices() {
                let rest = &letters[at + letter.len_utf8()..];
                if self.inert.contains(letter) && !is_undone {
                    return Code::None;
                }
                if self.only_file.contains(letter) {
                    without_file = Code::None;
                }
                if self.is_shell && letter == 's' {
                    return Code::Stdin;
                }
                if self.code.contains(letter) {
                    // `sh -ce` goes on with options.
                    let is_glued = !rest.is_empty() && !self.is_shell;
                    let next = words.next().filter(|_| !is_glued);
                    return Code::Inline(next.map(|(at, _)| at));
                }
                if self.valued.contains(letter) {
                    let next = words.next_if(|_| rest.is_empty());
                    if next.is_some_and(|(_, value)| value == "noexec") && !is_undone {
                        return Code::None;
                    }
                    break;
                }
                if self.glued.contains(letter) {
                    break;
                }
            }
        }
        without_file
    }
}

/// What `curl` or the like does with what it downloads.
struct Download<'a> {
    prints: bool,
    /// Where it saves them. Empty for the current folder.
    dir: &'a str,
    files: Vec<&'a str>,
}

impl<'a> Download<'a> {
    fn new(program: &str, args: &'a [String]) -> Option<Self> {
        let is_wget = program == "wget";
        // The option that names the file, and the others that take a value.
        let (output, valued) = match program {
            "curl" => ('o', "AbCcdDeEFHKmPQrtTuUwxXyYz"),
            "wget" => ('O', "oaeitTwQPUlABDIXR"),
            "http" | "https" => ('o', "apAs"),
            _ => return None,
        };
        let mut named: Vec<&str> = Vec::new();
        let mut urls: Vec<&str> = Vec::new();
        let mut dir = "";
        let mut by_url = is_wget;
        let mut args = args.iter().map(String::as_str);
        while let Some(word) = args.next() {
            if let Some(long) = word.strip_prefix("--") {
                let (flag, value) = match long.split_once('=') {
                    Some((flag, value)) => (flag, Some(value)),
                    None => (long, None),
                };
                match flag {
                    "output" | "output-document" => named.extend(value.or_else(|| args.next())),
                    "output-dir" | "directory-prefix" => {
                        dir = value.or_else(|| args.next()).unwrap_or_default();
                    }
                    "remote-name" | "remote-name-all" => by_url = true,
                    // It only asks whether the file is there.
                    "spider" if is_wget => return None,
                    _ => {}
                }
                continue;
            }
            let Some(letters) = word.strip_prefix('-') else {
                urls.push(word);
                continue;
            };
            let mut letters = letters.char_indices();
            while let Some((at, letter)) = letters.next() {
                if is_wget && letter == 'n' {
                    // `-nc` and the like are one option.
                    letters.next();
                } else if letter == output || valued.contains(letter) {
                    let rest = &word[1 + at + letter.len_utf8()..];
                    let value = Some(rest).filter(|rest| !rest.is_empty());
                    let value = value.or_else(|| args.next()).unwrap_or_default();
                    if letter == output {
                        named.push(value);
                    } else if is_wget && letter == 'P' {
                        dir = value;
                    }
                    break;
                } else if letter == 'O' {
                    by_url = true;
                }
            }
        }
        // `wget -O` takes the place of the name in the URL.
        let by_url = by_url && !(is_wget && !named.is_empty());
        let total = named.len();
        named.retain(|file| !matches!(*file, "-" | "/dev/stdout"));
        let prints = total > named.len() || (total == 0 && !by_url);
        let mut files = named;
        if by_url {
            files.extend(urls.into_iter().map(|url| name_in(url, is_wget)));
        }
        Some(Self { prints, dir, files })
    }
}

/// The name a download of `url` gets. `wget` keeps the query in it.
fn name_in(url: &str, is_wget: bool) -> &str {
    let ends = |c: char| c == '#' || (c == '?' && !is_wget);
    let path = url.split(ends).next().unwrap_or_default();
    let path = path.split_once("://").map_or(path, |(_, rest)| rest);
    match path.rsplit_once('/') {
        Some((_, name)) if !name.is_empty() => name,
        _ => "index.html",
    }
}

/// Collects literal text printed by `echo` or `printf` inside a `<(…)` script.
fn printed_literal(script: &Script) -> Option<String> {
    fn collect(command: &Command, out: &mut Vec<String>) {
        match command {
            Command::Simple(simple) => {
                let mut words = Vec::new();
                if let Some(name) = &simple.name {
                    words.push(name.value.clone());
                }
                for item in &simple.after {
                    if let Item::Token(token) = item {
                        words.push(token.value.clone());
                    }
                }
                let at = start(&words);
                if let Some((program, args)) = words[at..].split_first() {
                    match name(program) {
                        "echo" => out.push(nested::echo(args)),
                        "printf" => out.push(nested::printf(args, 0)),
                        _ => {}
                    }
                }
            }
            Command::Group(body) | Command::Subshell(body) => {
                for stmt in &body.0 {
                    collect(&stmt.command, out);
                }
            }
            Command::Pipeline(stages) => {
                if let Some(last) = stages.last() {
                    collect(last, out);
                }
            }
            Command::Redirected(inner, _) => collect(inner, out),
            Command::Chain(parts) => {
                for (_, part) in parts {
                    collect(part, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for stmt in &script.0 {
        collect(&stmt.command, &mut out);
    }
    (!out.is_empty()).then(|| out.join("\n"))
}
#[cfg(test)]
mod tests;
