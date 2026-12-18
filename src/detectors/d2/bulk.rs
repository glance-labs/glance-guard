//! Commands that put many files in one folder and do not name each one.

use crate::shell::{Invocation, Script};
use std::collections::HashSet;

pub(super) fn destinations(script: &Script) -> HashSet<&str> {
    let mut found = HashSet::new();
    for command in script.commands.iter().filter(|command| is_bulk(command)) {
        let words = command.args.iter().map(String::as_str);
        found.extend(words.flat_map(|word| [Some(word), glued(word)]).flatten());
        // Unpacking without a folder writes the current one, which no word names.
        if matches!(command.name(), "tar" | "bsdtar" | "gtar" | "unzip")
            && !names_folder(&command.args)
        {
            found.insert(".");
        }
        // A glob source copied into a folder is not one named file there.
        if matches!(command.name(), "cp" | "scp") {
            found.extend(glob_copy_into(command));
        }
    }
    found
}

fn names_folder(args: &[String]) -> bool {
    args.iter().any(|word| {
        word == "-C"
            || word == "-d"
            || word == "--directory"
            || word.starts_with("--directory=")
            || (word.starts_with("-C") && word.len() > 2)
            || (word.starts_with("-d") && word.len() > 2 && !word.starts_with("--"))
    })
}

fn glob_copy_into(command: &Invocation) -> Option<&str> {
    let operands: Vec<&str> = command
        .args
        .iter()
        .map(String::as_str)
        .filter(|word| !word.starts_with('-'))
        .collect();
    let (&into, sources) = operands.split_last()?;
    let glob = sources.iter().any(|word| word.contains(['*', '?', '[']));
    (glob && into.ends_with('/')).then_some(into)
}

fn is_bulk(command: &Invocation) -> bool {
    match command.name() {
        // The shell module names their destination only when they unpack.
        "tar" | "bsdtar" | "gtar" | "unzip" => true,
        "rsync" | "ditto" => true,
        "cp" | "scp" => {
            command.args.iter().any(|word| is_recursive(word)) || glob_copy_into(command).is_some()
        }
        _ => false,
    }
}

fn is_recursive(word: &str) -> bool {
    match word.strip_prefix('-') {
        Some(long) if long.starts_with('-') => matches!(long, "-recursive" | "-archive"),
        Some(letters) => letters.contains(['r', 'R', 'a']),
        None => false,
    }
}

fn glued(word: &str) -> Option<&str> {
    let flags = ["-C", "-d", "-t", "--directory=", "--target-directory="];
    flags.iter().find_map(|flag| word.strip_prefix(flag))
}

#[cfg(test)]
mod tests;
