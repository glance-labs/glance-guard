//! Finds the program a command runs behind `sudo`, `env` and the like.

use super::words::{basename, is_assignment, pattern};
use regex::Regex;
use std::sync::LazyLock;

/// One program run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Invocation {
    /// What stands before the program: assignments, wrappers and their options.
    pub(crate) before: Vec<String>,
    /// The program as written. Empty when the command is only what stands before one.
    pub(crate) program: String,
    /// Its arguments, without redirects.
    pub(crate) args: Vec<String>,
}

impl Invocation {
    /// `words` can hold redirects. The arguments end at the first one.
    pub(super) fn new(words: Vec<String>) -> Self {
        static REDIRECT: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:[0-9]*>>?|&>>?|<|\|$)"));
        let mut invocation = Self::without_redirects(words);
        let args = &mut invocation.args;
        let redirect = args.iter().position(|word| REDIRECT.is_match(word));
        args.truncate(redirect.unwrap_or(args.len()));
        invocation
    }

    /// From the words of a command that has no redirects left in it.
    pub(super) fn without_redirects(mut words: Vec<String>) -> Self {
        let mut args = words.split_off(start(&words));
        let program = match args.is_empty() {
            true => String::new(),
            false => args.remove(0),
        };
        Self {
            before: words,
            program,
            args,
        }
    }

    /// The program without its directory. `\rm` is `rm`, past any alias.
    pub(crate) fn name(&self) -> &str {
        name(&self.program)
    }
}

pub(super) fn name(program: &str) -> &str {
    if matches!(program, "$SHELL" | "${SHELL}" | "\"$SHELL\"") {
        return "sh";
    }
    let name = basename(program);
    name.strip_prefix('\\').unwrap_or(name)
}

/// The options of a wrapper whose next word is a value, and how many operands of
/// its own come before the command it runs.
fn wrapper(name: &str) -> Option<(&'static [&'static str], usize)> {
    Some(match name {
        "sudo" => (
            &[
                "-u",
                "--user",
                "-g",
                "--group",
                "-p",
                "--prompt",
                "-C",
                "--close-from",
                "-D",
                "--chdir",
                "-h",
                "--host",
                "-r",
                "--role",
                "-t",
                "--type",
                "-U",
                "--other-user",
                "-T",
                "--command-timeout",
                "-R",
                "--chroot",
            ],
            0,
        ),
        "doas" => (&["-u", "-C", "-a"], 0),
        "env" => (
            &[
                "-a",
                "--argv0",
                "-u",
                "--unset",
                "-C",
                "--chdir",
                "-P",
                "-S",
                "--split-string",
            ],
            0,
        ),
        "command" | "builtin" | "busybox" | "nohup" => (&[], 0),
        "time" => (&["-f", "-o", "--format", "--output"], 0),
        "exec" => (&["-a"], 0),
        "nice" => (&["-n", "--adjustment"], 0),
        "timeout" => (&["-s", "--signal", "-k", "--kill-after"], 1),
        "stdbuf" => (&["-i", "-o", "-e"], 0),
        "watch" => (
            &["-n", "--interval", "-q", "--equexit", "-s", "--shotsdir"],
            0,
        ),
        "caffeinate" => (&["-t", "-w"], 0),
        "xargs" => (&["-n", "-I", "-J", "-L", "-P", "-d", "-s", "-E", "-a"], 0),
        _ => return None,
    })
}

/// Where the program stands in `words`, or their number when there is none.
pub(super) fn start(words: &[String]) -> usize {
    let mut at = 0;
    while let Some(word) = words.get(at) {
        if is_assignment(word) {
            at += 1;
            continue;
        }
        let Some((valued, mut operands)) = wrapper(name(word)) else {
            break;
        };
        let mut next = at + 1;
        while let Some(argument) = words.get(next) {
            if argument == "--" {
                next += 1;
                break;
            }
            if argument.starts_with('-') && argument.len() > 1 {
                // `command -v` only looks a name up.
                if word == "command" && looks_up(argument) {
                    return at;
                }
                next += usize::from(takes_next(argument, valued, name(word)));
            } else if !is_assignment(argument) {
                if operands == 0 {
                    break;
                }
                operands -= 1;
            }
            next += 1;
        }
        at = next.min(words.len());
    }
    at
}

/// Whether `option` takes the next word as its value.
///
/// One word can hold several letters, as in `-iu`. The first letter that takes a value
/// takes the rest of the word, or the next word if it is the last letter. So `sudo -iu
/// me` takes `me`, and `sudo -uroot` takes nothing more. After a letter that the guard
/// does not know, it reads the whole word as one option.
fn takes_next(option: &str, valued: &[&str], wrapper: &str) -> bool {
    if valued.contains(&option) {
        return true;
    }
    let Some(letters) = option
        .strip_prefix('-')
        .filter(|rest| !rest.starts_with('-'))
    else {
        return false;
    };
    let (switches, glued) = letters_of(wrapper);
    let mut letters = letters.chars();
    while let Some(letter) = letters.next() {
        if valued
            .iter()
            .any(|one| one.strip_prefix('-') == Some(letter.encode_utf8(&mut [0; 4])))
        {
            return letters.next().is_none();
        }
        // This letter's value can only be glued to it, as in `xargs -i{}`.
        if glued.contains(letter) || !switches.contains(letter) {
            return false;
        }
    }
    false
}

/// The letters of `wrapper` that take no value, and the letters whose value must be
/// glued to them.
fn letters_of(wrapper: &str) -> (&'static str, &'static str) {
    match wrapper {
        "sudo" => ("AbBEeHiKklnPSsVv", "h"),
        "doas" => ("nsL", ""),
        "env" => ("i0v", ""),
        "xargs" => ("0oprtx", "iel"),
        "watch" => ("bcCefgprtwx", "d"),
        "time" => ("apqv", ""),
        _ => ("", ""),
    }
}

/// `-v` or `-V`, also behind other letters.
fn looks_up(option: &str) -> bool {
    let letters = option.trim_start_matches('-');
    option.len() == letters.len() + 1
        && letters
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .any(|c| matches!(c, 'v' | 'V'))
}

#[cfg(test)]
mod tests;
