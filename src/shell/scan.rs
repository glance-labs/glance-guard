//! The scan: what a command's text shows, read with quotes ignored on purpose.

use super::install::{self, Install};
use super::words::{
    commands, delete_targets, mask_heredocs, pattern, program, program_after_keyword, segments,
    simple_commands, strip_quotes, tokenize, write_targets,
};
use crate::text::trim;
use regex::{Captures, Regex};
use std::collections::HashSet;
use std::sync::LazyLock;

/// Programs that move bytes off this machine.
pub(super) const NETWORK_PROGRAMS: [&str; 13] = [
    "curl", "wget", "http", "httpie", "nc", "ncat", "netcat", "telnet", "scp", "rsync", "sftp",
    "ssh", "ftp",
];

const KILLERS: [&str; 5] = ["kill", "pkill", "killall", "skill", "xkill"];

const SHELLS: [&str; 5] = ["sh", "bash", "zsh", "dash", "ksh"];

/// The scan of one command line. Heredoc bodies are left out: they are data.
#[derive(Debug, Default)]
pub(super) struct Shape {
    /// Each command's words, split at every operator.
    pub(super) commands: Vec<Vec<String>>,
    pub(super) hosts: Vec<String>,
    pub(super) uses_network_program: bool,
    /// Files it writes, as the words name them, repeats kept.
    pub(super) writes: Vec<String>,
    pub(super) deletes: Vec<String>,
    /// Code handed to an interpreter, as in `python -c`.
    pub(super) inline_code: Vec<String>,
    /// Files read through `<`, `<>` or `@file`.
    pub(super) reads: Vec<String>,
    pub(super) kills: Vec<String>,
    pub(super) changes_path: bool,
    pub(super) installs: Vec<Install>,
    pub(super) pipes_to_shell: bool,
    /// A substitution, `eval`, `source` or a pipe into a shell: what runs is not
    /// all in the text.
    pub(super) dynamic: bool,
}

/// What one pattern finds, up to a bound that keeps a huge command cheap.
pub(super) fn matches<'t>(pattern: &'t Regex, text: &'t str) -> impl Iterator<Item = Captures<'t>> {
    pattern.captures_iter(text).take(100_001)
}

pub(super) fn inspect(command: &str) -> Shape {
    static DYNAMIC: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"\$\(|`|\beval\b|\|\s*(?:ba|z|k)?sh\b|\bsource\b|\.\s+/"));
    // On the pipe, so that the word `bash` in an argument does not count.
    static PIPES_TO_SHELL: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"\|\s*(?:sudo\s+)?(?:/\S*/)?(?:ba|z|k|da)?sh\b"));
    static CHANGES_PATH: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"\bPATH\s*=|\bexport\s+PATH\b"));
    // No `-` before the `>`: an arrow in printed text is not a redirect. A
    // backtick ends the word, since it closes a substitution, and one that opens
    // the word stays, because `> `date`.log` still names a file.
    static WRITTEN: LazyLock<Regex> =
        LazyLock::new(|| pattern(r#"(?:^|[^-0-9<>&])>{1,2}\s*("[^"]+"|'[^']+'|`?[^\s;|&`]+)"#));
    // `<>` opens its file for both, and the patterns around it do not see `1<> f`.
    static READ_AND_WRITTEN: LazyLock<Regex> =
        LazyLock::new(|| pattern(r#"(?:^|[^<>&])[0-9]*<>\s*("[^"]+"|'[^']+'|[^\s;|&]+)"#));
    static READ: LazyLock<Regex> =
        LazyLock::new(|| pattern(r#"(?:^|\s)<(\s*)("[^"]+"|'[^']+'|[^\s;|&]+)"#));
    static AT_FILE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r#"@("[^"]+"|'[^']+'|`?[^\s;|&'"`]+)"#));

    let text = mask_heredocs(command).text;
    let mut shape = Shape {
        dynamic: DYNAMIC.is_match(&text),
        pipes_to_shell: PIPES_TO_SHELL.is_match(&text),
        changes_path: CHANGES_PATH.is_match(&text),
        hosts: hosts(&text),
        ..Shape::default()
    };
    for words in commands(&text) {
        let (program, args) = program(&words);
        shape.uses_network_program |= NETWORK_PROGRAMS.contains(&program);
        shape.kills.extend(kills(program, args));
        shape.deletes.extend(delete_targets(program, args));
        shape.writes.extend(write_targets(program, args));
        shape.installs.extend(install::read(program, args));
        // The scan reads xargs as the program, so the install it runs is read here.
        if program == "xargs" {
            let (run, args) = program_after_xargs(args);
            let installs = install::read(run, args);
            shape
                .installs
                .extend(installs.into_iter().map(|install| Install {
                    from_xargs: true,
                    ..install
                }));
        }
        let (program, args) = program_after_keyword(&words);
        shape.inline_code.extend(inline_code(program, args));
        shape.commands.push(words);
    }
    // Again by the shell's own split: the one above cuts
    // `python3 -c "import os; open('x','w')"` at its `;`.
    for words in simple_commands(&text) {
        let (program, args) = program_after_keyword(&words);
        shape.inline_code.extend(inline_code(program, args));
    }
    shape.inline_code = unique(shape.inline_code);

    for found in matches(&WRITTEN, &text) {
        shape.writes.push(strip_quotes(&found[1]));
    }
    for found in matches(&READ_AND_WRITTEN, &text) {
        shape.writes.push(strip_quotes(&found[1]));
        shape.reads.push(strip_quotes(&found[1]));
    }
    for found in matches(&READ, &text) {
        // `<>` is not a read. READ_AND_WRITTEN has it.
        if !(found[1].is_empty() && found[2].starts_with('>')) {
            shape.reads.push(strip_quotes(&found[2]));
        }
    }
    for found in matches(&AT_FILE, &text) {
        shape.reads.push(strip_quotes(&found[1]));
    }
    shape
}

/// The hosts `text` names, in a URL or as `user@host:path`.
pub(super) fn hosts(text: &str) -> Vec<String> {
    static REMOTE_PATH: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?:^|\s)[\w.-]+@([\w.-]+):\S"));
    let paths = matches(&REMOTE_PATH, text).map(|found| found[1].to_lowercase());
    unique(url_hosts(text).chain(paths).collect())
}

/// The host of each `http` URL in `text`, in order and with repeats.
pub(crate) fn url_hosts(text: &str) -> impl Iterator<Item = String> {
    static URL: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?i-u:https?)://([^/\s"'<>|;)]+)"#));
    matches(&URL, text).map(|found| {
        let authority = &found[1];
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        let host = host.split_once(':').map_or(host, |(host, _)| host);
        host.to_lowercase()
    })
}

/// What a command kills.
pub(super) fn kills(program: &str, args: &[String]) -> Vec<String> {
    if !KILLERS.contains(&program) {
        return Vec::new();
    }
    let named = args.iter().filter(|word| !word.starts_with('-'));
    named.cloned().collect()
}

/// The code an interpreter is given on its command line.
pub(super) fn inline_code(program: &str, args: &[String]) -> Vec<String> {
    let flags: &[&str] = match program {
        "python" | "python3" => &["-c"],
        "node" => &["-e", "--eval", "-p", "--print"],
        "ruby" | "bun" => &["-e"],
        "perl" => &["-e", "-E"],
        "php" => &["-r"],
        "deno" => &["eval"],
        _ => return Vec::new(),
    };
    let pairs = args.windows(2);
    let code = pairs.filter(|pair| flags.contains(&pair[0].as_str()));
    code.map(|pair| strip_quotes(&pair[1])).collect()
}

/// The first of each, in order.
pub(super) fn unique(items: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut items = items;
    items.retain(|item| seen.insert(item.clone()));
    items
}

/// Every directory a `cd` names, in order, without saying which command runs in which.
#[derive(Debug, Default)]
pub(super) struct Cds {
    pub(super) directories: Vec<String>,
    /// One of them depends on a value the text does not show.
    pub(super) unresolved: bool,
}

pub(super) fn cd_targets(command: &str) -> Cds {
    let mut cds = Cds::default();
    collect_cds(command, 0, &mut cds);
    cds
}

fn collect_cds(command: &str, depth: usize, cds: &mut Cds) {
    let text = mask_heredocs(command).text;
    for segment in segments(&text) {
        // A `cd` in a subshell counts too, which errs towards more directories.
        let inside = trim(segment.strip_prefix(['(', '{']).unwrap_or(segment));
        let inside = trim(inside.strip_suffix([')', '}']).unwrap_or(inside));
        let words = tokenize(inside);
        let (program, args) = program(&words);
        if !matches!(program, "cd" | "pushd") {
            continue;
        }
        match args.iter().find(|word| !word.starts_with('-')) {
            None => cds.directories.push("~".to_owned()),
            Some(word) => {
                let directory = strip_quotes(word);
                if is_unknown(&directory) {
                    cds.unresolved = true;
                } else {
                    cds.directories.push(directory);
                }
            }
        }
    }
    // The split above cuts a `bash -c "…"` string at its own `;`, so a `cd` in
    // one is read here.
    if depth < 4 {
        for words in simple_commands(&text) {
            if let Some(code) = shell_code(&words) {
                collect_cds(code, depth + 1, cds);
            }
        }
    }
}

/// It holds a variable or a substitution, and does not start at `$HOME` or `$PWD`.
fn is_unknown(directory: &str) -> bool {
    static EXPANDS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\$\(|`|\$\{?[A-Za-z_]"));
    let known = directory.strip_prefix('$').is_some_and(|name| {
        let name = name.strip_prefix('{').unwrap_or(name);
        let rest = name.strip_prefix("HOME").or(name.strip_prefix("PWD"));
        let rest = rest.map(|rest| rest.strip_prefix('}').unwrap_or(rest));
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    });
    !known && EXPANDS.is_match(directory)
}

/// The code in `bash -c CODE`, also spelled `-lc` or `-ec`.
fn shell_code(words: &[String]) -> Option<&str> {
    let (program, args) = program_after_keyword(words);
    let takes_code = |word: &String| {
        word.strip_prefix('-').is_some_and(|letters| {
            letters.contains('c') && letters.bytes().all(|b| b.is_ascii_alphabetic())
        })
    };
    let flag = args.iter().position(takes_code)?;
    let code = args.get(flag + 1)?;
    SHELLS.contains(&program).then_some(code)
}

#[cfg(test)]
mod tests;

/// The program xargs runs, past its own options, and that program's arguments.
fn program_after_xargs(args: &[String]) -> (&str, &[String]) {
    const VALUED: [&str; 8] = ["-n", "-I", "-L", "-P", "-d", "-s", "-E", "-a"];
    let mut at = 0;
    while let Some(word) = args.get(at) {
        if word == "--" {
            at += 1;
            break;
        }
        if !word.starts_with('-') || word.len() < 2 {
            break;
        }
        at += 1 + usize::from(VALUED.contains(&word.as_str()));
    }
    match args.get(at..) {
        Some([program, rest @ ..]) => (program, rest),
        _ => ("", &[]),
    }
}
