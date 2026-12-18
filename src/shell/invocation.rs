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

/// How a program that runs another command reads its own options.
struct Wrapper {
    /// Options whose next word is their value.
    valued: &'static [&'static str],
    /// Letters that take no value.
    switches: &'static str,
    /// Letters whose value can only be glued to them, as in `xargs -i{}`.
    glued: &'static str,
    /// Operands of its own before the command it runs, such as `timeout`'s duration.
    operands: usize,
}

fn options(
    valued: &'static [&'static str],
    switches: &'static str,
    glued: &'static str,
) -> Wrapper {
    Wrapper {
        valued,
        switches,
        glued,
        operands: 0,
    }
}

fn wrapper(name: &str) -> Option<Wrapper> {
    Some(match name {
        "sudo" => options(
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
            "AbBEeHiKklnPSsVv",
            "h",
        ),
        "doas" => options(&["-u", "-C", "-a"], "nsL", ""),
        "env" => options(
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
            "i0v",
            "",
        ),
        "command" | "builtin" | "busybox" | "nohup" => options(&[], "", ""),
        "time" => options(&["-f", "-o", "--format", "--output"], "apqv", ""),
        "exec" => options(&["-a"], "", ""),
        "nice" => options(&["-n", "--adjustment"], "", ""),
        "timeout" => Wrapper {
            operands: 1,
            ..options(&["-s", "--signal", "-k", "--kill-after"], "", "")
        },
        "stdbuf" => options(&["-i", "-o", "-e"], "", ""),
        "watch" => options(
            &["-n", "--interval", "-q", "--equexit", "-s", "--shotsdir"],
            "bcCefgprtwx",
            "d",
        ),
        "caffeinate" => options(&["-t", "-w"], "", ""),
        "xargs" => options(
            &["-n", "-I", "-J", "-L", "-P", "-d", "-s", "-E", "-a"],
            "0oprtx",
            "iel",
        ),
        _ => return None,
    })
}

/// Whether this is `sudo -s`, `sudo -i`, their long forms or `doas -s`, which start
/// the user's shell. Only the options of `sudo` itself count, not those of `env -i` after it.
pub(super) fn runs_a_shell(before: &[String]) -> bool {
    (0..before.len()).any(|at| starts_a_shell(&before[at..]))
}

/// Whether `words` open with `sudo` or `doas` and one of its own options that starts a shell.
fn starts_a_shell(words: &[String]) -> bool {
    let Some((program, options)) = words.split_first() else {
        return false;
    };
    let program = name(program);
    let (letters, long): (&str, &[&str]) = match program {
        "sudo" => ("si", &["--shell", "--login"]),
        "doas" => ("s", &[]),
        _ => return false,
    };
    wrapper(program).is_some_and(|wrapper| {
        let mut options = options.iter();
        while let Some(word) = options.next().filter(|word| word.starts_with('-')) {
            let short = word.strip_prefix('-').filter(|rest| !rest.starts_with('-'));
            // Up to a letter that takes a value or is unknown, as `takes_next` reads it.
            let mut switches = short
                .unwrap_or_default()
                .chars()
                .take_while(|letter| wrapper.switches.contains(*letter));
            if long.contains(&word.as_str()) || switches.any(|letter| letters.contains(letter)) {
                return true;
            }
            if takes_next(word, &wrapper) {
                options.next();
            }
        }
        false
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
        let Some(wrapper) = wrapper(name(word)) else {
            break;
        };
        let mut operands = wrapper.operands;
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
                next += usize::from(takes_next(argument, &wrapper));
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
fn takes_next(option: &str, wrapper: &Wrapper) -> bool {
    if wrapper.valued.contains(&option) {
        return true;
    }
    let Some(letters) = option
        .strip_prefix('-')
        .filter(|rest| !rest.starts_with('-'))
    else {
        return false;
    };
    let mut letters = letters.chars();
    while let Some(letter) = letters.next() {
        if wrapper
            .valued
            .iter()
            .any(|one| one.strip_prefix('-') == Some(letter.encode_utf8(&mut [0; 4])))
        {
            return letters.next().is_none();
        }
        if wrapper.glued.contains(letter) || !wrapper.switches.contains(letter) {
            return false;
        }
    }
    false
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
