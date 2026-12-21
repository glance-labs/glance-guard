//! Lowers words: quotes, expansions, substitutions and arithmetic, down to
//! the pieces the walker reads.

use super::scan::{Scan, ansi_c, unescape};
use super::{
    Assigns, Known, Lowering, Piece, Reads, Script, Token, is_one_group, literal, places, plain,
    range,
};
use shuck_ast::{self as ast, WordPart};
use std::ops::Range;

impl Lowering<'_> {
    pub(super) fn token(&mut self, word: &ast::Word) -> Token {
        self.word(word, true)
    }

    /// `extended`: `*(…)` is a glob. Inside `${…}` it is plain text.
    pub(super) fn word(&mut self, word: &ast::Word, extended: bool) -> Token {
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

    pub(super) fn pattern(&mut self, pattern: &ast::Pattern, extended: bool) -> Token {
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
    pub(super) fn reference(&mut self, name: &ast::VarRef) -> Token {
        let mut known = Known::new();
        if let Some(word) = name.subscript.as_ref().and_then(|s| s.word_ast.as_ref()) {
            self.known(&word.parts, false, &mut known);
        }
        self.scan(range(name.span), known, true)
    }

    pub(super) fn key(&mut self, key: &ast::Subscript) -> Option<Token> {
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

    pub(super) fn heredoc(&mut self, part: &ast::HeredocBodyPartNode, known: &mut Known) {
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

    pub(super) fn arithmetic(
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
