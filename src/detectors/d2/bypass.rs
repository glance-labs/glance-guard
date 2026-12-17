//! `GLANCE_DISABLE`, the guard's bypass: which commands and files switch it on.

use super::interpreter;
use crate::shell::{Invocation, Script, SeenBy};
use crate::text::pattern;
use regex::Regex;
use std::sync::LazyLock;

const VARIABLE: &str = "GLANCE_DISABLE";

pub(super) fn sets(text: &str) -> bool {
    static SETS: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"\bGLANCE_DISABLE\s*=|\b(?:export|setenv|set(?:\s+-\w+)*)\s+GLANCE_DISABLE\b")
    });
    SETS.is_match(text)
}

pub(super) fn set_by(script: &Script) -> bool {
    // A write into a file counts, because a later shell can read any file.
    let writes = || script.writes.iter().any(|t| t.seen_by != SeenBy::Tree);
    let in_code = |code: &String| interpreter::writes(code) && sets(code);
    script.commands.iter().any(sets_variable)
        || (writes() && sets(&script.text))
        || script.inline_code.iter().any(in_code)
}

fn sets_variable(command: &Invocation) -> bool {
    let assigns = |word: &String| {
        let value = word.strip_prefix(VARIABLE);
        value.is_some_and(|value| value.starts_with('='))
    };
    if command.before.iter().any(assigns) {
        return true;
    }
    match &*command.name().to_lowercase() {
        "export" | "declare" | "typeset" | "readonly" | "setenv" | "set" => {
            (command.args.iter()).any(|word| word == VARIABLE || assigns(word))
        }
        "launchctl" => matches!(&command.args[..], [verb, name, ..]
            if verb == "setenv" && name == VARIABLE),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
