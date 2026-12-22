//! Tells the owner when the guard's own program changed while a session ran.
//!
//! The new program does the telling, so this finds an accident, such as a build
//! over the installed file. Stopping an agent from replacing the program is D2's job.

use super::{Project, append, read};
use crate::{BUILD, machine};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::time::UNIX_EPOCH;

const BINARIES: &str = "binaries.jsonl";
/// Stands in the log where a session's id would.
const INSTALL: &str = "guard install";

impl Project<'_> {
    /// Records the program that `guard install` registered, which is no surprise later.
    pub(crate) fn record_install(&self) {
        let _ = self.record_binary(INSTALL);
    }

    /// What to tell the owner when `session` began with another program at this path.
    /// It is recorded first, so each change is told once.
    ///
    /// ponytail: reads the whole log on every call, about 300 bytes a session, and hooks
    /// that start at once can each tell of one change. Trim or lock the log if owners notice.
    pub(crate) fn binary_change(&self, session: &str) -> Option<String> {
        let (before, now) = self.record_binary(session)?;
        let before = before.filter(|before| before["sha256"] != now["sha256"])?;
        let installed = self.newest_binary(INSTALL);
        if installed.is_some_and(|installed| installed["sha256"] == now["sha256"]) {
            return None;
        }
        let name = |binary: &Value| {
            let text = |key: &str| binary[key].as_str().unwrap_or_default().to_owned();
            let sha256 = text("sha256");
            let short = sha256.get(..8).unwrap_or_default();
            format!("build {} (sha256 {short})", text("build"))
        };
        Some(format!(
            "Glance guard's program changed since this session began. It was {} and is now {}. \
             If you did not update it, find out what replaced {}. This is shown once.",
            name(&before),
            name(&now),
            now["program"].as_str().unwrap_or_default(),
        ))
    }

    /// Records the running program for `session`, unless its newest line has it already.
    /// Returns that line, if there is one, and the new one.
    fn record_binary(&self, session: &str) -> Option<(Option<Value>, Value)> {
        let program = self.machine.executable.as_deref()?;
        let file = fs::metadata(program).ok()?;
        let modified = file.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let (size, modified_ms) = (json!(file.len()), json!(modified.as_millis() as u64));
        let is_same = |line: &Value| line["size"] == size && line["modified_ms"] == modified_ms;

        let before = self.newest_binary(session);
        if before.as_ref().is_some_and(is_same) {
            return None;
        }
        // Hashing takes far longer than the rest, so an earlier session's answer is used.
        let known = self.binaries().into_iter().rev().find(is_same);
        let sha256 = match known {
            Some(known) => known["sha256"].clone(),
            None => {
                let hash = Sha256::digest(fs::read(program).ok()?);
                let hash: String = hash.iter().map(|b| format!("{b:02x}")).collect();
                hash.into()
            }
        };
        let now = json!({
            "ts": self.machine.now_ms.div_euclid(1000), "session_id": session, "program": program,
            "size": size, "modified_ms": modified_ms, "sha256": sha256, "build": BUILD,
        });
        let home = &self.machine.glance_home;
        append(home, &machine::resolve(home, BINARIES), &now).ok()?;
        Some((before, now))
    }

    fn newest_binary(&self, session: &str) -> Option<Value> {
        let mut lines = self.binaries().into_iter().rev();
        lines.find(|line| line["session_id"] == session)
    }

    /// The lines about this program. Two hooks can run different ones in one session.
    ///
    /// One file for every project, because a session can move between them.
    fn binaries(&self) -> Vec<Value> {
        let file = machine::resolve(&self.machine.glance_home, BINARIES);
        let log = read(&file).unwrap_or_default();
        let lines = log
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok());
        let program = self.machine.executable.as_deref();
        lines
            .filter(|line: &Value| line["program"].as_str() == program)
            .collect()
    }
}
