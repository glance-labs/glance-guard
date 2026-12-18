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
            && !names_folder(command.name(), &command.args)
            && !to_stdout(command)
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

fn names_folder(program: &str, args: &[String]) -> bool {
    // `unzip -d` also sits inside a cluster of short options, as in `-od <dir>`.
    let unzip_cluster = |word: &str| {
        program == "unzip"
            && word
                .strip_prefix('-')
                .is_some_and(|cluster| !cluster.starts_with('-') && cluster.contains('d'))
    };
    args.iter().any(|word| {
        unzip_cluster(word)
            || word == "-C"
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

/// `tar -O` and `--to-stdout` print the members instead of writing them.
fn to_stdout(command: &Invocation) -> bool {
    if !matches!(command.name(), "tar" | "bsdtar" | "gtar") {
        return false;
    }
    let args = &command.args;
    args.iter().enumerate().any(|(at, word)| {
        word == "--to-stdout"
            || match word.strip_prefix('-') {
                Some(cluster) if !cluster.starts_with('-') => cluster.contains('O'),
                Some(_) => false,
                None => at == 0 && word.contains('O'),
            }
    })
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
