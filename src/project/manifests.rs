//! The packages a project already has (D5's first gate, and D7).
//!
//! The readers are generous on purpose (ADR-0011): where a format can be read
//! two ways they take the one that yields more names. They still stay inside
//! dependency sections and lockfile entries.

use super::Project;
use super::dependencies::{self, Dependency, local_project, own_name};
use crate::config::D5_ONLINE_MS;
use crate::machine;
use crate::text::{self, is_space};
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub(crate) const MANIFESTS: [&str; 6] = [
    "package.json",
    "pyproject.toml",
    "Pipfile",
    "go.mod",
    "Cargo.toml",
    "Gemfile",
];

/// What a package manager writes once it has chosen the versions.
const LOCKFILES: [&str; 12] = [
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lock",
    "Pipfile.lock",
    "poetry.lock",
    "uv.lock",
    "pdm.lock",
    "go.sum",
    "Cargo.lock",
    "Gemfile.lock",
];

/// Directories of installed or built files. `node_modules` alone would use up the limits.
const SKIPPED_DIRS: [&str; 15] = [
    "node_modules",
    ".git",
    "dist",
    "build",
    "out",
    "target",
    "coverage",
    "venv",
    ".venv",
    "env",
    ".tox",
    "vendor",
    ".next",
    ".cache",
    "__pycache__",
];

const MAX_FILES: usize = 200;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// A large project's lockfile is bigger than any manifest.
const MAX_LOCKFILE_BYTES: u64 = 16 * 1024 * 1024;
/// All the files one [`Disk`] reads. Past it a file counts as unread.
const MAX_BYTES: u64 = 48 * 1024 * 1024;
const WALK_DEPTH: usize = 3;
const PARENT_LEVELS: usize = 6;

/// Directories listed and paths checked in one call. A manifest can ask for
/// millions with a list of `**` patterns, and a guard that runs long lets the
/// call through. Past it D5 asks about a name in the command, and misses what a
/// manifest gained.
const MAX_LOOKUPS: usize = 50_000;

/// What the project's manifests and lockfiles say.
pub(super) struct Manifests {
    /// In the form [`normalized`] gives.
    pub(super) names: HashSet<String>,
    binaries: HashSet<String>,
}

impl Project<'_> {
    /// A manifest or lockfile of the project names this package.
    pub(crate) fn pins_package(&self, name: &str) -> bool {
        self.manifests().names.contains(&normalized(name))
    }

    /// `node_modules/.bin` has it. `npx` takes a binary's name (`tsc`), not a package's.
    pub(crate) fn has_binary(&self, name: &str) -> bool {
        self.manifests().binaries.contains(name)
    }

    /// When D5's registry lookups for a call must end. Fixed the first time it is asked
    /// for, so D5 gets it as a value and never reads the clock.
    pub(crate) fn online_until(&self) -> Instant {
        *self
            .online_until
            .get_or_init(|| self.machine.until(Duration::from_millis(D5_ONLINE_MS)))
    }

    fn manifests(&self) -> &Manifests {
        self.manifests.get_or_init(|| {
            Manifests::read(&mut self.disk.borrow_mut(), &self.dir(), &Written::new())
        })
    }
}

/// One of the owner's messages names `name`, as a whole name.
pub(crate) fn named_by_owner(name: &str, user_turns: &[String]) -> bool {
    let name = normalized(name);
    let Some(first) = name.chars().next() else {
        return false;
    };
    // By hand, because `\b` is wrong at both ends of a name such as `@acme/ui`.
    let in_name = |c: char| c.is_ascii_alphanumeric() || "@/_-".contains(c);
    user_turns.iter().any(|turn| {
        let turn = normalized(turn);
        let mut from = 0;
        while let Some(found) = turn[from..].find(&name) {
            let at = from + found;
            let before = turn[..at].chars().next_back();
            let after = turn[at + name.len()..].chars().next();
            if !before.is_some_and(in_name) && !after.is_some_and(in_name) {
                return true;
            }
            from = at + first.len_utf8();
        }
        false
    })
}

/// npm names are lower case, and PyPI reads `-` and `_` as the same.
pub(crate) fn normalized(name: &str) -> String {
    name.to_lowercase().replace('_', "-")
}

/// The names a manifest had before the agent first wrote it, by the manifest's real path.
pub(super) type Written = HashMap<String, HashSet<String>>;

impl Manifests {
    /// A file in `written` counts with the names it had then, and with its own name.
    pub(super) fn read(disk: &mut Disk, cwd: &str, written: &Written) -> Self {
        let mut binaries = HashSet::new();
        let mut files = Vec::new();
        for root in disk.roots(cwd) {
            let members = disk.workspace_members(&root);
            files.extend(disk.manifests_in(&root));
            for dir in members.iter().chain([&root]) {
                binaries.extend(
                    disk.entries(&join(&join(dir, "node_modules"), ".bin"))
                        .iter()
                        .cloned(),
                );
            }
            for member in members.iter() {
                files.extend(disk.manifests_in(member));
            }
        }
        // A monorepo whose tool this reader does not know still gets its members seen.
        files.extend(disk.walk(cwd, WALK_DEPTH));

        let mut harvest = Harvest::default();
        let (mut seen, mut read) = (HashSet::new(), 0);
        let mut files: VecDeque<_> = files.into_iter().map(|file| (file, true)).collect();
        while let Some((file, follow)) = files.pop_front() {
            if read >= MAX_FILES {
                break;
            }
            if !seen.insert(file.clone()) {
                continue;
            }
            // Out of the cache, so that 200 large files are not all held at once.
            let text = disk.texts.remove(&file);
            let Some(text) = text.unwrap_or_else(|| disk.read(&file)) else {
                continue;
            };
            read += 1;
            let real = (!written.is_empty()).then(|| disk.real(&file));
            if let Some(before) = real.and_then(|real| written.get(&real)) {
                harvest.names.extend(before.iter().cloned());
                harvest.add(&own_name(&file, &text));
                continue;
            }
            // `-r` can name a file that has any name.
            match follow {
                true => harvest.file(&file, &text),
                false => harvest.requirements(&file, &text),
            }
            // One level of `-r`. A deeper chain is rare, and could be a loop.
            for included in harvest.included.drain(..).rev().filter(|_| follow) {
                files.push_front((included, false));
            }
        }
        Self {
            names: harvest.names,
            binaries,
        }
    }
}

/// The directories around the project. Each folder it lists or looks for counts against
/// [`MAX_LOOKUPS`], and each file against [`MAX_BYTES`]. The disk is asked once: the
/// workspace and the walk cover the same folders.
#[derive(Default)]
pub(super) struct Disk {
    /// Past it nothing more is found.
    pub(super) until: Option<Instant>,
    lookups: usize,
    bytes: u64,
    /// The files that several questions read.
    texts: HashMap<String, Option<Rc<str>>>,
    /// Real paths. Each costs a file system call for every part of it.
    real: HashMap<String, String>,
    members: HashMap<String, Rc<Vec<String>>>,
    /// What [`Disk::nearest`] found for each file it looked for. A command can go down
    /// a thousand directories, and each would look in all the ones above it.
    nearest: HashMap<String, Option<String>>,
    /// What npm reads for the package in each directory.
    npm_reads: HashMap<String, Vec<String>>,
    entries: HashMap<String, Rc<[String]>>,
    dirs: HashMap<String, bool>,
}

impl Disk {
    fn may_look(&mut self) -> bool {
        self.lookups += 1;
        self.lookups <= MAX_LOOKUPS && !self.is_late()
    }

    pub(super) fn is_late(&self) -> bool {
        self.until
            .is_some_and(|until| machine::left(until).is_zero())
    }

    /// The names in a directory, sorted as Node sorts them, because [`MAX_FILES`] cuts the list.
    fn entries(&mut self, dir: &str) -> Rc<[String]> {
        if !self.may_look() {
            return Rc::from([]);
        }
        if let Some(names) = self.entries.get(dir) {
            return names.clone();
        }
        let found = fs::read_dir(dir).into_iter().flatten().flatten();
        let mut names: Vec<String> = found
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort_unstable();
        let names: Rc<[String]> = names.into();
        self.entries.insert(dir.to_owned(), names.clone());
        names
    }

    fn is_dir(&mut self, path: &str) -> bool {
        if !self.may_look() {
            return false;
        }
        let is_dir = self.dirs.entry(path.to_owned());
        *is_dir.or_insert_with(|| Path::new(path).is_dir())
    }

    pub(super) fn real(&mut self, path: &str) -> String {
        if let Some(real) = self.real.get(path) {
            return real.clone();
        }
        let real = machine::canonical(path);
        self.real.insert(path.to_owned(), real.clone());
        real
    }

    fn exists(&mut self, path: &str) -> bool {
        self.may_look() && Path::new(path).exists()
    }

    pub(super) fn text(&mut self, path: String) -> Option<Rc<str>> {
        // Also for one it has, because each reader parses it again.
        if self.is_late() {
            return None;
        }
        if let Some(read) = self.texts.get(&path) {
            return read.clone();
        }
        let text = self.read(&path);
        self.texts.insert(path, text.clone());
        text
    }

    fn read(&mut self, path: &str) -> Option<Rc<str>> {
        if self.is_late() {
            return None;
        }
        let limit = match LOCKFILES.contains(&file_name(path)) {
            true => MAX_LOCKFILE_BYTES,
            false => MAX_FILE_BYTES,
        };
        let left = MAX_BYTES.saturating_sub(self.bytes);
        let text = super::read_at_most(path, limit.min(left))?;
        self.bytes += text.len() as u64;
        Some(Rc::from(text))
    }

    /// The manifests npm reads for an install in `dir`: the nearest one, and those of the
    /// whole workspace when it is part of one.
    pub(super) fn npm_reads(&mut self, dir: &str) -> Vec<String> {
        let Some(own) = self.nearest(dir, "package.json") else {
            return Vec::new();
        };
        if let Some(files) = self.npm_reads.get(&own) {
            return files.clone();
        }
        let mut files = vec![join(&own, "package.json")];
        for root in self.roots(&own) {
            if self.is_workspace_root(&root) {
                let members = self.workspace_members(&root);
                if own == root || members.contains(&own) {
                    let dirs = members.iter().chain([&root]);
                    files.extend(dirs.map(|dir| join(dir, "package.json")));
                }
            }
        }
        self.npm_reads.insert(own, files.clone());
        files
    }

    /// The `pyproject.toml` that an install in `dir` reads.
    pub(super) fn python_reads(&mut self, dir: &str) -> Vec<String> {
        let own = self.nearest(dir, "pyproject.toml");
        own.map(|dir| join(&dir, "pyproject.toml"))
            .into_iter()
            .collect()
    }

    /// The local projects in these requirements files, each with the extras it names.
    pub(super) fn local_projects(&mut self, files: &[String]) -> Vec<(String, Vec<String>)> {
        let mut projects = Vec::new();
        for file in files {
            let dir = Path::new(file).parent().unwrap_or(Path::new(""));
            let dir = dir.to_string_lossy();
            let text = self.text(file.clone()).unwrap_or_default();
            for (path, extras) in text.lines().filter_map(local_project) {
                if projects.len() >= MAX_FILES {
                    return projects;
                }
                // To pip the path starts where it runs, which can be a parent of the file's
                // directory, as with `requirements/dev.txt`.
                let own = Path::new(&*dir).ancestors().find_map(|dir| {
                    let own = machine::resolve(&dir.to_string_lossy(), &path);
                    self.exists(&join(&own, "pyproject.toml")).then_some(own)
                });
                projects.extend(own.map(|dir| (dir, extras)));
            }
        }
        projects
    }

    /// `file` and the requirements files it includes, at any depth.
    pub(super) fn requirements_reads(&mut self, file: &str) -> Vec<String> {
        let mut files = vec![file.to_owned()];
        let mut next = 0;
        while let Some(file) = files.get(next).cloned() {
            let mut harvest = Harvest::default();
            let text = self.text(file.clone()).unwrap_or_default();
            harvest.requirements(&file, &text);
            for included in harvest.included {
                if files.len() < MAX_FILES && !files.contains(&included) {
                    files.push(included);
                }
            }
            next += 1;
        }
        files
    }

    /// The first of `dir` and its parents that has `file`.
    fn nearest(&mut self, dir: &str, file: &str) -> Option<String> {
        let mut passed = Vec::new();
        let mut found = None;
        for dir in Path::new(dir).ancestors() {
            let dir = dir.to_string_lossy();
            let path = join(&dir, file);
            if let Some(known) = self.nearest.get(&path) {
                found = known.clone();
                break;
            }
            let is_here = self.exists(&path);
            passed.push(path);
            if is_here {
                found = Some(dir.into_owned());
                break;
            }
        }
        let passed = passed.into_iter().map(|path| (path, found.clone()));
        self.nearest.extend(passed);
        found
    }

    fn package(&mut self, dir: &str) -> Value {
        let text = self.text(join(dir, "package.json")).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    /// `cwd` and its parents up to the repository or workspace around it. A
    /// command in `packages/web` needs that package's manifest and the root's.
    fn roots(&mut self, cwd: &str) -> Vec<String> {
        let mut roots = vec![cwd.to_owned()];
        let mut outermost = 0;
        for dir in Path::new(cwd).ancestors().skip(1).take(PARENT_LEVELS) {
            let is_repository = dir.join(".git").exists();
            let dir = dir.to_string_lossy().into_owned();
            if is_repository || self.is_workspace_root(&dir) {
                outermost = roots.len();
            }
            roots.push(dir);
            if is_repository {
                break;
            }
        }
        roots.truncate(outermost + 1);
        roots
    }

    fn is_workspace_root(&mut self, dir: &str) -> bool {
        self.text(join(dir, "pnpm-workspace.yaml")).is_some()
            || is_truthy(&self.package(dir)["workspaces"])
            || self
                .text(join(dir, "Cargo.toml"))
                .is_some_and(|cargo| cargo_workspace(&cargo).is_some())
    }

    /// The directories a workspace file lists: npm, yarn, bun, pnpm and Cargo.
    fn workspace_members(&mut self, root: &str) -> Rc<Vec<String>> {
        if let Some(members) = self.members.get(root) {
            return members.clone();
        }
        let members = Rc::new(self.find_members(root));
        self.members.insert(root.to_owned(), members.clone());
        members
    }

    fn find_members(&mut self, root: &str) -> Vec<String> {
        let mut patterns = Vec::new();
        let package = self.package(root);
        let workspaces = &package["workspaces"];
        let listed = workspaces.as_array().or(workspaces["packages"].as_array());
        let listed = listed.into_iter().flatten().filter_map(Value::as_str);
        patterns.extend(listed.map(str::to_owned));
        if let Some(pnpm) = self.text(join(root, "pnpm-workspace.yaml")) {
            patterns.extend(pnpm_packages(&pnpm));
        }
        if let Some(cargo) = self.text(join(root, "Cargo.toml")) {
            let members = cargo_workspace(&cargo).and_then(|rest| first(&CARGO_MEMBERS, rest));
            patterns.extend(all(&QUOTED, members.unwrap_or_default()).map(str::to_owned));
        }
        let mut seen = HashSet::new();
        let mut members = Vec::new();
        for pattern in patterns {
            for dir in self.matches(root, &pattern) {
                if seen.insert(dir.clone()) {
                    members.push(dir);
                }
            }
        }
        members
    }

    /// The directories a pattern matches: `*` is within one name, and `**` is up to two levels.
    fn matches(&mut self, root: &str, pattern: &str) -> Vec<String> {
        // `!` only takes members away.
        if pattern.starts_with('!') {
            return Vec::new();
        }
        let mut dirs = vec![root.to_owned()];
        for part in pattern
            .split(['/', '\\'])
            .filter(|part| !part.is_empty() && *part != ".")
        {
            let mut next = Vec::new();
            for dir in &dirs {
                if part == "**" {
                    next.push(dir.clone());
                    self.dirs_under(dir, 2, &mut next);
                } else if part.contains('*') {
                    for name in self.entries(dir).iter() {
                        let path = join(dir, name);
                        if fits(name, part) && self.is_dir(&path) {
                            next.push(path);
                        }
                    }
                } else {
                    let path = join(dir, part);
                    if self.is_dir(&path) {
                        next.push(path);
                    }
                }
            }
            dirs = next;
            if dirs.is_empty() || dirs.len() > MAX_FILES {
                break;
            }
        }
        dirs.retain(|dir| dir != root);
        dirs
    }

    fn dirs_under(&mut self, dir: &str, depth: usize, out: &mut Vec<String>) {
        if depth == 0 {
            return;
        }
        for name in self.entries(dir).iter() {
            let path = join(dir, name);
            if !is_skipped(name) && self.is_dir(&path) {
                out.push(path.clone());
                self.dirs_under(&path, depth - 1, out);
            }
        }
    }

    fn manifests_in(&mut self, dir: &str) -> Vec<String> {
        let names = self.entries(dir);
        names
            .iter()
            .map(|name| join(dir, name))
            .filter(|path| is_manifest(path))
            .collect()
    }

    fn walk(&mut self, dir: &str, depth: usize) -> Vec<String> {
        let mut out = Vec::new();
        for name in self.entries(dir).iter() {
            let path = join(dir, name);
            if is_manifest(&path) {
                out.push(path);
            } else if depth > 0 && !is_skipped(name) && self.is_dir(&path) {
                out.extend(self.walk(&path, depth - 1));
                if out.len() > MAX_FILES {
                    break;
                }
            }
        }
        out
    }
}

fn join(dir: &str, name: &str) -> String {
    machine::resolve(dir, name)
}

fn is_manifest(path: &str) -> bool {
    let name = file_name(path);
    MANIFESTS.contains(&name) || LOCKFILES.contains(&name) || is_requirements_file(path)
}

/// `path` names a manifest that people write, and not a lockfile. Windows and macOS find
/// `PACKAGE.JSON` too.
pub(crate) fn is_declaring(path: &str) -> bool {
    let name = file_name(path);
    MANIFESTS.iter().any(|one| one.eq_ignore_ascii_case(name)) || is_requirements_file(path)
}

/// `path` can name one from some directory: `dev.txt` does in `requirements`.
pub(crate) fn can_declare(path: &str) -> bool {
    let mut parts = path.rsplit(['/', '\\']);
    let is_text = parts.next().is_some_and(is_requirements_text);
    is_declaring(path) || (is_text && matches!(parts.next(), None | Some("." | "..")))
}

/// What a file in `requirements` ends in.
fn is_requirements_text(name: &str) -> bool {
    [".txt", ".in"].iter().any(|end| name.ends_with(end))
}

/// `requirements-dev.txt`, or `requirements/dev.txt`.
pub(super) fn is_requirements_file(path: &str) -> bool {
    let mut parts = path.rsplit(['/', '\\']);
    let name = parts.next().unwrap_or_default();
    is_requirements(name) || (is_requirements_text(name) && parts.next() == Some("requirements"))
}

pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or_default()
}

/// Every name that a reader finds in this one file.
pub(super) fn names_in(path: &str, text: &str) -> HashSet<String> {
    let mut harvest = Harvest::default();
    harvest.file(path, text);
    harvest.names
}

/// `requirements.txt` and its variants, such as `requirements-dev.txt`.
fn is_requirements(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let middle = name
        .strip_prefix("requirements")
        .and_then(|rest| rest.strip_suffix(".txt"));
    middle.is_some_and(|middle| !middle.contains(LINE_ENDS))
}

fn is_skipped(name: &str) -> bool {
    name.starts_with('.') || SKIPPED_DIRS.contains(&name)
}

/// `name` matches `pattern`, where `*` stands for any text.
fn fits(name: &str, pattern: &str) -> bool {
    let Some((start, rest)) = pattern.split_once('*') else {
        return name == pattern;
    };
    let (middle, end) = rest.rsplit_once('*').unwrap_or(("", rest));
    let inner = name
        .strip_prefix(start)
        .and_then(|name| name.strip_suffix(end));
    let mut pieces = middle.split('*');
    inner.is_some_and(|inner| {
        pieces
            .try_fold(inner, |left, piece| {
                left.split_once(piece).map(|(_, after)| after)
            })
            .is_some()
    })
}

/// What JavaScript's `if` takes as true.
fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// What follows the `[workspace]` line of a `Cargo.toml`.
fn cargo_workspace(text: &str) -> Option<&str> {
    let header = CARGO_WORKSPACE.as_ref()?.find(text)?;
    Some(&text[header.end()..])
}

fn pnpm_packages(text: &str) -> Vec<String> {
    let mut packages = Vec::new();
    let mut inside = false;
    for line in text.split('\n') {
        let key = line.trim_start_matches(is_space).strip_prefix("packages");
        if key.is_some_and(|rest| rest.trim_start_matches(is_space).starts_with(':')) {
            inside = true;
        } else if inside && !line.trim_start_matches(is_space).starts_with('#') {
            match first(&PNPM_ITEM, line) {
                Some(item) => packages.push(text::trim(item).to_owned()),
                None => inside = line.starts_with(is_space) || line.is_empty(),
            }
        }
    }
    packages
}

/// The characters JavaScript's `.` does not match.
const LINE_ENDS: [char; 4] = ['\n', '\r', '\u{2028}', '\u{2029}'];

type Pattern = LazyLock<Option<Regex>>;

/// A pattern with `\s`, `\S` and `.` as JavaScript reads them.
fn js(pattern: &str) -> Option<Regex> {
    let pattern = pattern
        .replace(r"\S", r"[^\s]")
        .replace(r"\s", r"[[\s\x{feff}]--\x{85}]")
        .replace("(.*)", r"([^\n\r\x{2028}\x{2029}]*)");
    Regex::new(&pattern).ok()
}

fn first<'t>(pattern: &Pattern, text: &'t str) -> Option<&'t str> {
    Some(pattern.as_ref()?.captures(text)?.get(1)?.as_str())
}

fn all<'t>(pattern: &'static Pattern, text: &'t str) -> impl Iterator<Item = &'t str> {
    let found = pattern
        .iter()
        .flat_map(move |pattern| pattern.captures_iter(text));
    found.filter_map(|found| Some(found.get(1)?.as_str()))
}

static CARGO_WORKSPACE: Pattern =
    LazyLock::new(|| js(r"(?:^|[\n\r\x{2028}\x{2029}])\s*\[workspace\]"));
static CARGO_MEMBERS: Pattern = LazyLock::new(|| js(r"members\s*=\s*\[([^\]]*)\]"));
static PNPM_ITEM: Pattern = LazyLock::new(|| js(r#"^\s*-\s*["']?([^"'#]+?)["']?\s*(?:#.*)?$"#));
static QUOTED: Pattern = LazyLock::new(|| js(r#"["']([^"']+)["']"#));
/// Version 6 writes `/pkg/1.0.0:`, and version 9 `pkg@1.0.0:` and `'@scope/pkg@1.0.0':`.
static PNPM_ENTRY: Pattern = LazyLock::new(|| {
    js(
        r#"(?:^|\n)\s{0,6}['"]?/?(@?[A-Za-z0-9._-]+(?:/[A-Za-z0-9._-]+)?)[@/][[\S]&&[^:'"]]*['"]?\s*:"#,
    )
});
/// `"name": ["name@1.0.0", …`, where the key can hold the path to a nested copy.
static BUN_ENTRY: Pattern = LazyLock::new(|| js(r#":\s*\[\s*"(@?[^"@]+)@"#));
static REQUIREMENT_FILE: Pattern = LazyLock::new(|| js(r"^-{1,2}r(?:equirement)?[=\s]+(\S+)"));
static URL: Pattern = LazyLock::new(|| js(r"^([A-Za-z][A-Za-z0-9+.-]*)://"));
static TOML_SECTION: Pattern = LazyLock::new(|| js(r"^\[+([^\]]+)\]+$"));
static TOML_DEPENDENCIES: Pattern =
    LazyLock::new(|| js(r"(?:^|[.-])((?i-u:dependencies|packages|requires))$"));
static TOML_NAME: Pattern = LazyLock::new(|| js(r#"^name\s*=\s*["']([^"']+)["']"#));
static TOML_LIST: Pattern =
    LazyLock::new(|| js(r"^(?i-u:dependencies|requires|members)\s*=\s*\[(.*)$"));
static TOML_KEY: Pattern = LazyLock::new(|| js(r#"^["']?([A-Za-z0-9._-]+)["']?\s*="#));
static GO_MODULE: Pattern = LazyLock::new(|| {
    js(
        r"^(?:(?i-u:require)\s+|(?i-u:module)\s+)?([A-Za-z0-9.-]+\.[A-Za-z]{2,}/\S+|[A-Za-z0-9_.-]+)\s+[Vv]?[0-9]",
    )
});
static GEM: Pattern = LazyLock::new(|| js(r#"^gem\s+["']([^"']+)["']"#));
static LOCKED_GEM: Pattern = LazyLock::new(|| js(r"^\s{4,6}([A-Za-z0-9._-]+)\s*(?:\(|$)"));

/// The names taken from the files read so far.
#[derive(Default)]
struct Harvest {
    names: HashSet<String>,
    /// The files that the `-r` lines of a requirements file name.
    included: Vec<String>,
}

impl Harvest {
    fn add(&mut self, name: &str) {
        if !name.is_empty() {
            self.names.insert(normalized(name));
        }
    }

    fn file(&mut self, path: &str, text: &str) {
        match file_name(path) {
            "yarn.lock" => self.yarn_lock(text),
            "pnpm-lock.yaml" => all(&PNPM_ENTRY, text)
                .take(50_001)
                .for_each(|name| self.add(name)),
            "pyproject.toml" | "Pipfile" | "poetry.lock" | "uv.lock" | "pdm.lock"
            | "Cargo.toml" | "Cargo.lock" => {
                self.toml(text);
                // It does not read a list on one line, as in `dev = ["pytest"]`.
                for one in dependencies::declared(path, text, None) {
                    if let Dependency::Package(name) = one {
                        self.names.insert(name);
                    }
                }
            }
            "bun.lock" => all(&BUN_ENTRY, text).for_each(|name| self.add(name)),
            "go.mod" | "go.sum" => self.go(text),
            "Gemfile" | "Gemfile.lock" => self.gemfile(text),
            _ if is_requirements_file(path) => self.requirements(path, text),
            name if name.ends_with(".json") => {
                self.json(&serde_json::from_str(text).unwrap_or_default(), false, 0);
            }
            // `Pipfile.lock` is not read for names, so `pip` still asks.
            _ => {}
        }
    }

    /// Every `name`, and the keys of each object that holds dependencies.
    fn json(&mut self, node: &Value, in_dependencies: bool, depth: usize) {
        if depth > 8 {
            return;
        }
        match node {
            Value::Array(items) => {
                for item in items {
                    self.json(item, in_dependencies, depth + 1);
                }
            }
            Value::Object(map) => {
                for (key, value) in map {
                    if in_dependencies {
                        self.add(after_node_modules(key));
                    }
                    if let (true, Some(name)) = (key == "name", value.as_str()) {
                        self.add(after_node_modules(name));
                    }
                    self.json(value, holds_dependencies(key), depth + 1);
                }
            }
            _ => {}
        }
    }

    /// An entry starts a line: `"@scope/pkg@^1.0.0", other@^2:`.
    fn yarn_lock(&mut self, text: &str) {
        for line in text.split('\n') {
            if line.starts_with(is_space) || line.is_empty() || line.starts_with('#') {
                continue;
            }
            let entry = line
                .trim_end_matches(is_space)
                .strip_suffix(':')
                .unwrap_or(line);
            let mut specs = entry.split(',').peekable();
            while let Some(spec) = specs.next() {
                let mut spec = spec.trim_start_matches(is_space);
                if specs.peek().is_some() {
                    spec = spec.trim_end_matches(is_space);
                }
                let spec = spec.strip_prefix(['"', '\'']).unwrap_or(spec);
                let spec = text::trim(spec.strip_suffix(['"', '\'']).unwrap_or(spec));
                // A scope's own `@` is at 0, and does not end the name.
                let end = spec.match_indices('@').map(|(at, _)| at).find(|&at| at > 0);
                self.add(&spec[..end.unwrap_or(spec.len())]);
            }
        }
    }

    fn requirements(&mut self, path: &str, text: &str) {
        let dir = Path::new(path)
            .parent()
            .unwrap_or(Path::new(""))
            .to_string_lossy();
        for line in text.split('\n') {
            let line = text::trim(line.split('#').next().unwrap_or_default());
            if let Some(named) = first(&REQUIREMENT_FILE, line) {
                if first(&URL, named).is_none() {
                    self.included.push(join(&dir, named));
                }
            } else if !line.starts_with('-') {
                self.python_requirement(line);
            }
        }
    }

    fn python_requirement(&mut self, spec: &str) {
        self.add(&python_name(spec).unwrap_or_default());
    }

    /// The keys of a dependency table, the items of a dependency list, and every `name = "…"`.
    fn toml(&mut self, text: &str) {
        let mut in_dependencies = false;
        for line in text.split('\n').map(text::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(section) = first(&TOML_SECTION, line) {
                in_dependencies = first(&TOML_DEPENDENCIES, section).is_some();
            } else if let Some(name) = first(&TOML_NAME, line) {
                self.add(name);
            } else if let Some(items) = first(&TOML_LIST, line) {
                all(&QUOTED, items).for_each(|item| self.python_requirement(item));
                // The rest of a list that runs over several lines is names too.
                in_dependencies = !line.to_ascii_lowercase().starts_with("members");
            } else if in_dependencies {
                match first(&TOML_KEY, line) {
                    Some(key) => self.add(key),
                    None => all(&QUOTED, line).for_each(|item| self.python_requirement(item)),
                }
            }
        }
    }

    fn go(&mut self, text: &str) {
        for line in text.split('\n').map(text::trim) {
            if let Some(module) = first(&GO_MODULE, line).filter(|_| !line.starts_with("//")) {
                self.add(module);
            }
        }
    }

    fn gemfile(&mut self, text: &str) {
        for line in text.split('\n') {
            // A lockfile indents each name under `specs:`.
            let name = first(&GEM, text::trim(line)).or_else(|| first(&LOCKED_GEM, line));
            self.add(name.unwrap_or_default());
        }
    }
}

/// `node_modules/a/node_modules/b` is the package `b`.
fn after_node_modules(key: &str) -> &str {
    key.rsplit_once("node_modules/")
        .map_or(key, |(_, name)| name)
}

fn holds_dependencies(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    [
        "dependencies",
        "packages",
        "default",
        "develop",
        "resolutions",
    ]
    .iter()
    .any(|part| key.contains(part))
}

/// The name in `requests[socks]>=2.31; python_version > "3"`.
pub(super) fn python_name(spec: &str) -> Option<String> {
    let spec = spec.split(';').next().unwrap_or_default();
    let name = without_brackets(spec);
    let name = name
        .split(['=', '<', '>', '!', '~', ' '])
        .next()
        .unwrap_or_default();
    let name = text::trim(name);
    let in_name = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    (!name.is_empty() && name.chars().all(in_name)).then(|| name.to_owned())
}

fn without_brackets(spec: &str) -> String {
    let mut out = String::new();
    let mut rest = spec;
    while let Some((before, (_, after))) = rest
        .split_once('[')
        .and_then(|(before, inside)| Some((before, inside.split_once(']')?)))
    {
        out.push_str(before);
        rest = after;
    }
    out + rest
}

#[cfg(test)]
mod tests;
