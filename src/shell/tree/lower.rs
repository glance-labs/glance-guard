//! Turns the parser's tree into the few node types the walker reads.
//!
//! The only file that names a `shuck_parser` or `shuck_ast` type. The parser is
//! trusted for structure: which commands there are, and where words, quotes and
//! substitutions begin and end. What an unquoted stretch holds is read from the
//! source, because the parser has no part for a glob and keeps braces beside the
//! word. Code the parser drops without an error is reported, never skipped.

mod mask;
mod scan;

use super::is_identifier;
use crate::shell::Unread;
use mask::{ends_word, mask};
use scan::{Scan, ansi_c, unescape};
use shuck_ast::{self as ast, Command as Ast, CompoundCommand, WordPart};
use shuck_parser::parser::{ParseStatus, Parser};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::panic;
use std::rc::Rc;

/// A command line that parsed.
pub(super) struct Syntax {
    pub(super) script: Script,
    /// Some code in it could not be read, though the line parses as a whole.
    pub(super) hides_code: bool,
}

#[derive(Default)]
pub(super) struct Script(pub(super) Vec<Statement>);

pub(super) struct Statement {
    pub(super) command: Command,
    pub(super) background: bool,
}

pub(super) enum Command {
    Simple(Simple),
    /// Joined by `&&` and `||`. True: it runs only if the one before succeeded.
    Chain(Vec<(bool, Command)>),
    /// Also one command behind `!` or `time`.
    Pipeline(Vec<Command>),
    Group(Script),
    Subshell(Script),
    Redirected(Box<Command>, Vec<Redirect>),
    For {
        name: String,
        words: Option<Vec<Token>>,
        body: Script,
        /// The variable's name as a word.
        token: Token,
    },
    /// A body that runs when it is called, any number of times.
    Function {
        names: Vec<Token>,
        body: Script,
    },
    /// A body that does not run once in order here: `while`, `select`,
    /// `for ((…))`, or a `coproc` beside the line. `binds` is the variable it
    /// sets itself.
    Repeats {
        binds: Option<String>,
        inside: Vec<Inside>,
    },
    /// `((…))`.
    Arithmetic {
        /// The variables its `=`, `++` and `--` can assign.
        names: Vec<String>,
        inside: Vec<Piece>,
    },
    /// Parts that may or may not run: `if`, `case`, `[[ … ]]`.
    Branches(Vec<Inside>),
}

pub(super) enum Inside {
    Script(Script),
    Token(Token),
    Pieces(Vec<Piece>),
}

#[derive(Default)]
pub(super) struct Simple {
    pub(super) name: Option<Token>,
    pub(super) before: Vec<Item>,
    pub(super) after: Vec<Item>,
    /// How the parser read the operands of `declare` and its like. None when it
    /// read the command as a plain one, as in `command declare x=b`.
    pub(super) declarer: Option<Declarer>,
}

/// What a declaration builtin does to the names it is given.
#[derive(Default)]
pub(super) struct Declarer {
    /// It has a `-` option, so the value it assigns may not be the one written:
    /// `declare -i x=1+1` assigns 2. A `+` option only takes an attribute away.
    pub(super) flagged: bool,
    /// It takes a name that only its run gives, as in `declare $y=b`, or it
    /// declares a name reference, through which an assignment reaches another
    /// variable.
    pub(super) dynamic: bool,
}

/// The variable an expansion reads, as the parser names it. A name that is not
/// a plain identifier, such as `$1` or `$@`, is none.
pub(super) enum Reads {
    /// `$x` and `${x}`: its whole value, which can stand in the word's place.
    Whole(String),
    /// `${x#a}`, `${x[0]}`, `${!x}`: something the shell makes of its value.
    Part(String),
}

impl Reads {
    pub(super) fn name(&self) -> &str {
        match self {
            Reads::Whole(name) | Reads::Part(name) => name,
        }
    }

    fn whole(name: &str) -> Option<Self> {
        is_identifier(name).then(|| Reads::Whole(name.to_owned()))
    }

    fn part(name: &str) -> Option<Self> {
        is_identifier(name).then(|| Reads::Part(name.to_owned()))
    }
}

/// The variable a parameter expansion assigns.
pub(super) enum Assigns {
    /// `${x:=…}`: the one it names.
    Name(String),
    /// `${!p:=…}`: the one that `$p` names, which only its run gives.
    Indirect,
}

pub(super) enum Item {
    Token(Token),
    Assign(Assign),
    Redirect(Redirect),
}

pub(super) struct Assign {
    pub(super) name: String,
    /// `name=value` as written.
    pub(super) text: String,
    /// None for an array, an element or `+=`, whose result is not followed.
    pub(super) value: Option<Token>,
    /// The words it holds when `value` is None.
    pub(super) inside: Vec<Token>,
}

pub(super) struct Redirect {
    /// It can write its target. `>&2` and `>&-` only move a descriptor.
    pub(super) writes: bool,
    pub(super) target: Option<Token>,
    /// The variable `{name}>…` sets to the descriptor it opens.
    pub(super) fd_var: Option<String>,
    /// What a here-document expands.
    pub(super) inside: Vec<Piece>,
    pub(super) flow: Flow,
    /// Its bytes in the command, or those of the body of a here-document.
    pub(super) at: Option<Range<usize>>,
}

/// What a redirect does with the standard input or output.
pub(super) enum Flow {
    Output {
        appends: bool,
    },
    Input,
    /// `<<<`: the target is the input itself.
    Text,
    /// The body of a here-document, as written.
    Body(String),
    /// It concerns another descriptor.
    Other,
}

/// A word as the command line has it. The walker turns it into [`crate::shell::Word`]s.
#[derive(Default)]
pub(super) struct Token {
    /// As written, quotes kept.
    pub(super) text: String,
    /// Quotes removed, nothing expanded.
    pub(super) value: String,
    pub(super) pieces: Vec<Piece>,
    /// Its bytes in the command. None when it was read out of decoded text.
    pub(super) at: Option<Range<usize>>,
}

pub(super) enum Piece {
    Literal {
        text: String,
        value: String,
    },
    /// `'…'` or `$'…'`.
    Quoted(String),
    /// `"…"` or `$"…"`.
    Double(Vec<Piece>),
    /// `$x`, `$1`, `$@`: the text with its `$`.
    Variable {
        text: String,
        reads: Option<Reads>,
    },
    /// `${…}`.
    Parameter {
        text: String,
        inside: Vec<Token>,
        /// What it assigns, as `${x:=…}` and `${x=…}` do. None: nothing.
        assigns: Option<Assigns>,
        reads: Option<Reads>,
    },
    /// `$(…)`, a backtick pair, `<(…)` or `>(…)`.
    Commands {
        text: String,
        script: Script,
    },
    /// `$((…))` or `$[…]`, or a part of a `for ((…))`.
    Arithmetic {
        text: String,
        /// The variables its `=`, `++` and `--` can assign.
        names: Vec<String>,
        inside: Vec<Piece>,
    },
    /// A `$(…)` that is a whole operand of an arithmetic expression.
    Operand(Script),
    Brace {
        text: String,
        inside: Vec<Piece>,
    },
    Glob {
        text: String,
        inside: Vec<Piece>,
    },
    /// `*(…)`, `?(…)` and the like.
    ExtendedGlob {
        text: String,
        inside: Vec<Piece>,
    },
}

/// Any node, for a walk that does not care which.
#[derive(Clone, Copy)]
pub(super) enum Node<'t> {
    Script(&'t Script),
    Command(&'t Command),
    Assign(&'t Assign),
    Redirect(&'t Redirect),
    Token(&'t Token),
    Piece(&'t Piece),
}

impl<'t> Node<'t> {
    pub(super) fn children(self, visit: &mut dyn FnMut(Node<'t>)) {
        match self {
            Node::Script(script) => script
                .0
                .iter()
                .for_each(|s| visit(Node::Command(&s.command))),
            Node::Command(command) => command.children(visit),
            Node::Assign(assign) => {
                let words = assign.value.iter().chain(&assign.inside);
                words.for_each(|t| visit(Node::Token(t)));
            }
            Node::Redirect(redirect) => {
                redirect.target.iter().for_each(|t| visit(Node::Token(t)));
                redirect.inside.iter().for_each(|p| visit(Node::Piece(p)));
            }
            Node::Token(token) => token.pieces.iter().for_each(|p| visit(Node::Piece(p))),
            Node::Piece(piece) => piece.children(visit),
        }
    }
}

impl Command {
    fn children<'t>(&'t self, visit: &mut dyn FnMut(Node<'t>)) {
        match self {
            Command::Simple(simple) => {
                simple.before.iter().for_each(|item| visit(item.node()));
                simple.name.iter().for_each(|t| visit(Node::Token(t)));
                simple.after.iter().for_each(|item| visit(item.node()));
            }
            Command::Chain(chain) => chain.iter().for_each(|(_, c)| visit(Node::Command(c))),
            Command::Pipeline(stages) => stages.iter().for_each(|c| visit(Node::Command(c))),
            Command::Group(body) | Command::Subshell(body) => visit(Node::Script(body)),
            Command::Redirected(command, redirects) => {
                visit(Node::Command(command));
                redirects.iter().for_each(|r| visit(Node::Redirect(r)));
            }
            Command::For {
                token, words, body, ..
            } => {
                visit(Node::Token(token));
                words.iter().flatten().for_each(|t| visit(Node::Token(t)));
                visit(Node::Script(body));
            }
            Command::Function { names, body } => {
                names.iter().for_each(|t| visit(Node::Token(t)));
                visit(Node::Script(body));
            }
            Command::Repeats { inside, .. } | Command::Branches(inside) => {
                for part in inside {
                    match part {
                        Inside::Script(script) => visit(Node::Script(script)),
                        Inside::Token(token) => visit(Node::Token(token)),
                        Inside::Pieces(pieces) => pieces.iter().for_each(|p| visit(Node::Piece(p))),
                    }
                }
            }
            Command::Arithmetic { inside, .. } => inside.iter().for_each(|p| visit(Node::Piece(p))),
        }
    }
}

impl Item {
    pub(super) fn node(&self) -> Node<'_> {
        match self {
            Item::Token(token) => Node::Token(token),
            Item::Assign(assign) => Node::Assign(assign),
            Item::Redirect(redirect) => Node::Redirect(redirect),
        }
    }
}

impl Piece {
    /// The pieces it is made of, as far as they belong to the same word.
    pub(super) fn pieces(&self) -> &[Piece] {
        match self {
            Piece::Double(inside)
            | Piece::Brace { inside, .. }
            | Piece::Glob { inside, .. }
            | Piece::ExtendedGlob { inside, .. } => inside,
            _ => &[],
        }
    }

    /// The variable it reads, when the parser named one.
    pub(super) fn reads(&self) -> Option<&Reads> {
        match self {
            Piece::Variable { reads, .. } | Piece::Parameter { reads, .. } => reads.as_ref(),
            _ => None,
        }
    }

    fn children<'t>(&'t self, visit: &mut dyn FnMut(Node<'t>)) {
        match self {
            Piece::Parameter { inside, .. } => inside.iter().for_each(|t| visit(Node::Token(t))),
            Piece::Commands { script, .. } | Piece::Operand(script) => visit(Node::Script(script)),
            Piece::Arithmetic { inside, .. } => inside.iter().for_each(|p| visit(Node::Piece(p))),
            _ => self.pieces().iter().for_each(|p| visit(Node::Piece(p))),
        }
    }

    fn value(&self) -> String {
        match self {
            Piece::Literal { value, .. } | Piece::Quoted(value) => value.clone(),
            Piece::Double(inside) => inside.iter().map(Piece::value).collect(),
            Piece::Glob { text, inside } if text.starts_with('[') => {
                let inside: String = inside.iter().map(Piece::value).collect();
                format!("[{inside}]")
            }
            Piece::Variable { text, .. }
            | Piece::Parameter { text, .. }
            | Piece::Commands { text, .. }
            | Piece::Arithmetic { text, .. }
            | Piece::Brace { text, .. }
            | Piece::Glob { text, .. }
            | Piece::ExtendedGlob { text, .. } => text.clone(),
            Piece::Operand(_) => String::new(),
        }
    }
}

/// How much text [`parse`] keeps the trees of.
const MAX_KEPT: usize = 4 << 20;

/// Parses one command line, once for all who ask.
///
/// Needs a stack of 16 MB: the parser takes up to 1.5 MB of it.
pub(super) fn parse(source: &str) -> Rc<Result<Syntax, Unread>> {
    thread_local! {
        static PARSED: RefCell<HashMap<String, Rc<Result<Syntax, Unread>>>> = RefCell::default();
    }
    if let Some(parsed) = PARSED.with_borrow(|parsed| parsed.get(source).cloned()) {
        return parsed;
    }
    // The parser can panic, which would let the whole call through.
    let parsed = panic::catch_unwind(|| parse_anew(source)).unwrap_or_else(|_| Err(crashed()));
    let parsed = Rc::new(parsed);
    PARSED.with_borrow_mut(|all| {
        let kept: usize = all.keys().map(String::len).sum();
        if kept + source.len() > MAX_KEPT {
            all.clear();
        }
        all.insert(source.to_owned(), Rc::clone(&parsed));
    });
    parsed
}

fn parse_anew(source: &str) -> Result<Syntax, Unread> {
    let Some(parsed) = mask(source) else {
        return Err(too_large());
    };
    let result = Parser::new(&parsed).parse();
    if result.status != ParseStatus::Clean {
        let message = result.diagnostics.first().map(|d| d.message.as_str());
        return Err(refusal(source, message.unwrap_or("unknown error")));
    }
    let mut lowering = Lowering {
        source,
        parsed: &parsed,
        offset: Some(0),
        hides_code: false,
    };
    let script = lowering.list(&result.file.body);
    Ok(Syntax {
        script,
        hides_code: lowering.hides_code,
    })
}

/// A shell may still run it, so it asks even when no write shows.
pub(super) fn too_large() -> Unread {
    Unread {
        why: "the command is too large to parse safely".to_owned(),
        evaluates: true,
    }
}

/// Nothing is known about it, so it asks as well.
fn crashed() -> Unread {
    Unread {
        why: "the command crashes the shell parser".to_owned(),
        evaluates: true,
    }
}

/// Why a line did not parse, in the words the recorded reasons use.
fn refusal(source: &str, message: &str) -> Unread {
    let limits = [
        "nesting too deep",
        "chained operators",
        "fuel exhausted",
        "input too large",
    ];
    if limits.iter().any(|limit| message.contains(limit)) {
        return too_large();
    }
    let message = message.strip_prefix("syntax error: ").unwrap_or(message);
    let empty_condition = || {
        let mut words = source.split([' ', '\t', '\n', ';', '(', '`']);
        let mut last = "";
        words.any(|word| {
            let found = last == "if" && word == "then";
            last = if word.is_empty() { last } else { word };
            found
        })
    };
    let message = match message {
        "empty then clause" if empty_condition() => "expected command after 'if'",
        "empty then clause" => "expected command after 'then'",
        "expected command after &&" => "expected command after '&&'",
        "expected command after ||" => "expected command after '||'",
        "expected command after |" => "expected command after '|'",
        "unterminated backtick substitution" => "unterminated backtick",
        "unexpected end of input in process substitution" => "unterminated process substitution",
        other => other,
    };
    Unread {
        why: format!("the command does not parse as bash ({message})"),
        evaluates: false,
    }
}

struct Lowering<'a> {
    source: &'a str,
    /// What [`mask`] made of it.
    parsed: &'a str,
    /// Where `source` starts in the command, or None in decoded text.
    offset: Option<usize>,
    hides_code: bool,
}

/// Parts of a stretch of text that are already pieces, in order.
type Known = Vec<(Range<usize>, Piece)>;

fn places(known: &Known) -> Vec<Range<usize>> {
    known.iter().map(|(at, _)| at.clone()).collect()
}

fn range(span: ast::Span) -> Range<usize> {
    span.start.offset()..span.end.offset()
}

impl Lowering<'_> {
    fn slice(&self, at: Range<usize>) -> &str {
        self.source.get(at).unwrap_or_default()
    }

    fn list(&mut self, list: &ast::StmtSeq) -> Script {
        let statement = |stmt: &ast::Stmt| Statement {
            command: self.statement(stmt),
            background: matches!(stmt.terminator, Some(ast::StmtTerminator::Background(_))),
        };
        Script(list.stmts.iter().map(statement).collect())
    }

    fn inside(&mut self, list: &ast::StmtSeq) -> Inside {
        Inside::Script(self.list(list))
    }

    fn body(&mut self, stmt: &ast::Stmt) -> Script {
        Script(vec![Statement {
            command: self.statement(stmt),
            background: false,
        }])
    }

    fn statement(&mut self, stmt: &ast::Stmt) -> Command {
        let command = self.command(&stmt.command, &stmt.redirects);
        if stmt.negated {
            Command::Pipeline(vec![command])
        } else {
            command
        }
    }

    fn command(&mut self, command: &Ast, redirects: &[ast::Redirect]) -> Command {
        let command = match command {
            Ast::Simple(simple) => {
                let words = simple.args.iter().chain([&simple.name]).map(|w| w.span);
                self.check_words(simple.span, words, &simple.assignments, redirects);
                let name = (simple.name.span.start.offset(), self.token(&simple.name));
                // After a first `!` the parser takes a second for the program's name.
                self.hides_code |= name.1.text == "!";
                let name = Some(name).filter(|(_, name)| !name.text.is_empty());
                let args = simple.args.iter().map(|word| self.item(word)).collect();
                return self.simple(name, &simple.assignments, args, redirects);
            }
            Ast::Builtin(builtin) => {
                use ast::BuiltinCommand::{Break, Continue, Exit, Return};
                let (name, span, first, rest, assignments) = match builtin {
                    Break(c) => ("break", c.span, &c.depth, &c.extra_args, &c.assignments),
                    Continue(c) => ("continue", c.span, &c.depth, &c.extra_args, &c.assignments),
                    Return(c) => ("return", c.span, &c.code, &c.extra_args, &c.assignments),
                    Exit(c) => ("exit", c.span, &c.code, &c.extra_args, &c.assignments),
                };
                let args = first.iter().chain(rest).map(|word| self.item(word));
                let args = args.collect();
                // Its own place is not kept, and only an assignment can stand before it.
                let at = assignments
                    .last()
                    .map_or(span.start, |a| a.span.end)
                    .offset();
                let name = Some((at, plain(name, None)));
                return self.simple(name, assignments, args, redirects);
            }
            Ast::Decl(decl) => {
                let words = decl.operands.iter().map(|operand| match operand {
                    ast::DeclOperand::Flag(word) | ast::DeclOperand::Dynamic(word) => word.span,
                    ast::DeclOperand::Name(name) => name.span,
                    ast::DeclOperand::Assignment(assignment) => assignment.span,
                });
                let words = words.chain([decl.variant_span]);
                self.check_words(decl.span, words, &decl.assignments, redirects);
                let mut declarer = Declarer::default();
                let (mut reference, mut named) = (false, false);
                let operands = decl.operands.iter().map(|operand| match operand {
                    ast::DeclOperand::Flag(word) => {
                        // Option letters are the builtin's own syntax, not words. The
                        // parser calls an operand a flag only when it is one literal
                        // word, so its text is always there.
                        let text = ast::static_word_text(word, self.parsed);
                        let letters = text.as_deref().and_then(|t| t.strip_prefix('-'));
                        declarer.flagged |= letters.is_some();
                        reference |= letters.is_some_and(|letters| letters.contains('n'));
                        self.item(word)
                    }
                    ast::DeclOperand::Dynamic(word) => {
                        declarer.dynamic = true;
                        self.item(word)
                    }
                    ast::DeclOperand::Name(name) => {
                        named = true;
                        let at = range(name.span);
                        (at.start, Item::Token(self.reference(name)))
                    }
                    ast::DeclOperand::Assignment(assignment) => {
                        named = true;
                        self.assignment(assignment)
                    }
                });
                let args = operands.collect();
                let at = range(decl.variant_span);
                let name = plain(decl.variant.as_str(), self.place(at.clone()));
                let mut command =
                    self.simple(Some((at.start, name)), &decl.assignments, args, redirects);
                if let Command::Simple(simple) = &mut command {
                    // The `-n` of `export` un-exports, and declares no reference.
                    declarer.dynamic |= reference && named && decl.variant.as_str() != "export";
                    simple.declarer = Some(declarer);
                }
                return command;
            }
            Ast::Binary(binary) => self.binary(binary),
            Ast::Compound(compound) => self.compound(compound),
            Ast::Function(function) => {
                let names = function.header.entries.iter();
                Command::Function {
                    names: names.map(|entry| self.token(&entry.word)).collect(),
                    body: self.body(&function.body),
                }
            }
            Ast::AnonymousFunction(function) => {
                self.hides_code = true;
                Command::Branches(vec![Inside::Script(self.body(&function.body))])
            }
        };
        if redirects.is_empty() {
            return command;
        }
        let redirects = redirects.iter().map(|r| self.redirect(r)).collect();
        Command::Redirected(Box::new(command), redirects)
    }

    /// Each part comes with where it starts, since the parser keeps the kinds apart.
    fn simple(
        &mut self,
        name: Option<(usize, Token)>,
        assignments: &[ast::Assignment],
        mut args: Vec<(usize, Item)>,
        redirects: &[ast::Redirect],
    ) -> Command {
        let name_at = name.as_ref().map_or(usize::MAX, |(at, _)| *at);
        args.extend(assignments.iter().map(|a| self.assignment(a)));
        for redirect in redirects {
            let at = redirect.span.start.offset();
            args.push((at, Item::Redirect(self.redirect(redirect))));
        }
        args.sort_by_key(|(at, _)| *at);
        let after = args.split_off(args.partition_point(|(at, _)| *at < name_at));
        let items = |list: Vec<(usize, Item)>| list.into_iter().map(|(_, item)| item).collect();
        Command::Simple(Simple {
            name: name.map(|(_, name)| name),
            before: items(args),
            after: items(after),
            declarer: None,
        })
    }

    fn item(&mut self, word: &ast::Word) -> (usize, Item) {
        // After `$((a) )` the parser reads a comment as words.
        let before = self.source.get(..word.span.start.offset());
        self.hides_code |= self.slice(range(word.span)).starts_with('#')
            && before.is_some_and(|before| before.ends_with([' ', '\t', '\n']));
        (word.span.start.offset(), Item::Token(self.token(word)))
    }

    /// Chains nest to the left and can be 1,000 long, so this loops.
    fn binary(&mut self, binary: &ast::BinaryCommand) -> Command {
        let pipes = |op| matches!(op, ast::BinaryOp::Pipe | ast::BinaryOp::PipeAll);
        let pipeline = pipes(binary.op);
        let mut parts = vec![(binary.op, &*binary.right)];
        let mut left = &*binary.left;
        while let Ast::Binary(inner) = &left.command
            && pipes(inner.op) == pipeline
            && !left.negated
            && left.redirects.is_empty()
        {
            parts.push((inner.op, &inner.right));
            left = &inner.left;
        }
        parts.push((ast::BinaryOp::And, left));
        let parts = parts.into_iter().rev();
        if pipeline {
            Command::Pipeline(parts.map(|(_, stmt)| self.statement(stmt)).collect())
        } else {
            let link = |(op, stmt)| (op == ast::BinaryOp::And, self.statement(stmt));
            Command::Chain(parts.map(link).collect())
        }
    }

    fn compound(&mut self, compound: &CompoundCommand) -> Command {
        match compound {
            CompoundCommand::If(node) => {
                let mut inside = vec![self.inside(&node.condition), self.inside(&node.then_branch)];
                for (condition, body) in &node.elif_branches {
                    inside.push(self.inside(condition));
                    inside.push(self.inside(body));
                }
                inside.extend(node.else_branch.as_ref().map(|body| self.inside(body)));
                Command::Branches(inside)
            }
            CompoundCommand::For(node) => {
                let token = node.targets.first().map(|t| self.token(&t.word));
                let token = token.unwrap_or_default();
                let words = node.words.as_ref();
                Command::For {
                    name: token.value.clone(),
                    token,
                    words: words.map(|words| words.iter().map(|w| self.token(w)).collect()),
                    body: self.list(&node.body),
                }
            }
            CompoundCommand::Select(node) => {
                let words = node.words.iter().map(|w| Inside::Token(self.token(w)));
                let mut inside: Vec<_> = words.collect();
                inside.push(self.inside(&node.body));
                Command::Repeats {
                    binds: Some(node.variable.as_str().to_owned()),
                    inside,
                }
            }
            CompoundCommand::ArithmeticFor(node) => {
                let parts = [
                    (node.init_span, &node.init_ast),
                    (node.condition_span, &node.condition_ast),
                    (node.step_span, &node.step_ast),
                ];
                let mut inside: Vec<_> = parts
                    .into_iter()
                    .filter_map(|(span, ast)| Some((range(span?), ast.as_ref())))
                    .map(|(at, ast)| {
                        let text = self.slice(at.clone()).to_owned();
                        let (names, inside) = self.arithmetic(at, ast);
                        let part = Piece::Arithmetic {
                            text,
                            names,
                            inside,
                        };
                        Inside::Pieces(vec![part])
                    })
                    .collect();
                inside.push(self.inside(&node.body));
                Command::Repeats {
                    binds: None,
                    inside,
                }
            }
            CompoundCommand::While(node) => self.repeats(&node.condition, &node.body),
            CompoundCommand::Until(node) => self.repeats(&node.condition, &node.body),
            CompoundCommand::Case(node) => {
                let mut inside = vec![Inside::Token(self.token(&node.word))];
                for item in &node.cases {
                    let patterns = item.patterns.iter();
                    inside.extend(patterns.map(|p| Inside::Token(self.pattern(p, true))));
                    inside.push(self.inside(&item.body));
                }
                Command::Branches(inside)
            }
            CompoundCommand::Subshell(body) => Command::Subshell(self.list(body)),
            CompoundCommand::BraceGroup(body) => Command::Group(self.list(body)),
            CompoundCommand::Arithmetic(node) => {
                let at = node.left_paren_span.end.offset()..node.right_paren_span.start.offset();
                // The parser can place the end of it one byte too far.
                let start = node.left_paren_span.start.offset();
                let length = self.source.get(start..).and_then(group_length);
                let whole = start + 1..start + length.unwrap_or(0).max(2) - 1;
                if !is_one_group(self.slice(whole.clone())) {
                    return Command::Subshell(self.reparse_at(whole));
                }
                let (names, inside) = self.arithmetic(at, node.expr_ast.as_ref());
                Command::Arithmetic { names, inside }
            }
            CompoundCommand::Time(node) => {
                let timed = node.command.iter().map(|stmt| {
                    let mut command = self.statement(stmt);
                    drop_time_separator(&mut command);
                    command
                });
                Command::Pipeline(timed.collect())
            }
            CompoundCommand::Conditional(node) => {
                let mut inside = Vec::new();
                self.condition(&node.expression, &mut inside);
                Command::Branches(inside)
            }
            CompoundCommand::Coproc(node) => Command::Repeats {
                binds: Some(node.name.as_str().to_owned()),
                inside: vec![Inside::Script(self.body(&node.body))],
            },
            // zsh only, and the parser reads bash.
            CompoundCommand::Repeat(_)
            | CompoundCommand::Foreach(_)
            | CompoundCommand::Always(_) => {
                self.hides_code = true;
                Command::Branches(Vec::new())
            }
        }
    }

    fn repeats(&mut self, condition: &ast::StmtSeq, body: &ast::StmtSeq) -> Command {
        Command::Repeats {
            binds: None,
            inside: vec![self.inside(condition), self.inside(body)],
        }
    }

    fn condition(&mut self, expression: &ast::ConditionalExpr, out: &mut Vec<Inside>) {
        use ast::ConditionalExpr as Expr;
        match expression {
            Expr::Binary(binary) => {
                self.condition(&binary.left, out);
                self.condition(&binary.right, out);
            }
            Expr::Unary(unary) => self.condition(&unary.expr, out),
            Expr::Parenthesized(group) => self.condition(&group.expr, out),
            Expr::Word(word) => out.push(Inside::Token(self.token(word))),
            Expr::Regex(word) => out.push(Inside::Token(self.word(word, false))),
            Expr::Pattern(pattern) => out.push(Inside::Token(self.pattern(pattern, true))),
            Expr::VarRef(name) => out.push(Inside::Token(self.reference(name))),
        }
    }

    fn assignment(&mut self, assignment: &ast::Assignment) -> (usize, Item) {
        let at = range(assignment.span);
        let subscript = assignment.target.subscript.as_deref();
        let mut inside: Vec<_> = subscript
            .and_then(|key| self.key(key))
            .into_iter()
            .collect();
        let plain = subscript.is_none() && !assignment.append;
        let mut value = None;
        match &assignment.value {
            ast::AssignmentValue::Scalar(word) if plain => value = Some(self.token(word)),
            ast::AssignmentValue::Scalar(word) => inside.push(self.token(word)),
            ast::AssignmentValue::Compound(array) => {
                for element in &array.elements {
                    let (key, value) = match element {
                        ast::ArrayElem::Sequential(value) => (None, value),
                        ast::ArrayElem::Keyed { key, value }
                        | ast::ArrayElem::KeyedAppend { key, value } => (Some(key), value),
                    };
                    inside.extend(key.and_then(|key| self.key(key)));
                    inside.push(self.token(&value.word));
                }
            }
        }
        let assign = Assign {
            name: assignment.target.name.as_str().to_owned(),
            text: self.slice(at.clone()).to_owned(),
            value,
            inside,
        };
        (at.start, Item::Assign(assign))
    }

    fn redirect(&mut self, redirect: &ast::Redirect) -> Redirect {
        use ast::RedirectKind::{
            Append, Clobber, DupOutput, HereString, Input, Output, OutputBoth, ReadWrite,
        };
        let fd_var = redirect
            .fd_var
            .as_ref()
            .map(|name| name.as_str().to_owned());
        let target = match &redirect.target {
            ast::RedirectTarget::Word(word) => self.token(word),
            ast::RedirectTarget::Heredoc(heredoc) => {
                let mut inside = Vec::new();
                for part in &heredoc.body.parts {
                    self.heredoc(part, &mut inside);
                }
                // A masked delimiter may not end where the real one does.
                let delimiter = range(heredoc.delimiter.span);
                self.hides_code |= self.parsed.get(delimiter.clone()) != self.source.get(delimiter);
                let at = range(heredoc.body.span);
                if heredoc.delimiter.expands_body {
                    self.check(at.clone(), places(&inside));
                }
                let place = self.place(at.clone());
                let flow = match redirect.fd {
                    None | Some(0) => Flow::Body(self.slice(at).to_owned()),
                    Some(_) => Flow::Other,
                };
                return Redirect {
                    flow,
                    at: place,
                    writes: false,
                    target: None,
                    fd_var,
                    inside: inside.into_iter().map(|(_, piece)| piece).collect(),
                };
            }
        };
        let writes = match redirect.kind {
            Output | Clobber | Append | ReadWrite | OutputBoth => true,
            DupOutput => {
                let at = range(redirect.span);
                // `&>>f` comes with a `2>&1` that is not in the text.
                if !self.slice(at.clone()).contains("&>") {
                    self.check_end(at.end);
                }
                let digits = target.text.strip_suffix('-').unwrap_or(&target.text);
                !digits.bytes().all(|b| b.is_ascii_digit())
            }
            _ => false,
        };
        let flow = match (redirect.kind, redirect.fd) {
            (Input | ReadWrite, None | Some(0)) => Flow::Input,
            (HereString, None | Some(0)) => Flow::Text,
            (Output | Clobber | Append | OutputBoth | DupOutput, None | Some(1)) if writes => {
                Flow::Output {
                    appends: redirect.kind == Append,
                }
            }
            _ => Flow::Other,
        };
        Redirect {
            flow,
            at: self.place(range(redirect.span)),
            writes,
            fd_var,
            target: Some(target),
            inside: Vec::new(),
        }
    }

    fn place(&self, at: Range<usize>) -> Option<Range<usize>> {
        let offset = self.offset?;
        Some(offset + at.start..offset + at.end)
    }

    fn token(&mut self, word: &ast::Word) -> Token {
        self.word(word, true)
    }

    /// `extended`: `*(…)` is a glob. Inside `${…}` it is plain text.
    fn word(&mut self, word: &ast::Word, extended: bool) -> Token {
        let at = range(word.span);
        // The `1` of `2>&1` has no place, and an alias is replaced by its text.
        if let [part] = word.parts.as_slice()
            && let WordPart::Literal(ast::LiteralText::Owned(text)) = &part.kind
            && self.parsed.get(at.clone()) != Some(&**text)
        {
            return plain(text, self.place(at));
        }
        let mut known = Known::new();
        self.known(&word.parts, false, &mut known);
        self.scan(at, known, extended)
    }

    fn pattern(&mut self, pattern: &ast::Pattern, extended: bool) -> Token {
        let mut known = Known::new();
        self.known_in_pattern(pattern, &mut known);
        self.scan(range(pattern.span), known, extended)
    }

    fn known_in_pattern(&mut self, pattern: &ast::Pattern, known: &mut Known) {
        for part in &pattern.parts {
            match &part.kind {
                ast::PatternPart::Word(word) => self.known(&word.parts, false, known),
                ast::PatternPart::Group { patterns, .. } => {
                    patterns
                        .iter()
                        .for_each(|p| self.known_in_pattern(p, known));
                }
                _ => {}
            }
        }
    }

    /// A variable's name as a word, subscript included.
    fn reference(&mut self, name: &ast::VarRef) -> Token {
        let mut known = Known::new();
        if let Some(word) = name.subscript.as_ref().and_then(|s| s.word_ast.as_ref()) {
            self.known(&word.parts, false, &mut known);
        }
        self.scan(range(name.span), known, true)
    }

    fn key(&mut self, key: &ast::Subscript) -> Option<Token> {
        key.word_ast.as_ref().map(|word| self.token(word))
    }

    /// Lowers the parts that are more than plain text, with where they are.
    fn known(&mut self, parts: &[ast::WordPartNode], quoted: bool, known: &mut Known) {
        for part in parts {
            let mut at = range(part.span);
            self.hides_code |= !in_place(&part.kind, self.slice(at.clone()));
            let piece = match &part.kind {
                WordPart::Literal(_) => continue,
                WordPart::SingleQuoted { dollar: true, .. } => {
                    Piece::Quoted(ansi_c(self.slice(at.start + 2..at.end.saturating_sub(1))))
                }
                WordPart::SingleQuoted { .. } => {
                    let text = self.slice(at.start + 1..at.end.saturating_sub(1));
                    Piece::Quoted(text.to_owned())
                }
                WordPart::DoubleQuoted { parts, dollar } => {
                    let mut inside = Known::new();
                    self.known(parts, true, &mut inside);
                    let open = at.start + 1 + usize::from(*dollar);
                    Piece::Double(self.quoted(open..at.end.saturating_sub(1), inside))
                }
                WordPart::Variable(name) if !self.slice(at.clone()).starts_with("${") => {
                    self.variable(&mut at, name.as_str())
                }
                WordPart::CommandSubstitution { body, .. }
                | WordPart::ProcessSubstitution { body, .. } => {
                    self.commands(at.clone(), body, quoted)
                }
                WordPart::ArithmeticExpansion {
                    expression,
                    expression_ast,
                    ..
                } => {
                    // Its end can be wrong when a character that is not ASCII follows.
                    self.hides_code |= !self.slice(at.clone()).ends_with([')', ']']);
                    self.expansion(at.clone(), expression, expression_ast.as_deref())
                }
                // `${x}`, which the parser gives as a variable with braces.
                WordPart::Variable(name) => {
                    self.parameter(at.clone(), None, Reads::whole(name.as_str()))
                }
                WordPart::Parameter(parameter) => self.parameter(at.clone(), Some(parameter), None),
                // Older spellings of `${…}`, which the parser no longer makes.
                _ => self.parameter(at.clone(), None, None),
            };
            known.push((at, piece));
        }
    }

    /// `$name`. The parser can count what follows it as part of it.
    fn variable(&mut self, at: &mut Range<usize>, name: &str) -> Piece {
        at.end = at.start + 1 + name.len();
        let text = self.slice(at.clone()).to_owned();
        self.hides_code |= text.strip_prefix('$') != Some(name);
        let reads = Reads::whole(name);
        Piece::Variable { text, reads }
    }

    fn heredoc(&mut self, part: &ast::HeredocBodyPartNode, known: &mut Known) {
        use ast::HeredocBodyPart as Part;
        let mut at = range(part.span);
        let piece = match &part.kind {
            Part::Literal(_) => return,
            Part::Variable(name) if !self.slice(at.clone()).starts_with("${") => {
                self.variable(&mut at, name.as_str())
            }
            Part::Variable(name) => self.parameter(at.clone(), None, Reads::whole(name.as_str())),
            Part::CommandSubstitution { body, .. } => self.commands(at.clone(), body, false),
            Part::ArithmeticExpansion {
                expression,
                expression_ast,
                ..
            } => self.expansion(at.clone(), expression, expression_ast.as_deref()),
            Part::Parameter(parameter) => self.parameter(at.clone(), Some(parameter), None),
        };
        known.push((at, piece));
    }

    fn parameter(
        &mut self,
        at: Range<usize>,
        parameter: Option<&ast::ParameterExpansion>,
        mut reads: Option<Reads>,
    ) -> Piece {
        use ast::BourneParameterExpansion as Form;
        let text = self.slice(at.clone()).to_owned();
        let body = at.start + 2..at.end.saturating_sub(1);
        // `${ …; }` and `${| …; }` run commands in this shell.
        if let Some(run) = text.strip_prefix("${")
            && run.starts_with([' ', '\t', '\n', '|'])
        {
            let skip = usize::from(run.starts_with('|'));
            let inner = body.start + skip..body.end;
            // The parser ends it at the first `}`, which may belong to a word in it.
            let run = self.slice(inner.clone());
            let complete = run.ends_with('\n') || run.trim_ascii_end().ends_with([';', '&']);
            self.hides_code |= !complete;
            let script = self.reparse_at(inner);
            return Piece::Commands { text, script };
        }
        let mut inside = Vec::new();
        let mut assigns = None;
        match parameter.and_then(ast::ParameterExpansion::bourne) {
            Some(Form::Access { reference }) => {
                // A subscript takes one element, so the word is not the whole value.
                let name = reference.name.as_str();
                reads = match &reference.subscript {
                    None => Reads::whole(name),
                    Some(_) => Reads::part(name),
                };
                inside.extend(self.operand_key(reference));
            }
            Some(
                Form::Length { reference }
                | Form::Indices { reference }
                | Form::Transformation { reference, .. },
            ) => {
                reads = Reads::part(reference.name.as_str());
                inside.extend(self.operand_key(reference));
            }
            Some(Form::Indirect {
                reference,
                operator,
                operand_word_ast,
                ..
            }) => {
                reads = Reads::part(reference.name.as_str());
                inside.extend(self.operand_key(reference));
                let operand = operand_word_ast.as_deref();
                if let Some(ast::ParameterOp::AssignDefault) = operator.as_deref() {
                    assigns = Some(Assigns::Indirect);
                }
                self.operands(operator.as_deref(), operand, &mut inside);
            }
            Some(Form::Operation {
                reference,
                operator,
                operand_word_ast,
                ..
            }) => {
                reads = Reads::part(reference.name.as_str());
                inside.extend(self.operand_key(reference));
                if matches!(**operator, ast::ParameterOp::AssignDefault) {
                    assigns = Some(Assigns::Name(reference.name.as_str().to_owned()));
                }
                self.operands(Some(operator), operand_word_ast.as_deref(), &mut inside);
            }
            Some(Form::Slice {
                reference,
                offset_word_ast,
                length_word_ast,
                ..
            }) => {
                reads = Reads::part(reference.name.as_str());
                inside.extend(self.operand_key(reference));
                inside.push(self.operand(offset_word_ast));
                inside.extend(length_word_ast.as_ref().map(|word| self.operand(word)));
            }
            Some(Form::PrefixMatch { .. }) | None => {}
        }
        // The parser lets one without a closing `}` run to the end of the line.
        let unclosed = !text.ends_with('}') || inside.iter().any(|(at, _)| at.end > body.end);
        self.hides_code |= unclosed;
        // What the parser gave no word for must hold no code.
        self.check(body, inside.iter().map(|(at, _)| at.clone()).collect());
        let inside = inside.into_iter().map(|(_, token)| token).collect();
        Piece::Parameter {
            text,
            inside,
            assigns,
            reads,
        }
    }

    fn operand(&mut self, word: &ast::Word) -> (Range<usize>, Token) {
        (range(word.span), self.word(word, false))
    }

    fn operand_key(&mut self, name: &ast::VarRef) -> Option<(Range<usize>, Token)> {
        let word = name.subscript.as_ref()?.word_ast.as_ref()?;
        Some(self.operand(word))
    }

    fn operands(
        &mut self,
        operator: Option<&ast::ParameterOp>,
        operand: Option<&ast::Word>,
        out: &mut Vec<(Range<usize>, Token)>,
    ) {
        use ast::ParameterOp as Op;
        match operator {
            Some(
                Op::RemovePrefixShort { pattern }
                | Op::RemovePrefixLong { pattern }
                | Op::RemoveSuffixShort { pattern }
                | Op::RemoveSuffixLong { pattern },
            ) => out.push((range(pattern.span), self.pattern(pattern, false))),
            Some(
                Op::ReplaceFirst {
                    pattern,
                    replacement_word_ast,
                    ..
                }
                | Op::ReplaceAll {
                    pattern,
                    replacement_word_ast,
                    ..
                },
            ) => {
                out.push((range(pattern.span), self.pattern(pattern, false)));
                out.push(self.operand(replacement_word_ast));
            }
            _ => {}
        }
        out.extend(operand.map(|word| self.operand(word)));
    }

    fn expansion(
        &mut self,
        at: Range<usize>,
        expression: &ast::SourceText,
        tree: Option<&ast::ArithmeticExprNode>,
    ) -> Piece {
        let text = self.slice(at.clone()).to_owned();
        let inner = at.start + 2..at.end.saturating_sub(1);
        if text.starts_with("$((") && !is_one_group(self.slice(inner.clone())) {
            let script = self.reparse_at(inner);
            return Piece::Commands { text, script };
        }
        let (names, inside) = self.arithmetic(range(expression.span()), tree);
        Piece::Arithmetic {
            text,
            names,
            inside,
        }
    }

    fn arithmetic(
        &mut self,
        at: Range<usize>,
        tree: Option<&ast::ArithmeticExprNode>,
    ) -> (Vec<String>, Vec<Piece>) {
        let (mut known, mut names) = (Known::new(), Vec::new());
        match tree {
            Some(tree) => self.known_in_arithmetic(tree, &mut known, &mut names),
            // bash runs it up to the error, and that part can assign.
            None => self.hides_code |= !self.slice(at.clone()).trim().is_empty(),
        }
        self.check(at, places(&known));
        let inside = known.into_iter().map(|(_, piece)| piece).collect();
        (names, inside)
    }

    /// Also gathers every name that `=`, `++` or `--` can assign.
    fn known_in_arithmetic(
        &mut self,
        node: &ast::ArithmeticExprNode,
        known: &mut Known,
        names: &mut Vec<String>,
    ) {
        use ast::ArithmeticUnaryOp::{PreDecrement, PreIncrement};
        use ast::{ArithmeticExpr as Expr, ArithmeticLvalue as Target};
        match &node.kind {
            Expr::Number(_) | Expr::Variable(_) => {}
            Expr::ShellWord(word) => match word.parts.as_slice() {
                [part]
                    if let WordPart::CommandSubstitution { body, syntax } = &part.kind
                        && *syntax == ast::CommandSubstitutionSyntax::DollarParen =>
                {
                    let at = range(part.span);
                    let script = self.substitution(at.clone(), body, false);
                    known.push((at, Piece::Operand(script)));
                }
                parts => self.known(parts, false, known),
            },
            Expr::Postfix { expr, .. }
            | Expr::Unary {
                op: PreIncrement | PreDecrement,
                expr,
            } => {
                if let Expr::Variable(name) | Expr::Indexed { name, .. } = &expr.kind {
                    names.push(name.as_str().to_owned());
                }
                self.known_in_arithmetic(expr, known, names);
            }
            Expr::Indexed { index: inner, .. }
            | Expr::Parenthesized { expression: inner }
            | Expr::Unary { expr: inner, .. } => self.known_in_arithmetic(inner, known, names),
            Expr::Binary { left, right, .. } => {
                self.known_in_arithmetic(left, known, names);
                self.known_in_arithmetic(right, known, names);
            }
            Expr::Conditional {
                condition,
                then_expr,
                else_expr,
            } => {
                for part in [condition, then_expr, else_expr] {
                    self.known_in_arithmetic(part, known, names);
                }
            }
            Expr::Assignment { target, value, .. } => {
                let (Target::Variable(name) | Target::Indexed { name, .. }) = target;
                names.push(name.as_str().to_owned());
                if let Target::Indexed { index, .. } = target {
                    self.known_in_arithmetic(index, known, names);
                }
                self.known_in_arithmetic(value, known, names);
            }
        }
    }

    fn commands(&mut self, at: Range<usize>, body: &ast::StmtSeq, quoted: bool) -> Piece {
        Piece::Commands {
            text: self.slice(at.clone()).to_owned(),
            script: self.substitution(at, body, quoted),
        }
    }

    fn substitution(&mut self, at: Range<usize>, body: &ast::StmtSeq, quoted: bool) -> Script {
        let text = self.slice(at);
        let backticks = text.starts_with('`');
        let (open, close) = if backticks { (1, '`') } else { (2, ')') };
        let inner = text.get(open..).unwrap_or_default();
        // In a here-document it can go on to the end without being closed.
        let inner = inner.strip_suffix(close).unwrap_or(inner);
        // The parser leaves these backslashes in, and then misses what they quote.
        if backticks && inner.contains('\\') {
            let special = |c| matches!(c, '$' | '`' | '\\') || (quoted && c == '"');
            let inner = unescape(inner, special);
            return self.reparse(&inner, None);
        }
        // A body that does not parse comes back empty and without an error.
        if body.stmts.is_empty() {
            let blank = |line: &str| {
                let line = line.trim_ascii_start();
                line.is_empty() || line.starts_with('#')
            };
            self.hides_code |= !inner.lines().all(blank);
        }
        self.list(body)
    }

    /// Notes text of a command that the parser took in without making a word of it.
    fn check_words(
        &mut self,
        command: ast::Span,
        words: impl Iterator<Item = ast::Span>,
        assignments: &[ast::Assignment],
        redirects: &[ast::Redirect],
    ) {
        let words = words.chain(assignments.iter().map(|assignment| assignment.span));
        let mut words: Vec<_> = words.map(range).collect();
        for redirect in redirects {
            words.push(range(redirect.span));
            // Without the braces around it.
            let name = redirect.fd_var_span.map(range);
            words.extend(name.map(|at| at.start.saturating_sub(1)..at.end + 1));
            if let ast::RedirectTarget::Heredoc(heredoc) = &redirect.target {
                words.push(range(heredoc.body.span));
            }
        }
        words.sort_by_key(|at| at.start);
        let command = range(command);
        // A here-document can come after more of the line.
        words.retain(|at| at.start < command.end);
        let mut from = command.start;
        let blank = [' ', '\t', '\n', '\r', '\\'];
        for at in words {
            let gap = self.slice(from..at.start);
            self.hides_code |= !gap.trim_matches(blank).is_empty();
            from = from.max(at.end);
        }
        // What ends the command can be part of it.
        let rest = self.slice(from..command.end).trim_start_matches(blank);
        self.hides_code |= !rest.is_empty() && !rest.starts_with([';', '&', '|', ')', '#']);
    }

    /// Notes a `2>&1` that goes on after a line break, so it names a file.
    fn check_end(&mut self, end: usize) {
        let mut rest = self.source.get(end..).unwrap_or_default();
        while let Some(next) = rest.strip_prefix("\\\n") {
            rest = next;
        }
        self.hides_code |= rest.bytes().next().is_some_and(|byte| !ends_word(byte));
    }

    fn reparse_at(&mut self, at: Range<usize>) -> Script {
        let offset = self.offset.map(|offset| offset + at.start);
        let source = self.slice(at).to_owned();
        self.reparse(&source, offset)
    }

    fn reparse(&mut self, source: &str, offset: Option<usize>) -> Script {
        let Some(parsed) = mask(source) else {
            self.hides_code = true;
            return Script::default();
        };
        let result = Parser::new(&parsed).parse();
        if result.status != ParseStatus::Clean {
            self.hides_code = true;
            return Script::default();
        }
        let mut lowering = Lowering {
            source,
            parsed: &parsed,
            offset,
            hides_code: false,
        };
        let script = lowering.list(&result.file.body);
        self.hides_code |= lowering.hides_code;
        script
    }

    /// Notes code in `at` that no piece in `read` covers.
    fn check(&mut self, at: Range<usize>, mut read: Vec<Range<usize>>) {
        read.sort_by_key(|at| at.start);
        let bytes = self.source.as_bytes();
        let mut read = read.into_iter().peekable();
        let mut i = at.start;
        while i < at.end.min(bytes.len()) {
            while read.next_if(|known| known.end <= i).is_some() {}
            if let Some(known) = read.peek()
                && known.start <= i
            {
                i = known.end;
                continue;
            }
            self.hides_code |= opens_code(bytes, i);
            i += if bytes[i] == b'\\' { 2 } else { 1 };
        }
    }

    fn quoted(&mut self, at: Range<usize>, known: Known) -> Vec<Piece> {
        let mut out = Vec::new();
        let mut from = at.start;
        self.check(at.clone(), places(&known));
        for (known, piece) in known {
            self.quoted_literal(from..known.start, &mut out);
            from = known.end;
            out.push(piece);
        }
        self.quoted_literal(from..at.end, &mut out);
        if out.is_empty() {
            out.push(literal(String::new(), String::new()));
        }
        out
    }

    fn quoted_literal(&self, at: Range<usize>, out: &mut Vec<Piece>) {
        let text = self.slice(at);
        if !text.is_empty() {
            let value = unescape(text, |c| matches!(c, '$' | '`' | '"' | '\\' | '\n'));
            out.push(literal(text.to_owned(), value));
        }
    }

    /// A word outside quotes, where globs, braces and extended globs are syntax.
    fn scan(&mut self, at: Range<usize>, mut known: Known, extended: bool) -> Token {
        known.sort_by_key(|(at, _)| at.start);
        let text = self.slice(at.clone()).to_owned();
        let scan = Scan::new(self.source, self.parsed, at.clone(), &known, extended);
        self.hides_code |= scan.hides_code;
        let mut known = known.into_iter();
        let mut pieces = scan.pieces(&mut known);
        self.hides_code |= known.next().is_some();
        if pieces.is_empty() {
            pieces.push(literal(String::new(), String::new()));
        }
        Token {
            value: pieces.iter().map(Piece::value).collect(),
            text,
            pieces,
            at: self.place(at),
        }
    }
}

/// The parser's place for a part holds that part. It miscounts in places, such
/// as a `[$x]` on the line of a here-document, and then the text is not what
/// the shell sees.
fn in_place(part: &WordPart, text: &str) -> bool {
    match part {
        WordPart::Literal(_) => true,
        // Nothing in it can be a quote, or [`mask`] hid the one that closes it.
        WordPart::SingleQuoted { dollar: false, .. } => {
            let inside = text.strip_prefix('\'').and_then(|t| t.strip_suffix('\''));
            inside.is_some_and(|inside| !inside.contains('\''))
        }
        WordPart::SingleQuoted { .. } => text.starts_with("$'") && text.ends_with('\''),
        WordPart::DoubleQuoted { dollar, .. } => {
            text.starts_with(if *dollar { "$\"" } else { "\"" }) && text.ends_with('"')
        }
        WordPart::CommandSubstitution { .. } | WordPart::ProcessSubstitution { .. } => {
            let open = ["$(", "<(", ">(", "=("]
                .iter()
                .any(|open| text.starts_with(open));
            (open && text.ends_with(')')) || (text.starts_with('`') && text.ends_with('`'))
        }
        _ => text.starts_with('$'),
    }
}

/// The parser drops the `time` keyword and its `-p`, but leaves a `--` after
/// them as the first word of the timed command. Bash takes that `--` only when
/// it is written unquoted and nothing stands before it.
fn drop_time_separator(command: &mut Command) {
    match command {
        Command::Simple(simple)
            if simple.before.is_empty()
                && simple.name.as_ref().is_some_and(|name| name.text == "--") =>
        {
            simple.name = None;
            let mut after = Vec::new();
            let mut rest = std::mem::take(&mut simple.after).into_iter();
            for item in rest.by_ref() {
                match item {
                    Item::Redirect(_) => after.push(item),
                    Item::Assign(_) => simple.before.push(item),
                    Item::Token(word) if word.value == "!" => {}
                    Item::Token(word) if crate::shell::words::is_assignment(&word.value) => {
                        simple.before.push(Item::Token(word));
                    }
                    Item::Token(word) => {
                        simple.name = Some(word);
                        break;
                    }
                }
            }
            simple.after = after;
            simple.after.extend(rest);
        }
        // One stage is `!`, which ends the keyword's options.
        Command::Pipeline(stages) if stages.len() > 1 => {
            if let Some(first) = stages.first_mut() {
                drop_time_separator(first);
            }
        }
        _ => {}
    }
}

fn plain(text: &str, at: Option<Range<usize>>) -> Token {
    Token {
        text: text.to_owned(),
        value: text.to_owned(),
        pieces: vec![literal(text.to_owned(), text.to_owned())],
        at,
    }
}

fn literal(text: String, value: String) -> Piece {
    Piece::Literal { text, value }
}

/// `text` is one pair of parentheses. If not, `$((a); (b))` is commands, and
/// not the arithmetic the parser takes it for.
fn is_one_group(text: &str) -> bool {
    group_length(text) == Some(text.len())
}

/// The length of the pair of parentheses that `text` starts with.
fn group_length(text: &str) -> Option<usize> {
    let mut depth = 0_usize;
    let mut quote = None;
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' if quote != Some('\'') => {
                chars.next();
            }
            _ if quote == Some(c) => quote = None,
            _ if quote.is_some() => {}
            '\'' | '"' => quote = Some(c),
            '(' => depth += 1,
            ')' if depth <= 1 => return Some(at + 1),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Starts a substitution or a `${…}`, when nothing quotes it.
fn opens_code(bytes: &[u8], at: usize) -> bool {
    match bytes[at] {
        b'`' => true,
        b'$' => matches!(bytes.get(at + 1), Some(b'(' | b'{')),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
