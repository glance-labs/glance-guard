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
pub(super) fn urls(dir: &str) -> Vec<String> {
    let text = git_dir(dir).and_then(|git_dir| {
        // A linked worktree keeps the config in the repository it was added from.
        let shared = small(&machine::resolve(&git_dir, "commondir"));
        let shared = shared.map_or(git_dir.clone(), |to| machine::resolve(&git_dir, to.trim()));
        small(&machine::resolve(&shared, "config"))
    });
    config::urls(&text.unwrap_or_default())
}

/// Where the first `.git` at or above `dir` keeps the repository.
fn git_dir(dir: &str) -> Option<String> {
    let levels = Path::new(dir).ancestors().take(MAX_LEVELS);
    let (level, dot_git) = levels
        .map(|level| (level, level.join(".git")))
        .find(|(_, dot_git)| dot_git.exists())?;
    let dot_git = dot_git.to_string_lossy();
    if dot_git_is_dir(&dot_git) {
        return Some(dot_git.into_owned());
    }
    // A worktree or a submodule has a file that names the directory.
    let pointer = small(&dot_git)?;
    let to = pointer.strip_prefix("gitdir:")?.trim();
    Some(machine::resolve(&level.to_string_lossy(), to))
}

fn dot_git_is_dir(path: &str) -> bool {
    fs::metadata(path).is_ok_and(|found| found.is_dir())
}

fn small(path: &str) -> Option<String> {
    let size = fs::metadata(path).ok()?.len();
    (size <= MAX_FILE).then(|| read(path))?
}

#[cfg(test)]
mod tests;
