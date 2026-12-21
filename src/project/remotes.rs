//! The addresses of the project's git remotes, read from the repository's own files.
//!
//! It starts no process and takes nothing from the environment, so no variable
//! a project sets for the hook can add an address. Every failure is no address.

mod config;

use super::read;
use crate::machine;
use std::fs;
use std::path::Path;

/// A larger file is not read. A real config is a few kilobytes.
const MAX_FILE: u64 = 1024 * 1024;

/// Directories looked at for a `.git`, from the project's own upwards.
const MAX_LEVELS: usize = 64;

/// Every `url` and `pushurl` of the repository around `dir`, as its config spells them.
///
/// Only a repository that the user who owns `home` owns, as `git` refuses another's.
pub(super) fn urls(dir: &str, home: &str) -> Vec<String> {
    let mine = |path: &str| small(path).filter(|_| owned_by(path, home));
    let text = git_dir(dir, &mine).and_then(|git_dir| {
        // A linked worktree keeps the config in the repository it was added from.
        let shared = match mine(&machine::resolve(&git_dir, "commondir")) {
            Some(to) => machine::resolve(&git_dir, local(to.trim_end_matches('\n'))?),
            None => git_dir,
        };
        mine(&machine::resolve(&shared, "config"))
    });
    config::urls(&text.unwrap_or_default())
}

/// Where the first `.git` at or above `dir` keeps the repository. One that is
/// not a repository ends the search: what is above it is not this project's.
fn git_dir(dir: &str, mine: &impl Fn(&str) -> Option<String>) -> Option<String> {
    let levels = Path::new(dir).ancestors().take(MAX_LEVELS);
    let (level, dot_git) = levels
        .map(|level| (level, level.join(".git")))
        .find(|(_, dot_git)| dot_git.exists())?;
    let dot_git = dot_git.to_string_lossy().into_owned();
    // A worktree or a submodule has a file that names the directory.
    let git_dir = match mine(&dot_git) {
        Some(pointer) => {
            let to = pointer.strip_prefix("gitdir: ")?.trim_end_matches('\n');
            machine::resolve(&level.to_string_lossy(), local(to)?)
        }
        None => dot_git,
    };
    mine(&machine::resolve(&git_dir, "HEAD")).map(|_| git_dir)
}

/// `path`, unless it is on another machine: opening it could outlast the hook.
fn local(path: &str) -> Option<&str> {
    let separators = path.chars().take_while(|&c| c == '/' || c == '\\');
    (separators.count() < 2).then_some(path)
}

/// On Windows nothing cheap names a file's owner, so every file passes there.
fn owned_by(path: &str, home: &str) -> bool {
    // "The user" is who owns the home directory: the standard library has no `getuid`.
    let owner = |path: &str| machine::owner(Path::new(path));
    cfg!(windows) || owner(path).is_some_and(|found| Some(found) == owner(home))
}

/// The text of a regular file that is small enough to read.
fn small(path: &str) -> Option<String> {
    let size = fs::metadata(path).ok()?.len();
    (size <= MAX_FILE).then(|| read(path))?
}

#[cfg(test)]
mod tests;
