//! The egress allowlist: the hosts this project already talks to (D3, D4, D5, D6a).
//!
//! Built-in hosts, the project's git remotes, and the hosts the owner added.
//! Anything that cannot be read adds no host. No file that an agent edits as
//! ordinary work adds one, or the agent could open its own way out.

use super::{Project, git};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io;

const FILE: &str = "egress-allow.json";

const BUILT_IN: [&str; 14] = [
    "api.anthropic.com",
    "api.openai.com",
    "registry.npmjs.org",
    "pypi.org",
    "files.pythonhosted.org",
    "github.com",
    "api.github.com",
    "raw.githubusercontent.com",
    "objects.githubusercontent.com",
    "codeload.github.com",
    "gitlab.com",
    "bitbucket.org",
    "crates.io",
    "proxy.golang.org",
];

/// Where each host on the egress allowlist comes from. A host can have several sources.
pub(crate) struct HostSources {
    pub(crate) built_in: Vec<String>,
    pub(crate) git_remotes: Vec<String>,
    pub(crate) granted: Vec<String>,
}

impl Project<'_> {
    /// `host` is this machine, or is on the egress allowlist, or is under a host that is.
    pub(crate) fn allows_host(&self, host: &str) -> bool {
        let host = host.to_lowercase();
        if ["localhost", "127.0.0.1", "::1"].contains(&host.as_str()) || host.ends_with(".local") {
            return true;
        }
        // By allowed host and not by parent: a host of a million names has as many parents.
        let is_at_or_under = |allowed: &String| {
            let before = host.strip_suffix(allowed.as_str());
            before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
        };
        !host.is_empty() && self.hosts().iter().any(is_at_or_under)
    }

    /// The whole egress allowlist, sorted.
    pub(crate) fn allowed_hosts(&self) -> Vec<&str> {
        let mut hosts: Vec<&str> = self.hosts().iter().map(String::as_str).collect();
        hosts.sort_unstable();
        hosts
    }

    /// The egress allowlist by source, each list sorted.
    pub(crate) fn host_sources(&self) -> HostSources {
        let saved = self.saved_hosts();
        let granted = saved.iter().filter_map(Value::as_str);
        let sorted = |mut hosts: Vec<String>| {
            hosts.sort_unstable();
            hosts.dedup();
            hosts
        };
        HostSources {
            built_in: sorted(BUILT_IN.into_iter().map(str::to_owned).collect()),
            git_remotes: sorted(self.remote_hosts()),
            granted: sorted(granted.map(str::to_lowercase).collect()),
        }
    }

    /// Adds a host for this project, for good.
    pub(crate) fn allow_host(&mut self, host: &str) -> io::Result<()> {
        let mut hosts = self.saved_hosts();
        let host = Value::from(host.to_lowercase());
        if !hosts.contains(&host) {
            hosts.push(host);
        }
        self.hosts.take();
        self.write_state(FILE, &json!({ "hosts": hosts }))
    }

    /// Takes back a host the owner added. Whether the owner had added it.
    pub(crate) fn revoke_host(&mut self, host: &str) -> io::Result<bool> {
        let mut hosts = self.saved_hosts();
        let before = hosts.len();
        hosts.retain(|old| old.as_str().is_none_or(|old| old.to_lowercase() != host));
        if hosts.len() == before {
            return Ok(false);
        }
        self.hosts.take();
        self.write_state(FILE, &json!({ "hosts": hosts }))?;
        Ok(true)
    }

    fn hosts(&self) -> &HashSet<String> {
        self.hosts.get_or_init(|| {
            let HostSources {
                built_in,
                git_remotes,
                granted,
            } = self.host_sources();
            built_in
                .into_iter()
                .chain(git_remotes)
                .chain(granted)
                .collect()
        })
    }

    fn saved_hosts(&self) -> Vec<Value> {
        let saved = self.state_json(FILE).unwrap_or_default();
        saved["hosts"].as_array().cloned().unwrap_or_default()
    }

    fn remote_hosts(&self) -> Vec<String> {
        let urls = git::remote_urls(&self.dir(), &self.machine.home).join("\n");
        hosts_in(&urls, r"(?:https?://|@)([A-Za-z0-9_.-]+)[/:]")
    }
}

fn hosts_in(text: &str, pattern: &str) -> Vec<String> {
    let Ok(pattern) = Regex::new(pattern) else {
        return Vec::new();
    };
    let found = pattern.captures_iter(text).filter_map(|found| found.get(1));
    found.map(|host| host.as_str().to_lowercase()).collect()
}

#[cfg(test)]
mod tests;
