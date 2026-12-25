//! Tells the owner when the guard's own program changed while a session ran.
//!
//! The new program does the telling, so this finds an accident, such as a build
//! over the installed file. Stopping an agent from replacing the program is D2's job.

use super::{Project, open_private, read};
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
    /// ponytail: reads the whole log on every call, about 250 bytes a session, and hooks
    /// that start at once can each tell of one change. Trim or lock the log if owners notice.
    pub(crate) fn binary_change(&self, session: &str) -> Option<String> {
        let program = self.machine.executable.as_deref()?;
        let file = fs::metadata(program).ok()?;
        let modified = file.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let line = json!({
            "ts": self.machine.now_ms.div_euclid(1000), "session_id": session, "program": program,
            "size": file.len(), "modified_ms": modified.as_millis() as u64,
            "build": env!("GLANCE_BUILD"),
        });
        // Not in the project's state: a session can move between projects.
        let home = &self.machine.glance_home;
        let path = machine::resolve(home, "binaries.jsonl");
        let log = read(&path).unwrap_or_default();
        let newest = |session: &str| {
            let lines = log.lines().rev();
            let mut lines = lines.filter_map(|line| serde_json::from_str::<Value>(line).ok());
            // By program too: two hooks can run different ones in one session.
            lines.find(|line| line["session_id"] == session && line["program"] == program)
        };
        let is_this =
            |old: &Value| old["size"] == line["size"] && old["modified_ms"] == line["modified_ms"];
        let before = newest(session);
        if before.as_ref().is_some_and(is_this) {
            return None;
        }
        // Without the record, every later call would tell it again.
        let mut log = open_private(home, &path, OpenOptions::new().append(true)).ok()?;
        log.write_all(format!("{line}\n").as_bytes()).ok()?;
        let before = before?;
        if newest(INSTALL).as_ref().is_some_and(is_this) {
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
