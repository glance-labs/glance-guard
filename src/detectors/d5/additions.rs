//! Which packages an install brings in because a manifest gained them since the last
//! commit (ADR-0034).
//!
//! It reads the command and asks the project. The gates stay with D5.

use super::limit;
use crate::case::Case;
use crate::project::{Added, Family, Sources, file_name, is_same_package};
use crate::shell::{self, Install, Script};
use std::cell::OnceCell;
use std::collections::HashSet;
use std::path::Path;

/// Directories that one command is followed into.
const MAX_DIRS: usize = 20;

/// Requirements files that one command names. D5 asks past it.
const MAX_LISTED: usize = 200;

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
    /// The names of the files it writes, without those outside [`Self::dirs`].
    writes: Vec<String>,
    /// As [`Sources::extras`].
    extras: Vec<String>,
}

/// What an install takes from manifests.
pub(super) enum FromManifests {
    Packages(Vec<Added>),
    /// They cannot be read before the command runs, and why.
    Unread(String),
}

fn family(install: &Install) -> Option<Family> {
    match install.manager.as_str() {
        "npm" | "pnpm" | "yarn" | "bun" | "npx" | "pnpx" | "bunx" => Some(Family::JavaScript),
        "pip" | "pip3" | "uv" | "uvx" | "pipx" | "poetry" | "pdm" => Some(Family::Python),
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

    /// A manifest has this package and the last commit does not.
    pub(super) fn has(&self, install: &Install, package: &str) -> bool {
        let Some(family) = family(install) else {
            return false;
        };
        let mut names = self
            .added(family)
            .iter()
            .filter_map(|one| one.package.as_ref());
        names.any(|name| is_same_package(family, name, package))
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
        let listed: Vec<&str> = self.listed().into_iter().map(file_name).collect();
        let is_read = |file: &&String| match family {
            Family::JavaScript => *file == "package.json",
            Family::Python if listed.is_empty() => *file == "pyproject.toml",
            Family::Python => listed.contains(&file.as_str()),
        };
        if let Some(file) = self.command().writes.iter().find(is_read) {
            return FromManifests::Unread(format!(
                "the same command writes `{file}`, so what it installs cannot be read before it runs"
            ));
        }
        if family == Family::Python && listed.len() > MAX_LISTED {
            return FromManifests::Unread(format!(
                "the command names more than {MAX_LISTED} requirements files"
            ));
        }
        let added = self.added(family).iter();
        FromManifests::Packages(added.filter(|one| one.is_read).cloned().collect())
    }

    fn added(&self, family: Family) -> &[Added] {
        let cell = match family {
            Family::JavaScript => &self.javascript,
            Family::Python => &self.python,
        };
        cell.get_or_init(|| {
            let Command { dirs, extras, .. } = self.command();
            let listed = self.listed().into_iter().take(MAX_LISTED);
            let listed = listed.flat_map(|file| dirs.iter().map(move |dir| (file, dir)));
            let sources = Sources {
                dirs: dirs.clone(),
                requirements: listed
                    .filter_map(|(file, dir)| self.resolve(file, dir))
                    .collect(),
                extras: extras.clone(),
            };
            self.case.project.uncommitted(family, &sources)
        })
    }

    /// The requirements files that the command installs from, each once.
    fn listed(&self) -> Vec<&'a str> {
        let installs = self.installs.iter();
        let files = installs.flat_map(|install| &install.requirement_files);
        let mut seen = HashSet::new();
        let files = files.map(String::as_str);
        files.filter(|file| seen.insert(*file)).collect()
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
                extras: Vec::new(),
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
        for invocation in &script.commands {
            if matches!(invocation.name(), "npm" | "pnpm" | "yarn" | "bun") {
                let places = places(&invocation.args).take(MAX_DIRS);
                let places = places.filter_map(|place| self.resolve(place, &dir));
                command.dirs.extend(places);
            }
            let named = invocation.args.iter().filter_map(|word| {
                let (_, extras) = word.split_once('[')?;
                Some(extras.split(']').next().unwrap_or_default().split(','))
            });
            let named = named.flatten().map(|extra| extra.trim().to_owned());
            command.extras.extend(named);
        }
        command.dirs.truncate(MAX_DIRS);
        for target in &script.writes {
            let mut places = command.dirs.iter();
            let is_inside = places.any(|dir| {
                let path = self.resolve(&target.raw, dir);
                path.is_some_and(|path| {
                    Path::new(&path).starts_with(&start)
                        || Path::new(&path).parent() == Some(Path::new(dir))
                })
            });
            if is_inside {
                command.writes.push(file_name(&target.raw).to_owned());
            }
        }
        for nested in &script.nested {
            self.follow(nested, command);
        }
    }
}

/// `ui` in `npm --prefix ui install` and `npm --prefix=ui install`.
fn places(args: &[String]) -> impl Iterator<Item = &str> {
    let is_place = |flag: &str| matches!(flag, "--prefix" | "-C" | "--dir" | "--cwd");
    let next = args.iter().skip(1).map(Some).chain([None]);
    args.iter()
        .zip(next)
        .filter_map(move |(word, next)| match word.split_once('=') {
            Some((flag, place)) => is_place(flag).then_some(place),
            None => next.filter(|_| is_place(word)).map(String::as_str),
        })
}

/// It installs what a manifest declares, as well as what it names.
fn reads_manifest(install: &Install) -> bool {
    match family(install) {
        Some(Family::JavaScript) if install.global => false,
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
