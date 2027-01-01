//! The dependencies in a manifest that the last commit does not have (ADR-0034).
//!
//! It reads only `package.json`, `pyproject.toml` and requirements files. It does not
//! say who added a dependency, because `git` cannot tell.

use super::{
    Disk, Harvest, MAX_FILE_BYTES, MAX_FILES, PARENT_LEVELS, QUOTED, REQUIREMENT_FILE, all, first,
    is_requirements, join, normalized,
};
use crate::machine;
use crate::project::{Project, git, read_at_most};
use crate::text;
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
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
    /// An install that names no package takes it, and not only one that names it.
    pub(crate) is_read: bool,
}

/// Where a command installs, and from what.
#[derive(Debug, Default)]
pub(crate) struct Sources {
    pub(crate) dirs: Vec<String>,
    /// The requirements files that it names.
    pub(crate) requirements: Vec<String>,
    /// The extras that it names, as `dev` in `pip install '.[dev]'`.
    pub(crate) extras: Vec<String>,
}

/// A manifest that an install can read, as [`Added::is_read`] says.
struct Manifest {
    path: String,
    is_read: bool,
}

impl Project<'_> {
    /// What the manifests in and around `sources` gained since the last commit, unless it is
    /// installed. A manifest that `git` cannot tell about has gained nothing.
    pub(crate) fn uncommitted(&self, family: Family, sources: &Sources) -> Vec<Added> {
        let dirs = &sources.dirs;
        let mut manifests = match family {
            Family::JavaScript => javascript_manifests(dirs),
            Family::Python => python_manifests(dirs, &sources.requirements),
        };
        manifests.retain(|one| Path::new(&one.path).is_file());
        let mut seen = HashSet::new();
        manifests.retain_mut(|one| {
            one.path = machine::canonical(&one.path);
            seen.insert(one.path.clone())
        });
        manifests.truncate(MAX_FILES);

        // Over all the files, so that a dependency moved between two is not an added one.
        let mut known = HashSet::new();
        let mut now = Vec::new();
        for (manifest, before) in self.with_committed(&manifests) {
            let before = declared(&manifest.path, &before);
            known.extend(before.dependencies.into_iter().map(|one| one.key));
            let text = read_at_most(&manifest.path, MAX_FILE_BYTES).unwrap_or_default();
            let text = declared(&manifest.path, &text);
            known.extend(text.own_name);
            now.extend(text.dependencies.into_iter().map(|one| (one, manifest)));
        }
        // First, because the disk is slow to ask about each package of a large workspace.
        now.retain(|(one, _)| known.insert(one.key.clone()));
        if now.is_empty() {
            return Vec::new();
        }
        let python = match family {
            Family::JavaScript => HashSet::new(),
            Family::Python => self.python_packages(dirs),
        };
        let added = now.into_iter().filter(|(one, manifest)| match family {
            Family::JavaScript => !in_node_modules(&manifest.path, &one.installed_as),
            Family::Python => !python.contains(&one.installed_as),
        });
        let added = added.map(|(one, manifest)| Added {
            package: one.package,
            is_read: manifest.is_read
                && one
                    .only_in
                    .is_none_or(|extra| sources.extras.contains(&extra)),
        });
        added.collect()
    }

    /// Each manifest with its text in the last commit, empty when that does not have it.
    /// One can be in a repository inside another, as a submodule is.
    fn with_committed<'m>(&self, manifests: &'m [Manifest]) -> Vec<(&'m Manifest, String)> {
        let mut repositories: Vec<(String, Vec<&Manifest>)> = Vec::new();
        for manifest in manifests {
            let Some(top) = repository(&manifest.path) else {
                continue;
            };
            match repositories.iter_mut().find(|(one, _)| *one == top) {
                Some((_, inside)) => inside.push(manifest),
                None => repositories.push((top, vec![manifest])),
            }
        }
        let mut found = Vec::new();
        for (top, inside) in repositories {
            let names = inside.iter().map(|one| {
                let name = Path::new(&one.path).strip_prefix(&top);
                let name = name.unwrap_or(Path::new("")).to_string_lossy();
                name.replace('\\', "/")
            });
            let names: Vec<String> = names.collect();
            let texts = git::committed(self.machine, &top, &names, self.online_until());
            let texts = texts.into_iter().flatten().map(Option::unwrap_or_default);
            found.extend(inside.into_iter().zip(texts));
        }
        found
    }

    /// What the virtual environments in use and around `dirs` hold.
    fn python_packages(&self, dirs: &[String]) -> HashSet<String> {
        let above = |dir| Path::new(dir).ancestors().take(PARENT_LEVELS);
        let around = dirs.iter().flat_map(above);
        let around = around.flat_map(|dir| [".venv", "venv"].map(|name| dir.join(name)));
        let around = around.map(|dir| dir.to_string_lossy().into_owned());
        let active = self.machine.var("VIRTUAL_ENV").map(str::to_owned);
        let mut disk = Disk::default();
        let mut packages = HashSet::new();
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
                    packages.extend(name.map(|(name, _)| python_key(name)));
                }
            }
        }
        packages
    }
}

/// Where Node looks for a package: beside the manifest, then in each directory above it.
fn in_node_modules(file: &str, name: &str) -> bool {
    let dirs = Path::new(file).ancestors().skip(1).take(PARENT_LEVELS);
    let mut places = dirs.map(|dir| dir.join("node_modules").join(name));
    places.any(|place| place.exists())
}

/// The nearest `package.json` of each directory, and those of its workspace.
fn javascript_manifests(dirs: &[String]) -> Vec<Manifest> {
    let mut disk = Disk::default();
    let nearest = dirs.iter().filter_map(|dir| nearest(dir, "package.json"));
    // Before the workspaces, which can use up the limit.
    let mut found: Vec<String> = nearest.collect();
    for own in found.iter().map(|file| parent(file)).collect::<Vec<_>>() {
        for root in disk.roots(&own) {
            if disk.is_workspace_root(&root) {
                let members = disk.workspace_members(&root);
                if own == root || members.contains(&own) {
                    let dirs = members.iter().chain([&root]);
                    found.extend(dirs.map(|dir| join(dir, "package.json")));
                }
            }
        }
    }
    let found = found.into_iter();
    found
        .map(|path| Manifest {
            path,
            is_read: true,
        })
        .collect()
}

/// The `listed` requirements files with those they include, then the nearest
/// `pyproject.toml` and the requirements files of each directory.
fn python_manifests(dirs: &[String], listed: &[String]) -> Vec<Manifest> {
    let mut read = Vec::new();
    let mut seen = HashSet::new();
    let mut waiting: VecDeque<String> = listed.iter().cloned().collect();
    while let Some(file) = waiting.pop_front().filter(|_| read.len() < MAX_FILES) {
        if !seen.insert(file.clone()) || !Path::new(&file).is_file() {
            continue;
        }
        let text = read_at_most(&file, MAX_FILE_BYTES).unwrap_or_default();
        let included = text.lines().filter_map(included_file);
        waiting.extend(included.map(|name| join(&parent(&file), name)));
        read.push(file);
    }
    let manifest = |is_read| move |path| Manifest { path, is_read };
    let mut found: Vec<Manifest> = read.into_iter().map(manifest(true)).collect();
    let projects = dirs.iter().filter_map(|dir| nearest(dir, "pyproject.toml"));
    found.extend(projects.map(manifest(listed.is_empty())));
    let mut disk = Disk::default();
    for dir in dirs {
        let names = disk.entries(dir);
        let names = names.iter().filter(|name| is_requirements(name));
        found.extend(names.map(|name| join(dir, name)).map(manifest(false)));
    }
    found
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
#[derive(Default)]
struct Declared {
    /// What it calls its own project. Another part of the project can depend on it.
    own_name: Option<String>,
    dependencies: Vec<Dependency>,
}

struct Dependency {
    /// Tells it from the others: the package's name, or the text that has the address.
    key: String,
    /// The name it has once it is installed.
    installed_as: String,
    package: Option<String>,
    /// The extra or the group that has it, which an install has to name.
    only_in: Option<String>,
}

impl Dependency {
    fn npm(name: &str, package: &str) -> Self {
        Self {
            key: package.to_lowercase(),
            installed_as: name.to_owned(),
            package: Some(package.to_owned()),
            only_in: None,
        }
    }

    fn python(name: &str) -> Self {
        Self {
            key: python_key(name),
            installed_as: python_key(name),
            package: Some(normalized(name)),
            only_in: None,
        }
    }

    fn remote(installed_as: String, address: &str) -> Self {
        Self {
            key: format!("{installed_as} {address}"),
            installed_as,
            package: None,
            only_in: None,
        }
    }
}

/// PyPI reads `-`, `_` and `.` as the same.
fn python_key(name: &str) -> String {
    normalized(name).replace('.', "-")
}

/// Both names are one package to the registry of this family.
pub(crate) fn is_same_package(family: Family, one: &str, other: &str) -> bool {
    match family {
        Family::JavaScript => one.eq_ignore_ascii_case(other),
        Family::Python => python_key(one) == python_key(other),
    }
}

fn declared(file: &str, text: &str) -> Declared {
    match file_name(file) {
        "package.json" => package_json(text),
        "pyproject.toml" => pyproject(text),
        _ => {
            let lines = text.lines().map(without_comment);
            Declared {
                own_name: None,
                dependencies: lines.filter_map(requirement).collect(),
            }
        }
    }
}

fn without_comment(line: &str) -> &str {
    text::trim(line.split(" #").next().unwrap_or_default())
}

pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or_default()
}

fn package_json(text: &str) -> Declared {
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
    let mut dependencies = Vec::new();
    for (name, version) in tables.flatten() {
        let version = version.as_str().unwrap_or_default();
        dependencies.extend(match version.split_once(':') {
            Some(("workspace" | "file" | "link" | "portal", _)) => None,
            // Yarn's `npm:^1` is only a version, and `npm:other@1` installs `other`.
            Some(("npm", version))
                if !version.starts_with(|c: char| c == '@' || c.is_alphabetic()) =>
            {
                Some(Dependency::npm(name, name))
            }
            Some(("npm", other)) => {
                let end = other.rfind('@').filter(|&at| at > 0);
                Some(Dependency::npm(name, &other[..end.unwrap_or(other.len())]))
            }
            // `patch:` changes a package from the registry.
            Some(("catalog" | "patch", _)) => Some(Dependency::npm(name, name)),
            Some(_) => Some(Dependency::remote(name.clone(), version)),
            None if version.starts_with(['.', '~', '/']) && version.contains('/') => None,
            // `owner/repo`.
            None if version.contains('/') => Some(Dependency::remote(name.clone(), version)),
            None => Some(Dependency::npm(name, name)),
        });
    }
    Declared {
        own_name: package["name"].as_str().map(str::to_lowercase),
        dependencies,
    }
}

/// A line of a requirements file, or an item of a list in `pyproject.toml`.
fn requirement(line: &str) -> Option<Dependency> {
    let is_remote = line.contains(" @ ") || line.contains("git+");
    if is_remote || (line.contains("://") && !line.starts_with('-')) {
        let name = match line.split_once(" @ ") {
            Some((name, _)) => name.split('[').next().unwrap_or_default(),
            None => name_in_address(line),
        };
        let name = python_key(name);
        return (!line.contains("file:")).then(|| Dependency::remote(name, line));
    }
    if line.starts_with(['-', '.', '/', '#']) {
        return None;
    }
    let mut harvest = Harvest::default();
    harvest.python_requirement(line);
    let name = harvest.names.into_iter().next()?;
    Some(Dependency::python(&name))
}

/// `foo` in `git+https://…/foo.git@v1`, `…#egg=foo` and `https://…/foo-1.0-py3-none-any.whl`.
fn name_in_address(address: &str) -> &str {
    if let Some((_, egg)) = address.split_once("#egg=") {
        return egg.split(['[', '&']).next().unwrap_or_default();
    }
    let path = address.split('#').next().unwrap_or_default();
    let file = file_name(path.trim_end_matches('/'));
    match file.ends_with(".whl") || file.ends_with(".tar.gz") || file.ends_with(".zip") {
        true => file.split('-').next().unwrap_or_default(),
        false => file
            .split('@')
            .next()
            .unwrap_or_default()
            .trim_end_matches(".git"),
    }
}

/// The lists of the standard and of uv, and the tables of Poetry.
fn pyproject(text: &str) -> Declared {
    let mut own_name = None;
    let mut out: Vec<Dependency> = Vec::new();
    // Where uv takes a package that a list names from, if not from a registry.
    let mut elsewhere = HashSet::new();
    let mut section = String::new();
    let mut in_list = false;
    let mut only_in = None;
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
            if key == "name" && matches!(&*section, "project" | "tool.poetry") {
                own_name = first(&QUOTED, value).map(python_key);
            }
            only_in = (section != "project" && section != "tool.poetry.dependencies")
                .then(|| key.to_owned());
            in_list = match section.as_str() {
                "project" => key == "dependencies",
                "tool.uv" => key == "dev-dependencies",
                "project.optional-dependencies" | "dependency-groups" => true,
                _ => false,
            };
            if section == "tool.uv.sources" {
                elsewhere.insert(python_key(key));
                if value.contains("git") || value.contains("url") {
                    out.push(Dependency::remote(python_key(key), value));
                }
            }
            let is_poetry = section.starts_with("tool.poetry") && section.ends_with("dependencies");
            if is_poetry && key != "python" && !value.contains("path") {
                let is_remote = value.contains("git") || value.contains("url");
                let one = match is_remote {
                    true => Dependency::remote(python_key(key), value),
                    false => Dependency::python(key),
                };
                out.push(Dependency {
                    only_in: only_in.clone(),
                    ..one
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
            out.extend(named.filter_map(requirement).map(|one| Dependency {
                only_in: only_in.clone(),
                ..one
            }));
            // Past the items, whose extras have a `]` of their own.
            let end = items.rfind(['"', '\'']).map_or(0, |at| at + 1);
            in_list = !items[end..].contains(']');
        }
    }
    out.retain(|one| one.package.is_none() || !elsewhere.contains(&one.key));
    Declared {
        own_name,
        dependencies: out,
    }
}

#[cfg(test)]
mod tests;
