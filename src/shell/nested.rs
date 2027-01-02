//! The command lines a command hands to a shell: `bash -c`, `eval`, `env -S`,
//! `$(…)`, backticks, and what `echo` or `printf` feeds to `| sh`.

use super::invocation::{name, unwrap_wrappers};
use super::words::{basename, decode_ansi_c, pattern};
use crate::text;
use regex::{Captures, Regex};
use std::sync::LazyLock;

/// Shells that run the string after `-c`.
pub(super) const SHELLS: [&str; 9] = [
    "sh", "bash", "zsh", "dash", "ksh", "mksh", "ash", "fish", "su",
];

/// It runs what its operands print, as `eval "$(…)"` and `bash <(…)` do.
pub(super) fn runs_printed(program: &str) -> bool {
    matches!(program, "eval" | "source" | ".") || SHELLS.contains(&program)
}

/// It ends in a shell that reads the line from its input, so not in `sh -c`.
pub(super) fn pipes_to_shell(pipeline: &str) -> bool {
    static PIPE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"\|\s*(?:sudo\s+)?(?:/\S*/)?(?:ba|z|k|da)?sh(?:$|[^0-9A-Za-z_\s]|\s+(?:$|[^\s-]|-(?:$|[^c])))",
        )
    });
    PIPE.is_match(pipeline)
}

/// The lines among the words of one command.
pub(super) fn in_words(words: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    let at = unwrap_wrappers(words).at;
    // `env -S` first, because the program is found by stepping over it.
    if let Some(env) = words.iter().position(|word| basename(word) == "env") {
        for i in env + 1..at {
            let word = &words[i];
            // `-S` can follow other letters, as in `-iS`.
            let short = word
                .strip_prefix('-')
                .filter(|letters| !letters.starts_with('-'));
            if let Some(rest) = word.strip_prefix("--split-string") {
                match rest.strip_prefix('=') {
                    Some(line) => lines.push(line.to_owned()),
                    None if rest.is_empty() => lines.extend(words.get(i + 1).cloned()),
                    None => {}
                }
            } else if let Some((_, rest)) = short.and_then(|letters| letters.split_once('S')) {
                match rest {
                    "" => lines.extend(words.get(i + 1).cloned()),
                    line => lines.push(line.to_owned()),
                }
            }
        }
    }
    let Some((program, args)) = words[at..].split_first() else {
        return lines;
    };
    match name(program) {
        "eval" => lines.push(args.join(" ")),
        // `trap 'code' EXIT`
        "trap" => {
            let args = args.strip_prefix(&["--".to_owned()]).unwrap_or(args);
            if args.len() > 1 && !args[0].starts_with('-') {
                lines.push(args[0].clone());
            }
        }
        // `find . -exec sh -c '…' \;`
        "find" => lines.extend(run_by_find(args).flat_map(|command| in_words(&command))),
        shell if SHELLS.contains(&shell) => {
            let takes_line = |word: &String| {
                word.strip_prefix('-').is_some_and(|letters| {
                    letters.contains('c') && letters.bytes().all(|b| b.is_ascii_alphabetic())
                })
            };
            if let Some(flag) = args.iter().position(takes_line) {
                lines.extend(first_operand(&args[flag + 1..]).cloned());
            }
        }
        _ => {}
    }
    lines
}

/// The words of each command that `find` runs with `-exec` and its like.
pub(super) fn run_by_find(args: &[String]) -> impl Iterator<Item = Vec<String>> {
    let mut rest = args.iter();
    std::iter::from_fn(move || {
        rest.find(|word| ["-exec", "-execdir", "-ok", "-okdir"].contains(&&***word))?;
        let command = rest.by_ref();
        let command = command.take_while(|word| !matches!(word.as_str(), ";" | "+"));
        Some(command.cloned().collect())
    })
}

/// The first word of `args` that is not a shell option, such as `'…'` in `bash -c -e '…'`.
fn first_operand(args: &[String]) -> Option<&String> {
    let mut args = args.iter();
    while let Some(word) = args.next() {
        match word.as_str() {
            "--" => return args.next(),
            "-o" | "+o" | "-O" | "+O" | "--rcfile" | "--init-file" => {
                args.next();
            }
            option if option.len() > 1 && option.starts_with(['-', '+']) => {}
            _ => return Some(word),
        }
    }
    None
}

/// What `$(…)` and backticks run, with one more level of parentheses inside.
///
/// Not in single quotes, where the shell runs nothing: `git commit -m
/// 'note: $(…)'` is text.
pub(super) fn substitutions(command: &str) -> Vec<String> {
    static CODE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"\$\(((?:[^()]|\([^()]*\))*)\)|`([^`]*)`"));
    let masked = blank_single_quotes(command);
    let found = CODE.captures_iter(&masked);
    let code = found.filter_map(|found| found.get(1).or(found.get(2)));
    code.map(|code| command[code.range()].to_owned()).collect()
}

/// `command` with spaces for every `'…'` and `$'…'`, each place kept.
fn blank_single_quotes(command: &str) -> String {
    #[derive(PartialEq)]
    enum Quote {
        None,
        Double,
        Single { escapes: bool },
    }
    let mut masked = String::with_capacity(command.len());
    let mut quote = Quote::None;
    let mut chars = command.chars().peekable();
    let blank =
        |masked: &mut String, c: char| masked.extend(std::iter::repeat_n(' ', c.len_utf8()));
    while let Some(c) = chars.next() {
        if let Quote::Single { escapes } = quote {
            blank(&mut masked, c);
            if c == '\\' && escapes {
                if let Some(next) = chars.next() {
                    blank(&mut masked, next);
                }
            } else if c == '\'' {
                quote = Quote::None;
            }
            continue;
        }
        match c {
            '\\' => {
                masked.push(c);
                masked.extend(chars.next());
                continue;
            }
            '$' if quote == Quote::None && chars.peek() == Some(&'\'') => {
                chars.next();
                masked.push_str("  ");
                quote = Quote::Single { escapes: true };
                continue;
            }
            '\'' if quote == Quote::None => {
                masked.push(' ');
                quote = Quote::Single { escapes: false };
                continue;
            }
            '"' if quote == Quote::Double => quote = Quote::None,
            '"' => quote = Quote::Double,
            _ => {}
        }
        masked.push(c);
    }
    masked
}

/// What `echo` writes. Only the words before its text are options, and it writes
/// a `--` instead of skipping it.
pub(super) fn echo(args: &[String]) -> String {
    let is_option = |word: &&String| {
        word.strip_prefix('-').is_some_and(|letters| {
            !letters.is_empty() && letters.bytes().all(|b| b"neE".contains(&b))
        })
    };
    let options = args.iter().take_while(is_option).count();
    let (options, words) = args.split_at(options);
    let mut switches = options.iter().flat_map(|word| word.chars());
    let decodes = switches.rfind(|c| matches!(c, 'e' | 'E')) == Some('e');
    let text = words.join(" ");
    match decodes {
        true => decode_ansi_c(&text, true),
        false => text,
    }
}

/// What `printf` writes, until that is longer than `chars`.
///
/// It has to be what the shell would get. A line it would not get is a false
/// deny, and a line missing here is a write nobody checks.
pub(super) fn printf(args: &[String], chars: usize) -> String {
    static DIRECTIVE: LazyLock<Regex> = LazyLock::new(|| pattern(r"%[-+ #0-9.*]*[a-zA-Z%]"));
    let args = match args {
        [first, rest @ ..] if first == "--" => rest,
        args => args,
    };
    let Some((format, operands)) = args.split_first() else {
        return String::new();
    };
    // Directives are found in the decoded format, so `\x25s` counts as one where
    // bash writes `%s`. That reads too much, which ADR-0005 prefers.
    let format = decode_ansi_c(format, false);
    let takes = |directive: &str| match directive.ends_with('%') {
        true => 0,
        false => 1 + directive.matches('*').count(),
    };
    let per_pass: usize = DIRECTIVE
        .find_iter(&format)
        .map(|d| takes(d.as_str()))
        .sum();
    // Without a directive it ignores its operands.
    if per_pass == 0 {
        return format;
    }
    let mut out = String::new();
    let mut length = 0;
    // Counted in passes, because the output can stay empty and never end.
    for pass in 0..operands.len().div_ceil(per_pass).max(1) {
        let mut next = pass * per_pass;
        let written = DIRECTIVE.replace_all(&format, |directive: &Captures| {
            let directive = &directive[0];
            next += takes(directive);
            let operand = next.checked_sub(1).and_then(|at| operands.get(at));
            fill(directive, operand.map_or("", String::as_str))
        });
        length += text::length(&written);
        out.push_str(&written);
        if length > chars {
            break;
        }
    }
    out
}

/// What one directive writes for its operand.
fn fill(directive: &str, operand: &str) -> String {
    match directive.chars().next_back() {
        Some('%') => "%".to_owned(),
        Some('b') => decode_ansi_c(operand, true),
        // A number or one character cannot carry a path.
        Some('d' | 'i' | 'o' | 'u' | 'x' | 'X' | 'e' | 'E' | 'f' | 'g' | 'G' | 'a' | 'A') => {
            String::new()
        }
        Some('c') => operand.chars().take(1).collect(),
        // One quoted word, so it cannot split a command. bash quotes `*` and `~`
        // too, and reading those as live errs towards more targets.
        Some('q') => {
            let mut quoted = String::new();
            for c in operand.chars() {
                if text::is_space(c) || "\"'\\$`;&|<>()".contains(c) {
                    quoted.push('\\');
                }
                quoted.push(c);
            }
            quoted
        }
        _ => operand.to_owned(),
    }
}
