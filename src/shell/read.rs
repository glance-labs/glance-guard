//! Joins the scan and the syntax tree into one [`Script`] per command line, and
//! follows the command lines nested inside it.

use super::tree::line;
use super::{Dirs, Invocation, Part, Script, SeenBy, Size, Target, Unread, Word};
use super::{scan, tree};
use crate::text;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use tree::{Budget, Found};

/// How many strings such as `bash -c '…'` are read inside one another.
const MAX_DEPTH: usize = 3;

/// The longest path a system accepts. Placing a target with a character no path
/// word has costs the command's length times the target's.
const PATH_MAX: usize = 4_096;

/// One budget covers the whole walk, so nesting cannot multiply the cost.
pub(super) fn read(command: &str, cwd: &str, limit: Size) -> Script {
    line(command, cwd, &mut Budget::new(limit), 0)
}

fn line(command: &str, cwd: &str, budget: &mut Budget, depth: usize) -> Script {
    let mut shape = scan::inspect(command);
    let cds = scan::cd_targets(command);
    let tree = tree::read(command, cwd, budget);
    let chars = budget.chars_left();
    let mut line = line::read(command, chars, budget.copies());
    if !line.parsed {
        let scanned = shape.writes.iter().chain(&shape.deletes);
        line::add_reading(&mut line.targets, scanned.cloned().collect());
    }
    let mut commands: Vec<Invocation> = shape.commands.into_iter().map(Invocation::new).collect();
    for command in &line.commands {
        let (name, args) = (command.name(), &command.args);
        shape.inline_code.extend(scan::inline_code(name, args));
        shape.kills.extend(scan::kills(name, args));
    }
    // By reference: a command can hold millions of words.
    let mut seen: HashSet<&Invocation> = commands.iter().collect();
    let new = line.commands.iter().filter(|command| seen.insert(command));
    let new: Vec<Invocation> = new.cloned().collect();
    commands.extend(new);
    let mut script = Script {
        text: command.to_owned(),
        writes: join(shape.writes, tree.writes, command),
        deletes: join(shape.deletes, tree.deletes, command),
        own_targets: line.targets,
        cds: cds.directories,
        cd_unresolved: cds.unresolved,
        inline_code: scan::unique(shape.inline_code),
        kills: scan::unique(shape.kills),
        changes_path: shape.changes_path,
        dynamic: shape.dynamic,
        unread: tree.unread,
        commands,
        parsed: line.parsed,
        nested: Vec::new(),
    };
    if budget.is_spent() {
        return script;
    }
    if depth == MAX_DEPTH {
        line.strings.clear();
    }
    // The parser limits how deep a `$(…)` can be in another.
    let code = line.substitutions.into_iter().chain(line.in_data);
    let code = code.map(|text| (depth, text));
    let strings = line.strings.into_iter().map(|text| (depth + 1, text));
    for (depth, text) in strings.chain(code) {
        if budget.is_spent() {
            script.nested.push(Script {
                unread: vec![Unread {
                    why: "the command nests more than the guard can read".to_owned(),
                    evaluates: true,
                }],
                ..Script::default()
            });
            break;
        }
        if !text.is_empty() {
            script.nested.push(self::line(&text, cwd, budget, depth));
        }
    }
    script
}

/// The targets of both readers, the scan's first.
///
/// Both are kept, because each sees what the other cannot: the scan a write
/// inside a quoted string, the tree the value of a variable.
fn join(scanned: Vec<String>, parsed: Vec<Found>, command: &str) -> Vec<Target> {
    let mut by_name: HashMap<&str, Vec<&Found>> = HashMap::new();
    for found in &parsed {
        by_name.entry(&found.target.raw).or_default().push(found);
        if found.text != found.target.raw {
            by_name.entry(&found.text).or_default().push(found);
        }
    }
    let mut seen = HashSet::new();
    let mut targets: Vec<Target> = Vec::new();
    let words = OnceCell::new();
    for raw in scanned {
        if !seen.insert(raw.clone()) {
            continue;
        }
        let same = by_name.get(raw.as_str()).map_or(&[][..], Vec::as_slice);
        targets.push(Target {
            dirs: scanned_target_dirs(&raw, same, command, &words),
            can_be: vec![Word(vec![Part::Literal(raw.clone())])],
            seen_by: match same {
                [] => SeenBy::Scan,
                _ => SeenBy::Both,
            },
            raw,
        });
    }
    targets.extend(parsed.into_iter().map(|found| found.target));
    targets
}

/// Where a target of the scan lands: where the tree has it, if every place its
/// text stands in the command is one the tree knows.
///
/// The scan also finds writes the tree reads as data, as in
/// `python -c "os.system('echo x > .mcp.json')"`. Those must not borrow the
/// directory of another write with the same name.
fn scanned_target_dirs<'c>(
    raw: &str,
    same: &[&Found],
    command: &'c str,
    words: &OnceCell<PathWords<'c>>,
) -> Dirs {
    let mut same: Vec<_> = same
        .iter()
        .filter_map(|found| Some((found.at.clone()?, &found.target.dirs)))
        .collect();
    if same.is_empty() || raw.is_empty() || text::length(raw) > PATH_MAX {
        return Dirs::visited();
    }
    let mut dirs = Dirs::default();
    for (_, of) in &same {
        dirs.visited |= of.visited;
        for word in &of.known {
            if !dirs.known.contains(word) {
                dirs.known.push(word.clone());
            }
        }
    }
    same.sort_by_key(|(at, _)| at.start);
    // Optimization for one edge case (#179): a command with hundreds of long
    // names. The index costs one pass over the command; a name it cannot hold
    // takes the plain scan. To drop it, call `whole_matches` for every name.
    let starts = match raw.chars().all(is_path_char) {
        true => (words
            .get_or_init(|| index_path_words(command))
            .get(raw)
            .cloned())
        .unwrap_or_default(),
        false => whole_matches(raw, command),
    };
    let mut spans = same.iter().map(|(at, _)| at).peekable();
    for at in starts {
        let end = at + raw.len();
        // A span that ends before this place ends before every later one too.
        while spans.next_if(|span| span.end < end).is_some() {}
        if spans.peek().is_none_or(|span| span.start > at) {
            return Dirs::visited();
        }
    }
    dirs
}

/// Where each word of path characters starts in a command. Only for the
/// optimization in [`scanned_target_dirs`].
type PathWords<'c> = HashMap<&'c str, Vec<usize>>;

fn index_path_words(command: &str) -> PathWords<'_> {
    let mut words: PathWords = HashMap::new();
    for word in command
        .split(|c| !is_path_char(c))
        .filter(|word| !word.is_empty())
    {
        // Each word is a slice of `command`, so its address gives where it starts.
        let at = word.as_ptr() as usize - command.as_ptr() as usize;
        words.entry(word).or_default().push(at);
    }
    words
}

/// Where `raw` stands in `command` with no path character on either side.
/// Overlapping matches count, which `match_indices` would skip.
fn whole_matches(raw: &str, command: &str) -> Vec<usize> {
    let in_path = |c: Option<char>| c.is_some_and(is_path_char);
    let starts = command.char_indices().map(|(at, _)| at);
    starts
        .filter(|&at| command[at..].starts_with(raw))
        .filter(|&at| !in_path(command[..at].chars().next_back()))
        .filter(|&at| !in_path(command[at + raw.len()..].chars().next()))
        .collect()
}

fn is_path_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_./~-".contains(c)
}

#[cfg(test)]
mod tests;
