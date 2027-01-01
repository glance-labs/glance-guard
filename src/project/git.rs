//! What the project's repository says: the addresses of its remotes, read from its own
//! files, and the files of its last commit.
//!
//! The remotes come from no process and nothing in the environment, so no variable
//! a project sets for the hook can add an address. Every failure is no address.
//! Only [`committed`] starts `git`, and never so that it can run or fetch anything.

mod config;

use crate::machine::{self, Machine};
use std::fs::{self, File, Metadata};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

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

/// The most that `git` may print for one question.
const MAX_ANSWER: u64 = 16 * 1024 * 1024;

/// Each of `files` as the last commit has it, or `None` for one it does not have. They
/// are relative to `top`, the repository's directory, and use `/`. `None` for them all
/// when `git` cannot tell, as without a commit, or has not by `until`.
pub(super) fn committed(
    machine: &Machine,
    top: &str,
    files: &[String],
    until: Instant,
) -> Option<Vec<Option<String>>> {
    let mut git = Command::new("git");
    // Not `diff` or `status`: a repository's config can have them run a program.
    git.args(["-C", top, "cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // A variable such as `GIT_DIR` names another repository.
    for (name, _) in &machine.env {
        if name.to_uppercase().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    // A partial clone would fetch a file it lacks.
    git.env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "none");
    let mut child = git.spawn().ok()?;
    let (mut questions, answers) = (child.stdin.take()?, child.stdout.take()?);
    let mut text = "HEAD^{commit}\n".to_owned();
    for file in files {
        text += &format!("HEAD:{}\n", file.replace('\n', ""));
    }
    // Each on its own thread, because either pipe can fill up while the other waits.
    thread::spawn(move || questions.write_all(text.as_bytes()));
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = answers.take(MAX_ANSWER).read_to_end(&mut bytes);
        send.send(read.map(|_| bytes))
    });
    let bytes = receive.recv_timeout(machine::left(until));
    let _ = child.kill();
    let _ = child.wait();
    let bytes = bytes.ok()?.ok()?;
    let mut rest = bytes.as_slice();
    next_file(&mut rest)??;
    files.iter().map(|_| next_file(&mut rest)).collect()
}

/// The next answer of `cat-file --batch`: `<id> <type> <size>`, then the bytes, or
/// `<question> missing`. `None` when the output ends early.
fn next_file(rest: &mut &[u8]) -> Option<Option<String>> {
    let end = rest.iter().position(|&byte| byte == b'\n')?;
    let header = String::from_utf8_lossy(&rest[..end]).into_owned();
    *rest = &rest[end + 1..];
    if header.ends_with(" missing") {
        return Some(None);
    }
    let size: usize = header.rsplit(' ').next()?.parse().ok()?;
    let text = String::from_utf8_lossy(rest.get(..size)?).into_owned();
    // A line end follows the bytes.
    *rest = rest.get(size + 1..)?;
    Some(Some(text))
}

#[cfg(test)]
mod tests;
