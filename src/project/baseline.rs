//! `tools.lock.json`: D1's baseline for each MCP tool. What a change means is D1's decision.
//!
//! A write the hook makes that fails is ignored: the guard still checks this call.

use super::Project;
use serde_json::{Value, json};

const FILE: &str = "tools.lock.json";

/// What was recorded when the guard first saw a tool.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Baseline {
    pub(crate) hash: String,
    pub(crate) server: String,
}

impl Project<'_> {
    pub(crate) fn baseline(&self, tool: &str) -> Option<Baseline> {
        self.with_lock(|lock| {
            let known = lock["tools"].get(tool).filter(|known| !known.is_null())?;
            // An entry without a hash never equals a real one, so D1 denies.
            let field = |key: &str| known[key].as_str().unwrap_or("undefined").to_owned();
            Some(Baseline {
                hash: field("hash"),
                server: field("server"),
            })
        })
    }

    pub(crate) fn record_baseline(&self, tool: &str, baseline: &Baseline) {
        self.with_lock(|lock| {
            lock["tools"][tool] = json!({
                "hash": baseline.hash,
                "first_seen": self.machine.now_ms.div_euclid(1000),
                "server": baseline.server,
                "approved": true,
            });
            let _ = self.write_state(FILE, lock);
        });
    }

    /// Drops a tool's baseline, so that its next call records a new one. False if it had none.
    pub(crate) fn forget_baseline(&mut self, tool: &str) -> std::io::Result<bool> {
        self.with_lock(|lock| {
            let tools = lock["tools"].as_object_mut();
            // `remove` would reorder the tools that stay.
            let known = tools.and_then(|tools| tools.shift_remove(tool)).is_some();
            if known {
                self.write_state(FILE, lock)?;
            }
            Ok(known)
        })
    }

    fn with_lock<T>(&self, work: impl FnOnce(&mut Value) -> T) -> T {
        let mut lock = self.baselines.borrow_mut();
        work(lock.get_or_insert_with(|| {
            let saved = self.state_json(FILE);
            saved
                .filter(|lock| lock["tools"].is_object())
                .unwrap_or_else(|| {
                    json!({
                        "version": 1,
                        "project": self.cwd,
                        "created": self.machine.now_ms.div_euclid(1000),
                        "tools": {},
                    })
                })
        }))
    }
}

#[cfg(test)]
mod tests;
