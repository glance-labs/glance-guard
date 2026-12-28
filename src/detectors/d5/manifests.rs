//! Which manifests a call writes, and which ones an install in it reads (ADR-0034).

use super::limit;
use crate::call::CallKind;
use crate::case::Case;
use crate::project::{MANIFESTS, ManifestHistory, Reads, file_name, is_declaring};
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
    cmp find test [ [[ echo printf cd pushd code md5sum sha256sum sort uniq cut tr nl tar zip \
    prettier eslint sed awk cp mv rm tee touch bash sh zsh dash eval export";
const GIT_READS: &str = "diff log show status blame add commit grep ls-files";
/// What gives an interpreter its code on the command line.
const CODE_FLAGS: &str = "-c -e -p -r -E --eval --print eval";
const INTERPRETERS: &str = "python python2 python3 py node deno bun ruby perl php";
/// Subcommands that run another program, which can do anything with a file.
const RUNS: &str = "run exec dlx x tool";
/// Flags whose value a program writes to.
const OUTPUTS: &str = "-o --output --output-file --out-file";

/// The shell command of a call, parsed once and only when a manifest is at stake.
pub(super) struct ShellCall<'a> {
    case: &'a Case<'a>,
    script: OnceCell<Script>,
    dirs: OnceCell<Dirs>,
    writes: OnceCell<Vec<Write>>,
}

struct Dirs {
    /// Where the command starts, and then each directory it enters.
    all: Vec<String>,
    /// It comes back to where it started.
    returns: bool,
}

/// A manifest the command can write.
struct Write {
    /// Where the command first names it.
    at: usize,
    /// Its real path.
    path: String,
    /// It does write it, and is not only a program that could.
    is_sure: bool,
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

    fn dirs(&self) -> &Dirs {
        self.dirs.get_or_init(|| {
            fn cds<'s>(script: &'s Script, out: &mut Vec<&'s str>) {
                out.extend(script.cds.iter().map(String::as_str));
                script.nested.iter().for_each(|nested| cds(nested, out));
            }
            let call = self.case.call;
            let start = machine::resolve(&self.case.machine().process_dir, &call.cwd);
            let mut visited = Vec::new();
            cds(self.script(), &mut visited);
            let mut dirs = vec![start.clone()];
            let mut returns = false;
            let mut dir = start;
            for cd in visited {
                dir = self.resolve(cd, &dir).unwrap_or(dir);
                returns |= dir == dirs[0];
                if dirs.len() < MAX_DIRS && !dirs.contains(&dir) {
                    dirs.push(dir.clone());
                }
            }
            Dirs { all: dirs, returns }
        })
    }

    fn resolve(&self, path: &str, dir: &str) -> Option<String> {
        surface::resolve(self.case.machine(), path, dir).ok()
    }

    /// Each path that `names` can mean in `dirs`.
    fn places(&self, dirs: &[String], names: &[String]) -> Vec<String> {
        let dirs = dirs.iter();
        let paths = dirs.flat_map(|dir| names.iter().filter_map(|name| self.resolve(name, dir)));
        let mut seen = HashSet::new();
        let paths = paths.take(MAX_PATHS);
        paths.filter(|path| seen.insert(path.clone())).collect()
    }

    /// Where an install of the command can work. Where the command starts is not one of
    /// them if it installs only after a `cd`.
    fn install_dirs(&self) -> &[String] {
        static CD: LazyLock<Regex> =
            LazyLock::new(|| text::pattern(r"(?:^|[;&|({\n])\s*(?:cd|pushd)\s"));
        static BACK: LazyLock<Regex> = LazyLock::new(|| text::pattern(r"\bcd\s+-|\bpopd\b"));
        let (command, dirs) = (self.case.call.command(), self.dirs());
        let is_there = dirs.returns || dirs.all.len() == 1;
        let Some(cd) = CD.find(command).filter(|_| !is_there) else {
            return &dirs.all;
        };
        // A `cd` in a subshell ends with it.
        let after = match cd.as_str().starts_with('(') {
            true => command.rsplit_once(')').map_or("", |(_, after)| after),
            false => "",
        };
        let installs = |text| !shell::scan(text).installs(None).is_empty();
        let starts = BACK.is_match(command) || installs(&command[..cd.start()]) || installs(after);
        if starts { &dirs.all } else { &dirs.all[1..] }
    }

    /// The manifests the command can write, as it spells them, and whether it surely does.
    fn written_names(&self) -> HashMap<String, bool> {
        let command = self.case.call.command();
        let mut found = HashMap::new();
        let sets_package = command.contains("pkg");
        if !sets_package && named(command).next().is_none() {
            return found;
        }
        let script = self.script();
        written_by(script, &mut found);
        // Code in a heredoc is in no argument, and `uv run` can hide the interpreter.
        if CODE_WRITES.is_match(command) && INTERPRETER.is_match(command) {
            found.extend(named(command).map(|name| (name.to_owned(), true)));
        } else if !script.parsed {
            for name in named(command) {
                found.entry(name.to_owned()).or_insert(false);
            }
        }
        found
    }

    /// What `install` takes packages from. `npm ci` takes only what the lockfile has.
    pub(super) fn reads(&self, install: &Install) -> Vec<Reads> {
        if install.global {
            return Vec::new();
        }
        let dirs = match &install.dir {
            Some(dir) => &self.places(self.install_dirs(), std::slice::from_ref(dir)),
            None => self.install_dirs(),
        };
        let every = |kind: fn(String) -> Reads| dirs.iter().cloned().map(kind).collect();
        let mut reads: Vec<Reads> = match (&*install.manager, &*install.subcommand) {
            ("npm" | "pnpm" | "yarn" | "bun", "install" | "i" | "add") | ("yarn", "") => {
                every(Reads::Npm)
            }
            ("uv" | "poetry" | "pdm", "add") => every(Reads::Python),
            ("pip" | "pip3", "install") | ("uv", "pip install") => Vec::new(),
            _ => return Vec::new(),
        };
        let files = self.places(dirs, &install.requirement_files);
        reads.extend(files.into_iter().map(Reads::Requirements));
        for project in &install.projects {
            let (path, extras) = project.split_once('[').unwrap_or((project, ""));
            let extras = extras.trim_end_matches(']').split(',').map(str::trim);
            let extras: Vec<String> = extras.map(str::to_owned).collect();
            let paths = self.places(dirs, &[path.to_owned()]).into_iter();
            reads.extend(paths.map(|path| Reads::Local(path, extras.clone())));
        }
        reads
    }

    /// Resolved once, because each path costs file system calls.
    fn writes(&self) -> &[Write] {
        self.writes.get_or_init(|| {
            let command = self.case.call.command();
            let mut names: Vec<_> = self.written_names().into_iter().collect();
            // The sure ones first, because the list has a limit.
            names.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let mut writes: Vec<Write> = Vec::new();
            for (name, is_sure) in names {
                // `cp a/package.json b` writes a path that the command does not spell, and
                // `npm pkg set` spells none.
                let spelled = [&name, file_name(&name), "pkg"];
                let at = spelled.iter().find_map(|text| command.find(text));
                for path in self.places(&self.dirs().all, std::slice::from_ref(&name)) {
                    if writes.len() >= MAX_PATHS {
                        return writes;
                    }
                    writes.push(Write {
                        at: at.unwrap_or(0),
                        path,
                        is_sure,
                    });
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
    /// The command surely writes a manifest before `install` reads it. An install that was
    /// not found by itself counts as the last thing the command does.
    pub(super) fn reach(
        &self,
        install: &Install,
        reads: &[Reads],
        history: &ManifestHistory,
    ) -> bool {
        let last = self.installs.get(install).copied().unwrap_or(usize::MAX);
        let before = self
            .writes
            .iter()
            .filter(|write| write.is_sure && write.at < last);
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

fn written_by(script: &Script, found: &mut HashMap<String, bool>) {
    let listed = |list: &str, word: &str| list.split_ascii_whitespace().any(|one| one == word);
    let targets = script.writes.iter().chain(&script.deletes);
    let targets = targets.map(|target| target.raw.clone());
    let mut sure: Vec<String> = targets.filter(|path| is_declaring(path)).collect();
    for command in &script.commands {
        let (name, args) = (command.name(), &command.args);
        let has = |list: &str| args.iter().any(|word| listed(list, word));
        // The scan splits `V=$(node -p x)` here. The nested script has it whole.
        let in_substitution = command.before.iter().any(|word| word.contains(['$', '`']));
        let runs = matches!(name, "npx" | "bunx" | "uvx" | "pipx") || has(RUNS);
        // An installer that is given a manifest reads it, unless it runs another program.
        let reads = listed(READERS, name)
            || in_substitution
            || (listed(INTERPRETERS, name) && has(CODE_FLAGS))
            || (name == "git" && has(GIT_READS))
            || (shell::is_installer(name) && !runs);
        let named = args.iter().flat_map(|word| named(word));
        if args.iter().any(|word| word == "inplace") {
            sure.extend(named.map(str::to_owned));
        } else if !reads {
            for name in named {
                found.entry(name.to_owned()).or_insert(false);
            }
        }
        let outputs = args.windows(2).filter(|pair| listed(OUTPUTS, &pair[0]));
        let outputs = outputs.map(|pair| pair[1].as_str());
        let attached = args.iter().filter_map(|word| word.split_once('='));
        let attached = attached.filter(|(flag, _)| listed(OUTPUTS, flag));
        let outputs = outputs.chain(attached.map(|(_, file)| file));
        sure.extend(outputs.filter(|path| is_declaring(path)).map(str::to_owned));
        // `cp a/package.json b` writes `b/package.json`.
        if let ("cp" | "mv", Some((to, from))) = (name, args.split_last())
            && !is_declaring(to)
        {
            let files = from.iter().filter(|path| is_declaring(path));
            sure.extend(files.map(|path| format!("{to}/{}", file_name(path))));
        }
        sure.extend(package_field(args));
    }
    found.extend(sure.into_iter().map(|name| (name, true)));
    for nested in &script.nested {
        written_by(nested, found);
    }
}

/// The manifest that `npm pkg set dependencies.x=1` writes, which it does not name.
fn package_field(args: &[String]) -> Option<String> {
    let at = args.windows(2).position(|pair| pair == ["pkg", "set"])?;
    let sets = args[at..].iter().any(|word| word.contains("ependencies"));
    let prefix = args
        .windows(2)
        .find(|pair| pair[0] == "--prefix" || pair[0] == "-C");
    let dir = prefix.map_or(".", |pair| &pair[1]);
    sets.then(|| format!("{dir}/package.json"))
}

/// Code that opens a file to write it. Read as text, because the code can be in a heredoc.
static CODE_WRITES: LazyLock<Regex> = LazyLock::new(|| {
    text::pattern(concat!(
        r"\b(?:writeFile|appendFile|createWriteStream|write_text|write_bytes|file_put_contents|",
        r"(?:File|Bun)\.write)|",
        r#",\s*(?:mode\s*=\s*)?['"](?:[wax][bt]?\+?|r[bt]?\+|\+?>{1,2})['"]"#,
    ))
});
static INTERPRETER: LazyLock<Regex> =
    LazyLock::new(|| text::pattern(r"\b(?:python|py|node|deno|bun|ruby|perl|php)"));

/// The manifests that `text` names, as it spells them.
fn named(text: &str) -> impl Iterator<Item = &str> {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        let names = MANIFESTS.map(regex::escape).join("|");
        let part = r#"[^\s'"`()<>=;|&,]*"#;
        text::pattern(&format!("{part}(?i-u:{names}|requirements){part}"))
    });
    let named = NAMED.find_iter(text).map(|found| found.as_str());
    named.filter(|path| is_declaring(path))
}

#[cfg(test)]
mod tests;
