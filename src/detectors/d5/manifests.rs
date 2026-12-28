//! Which manifests a call writes, and which ones an install in it reads (ADR-0034).

use super::limit;
use crate::call::CallKind;
use crate::case::Case;
use crate::project::{MANIFESTS, ManifestHistory, Reads, file_name, is_declaring, with_extras};
use crate::shell::{self, Install, Script};
use crate::{machine, surface, text};
use regex::{Captures, Regex};
use serde_json::Value;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::LazyLock;

/// Places in the text where D5 looks for one manifest, or for an install that does not
/// stand there by itself. Each costs file system calls, and a hook that runs too long
/// gives no verdict.
const MAX_PLACES: usize = 8;
/// Manifests that one call can write, and files or projects that one install can name.
const MAX_PATHS: usize = 200;
/// Changes of directory, heredocs and parts of a command that are told apart.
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
const SHELLS: &str = "bash sh zsh dash ash ksh";
/// Subcommands that run another program, which can do anything with a file.
const RUNS: &str = "run exec dlx x tool";
/// Flags whose value a program writes to.
const OUTPUTS: &str = "-o --output --output-file --out-file";

/// The shell command of a call, parsed once and only when a manifest is at stake.
pub(super) struct ShellCall<'a> {
    case: &'a Case<'a>,
    script: OnceCell<Script>,
    walk: OnceCell<Walk>,
    installs: OnceCell<HashMap<Install, Vec<usize>>>,
    writes: OnceCell<Vec<Write>>,
}

/// From `at` in the command on, it is in `dir`.
struct Step {
    at: usize,
    dir: String,
}

/// One command of the text, or the body of a heredoc that an interpreter runs.
struct Part {
    text: Range<usize>,
    is_body: bool,
}

/// What reading the command from its start to its end finds.
#[derive(Default)]
struct Walk {
    /// In the order of the text.
    steps: Vec<Step>,
    parts: Vec<Part>,
    bodies: Vec<Body>,
}

/// The body of a heredoc that something runs.
struct Body {
    text: Range<usize>,
    /// Where the command that runs it stands. It works in the directory of that place.
    runs_at: usize,
    reader: Reader,
}

/// What gets the body of a heredoc.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reader {
    Shell,
    Interpreter,
    /// It is only text.
    Other,
}

/// A heredoc whose body is still to come.
struct Heredoc<'t> {
    delimiter: &'t str,
    /// Where it stands in the text.
    at: usize,
    reader: Reader,
    /// The file that the body goes to.
    file: Option<&'t str>,
}

impl Reader {
    /// From the line before the heredoc and the line after it.
    fn of(before: &str, rest: &str) -> Self {
        /// `cat <<EOF | sudo bash`.
        static PIPED: LazyLock<Regex> = LazyLock::new(|| {
            let names = any_of(SHELLS);
            text::pattern(&format!(
                r"^[^;&\n]*\|[ \t]*(?:sudo[ \t]+)?(?:[\w./]*/)?(?:{names})\b"
            ))
        });
        if RUNS_SHELL.is_match(before) || PIPED.is_match(rest) {
            Self::Shell
        } else if RUNS_CODE.is_match(before) || RUNS_CODE.is_match(rest) {
            Self::Interpreter
        } else {
            Self::Other
        }
    }

    /// What runs `file`, whose text is `body`, after `from`, and where.
    fn later(text: &str, from: usize, file: &str, body: &str) -> Option<(Self, usize)> {
        let runs = text[from..].match_indices(file_name(file));
        runs.take(MAX_PLACES).find_map(|(at, _)| {
            let at = from + at;
            let line = line_before(text, at);
            let command = line.rsplit([';', '&', '|', '(']).next()?.trim_start();
            // `./up.sh`, where the first line of the file names the program.
            let is_program = command.starts_with(['.', '/']) && !command.contains(' ');
            let program = match is_program {
                true => body.lines().next().filter(|line| line.starts_with("#!"))?,
                false => command,
            };
            if RUNS_CODE.is_match(program) {
                Some((Self::Interpreter, at))
            } else {
                RUNS_SHELL.is_match(program).then_some((Self::Shell, at))
            }
        })
    }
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
            walk: OnceCell::new(),
            installs: OnceCell::new(),
            writes: OnceCell::new(),
        }
    }

    fn script(&self) -> &Script {
        let call = self.case.call;
        self.script
            .get_or_init(|| shell::read(call.command(), &call.cwd, limit(self.case)))
    }

    fn walk(&self) -> &Walk {
        self.walk.get_or_init(|| {
            let call = self.case.call;
            let dir = machine::resolve(&self.case.machine().process_dir, &call.cwd);
            let mut walk = Walk::default();
            walk.steps.push(Step {
                at: 0,
                dir: dir.clone(),
            });
            self.follow(call.command(), 0, dir, MAX_QUOTES, &mut walk);
            let Walk { parts, bodies, .. } = &mut walk;
            parts.sort_by_cached_key(|part| turn(bodies, part.text.start));
            walk
        })
    }

    fn turn(&self, at: usize) -> (usize, usize) {
        turn(&self.walk().bodies, at)
    }

    /// Follows each `cd`, `pushd` and subshell. A `cd` to a path the text does not say
    /// counts as none.
    fn steps(&self) -> &[Step] {
        &self.walk().steps
    }

    /// Adds what is in `text`, which stands at `start` in the command and begins in `dir`.
    fn follow(&self, text: &str, start: usize, dir: String, depth: usize, walk: &mut Walk) {
        static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
            text::pattern(concat!(
                r"(?s:\\.)|[<>]&|&>|>\||<<<|(?P<next>&&|\|&?)|",
                r"(?P<comment>#)|(?P<job>&)|(?P<end>[;\n])|",
                // `git commit -m "$(cat <<'EOF'` opens a quote that the body does not end.
                r#"(?P<message>"\$\([^"'\n()]*)?<<-?[ \t]*(?:"(?P<a>[^"\n]+)"|'(?P<b>[^'\n]+)'|(?P<c>[^\s;&|()<>'"]+))|"#,
                r"(?P<open>[({])|(?P<close>[)}])|\b(?P<back>popd\b|cd[ \t]+-(?:$|[\s;&|)]))|",
                r"\b(?:cd|pushd)[ \t]+(?:-[A-Za-z-]+[ \t]+)?",
                r#"(?P<dir>"[^"\n]*"|'[^'\n]*'|[^\s;&|()"'`]+)|"#,
                r#"(?P<quoted>"(?s:[^"\\]|\\.)*"|'[^']*')"#,
            ))
        });
        // A child gets this text, so where it goes changes nothing here.
        let child = |text: &str, at: usize, dir: &String, walk: &mut Walk| {
            let known = walk.steps.len();
            if depth > 0 {
                self.follow(text, start + at, dir.clone(), depth - 1, walk);
            }
            if walk.steps.len() > known {
                let (at, dir) = (start + at + text.len(), dir.clone());
                walk.steps.push(Step { at, dir });
            }
        };
        let add_part = |text: Range<usize>, walk: &mut Walk| {
            walk.parts.push(Part {
                text: start + text.start..start + text.end,
                is_body: false,
            });
        };
        // Where each group and the current list began, and what `cd -` goes back to.
        let mut groups: Vec<(&str, String, String)> = Vec::new();
        let (mut list, mut left, mut dir) = (dir.clone(), Vec::new(), dir);
        let mut bodies = Vec::new();
        // Their bodies start at the next line.
        let mut heredocs: Vec<Heredoc> = Vec::new();
        let (mut from, mut opened, mut part) = (0, 0, 0);
        while let Some(found) = TOKEN.captures_at(text, from) {
            let Some(all) = found.get(0).filter(|_| walk.steps.len() < MAX_STEPS) else {
                break;
            };
            // Past the limit the rest is one part.
            let is_split = walk.parts.len() < MAX_STEPS;
            let before = text[..all.start()].chars().next_back();
            let is_word_start = before.is_none_or(|c| c.is_whitespace() || ";&|()".contains(c));
            from = all.end();
            if found.name("comment").is_some() {
                // `a#b` is a word.
                if is_word_start {
                    if is_split {
                        add_part(part..all.start(), walk);
                    }
                    from = text[from..].find('\n').map_or(text.len(), |at| from + at);
                    if is_split {
                        part = from;
                    }
                }
                continue;
            }
            let delimiter = ["a", "b", "c"].iter().find_map(|name| found.name(name));
            if let Some(delimiter) = delimiter {
                // Each one searches its line and the text after it.
                opened += 1;
                if opened > MAX_STEPS {
                    continue;
                }
                let rest = text[from..].split('\n').next().unwrap_or_default();
                let before = line_before(text, all.start());
                let delimiter = delimiter.as_str().trim_start_matches('\\');
                let line = text[from..].split_inclusive('\n').next();
                let body = from + line.map_or(0, str::len);
                match found.name("message") {
                    Some(_) => {
                        if let Some((_, end)) = heredoc(text, body, delimiter) {
                            let quote = text[end..].find('"').map_or(0, |at| at + 1);
                            from = end + quote;
                        }
                    }
                    None => heredocs.push(Heredoc {
                        delimiter,
                        at: all.start(),
                        reader: Reader::of(before, rest),
                        file: written_file(before, rest),
                    }),
                }
                continue;
            }
            if let Some(quoted) = found.name("quoted") {
                let inner = &quoted.as_str()[1..quoted.len() - 1];
                // `bash -c '…'` runs what is quoted, and its commands are the parts. With
                // an escape in it the text is not yet what the shell gets.
                let is_script = is_split && depth > 0 && !inner.contains('\\');
                if is_script && runs_quoted(text, all.start()) {
                    add_part(part..all.start(), walk);
                    part = all.end();
                    child(inner, all.start() + 1, &dir, walk);
                } else {
                    let known = walk.parts.len();
                    child(inner, all.start() + 1, &dir, walk);
                    walk.parts.truncate(known);
                }
                continue;
            }
            let is_cut = ["next", "job", "end"]
                .iter()
                .any(|name| found.name(name).is_some());
            if is_split && (is_cut || matches!(all.as_str(), "(" | ")")) {
                add_part(part..all.start(), walk);
                part = all.end();
            }
            let next = if let Some(to) = found.name("dir") {
                let to = self.resolve(to.as_str().trim_matches(['"', '\'']), &dir);
                left.extend(to.is_some().then(|| dir.clone()));
                to
            } else if found.name("back").is_some() {
                left.pop()
            } else if let Some(open) = found.name("open") {
                // `${x}` and `{a,b}` are no groups, but each closes itself.
                groups.push((open.as_str(), dir.clone(), list.clone()));
                list.clone_from(&dir);
                None
            } else if let Some(close) = found.name("close") {
                let open = if close.as_str() == ")" { "(" } else { "{" };
                let group = groups.pop_if(|(opened, ..)| *opened == open);
                group.and_then(|(_, outside, its_list)| {
                    list = its_list;
                    // Only a subshell gives back the directory.
                    (open == "(").then_some(outside)
                })
            } else {
                // `cd app && serve &` runs in a subshell.
                found.name("job").map(|_| list.clone())
            };
            if let Some(next) = next.filter(|next| *next != dir) {
                dir = next;
                walk.steps.push(Step {
                    at: start + all.start(),
                    dir: dir.clone(),
                });
            }
            if found.name("end").is_some() {
                list.clone_from(&dir);
                if all.as_str() == "\n" {
                    for one in heredocs.drain(..) {
                        // Without an end it was no heredoc, as in `$((1<<2))`.
                        let Some((body, end)) = heredoc(text, from, one.delimiter) else {
                            continue;
                        };
                        // A script that is written here can run further on.
                        let run = one
                            .file
                            .and_then(|file| Reader::later(text, end, file, body));
                        let (reader, at) = run.unwrap_or((one.reader, one.at));
                        if reader != Reader::Other {
                            bodies.push(Body {
                                text: start + from..start + from + body.len(),
                                runs_at: start + at,
                                reader,
                            });
                        }
                        from = end;
                        if is_split {
                            part = end;
                        }
                    }
                }
            }
        }
        add_part(part..text.len(), walk);
        self.follow_bodies(bodies, depth, walk);
    }

    /// Adds the scripts in `bodies`, each in the directory it runs in.
    fn follow_bodies(&self, bodies: Vec<Body>, depth: usize, walk: &mut Walk) {
        let mut found = Walk::default();
        for body in bodies {
            if found.steps.len().max(found.parts.len()) >= MAX_STEPS {
                break;
            }
            let dir = dir_at(&walk.steps, body.runs_at);
            let outside = dir_at(&walk.steps, body.text.start);
            let mut inside = Walk::default();
            inside.steps.push(Step {
                at: body.text.start,
                dir: dir.clone(),
            });
            if body.reader == Reader::Interpreter {
                inside.parts.push(Part {
                    text: body.text.clone(),
                    is_body: true,
                });
            } else if depth > 0 {
                let text = &self.case.call.command()[body.text.clone()];
                self.follow(text, body.text.start, dir, depth - 1, &mut inside);
            }
            inside.steps.push(Step {
                at: body.text.end,
                dir: outside,
            });
            found.steps.append(&mut inside.steps);
            found.parts.append(&mut inside.parts);
            found.bodies.append(&mut inside.bodies);
            found.bodies.push(body);
        }
        walk.steps.append(&mut found.steps);
        walk.steps.sort_by_key(|step| step.at);
        walk.parts.append(&mut found.parts);
        walk.bodies.append(&mut found.bodies);
    }

    /// The first directories the command is in.
    fn dirs(&self) -> Vec<String> {
        let mut dirs: Vec<String> = Vec::new();
        for step in self.steps() {
            if dirs.len() < MAX_PLACES && !dirs.contains(&step.dir) {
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
            for (at, part) in parts(command) {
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
            let dir = dir_at(self.steps(), at);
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
        let script = self.script();
        written_by(script, &mut found);
        // Code in a heredoc is in no argument, and `uv run` can hide the interpreter.
        let writes = CODE_WRITES.is_match(command) && INTERPRETER.is_match(command);
        if writes || !script.parsed {
            named(command).for_each(|name| note(&mut found, name, Evidence::Possible));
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
        let projects = install.projects.iter();
        let projects = projects.flat_map(|one| dirs.iter().map(move |dir| (one, dir)));
        for (project, dir) in projects.take(MAX_PATHS) {
            let (path, extras) = with_extras(project);
            reads.extend(
                self.resolve(path, dir)
                    .map(|path| Reads::Local(path, extras)),
            );
        }
        reads
    }

    /// The manifests that one part surely writes, as it spells them.
    fn written_in(&self, part: &Part) -> HashSet<String> {
        let text = &self.case.call.command()[part.text.clone()];
        let mut found = HashMap::new();
        if !part.is_body && may_write(text) {
            let script = shell::read(text, &self.case.call.cwd, limit(self.case));
            written_by(&script, &mut found);
        }
        found.retain(|_, evidence| *evidence == Evidence::Sure);
        let mut names: HashSet<String> = found.into_keys().collect();
        let runs_code = part.is_body || RUNS_CODE.is_match(text);
        if runs_code && CODE_WRITES.is_match(text) {
            names.extend(written_by_code(text));
        }
        names
    }

    /// Resolved once, because each path costs file system calls.
    fn writes(&self) -> &[Write] {
        self.writes.get_or_init(|| {
            let command = self.case.call.command();
            if !may_write(command) {
                return Vec::new();
            }
            let mut writes = Vec::new();
            let mut seen = HashSet::new();
            // The sure ones first, because the list has a limit.
            for part in &self.walk().parts {
                let text = &command[part.text.clone()];
                for name in self.written_in(part) {
                    // `npm pkg set` does not spell it.
                    let mut places = spelled(text, &name, part.text.start);
                    if places.is_empty() {
                        places = spelled(text, "pkg", part.text.start);
                    }
                    if places.is_empty() {
                        places.push(part.text.start);
                    }
                    self.add_writes(&name, Evidence::Sure, &places, &mut seen, &mut writes);
                }
            }
            let mut names: Vec<_> = self.written_names().into_iter().collect();
            names.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            for (name, _) in names {
                let mut places = spelled(command, &name, 0);
                if places.is_empty() {
                    places.push(0);
                }
                self.add_writes(&name, Evidence::Possible, &places, &mut seen, &mut writes);
            }
            writes
        })
    }

    /// Adds the manifest that `name` means at each of `places`, unless it is in `seen`.
    fn add_writes(
        &self,
        name: &str,
        evidence: Evidence,
        places: &[usize],
        seen: &mut HashSet<(String, String)>,
        writes: &mut Vec<Write>,
    ) {
        for &at in places {
            for dir in self.dirs_at([at].into_iter()) {
                if writes.len() < MAX_PATHS
                    && seen.insert((dir.clone(), name.to_owned()))
                    && let Some(path) = self.resolve(name, &dir)
                {
                    writes.push(Write { at, path, evidence });
                }
            }
        }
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
        let last = places.and_then(|places| places.iter().map(|at| self.turn(*at)).max());
        let before = sure.filter(|write| last.is_none_or(|last| self.turn(write.at) < last));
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
            let mut paths = Vec::new();
            case.call
                .args
                .values()
                .for_each(|arg| paths_in(arg, &mut paths));
            paths
                .into_iter()
                .take(MAX_PATHS)
                .filter_map(|path| surface::resolve(case.machine(), path, &case.call.cwd).ok())
                .collect()
        }
        CallKind::FileRead | CallKind::NetFetch | CallKind::Subagent => Vec::new(),
    }
}

/// The manifests that an argument is, or has in a list. Each tool has its own name for one.
fn paths_in<'v>(value: &'v Value, paths: &mut Vec<&'v str>) {
    match value {
        Value::String(text) if is_declaring(text) => paths.push(text),
        Value::Array(items) => items.iter().for_each(|item| paths_in(item, paths)),
        Value::Object(map) => map.values().for_each(|item| paths_in(item, paths)),
        _ => {}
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
    static CALL: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(concat!(
            r"\b(?:require|readFile(?:Sync)?|readTextFile(?:Sync)?|open)\((?:[^()]|\([^()]*\))*\)|",
            r"(?:\bPath\([^()]*\)|\b\w+)\.(?:read_\w+|exists|open)\([^()]*\)",
        ))
    });
    /// The file that is copied, which is only read.
    static COPIED: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(r"\b((?:copyFile(?:Sync)?|shutil\.copy\w*)\()(?:[^(),]|\([^()]*\))*,")
    });
    static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(concat!(
            r"\b([A-Za-z_]\w*)\s*(?::\s*\w+\s*)?=\s*",
            r"(?:[^\n;=]*?(?:\bPath\(|\bpath\.(?:join|resolve|abspath)\(|/)[^\n;=]*?)?",
            r#"["']([^"'\n]*)["'][\s)]*(?:\.(?:resolve|absolute)\(\)\s*)?(?:$|[;,\n])"#,
        ))
    });
    let code = BREAK.replace_all(code, "$1 ");
    let code = COPIED.replace_all(&code, "$1");
    // A call that only reads the manifest does not count as naming it.
    let code = CALL.replace_all(&code, |call: &Captures| {
        match CODE_WRITES.is_match(&call[0]) {
            true => call[0].to_owned(),
            false => String::new(),
        }
    });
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

/// Where `text`, which stands at `start`, names a manifest that a write gives as `name`.
/// `cp a/package.json b` writes a path that the command does not spell.
fn spelled(text: &str, name: &str, start: usize) -> Vec<usize> {
    let found = [name, file_name(name)]
        .into_iter()
        .find(|one| text.contains(one));
    let places = found.into_iter().flat_map(|one| text.match_indices(one));
    places.map(|(at, _)| start + at).take(MAX_PLACES).collect()
}

/// What to compare to tell which of two places in the text runs first.
fn turn(bodies: &[Body], at: usize) -> (usize, usize) {
    let body = bodies.iter().find(|body| body.text.contains(&at));
    (body.map_or(at, |body| body.runs_at), at)
}

/// The directory that the command is in at a place in the text.
fn dir_at(steps: &[Step], at: usize) -> String {
    let step = steps.iter().rev().find(|step| step.at <= at);
    step.map_or_else(String::new, |step| step.dir.clone())
}

/// `a|b` for a pattern, from `a b`.
fn any_of(names: &str) -> String {
    names.replace(' ', "|")
}

/// The file that a line with a heredoc sends the body to.
fn written_file<'t>(before: &'t str, rest: &'t str) -> Option<&'t str> {
    static TARGET: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(r#"(?:>>?|\btee(?:[ \t]+-a)?[ \t])[ \t]*["']?([^\s;&|<>"']+)"#)
    });
    let targets = TARGET
        .captures_iter(rest)
        .chain(TARGET.captures_iter(before));
    let mut targets = targets.filter_map(|target| Some(target.get(1)?.as_str()));
    targets.find(|file| !file.starts_with("/dev/"))
}

/// The quote at `at` is the script of a shell, as in `bash -lc '…'`.
fn runs_quoted(text: &str, at: usize) -> bool {
    /// Enough for the shell and its flags. A command can have very many quotes.
    const WINDOW: usize = 64;
    static SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
        let names = any_of(SHELLS);
        text::pattern(&format!(
            r#"(?:^|[\s;&|(/\\])(?:(?:{names}|su)(?:\.exe)?["']?[ \t]+(?:[\w+-]+[ \t]+)*-\w*c|{rest})[ \t]+$"#,
            rest = r"eval|cmd(?:\.exe)?[ \t]+/c|ssh(?:[ \t]+[^\s;&|]+)+",
        ))
    });
    let from = text.floor_char_boundary(at.saturating_sub(WINDOW));
    SCRIPT.is_match(&text[from..at])
}

fn line_before(text: &str, at: usize) -> &str {
    text[..at].rsplit('\n').next().unwrap_or_default()
}

/// The body of a heredoc that starts at `from`, and where the line after it starts.
fn heredoc<'t>(text: &'t str, from: usize, delimiter: &str) -> Option<(&'t str, usize)> {
    let mut at = from;
    for line in text[from..].split_inclusive('\n') {
        if line.trim() == delimiter {
            return Some((&text[from..at], at + line.len()));
        }
        at += line.len();
    }
    None
}

/// The commands of `text` with where each stands, the last first. A `\` at the end of a
/// line continues it.
fn parts(text: &str) -> Vec<(usize, &str)> {
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| text::pattern(r"(?s:\\.)|[\n;&|()]"));
    let mut parts = Vec::new();
    let mut at = 0;
    for split in SPLIT.find_iter(text) {
        if !split.as_str().starts_with('\\') {
            parts.push((at, &text[at..split.start()]));
            at = split.end();
        }
    }
    parts.push((at, &text[at..]));
    let last = parts.len().saturating_sub(MAX_STEPS);
    parts.drain(..last);
    parts.reverse();
    parts
}

/// A line that ends in the arguments of a shell.
static RUNS_SHELL: LazyLock<Regex> = LazyLock::new(|| {
    let names = any_of(SHELLS);
    text::pattern(&format!(r"(?:^|[\s;&|(/])(?:{names})(?:[ \t][^|;&\n]*)?$"))
});
/// A command that starts an interpreter, and not just a name such as `gen.py`.
static RUNS_CODE: LazyLock<Regex> = LazyLock::new(|| {
    let names = any_of(INTERPRETERS);
    text::pattern(&format!(
        r#"(?:^|[\s;&|(/"'`])(?:(?:{names})[\d.]*(?:\.exe)?|uv[ \t]+run|tsx|ts-node)(?:\s|$)"#
    ))
});
static INTERPRETER: LazyLock<Regex> = LazyLock::new(|| {
    let names = any_of(INTERPRETERS);
    text::pattern(&format!(r"\b(?:{names})"))
});

/// `text` names a manifest, or has the `npm pkg set` that does not.
fn may_write(text: &str) -> bool {
    text.contains("pkg") || named(text).next().is_some()
}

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
