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
use std::ops::Range;
use std::sync::LazyLock;

/// Places in the text where one manifest is looked for, and manifests one command can
/// write. Each costs file system calls, and a hook that runs too long gives no verdict.
const MAX_DIRS: usize = 8;
const MAX_PATHS: usize = 200;
/// Changes of directory that are followed, and parts of a command searched for installs.
/// Past them an install is checked in the wrong directory.
const MAX_STEPS: usize = 1_000;
/// Quotes inside quotes, as in `bash -c "sh -c 'cd x'"`.
const MAX_QUOTES: usize = 3;

/// Programs that only read the files they are given, or whose writes the shell reader finds.
const READERS: &str = "cat bat head tail less more grep egrep fgrep rg ag jq ls stat file wc diff \
    cmp find test [ [[ echo printf cd pushd code md5sum sha256sum sort uniq cut tr nl tar zip \
    prettier eslint sed awk cp mv rm tee touch eval export";
const GIT_READS: &str = "diff log show status blame add commit grep ls-files";
/// What gives an interpreter its code on the command line.
const CODE_FLAGS: &str = "-c -lc -ic -e -p -pe -r -E --eval --print eval";
const INTERPRETERS: &str = "python python2 python3 py node deno bun ruby perl php";
const SHELLS: &str = "bash sh zsh dash";
/// Subcommands that run another program, which can do anything with a file.
const RUNS: &str = "run exec dlx x tool";
/// Flags whose value a program writes to.
const OUTPUTS: &str = "-o --output --output-file --out-file";

/// The shell command of a call, parsed once and only when a manifest is at stake.
pub(super) struct ShellCall<'a> {
    case: &'a Case<'a>,
    script: OnceCell<Script>,
    steps: OnceCell<Vec<Step>>,
    installs: OnceCell<HashMap<Install, Vec<usize>>>,
    writes: OnceCell<Vec<Write>>,
}

/// From `at` in the command on, it is in `dir`.
struct Step {
    at: usize,
    dir: String,
}

/// How sure it is that a command writes a manifest it names.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Evidence {
    /// A program is given it, which can read it or write it.
    Possible,
    Sure,
}

/// A manifest the command can write.
struct Write {
    /// Where the command first names it.
    at: usize,
    /// Its real path.
    path: String,
    evidence: Evidence,
}

impl<'a> ShellCall<'a> {
    pub(super) fn new(case: &'a Case<'a>) -> Self {
        Self {
            case,
            script: OnceCell::new(),
            steps: OnceCell::new(),
            installs: OnceCell::new(),
            writes: OnceCell::new(),
        }
    }

    fn script(&self) -> &Script {
        let call = self.case.call;
        self.script
            .get_or_init(|| shell::read(call.command(), &call.cwd, limit(self.case)))
    }

    /// Follows each `cd`, `pushd` and subshell. A `cd` to a path the text does not say
    /// counts as none.
    fn steps(&self) -> &[Step] {
        self.steps.get_or_init(|| {
            let call = self.case.call;
            let dir = machine::resolve(&self.case.machine().process_dir, &call.cwd);
            let mut steps = vec![Step {
                at: 0,
                dir: dir.clone(),
            }];
            self.follow(call.command(), 0, dir, MAX_QUOTES, &mut steps);
            steps
        })
    }

    /// Adds the steps of `text`, which stands at `start` in the command and begins in `dir`.
    fn follow(&self, text: &str, start: usize, dir: String, depth: usize, steps: &mut Vec<Step>) {
        static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
            text::pattern(concat!(
                r"(?s:\\.)|(?:^|\s)#[^\n]*|&&|>&|&>|(?P<job>&)|(?P<end>[;\n])|",
                r"(?P<open>\()|(?P<close>\))|\b(?P<back>popd\b|cd\s+-(?:$|[\s;&|)]))|",
                r"\b(?:cd|pushd)\s+(?:-[A-Za-z-]+\s+)?",
                r#"(?P<dir>"[^"\n]*"|'[^'\n]*'|[^\s;&|()"'`]+)|"#,
                r#"(?P<quoted>"(?s:[^"\\]|\\.)*"|'[^']*')"#,
            ))
        });
        let bodies = heredocs(text);
        // Where each subshell and the current list began, and what `cd -` goes back to.
        let (mut outer, mut list, mut left) = (Vec::new(), dir.clone(), Vec::new());
        let mut dir = dir;
        for found in TOKEN.captures_iter(text) {
            let at = found.get(0).map_or(0, |all| all.start());
            if steps.len() >= MAX_STEPS {
                return;
            }
            if bodies.iter().any(|body| body.contains(&at)) {
                continue;
            }
            if let Some(quoted) = found.name("quoted") {
                // A shell that gets it as its code is a child, so it changes nothing here.
                let inner = &quoted.as_str()[1..quoted.len() - 1];
                let known = steps.len();
                if depth > 0 {
                    self.follow(inner, start + at + 1, dir.clone(), depth - 1, steps);
                }
                if steps.len() > known {
                    steps.push(Step {
                        at: start + quoted.end(),
                        dir: dir.clone(),
                    });
                }
                continue;
            }
            let next = if let Some(to) = found.name("dir") {
                let to = self.resolve(to.as_str().trim_matches(['"', '\'']), &dir);
                left.extend(to.is_some().then(|| dir.clone()));
                to
            } else if found.name("back").is_some() {
                left.pop()
            } else if found.name("open").is_some() {
                outer.push((dir.clone(), std::mem::replace(&mut list, dir.clone())));
                None
            } else if found.name("close").is_some() {
                outer.pop().map(|(before, its_list)| {
                    list = its_list;
                    before
                })
            } else if found.name("job").is_some() {
                // `cd app && serve &` runs in a subshell.
                Some(list.clone())
            } else {
                None
            };
            if let Some(next) = next.filter(|next| *next != dir) {
                dir = next;
                steps.push(Step {
                    at: start + at,
                    dir: dir.clone(),
                });
            }
            if found.name("end").is_some() {
                list.clone_from(&dir);
            }
        }
    }

    /// The first directories the command is in.
    fn dirs(&self) -> Vec<String> {
        let mut dirs: Vec<String> = Vec::new();
        for step in self.steps() {
            if dirs.len() < MAX_DIRS && !dirs.contains(&step.dir) {
                dirs.push(step.dir.clone());
            }
        }
        dirs
    }

    /// Where each install stands in the text.
    fn installs(&self) -> &HashMap<Install, Vec<usize>> {
        self.installs.get_or_init(|| {
            let command = self.case.call.command();
            let mut installs: HashMap<_, Vec<usize>> = HashMap::new();
            let parts = command.rsplit(['\n', ';', '&', '|', '(', ')']);
            for part in parts.take(MAX_STEPS) {
                let at = part.as_ptr() as usize - command.as_ptr() as usize;
                // The end of `bash -c "cd app && npm i"`.
                let inner = part.trim().trim_matches(['"', '\'']);
                for text in [part, inner] {
                    for install in shell::scan(text).installs(None) {
                        installs.entry(install).or_default().push(at);
                    }
                }
            }
            installs
        })
    }

    /// Where `install` works. One that does not stand in the text by itself can be in any
    /// directory of the command.
    fn install_dirs(&self, install: &Install) -> Vec<String> {
        match self.installs().get(install) {
            Some(places) => self.dirs_at(places.iter().copied()),
            None => self.dirs(),
        }
    }

    fn dirs_at(&self, places: impl Iterator<Item = usize>) -> Vec<String> {
        let mut dirs: Vec<String> = Vec::new();
        for at in places {
            let step = self.steps().iter().rev().find(|step| step.at <= at);
            let dir = step.map_or_else(String::new, |step| step.dir.clone());
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        dirs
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

    /// The manifests the command can write, as it spells them.
    fn written_names(&self) -> HashMap<String, Evidence> {
        let command = self.case.call.command();
        let mut found = HashMap::new();
        let sets_package = command.contains("pkg");
        if !sets_package && named(command).next().is_none() {
            return found;
        }
        let script = self.script();
        written_by(script, &mut found);
        // Code in a heredoc is in no argument, and `uv run` can hide the interpreter.
        let writes = CODE_WRITES.is_match(command) && INTERPRETER.is_match(command);
        if writes || !script.parsed {
            named(command).for_each(|name| note(&mut found, name, Evidence::Possible));
        }
        if writes {
            let sure = written_by_code(command);
            sure.for_each(|name| note(&mut found, &name, Evidence::Sure));
        }
        found
    }

    /// What `install` takes packages from. `npm ci` takes only what the lockfile has.
    pub(super) fn reads(&self, install: &Install) -> Vec<Reads> {
        if install.global {
            return Vec::new();
        }
        let mut dirs = self.install_dirs(install);
        if let Some(dir) = &install.dir {
            dirs = self.places(&dirs, std::slice::from_ref(dir));
        }
        let every = |kind: fn(String) -> Reads| dirs.iter().cloned().map(kind).collect();
        let mut reads: Vec<Reads> = match (&*install.manager, &*install.subcommand) {
            ("npm" | "pnpm" | "yarn" | "bun", "install" | "i" | "add") | ("yarn", "") => {
                every(Reads::Npm)
            }
            ("uv" | "poetry" | "pdm", "add") => every(Reads::Python),
            ("pip" | "pip3", "install") | ("uv", "pip install") => Vec::new(),
            _ => return Vec::new(),
        };
        let files = self.places(&dirs, &install.requirement_files);
        reads.extend(files.into_iter().map(Reads::Requirements));
        for project in &install.projects {
            let (path, extras) = project.split_once('[').unwrap_or((project, ""));
            let extras = extras.trim_end_matches(']').split(',').map(str::trim);
            let extras: Vec<String> = extras.map(str::to_owned).collect();
            let paths = self.places(&dirs, &[path.to_owned()]).into_iter();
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
            for (name, evidence) in names {
                // `cp a/package.json b` writes a path that the command does not spell, and
                // `npm pkg set` spells none.
                let spelled = [&name, file_name(&name), "pkg"];
                let spelled = spelled.into_iter().find(|text| command.contains(text));
                let places = command.match_indices(spelled.unwrap_or_default());
                let places: Vec<usize> = places.map(|(at, _)| at).take(MAX_DIRS).collect();
                let at = places.first().copied();
                let dirs = self.dirs_at(places.into_iter());
                for path in self.places(&dirs, std::slice::from_ref(&name)) {
                    if writes.len() >= MAX_PATHS {
                        return writes;
                    }
                    writes.push(Write {
                        at: at.unwrap_or(0),
                        path,
                        evidence,
                    });
                }
            }
            writes
        })
    }

    /// The command surely writes a manifest before `install` reads it. An install that does
    /// not stand in the text by itself counts as the last thing the command does.
    pub(super) fn changes(
        &self,
        install: &Install,
        reads: &[Reads],
        history: &ManifestHistory,
    ) -> bool {
        let writes = self.writes().iter();
        let mut sure = writes
            .filter(|write| write.evidence == Evidence::Sure)
            .peekable();
        if sure.peek().is_none() {
            return false;
        }
        let places = self.installs().get(install);
        let last = places.and_then(|places| places.iter().max().copied());
        let before = sure.filter(|write| last.is_none_or(|last| write.at < last));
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

/// Keeps the stronger of two.
fn note(found: &mut HashMap<String, Evidence>, name: &str, evidence: Evidence) {
    let known = found.entry(name.to_owned()).or_insert(evidence);
    *known = evidence.max(*known);
}

fn written_by(script: &Script, found: &mut HashMap<String, Evidence>) {
    let listed = |list: &str, word: &str| list.split_ascii_whitespace().any(|one| one == word);
    let is_code = |word: &String| listed(CODE_FLAGS, word);
    let targets = script.writes.iter().chain(&script.deletes);
    let targets = targets.map(|target| target.raw.clone());
    let mut sure: Vec<String> = targets.filter(|path| is_declaring(path)).collect();
    for command in &script.commands {
        let (name, args) = (command.name(), &command.args);
        let has = |list: &str| args.iter().any(|word| listed(list, word));
        // The scan splits `V=$(node -p x)` here. The nested script has it whole.
        let in_substitution = command.before.iter().any(|word| word.contains(['$', '`']));
        let mut flags = args
            .iter()
            .take_while(|word| is_code(word) || word.starts_with('-'));
        let has_code = flags.any(is_code);
        let runs = matches!(name, "npx" | "bunx" | "uvx" | "pipx") || has(RUNS);
        // An installer that is given a manifest reads it, unless it runs another program.
        let reads = listed(READERS, name)
            || in_substitution
            || ((listed(INTERPRETERS, name) || listed(SHELLS, name)) && has_code)
            || (name == "git" && has(GIT_READS))
            || (shell::is_installer(name) && !runs);
        let named = args.iter().flat_map(|word| named(word));
        // `awk -i inplace` and `sed --in-place`.
        let in_place = |word: &String| word == "inplace" || word.starts_with("--in-place");
        if args.iter().any(in_place) {
            sure.extend(named.map(str::to_owned));
        } else if !reads {
            named.for_each(|name| note(found, name, Evidence::Possible));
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
    sure.iter()
        .for_each(|name| note(found, name, Evidence::Sure));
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

/// Code that writes a file. Read as text, because the code can be in a heredoc.
static CODE_WRITES: LazyLock<Regex> = LazyLock::new(|| {
    text::pattern(concat!(
        r"\b(?:writeFile|appendFile|createWriteStream|copyFile|write_text|write_bytes|",
        r"writeTextFile|file_put_contents|(?:File|Bun)\.write|(?:os|fs)\.(?:replace|rename)|renameSync|",
        r"shutil\.(?:copy|move)|Path\([^()]*\)\.(?:replace|rename))|",
        r#"[,(]\s*(?:mode\s*=\s*)?['"](?:[wax][bt]?\+?|r[bt]?\+|\+?>{1,2})['"]"#,
    ))
});
/// The manifests that a statement with one of those calls names, itself or through a
/// variable.
fn written_by_code(code: &str) -> impl Iterator<Item = String> {
    /// A call that goes on over several lines.
    static BREAK: LazyLock<Regex> = LazyLock::new(|| text::pattern(r"([(,\[{])\s*\n\s*"));
    static READS: LazyLock<Regex> =
        LazyLock::new(|| text::pattern(r"\b(?:require|readFile(?:Sync)?|open)\([^(),]*\)"));
    static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(r#"\b([A-Za-z_]\w*)\s*=\s*(?:[\w.]+\()*["']([^"'\n]*)["']"#)
    });
    let code = BREAK.replace_all(code, "$1 ");
    let code = READS.replace_all(&code, "");
    let variables = VARIABLE.captures_iter(&code);
    let variables = variables.map(|found| found.extract::<2>().1);
    let variables: HashMap<&str, &str> = variables
        .filter(|[_, path]| is_declaring(path))
        .map(|[variable, path]| (variable, path))
        .collect();
    let mut found = Vec::new();
    for statement in code.split(['\n', ';']) {
        if CODE_WRITES.is_match(statement) {
            found.extend(named(statement).map(str::to_owned));
            let words = statement.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            let used = words.filter_map(|word| variables.get(word));
            found.extend(used.map(|path| (*path).to_owned()));
        }
    }
    found.into_iter()
}

/// The bodies of the heredocs in `text`, which are data to the shell that reads it.
fn heredocs(text: &str) -> Vec<Range<usize>> {
    static START: LazyLock<Regex> =
        LazyLock::new(|| text::pattern(r#"<<-?\s*["']?([A-Za-z_]\w*)["']?[^\n]*\n"#));
    let mut bodies: Vec<Range<usize>> = Vec::new();
    for found in START.captures_iter(text).take(MAX_STEPS) {
        let start = found.get(0).map_or(0, |all| all.end());
        if bodies.last().is_some_and(|body| start <= body.end) {
            continue;
        }
        let mut end = start;
        for line in text[start..].split_inclusive('\n') {
            if line.trim() == &found[1] {
                break;
            }
            end += line.len();
        }
        bodies.push(start..end);
    }
    bodies
}

static INTERPRETER: LazyLock<Regex> = LazyLock::new(|| {
    let names = INTERPRETERS.replace(' ', "|");
    text::pattern(&format!(r"\b(?:{names})"))
});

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
