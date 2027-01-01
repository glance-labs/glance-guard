//! The dependencies in a manifest that the last commit does not have (ADR-0034).
//!
//! It reads only `package.json`, `pyproject.toml` and requirements files. It does not
//! say who added a dependency, because `git` cannot tell.

use super::{
    Disk, Harvest, MAX_FILE_BYTES, MAX_FILES, QUOTED, REQUIREMENT_FILE, all, first,
    is_requirements, join, normalized,
};
use crate::machine;
use crate::project::{Project, git, read_at_most};
use crate::text;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    JavaScript,
    Python,
}

/// A dependency that a manifest has and the last commit does not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Added {
    /// `None` for one from a URL or a repository, whose address can hold a token.
    pub(crate) package: Option<String>,
    /// The manifest's path.
    pub(crate) file: String,
}

impl Project<'_> {
    /// What the manifests around `dirs` gained since the last commit and is not installed
    /// yet, without packages of the project itself. `listed` are requirements files that a
    /// command names.
    ///
    /// Empty when `git` cannot tell, so outside a repository the manifests vouch for all
    /// they have.
    pub(crate) fn uncommitted(
        &self,
        family: Family,
        dirs: &[String],
        listed: &[String],
    ) -> Vec<Added> {
        let mut files = match family {
            Family::JavaScript => javascript_manifests(dirs),
            Family::Python => python_manifests(dirs, listed),
        };
        files.retain(|file| Path::new(file).is_file());
        files = files.iter().map(|file| machine::canonical(file)).collect();
        let mut seen = HashSet::new();
        files.retain(|file| seen.insert(file.clone()));
        files.truncate(MAX_FILES);
        let top = files.first().and_then(|file| repository(file));
        let Some(top) = top else {
            return Vec::new();
        };
        let in_repository = |file: &String| {
            let inside = Path::new(file).strip_prefix(&top).ok()?;
            Some(inside.to_string_lossy().replace('\\', "/"))
        };
        files.retain(|file| in_repository(file).is_some());
        let names: Vec<String> = files.iter().filter_map(in_repository).collect();
        let Some(committed) = git::committed(&top, &names, self.online_until()) else {
            return Vec::new();
        };

        // Over all the files, so that a dependency moved between two is not an added one.
        let mut known = HashSet::new();
        let mut now = Vec::new();
        for (file, before) in files.iter().zip(committed) {
            let before = declared(file, &before.unwrap_or_default());
            known.extend(before.into_iter().map(|one| one.key));
            let text = read_at_most(file, MAX_FILE_BYTES).unwrap_or_default();
            known.extend(own_name(file, &text));
            now.extend(declared(file, &text).into_iter().map(|one| (one, file)));
        }
        let installed = match family {
            Family::JavaScript => Vec::new(),
            Family::Python => self.python_packages(dirs, &top),
        };
        // Where Node looks for one: beside the manifest, then in each directory above it.
        let in_node_modules = |file: &str, package: &str| {
            let dirs = Path::new(file).ancestors().skip(1);
            let mut dirs = dirs.take_while(|dir| dir.starts_with(&top));
            dirs.any(|dir| dir.join("node_modules").join(package).exists())
        };
        let mut added = Vec::new();
        for (one, file) in now {
            if added.len() >= MAX_FILES {
                break;
            }
            // First, because the disk is slow to ask about each package of a large workspace.
            if !known.insert(one.key) {
                continue;
            }
            let is_installed = one.package.as_ref().is_some_and(|package| match family {
                Family::JavaScript => in_node_modules(file, package),
                Family::Python => installed.contains(package),
            });
            if !is_installed {
                added.push(Added {
                    package: one.package,
                    file: file.clone(),
                });
            }
        }
        added
    }

    /// What the virtual environments in use and around `dirs` hold.
    fn python_packages(&self, dirs: &[String], top: &str) -> Vec<String> {
        let around = dirs.iter().map(String::as_str).chain([top]);
        let around = around.flat_map(|dir| [join(dir, ".venv"), join(dir, "venv")]);
        let active = self.machine.var("VIRTUAL_ENV").map(str::to_owned);
        let mut disk = Disk::default();
        let mut packages = Vec::new();
        for environment in around.chain(active) {
            let lib = join(&environment, "lib");
            let versions = disk.entries(&lib);
            let places = versions.iter().map(|version| join(&lib, version));
            // `Lib/site-packages` on Windows, where `lib` is the same directory.
            for place in places.chain([join(&environment, "Lib")]) {
                for entry in disk.entries(&join(&place, "site-packages")).iter() {
                    let info = entry.strip_suffix(".dist-info");
                    // `typing_extensions-4.1.dist-info`.
                    let name = info.and_then(|info| info.split_once('-'));
                    packages.extend(name.map(|(name, _)| normalized(name)));
                }
            }
        }
        packages
    }
}

/// The nearest `package.json` of each directory, and those of the workspace around it.
fn javascript_manifests(dirs: &[String]) -> Vec<String> {
    let mut disk = Disk::default();
    let mut files = Vec::new();
    for dir in dirs {
        files.extend(nearest(dir, "package.json"));
        for root in disk.roots(dir) {
            if disk.is_workspace_root(&root) {
                let members = disk.workspace_members(&root);
                files.extend(members.iter().map(|member| join(member, "package.json")));
                files.push(join(&root, "package.json"));
            }
        }
    }
    files
}

/// The nearest `pyproject.toml` and the requirements files of each directory, and the
/// `listed` ones with those they include.
fn python_manifests(dirs: &[String], listed: &[String]) -> Vec<String> {
    let mut disk = Disk::default();
    let mut files = listed.to_vec();
    for dir in dirs {
        files.extend(nearest(dir, "pyproject.toml"));
        let names = disk.entries(dir);
        let names = names.iter().filter(|name| is_requirements(name));
        files.extend(names.map(|name| join(dir, name)));
    }
    let mut next = 0;
    while let Some(file) = files.get(next).cloned() {
        let text = read_at_most(&file, MAX_FILE_BYTES).unwrap_or_default();
        for included in text.lines().filter_map(included_file) {
            let included = join(&parent(&file), included);
            if files.len() < MAX_FILES && !files.contains(&included) {
                files.push(included);
            }
        }
        next += 1;
    }
    files
}

fn included_file(line: &str) -> Option<&str> {
    first(&REQUIREMENT_FILE, text::trim(line)).filter(|file| !file.contains("://"))
}

fn nearest(dir: &str, name: &str) -> Option<String> {
    let mut files = Path::new(dir).ancestors().map(|dir| dir.join(name));
    let found = files.find(|file| file.is_file())?;
    Some(found.to_string_lossy().into_owned())
}

/// The directory of the repository that `file` is in.
fn repository(file: &str) -> Option<String> {
    let mut dirs = Path::new(file).ancestors().skip(1);
    let top = dirs.find(|dir| fs::symlink_metadata(dir.join(".git")).is_ok())?;
    Some(top.to_string_lossy().into_owned())
}

fn parent(file: &str) -> String {
    let dir = Path::new(file).parent().unwrap_or(Path::new(""));
    dir.to_string_lossy().into_owned()
}

/// What a manifest declares, without a path on this machine.
struct Declared {
    /// Tells it from the others: the package's name, or the line that has the address.
    key: String,
    package: Option<String>,
}

impl Declared {
    fn package(name: &str) -> Self {
        Self {
            key: normalized(name),
            package: Some(name.to_owned()),
        }
    }

    fn remote(line: &str) -> Self {
        Self {
            key: line.to_owned(),
            package: None,
        }
    }
}

fn declared(file: &str, text: &str) -> Vec<Declared> {
    match file_name(file).as_str() {
        "package.json" => package_json(text),
        "pyproject.toml" => pyproject(text),
        _ => {
            let lines = text.lines().map(without_comment);
            lines.filter_map(requirement).collect()
        }
    }
}

fn without_comment(line: &str) -> &str {
    text::trim(line.split(" #").next().unwrap_or_default())
}

fn file_name(file: &str) -> String {
    let name = Path::new(file).file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// A workspace refers to its own packages by name.
fn own_name(file: &str, text: &str) -> Option<String> {
    let package: Value = (file_name(file) == "package.json")
        .then(|| serde_json::from_str(text).ok())
        .flatten()?;
    package["name"].as_str().map(normalized)
}

fn package_json(text: &str) -> Vec<Declared> {
    const TABLES: [&str; 4] = [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ];
    let text = text.trim_start_matches('\u{feff}');
    let package: Value = serde_json::from_str(text).unwrap_or_default();
    let tables = TABLES
        .iter()
        .filter_map(|table| package[*table].as_object());
    let mut out = Vec::new();
    for (name, version) in tables.flatten() {
        let version = version.as_str().unwrap_or_default();
        out.extend(match version.split_once(':') {
            Some(("workspace" | "file" | "link" | "portal", _)) => None,
            // `npm:other@1` installs `other`.
            Some(("npm", other)) => {
                let end = other.rfind('@').filter(|&at| at > 0);
                Some(Declared::package(&other[..end.unwrap_or(other.len())]))
            }
            Some(("catalog", _)) => Some(Declared::package(name)),
            Some(_) => Some(Declared::remote(version)),
            None if version.starts_with(['.', '~', '/']) && version.contains('/') => None,
            // `owner/repo`.
            None if version.contains('/') => Some(Declared::remote(version)),
            None => Some(Declared::package(name)),
        });
    }
    out
}

/// A line of a requirements file, or an item of a list in `pyproject.toml`.
fn requirement(line: &str) -> Option<Declared> {
    let is_remote = line.contains(" @ ") || line.contains("git+");
    if is_remote || (line.contains("://") && !line.starts_with('-')) {
        return (!line.contains("file:")).then(|| Declared::remote(line));
    }
    if line.starts_with(['-', '.', '/', '#']) {
        return None;
    }
    let mut harvest = Harvest::default();
    harvest.python_requirement(line);
    let name = harvest.names.into_iter().next()?;
    Some(Declared::package(&name))
}

/// The lists of the standard and of uv, and the tables of Poetry.
fn pyproject(text: &str) -> Vec<Declared> {
    let mut out: Vec<Declared> = Vec::new();
    // Where uv takes a package that a list names from, if not from a registry.
    let mut elsewhere = HashSet::new();
    let mut section = String::new();
    let mut in_list = false;
    for line in text.lines().map(without_comment) {
        let mut items = line;
        if !in_list {
            if line.starts_with('[') {
                section = line.trim_matches(['[', ']']).to_owned();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (text::trim(key).trim_matches('"'), text::trim(value));
            in_list = match section.as_str() {
                "project" => key == "dependencies",
                "tool.uv" => key == "dev-dependencies",
                "project.optional-dependencies" | "dependency-groups" => true,
                _ => false,
            };
            if section == "tool.uv.sources" {
                elsewhere.insert(normalized(key));
                if value.contains("git") || value.contains("url") {
                    out.push(Declared::remote(value));
                }
            }
            let is_poetry = section.starts_with("tool.poetry") && section.ends_with("dependencies");
            if is_poetry && key != "python" && !value.contains("path") {
                let is_remote = value.contains("git") || value.contains("url");
                out.push(match is_remote {
                    true => Declared::remote(value),
                    false => Declared::package(&normalized(key)),
                });
            }
            items = value;
        }
        if in_list && !items.starts_with('#') {
            // `{include-group = "test"}` names another list.
            let named = items.split('{').enumerate().map(|(at, part)| match at {
                0 => part,
                _ => part.split_once('}').map_or("", |(_, after)| after),
            });
            let named = named.flat_map(|part| all(&QUOTED, part));
            out.extend(named.filter_map(requirement));
            // Past the items, whose extras have a `]` of their own.
            let end = items.rfind(['"', '\'']).map_or(0, |at| at + 1);
            in_list = !items[end..].contains(']');
        }
    }
    out.retain(|one| one.package.is_none() || !elsewhere.contains(&one.key));
    out
}

#[cfg(test)]
mod tests;
