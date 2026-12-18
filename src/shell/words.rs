//! Words: splitting a command line into them, undoing quotes, and which of a
//! program's arguments are files it writes or deletes.
//!
//! Two splits live here. [`commands`] cuts at every operator, even a quoted one,
//! because what a quoted string does depends on the program that receives it.
//! [`simple_commands`] cuts only outside quotes. Neither is a shell: a word
//! keeps its variables and globs as written.

use super::tree;
use crate::text::trim;
pub(super) use crate::text::{ends_line, pattern};
use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

static OPERATOR: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*(?:\|\||&&|\||;|\n)\s*"));
/// Every operator except the single `|`, which keeps two commands in one pipeline.
static PIPELINE_BREAK: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*(?:\|\||&&|;|\n)\s*"));

/// Command words that run the next word as the command.
pub(super) const WRAPPERS: [&str; 6] = ["sudo", "env", "nohup", "command", "builtin", "exec"];

/// Words that can open a line before the command: `if python3 -c …`, `{ node -e …; }`.
pub(super) const KEYWORDS: [&str; 10] = [
    "{", "!", "if", "then", "elif", "else", "while", "until", "do", "time",
];

pub(super) fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        // `X+=1` appends to `X`.
        let name = name.strip_suffix('+').unwrap_or(name);
        !name.starts_with(|c: char| c.is_ascii_digit())
            && !name.is_empty()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

fn is_prefix(word: &str) -> bool {
    is_assignment(word) || WRAPPERS.contains(&word)
}

fn split_after(words: &[String], skip: impl Fn(&str) -> bool) -> (&str, &[String]) {
    let start = words.iter().take_while(|word| skip(word)).count();
    match words[start..].split_first() {
        Some((program, args)) => (basename(program), args),
        None => ("", &[]),
    }
}

/// The program a command runs, without its directory, and its arguments.
pub(super) fn program(words: &[String]) -> (&str, &[String]) {
    split_after(words, is_prefix)
}

/// The same, past a keyword such as `if` too.
pub(super) fn program_after_keyword(words: &[String]) -> (&str, &[String]) {
    split_after(words, |word| is_prefix(word) || KEYWORDS.contains(&word))
}

/// The commands of `text`, split at every operator, quoted or not.
pub(super) fn commands(text: &str) -> impl Iterator<Item = Vec<String>> {
    segments(text)
        .map(tokenize)
        .filter(|words| !words.is_empty())
}

pub(super) fn segments(text: &str) -> impl Iterator<Item = &str> {
    OPERATOR
        .split(text)
        .map(trim)
        .filter(|part| !part.is_empty())
}

/// A command with each heredoc body blanked, because a body is data.
pub(super) struct Masked {
    pub(super) text: String,
    bodies: Vec<Body>,
}

/// One body: where it is in the command and in the masked text. It starts at the
/// line break that opens it, so that break does not end the command that sends it.
struct Body {
    raw: Range<usize>,
    masked: Range<usize>,
}

/// Blanks heredoc bodies, keeping their line breaks and their length in UTF-16 units.
pub(super) fn mask_heredocs(command: &str) -> Masked {
    let mut found = possible_bodies(command);
    // `<<x` can also be a part of `<<<x`, of a comment or of a string, so where
    // the command parses, only what the parser takes for a body too is blanked.
    if !found.is_empty()
        && let Some(parsed) = tree::bodies(command)
    {
        found = in_both(&found, &parsed);
    }
    blank(command, &found)
}

/// The same for all that looks like a heredoc, whatever the parser makes of it.
pub(super) fn mask_possible_heredocs(command: &str) -> Masked {
    blank(command, &possible_bodies(command))
}

fn possible_bodies(command: &str) -> Vec<Range<usize>> {
    static OPENER: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r#"<<-?\s*(?:"([A-Za-z_]\w*)"|'([A-Za-z_]\w*)'|\\?([A-Za-z_]\w*))"#)
    });
    let mut bodies = Vec::new();
    let mut from = 0;
    // The bound keeps a command made of unfinished openers cheap.
    for _ in 0..1000 {
        let Some(opener) = OPENER.captures_at(command, from) else {
            break;
        };
        let start = opener.get_match().start();
        let end = opener.get_match().end();
        let Some(line) = command[end..].find('\n').map(|at| end + at) else {
            break;
        };
        let line_start = command[..start].rfind('\n').map_or(0, |at| at + 1);
        if in_comment(&command[line_start..start]) {
            from = line + 1;
            continue;
        }
        let delimiter = opener.iter().skip(1).flatten().next();
        let body = line + 1;
        from = body + terminator(&command[body..], delimiter.map_or("", |d| d.as_str()));
        bodies.push(body..from);
    }
    bodies
}

/// Whether `prefix` (the part of one line before an opener) already entered a
/// `#` comment outside quotes.
fn in_comment(prefix: &str) -> bool {
    let bytes = prefix.as_bytes();
    let mut single = false;
    let mut double = false;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if !single => {
                i += 2;
                continue;
            }
            b'\'' if !double => single = !single,
            b'"' if !single => double = !double,
            b'#' if !single && !double => {
                let starts_word = i == 0 || b" \t;&|()<>".contains(&bytes[i - 1]);
                if starts_word {
                    return true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

/// The parts of `found` that are in `parsed` too. Both are in order.
fn in_both(found: &[Range<usize>], parsed: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut both: Vec<Range<usize>> = Vec::new();
    let mut parsed = parsed.iter().peekable();
    for body in found {
        while let Some(one) = parsed.next_if(|one| one.start <= body.end) {
            let after = both.last().map_or(0, |last| last.end);
            let start = one.start.max(body.start).max(after);
            let end = one.end.min(body.end);
            if start < end || (start == end && start == body.start) {
                both.push(start..end);
            }
        }
    }
    both
}

fn blank(command: &str, bodies: &[Range<usize>]) -> Masked {
    let mut masked = Masked {
        text: String::with_capacity(command.len()),
        bodies: Vec::new(),
    };
    let mut copied = 0;
    for body in bodies {
        masked.text.push_str(&command[copied..body.start]);
        let start = masked.text.len() - 1;
        for c in command[body.clone()].chars() {
            let blank = if c == '\n' {
                "\n"
            } else {
                &"  "[..c.len_utf16()]
            };
            masked.text.push_str(blank);
        }
        masked.bodies.push(Body {
            raw: body.start - 1..body.end,
            masked: start..masked.text.len(),
        });
        copied = body.end;
    }
    masked.text.push_str(&command[copied..]);
    masked
}

/// Where the line that holds only `delimiter` starts, or the end of `text`.
fn terminator(text: &str, delimiter: &str) -> usize {
    let mut start = 0;
    for line in text.split_inclusive(ends_line) {
        let words = line.strip_suffix(ends_line).unwrap_or(line);
        if words.trim_matches([' ', '\t']) == delimiter {
            return start;
        }
        start += line.len();
    }
    text.len()
}

/// Commands joined by `|`, which is as far as data flows on its own.
pub(super) struct Pipeline<'m, 'c> {
    /// What to parse: heredoc bodies blanked.
    pub(super) masked: &'m str,
    /// What it carries: the same span of the command, bodies included.
    pub(super) raw: &'c str,
}

impl Masked {
    /// The pipelines of `command`, the text this was made from.
    pub(super) fn pipelines<'m, 'c>(&'m self, command: &'c str) -> Vec<Pipeline<'m, 'c>> {
        // The last body that starts at or before a position in the masked text.
        let body = |at: usize| {
            let next = self.bodies.partition_point(|body| body.masked.start <= at);
            self.bodies[..next].last()
        };
        // Never called for a position inside a body.
        let raw = |at: usize| body(at).map_or(at, |b| b.raw.end + (at - b.masked.end));
        let mut pipelines = Vec::new();
        let mut push = |start: usize, end: usize| {
            let masked = trim(&self.text[start..end]);
            if !masked.is_empty() {
                let raw = &command[raw(start)..raw(end)];
                pipelines.push(Pipeline { masked, raw });
            }
        };
        let mut start = 0;
        for found in PIPELINE_BREAK.find_iter(&self.text).take(10_000) {
            if body(found.start()).is_some_and(|b| b.masked.contains(&found.start())) {
                continue;
            }
            push(start, found.start());
            start = found.end();
        }
        push(start, self.text.len());
        pipelines
    }
}

/// Decodes the escapes of a `$'…'` string, which `printf` and `echo -e` share.
///
/// `zero_led`: octal is `\0` and up to three digits, as `echo -e` and a `%b`
/// operand read it. Otherwise it is up to three digits. They differ on `\0012`.
pub(super) fn decode_ansi_c(text: &str, zero_led: bool) -> String {
    // UTF-16, because two `\u` escapes can spell the halves of one character.
    let mut units: Vec<u16> = Vec::new();
    let mut rest = text;
    while let Some((plain, escape)) = rest.split_once('\\') {
        units.extend(plain.encode_utf16());
        rest = escape;
        if let Some((code, length)) = numeric_escape(escape, zero_led) {
            rest = &escape[length..];
            match u16::try_from(code) {
                // A raw NUL has no place in a command the guard reports on.
                Ok(0) => {}
                Ok(unit) => units.push(unit),
                // Past the last character of Unicode it stands for nothing.
                Err(_) => units.extend(char::from_u32(code).iter().flat_map(utf16)),
            }
            continue;
        }
        let Some(letter) = escape.chars().next().filter(|&c| !ends_line(c)) else {
            units.push(u16::from(b'\\'));
            continue;
        };
        rest = &escape[letter.len_utf8()..];
        let written = match letter {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'a' => '\u{7}',
            'b' => '\u{8}',
            'e' => '\u{1b}',
            'f' => '\u{c}',
            'v' => '\u{b}',
            other => other,
        };
        units.extend(utf16(&written));
    }
    units.extend(rest.encode_utf16());
    String::from_utf16_lossy(&units)
}

fn utf16(c: &char) -> impl Iterator<Item = u16> + use<> {
    let mut units = [0; 2];
    let length = c.encode_utf16(&mut units).len();
    units.into_iter().take(length)
}

/// The number an escape spells after its backslash, and how many bytes spell it.
fn numeric_escape(escape: &str, zero_led: bool) -> Option<(u32, usize)> {
    let (prefix, most, radix) = match escape.bytes().next()? {
        b'x' => (1, 2, 16),
        b'u' => (1, 4, 16),
        b'U' => (1, 8, 16),
        b'0' if zero_led => (1, 3, 8),
        b'0'..=b'7' if !zero_led => (0, 3, 8),
        _ => return None,
    };
    let digits = escape[prefix..].bytes().take(most);
    let digits = digits
        .take_while(|&b| char::from(b).is_digit(radix))
        .count();
    let end = prefix + digits;
    let code = u32::from_str_radix(&escape[prefix..end], radix).ok()?;
    Some((code, end))
}

/// Splits one command into words as the shell does, quotes undone.
pub(super) fn tokenize(segment: &str) -> Vec<String> {
    let mut words = Vec::new();
    // `None` between words: an empty pair of quotes is a word too.
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut chars = segment.chars().peekable();
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        if let ('\\', Some(next)) = (c, next)
            && quote != Some('\'')
        {
            // Inside double quotes a backslash escapes only these.
            if quote == Some('"') && !matches!(next, '"' | '\\' | '$' | '`') {
                word.get_or_insert_default().push(c);
                continue;
            }
            word.get_or_insert_default().push(next);
            chars.next();
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_some() {
            word.get_or_insert_default().push(c);
        } else if c == '$' && next == Some('\'') {
            chars.next();
            let mut code = String::new();
            while let Some(c) = chars.next().filter(|&c| c != '\'') {
                code.push(c);
                if c == '\\' {
                    code.extend(chars.next());
                }
            }
            word.get_or_insert_default()
                .push_str(&decode_ansi_c(&code, false));
        } else if matches!(c, '"' | '\'') {
            quote = Some(c);
            word.get_or_insert_default();
        } else if matches!(c, ' ' | '\t' | '\n' | '\r') {
            words.extend(word.take());
        } else {
            word.get_or_insert_default().push(c);
        }
    }
    words.extend(word);
    words
}

/// Each simple command in `text`, for reading the code handed to an interpreter.
///
/// Splits outside quotes, at `&`, `(` and `)` as well. An escape in `$'…'` stays
/// as its bare letter. `text` has its heredocs masked.
pub(super) fn simple_commands(text: &str) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    // `$` stands for a `$'…'` string.
    let mut quote = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        match (quote, c) {
            (Some('\''), '\'') | (Some('$'), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), _) => word.get_or_insert_default().push(c),
            (Some('$'), '\\') => word.get_or_insert_default().push(chars.next().unwrap_or(c)),
            // A comment, so that an apostrophe in it opens no quote.
            (None, '#') if word.is_none() => while chars.next_if(|&c| c != '\n').is_some() {},
            (None, '$') if next == Some('\'') => {
                chars.next();
                quote = Some('$');
                word.get_or_insert_default();
            }
            (None | Some('"'), '\\') if next.is_some() => {
                let Some(next) = chars.next() else { break };
                if quote.is_some() && !matches!(next, '"' | '\\' | '$' | '`' | '\n') {
                    word.get_or_insert_default().push(c);
                }
                // An escaped line break joins the lines.
                if next != '\n' {
                    word.get_or_insert_default().push(next);
                }
            }
            (None, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            // `&>f`, `>&2`, `>|f` and the `&>|f` of zsh.
            (None, '&' | '|')
                if (c == '&' && next == Some('>'))
                    || word.as_ref().is_some_and(|word| word.ends_with('>')) =>
            {
                word.get_or_insert_default().push(c);
            }
            (None, ';' | '|' | '&' | '\n' | '(' | ')') => {
                words.extend(word.take());
                if !words.is_empty() {
                    commands.push(std::mem::take(&mut words));
                }
            }
            (None, ' ' | '\t' | '\r') => words.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    if !words.is_empty() {
        commands.push(words);
    }
    commands
}

pub(super) fn strip_quotes(word: &str) -> String {
    let word = word.strip_prefix(['"', '\'']).unwrap_or(word);
    word.strip_suffix(['"', '\'']).unwrap_or(word).to_owned()
}

pub(super) fn basename(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// Programs that write every argument that is not a flag.
const WRITERS: [&str; 10] = [
    "tee", "ln", "dd", "truncate", "touch", "vim", "vi", "nano", "emacs", "ed",
];

const DELETERS: [&str; 6] = ["rm", "rmdir", "unlink", "shred", "srm", "trash"];

/// A program that writes its last operand and reads the rest.
///
/// The flags that take a value are listed per program, because the letters
/// disagree: `-t` is a directory for `cp` and a switch for `rsync`.
struct CopyTool {
    valued_letters: &'static str,
    valued_flags: &'static [&'static str],
    /// `-t` and `--target-directory` name the destination.
    target_directory: bool,
    /// `-d` creates every operand as a directory.
    makes_directories: bool,
}

const CP: CopyTool = CopyTool {
    valued_letters: "St",
    valued_flags: &["--suffix", "--target-directory"],
    target_directory: true,
    makes_directories: false,
};

const INSTALL: CopyTool = CopyTool {
    valued_letters: "BDNSTfghmot",
    valued_flags: &[
        "--group",
        "--mode",
        "--owner",
        "--suffix",
        "--target-directory",
    ],
    target_directory: true,
    makes_directories: true,
};

const RSYNC: CopyTool = CopyTool {
    valued_letters: "@BMTef",
    valued_flags: &[
        "--address",
        "--backup-dir",
        "--block-size",
        "--bwlimit",
        "--chmod",
        "--chown",
        "--compare-dest",
        "--compress-level",
        "--contimeout",
        "--copy-dest",
        "--exclude",
        "--exclude-from",
        "--files-from",
        "--filter",
        "--groupmap",
        "--iconv",
        "--include",
        "--include-from",
        "--link-dest",
        "--log-file",
        "--log-file-format",
        "--max-delete",
        "--max-size",
        "--min-size",
        "--modify-window",
        "--out-format",
        "--partial-dir",
        "--password-file",
        "--port",
        "--read-batch",
        "--remote-option",
        "--rsh",
        "--rsync-path",
        "--skip-compress",
        "--sockopts",
        "--suffix",
        "--temp-dir",
        "--timeout",
        "--usermap",
        "--write-batch",
        "--only-write-batch",
    ],
    target_directory: false,
    makes_directories: false,
};

const SCP: CopyTool = CopyTool {
    valued_letters: "DFJPSXcilo",
    valued_flags: &[],
    target_directory: false,
    makes_directories: false,
};

const DITTO: CopyTool = CopyTool {
    valued_letters: "",
    valued_flags: &["--arch", "--bom", "--zlibCompressionLevel"],
    target_directory: false,
    makes_directories: false,
};

fn copy_tool(program: &str) -> Option<&'static CopyTool> {
    Some(match program {
        "cp" | "mv" => &CP,
        "install" => &INSTALL,
        "rsync" => &RSYNC,
        "scp" => &SCP,
        "ditto" => &DITTO,
        _ => return None,
    })
}

/// The files `program` writes when run with `args`, beyond redirects.
/// `program` is a [`basename`].
pub(super) fn write_targets(program: &str, args: &[String]) -> Vec<String> {
    let mut targets = Vec::new();
    let operands = || args.iter().filter(|word| !word.starts_with('-'));
    if WRITERS.contains(&program) {
        targets.extend(operands().map(|word| strip_quotes(word)));
    }
    if program == "chmod" {
        targets.extend(chmod_targets(args));
    }
    if let Some(tool) = copy_tool(program) {
        let copy = read_copy(args, tool);
        match (copy.into, copy.sources.split_last()) {
            (Some(into), _) => targets.extend(files_in(into, &copy.sources)),
            (None, _) if copy.makes_directories => {
                targets.extend(copy.sources.iter().map(|word| (*word).to_owned()));
            }
            (None, Some((&into, sources))) if !sources.is_empty() => {
                if matches!(into, "." | "..") || into.ends_with('/') {
                    targets.extend(files_in(into, sources));
                } else {
                    targets.push(into.to_owned());
                }
            }
            _ => {}
        }
    }
    targets.extend(edited_in_place(program, args));
    targets.extend(unpacked_into(program, args));
    if program == "sed" && args.iter().any(|word| word.starts_with("-i")) {
        let script = |word: &str| ["s/", "s|", "s#"].iter().any(|s| word.starts_with(s));
        targets.extend(operands().filter(|w| !script(w)).map(|w| strip_quotes(w)));
    }
    targets
}

/// The file operands of `chmod`, skipping flags and the first mode operand.
fn chmod_targets(args: &[String]) -> Vec<String> {
    let mut targets = Vec::new();
    let mut have_mode = false;
    let mut only_operands = false;
    for word in args {
        if !only_operands && word == "--" {
            only_operands = true;
            continue;
        }
        if !only_operands && word.starts_with("--") {
            if word.starts_with("--reference=") {
                have_mode = true;
            }
            continue;
        }
        let is_flag = !only_operands
            && word.starts_with('-')
            && word.len() > 1
            && word[1..].chars().all(|c| "RfvchHLP".contains(c));
        if is_flag {
            continue;
        }
        if !have_mode {
            have_mode = true;
            continue;
        }
        targets.push(strip_quotes(word));
    }
    targets
}

/// The files `program` deletes when run with `args`. `program` is a [`basename`].
pub(super) fn delete_targets(program: &str, args: &[String]) -> Vec<String> {
    if DELETERS.contains(&program) {
        let operands = args.iter().filter(|word| !word.starts_with('-'));
        return operands.map(|word| strip_quotes(word)).collect();
    }
    if program != "mv" {
        return Vec::new();
    }
    // `mv` takes each source away.
    let Copy { into, sources, .. } = read_copy(args, &CP);
    let sources = match sources.split_last() {
        Some((_, rest)) if into.is_none() => rest,
        _ => &sources,
    };
    sources.iter().map(|word| (*word).to_owned()).collect()
}

struct Copy<'a> {
    /// The directory a flag names. Without one, the last of `sources` is the
    /// destination.
    into: Option<&'a str>,
    sources: Vec<&'a str>,
    makes_directories: bool,
}

fn read_copy<'a>(args: &'a [String], tool: &CopyTool) -> Copy<'a> {
    let mut copy = Copy {
        into: None,
        sources: Vec::new(),
        makes_directories: false,
    };
    let mut only_operands = false;
    let mut args = args.iter().map(String::as_str);
    while let Some(word) = args.next() {
        if only_operands || !word.starts_with('-') || word == "-" {
            copy.sources.push(word);
        } else if word == "--" {
            only_operands = true;
        } else if word.starts_with("--") {
            let (name, value) = match word.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None if tool.valued_flags.contains(&word) => (word, args.next()),
                None => (word, None),
            };
            if name == "--target-directory" && tool.target_directory {
                copy.into = value.or(copy.into);
            }
            copy.makes_directories |= name == "--directory" && tool.makes_directories;
        } else {
            // A letter with a value takes the rest of the cluster, or the next word.
            for (at, letter) in word.char_indices().skip(1) {
                copy.makes_directories |= letter == 'd' && tool.makes_directories;
                if !tool.valued_letters.contains(letter) {
                    continue;
                }
                let rest = Some(&word[at + letter.len_utf8()..]);
                let value = rest.filter(|rest| !rest.is_empty()).or_else(|| args.next());
                if letter == 't' && tool.target_directory {
                    copy.into = value.or(copy.into);
                }
                break;
            }
        }
    }
    if copy.makes_directories {
        copy.into = None;
    }
    copy
}

/// `directory`, and where each source lands in it.
fn files_in(directory: &str, sources: &[&str]) -> Vec<String> {
    // Each name repeats the directory, so a long one with many sources could
    // fill the memory. Past the bound, a glob stands for all of them.
    const MOST: usize = 64 * 1024 * 1024;
    let slash = if directory.ends_with('/') { "" } else { "/" };
    let mut files = vec![directory.to_owned()];
    if directory.len().saturating_mul(sources.len()) > MOST {
        files.push(format!("{directory}{slash}*"));
        return files;
    }
    let names = sources.iter().map(|s| basename(s.trim_end_matches('/')));
    let names = names.filter(|name| !matches!(*name, "" | "." | ".."));
    files.extend(names.map(|name| format!("{directory}{slash}{name}")));
    files
}

/// The files `perl -i` and `ruby -i` rewrite: the operands after the script.
fn edited_in_place(program: &str, args: &[String]) -> Vec<String> {
    // Letters that introduce the script, that take the rest of the cluster, that
    // may take the next word instead, and that optional digits follow (`-lpi`).
    let (script, valued, spaced, digits) = match program {
        "perl" => ("eE", "CDFIMdmx", "", "0l"),
        "ruby" => ("e", "CEFIKTWrx", "CEIr", "0"),
        _ => return Vec::new(),
    };
    let mut operands = Vec::new();
    let (mut in_place, mut has_script, mut only_operands) = (false, false, false);
    let mut args = args.iter();
    while let Some(word) = args.next() {
        if only_operands || !word.starts_with('-') || word == "-" {
            operands.push(word.clone());
            continue;
        }
        if word.starts_with("--") {
            only_operands = word == "--";
            continue;
        }
        let mut letters = word.chars().skip(1).peekable();
        while let Some(letter) = letters.next() {
            let last = letters.peek().is_none();
            if letter == 'i' {
                // The rest is a backup suffix: `-i.bak`.
                in_place = true;
                break;
            } else if script.contains(letter) {
                has_script = true;
                if last {
                    args.next();
                }
                break;
            } else if digits.contains(letter) {
                while letters.next_if(char::is_ascii_digit).is_some() {}
            } else if valued.contains(letter) {
                if last && spaced.contains(letter) {
                    args.next();
                }
                break;
            }
        }
    }
    if !in_place {
        return Vec::new();
    }
    operands.split_off(usize::from(!has_script).min(operands.len()))
}

/// The folder an `unzip` word sends the extraction to. `None` when the word
/// names none. `Some(None)` when the folder is the next word, as in `-d <dir>`
/// and `-od <dir>`. `Some(Some(dir))` when it is glued on, as in `-d<dir>`,
/// `-od<dir>` and `-do<dir>`, where the letters after `d` are the folder.
fn unzip_directory(word: &str) -> Option<Option<&str>> {
    let cluster = word.strip_prefix('-').filter(|c| !c.starts_with('-'))?;
    let at = cluster.find('d')?;
    let rest = &cluster[at + 1..];
    Some((!rest.is_empty()).then_some(rest))
}

/// The folder `unzip` unpacks into, as written. `None` when it only lists or
/// tests the archive.
pub(crate) fn unzip_destination(args: &[String]) -> Option<&str> {
    let mut directory = None;
    let mut args = args.iter();
    while let Some(word) = args.next() {
        if let Some(found) = unzip_directory(word) {
            match found.or_else(|| args.next().map(String::as_str)) {
                Some(dir) => directory = Some(dir),
                None => continue,
            }
        } else if has_letter(word, "lptvzZ") {
            return None;
        }
    }
    Some(directory.unwrap_or("."))
}

/// One of `wanted` among the letters that open a `-abc` word.
fn has_letter(word: &str, wanted: &str) -> bool {
    let cluster = word.strip_prefix('-').unwrap_or_default().chars();
    let mut letters = cluster.take_while(char::is_ascii_alphabetic);
    letters.any(|letter| wanted.contains(letter))
}

/// Whether `tar` with `args` extracts to standard output. In a dashed cluster,
/// `-f` takes the rest of the cluster as the archive name, so only an `O`
/// before `f` counts. Old-style options take the archive as the next word, so
/// any `O` in the first word counts.
fn tar_to_stdout(args: &[String]) -> bool {
    args.iter().enumerate().any(|(at, word)| {
        if word == "--to-stdout" {
            return true;
        }
        let options = match word.strip_prefix('-') {
            Some(cluster) => {
                return !cluster.starts_with('-')
                    && cluster.chars().take_while(|&c| c != 'f').any(|c| c == 'O');
            }
            None if at == 0 => word.as_str(),
            None => return false,
        };
        options.contains('O')
    })
}

/// The folder `tar` with `args` unpacks into, as written. `None` unless it
/// extracts, and when it extracts to standard output.
pub(crate) fn tar_destination(args: &[String]) -> Option<&str> {
    let old_style = |word: &String| !word.starts_with('-') && word.contains('x');
    let unpacks = args.first().is_some_and(old_style)
        || args
            .iter()
            .any(|w| has_letter(w, "x") || w == "--extract" || w == "--get");
    if !unpacks || tar_to_stdout(args) {
        return None;
    }
    let dir = args.iter().enumerate().find_map(|(at, word)| {
        let next = args.get(at + 1).map(String::as_str);
        let long = word.strip_prefix("--directory=");
        let named = word == "-C" || word == "--directory";
        let attached = word
            .strip_prefix("-C")
            .filter(|value| !value.starts_with(ends_line) && !value.is_empty());
        next.filter(|_| named).or(long).or(attached)
    });
    Some(dir.unwrap_or("."))
}

/// The folder `tar -x … -C <dir>` or `unzip … -d <dir>` unpacks into. Only
/// unpacking writes: `tar -c -C <dir>` reads that folder, and `unzip -l` lists.
fn unpacked_into(program: &str, args: &[String]) -> Option<String> {
    let destination = match program {
        "tar" | "bsdtar" | "gtar" => tar_destination(args),
        "unzip" => unzip_destination(args),
        _ => None,
    };
    destination.map(strip_quotes)
}

#[cfg(test)]
mod tests;
