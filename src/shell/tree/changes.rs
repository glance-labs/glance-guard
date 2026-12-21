//! What a command changes, read without walking it: the variables a builtin
//! assigns from what the guard cannot see, and those a body that may run can
//! change.

use super::lower::{Assigns, Command, Item, Node, Piece, Redirect, Simple, Token};
use super::{
    CHANGES_DIR, CWD, DECLARERS, READERS, any_piece, command_name, is_identifier, tokens, unwrapped,
};
use std::collections::HashSet;

/// The variables a `read` or its like assigns: those it names, and its defaults.
fn names_read<'t>(args: impl Iterator<Item = &'t Token>) -> Vec<String> {
    let named = args.filter(|word| is_identifier(&word.value));
    let defaults = ["REPLY", "MAPFILE", "OPTARG"].map(str::to_owned);
    let named = named.map(|word| word.value.clone());
    defaults.into_iter().chain(named).collect()
}

/// The variables a builtin assigns from what the guard cannot see. None when it
/// can assign a name the walk cannot name, so that may be any variable.
pub(super) fn assigned_by(command: &Simple, head: &str, args: &[&Item]) -> Option<Vec<String>> {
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
pub(super) struct Changes {
    /// Names whose old value is gone once it has run.
    pub(super) lost: Vec<String>,
    /// Names a `${x:=…}` assigns. It leaves a value that is set and not empty
    /// alone, so the old one is still possible after it.
    pub(super) kept: Vec<String>,
}

/// What `node` changes when it runs, read without walking it. None when it can
/// change any name: a builtin can take a name that is not plain text, and a call
/// or a string run as code can change anything.
pub(super) fn changed_in(node: Node, functions: &HashSet<String>) -> Option<Changes> {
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
