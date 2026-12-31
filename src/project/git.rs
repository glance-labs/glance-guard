//! The addresses of the project's git remotes, read from the repository's own files.
//!
//! It starts no process and takes nothing from the environment, so no variable
//! a project sets for the hook can add an address. Every failure is no address.

mod config;

use crate::machine;
use std::fs::{self, File, Metadata};
use std::io::Read;
use std::path::Path;

/// A larger file is not read. A real config is a few kilobytes.
const MAX_FILE: u64 = 1024 * 1024;

/// Directories looked at for a `.git`, from the project's own upwards.
const MAX_LEVELS: usize = 64;

/// Every `url` and `pushurl` of the repository around `dir`, as its config spells them.
///
/// Only from directories and files that are no links and that the user who
/// owns `home` owns: `git` refuses another user's repository, and a link can
/// lend the user's own files to one.
pub(super) fn remote_urls(dir: &str, home: &str) -> Vec<String> {
    let me = machine::owner(Path::new(home));
    config::remote_urls(&config_text(dir, me).unwrap_or_default())
}

/// The config of the first `.git` at or above `dir`. One that is refused ends
/// the search: what is above it is not this project's.
fn config_text(dir: &str, me: Option<u32>) -> Option<String> {
    let mut levels = Path::new(dir).ancestors().take(MAX_LEVELS);
    let (level, dot_git, found) = levels.find_map(|level| {
        let dot_git = level.join(".git");
        let found = dot_git.symlink_metadata().ok()?;
        Some((level.to_string_lossy(), dot_git, found))
    })?;
    let dot_git = dot_git.to_string_lossy().into_owned();
    // A worktree or a submodule has a file that names the directory.
    let (git_dir, git_dir_found) = match found.is_dir() {
        true => (dot_git, Ok(found)),
        false => {
            let pointer = text(&dot_git, me)?;
            let to = pointer.strip_prefix("gitdir: ")?.trim_end_matches('\n');
            let git_dir = machine::resolve(&level, local(to)?);
            let found = fs::symlink_metadata(&git_dir);
            (git_dir, found)
        }
    };
    text(&machine::resolve(&git_dir, "HEAD"), me)?;
    // A linked worktree keeps the config in the repository it was added from.
    let shared = match text(&machine::resolve(&git_dir, "commondir"), me) {
        Some(to) => Some(machine::resolve(
            &git_dir,
            local(to.trim_end_matches('\n'))?,
        )),
        None => None,
    };
    let trusted = is_mine(git_dir_found, me)
        && is_mine(fs::symlink_metadata(&*level), me)
        && (shared.iter()).all(|shared| is_mine(fs::symlink_metadata(shared), me));
    let shared = shared.unwrap_or(git_dir);
    text(&machine::resolve(&shared, "config"), me).filter(|_| trusted)
}

/// `path`, unless it is on another machine: opening it could outlast the hook.
fn local(path: &str) -> Option<&str> {
    let separators = path.chars().take_while(|&c| c == '/' || c == '\\');
    (separators.count() < 2).then_some(path)
}

/// The text of a small regular file that is the user's and has one name.
fn text(path: &str, me: Option<u32>) -> Option<String> {
    // First by the path, so that a link or a pipe is never opened. Then by the
    // open file, which is the one read whatever the path names by then.
    let named = fs::symlink_metadata(path);
    let file = is_mine(named, me).then(|| File::open(path).ok())??;
    let found = file.metadata();
    let small = found.as_ref().is_ok_and(|found| found.len() <= MAX_FILE);
    let mut bytes = Vec::new();
    let read = small && is_mine(found, me) && file.take(MAX_FILE).read_to_end(&mut bytes).is_ok();
    read.then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// A directory, or a file with one name, that `me` owns. Never a link.
fn is_mine(found: std::io::Result<Metadata>, me: Option<u32>) -> bool {
    found.is_ok_and(|found| {
        let (owner, names) = owner_and_names(&found);
        owner == me && (found.is_dir() || found.is_file() && names == 1)
    })
}

#[cfg(unix)]
fn owner_and_names(found: &Metadata) -> (Option<u32>, u64) {
    use std::os::unix::fs::MetadataExt;
    (Some(found.uid()), found.nlink())
}

/// On Windows nothing cheap names a file's owner, so every file passes there.
#[cfg(not(unix))]
fn owner_and_names(_found: &Metadata) -> (Option<u32>, u64) {
    (None, 1)
}

#[cfg(test)]
mod tests;
