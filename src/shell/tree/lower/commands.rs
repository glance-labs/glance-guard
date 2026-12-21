//! Lowers statements and commands: lists, compound commands, simple commands,
//! assignments and redirects.

use super::mask::ends_word;
use super::{
    Assign, Command, Declarer, Flow, Inside, Item, Lowering, Piece, Redirect, Script, Simple,
    Statement, Token, group_length, is_one_group, places, plain, range,
};
use shuck_ast::{self as ast, Command as Ast, CompoundCommand};

impl Lowering<'_> {
    pub(super) fn list(&mut self, list: &ast::StmtSeq) -> Script {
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
