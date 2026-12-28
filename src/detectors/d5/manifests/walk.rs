//! Reads a shell command from its start to its end: which commands it has, and when and
//! in which directory each of them runs (ADR-0034). It does not know what a command does.

use super::{INTERPRETERS, MAX_PLACES, MAX_STEPS, SHELLS};
use crate::text;
use regex::Regex;
use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

/// Quotes inside quotes, as in `bash -c "sh -c 'cd x'"`.
const MAX_QUOTES: usize = 3;
/// Text of the scripts that a command runs, counted at each run.
const MAX_SCRIPT_BYTES: usize = 2 * 1024 * 1024;

/// The commands of a text, and the directory each runs in.
#[derive(Default)]
pub(super) struct Walk {
    /// In the order of the text.
    steps: Vec<Step>,
    pub(super) parts: Vec<Part>,
    runs: Vec<Run>,
}

/// From `at` in the command on, it is in `dir`.
struct Step {
    at: usize,
    dir: String,
}

/// One command of the text, or the body of a heredoc that an interpreter runs.
pub(super) struct Part {
    pub(super) text: Range<usize>,
    pub(super) is_code: bool,
}

/// One time that a script in the text runs. It can run again in another directory.
struct Run {
    script: Range<usize>,
    /// Where the command that runs it stands.
    at: usize,
    walk: Walk,
}

/// A time that a place in the text runs.
pub(super) struct Moment {
    /// Compared to tell which of two runs first: the place, after that of each script it
    /// is in.
    pub(super) turn: Vec<usize>,
    pub(super) dir: String,
}

/// The body of a heredoc.
struct Body<'t> {
    text: Range<usize>,
    /// Where the heredoc stands.
    at: usize,
    /// What gets it.
    reader: Option<Reader>,
    /// The file it goes to.
    file: Option<&'t str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reader {
    Shell,
    Interpreter,
}

/// A heredoc whose body is still to come.
struct Heredoc<'t> {
    delimiter: &'t str,
    at: usize,
    reader: Option<Reader>,
    file: Option<&'t str>,
}

impl Walk {
    /// `resolve` gives the real path of a path in a directory.
    pub(super) fn new(
        command: &str,
        dir: String,
        resolve: &dyn Fn(&str, &str) -> Option<String>,
    ) -> Self {
        let walker = Walker {
            command,
            resolve,
            steps: Cell::new(MAX_STEPS),
            parts: Cell::new(MAX_STEPS),
            heredocs: Cell::new(MAX_STEPS),
            script_bytes: Cell::new(MAX_SCRIPT_BYTES),
        };
        walker.walk(0..command.len(), dir, MAX_QUOTES)
    }

    /// This walk and that of each script in it, with the turn that it runs in.
    pub(super) fn all(&self) -> Vec<(Vec<usize>, &Self)> {
        let mut all = vec![(Vec::new(), self)];
        let mut next = 0;
        while let Some((turn, walk)) = all.get(next).cloned() {
            for run in &walk.runs {
                let mut turn = turn.clone();
                turn.push(run.at);
                all.push((turn, &run.walk));
            }
            next += 1;
        }
        all
    }

    /// Each time that the place `at` runs.
    pub(super) fn moments(&self, at: usize) -> Vec<Moment> {
        let runs = self.runs.iter().filter(|run| run.script.contains(&at));
        let mut found = Vec::new();
        for run in runs {
            for mut moment in run.walk.moments(at) {
                moment.turn.insert(0, run.at);
                found.push(moment);
            }
        }
        if found.is_empty() {
            let (turn, dir) = (vec![at], self.dir_at(at));
            found.push(Moment { turn, dir });
        }
        found
    }

    /// The first directories that the command is in.
    pub(super) fn dirs(&self) -> Vec<String> {
        let mut dirs: Vec<String> = Vec::new();
        for step in self.all().iter().flat_map(|(_, walk)| &walk.steps) {
            if dirs.len() < MAX_PLACES && !dirs.contains(&step.dir) {
                dirs.push(step.dir.clone());
            }
        }
        dirs
    }

    /// The directory at a place that is in no script.
    pub(super) fn dir_at(&self, at: usize) -> String {
        let step = self.steps.iter().rev().find(|step| step.at <= at);
        step.map_or_else(String::new, |step| step.dir.clone())
    }
}

struct Walker<'a> {
    command: &'a str,
    resolve: &'a dyn Fn(&str, &str) -> Option<String>,
    /// How many of each the whole command can still have. Scripts can run each other, so
    /// a limit for each one would multiply.
    steps: Cell<usize>,
    parts: Cell<usize>,
    heredocs: Cell<usize>,
    script_bytes: Cell<usize>,
}

/// Takes one, if there is one left.
fn take(left: &Cell<usize>) -> bool {
    let is_left = left.get() > 0;
    left.set(left.get().saturating_sub(1));
    is_left
}

/// The runs of a file by its name: where each stands, and the program, unless the file is
/// one itself.
type FileRuns<'a> = HashMap<&'a str, Vec<(usize, Option<Reader>)>>;

impl<'a> Walker<'a> {
    /// The walk of the script that stands at `script`, and runs in `dir`.
    fn walk(&self, script: Range<usize>, dir: String, depth: usize) -> Walk {
        let mut walk = Walk::default();
        take(&self.steps);
        self.step(&mut walk, script.start, &dir);
        let mut bodies = Vec::new();
        self.follow(script, dir, depth, &mut walk, &mut bodies);
        if depth > 0 {
            self.run(&bodies, depth - 1, &mut walk);
        }
        walk
    }

    fn step(&self, walk: &mut Walk, at: usize, dir: &str) {
        let dir = dir.to_owned();
        walk.steps.push(Step { at, dir });
    }

    fn part(&self, walk: &mut Walk, text: Range<usize>, is_code: bool) {
        take(&self.parts);
        walk.parts.push(Part { text, is_code });
    }

    /// Adds the runs of the scripts in `bodies`.
    fn run(&self, bodies: &[Body], depth: usize, walk: &mut Walk) {
        let files = match bodies.iter().any(|body| body.file.is_some()) {
            true => self.file_runs(walk),
            false => HashMap::new(),
        };
        for body in bodies {
            let script = &self.command[body.text.clone()];
            // `./up.sh`, where the first line of the file can name the program.
            let first = script.lines().next().unwrap_or_default();
            let own = match first.starts_with("#!") && runs_code(first) {
                true => Reader::Interpreter,
                false => Reader::Shell,
            };
            let runs: Vec<_> = match (body.reader, body.file) {
                (Some(reader), _) => vec![(body.at, reader)],
                (None, Some(file)) => {
                    let runs = files.get(file_name(file)).into_iter().flatten();
                    let later = runs.filter(|(at, _)| *at > body.at).take(MAX_PLACES);
                    later
                        .map(|(at, reader)| (*at, reader.unwrap_or(own)))
                        .collect()
                }
                (None, None) => Vec::new(),
            };
            for (at, reader) in runs {
                let left = self.script_bytes.get().checked_sub(script.len());
                let Some(left) = left.filter(|_| self.steps.get() > 0 && self.parts.get() > 0)
                else {
                    return;
                };
                self.script_bytes.set(left);
                let dir = walk.dir_at(at);
                let inside = match reader {
                    Reader::Shell => self.walk(body.text.clone(), dir, depth),
                    Reader::Interpreter => {
                        let mut code = Walk::default();
                        take(&self.steps);
                        self.step(&mut code, body.text.start, &dir);
                        self.part(&mut code, body.text.clone(), true);
                        code
                    }
                };
                walk.runs.push(Run {
                    script: body.text.clone(),
                    at,
                    walk: inside,
                });
            }
        }
    }

    /// The files that the commands of `walk` run.
    fn file_runs(&self, walk: &Walk) -> FileRuns<'a> {
        let mut found = FileRuns::new();
        for part in &walk.parts {
            let command = &self.command[part.text.clone()];
            let start = leading(command);
            let mut words = words(&command[start..]).peekable();
            let mut program = words.next();
            // `npx tsx x.ts` and `pnpm exec tsx x.ts`.
            if program
                .is_some_and(|(_, word)| matches!(word, "npx" | "bunx" | "npm" | "pnpm" | "yarn"))
            {
                let skipped = |word: &str| {
                    word.starts_with('-') || matches!(word, "exec" | "dlx" | "x" | "run")
                };
                while words.next_if(|(_, word)| skipped(word)).is_some() {}
                program = words.next();
            }
            let Some((at, program)) = program else {
                continue;
            };
            let place = part.text.start + start;
            let reader = Reader::named(program);
            if reader.is_none() {
                if program.contains(['/', '\\']) {
                    let runs = found.entry(file_name(program)).or_default();
                    runs.push((place + at, None));
                }
                continue;
            }
            for (at, word) in words {
                // `bash -n x.sh` only checks it, and `-m` and `-c` run something else.
                if matches!(word, "-m" | "-n" | "-c") {
                    break;
                }
                let runs = found.entry(file_name(word)).or_default();
                runs.push((place + at, reader));
            }
        }
        for runs in found.values_mut() {
            runs.sort_by_key(|(at, _)| *at);
        }
        found
    }

    /// Adds what is in `script`, which begins in `dir`. Follows each `cd`, `pushd` and
    /// subshell. A `cd` to a path the text does not say counts as none.
    fn follow(
        &self,
        script: Range<usize>,
        dir: String,
        depth: usize,
        walk: &mut Walk,
        bodies: &mut Vec<Body<'a>>,
    ) {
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
        let start = script.start;
        let text = &self.command[script];
        // Where each group and the current list began, and what `cd -` goes back to.
        let mut groups: Vec<(&str, String, String)> = Vec::new();
        let (mut list, mut left, mut dir) = (dir.clone(), Vec::new(), dir);
        // Their bodies start at the next line.
        let mut heredocs: Vec<Heredoc> = Vec::new();
        let (mut from, mut part) = (0, 0);
        while let Some(found) = TOKEN.captures_at(text, from) {
            let Some(all) = found.get(0).filter(|_| self.steps.get() > 0) else {
                break;
            };
            // Past the limit the rest is one part.
            let is_split = self.parts.get() > 0;
            from = all.end();
            if found.name("comment").is_some() {
                let before = text[..all.start()].chars().next_back();
                // `a#b` is a word.
                if before.is_none_or(|c| c.is_whitespace() || ";&|()".contains(c)) {
                    from = text[from..].find('\n').map_or(text.len(), |at| from + at);
                    if is_split {
                        self.part(walk, start + part..start + all.start(), false);
                        part = from;
                    }
                }
                continue;
            }
            let delimiter = ["a", "b", "c"].iter().find_map(|name| found.name(name));
            if let Some(delimiter) = delimiter {
                // Each one searches its line and the text after it.
                if !take(&self.heredocs) {
                    continue;
                }
                let delimiter = delimiter.as_str().trim_start_matches('\\');
                let rest = text[from..].split_inclusive('\n').next();
                let rest = rest.unwrap_or_default();
                if found.name("message").is_some() {
                    if let Some((_, end)) = heredoc(text, from + rest.len(), delimiter) {
                        let quote = text[end..].find('"').map_or(0, |at| at + 1);
                        from = end + quote;
                    }
                    continue;
                }
                let (reader, file) = receiver(&text[part..all.start()], rest);
                heredocs.push(Heredoc {
                    delimiter,
                    at: start + all.start(),
                    reader,
                    file,
                });
                continue;
            }
            if let Some(quoted) = found.name("quoted") {
                let inner = quoted.start() + 1..quoted.end() - 1;
                // `bash -c '…'` runs what is quoted, and its commands are the parts. With
                // an escape in it the text is not yet what the shell gets.
                let runs = is_split
                    && depth > 0
                    && !text[inner.clone()].contains('\\')
                    && runs_quoted(text, all.start());
                if runs {
                    self.part(walk, start + part..start + all.start(), false);
                    part = all.end();
                }
                let (steps, parts) = (walk.steps.len(), walk.parts.len());
                let left = self.parts.get();
                if depth > 0 {
                    let mut inner_bodies = Vec::new();
                    let inner = start + inner.start..start + inner.end;
                    self.follow(inner, dir.clone(), depth - 1, walk, &mut inner_bodies);
                    if runs {
                        bodies.append(&mut inner_bodies);
                    } else {
                        // Only what `"$(python3 x.py)"` runs is a command.
                        let is_read = quoted.as_str().starts_with('"');
                        let mut is_run = false;
                        let mut inner = walk.parts.split_off(parts);
                        inner.retain(|part| {
                            let before = &self.command[..part.text.start];
                            is_run |= is_read && before.ends_with("$(");
                            is_run &= !before.ends_with(')');
                            is_run
                        });
                        self.parts.set(left.saturating_sub(inner.len()));
                        walk.parts.append(&mut inner);
                    }
                }
                // Where a child goes changes nothing here.
                if walk.steps.len() > steps {
                    self.step(walk, start + all.end(), &dir);
                }
                continue;
            }
            let is_cut = ["next", "job", "end"]
                .iter()
                .any(|name| found.name(name).is_some());
            if is_split && (is_cut || matches!(all.as_str(), "(" | ")")) {
                self.part(walk, start + part..start + all.start(), false);
                part = all.end();
            }
            let next = if let Some(to) = found.name("dir") {
                // Each one costs file system calls, also when it leads nowhere new.
                take(&self.steps);
                let to = (self.resolve)(to.as_str().trim_matches(['"', '\'']), &dir);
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
                self.step(walk, start + all.start(), &dir);
            }
            if found.name("end").is_some() {
                list.clone_from(&dir);
            }
            if all.as_str() == "\n" {
                for one in heredocs.drain(..) {
                    // Without an end it was no heredoc, as in `$((1<<2))`.
                    let Some((body, end)) = heredoc(text, from, one.delimiter) else {
                        continue;
                    };
                    bodies.push(Body {
                        text: start + from..start + from + body.len(),
                        at: one.at,
                        reader: one.reader,
                        file: one.file,
                    });
                    from = end;
                    if is_split {
                        part = end;
                    }
                }
            }
        }
        self.part(walk, start + part..start + text.len(), false);
    }
}

impl Reader {
    /// What a program does with a file that it is given.
    fn named(program: &str) -> Option<Self> {
        let is_in = |list: &str, name: &str| list.split_ascii_whitespace().any(|one| one == name);
        let name = file_name(program).trim_end_matches(".exe");
        // `npx tsx@latest`.
        let name = name.split('@').next().unwrap_or(name);
        if is_in(SHELLS, name) || matches!(name, "source" | ".") {
            return Some(Self::Shell);
        }
        // `python3.12`.
        let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
        (is_in(INTERPRETERS, name) || name == "uv").then_some(Self::Interpreter)
    }
}

/// The words of a command with where each stands, without their quotes. It ends at a
/// quote that has a space in it, because what follows can be only text.
fn words(command: &str) -> impl Iterator<Item = (usize, &str)> {
    static WORD: LazyLock<Regex> = LazyLock::new(|| text::pattern(r"(?:\\\r?\n|\s)*(\S+)"));
    let words = WORD.captures_iter(command).filter_map(|word| word.get(1));
    words.map_while(|word| {
        let bare = word.as_str().trim_matches(['"', '\'']);
        let quotes = word.as_str().matches(['"', '\'']).count();
        let is_whole = quotes == 0 || (quotes == 2 && bare.len() + 2 == word.len());
        let at = word.start() + usize::from(quotes > 0);
        is_whole.then_some((at, bare))
    })
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Where the program of a command stands, after `then`, `sudo`, `A=1` and the like.
pub(super) fn leading(command: &str) -> usize {
    static LEADING: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(concat!(
            r"^(?:\s|\\\r?\n)*(?:(?:then|do|else|elif|if|while|until|!|\{|time|sudo|env|nohup|",
            r"exec|command|(?:poetry|pipenv|pdm|hatch)\s+run|timeout\s+\S+|",
            r#"[A-Za-z_]\w*=(?:"[^"]*"|'[^']*'|[^\s'"])*)(?:\s|\\\r?\n)+"#,
            r"(?:-\S+\s+)*)*",
        ))
    });
    LEADING.find(command).map_or(0, |found| found.end())
}

/// The text starts an interpreter, and does not just have a name such as `gen.py`.
pub(super) fn runs_code(text: &str) -> bool {
    static RUNS: LazyLock<Regex> = LazyLock::new(|| {
        let names = any_of(INTERPRETERS);
        text::pattern(&format!(
            r#"(?:^|[\s;&|(/"'`])(?:(?:{names})[\d.]*(?:\.exe)?|uv[ \t]+run)(?:\s|$)"#
        ))
    });
    RUNS.is_match(text)
}

/// Something runs the quote at `at` as a command, as in `bash -lc '…'` or `eval "…"`.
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

/// What gets a heredoc, or the file it goes to, from the command before it and the line
/// after it.
fn receiver<'t>(before: &'t str, rest: &'t str) -> (Option<Reader>, Option<&'t str>) {
    static QUOTED: LazyLock<Regex> =
        LazyLock::new(|| text::pattern(r#""(?:[^"\\]|\\.)*"|'[^']*'"#));
    static SHELL: LazyLock<Regex> = LazyLock::new(|| {
        let names = any_of(SHELLS);
        text::pattern(&format!(r"(?:^|[\s/])(?:{names})(?:\s|$)"))
    });
    static TARGET: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(r#"(?:>>?|\btee(?:[ \t]+-a)?[ \t])[ \t]*["']?([^\s;&|<>"']+)"#)
    });
    let target = |command: &'t str| {
        let targets = TARGET.captures_iter(command);
        let mut targets = targets.filter_map(|target| Some(target.get(1)?.as_str()));
        targets.find(|file| !file.starts_with("/dev/"))
    };
    let own = QUOTED.replace_all(before, "");
    // `cat > docs/bash <<EOF` runs nothing.
    let own = TARGET.replace_all(&own, "");
    if SHELL.is_match(&own) {
        return (Some(Reader::Shell), None);
    }
    if runs_code(&own) {
        return (Some(Reader::Interpreter), None);
    }
    let mut file = target(before);
    // `cat <<EOF | sudo bash | tee log`.
    for (at, command) in rest.split('|').enumerate().take(MAX_PLACES) {
        // The `||` of `cat <<EOF || exit 1` is no pipe.
        if at > 0 && command.is_empty() {
            break;
        }
        let ends = [";", "&&"].iter().filter_map(|end| command.find(end));
        let end = ends.min();
        let command = &command[..end.unwrap_or(command.len())];
        let program = command.trim_start_matches(['&', '(', ' ']);
        let program = words(&program[leading(program)..]).next();
        let reader = program.and_then(|(_, program)| Reader::named(program));
        if at > 0 && reader.is_some() {
            return (reader, None);
        }
        file = file.or_else(|| target(command));
        if end.is_some() {
            break;
        }
    }
    (None, file)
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

/// `a|b` for a pattern, from `a b`.
pub(super) fn any_of(names: &str) -> String {
    names.replace(' ', "|")
}
