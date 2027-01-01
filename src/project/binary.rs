//! Tells the owner when the guard's own program changed while a session ran.
//!
//! The new program does the telling, so this finds an accident, such as a build
//! over the installed file. Stopping an agent from replacing the program is D2's job.

use super::{Project, open_private, read, short_hash};
use crate::machine;
use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::time::UNIX_EPOCH;

/// The session that `guard install` records the program for.
pub(crate) const INSTALL: &str = "guard install";

impl Project<'_> {
    /// Records the running program for `session`. Returns what to tell the owner when
    /// the session last ran another one, unless `guard install` registered this one.
    ///
    /// shortcut: leaves one file of about 250 bytes for each session, delete the old ones
    /// when owners notice.
    pub(crate) fn binary_change(&self, session: &str) -> Option<String> {
        let program = self.machine.executable.as_deref()?;
        // Not in the project's state: a session can move between projects.
        let dir = machine::resolve(&self.machine.glance_home, "binaries");
        // By program too: two hooks can run different ones in one session.
        let path = |session: &str| {
            let id = short_hash(&format!("{session}\n{program}"));
            machine::resolve(&dir, &format!("{id}.json"))
        };
        let last =
            |session: &str| -> Option<Value> { serde_json::from_str(&read(&path(session))?).ok() };
        let file = fs::metadata(program).ok()?;
        let modified = file.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let now = json!({
            "session_id": session, "program": program, "size": file.len(),
            "modified_ms": modified.as_millis() as u64,
            "build": env!("GLANCE_BUILD"),
        });
        let is_this =
            |old: &Value| old["size"] == now["size"] && old["modified_ms"] == now["modified_ms"];
        let before = last(session);
        if before.as_ref().is_some_and(is_this) {
            return None;
        }
        // Without the record, every later call would tell it again.
        let options = &mut OpenOptions::new();
        let mut out =
            open_private(&dir, &path(session), options.write(true).truncate(true)).ok()?;
        out.write_all(now.to_string().as_bytes()).ok()?;
        let before = before?;
        if last(INSTALL).as_ref().is_some_and(is_this) {
            return None;
        }
        Some(format!(
            "Glance guard's program changed during this session, from build {} to build {}. \
             If you did not update it, find out what replaced {program}.",
            before["build"].as_str().unwrap_or("unknown"),
            env!("GLANCE_BUILD"),
        ))
    }
}
