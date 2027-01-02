//! Finds the program a command runs behind `sudo`, `env` and the like.

use super::tree::download;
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
    /// `xargs` runs it, so its input becomes arguments.
    pub(crate) from_xargs: bool,
    /// A shell reads its input as code: the one `sudo -s` starts, or `sh -c` behind
    /// `xargs`, whose code is the input.
    pub(crate) starts_a_shell: bool,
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
        let unwrapped = unwrap_wrappers(&words);
        let mut args = words.split_off(unwrapped.at);
        let program = match args.is_empty() {
            true => String::new(),
            false => args.remove(0),
        };
        Self {
            before: words,
            program,
            args,
            from_xargs: unwrapped.from_xargs,
            starts_a_shell: unwrapped.starts_a_shell,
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
    /// Options that start the user's shell, which then reads its input.
    shell_options: &'static [&'static str],
    /// Options whose value is the directory the command runs in.
    dir_options: &'static [&'static str],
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
        shell_options: &[],
        dir_options: &[],
    }
}

fn wrapper(name: &str) -> Option<Wrapper> {
    Some(match name {
        "sudo" => Wrapper {
            shell_options: &["-s", "-i", "--shell", "--login"],
            dir_options: &["-D", "--chdir"],
            ..options(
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
                "AbBEeHiKklNnPSsVv",
                "h",
            )
        },
        "doas" => Wrapper {
            shell_options: &["-s"],
            ..options(&["-u", "-C", "-a"], "nsL", "")
        },
        "env" => Wrapper {
            dir_options: &["-C", "--chdir"],
            ..options(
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
            )
        },
        "command" | "builtin" | "busybox" | "nohup" => options(&[], "", ""),
        "time" => options(&["-f", "-o", "--format", "--output"], "apqv", ""),
        "exec" => options(&["-a"], "", ""),
        "nice" => options(&["-n", "--adjustment"], "", ""),
        "timeout" => Wrapper {
            operands: 1,
            ..options(&["-s", "--signal", "-k", "--kill-after"], "", "")
        },
        "sshpass" => options(&["-p", "-f", "-d", "-P"], "hvV", "e"),
        "stdbuf" => options(&["-i", "-o", "-e"], "", ""),
        "watch" => options(
            &["-n", "--interval", "-q", "--equexit", "-s", "--shotsdir"],
            "bcCefgprtwx",
            "d",
        ),
        "caffeinate" => options(&["-t", "-w"], "", ""),
        "xargs" => options(
            &[
                "-n",
                "-I",
                "-J",
                "-L",
                "-P",
                "-R",
                "-S",
                "-d",
                "-s",
                "-E",
                "-a",
                "--max-args",
                "--max-procs",
                "--max-chars",
                "--delimiter",
                "--arg-file",
                "--process-slot-var",
            ],
            "0oprtx",
            "iel",
        ),
        _ => return None,
    })
}

/// What the wrappers before a program say about it.
pub(super) struct Unwrapped {
    /// Where the program stands in the words, or their number when there is none.
    pub(super) at: usize,
    /// `xargs` runs it, which hands its input over as arguments.
    pub(super) from_xargs: bool,
    /// A shell reads its input as code: the one `sudo -s` starts, or `sh -c` behind
    /// `xargs`, whose code is the input.
    pub(super) starts_a_shell: bool,
    /// A wrapper other than `command`, `builtin` or `exec` runs it in a process of
    /// its own, which cannot change this shell's variables.
    pub(super) in_child: bool,
    /// Where the wrappers move before they run it, in order, as `env -C dir` does.
    pub(super) dir_words: Vec<DirWord>,
}

/// The word that names a directory a wrapper moves to.
#[derive(Clone, Copy)]
pub(super) struct DirWord {
    /// Its place among the words.
    pub(super) word: usize,
    /// Where the directory starts in it: past the option when the value is glued
    /// to it, as in `--chdir=dir`.
    pub(super) value_from: usize,
}

/// Steps over the assignments and wrappers before the program. `sudo -u xargs` names a
/// user, not a wrapper.
pub(super) fn unwrap_wrappers(words: &[String]) -> Unwrapped {
    let mut starts_a_shell = false;
    let mut at = 0;
    let mut from_xargs = false;
    let mut in_child = false;
    let mut dir_words = Vec::new();
    while let Some(word) = words.get(at) {
        if is_assignment(word) {
            at += 1;
            continue;
        }
        let program = name(word);
        let Some(wrapper) = wrapper(program) else {
            break;
        };
        from_xargs |= program == "xargs";
        in_child |= !matches!(program, "command" | "builtin" | "exec");
        let mut shell = false;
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
                    return Unwrapped {
                        at,
                        from_xargs,
                        starts_a_shell: false,
                        in_child,
                        dir_words,
                    };
                }
                shell |= option_starts_a_shell(argument, &wrapper);
                dir_words.extend(dir_word(argument, next, &wrapper));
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
        // Only the last one's shell reads the input: `sudo -s env` runs `env` in it.
        starts_a_shell = shell;
    }
    if let Some(program) = words.get(at) {
        // `sudo -s ls` runs `ls`, not its input. `xargs sh -c` runs the first word of it.
        starts_a_shell = from_xargs && download::lacks_code(name(program), &words[at + 1..]);
    }
    Unwrapped {
        at,
        from_xargs,
        starts_a_shell,
        in_child,
        dir_words,
    }
}

/// The word that names the directory, when `option`, the word at `at`, is one of
/// the wrapper's `dir_options`.
fn dir_word(option: &str, at: usize, wrapper: &Wrapper) -> Option<DirWord> {
    let glued = |value_from| DirWord {
        word: at,
        value_from,
    };
    let the_next = DirWord {
        word: at + 1,
        value_from: 0,
    };
    for long in wrapper.dir_options.iter().filter(|it| it.starts_with("--")) {
        if option == *long {
            return Some(the_next);
        }
        if option
            .strip_prefix(long)
            .is_some_and(|rest| rest.starts_with('='))
        {
            return Some(glued(long.len() + 1));
        }
    }
    for (i, letter) in letters(option)?.char_indices() {
        if names_letter(wrapper.dir_options, letter) {
            let value_from = i + 2;
            return Some(match value_from == option.len() {
                true => the_next,
                false => glued(value_from),
            });
        }
        if takes_value(letter, wrapper) || !wrapper.switches.contains(letter) {
            return None;
        }
    }
    None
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
    let letters = letters(option).unwrap_or_default();
    for (at, letter) in letters.char_indices() {
        if names_letter(wrapper.valued, letter) {
            return at + 1 == letters.len();
        }
        if wrapper.glued.contains(letter) || !wrapper.switches.contains(letter) {
            return false;
        }
    }
    false
}

/// Whether `option` starts the wrapper's shell, also among other letters as in `-Es`.
/// A letter that takes a value ends them, so `-usis` names the user `sis`.
fn option_starts_a_shell(option: &str, wrapper: &Wrapper) -> bool {
    if wrapper.shell_options.contains(&option) {
        return true;
    }
    let mut switches = letters(option)
        .unwrap_or_default()
        .chars()
        .take_while(|letter| !takes_value(*letter, wrapper));
    switches.any(|letter| names_letter(wrapper.shell_options, letter))
}

/// The letters of a short option, as `Es` in `-Es`. They follow the program's own option
/// syntax, not bash's, so shuck has no node for them.
fn letters(option: &str) -> Option<&str> {
    option
        .strip_prefix('-')
        .filter(|rest| !rest.starts_with('-'))
}

/// Whether `letter` takes the rest of its word, or the next word, as its value.
fn takes_value(letter: char, wrapper: &Wrapper) -> bool {
    names_letter(wrapper.valued, letter) || wrapper.glued.contains(letter)
}

/// Whether `options` holds the one-letter option `-letter`.
fn names_letter(options: &[&str], letter: char) -> bool {
    options
        .iter()
        .any(|one| one.strip_prefix('-') == Some(letter.encode_utf8(&mut [0; 4])))
}

/// `-v` or `-V`, also behind other letters.
fn looks_up(option: &str) -> bool {
    letters(option).is_some_and(|letters| {
        letters
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .any(|c| matches!(c, 'v' | 'V'))
    })
}

#[cfg(test)]
mod tests;
