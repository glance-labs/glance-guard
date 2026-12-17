//! Where a path written in a tool argument points.

use super::names::{CLAUDE_DIR, is_absolute, is_separator};
use crate::machine::{self, Machine};
use crate::text;

/// The real path a tool argument means in `cwd`, or why that cannot be known.
///
/// Symlinks are followed as far as the path exists, so a link into `.claude`
/// cannot hide where a write lands.
pub(crate) fn resolve(machine: &Machine, raw: &str, cwd: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Err("empty or non-string path".to_owned());
    }
    if raw.contains('\0') {
        return Err("path contains a NUL byte".to_owned());
    }
    let path = expand(machine, raw);
    if let Some(expansion) = unresolved(&path) {
        return Err(format!(
            "contains unresolvable shell expansion \"{expansion}\""
        ));
    }
    let cwd = machine::resolve(&machine.process_dir, cwd);
    Ok(machine::canonical(&machine::resolve(&cwd, &path)))
}

/// Does where this path lands depend on the working directory? `~/x` and `$HOME/x` do not.
pub(crate) fn is_cwd_relative(machine: &Machine, raw: &str) -> bool {
    !is_absolute(&expand(machine, raw))
}

/// Claude Code's folder: `CLAUDE_CONFIG_DIR` when it is set, else `~/.claude`.
///
/// Claude Code reads the user's settings from there, and so the guard's hook.
pub(crate) fn claude_config_dir(machine: &Machine) -> String {
    match machine.var("CLAUDE_CONFIG_DIR") {
        Some(dir) => machine::resolve(&machine.process_dir, dir),
        None => machine::resolve(&machine.home, CLAUDE_DIR),
    }
}

/// `raw` with `~` and the variables the guard knows replaced by their values.
pub(super) fn expand(machine: &Machine, raw: &str) -> String {
    let raw = text::trim(raw);
    let mut out = match raw.strip_prefix('~') {
        Some(rest) if ends_name(rest) => format!("{}{rest}", machine.home),
        _ => raw.to_owned(),
    };
    out = replace_variable(&out, "HOME", &machine.home);
    out = replace_variable(&out, "PWD", &machine.process_dir);
    if machine.var("CLAUDE_CONFIG_DIR").is_some() {
        out = replace_variable(&out, "CLAUDE_CONFIG_DIR", &claude_config_dir(machine));
    }
    out
}

/// The first expansion in expanded text whose value the guard cannot know:
/// `$NAME`, `${NAME}`, `$(` or a backtick.
pub(super) fn unresolved(expanded: &str) -> Option<&str> {
    expanded.match_indices(['$', '`']).find_map(|(at, mark)| {
        if mark == "`" {
            return Some(mark);
        }
        let after = &expanded[at + 1..];
        if after.starts_with('(') {
            return Some(&expanded[at..at + 2]);
        }
        let name = after.strip_prefix('{').unwrap_or(after);
        if !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
            return None;
        }
        let tail = name.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
        let tail = tail.strip_prefix('}').unwrap_or(tail);
        Some(&expanded[at..expanded.len() - tail.len()])
    })
}

/// Replaces `$NAME` and `${NAME}` where a whole path segment ends with it.
fn replace_variable(text: &str, name: &str, value: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('$') {
        out.push_str(before);
        let found = after.strip_prefix('{').unwrap_or(after).strip_prefix(name);
        let found = found.map(|tail| tail.strip_prefix('}').unwrap_or(tail));
        match found.filter(|tail| ends_name(tail)) {
            Some(tail) => {
                out.push_str(value);
                rest = tail;
            }
            None => {
                out.push('$');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn ends_name(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with(is_separator)
}

#[cfg(test)]
mod tests;
