//! What each manifest had before the agent first wrote it in a session (ADR-0034).
//!
//! One file for a session and not for a project, because an agent can write a manifest
//! from one directory and install from another.
//!
//! ponytail: nothing deletes the file of an old session. Each holds a line for each
//! manifest the session wrote. Delete by age if they add up.

use super::dependencies::{self, Dependency};
use super::manifests::{Manifests, Written, names_in, normalized};
use super::{Project, open_private};
use crate::config::D5_MANIFESTS_MS;
use crate::machine;
use serde_json::{Value, json};
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const DIR: &str = "manifests";
/// Past it no more manifests are saved: a hook that runs too long to read them gives no
/// verdict at all.
const MAX_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) struct ManifestHistory<'a> {
    project: &'a Project<'a>,
    file: String,
    written: Written,
    /// The names around each directory, without what they gained.
    known: RefCell<HashMap<String, Rc<HashSet<String>>>>,
    gained: RefCell<HashMap<Reads, Rc<Vec<Dependency>>>>,
    reached: RefCell<HashMap<Reads, Rc<HashSet<String>>>>,
    /// The names in the manifests the agent wrote, as they are now.
    now: OnceCell<HashSet<String>>,
}

/// The manifests an install takes packages from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Reads {
    /// What npm reads in this directory.
    Npm(String),
    /// The `pyproject.toml` around this directory, all of it.
    Python(String),
    /// The project in this directory with these extras, which is what pip installs.
    Local(String, Vec<String>),
    /// This requirements file.
    Requirements(String),
}

impl<'a> Project<'a> {
    pub(crate) fn manifest_history(&'a self, session: &str) -> ManifestHistory<'a> {
        let until = self.machine.until(Duration::from_millis(D5_MANIFESTS_MS));
        self.disk.borrow_mut().until = Some(until);
        let id = super::short_hash(session);
        let dir = machine::resolve(&self.machine.glance_home, DIR);
        let file = machine::resolve(&dir, &format!("{id}.jsonl"));
        ManifestHistory {
            project: self,
            written: saved(&file),
            file,
            known: RefCell::default(),
            gained: RefCell::default(),
            reached: RefCell::default(),
            now: OnceCell::new(),
        }
    }
}

/// Two hooks at once can both save a manifest. The first line is from before either write.
fn saved(file: &str) -> Written {
    let mut written = Written::new();
    for line in super::read(file).unwrap_or_default().lines() {
        let line: Value = serde_json::from_str(line).unwrap_or_default();
        let Some(path) = line["file"].as_str() else {
            continue;
        };
        let names = line["names"].as_array().into_iter().flatten();
        let names = names.filter_map(|name| Some(name.as_str()?.to_owned()));
        written
            .entry(path.to_owned())
            .or_insert_with(|| names.collect());
    }
    written
}

impl ManifestHistory<'_> {
    /// Saves each manifest in `paths`, which are real paths, unless this session has saved
    /// it before.
    pub(crate) fn save(&mut self, paths: &[String]) -> io::Result<()> {
        let mut lines = String::new();
        for path in paths {
            let path = path.clone();
            if self.written.contains_key(&path) {
                continue;
            }
            let text = self.project.disk.borrow_mut().text(path.clone());
            let names = match text {
                Some(text) => {
                    let mut names = names_in(&path, &text);
                    names.extend(dependencies::broken_keys(&path, &text));
                    let declared = dependencies::declared(&path, &text, None);
                    names.extend(declared.iter().map(Dependency::key));
                    names
                }
                // Unread, so what it gains cannot be told from what it had. With no time
                // left all it has counts as gained.
                None if fs::metadata(&path).is_ok() && !self.is_late() => continue,
                None => HashSet::new(),
            };
            lines += &format!("{}\n", json!({ "file": path, "names": names }));
            self.written.insert(path, names);
        }
        let size = fs::metadata(&self.file).map_or(0, |found| found.len());
        if lines.is_empty() || size + lines.len() as u64 > MAX_BYTES {
            return Ok(());
        }
        let dir = machine::resolve(&self.project.machine.glance_home, DIR);
        // One write, so that hooks running at once do not mix their lines.
        open_private(&dir, &self.file, OpenOptions::new().append(true))?.write_all(lines.as_bytes())
    }

    /// The time for reading is over, so what was read last is not all there is.
    pub(crate) fn is_late(&self) -> bool {
        self.project.disk.borrow().is_late()
    }

    /// The agent has written no manifest in this session.
    pub(crate) fn is_empty(&self) -> bool {
        self.written.is_empty()
    }

    /// The project had this package before the agent wrote its manifests.
    pub(crate) fn had(&self, name: &str) -> bool {
        match self.is_empty() {
            true => self.project.pins_package(name),
            false => self
                .known_around(&self.project.dir())
                .contains(&normalized(name)),
        }
    }

    /// A manifest that the agent wrote names this package now.
    pub(crate) fn wrote(&self, name: &str) -> bool {
        let now = self.now.get_or_init(|| {
            let mut disk = self.project.disk.borrow_mut();
            let mut names = HashSet::new();
            for file in self.written.keys() {
                let text = disk.text(file.clone()).unwrap_or_default();
                names.extend(names_in(file, &text));
            }
            names
        });
        now.contains(&normalized(name))
    }

    /// What the manifests of an install declare now, and the project did not have before.
    /// Worked out once for each, because one command can hold many installs.
    pub(crate) fn gained(&self, reads: &Reads) -> Rc<Vec<Dependency>> {
        if let Some(gained) = self.gained.borrow().get(reads) {
            return gained.clone();
        }
        let gained = Rc::new(self.find_gained(reads));
        let mut cache = self.gained.borrow_mut();
        cache.insert(reads.clone(), gained.clone());
        gained
    }

    fn find_gained(&self, reads: &Reads) -> Vec<Dependency> {
        let mut gained = Vec::new();
        let mut seen = HashSet::new();
        if self.is_empty() {
            return gained;
        }
        // uv takes a `pyproject.toml` after `-r` too.
        let extras: Option<&[String]> = match reads {
            Reads::Local(_, extras) => Some(extras),
            Reads::Requirements(_) => Some(&[]),
            Reads::Npm(_) | Reads::Python(_) => None,
        };
        for file in self.files(reads) {
            let Some(before) = self.written.get(&file) else {
                continue;
            };
            // Around the manifest, which many installs can share.
            let dir = Path::new(&file).parent().unwrap_or(Path::new(""));
            let dir = dir.to_string_lossy();
            let text = self.project.disk.borrow_mut().text(file.clone());
            for new in dependencies::declared(&file, &text.unwrap_or_default(), extras) {
                // Before the names around it, which can take a read of the whole workspace.
                if before.contains(&new.key()) || !seen.insert(new.key()) {
                    continue;
                }
                let known = matches!(&new, Dependency::Package(name)
                    if self.had(name) || self.known_around(&dir).contains(name));
                if !known {
                    gained.push(new);
                }
            }
        }
        for project in self.local_projects(reads) {
            for new in self.gained(&project).iter() {
                if seen.insert(new.key()) {
                    gained.push(new.clone());
                }
            }
        }
        gained
    }

    /// The projects that a requirements file installs, as with a line `-e .`.
    fn local_projects(&self, reads: &Reads) -> Vec<Reads> {
        if !matches!(reads, Reads::Requirements(_)) {
            return Vec::new();
        }
        let files = self.files(reads);
        let found = self.project.disk.borrow_mut().local_projects(&files);
        let found = found.into_iter();
        found
            .map(|(dir, extras)| Reads::Local(dir, extras))
            .collect()
    }

    /// The install reads one of `paths`, which are real paths, or would once it is there.
    pub(crate) fn reads_any(&self, reads: &Reads, paths: &[&str]) -> bool {
        let reached = self.reached(reads);
        paths.iter().any(|path| reached.contains(*path))
    }

    /// Each file of an install, with its own manifest also when that is not there yet.
    /// Worked out once for each, as in [`gained`](Self::gained).
    fn reached(&self, reads: &Reads) -> Rc<HashSet<String>> {
        if let Some(reached) = self.reached.borrow().get(reads) {
            return reached.clone();
        }
        let (dir, name) = reads.place();
        let own = machine::resolve(&dir, &name);
        let own = self.project.disk.borrow_mut().real(&own);
        let mut files: HashSet<String> = self.files(reads).into_iter().chain([own]).collect();
        for project in self.local_projects(reads) {
            files.extend(self.reached(&project).iter().cloned());
        }
        let files = Rc::new(files);
        let mut cache = self.reached.borrow_mut();
        cache.insert(reads.clone(), files.clone());
        files
    }

    /// By their real paths.
    fn files(&self, reads: &Reads) -> Vec<String> {
        let mut disk = self.project.disk.borrow_mut();
        let files = match reads {
            Reads::Npm(dir) => disk.npm_reads(dir),
            Reads::Python(dir) => disk.python_reads(dir),
            Reads::Local(dir, _) => vec![machine::resolve(dir, "pyproject.toml")],
            Reads::Requirements(file) => disk.requirements_reads(file),
        };
        files.iter().map(|file| disk.real(file)).collect()
    }

    fn known_around(&self, dir: &str) -> Rc<HashSet<String>> {
        if let Some(known) = self.known.borrow().get(dir) {
            return known.clone();
        }
        let read = Manifests::read(&mut self.project.disk.borrow_mut(), dir, &self.written);
        let known = Rc::new(read.names);
        self.known
            .borrow_mut()
            .insert(dir.to_owned(), known.clone());
        known
    }
}

impl Reads {
    /// The directory of the install's own manifest, and the manifest's name.
    fn place(&self) -> (String, String) {
        match self {
            Self::Npm(dir) => (dir.clone(), "package.json".to_owned()),
            Self::Python(dir) | Self::Local(dir, _) => (dir.clone(), "pyproject.toml".to_owned()),
            Self::Requirements(file) => {
                let (dir, name) = file.rsplit_once(['/', '\\']).unwrap_or(("", file));
                (dir.to_owned(), name.to_owned())
            }
        }
    }
}

#[cfg(test)]
mod tests;
