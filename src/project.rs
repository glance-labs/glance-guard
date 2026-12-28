//! What the guard knows about the project a call runs in, read when first asked for.
//!
//! It owns every file the guard reads to decide and every cache over them, so a
//! call works each answer out at most once. Granting an exemption takes `&mut`,
//! so only the owner's commands can do it (ADR-0003).

mod baseline;
mod dependencies;
mod egress;
mod git;
mod grants;
mod history;
mod log;
mod manifests;
mod secrets;
mod switch;

use crate::machine::{self, Machine};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::cell::{OnceCell, RefCell};
use std::collections::HashSet;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::time::Instant;

pub(crate) use baseline::Baseline;
pub(crate) use dependencies::{Dependency, with_extras};
pub(crate) use history::{ManifestHistory, Reads};
pub(crate) use log::TracedSend;
pub(crate) use manifests::{
    MANIFESTS, can_declare, file_name, is_declaring, named_by_owner, normalized,
};
pub(crate) use secrets::{Secrets, holds_credentials, sensitive_file};
pub(crate) use switch::{PAUSES, Switch};

const GUARD: &str = "glance-guard";

pub(crate) struct Project<'a> {
    pub(crate) machine: &'a Machine,
    /// The call's working directory, as the host wrote it.
    pub(crate) cwd: String,
    state_dir: OnceCell<String>,
    baselines: RefCell<Option<Value>>,
    hosts: OnceCell<HashSet<String>>,
    grants: OnceCell<grants::Grants>,
    /// One for the whole call, so that its limits hold for all it reads.
    disk: RefCell<manifests::Disk>,
    manifests: OnceCell<manifests::Manifests>,
    secrets: OnceCell<Secrets>,
    online_until: OnceCell<Instant>,
}

impl<'a> Project<'a> {
    pub(crate) fn new(machine: &'a Machine, cwd: &str) -> Self {
        Self {
            machine,
            cwd: cwd.to_owned(),
            state_dir: OnceCell::new(),
            baselines: RefCell::new(None),
            hosts: OnceCell::new(),
            grants: OnceCell::new(),
            disk: RefCell::default(),
            manifests: OnceCell::new(),
            secrets: OnceCell::new(),
            online_until: OnceCell::new(),
        }
    }

    /// Where this project's state lives.
    ///
    /// Named by the real path, because the hook gets the host's spelling of it
    /// and the CLI gets the system's, and both have to find the same directory.
    pub(crate) fn state_dir(&self) -> &str {
        self.state_dir.get_or_init(|| {
            let text = self.dir();
            let real = machine::real_path(&text).unwrap_or(text);
            machine::resolve(&self.machine.glance_home, &short_hash(&real))
        })
    }

    /// The size of the regular file at `path`, in bytes.
    pub(crate) fn file_size(&self, path: &str) -> Option<u64> {
        let found = fs::metadata(path).ok()?;
        found.is_file().then_some(found.len())
    }

    pub(crate) fn is_guard_source(&self, dir: &str) -> bool {
        // Only a small regular file: a pipe or a device would never end.
        let file = |name| {
            let path = machine::resolve(dir, name);
            let size = self.file_size(&path).filter(|&size| size <= 1 << 20);
            size.and_then(|_| read(&path)).unwrap_or_default()
        };
        let npm: Value = serde_json::from_str(&file("package.json")).unwrap_or_default();
        npm["name"] == GUARD || cargo_package(&file("Cargo.toml")) == Some(GUARD)
    }

    fn dir(&self) -> String {
        machine::resolve(&self.machine.process_dir, &self.cwd)
    }

    fn state_file(&self, name: &str) -> String {
        machine::resolve(self.state_dir(), name)
    }

    fn state_json(&self, name: &str) -> Option<Value> {
        serde_json::from_str(&read(&self.state_file(name))?).ok()
    }

    fn write_state(&self, name: &str, value: &Value) -> io::Result<()> {
        let text = serde_json::to_string_pretty(value)? + "\n";
        self.open_state(name, OpenOptions::new().write(true).truncate(true))?
            .write_all(text.as_bytes())
    }

    /// One write per line, so that hooks running at once do not mix their lines.
    fn append_state(&self, name: &str, line: &Value) -> io::Result<()> {
        self.open_state(name, OpenOptions::new().append(true))?
            .write_all(format!("{line}\n").as_bytes())
    }

    fn open_state(&self, name: &str, options: &mut OpenOptions) -> io::Result<File> {
        open_private(self.state_dir(), &self.state_file(name), options)
    }
}

/// Opens a file only the owner can read, and makes its directory.
fn open_private(dir_path: &str, file: &str, options: &mut OpenOptions) -> io::Result<File> {
    let mut dir = DirBuilder::new();
    dir.recursive(true);
    options.create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        dir.mode(0o700);
        options.mode(0o600);
    }
    dir.create(dir_path)?;
    options.open(file)
}

/// The `name` in the `[package]` section of a `Cargo.toml`.
fn cargo_package(text: &str) -> Option<&str> {
    let before = |line: &&str| !line.starts_with("[package]");
    let lines = text.lines().map(str::trim).skip_while(before).skip(1);
    let mut keys = lines.take_while(|line| !line.starts_with('['));
    keys.find_map(|line| {
        let (key, value) = line.split_once('=')?;
        let value = value.split(['"', '\'']).nth(1);
        value.filter(|_| key.trim() == "name")
    })
}

/// A file's text, with each byte that is not UTF-8 replaced, so that one bad
/// byte cannot hide the secrets or the grants around it.
///
/// Only a regular file: a named pipe would hold the guard until something writes to it.
fn read(path: &str) -> Option<String> {
    /// A larger file is not read, so that it cannot fill the memory.
    const LIMIT: u64 = 2 << 30;
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let mut file = File::open(path).ok()?.take(LIMIT + 1);
    file.read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= LIMIT).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// Names a thing in the guard's state without saying what it is.
fn short_hash(text: &str) -> String {
    let hash = Sha256::digest(text);
    hash.iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests;
