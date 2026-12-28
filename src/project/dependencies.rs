//! The dependencies a manifest gained since the agent first wrote it in a session (ADR-0011).
//!
//! `manifests.jsonl` keeps what each manifest declared just before that write. It
//! is one file for all projects, because an agent can write a manifest from one
//! directory and install from another. Whether a gain matters is D5's decision.

use super::{Project, manifests};
use crate::{machine, text};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const FILE: &str = "manifests.jsonl";

/// Whose package managers install from a manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Ecosystem {
    Npm,
    Python,
}

impl Ecosystem {
    /// `None` for a lockfile, and for a manifest that no install D5 knows reads.
    pub(crate) fn of_manifest(path: &str) -> Option<Self> {
        let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
        match name {
            "package.json" => Some(Self::Npm),
            "pyproject.toml" | "Pipfile" => Some(Self::Python),
            name => manifests::is_requirements(name).then_some(Self::Python),
        }
    }

    pub(super) fn of_lockfile(name: &str) -> Option<Self> {
        match name {
            "package-lock.json" | "npm-shrinkwrap.json" | "yarn.lock" | "pnpm-lock.yaml" => {
                Some(Self::Npm)
            }
            "poetry.lock" => Some(Self::Python),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Dependency {
    pub(crate) ecosystem: Ecosystem,
    pub(crate) source: Source,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Source {
    /// The name the registry has, in the form [`manifests::normalized`] gives.
    Registry(String),
    /// A URL or a repository, as a hash, because the address can hold a token.
    Remote(String),
}

impl Dependency {
    fn package(ecosystem: Ecosystem, name: &str) -> Self {
        let source = Source::Registry(manifests::normalized(name));
        Self { ecosystem, source }
    }

    fn remote(ecosystem: Ecosystem, address: &str) -> Self {
        let hash = Sha256::digest(address);
        let hash = hash.iter().take(8).map(|byte| format!("{byte:02x}"));
        let source = Source::Remote(hash.collect());
        Self { ecosystem, source }
    }

    /// How the file has it. No package name starts with `#`.
    fn key(&self) -> String {
        match &self.source {
            Source::Registry(name) => name.clone(),
            Source::Remote(hash) => format!("#{hash}"),
        }
    }
}

impl Project<'_> {
    /// Saves what the manifest at `path` declares, unless this session has saved it before.
    pub(crate) fn save_manifest(&self, session: &str, path: &str) {
        let path = machine::canonical(&machine::resolve(&self.dir(), path));
        if self.saved_manifests(session).contains_key(&path) {
            return;
        }
        let text = manifests::read_capped(&path).unwrap_or_default();
        self.append_manifest(session, &path, &declared(&path, &text));
    }

    /// [`Project::save_manifest`] for every manifest of the project.
    pub(crate) fn save_manifests(&self, session: &str) {
        let saved = self.saved_manifests(session);
        for (path, dependencies) in &self.manifests().declared {
            let path = machine::canonical(path);
            if !saved.contains_key(&path) {
                self.append_manifest(session, &path, dependencies);
            }
        }
    }

    /// What the project's manifests declare now and did not when they were saved.
    ///
    /// What a lockfile has is left out: a package manager has installed it since.
    pub(crate) fn gained(&self, session: &str) -> &[Dependency] {
        self.gained.get_or_init(|| {
            let saved = self.saved_manifests(session);
            if saved.is_empty() {
                return Vec::new();
            }
            let manifests = self.manifests();
            let mut gained: Vec<Dependency> = Vec::new();
            for (path, dependencies) in &manifests.declared {
                let Some(before) = saved.get(&machine::canonical(path)) else {
                    continue;
                };
                for new in dependencies {
                    let is_locked = matches!(&new.source, Source::Registry(name)
                        if manifests.locked.contains(&(new.ecosystem, name.clone())));
                    if !before.contains(&new.key()) && !is_locked && !gained.contains(new) {
                        gained.push(new.clone());
                    }
                }
            }
            gained
        })
    }

    pub(crate) fn has_gained(&self, session: &str, name: &str) -> bool {
        let source = Source::Registry(manifests::normalized(name));
        self.gained(session).iter().any(|new| new.source == source)
    }

    /// Two hooks at once can both save a manifest. The first line is from before either write.
    fn saved_manifests(&self, session: &str) -> HashMap<String, HashSet<String>> {
        let lines = super::read(&self.saved_file()).unwrap_or_default();
        let mut saved = HashMap::new();
        for line in lines.lines() {
            let line: Value = serde_json::from_str(line).unwrap_or_default();
            let (Some(path), true) = (line["file"].as_str(), line["session_id"] == session) else {
                continue;
            };
            let keys = line["dependencies"].as_array().into_iter().flatten();
            let keys = keys.filter_map(|key| Some(key.as_str()?.to_owned()));
            saved
                .entry(path.to_owned())
                .or_insert_with(|| keys.collect());
        }
        saved
    }

    fn append_manifest(&self, session: &str, path: &str, dependencies: &[Dependency]) {
        let keys: Vec<String> = dependencies.iter().map(Dependency::key).collect();
        let line = json!({ "session_id": session, "file": path, "dependencies": keys });
        // An absolute name stays as it is, outside the project's own state.
        let _ = self.append_state(&self.saved_file(), &line);
    }

    fn saved_file(&self) -> String {
        machine::resolve(&self.machine.glance_home, FILE)
    }
}

/// The dependencies that the manifest at `path` declares and a registry or a remote
/// host has. One from the workspace or a local path is not among them.
pub(super) fn declared(path: &str, text: &str) -> Vec<Dependency> {
    match Ecosystem::of_manifest(path) {
        Some(Ecosystem::Npm) => package_json(text),
        Some(Ecosystem::Python) if path.ends_with(".txt") => {
            text.lines().filter_map(requirement).collect()
        }
        Some(Ecosystem::Python) => python_toml(text),
        None => Vec::new(),
    }
}

fn package_json(text: &str) -> Vec<Dependency> {
    const TABLES: [&str; 4] = [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ];
    let package: Value = serde_json::from_str(text).unwrap_or_default();
    let tables = TABLES
        .iter()
        .filter_map(|table| package.get(table)?.as_object());
    let entries = tables
        .flatten()
        .filter_map(|(name, spec)| Some((name, spec.as_str()?)));
    entries
        .filter_map(|(name, spec)| npm_dependency(name, spec.trim()))
        .collect()
}

fn npm_dependency(name: &str, spec: &str) -> Option<Dependency> {
    const LOCAL: [&str; 7] = ["workspace:", "file:", "link:", "portal:", ".", "/", "~/"];
    if LOCAL.iter().any(|prefix| spec.starts_with(prefix)) {
        return None;
    }
    // `"lodash": "npm:other@1"` installs `other`.
    if let Some(real) = spec.strip_prefix("npm:") {
        let version = real.rfind('@').filter(|&at| at > 0);
        let real = &real[..version.unwrap_or(real.len())];
        return Some(Dependency::package(Ecosystem::Npm, real));
    }
    // `owner/repo` and `git@host:owner/repo` too. No version has a `/`.
    if spec.contains('/') {
        let address = format!("{name} {spec}");
        return Some(Dependency::remote(Ecosystem::Npm, &address));
    }
    Some(Dependency::package(Ecosystem::Npm, name))
}

/// In a URL a `#` starts a fragment, unless a space is before it.
fn without_comment(line: &str) -> &str {
    let line = line.split(" #").next().unwrap_or_default().trim();
    if line.starts_with('#') { "" } else { line }
}

/// One line of a requirements file, or one item of a list in `pyproject.toml`.
fn requirement(line: &str) -> Option<Dependency> {
    let line = without_comment(line);
    let editable = ["-e ", "--editable ", "--editable="];
    let editable = editable.iter().find_map(|flag| line.strip_prefix(flag));
    let spec = editable.unwrap_or(line).trim();
    if spec.starts_with('-') || spec.contains("file:") {
        return None;
    }
    if spec.contains("://") {
        return Some(Dependency::remote(Ecosystem::Python, spec));
    }
    let name = manifests::python_name(spec).filter(|name| !name.starts_with('.'))?;
    Some(Dependency::package(Ecosystem::Python, &name))
}

/// The dependencies of a `pyproject.toml` or a `Pipfile`, read line by line.
///
/// Stricter than the reader behind `pins_package`: an extra name here costs a
/// question about a package that nobody installs.
fn python_toml(text: &str) -> Vec<Dependency> {
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| text::pattern(r#""([^"]*)"|'([^']*)'"#));
    static LOCAL: LazyLock<Regex> =
        LazyLock::new(|| text::pattern(r"[{,]\s*(?:path|workspace)\s*="));
    let mut found = Vec::new();
    let mut local = HashSet::new();
    let (mut section, mut in_list) = (String::new(), false);
    for line in text.lines().map(without_comment) {
        let mut items = line;
        if !in_list {
            if line.starts_with('[') {
                section = line.trim_matches(['[', ']']).trim().to_owned();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim().trim_matches(['"', '\'']), value.trim());
            if LOCAL.is_match(value) {
                local.insert(manifests::normalized(key));
            } else if !value.starts_with('[') && is_dependency_table(&section) && key != "python" {
                found.push(Dependency::package(Ecosystem::Python, key));
            }
            if !value.starts_with('[') || !is_dependency_list(&section, key) {
                continue;
            }
            items = value;
        }
        let quoted = QUOTED.captures_iter(items);
        let quoted = quoted.filter_map(|item| item.get(1).or(item.get(2)));
        found.extend(quoted.filter_map(|item| requirement(item.as_str())));
        in_list = !QUOTED.replace_all(items, "").contains(']');
    }
    // `[tool.uv.sources]` can say that a name listed above is a local one.
    found.retain(|new| !matches!(&new.source, Source::Registry(name) if local.contains(name)));
    found
}

/// Its keys are packages, as Poetry and Pipenv write them.
fn is_dependency_table(section: &str) -> bool {
    matches!(section, "packages" | "dev-packages")
        || (section.starts_with("tool.poetry.")
            && (section.ends_with(".dependencies") || section.ends_with(".dev-dependencies")))
}

/// `key` holds a list of requirements.
fn is_dependency_list(section: &str, key: &str) -> bool {
    match section {
        "project" => key == "dependencies",
        "build-system" => key == "requires",
        "tool.uv" => key == "dev-dependencies",
        "project.optional-dependencies" | "dependency-groups" | "tool.pdm.dev-dependencies" => true,
        _ => false,
    }
}

/// The manifests that a shell command's text names, as it spells them.
pub(crate) fn named_manifests(command: &str) -> Vec<&str> {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(
            r#"[^\s'"`()<>=;|&,]*(?:package\.json|pyproject\.toml|Pipfile|(?i-u:requirements)[^\s'"`()<>=;|&,/\\]*\.(?i-u:txt))"#,
        )
    });
    let named = NAMED.find_iter(command).map(|found| found.as_str());
    named
        .filter(|path| Ecosystem::of_manifest(path).is_some())
        .collect()
}

#[cfg(test)]
mod tests;
