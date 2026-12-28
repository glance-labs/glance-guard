//! What a manifest declares, for the install it feeds (ADR-0034).
//!
//! Stricter than the readers in [`super::manifests`]: a name too many here costs a
//! question about a package that nobody installs.

use super::manifests::{file_name, is_requirements_file, normalized, python_name};
use crate::text;
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Dependency {
    /// By the name the registry has, in the form [`normalized`] gives.
    Package(String),
    /// From a URL or a repository, as a hash, because the address can hold a token.
    Remote(String),
}

impl Dependency {
    fn package(name: &str) -> Self {
        Self::Package(normalized(name))
    }

    fn remote(address: &str) -> Self {
        Self::Remote(super::short_hash(address))
    }

    /// How the saved history has it. No package name starts with `#`.
    pub(super) fn key(&self) -> String {
        match self {
            Self::Package(name) => name.clone(),
            Self::Remote(hash) => format!("#{hash}"),
        }
    }
}

/// The dependencies the manifest at `path` declares, without those from the workspace or
/// a local path. `extras`: only what pip takes from a project when it is given these.
pub(super) fn declared(path: &str, text: &str, extras: Option<&[String]>) -> Vec<Dependency> {
    let name = file_name(path);
    if name.eq_ignore_ascii_case("package.json") {
        package_json(text)
    } else if name.eq_ignore_ascii_case("pyproject.toml") {
        pyproject(text, extras)
    } else if is_requirements_file(path) {
        text.lines().filter_map(requirement).collect()
    } else {
        Vec::new()
    }
}

/// What the manifest calls its own project. Another part of the project can depend on it.
pub(super) fn own_name(path: &str, text: &str) -> String {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| text::pattern(r#"(?m)^\s*name\s*=\s*["']([^"']+)["']"#));
    if file_name(path).eq_ignore_ascii_case("package.json") {
        let name = npm_package(text).and_then(|package| Some(package["name"].as_str()?.to_owned()));
        return name.unwrap_or_default();
    }
    let name = NAME.captures(text).filter(|_| path.ends_with(".toml"));
    name.map_or(String::new(), |name| name[1].to_owned())
}

/// `None` when it is not JSON, as in the middle of a merge.
fn npm_package(text: &str) -> Option<Value> {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

/// Every key of a `package.json` that does not parse.
pub(super) fn broken_keys(path: &str, text: &str) -> Vec<String> {
    static KEY: LazyLock<Regex> = LazyLock::new(|| text::pattern(r#""([^"\n]+)"\s*:"#));
    if !file_name(path).eq_ignore_ascii_case("package.json") || npm_package(text).is_some() {
        return Vec::new();
    }
    let keys = KEY.captures_iter(text);
    keys.map(|key| normalized(&key[1])).collect()
}

fn package_json(text: &str) -> Vec<Dependency> {
    const TABLES: [&str; 4] = [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ];
    let package = npm_package(text).unwrap_or_default();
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
        return Some(Dependency::package(real));
    }
    // `owner/repo` and `git@host:owner/repo` too. No version has a `/`.
    if spec.contains('/') {
        return Some(Dependency::remote(&format!("{name} {spec}")));
    }
    Some(Dependency::package(name))
}

/// In a URL a `#` starts a fragment, unless a space is before it.
fn without_comment(line: &str) -> &str {
    let line = line.split(" #").next().unwrap_or_default().trim();
    if line.starts_with('#') { "" } else { line }
}

/// One line of a requirements file, or one item of a list in `pyproject.toml`.
fn requirement(line: &str) -> Option<Dependency> {
    let line = without_comment(line.trim_start_matches('\u{feff}'));
    let (spec, _) = without_editable(line);
    if spec.starts_with('-') || spec.contains("file:") || local_project(line).is_some() {
        return None;
    }
    if spec.contains("://") {
        return Some(Dependency::remote(spec));
    }
    let name = python_name(spec).filter(|name| !name.starts_with('.'))?;
    Some(Dependency::package(&name))
}

/// The line without a leading `-e`, and whether it had one.
fn without_editable(line: &str) -> (&str, bool) {
    let editable = ["-e ", "--editable ", "--editable="];
    let editable = editable.iter().find_map(|flag| line.strip_prefix(flag));
    (editable.unwrap_or(line).trim(), editable.is_some())
}

/// The path and the extras of a line such as `-e ./app[dev]`.
pub(super) fn local_project(line: &str) -> Option<(String, Vec<String>)> {
    let (spec, is_editable) = without_editable(without_comment(line));
    let spec = spec.split(';').next().unwrap_or_default().trim();
    let (path, extras) = with_extras(spec);
    // `-e app` takes a path too.
    let is_path = is_editable || path.starts_with('.') || path.contains('/');
    if !is_path || path.starts_with('-') || path.contains([':', '@', ' ']) || path.ends_with(".whl")
    {
        return None;
    }
    Some((path.to_owned(), extras))
}

/// `./app[dev,docs]` as the path and the extras.
pub(crate) fn with_extras(project: &str) -> (&str, Vec<String>) {
    let (path, extras) = project.split_once('[').unwrap_or((project, ""));
    let extras = extras.trim_end_matches(']').split(',').map(str::trim);
    (path, extras.map(str::to_owned).collect())
}

/// The dependencies of a `pyproject.toml`, read line by line.
fn pyproject(text: &str, extras: Option<&[String]>) -> Vec<Dependency> {
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| text::pattern(r#""([^"]*)"|'([^']*)'"#));
    /// In a dependency group it names another group: `{include-group = "test"}`.
    static INLINE_TABLE: LazyLock<Regex> = LazyLock::new(|| text::pattern(r"\{[^}]*\}"));
    static LOCAL: LazyLock<Regex> =
        LazyLock::new(|| text::pattern(r"[{,]\s*(?:path|workspace)\s*="));
    static REMOTE: LazyLock<Regex> = LazyLock::new(|| text::pattern(r"[{,]\s*(?:git|url)\s*="));
    let mut found = Vec::new();
    // `[tool.uv.sources]` says where a package that a list names comes from.
    let mut elsewhere = HashSet::new();
    let (mut section, mut table) = (String::new(), None);
    let (mut in_list, mut is_installed) = (false, true);
    for line in text.lines().map(without_comment) {
        let mut items = line;
        if !in_list {
            if line.starts_with('[') {
                section = line.trim_matches(['[', ']']).trim().to_owned();
                table = section.rsplit_once('.').and_then(|(parent, name)| {
                    is_dependency_table(parent).then(|| name.trim_matches(['"', '\'']).to_owned())
                });
                if let Some(name) = table.as_ref().filter(|_| installs(&section, "", extras)) {
                    found.push(Dependency::package(name));
                }
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim().trim_matches(['"', '\'']), value.trim());
            // `[tool.poetry.dependencies.x]`, whose keys say where `x` comes from.
            if let Some(name) = &table {
                if matches!(key, "git" | "url") {
                    found.push(Dependency::remote(&format!("{name} {value}")));
                }
                if matches!(key, "git" | "url" | "path") {
                    elsewhere.insert(normalized(name));
                }
                continue;
            }
            let is_table = is_dependency_table(&section);
            if is_table || section == "tool.uv.sources" {
                let is_remote = REMOTE.is_match(value);
                if is_remote {
                    found.push(Dependency::remote(&format!("{key} {value}")));
                }
                if is_remote || LOCAL.is_match(value) {
                    elsewhere.insert(normalized(key));
                } else if is_table && key != "python" && installs(&section, key, extras) {
                    found.push(Dependency::package(key));
                }
            }
            if !value.starts_with('[') || !is_dependency_list(&section, key) {
                continue;
            }
            is_installed = installs(&section, key, extras);
            items = value;
        }
        let items = INLINE_TABLE.replace_all(items, "");
        let quoted = QUOTED.captures_iter(&items);
        let quoted = quoted.filter_map(|item| item.get(1).or(item.get(2)));
        if is_installed {
            found.extend(quoted.filter_map(|item| requirement(item.as_str())));
        }
        in_list = !QUOTED.replace_all(&items, "").contains(']');
    }
    found.retain(|new| !matches!(new, Dependency::Package(name) if elsewhere.contains(name)));
    found
}

/// pip installs a project's own dependencies and the extras it is given, and no groups.
fn installs(section: &str, key: &str, extras: Option<&[String]>) -> bool {
    let Some(extras) = extras else {
        return true;
    };
    match section {
        "project.optional-dependencies" => extras.iter().any(|extra| extra == key),
        "project" | "build-system" => true,
        section => section.starts_with("tool.poetry.dependencies"),
    }
}

/// Its keys are packages, as Poetry writes them.
fn is_dependency_table(section: &str) -> bool {
    section.starts_with("tool.poetry.")
        && (section.ends_with(".dependencies") || section.ends_with(".dev-dependencies"))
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

#[cfg(test)]
mod tests;
