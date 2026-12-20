//! The only process the guard starts: `git`, reading the local repository.
//!
//! Two fixed command lines, and neither reaches the network. Nothing from a
//! tool call becomes an argument. Every failure is `None`.

use crate::config::GIT_REMOTES_MS;
use crate::machine::Machine;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Past this size, or the caller's time limit, the output is not used.
const MAX_OUTPUT: u64 = 1024 * 1024;

/// The remotes of the repository around `dir`, with their addresses.
pub(super) fn remotes(machine: &Machine, dir: &str) -> Option<String> {
    let until = machine.until(Duration::from_millis(GIT_REMOTES_MS));
    let limit = until.saturating_duration_since(Instant::now());
    run(&mut git(machine, dir, &["remote", "-v"]), limit)
}

/// When each commit with no parent was written, in seconds since 1970, one per line.
pub(super) fn first_commits(machine: &Machine, dir: &str, limit: Duration) -> Option<String> {
    let args = ["log", "--max-parents=0", "--format=%at"];
    run(&mut git(machine, dir, &args), limit)
}

fn git(machine: &Machine, dir: &str, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .args(args)
        .current_dir(dir)
        .env_clear()
        .envs(machine.env.iter().map(|(key, value)| (key, value)));
    command
}

fn run(command: &mut Command, limit: Duration) -> Option<String> {
    if limit.is_zero() {
        return None;
    }
    let deadline = Instant::now() + limit;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        // The host shows a hook's stderr to the user as an error.
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let text = read_output(&mut child, limit);
    let succeeded = text.is_some() && exits_by(&mut child, deadline);
    if !succeeded {
        let _ = child.kill();
        let _ = child.wait();
    }
    text.filter(|_| succeeded)
}

/// Reads on a thread of its own, because a pipe has no read with a time limit.
fn read_output(child: &mut Child, limit: Duration) -> Option<String> {
    let mut pipe = child.stdout.take()?.take(MAX_OUTPUT + 1);
    let (send, receive) = mpsc::channel();
    let reader = move || {
        let mut bytes = Vec::new();
        if pipe.read_to_end(&mut bytes).is_ok() {
            let _ = send.send(bytes);
        }
    };
    thread::Builder::new().spawn(reader).ok()?;
    let bytes = receive.recv_timeout(limit).ok()?;
    (bytes.len() as u64 <= MAX_OUTPUT).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

fn exits_by(child: &mut Child, deadline: Instant) -> bool {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(1)),
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests;
