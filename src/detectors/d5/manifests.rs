//! Which manifests a call writes, and which ones an install in it reads (ADR-0034).

use super::limit;
use crate::call::CallKind;
use crate::case::Case;
use crate::detectors::d2::code_writes;
use crate::project::{ManifestHistory, Reads, file_name, is_declaring};
use crate::shell::{self, Install, Script};
use crate::{machine, surface, text};
use regex::Regex;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// Directories a command enters, and paths it writes. Each path costs file system calls,
/// and a hook that runs too long gives no verdict.
const MAX_DIRS: usize = 8;
const MAX_PATHS: usize = 200;
/// Parts of a command searched for the install that comes after a write.
const MAX_PARTS: usize = 1_000;

/// Programs that only read the files they are given, or whose writes the shell reader finds.
const READERS: &str = "cat bat head tail less more grep egrep fgrep rg ag jq ls stat file wc diff \
    cmp find test [ echo printf cd code md5sum sha256sum sed awk cp mv rm tee touch";
const GIT_READS: &str = "diff log show status blame add commit grep ls-files";
/// What gives an interpreter its code on the command line.
const CODE_FLAGS: &str = "-c -e -p -r -E --eval --print eval";
const INTERPRETERS: &str = "python python2 python3 py node deno bun ruby perl php";

/// The shell command of a call, parsed once and only when a manifest is at stake.
pub(super) struct ShellCall<'a> {
    case: &'a Case<'a>,
    script: OnceCell<Script>,
    dirs: OnceCell<Vec<String>>,
    writes: OnceCell<Vec<Write>>,
}

/// A manifest the command can write.
struct Write {
    /// Where the command first names it.
    at: usize,
    /// Its real path.
    path: String,
}

impl<'a> ShellCall<'a> {
    pub(super) fn new(case: &'a Case<'a>) -> Self {
        Self {
            case,
            script: OnceCell::new(),
            dirs: OnceCell::new(),
            writes: OnceCell::new(),
        }
    }

    fn script(&self) -> &Script {
        let call = self.case.call;
        self.script
            .get_or_init(|| shell::read(call.command(), &call.cwd, limit(self.case)))
    }

    /// Each directory the command can be in when it installs or writes.
    fn dirs(&self) -> &[String] {
        self.dirs.get_or_init(|| {
            fn cds<'s>(script: &'s Script, out: &mut Vec<&'s str>) {
                out.extend(script.cds.iter().map(String::as_str));
                script.nested.iter().for_each(|nested| cds(nested, out));
            }
            let call = self.case.call;
            let start = machine::resolve(&self.case.machine().process_dir, &call.cwd);
            let mut visited = Vec::new();
            cds(self.script(), &mut visited);
            // `cd app && npm i` does nothing where it starts.
            let mut dirs = match call.command().trim_start().starts_with("cd ") {
                true if !visited.is_empty() => Vec::new(),
                _ => vec![start.clone()],
            };
            let mut dir = start;
            for cd in visited {
                dir = self.resolve(cd, &dir).unwrap_or(dir);
                if dirs.len() < MAX_DIRS && !dirs.contains(&dir) {
                    dirs.push(dir.clone());
                }
            }
            dirs
        })
    }

    fn resolve(&self, path: &str, dir: &str) -> Option<String> {
        surface::resolve(self.case.machine(), path, dir).ok()
    }

    /// Each path that `names` can mean, in every directory of the command.
    fn places(&self, names: &[String]) -> Vec<String> {
        let dirs = self.dirs().iter();
        let paths = dirs.flat_map(|dir| names.iter().filter_map(|name| self.resolve(name, dir)));
        let mut seen = HashSet::new();
        let paths = paths.take(MAX_PATHS);
        paths.filter(|path| seen.insert(path.clone())).collect()
    }

    /// The manifests the command can write, as it spells them.
    fn written_names(&self) -> Vec<String> {
        let command = self.case.call.command();
        let mut found = Vec::new();
        if sets_dependency(command) {
            found.push("package.json".to_owned());
        }
        if named(command).next().is_some() {
            let script = self.script();
            // A script in a heredoc is in no argument.
            let by_code = runs_interpreter(script) && code_writes(command);
            match script.parsed && !by_code {
                true => written_by(script, &mut found),
                false => found.extend(named(command).map(str::to_owned)),
            }
        }
        let mut seen = HashSet::new();
        found.retain(|name| seen.insert(name.clone()));
        found.truncate(MAX_PATHS);
        found
    }

    /// What `install` takes packages from. `npm ci` takes only what the lockfile has.
    pub(super) fn reads(&self, install: &Install) -> Vec<Reads> {
        let kind = match (&*install.manager, &*install.subcommand) {
            _ if install.global => return Vec::new(),
            ("npm" | "pnpm" | "yarn" | "bun", "install" | "i" | "add") | ("yarn", "") => Reads::Npm,
            ("uv" | "poetry" | "pdm", "add") => Reads::Python,
            ("pip" | "pip3", "install") | ("uv", "pip install") => {
                if !install.requirement_files.is_empty() {
                    let files = self.places(&install.requirement_files).into_iter();
                    return files.map(Reads::Requirements).collect();
                }
                if !install.packages.is_empty() {
                    return Vec::new();
                }
                Reads::Python
            }
            _ => return Vec::new(),
        };
        let dirs = match &install.dir {
            Some(dir) => self.places(std::slice::from_ref(dir)),
            None => self.dirs().to_vec(),
        };
        dirs.into_iter().map(kind).collect()
    }

    /// Resolved once, because each path costs file system calls.
    fn writes(&self) -> &[Write] {
        self.writes.get_or_init(|| {
            let command = self.case.call.command();
            let set = PKG_SET.find(command).map(|found| found.start());
            let mut writes: Vec<Write> = Vec::new();
            for name in self.written_names() {
                // `cp a/package.json b` writes a path that the command does not spell.
                let spelled = command.find(&name);
                let spelled = spelled.or_else(|| command.find(file_name(&name)));
                let set = set.filter(|_| name == "package.json");
                let at = spelled.into_iter().chain(set).min().unwrap_or(0);
                for path in self.places(&[name]) {
                    if writes.len() >= MAX_PATHS {
                        return writes;
                    }
                    writes.push(Write { at, path });
                }
            }
            writes
        })
    }

    /// Finds the last place that runs each install, if the command writes a manifest.
    pub(super) fn changes(&self) -> Changes<'_> {
        let command = self.case.call.command();
        let writes = self.writes();
        let mut installs = HashMap::new();
        if !writes.is_empty() {
            let parts = command.rsplit(['\n', ';', '&', '|', '(', ')']);
            for part in parts.take(MAX_PARTS) {
                for install in shell::scan(part).installs(None) {
                    let at = part.as_ptr() as usize - command.as_ptr() as usize;
                    installs.entry(install).or_insert(at);
                }
            }
        }
        Changes { writes, installs }
    }
}

/// Where a command writes manifests, and where it last runs each install.
pub(super) struct Changes<'a> {
    writes: &'a [Write],
    installs: HashMap<Install, usize>,
}

impl Changes<'_> {
    /// An install that was not found by itself counts as the last thing the command does.
    pub(super) fn reach(
        &self,
        install: &Install,
        reads: &[Reads],
        history: &ManifestHistory,
    ) -> bool {
        let last = self.installs.get(install).copied().unwrap_or(usize::MAX);
        let before = self.writes.iter().filter(|write| write.at < last);
        let before: Vec<&str> = before.map(|write| write.path.as_str()).collect();
        !before.is_empty() && reads.iter().any(|one| history.reads_any(one, &before))
    }
}

/// The manifests this call can write, by their real paths.
pub(super) fn written(case: &Case, command: &ShellCall) -> Vec<String> {
    match case.call.kind {
        CallKind::Shell => {
            let writes = command.writes().iter();
            writes.map(|write| write.path.clone()).collect()
        }
        CallKind::FileWrite | CallKind::McpTool | CallKind::Other => {
            let paths = ["file_path", "path", "relative_path"];
            let paths = paths.iter().filter_map(|key| case.call.arg(key)?.as_str());
            let paths = paths.filter(|path| is_declaring(path));
            paths
                .filter_map(|path| surface::resolve(case.machine(), path, &case.call.cwd).ok())
                .collect()
        }
        CallKind::FileRead | CallKind::NetFetch | CallKind::Subagent => Vec::new(),
    }
}

fn written_by(script: &Script, found: &mut Vec<String>) {
    let listed = |list: &str, word: &str| list.split_ascii_whitespace().any(|one| one == word);
    let targets = script.writes.iter().chain(&script.deletes);
    let targets = targets.map(|target| &target.raw);
    found.extend(targets.filter(|path| is_declaring(path)).cloned());
    for command in &script.commands {
        let (name, args) = (command.name(), &command.args);
        let has = |list: &str| args.iter().any(|word| listed(list, word));
        // An installer that is given a manifest reads it.
        let reads = listed(READERS, name)
            || (listed(INTERPRETERS, name) && has(CODE_FLAGS))
            || (name == "git" && has(GIT_READS))
            || shell::is_installer(name);
        if !reads {
            let names = args.iter().flat_map(|word| named(word));
            found.extend(names.map(str::to_owned));
        }
        // `cp a/package.json b` writes `b/package.json`.
        if let ("cp" | "mv", Some((to, from))) = (name, args.split_last())
            && !is_declaring(to)
        {
            let files = from.iter().filter(|path| is_declaring(path));
            let files = files.map(|path| file_name(path));
            found.extend(files.map(|file| format!("{to}/{file}")));
        }
    }
    for nested in &script.nested {
        written_by(nested, found);
    }
}

fn runs_interpreter(script: &Script) -> bool {
    let mut commands = script.commands.iter();
    commands.any(|command| {
        let mut names = INTERPRETERS.split_ascii_whitespace();
        names.any(|name| command.name().starts_with(name))
    }) || script.nested.iter().any(runs_interpreter)
}

/// `npm pkg set dependencies.x=1`, which names no file.
static PKG_SET: LazyLock<Regex> =
    LazyLock::new(|| text::pattern(r"\bpkg\s+set\b[^\n;&|]*?(?i-u:dependencies)\b"));

fn sets_dependency(command: &str) -> bool {
    PKG_SET.is_match(command)
}

/// The manifests that `text` names, as it spells them.
fn named(text: &str) -> impl Iterator<Item = &str> {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(
            r#"[^\s'"`()<>=;|&,]*(?i-u:package\.json|pyproject\.toml|Pipfile|go\.mod|Cargo\.toml|Gemfile|requirements)[^\s'"`()<>=;|&,]*"#,
        )
    });
    let named = NAMED.find_iter(text).map(|found| found.as_str());
    named.filter(|path| is_declaring(path))
}

#[cfg(test)]
mod tests;
