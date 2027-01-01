//! `session-allow.json`: the tools, write paths and packages the owner has excused.

use super::Project;
use serde_json::{Value, json};
use std::io;

const FILE: &str = "session-allow.json";

#[derive(Default)]
pub(super) struct Grants {
    tools: Vec<String>,
    write_paths: Vec<String>,
    /// As [`package_id`] writes them.
    packages: Vec<String>,
}

/// Where a package comes from, as a grant names it. The same name is another package
/// in another place, so a grant holds for one of them.
pub(crate) const PACKAGE_SOURCES: [&str; 8] =
    ["npm", "pypi", "cargo", "go", "gem", "apt", "brew", "dnf"];

/// `<source>:<name>`, one way for each package. `None` when that is no package a grant
/// can name, such as a URL or a name with a version.
pub(crate) fn package_id(source: &str, name: &str) -> Option<String> {
    let scoped = source == "npm" && name.starts_with('@');
    let in_name = |c: char| {
        c.is_ascii_alphanumeric()
            || "-_.".contains(c)
            || (c == '/' && (scoped || source == "go"))
            || (c == '~' && source == "go")
    };
    let rest = if scoped { &name[1..] } else { name };
    let has_letter = name.contains(|c: char| c.is_ascii_alphanumeric());
    if !PACKAGE_SOURCES.contains(&source) || !has_letter || !rest.chars().all(in_name) {
        return None;
    }
    let name = match source {
        // PyPI reads any run of these three as one `-`. In npm, `JSONStream` and
        // `jsonstream` are two packages.
        "pypi" => {
            let words = name.split(['-', '_', '.']).filter(|word| !word.is_empty());
            words.collect::<Vec<_>>().join("-").to_lowercase()
        }
        _ => name.to_owned(),
    };
    Some(format!("{source}:{name}"))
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

    /// The packages D5 does not question, as [`package_id`] writes them.
    pub(crate) fn allowed_packages(&self) -> &[String] {
        &self.grants().packages
    }

    pub(crate) fn allow_package(&mut self, id: &str) -> io::Result<()> {
        self.grant(|grants| &mut grants.packages, id)
    }

    /// Whether the package was allowed until now.
    pub(crate) fn revoke_package(&mut self, id: &str) -> io::Result<bool> {
        self.revoke(|grants| &mut grants.packages, |old| old == id)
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
        let mut file = json!({ "allow": grants.tools, "write_paths": grants.write_paths });
        if !grants.packages.is_empty() {
            file["packages"] = json!(grants.packages);
        }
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
            packages: texts("packages"),
        }
    }
}

#[cfg(test)]
mod tests;
