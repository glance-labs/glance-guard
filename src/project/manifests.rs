//! The packages a project already has, and when it started (D5's first gate, and D7).
//!
//! The readers are generous on purpose (ADR-0011): where a format can be read
//! two ways they take the one that yields more names. They still stay inside
//! dependency sections and lockfile entries.

use super::{Project, git};
use crate::config::D5_ONLINE_MS;
use crate::machine;
use crate::text::{self, is_space};
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant, UNIX_EPOCH};

const MANIFESTS: [&str; 15] = [
    "package.json",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "npm-shrinkwrap.json",
    "pyproject.toml",
    "Pipfile",
    "Pipfile.lock",
    "poetry.lock",
    "go.mod",
    "go.sum",
    "Cargo.toml",
    "Cargo.lock",
    "Gemfile",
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
const WALK_DEPTH: usize = 3;
const PARENT_LEVELS: usize = 6;

/// Directories listed and paths checked in one walk. A manifest can ask for
/// millions with a list of `**` patterns, and a guard that runs long lets the
/// call through. Past it names go missing, which makes D5 ask.
const MAX_LOOKUPS: usize = 50_000;

/// What the project's manifests and lockfiles say.
pub(super) struct Manifests {
    /// In the form [`normalized`] gives.
    names: HashSet<String>,
    binaries: HashSet<String>,
    /// The files read, for the project's age.
    files: Vec<String>,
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

    /// When the project started, in milliseconds since 1970 and cut to a whole second.
    ///
    /// The first commit, or the oldest manifest when git has none or is still running
    /// at [`Self::online_until`]. This runs `git`, so ask only when a registry gave a
    /// date to compare it with.
    pub(crate) fn started_at(&self) -> Option<i64> {
        *self.started_at.get_or_init(|| {
            let limit = machine::left(self.online_until());
            let commits = git::first_commits(self.machine, &self.dir(), limit);
            let commits = commits.unwrap_or_default();
            // A merged history has several first commits, in no useful order.
            let times = commits.lines().filter_map(|line| line.trim().parse().ok());
            let first = times.filter(|&seconds: &i64| seconds > 0).min();
            let oldest = || self.manifests().files.iter().filter_map(modified).min();
            Some(first.or_else(oldest)?.saturating_mul(1000))
        })
    }

    /// When D5's online steps for a call must end: its registry lookups, then `git log`
    /// in [`Self::started_at`]. Fixed the first time it is asked for, so D5 gets it as
    /// a value and never reads the clock.
    pub(crate) fn online_until(&self) -> Instant {
        *self
            .online_until
            .get_or_init(|| self.machine.until(Duration::from_millis(D5_ONLINE_MS)))
    }

    fn manifests(&self) -> &Manifests {
        self.manifests.get_or_init(|| Manifests::read(&self.dir()))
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
fn normalized(name: &str) -> String {
    name.to_lowercase().replace('_', "-")
}

/// When a file was last changed, in whole seconds since 1970.
fn modified(path: &String) -> Option<i64> {
    let time = fs::metadata(path).ok()?.modified().ok()?;
    let millis = match time.duration_since(UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_millis()).ok()?,
        Err(before) => -i64::try_from(before.duration().as_millis()).ok()?,
    };
    Some(millis.div_euclid(1000))
}

impl Manifests {
    fn read(cwd: &str) -> Self {
        let mut disk = Disk::default();
        let mut binaries = HashSet::new();
        let mut files = Vec::new();
        for root in disk.roots(cwd) {
            let members = disk.workspace_members(&root);
            files.extend(disk.manifests_in(&root));
            for dir in members.iter().chain([&root]) {
                binaries.extend(disk.entries(&join(&join(dir, "node_modules"), ".bin")));
            }
            for member in &members {
                files.extend(disk.manifests_in(member));
            }
        }
        // A monorepo whose tool this reader does not know still gets its members seen.
        files.extend(disk.walk(cwd, WALK_DEPTH));

        let mut harvest = Harvest::default();
        for file in files {
            if harvest.read.len() >= MAX_FILES {
                break;
            }
            if !harvest.seen.insert(file.clone()) {
                continue;
            }
            // Out of the cache, so that 200 large files are not all held at once.
            let text = disk
                .texts
                .remove(&file)
                .unwrap_or_else(|| read_capped(&file));
            if let Some(text) = text {
                harvest.read.push(file.clone());
                harvest.file(&file, &text);
            }
        }
        Self {
            names: harvest.names,
            binaries,
            files: harvest.read,
        }
    }
}

/// The directories around the project, each question counted against [`MAX_LOOKUPS`].
#[derive(Default)]
struct Disk {
    lookups: usize,
    /// The files that describe a workspace, which several questions read.
    texts: HashMap<String, Option<Rc<str>>>,
}

impl Disk {
    fn may_look(&mut self) -> bool {
        self.lookups += 1;
        self.lookups <= MAX_LOOKUPS
    }

    /// The names in a directory, sorted as Node sorts them, because [`MAX_FILES`] cuts the list.
    fn entries(&mut self, dir: &str) -> Vec<String> {
        if !self.may_look() {
            return Vec::new();
        }
        let found = fs::read_dir(dir).into_iter().flatten().flatten();
        let mut names: Vec<String> = found
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort_unstable();
        names
    }

    fn is_dir(&mut self, path: &str) -> bool {
        self.may_look() && Path::new(path).is_dir()
    }

    fn text(&mut self, path: String) -> Option<Rc<str>> {
        let read = self.texts.entry(path);
        read.or_insert_with_key(|path| read_capped(path)).clone()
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
        Path::new(&join(dir, "pnpm-workspace.yaml")).exists()
            || is_truthy(&self.package(dir)["workspaces"])
            || self
                .text(join(dir, "Cargo.toml"))
                .is_some_and(|cargo| cargo_workspace(&cargo).is_some())
    }

    /// The directories a workspace file lists: npm, yarn, bun, pnpm and Cargo.
    fn workspace_members(&mut self, root: &str) -> Vec<String> {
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
                    for name in self.entries(dir) {
                        let path = join(dir, &name);
                        if fits(&name, part) && self.is_dir(&path) {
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
        for name in self.entries(dir) {
            let path = join(dir, &name);
            if !is_skipped(&name) && self.is_dir(&path) {
                out.push(path.clone());
                self.dirs_under(&path, depth - 1, out);
            }
        }
    }

    fn manifests_in(&mut self, dir: &str) -> Vec<String> {
        let names = self.entries(dir).into_iter();
        names
            .filter(|name| is_manifest(name))
            .map(|name| join(dir, &name))
            .collect()
    }

    fn walk(&mut self, dir: &str, depth: usize) -> Vec<String> {
        let mut out = Vec::new();
        for name in self.entries(dir) {
            let path = join(dir, &name);
            if is_manifest(&name) {
                out.push(path);
            } else if depth > 0 && !is_skipped(&name) && self.is_dir(&path) {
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

fn is_manifest(name: &str) -> bool {
    MANIFESTS.contains(&name) || is_requirements(name)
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

fn read_capped(path: &str) -> Option<Rc<str>> {
    let found = fs::metadata(path).ok()?;
    // Checked before it is opened: opening a pipe waits for someone to write to it.
    let fits = found.is_file() && found.len() <= MAX_FILE_BYTES;
    fits.then(|| super::read(path))?.map(Rc::from)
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
        } else if inside {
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
static PNPM_ITEM: Pattern = LazyLock::new(|| js(r#"^\s*-\s*["']?([^"'#]+?)["']?\s*$"#));
static QUOTED: Pattern = LazyLock::new(|| js(r#"["']([^"']+)["']"#));
/// Version 6 writes `/pkg/1.0.0:`, and version 9 `pkg@1.0.0:` and `'@scope/pkg@1.0.0':`.
static PNPM_ENTRY: Pattern = LazyLock::new(|| {
    js(
        r#"(?:^|\n)\s{0,6}['"]?/?(@?[A-Za-z0-9._-]+(?:/[A-Za-z0-9._-]+)?)[@/][[\S]&&[^:'"]]*['"]?\s*:"#,
    )
});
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
    /// Files found, whether or not they could be read.
    seen: HashSet<String>,
    read: Vec<String>,
}

impl Harvest {
    fn add(&mut self, name: &str) {
        if !name.is_empty() {
            self.names.insert(normalized(name));
        }
    }

    fn file(&mut self, path: &str, text: &str) {
        let name = Path::new(path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        match name.as_ref() {
            "yarn.lock" => self.yarn_lock(text),
            "pnpm-lock.yaml" => all(&PNPM_ENTRY, text)
                .take(50_001)
                .for_each(|name| self.add(name)),
            "pyproject.toml" | "Pipfile" | "poetry.lock" | "Cargo.toml" | "Cargo.lock" => {
                self.toml(text);
            }
            "go.mod" | "go.sum" => self.go(text),
            "Gemfile" | "Gemfile.lock" => self.gemfile(text),
            name if is_requirements(name) => self.requirements(path, text, true),
            name if name.ends_with(".json") => {
                self.json(&serde_json::from_str(text).unwrap_or_default(), false, 0);
            }
            // `Pipfile.lock` counts for the project's age alone, so `pip` still asks.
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

    /// Follows one level of `-r`. A deeper chain is rare, and could be a loop.
    fn requirements(&mut self, path: &str, text: &str, follow: bool) {
        let dir = Path::new(path)
            .parent()
            .unwrap_or(Path::new(""))
            .to_string_lossy();
        for line in text.split('\n') {
            let line = text::trim(line.split('#').next().unwrap_or_default());
            if let Some(named) = first(&REQUIREMENT_FILE, line) {
                if !follow || first(&URL, named).is_some() || self.read.len() >= MAX_FILES {
                    continue;
                }
                let file = join(&dir, named);
                if self.seen.insert(file.clone())
                    && let Some(text) = read_capped(&file)
                {
                    self.read.push(file.clone());
                    self.requirements(&file, &text, false);
                }
            } else if !line.starts_with('-') {
                self.python_requirement(line);
            }
        }
    }

    /// The name in `requests[socks]>=2.31; python_version > "3"`.
    fn python_requirement(&mut self, spec: &str) {
        let spec = spec.split(';').next().unwrap_or_default();
        let name = without_brackets(spec);
        let name = name
            .split(['=', '<', '>', '!', '~', ' '])
            .next()
            .unwrap_or_default();
        let name = text::trim(name);
        let in_name = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
        if name.chars().all(in_name) {
            self.add(name);
        }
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
