//! `switch.json`: whether the owner has paused or disabled the guard.
//!
//! Only `pause` and `disable` write it, and they refuse to run in an agent session
//! (ADR-0028). A file that is missing or cannot be read leaves the guard on.

use super::{Project, open_private, read};
use crate::machine;
use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};

const FILE: &str = "switch.json";

/// The lengths `pause` takes, with their minutes. Only these, so a pause always ends soon.
pub(crate) const PAUSES: [(&str, i64); 4] = [("20m", 20), ("1h", 60), ("4h", 240), ("8h", 480)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Switch {
    On,
    /// `until_ms` is in milliseconds since 1970.
    Paused {
        until_ms: i64,
    },
    Disabled,
}

impl Switch {
    /// The word `guard status` and the hook's trace use for it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::On => "active",
            Self::Paused { .. } => "paused",
            Self::Disabled => "disabled",
        }
    }
}

impl Project<'_> {
    /// The switch now. A pause that has run out reads as on.
    pub(crate) fn switch(&self) -> Switch {
        let text = read(&self.switch_file()).unwrap_or_default();
        let saved: Value = serde_json::from_str(&text).unwrap_or_default();
        if saved["disabled"] == true {
            return Switch::Disabled;
        }
        match saved["paused_until"].as_i64() {
            Some(until_ms) if until_ms > self.machine.now_ms => Switch::Paused { until_ms },
            _ => Switch::On,
        }
    }

    pub(crate) fn set_switch(&mut self, switch: Switch) -> io::Result<()> {
        let file = self.switch_file();
        let saved = match switch {
            Switch::On => {
                return match fs::remove_file(&file) {
                    Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
                    done => done,
                };
            }
            Switch::Paused { until_ms } => json!({ "paused_until": until_ms }),
            Switch::Disabled => json!({ "disabled": true }),
        };
        let mut options = OpenOptions::new();
        let opened = open_private(
            &self.machine.glance_home,
            &file,
            options.write(true).truncate(true),
        );
        opened?.write_all(format!("{saved}\n").as_bytes())
    }

    fn switch_file(&self) -> String {
        machine::resolve(&self.machine.glance_home, FILE)
    }
}

#[cfg(test)]
mod tests;
