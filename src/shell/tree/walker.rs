//! Walks the tree of one command line to the files it writes and deletes,
//! following its variables and its current directory as far as they are known.

use super::changes::{Changes, assigned_by, changed_in};
use super::line::place;
use super::lower::{
    self, Assign, Assigns, Command, Item, Node, Piece, Reads, Redirect, Script, Simple, Token,
};
use super::zsh::{ZSH_WORDS, zsh_differences};
use super::{
    Budget, CHANGES_DIR, CWD, DECLARERS, FOREIGN_SHELLS, Folder, Found, MAX_DEPTH, MAX_VALUES,
    MAX_WORDS, Reading, SHELLS, any_piece, command_name, distinct, is_absolute, runs_string,
    tokens, unknown, unread, unwrapped,
};
use crate::shell::words::{delete_targets, pattern, strip_quotes, write_targets};
use crate::shell::{Dirs, Part, SeenBy, Target, Word};
use crate::text;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;

/// What a variable can hold. None when nothing is known. A value can be partly
/// known, so a `..` the command spells out still reaches the target.
type Value = Option<Rc<[Word]>>;

pub(super) struct Walker<'a> {
    pub(super) out: Reading,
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
    /// It is reading a function's body, where a nested body is read only once.
    in_body: bool,
    /// What their bodies change, since a call can run any of them. None: one of
    /// them can change any name.
    changed_by_calls: Option<Vec<String>>,
    /// The words each word with a variable expands to, by its place. Some only in
    /// the walk [`line`](super::line) asks for, and None inside a function body, whose words
    /// expand at the call with values this walk does not have.
    pub(super) expansions: Option<HashMap<Range<usize>, Vec<String>>>,
    /// The folder each command runs in, by where the command starts. Also only for
    /// [`line`](super::line).
    pub(super) folders: Option<HashMap<usize, Folder>>,
    /// Where the line is now if each `cd` so far worked. [`CWD`] also keeps the folders
    /// it is in if one failed, which is right for a write and too many for a send.
    pub(super) folder: Folder,
    cwd: &'a str,
    budget: &'a mut Budget,
    depth: usize,
}

/// Where the walk's findings end at one moment, so that what came after can be told apart.
#[derive(Clone, Copy)]
struct Marks {
    writes: usize,
    deletes: usize,
    unread: usize,
}

impl<'a> Walker<'a> {
    pub(super) fn new(cwd: &'a str, budget: &'a mut Budget, depth: usize) -> Self {
        Self {
            out: Reading::default(),
            vars: HashMap::new(),
            log: Vec::new(),
            tainted: false,
            moved: None,
            references: false,
            functions: HashSet::new(),
            in_body: false,
            changed_by_calls: Some(Vec::new()),
            expansions: None,
            folders: None,
            folder: None,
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

    pub(super) fn script(&mut self, script: &Script, definite: bool) {
        for statement in &script.0 {
            self.command(&statement.command, definite && !statement.background);
        }
    }

    fn command(&mut self, command: &Command, definite: bool) {
        if self.depth == 0
            && let Some(folders) = &mut self.folders
            && let Some(at) = place(Node::Command(command))
        {
            folders.insert(at.start, self.folder.clone());
        }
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
            // What a function body changes is unknown from the definition on and
            // again at each call.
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
                // Its commands are read twice: from here, where it is most often
                // called, so its own `cd` holds, and then with what a call changes.
                // A nested body is read once, or each level would double the work.
                let outer = self.expansions.take();
                let twice = !std::mem::replace(&mut self.in_body, true);
                let first = self.marks();
                if twice {
                    self.scoped(|walker| walker.children(Node::Command(command)));
                }
                let second = self.marks();
                self.may_run(changed);
                self.children(Node::Command(command));
                if twice {
                    self.fold(first, second);
                    self.in_body = false;
                }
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
                    // `$PWD` is widened with every other name after the chain.
                    let either = self.widen(&start, &here);
                    self.set(CWD, either);
                } else if let Some(to) = moved.take() {
                    self.move_to(to);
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
        let folder = self.folder.clone();
        walk(self);
        self.folder = folder;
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
        let dir_words = program.dir_words;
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
            // The wrapper runs nothing when it cannot move, so the move is certain.
            // `$PWD` was expanded before it, so it stays.
            for (word, value_from) in &dir_words {
                let to = walker.wrapper_dir(word, *value_from);
                walker.set(CWD, to);
            }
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
            // The operand can read `$PWD`, so it is read before the move changes it.
            if self.folders.is_some() {
                let from = self.folder.take();
                let from = from.map(|from| Rc::from([Word(vec![Part::Literal((*from).into())])]));
                // A `source` can change `HOME`, but hardly ever does.
                let tainted = std::mem::take(&mut self.tainted);
                let to = self.change_dir(head, args, from.clone());
                self.tainted = tainted;
                self.folder = match to.as_deref() {
                    Some([to]) if to.is_known() => Some(to.render().into()),
                    _ => None,
                };
            }
            let here = self.lookup(CWD);
            let to = self.change_dir(head, args, here.clone());
            let either = self.widen(&here, &to);
            self.move_to(either);
            self.forget(["OLDPWD".to_owned()]);
            self.moved = definite.then_some(to);
        }
    }

    /// Where a `cd` goes from `from` if it succeeds. None is a move it does not model:
    /// `cd -`, `popd`, two operands. `cd name` never looks in `CDPATH`.
    fn change_dir(&mut self, head: &str, args: &[&Item], from: Value) -> Value {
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
        self.dir_from(operand, from)
    }

    /// Where `env -C` or `sudo -D` goes: the word from its byte `value_from` on.
    /// A value glued to its option is followed only when it is plain text.
    fn wrapper_dir(&mut self, word: &Token, value_from: usize) -> Value {
        let from = self.lookup(CWD);
        if value_from == 0 {
            return self.dir_from(word, from);
        }
        let [Piece::Literal { value, .. }] = word.pieces.as_slice() else {
            return None;
        };
        let value = lower::plain(value.get(value_from..)?, None);
        self.dir_from(&value, from)
    }

    /// The directory `operand` names, read from `from`.
    fn dir_from(&mut self, operand: &Token, from: Value) -> Value {
        let from = from?;
        let mut to = Vec::new();
        for mut dir in self.resolve(operand, true) {
            // Bash's `cd E:x` goes to `x` under the root of `E:`.
            if cfg!(windows)
                && let Some(Part::Literal(text)) = dir.0.first_mut()
                && let [letter, b':', rest @ ..] = text.as_bytes()
                && letter.is_ascii_alphabetic()
                && !matches!(rest, [b'/' | b'\\', ..])
            {
                text.insert(2, '/');
            }
            let relative = matches!(dir.0.first(), Some(Part::Literal(text)) if !is_absolute(text));
            if !relative {
                to.push(dir);
                continue;
            }
            for base in from.iter() {
                // `//e` is a host on Windows, so the root takes no second slash.
                let slash = (!base.render().ends_with('/')).then(|| Part::Literal("/".to_owned()));
                let parts = base.0.iter().cloned().chain(slash);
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
        walker.move_to(cwd);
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

    /// Where the writes, deletes and unread parts found so far end.
    fn marks(&self) -> Marks {
        let out = &self.out;
        Marks {
            writes: out.writes.len(),
            deletes: out.deletes.len(),
            unread: out.unread.len(),
        }
    }

    /// Folds what the first read of a function body found into what the second
    /// found for the same words, so each word is one target with the values and
    /// directories of both. When the two reads found other words, both are kept.
    fn fold(&mut self, first: Marks, second: Marks) {
        for (found, start, end) in [
            (&mut self.out.writes, first.writes, second.writes),
            (&mut self.out.deletes, first.deletes, second.deletes),
        ] {
            let (early, late) = found[start..].split_at_mut(end - start);
            let same = |(a, b): (&Found, &Found)| a.at == b.at;
            if early.len() != late.len() || !early.iter().zip(late.iter()).all(same) {
                continue;
            }
            for (early, late) in early.iter().zip(late.iter_mut()) {
                let (from, into) = (&early.target, &mut late.target);
                into.can_be = distinct([&into.can_be[..], &from.can_be].concat());
                let known = [&into.dirs.known[..], &from.dirs.known].concat();
                into.dirs.known = distinct(known);
                into.dirs.visited |= from.dirs.visited;
            }
            found.drain(start..end);
        }
        let unread = self.out.unread.split_off(first.unread);
        let (early, late) = unread.split_at(second.unread - first.unread);
        let new = early.iter().filter(|it| !late.contains(it)).chain(late);
        self.out.unread.extend(new.cloned());
    }

    /// Sets the directory, and `$PWD`, which a `cd` keeps equal to it.
    fn move_to(&mut self, dir: Value) {
        self.set("PWD", dir.clone());
        self.set(CWD, dir);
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
        // A reader of these words takes `$PWD` as the folder the command runs in.
        let reads_pwd = |piece: &Piece| piece.reads().is_some_and(|reads| reads.name() == "PWD");
        if any_piece(&word.pieces, &reads_pwd) {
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
