//! Where a path written in a tool argument points.

use super::names::{CLAUDE_DIR, is_absolute, is_separator, segments};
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
    let mut path = expand(machine, raw);
    if let Some(expansion) = unresolved(&path) {
        return Err(format!(
            "contains unresolvable shell expansion \"{expansion}\""
        ));
    }
    let root = cwd == GIT_BASH_ROOT;
    let cwd = machine::resolve(&machine.process_dir, cwd);
    if let Some((drive, rest)) = drive_relative(&path) {
        // Under `cwd` on its own drive. From Git Bash's root, or from another
        // drive, under the root of `drive`.
        let on_drive = |dir: &str| {
            dir.get(..2)
                .is_some_and(|on| on.eq_ignore_ascii_case(drive))
        };
        path = match !root && on_drive(&cwd) {
            true => rest.to_owned(),
            false => format!("{drive}/{rest}"),
        };
    } else if cfg!(windows) {
        if root && !is_absolute(&path) {
            let rooted = format!("/{path}");
            path = drive(&rooted).unwrap_or(rooted);
        }
        // Kept as written, so that a later path under it is read from the root:
        // `cd / && rm e/x` deletes on drive `e`.
        if path == GIT_BASH_ROOT {
            return Ok(path);
        }
    }
    Ok(machine::canonical(&machine::resolve(&cwd, &path)))
}

/// Does where this path lands depend on the working directory? `~/x` and `$HOME/x` do not.
pub(crate) fn is_cwd_relative(machine: &Machine, raw: &str) -> bool {
    !is_absolute(&expand(machine, raw))
}

/// Is this `e:x`, which Windows reads on drive `e` from that drive's own directory?
pub(crate) fn is_drive_relative(machine: &Machine, raw: &str) -> bool {
    drive_relative(&expand(machine, raw)).is_some()
}

fn drive_relative(path: &str) -> Option<(&str, &str)> {
    let letter = path.starts_with(|c: char| c.is_ascii_alphabetic());
    let relative = letter && path[1..].starts_with(':') && !is_absolute(path);
    (cfg!(windows) && relative).then(|| path.split_at(2))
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
    let drive = cfg!(windows).then(|| drive(raw)).flatten();
    let raw = drive.as_deref().unwrap_or(raw);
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

/// The root of Git Bash's own tree, which holds each drive as a folder.
const GIT_BASH_ROOT: &str = "/";

/// A Git Bash or Cygwin drive (`/c/x`, `/cygdrive/c/x`, `/proc/cygdrive/c/x`) or
/// an admin share (`//host/c$/x`) as `c:/x`. Only Windows reads these as a drive.
///
/// Any host's share counts: the guard cannot tell which names mean this machine,
/// and reading another machine's share as a local drive only makes it stricter.
///
/// ponytail: a folder named by one letter at a drive's root, written `/c/x`, is
/// read as drive `c`, so it loses the checks by full path. Check both readings
/// if an owner keeps the guard or a project there.
fn drive(path: &str) -> Option<String> {
    let rest = path.trim_start_matches(is_separator);
    let mut names = Vec::new();
    if path.len() - rest.len() == 2 && !rest.is_empty() {
        names = segments(rest);
        if let ["?", unc, share @ ..] = &names[..]
            && unc.eq_ignore_ascii_case("UNC")
        {
            names = share.to_vec();
        }
        let share = names.get(1)?.strip_suffix('$')?;
        names.drain(..2);
        names.insert(0, share);
    } else if path.starts_with('/') {
        // Git Bash follows a link before the `..` after it, so the names are read
        // in order. An unknown value keeps its `..`: it may hold more than one name.
        let known = unresolved(path).is_none();
        let mut later = segments(rest).into_iter();
        while let Some(name) = later.next() {
            match name {
                "." => continue,
                ".." if known => {
                    names.pop();
                }
                _ => names.push(name),
            }
            match &names[..] {
                // Each of these links to the root, whose parent is the root.
                ["cygdrive"] | ["proc", "cygdrive"] | ["proc", _, "root"] => names.clear(),
                ["dev", "fd"] => names = vec!["proc", "self", "fd"],
                // A link to the shell's own directory.
                ["proc", _, "cwd"] => {
                    return Some(format!("./{}", later.collect::<Vec<_>>().join("/")));
                }
                _ => {}
            }
        }
        if names.is_empty() {
            return Some(GIT_BASH_ROOT.to_owned());
        }
    } else {
        return None;
    }
    let (letter, tail) = names.split_first()?;
    let is_drive = letter.len() == 1 && letter.starts_with(|c: char| c.is_ascii_alphabetic());
    is_drive.then(|| format!("{letter}:/{}", tail.join("/")))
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
