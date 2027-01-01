//! Which packages an install brings in because a manifest gained them since the last
//! commit (ADR-0034).
//!
//! It reads the command and asks the project. The gates stay with D5.

use super::limit;
use crate::case::Case;
use crate::project::{Added, Family};
use crate::shell::{self, Install, Script};
use std::cell::OnceCell;
use std::path::Path;

/// Directories that one command is followed into.
const MAX_DIRS: usize = 20;

pub(super) struct Additions<'a> {
    case: &'a Case<'a>,
    installs: &'a [Install],
    command: OnceCell<Command>,
    javascript: OnceCell<Vec<Added>>,
    python: OnceCell<Vec<Added>>,
}

/// What the whole command line does, in no order.
struct Command {
    /// Where it can run an install.
    dirs: Vec<String>,
    /// The names of the files it writes.
    writes: Vec<String>,
}

/// What an install takes from manifests.
pub(super) enum FromManifests {
    Packages(Vec<Added>),
    /// The command changes this manifest itself, so what it has now says little.
    ChangedFirst(String),
}

pub(super) fn family(install: &Install) -> Option<Family> {
    match install.manager.as_str() {
        "npm" | "pnpm" | "yarn" | "bun" => Some(Family::JavaScript),
        "pip" | "pip3" | "uv" | "poetry" | "pdm" => Some(Family::Python),
        _ => None,
    }
}

impl<'a> Additions<'a> {
    pub(super) fn new(case: &'a Case<'a>, installs: &'a [Install]) -> Self {
        Self {
            case,
            installs,
            command: OnceCell::new(),
            javascript: OnceCell::new(),
            python: OnceCell::new(),
        }
    }

    /// The manifest that gained this package, if the last commit does not have it.
    pub(super) fn has(&self, install: &Install, package: &str) -> bool {
        let same = |added: &Added| {
            let name = added.package.as_deref().unwrap_or_default();
            name.eq_ignore_ascii_case(package)
        };
        family(install).is_some_and(|family| self.added(family).iter().any(same))
    }

    /// For the first install of each family that reads manifests, what all of them take.
    pub(super) fn of_manifests(&self) -> Vec<(&'a Install, FromManifests)> {
        let families = [Family::JavaScript, Family::Python].into_iter();
        let found = families.filter_map(|one| {
            let mut installs = self.installs.iter();
            let install = installs.find(|it| family(it) == Some(one) && reads_manifest(it))?;
            Some((install, self.taken(one)))
        });
        found.collect()
    }

    fn taken(&self, family: Family) -> FromManifests {
        let listed: Vec<&str> = self.listed().map(file_name).collect();
        let is_read = |file: &str| match family {
            Family::JavaScript => file == "package.json",
            Family::Python if listed.is_empty() => file == "pyproject.toml",
            Family::Python => file != "pyproject.toml" || listed.contains(&file),
        };
        let mut writes = self.command().writes.iter();
        let written = writes.find(|file| match family {
            Family::JavaScript => is_read(file),
            Family::Python if listed.is_empty() => is_read(file),
            Family::Python => listed.contains(&file.as_str()),
        });
        if let Some(file) = written {
            return FromManifests::ChangedFirst(file.clone());
        }
        let added = self.added(family).iter();
        let read = added.filter(|added| is_read(file_name(&added.file)));
        FromManifests::Packages(read.cloned().collect())
    }

    fn added(&self, family: Family) -> &[Added] {
        let cell = match family {
            Family::JavaScript => &self.javascript,
            Family::Python => &self.python,
        };
        cell.get_or_init(|| {
            let dirs = &self.command().dirs;
            let listed = self.listed().take(MAX_DIRS);
            let listed = listed.flat_map(|file| dirs.iter().map(move |dir| (file, dir)));
            let listed = listed.filter_map(|(file, dir)| self.resolve(file, dir));
            let listed: Vec<String> = listed.collect();
            self.case.project.uncommitted(family, dirs, &listed)
        })
    }

    /// The requirements files that the command installs from.
    fn listed(&self) -> impl Iterator<Item = &'a str> {
        let installs = self.installs.iter();
        installs
            .flat_map(|install| &install.requirement_files)
            .map(String::as_str)
    }

    fn resolve(&self, path: &str, dir: &str) -> Option<String> {
        let path = self.case.resolve(path, dir).ok()?;
        Some(path.to_string())
    }

    fn command(&self) -> &Command {
        self.command.get_or_init(|| {
            let call = self.case.call;
            let script = shell::read(call.command(), &call.cwd, limit(self.case));
            let mut command = Command {
                dirs: self.resolve(".", &call.cwd).into_iter().collect(),
                writes: Vec::new(),
            };
            self.follow(&script, &mut command);
            command
        })
    }

    fn follow(&self, script: &Script, command: &mut Command) {
        let Some(start) = command.dirs.first().cloned() else {
            return;
        };
        let mut dir = start.clone();
        for cd in script.cds.iter().take(MAX_DIRS) {
            if let Some(next) = self.resolve(cd, &dir) {
                command.dirs.push(next.clone());
                dir = next;
            }
        }
        // `npm --prefix ui install`.
        for invocation in &script.commands {
            let words = invocation.args.windows(2);
            let place = |words: &&[String]| {
                matches!(words[0].as_str(), "--prefix" | "-C" | "--dir" | "--cwd")
            };
            let places = words.filter(place);
            let places = places.filter_map(|words| self.resolve(&words[1], &dir));
            command.dirs.extend(places.take(MAX_DIRS));
        }
        command.dirs.truncate(MAX_DIRS);
        let writes = script.writes.iter();
        let writes = writes.map(|target| file_name(&target.raw).to_owned());
        command.writes.extend(writes);
        for nested in &script.nested {
            self.follow(nested, command);
        }
    }
}

/// It installs what a manifest declares, as well as what it names.
fn reads_manifest(install: &Install) -> bool {
    match family(install) {
        Some(Family::JavaScript) => {
            let subcommand = install.subcommand.as_str();
            matches!(subcommand, "install" | "i" | "add")
                || (subcommand.is_empty() && install.manager == "yarn")
        }
        // With no name and no file it installs a project, as in `pip install -e .`.
        Some(Family::Python) => {
            let is_install = matches!(&*install.subcommand, "install" | "pip install");
            let names_nothing = install.packages.is_empty() && !install.remote_source;
            is_install && (names_nothing || !install.requirement_files.is_empty())
        }
        None => false,
    }
}

fn file_name(path: &str) -> &str {
    let name = Path::new(path).file_name();
    name.and_then(|name| name.to_str()).unwrap_or(path)
}
