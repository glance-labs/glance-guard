//! Reads the remotes' addresses out of the text of a git config file.
//!
//! Text in, addresses out: it opens no file. It applies no `include`, no
//! `includeIf` and no `url.<base>.insteadOf`, and knows no other config file:
//! each could only add a host, so an address behind one stays unknown.

use std::iter::Peekable;
use std::str::Chars;

type Rest<'a> = Peekable<Chars<'a>>;

/// Every `url` and `pushurl` of a remote, or none when `git` would refuse the text.
pub(super) fn urls(config: &str) -> Vec<String> {
    parse(config).unwrap_or_default()
}

fn parse(config: &str) -> Option<Vec<String>> {
    let text = config.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut rest = text.chars().peekable();
    let mut in_remote = false;
    let mut urls = Vec::new();
    while let Some(first) = rest.next() {
        match first {
            '#' | ';' => skip_line(&mut rest),
            '[' => in_remote = section_is_remote(&mut rest)?,
            first if first.is_ascii_alphabetic() => {
                let (key, value) = entry(first, &mut rest)?;
                if in_remote && ["url", "pushurl"].contains(&key.as_str()) {
                    urls.extend(value);
                }
            }
            first if first.is_whitespace() => {}
            _ => return None,
        }
    }
    Some(urls)
}

fn skip_line(rest: &mut Rest) {
    rest.find(|&c| c == '\n');
}

/// Reads a header from after its `[`: `remote "name"`, or the old `remote.name`.
fn section_is_remote(rest: &mut Rest) -> Option<bool> {
    let mut name = String::new();
    loop {
        match rest.next()? {
            ']' => {
                return Some(
                    name.strip_prefix("remote.")
                        .is_some_and(|sub| !sub.is_empty()),
                );
            }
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
    loop {
        match rest.next()? {
            '"' => break,
            '\n' => return None,
            '\\' if rest.next()? == '\n' => return None,
            _ => {}
        }
    }
    (rest.next()? == ']').then_some(name == "remote")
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
            Some(c) if !quoted && c.is_whitespace() => {
                if !out.is_empty() {
                    out.push(c);
                }
                continue;
            }
            Some('"') => quoted = !quoted,
            Some('\\') => match rest.next()? {
                '\n' => continue,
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
