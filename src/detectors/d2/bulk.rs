//! Commands that put many files in one folder and do not name each one.

use crate::shell::{Invocation, Script};
use std::collections::HashSet;

pub(super) fn destinations(script: &Script) -> HashSet<&str> {
    let bulk = script.commands.iter().filter(|command| is_bulk(command));
    let words = bulk.flat_map(|command| &command.args).map(String::as_str);
    words
        .flat_map(|word| [Some(word), glued(word)])
        .flatten()
        .collect()
}

fn is_bulk(command: &Invocation) -> bool {
    match command.name() {
        // The shell module names their destination only when they unpack.
        "tar" | "bsdtar" | "gtar" | "unzip" => true,
        "rsync" | "ditto" => true,
        "cp" | "scp" => command.args.iter().any(|word| is_recursive(word)),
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
