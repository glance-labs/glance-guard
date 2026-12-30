//! Where a path written in a tool argument points.

use super::names::{CLAUDE_DIR, is_absolute, is_separator, segments};
use crate::machine::{self, Folder, Machine};
use crate::text;

/// The real path a tool argument means in `cwd`, or why that cannot be known.
///
/// Symlinks are followed as far as the path exists, so a link into `.claude`
/// cannot hide where a write lands.
pub(crate) fn resolve(machine: &Machine, raw: &str, cwd: &str) -> Result<String, String> {
    let folder = Folder::new(machine::resolve(&machine.process_dir, cwd));
    resolve_in(machine, raw, cwd, &folder)
}

/// [`resolve`] for a call that resolves many paths in `cwd`, which `folder` holds.
pub(crate) fn resolve_in(
    machine: &Machine,
    raw: &str,
    cwd: &str,
    folder: &Folder,
) -> Result<String, String> {
    if raw.is_empty() {
        return Err("empty or non-string path".to_owned());
    }
    if raw.contains('\0') {
        return Err("path contains a NUL byte".to_owned());
    }
    let path = expand(machine, raw);
    let read = match cfg!(windows) {
        true => git_bash(machine, &path, cwd),
        false => machine::resolve(folder.path(), &path),
    };
    // Past a link the path is unreadable, whatever an expansion in it holds.
    if let Some(expansion) = unresolved(&path).filter(|_| !is_link(&read)) {
        return Err(format!(
            "contains unresolvable shell expansion \"{expansion}\""
        ));
    }
    // A folder of Git Bash's own stays as written, so that a later path under it
    // is read from there: `cd / && rm e/x` deletes on drive `e`.
    match is_git_bash(&read) {
        true => Ok(read),
        false => Ok(folder.canonical(&read)),
    }
}

/// `path` in `cwd` as Git Bash reads it: the parent of a drive is the root that
/// holds every drive.
fn git_bash(machine: &Machine, path: &str, cwd: &str) -> String {
    let cwd = match is_git_bash(cwd) {
        true => cwd.to_owned(),
        false => machine::resolve(&machine.process_dir, cwd),
    };
    // `e:x` is under `cwd` on drive `e`, and under the root of `e:` from anywhere else.
    let own = |d: &str| cwd.get(..2).is_some_and(|on| on.eq_ignore_ascii_case(d));
    let path = match drive_relative(path) {
        Some((drive, rest)) if own(drive) => rest.to_owned(),
        Some((drive, rest)) => format!("{drive}/{rest}"),
        None => path.to_owned(),
    };
    let full = match is_absolute(&path) {
        true => path,
        false => format!("{}/{path}", cwd.trim_end_matches('/')),
    };
    let spelled = match full.as_bytes().get(1) == Some(&b':') {
        true => format!("/{}", full.replacen(':', "", 1)),
        false => full.clone(),
    };
    match drive(&spelled) {
        Some(own) if is_git_bash(&own) => own,
        read => machine::resolve(&cwd, &read.unwrap_or(full)),
    }
}

/// Does where this path lands depend on the working directory? `~/x` and `$HOME/x` do not.
pub(crate) fn is_cwd_relative(machine: &Machine, raw: &str) -> bool {
    !is_absolute(&expand(machine, raw))
}

/// Git Bash's root, for `e:x` only. Bash's `cd` reads that from there, under the
/// root of `e:`, and a Windows program reads it under the directory on `e:`.
pub(crate) fn cd_reading(machine: &Machine, raw: &str) -> Option<&'static str> {
    drive_relative(&expand(machine, raw)).map(|_| GIT_BASH_ROOT)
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

/// A Git Bash or Cygwin drive (`/c/x`, `/cygdrive/c/x`) or an admin share
/// (`//host/c$/x`) as `c:/x`, and a folder of Git Bash's own as written.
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
        // Git Bash follows a link before the `..` after it, so that `..` stays. So
        // does one after an unknown value, which may hold more than one name.
        let known = unresolved(path).is_none();
        for name in segments(rest).into_iter().filter(|name| *name != ".") {
            names.push(name);
            if name == ".." && known && !through_link(&names) {
                names.truncate(names.len().saturating_sub(2));
            }
        }
        if names.first() == Some(&"cygdrive") {
            names.remove(0);
        }
        // The root and the folders that hold the links are Git Bash's own.
        if matches!(names[..], [] | ["dev" | "proc", ..]) {
            return Some(format!("{GIT_BASH_ROOT}{}", names.join("/")));
        }
    } else {
        return None;
    }
    let (letter, tail) = names.split_first()?;
    let is_drive = letter.len() == 1 && letter.starts_with(|c: char| c.is_ascii_alphabetic());
    is_drive.then(|| format!("{letter}:/{}", tail.join("/")))
}

/// On Windows, does this path go through a link that the guard cannot follow?
pub(crate) fn is_link(path: &str) -> bool {
    is_git_bash(path) && through_link(&segments(path))
}

/// Is this a folder of Git Bash's own, as [`drive`] leaves it? On Windows no
/// resolved path starts with one `/`, and `//` starts a host.
fn is_git_bash(path: &str) -> bool {
    cfg!(windows) && path.starts_with('/') && !path.starts_with("//")
}

/// The link alone is no such path: `/dev/stdout` and `/dev/fd/3` are ordinary.
fn through_link(names: &[&str]) -> bool {
    match names {
        ["proc", name, ..] => *name != "..",
        ["dev", "fd", "..", ..] | ["dev", "fd", _, _, ..] => true,
        ["dev", "stdin" | "stdout" | "stderr", _, ..] => true,
        _ => false,
    }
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
