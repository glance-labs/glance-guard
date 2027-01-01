//! The egress allowlist: the hosts this project already talks to (D3, D4, D5, D6a).
//!
//! Built-in hosts and the project's git remotes are defaults. What the owner allowed or
//! revoked comes before them.
//! Anything that cannot be read adds no host. No file that an agent edits as
//! ordinary work adds one, or the agent could open its own way out.

use super::{Project, git};
use regex::Regex;
use serde_json::{Value, json};
use std::io;

const FILE: &str = "egress-allow.json";

/// Well-known developer services, each with every host under it.
///
/// A known secret may go to a host here with no question. So a host is listed only if
/// what it receives stays with the vendor or in an account on it. Never add one where a
/// stranger collects data at a name or address of their own: object storage, app
/// hosting, webhooks, pastes. Name `api.vendor.example` when other hosts there do.
const BUILT_IN: [&str; 97] = [
    // Model providers.
    "api.anthropic.com",
    "api.openai.com",
    "generativelanguage.googleapis.com",
    "api.mistral.ai",
    "api.cohere.com",
    "api.groq.com",
    "api.x.ai",
    "api.together.xyz",
    "api.fireworks.ai",
    "api.cerebras.ai",
    "api.perplexity.ai",
    "api.voyageai.com",
    "api.replicate.com",
    "openrouter.ai",
    "huggingface.co",
    "cursor.com",
    // Git hosting.
    "github.com",
    "api.github.com",
    "raw.githubusercontent.com",
    "objects.githubusercontent.com",
    "codeload.github.com",
    "gitlab.com",
    "bitbucket.org",
    "codeberg.org",
    // JavaScript.
    "registry.npmjs.org",
    "registry.yarnpkg.com",
    "get.pnpm.io",
    "jsr.io",
    "nodejs.org",
    "bun.com",
    "deno.land",
    // Python.
    "pypi.org",
    "files.pythonhosted.org",
    "bootstrap.pypa.io",
    "install.python-poetry.org",
    "astral.sh",
    "repo.anaconda.com",
    "conda.anaconda.org",
    // Rust, Ruby and PHP.
    "crates.io",
    "static.rust-lang.org",
    "sh.rustup.rs",
    "rubygems.org",
    "packagist.org",
    "getcomposer.org",
    // Java and .NET.
    "repo.maven.apache.org",
    "repo1.maven.org",
    "central.sonatype.com",
    "plugins.gradle.org",
    "services.gradle.org",
    "get.sdkman.io",
    "nuget.org",
    "dot.net",
    // Other languages.
    "hex.pm",
    "pub.dev",
    "cocoapods.org",
    "hackage.haskell.org",
    "get-ghcup.haskell.org",
    "cran.r-project.org",
    "pkg.julialang.org",
    "install.julialang.org",
    // Containers and Kubernetes.
    "docker.io",
    "hub.docker.com",
    "get.docker.com",
    "download.docker.com",
    "ghcr.io",
    "quay.io",
    "mcr.microsoft.com",
    "registry.k8s.io",
    "dl.k8s.io",
    "get.helm.sh",
    "get.k3s.io",
    // Infrastructure and system packages.
    "registry.terraform.io",
    "app.terraform.io",
    "releases.hashicorp.com",
    "formulae.brew.sh",
    "nixos.org",
    "install.determinate.systems",
    "mise.run",
    "deb.debian.org",
    "security.debian.org",
    "archive.ubuntu.com",
    "security.ubuntu.com",
    "dl-cdn.alpinelinux.org",
    // Cloud and service APIs that take the caller's own key.
    "api.cloudflare.com",
    "api.vercel.com",
    "api.heroku.com",
    "api.digitalocean.com",
    "api.fly.io",
    "api.machines.dev",
    "api.render.com",
    "api.supabase.com",
    "api.stripe.com",
    "login.microsoftonline.com",
    "management.azure.com",
    "oauth2.googleapis.com",
    // Go.
    "sum.golang.org",
    "proxy.golang.org",
];

/// Where each host on the egress allowlist comes from. A host can have several sources.
pub(crate) struct HostSources {
    /// Without those the owner revoked, as in `git_remotes`.
    pub(crate) built_in: Vec<String>,
    pub(crate) git_remotes: Vec<String>,
    pub(crate) granted: Vec<String>,
    pub(crate) revoked: Vec<String>,
}

impl HostSources {
    fn allowed(&self) -> impl Iterator<Item = &String> {
        let defaults = self.built_in.iter().chain(&self.git_remotes);
        defaults.chain(&self.granted)
    }

    /// The longest name that covers `host` decides, so the owner can revoke one host
    /// under an allowed one, or allow one under a revoked one.
    fn allows(&self, host: &str) -> bool {
        let host = host.to_lowercase();
        if host.is_empty() {
            return false;
        }
        // By listed host and not by parent: a host of a million names has as many parents.
        let covers = |listed: &&String| is_at_or_under(&host, listed);
        let revoked = self.revoked.iter().filter(covers).map(String::len).max();
        let allowed = self.allowed().filter(covers).map(String::len).max();
        let is_this_machine =
            ["localhost", "127.0.0.1", "::1"].contains(&host.as_str()) || host.ends_with(".local");
        allowed > revoked || (is_this_machine && revoked.is_none())
    }
}

fn is_at_or_under(host: &str, listed: &str) -> bool {
    let before = host.strip_suffix(listed);
    before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
}

/// The owner's own decisions, as `egress-allow.json` has them. What is not text stays.
struct Saved {
    granted: Vec<Value>,
    revoked: Vec<Value>,
}

impl Saved {
    /// Takes `host` out of `list`, and says whether it was there.
    fn take(list: &mut Vec<Value>, host: &str) -> bool {
        let before = list.len();
        list.retain(|old| old.as_str().is_none_or(|old| old.to_lowercase() != host));
        list.len() != before
    }
}

impl Project<'_> {
    /// `host` is this machine, or is at or under a host on the egress allowlist, and the
    /// owner has not revoked it.
    pub(crate) fn allows_host(&self, host: &str) -> bool {
        self.host_sources().allows(host)
    }

    /// The whole egress allowlist, sorted.
    pub(crate) fn allowed_hosts(&self) -> Vec<&str> {
        sorted(self.host_sources().allowed().map(String::as_str).collect())
    }

    /// The egress allowlist by source, each list sorted.
    pub(crate) fn host_sources(&self) -> &HostSources {
        self.hosts.get_or_init(|| self.sources(&self.saved_hosts()))
    }

    /// Adds a host for this project, for good.
    pub(crate) fn allow_host(&mut self, host: &str) -> io::Result<()> {
        let host = host.to_lowercase();
        let mut saved = self.saved_hosts();
        Saved::take(&mut saved.revoked, &host);
        let host = Value::from(host);
        if !saved.granted.contains(&host) {
            saved.granted.push(host);
        }
        self.save_hosts(&saved)
    }

    /// Stops allowing a host for this project, wherever it was allowed from. False when
    /// it was not allowed.
    pub(crate) fn revoke_host(&mut self, host: &str) -> io::Result<bool> {
        let host = host.to_lowercase();
        let mut saved = self.saved_hosts();
        let was_granted = Saved::take(&mut saved.granted, &host);
        // A default, or a host above this one, can still allow it.
        let still_allowed = self.sources(&saved).allows(&host);
        if still_allowed {
            saved.revoked.push(host.into());
        } else if !was_granted {
            return Ok(false);
        }
        self.save_hosts(&saved)?;
        Ok(true)
    }

    fn sources(&self, saved: &Saved) -> HostSources {
        let texts = |list: &[Value]| {
            let texts = list.iter().filter_map(Value::as_str);
            sorted(texts.map(str::to_lowercase).collect())
        };
        let revoked = texts(&saved.revoked);
        let defaults = |mut hosts: Vec<String>| {
            hosts.retain(|host| !revoked.iter().any(|revoked| is_at_or_under(host, revoked)));
            sorted(hosts)
        };
        HostSources {
            built_in: defaults(BUILT_IN.into_iter().map(str::to_owned).collect()),
            git_remotes: defaults(self.remote_hosts()),
            granted: texts(&saved.granted),
            revoked,
        }
    }

    fn saved_hosts(&self) -> Saved {
        let saved = self.state_json(FILE).unwrap_or_default();
        let list = |key: &str| saved[key].as_array().cloned().unwrap_or_default();
        Saved {
            granted: list("hosts"),
            revoked: list("revoked"),
        }
    }

    fn save_hosts(&mut self, saved: &Saved) -> io::Result<()> {
        // A file the owner edited by hand can hold a slip. Writing over it would lose
        // every decision in it.
        let path = self.state_file(FILE);
        if self.state_json(FILE).is_none() && std::fs::metadata(&path).is_ok_and(|at| at.len() > 0)
        {
            let why = format!("{path} is not valid JSON. Correct it or delete it, then try again.");
            return Err(io::Error::other(why));
        }
        self.hosts.take();
        let mut file = json!({ "hosts": saved.granted });
        if !saved.revoked.is_empty() {
            file["revoked"] = saved.revoked.clone().into();
        }
        self.write_state(FILE, &file)
    }

    fn remote_hosts(&self) -> Vec<String> {
        let urls = git::remote_urls(&self.dir(), &self.machine.home).join("\n");
        hosts_in(&urls, r"(?:https?://|@)([A-Za-z0-9_.-]+)[/:]")
    }
}

fn sorted<T: Ord>(mut hosts: Vec<T>) -> Vec<T> {
    hosts.sort_unstable();
    hosts.dedup();
    hosts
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
