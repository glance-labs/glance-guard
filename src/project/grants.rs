//! `session-allow.json`: the tools and the write paths the owner has excused.

use super::Project;
use serde_json::{Value, json};
use std::io;

const FILE: &str = "session-allow.json";

#[derive(Default)]
pub(super) struct Grants {
    tools: Vec<String>,
    write_paths: Vec<String>,
}

impl Project<'_> {
    /// The tools a call may use without any check.
    pub(crate) fn allowed_tools(&self) -> &[String] {
        &self.grants().tools
    }

    /// The absolute paths D2 lets the agent write.
    pub(crate) fn allowed_write_paths(&self) -> &[String] {
        &self.grants().write_paths
    }

    pub(crate) fn allow_tool(&mut self, tool: &str) -> io::Result<()> {
        self.grant(|grants| &mut grants.tools, tool)
    }

    pub(crate) fn allow_write_path(&mut self, path: &str) -> io::Result<()> {
        self.grant(|grants| &mut grants.write_paths, path)
    }

    /// Whether the tool was allowed until now.
    pub(crate) fn revoke_tool(&mut self, tool: &str) -> io::Result<bool> {
        self.revoke(|grants| &mut grants.tools, |old| old == tool)
    }

    /// Whether any of `paths` was allowed until now.
    pub(crate) fn revoke_write_paths(&mut self, paths: &[Option<String>]) -> io::Result<bool> {
        let named = |old: &str| paths.iter().flatten().any(|path| path == old);
        self.revoke(|grants| &mut grants.write_paths, named)
    }

    fn grant(&mut self, list: fn(&mut Grants) -> &mut Vec<String>, new: &str) -> io::Result<()> {
        // Read again, because another command may have added a grant since.
        self.grants.take();
        let mut grants = self.read_grants();
        let list = list(&mut grants);
        if !list.iter().any(|old| old == new) {
            list.push(new.to_owned());
        }
        self.save(&grants)
    }

    fn revoke(
        &mut self,
        list: fn(&mut Grants) -> &mut Vec<String>,
        named: impl Fn(&str) -> bool,
    ) -> io::Result<bool> {
        // Read again, because another command may have added a grant since.
        self.grants.take();
        let mut grants = self.read_grants();
        let list = list(&mut grants);
        let before = list.len();
        list.retain(|old| !named(old));
        if list.len() == before {
            return Ok(false);
        }
        self.save(&grants)?;
        Ok(true)
    }

    fn save(&self, grants: &Grants) -> io::Result<()> {
        let file = json!({ "allow": grants.tools, "write_paths": grants.write_paths });
        self.write_state(FILE, &file)
    }

    fn grants(&self) -> &Grants {
        self.grants.get_or_init(|| self.read_grants())
    }

    fn read_grants(&self) -> Grants {
        let saved = self.state_json(FILE).unwrap_or_default();
        let texts = |key: &str| {
            let list = saved[key].as_array().into_iter().flatten();
            list.filter_map(Value::as_str).map(str::to_owned).collect()
        };
        Grants {
            tools: texts("allow"),
            write_paths: texts("write_paths"),
        }
    }
}

#[cfg(test)]
mod tests;
