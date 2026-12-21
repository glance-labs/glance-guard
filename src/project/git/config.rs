//! Reads the remotes' addresses out of the text of a git config file.
//!
//! Text in, addresses out: it opens no file. It applies no `include`, no
//! `includeIf` and no `url.<base>.insteadOf`, and knows no other config file:
//! each could only add a host, so an address behind one stays unknown.
//!
//! In doubt it refuses the whole text: an address `git` would not report is a
//! host the owner never chose, and a missing one costs an ask.

use std::collections::BTreeMap;
use std::iter::Peekable;
use std::str::Chars;

type Rest<'a> = Peekable<Chars<'a>>;

/// Every `url` and `pushurl` of a remote, or none when `git` would refuse the text.
pub(super) fn remote_urls(config: &str) -> Vec<String> {
    parse(config).unwrap_or_default()
}

fn parse(config: &str) -> Option<Vec<String>> {
    let text = config.strip_prefix('\u{feff}').unwrap_or(config);
    let text = text.replace("\r\n", "\n");
    // Stricter than `git`, which reads on past both.
    if text.contains(['\0', '\r']) {
        return None;
    }
    let mut rest = text.chars().peekable();
    let mut remote = None;
    // By remote and key, because an empty value clears what that key had.
    let mut urls: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    while let Some(first) = rest.next() {
        match first {
            '#' | ';' => skip_line(&mut rest),
            '[' => remote = section(&mut rest)?,
            first if first.is_ascii_alphabetic() => {
                let (key, value) = entry(first, &mut rest)?;
                let Some(remote) = remote.clone() else {
                    continue;
                };
                if ["url", "pushurl"].contains(&key.as_str()) {
                    let urls = urls.entry((remote, key)).or_default();
                    match value? {
                        value if value.is_empty() => urls.clear(),
                        value => urls.push(value),
                    }
                }
            }
            ' ' | '\t' | '\n' => {}
            _ => return None,
        }
    }
    Some(urls.into_values().flatten().collect())
}

fn skip_line(rest: &mut Rest) {
    rest.find(|&c| c == '\n');
}

/// Reads a header from after its `[`, to the remote it names if it names one:
/// `remote "name"`, or the old `remote.name`.
fn section(rest: &mut Rest) -> Option<Option<String>> {
    let mut name = String::new();
    loop {
        match rest.next()? {
            ']' if name.is_empty() => return None,
            ']' => return Some(name.strip_prefix("remote.").and_then(remote)),
            c if c.is_ascii_alphanumeric() || c == '-' || c == '.' => {
                name.push(c.to_ascii_lowercase());
            }
            ' ' | '\t' => break,
            _ => return None,
        }
    }
    while rest.next_if(|&c| c == ' ' || c == '\t').is_some() {}
    if rest.next()? != '"' {
        return None;
    }
    let mut sub = String::new();
    loop {
        match rest.next()? {
            '"' => break,
            '\n' => return None,
            '\\' => sub.push(rest.next().filter(|&c| c != '\n')?),
            c => sub.push(c),
        }
    }
    (rest.next()? == ']').then(|| remote(&sub).filter(|_| name == "remote"))
}

/// `git` skips a remote whose name opens with `/`. One with no name is skipped too.
fn remote(name: &str) -> Option<String> {
    (!name.is_empty() && !name.starts_with('/')).then(|| name.to_owned())
}

/// Reads `key = value` from after the key's first letter. A key alone has no value.
fn entry(first: char, rest: &mut Rest) -> Option<(String, Option<String>)> {
    let mut key = String::from(first.to_ascii_lowercase());
    while let Some(c) = rest.next_if(|&c| c.is_ascii_alphanumeric() || c == '-') {
        key.push(c.to_ascii_lowercase());
    }
    while rest.next_if(|&c| c == ' ' || c == '\t').is_some() {}
    match rest.next() {
        None | Some('\n') => Some((key, None)),
        Some('=') => Some((key, Some(value(rest)?))),
        Some(_) => None,
    }
}

fn value(rest: &mut Rest) -> Option<String> {
    let mut out = String::new();
    let mut quoted = false;
    // Where the value ends, unless more than unquoted space follows.
    let mut end = 0;
    loop {
        match rest.next() {
            None | Some('\n') => break,
            Some('#' | ';') if !quoted => {
                skip_line(rest);
                break;
            }
            Some(c @ (' ' | '\t')) if !quoted => {
                if !out.is_empty() {
                    out.push(c);
                }
                continue;
            }
            Some('"') => quoted = !quoted,
            Some('\\') => match rest.next()? {
                '\n' => {}
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'b' => out.push('\u{8}'),
                c @ ('"' | '\\') => out.push(c),
                _ => return None,
            },
            Some(c) => out.push(c),
        }
        end = out.len();
    }
    out.truncate(end);
    (!quoted).then_some(out)
}

#[cfg(test)]
mod tests;
