//! Turns the parser's tree into the few node types the walker reads.
//!
//! The only module that names a `shuck_parser` or `shuck_ast` type. The parser is
//! trusted for structure: which commands there are, and where words, quotes and
//! substitutions begin and end. What an unquoted stretch holds is read from the
//! source, because the parser has no part for a glob and keeps braces beside the
//! word. Code the parser drops without an error is reported, never skipped.

mod commands;
mod mask;
mod scan;
mod words;

use super::is_identifier;
use crate::shell::Unread;
use mask::mask;
use shuck_ast as ast;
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

    fn place(&self, at: Range<usize>) -> Option<Range<usize>> {
        let offset = self.offset?;
        Some(offset + at.start..offset + at.end)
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
}

pub(super) fn plain(text: &str, at: Option<Range<usize>>) -> Token {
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
