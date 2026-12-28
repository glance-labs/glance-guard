//! Reads a shell command from its start to its end: which commands it has, and when and
//! in which directory each of them runs (ADR-0034).

use super::{INTERPRETERS, MAX_PLACES, MAX_STEPS, SHELLS};
use crate::text;
use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

/// Quotes inside quotes, as in `bash -c "sh -c 'cd x'"`.
const MAX_QUOTES: usize = 3;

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
    /// What gets it, and where that stands.
    reader: Option<(Reader, usize)>,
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
    reader: Option<(Reader, usize)>,
    file: Option<&'t str>,
}

impl Walk {
    /// `resolve` gives the real path of a path in a directory.
    pub(super) fn new(
        command: &str,
        dir: String,
        resolve: &dyn Fn(&str, &str) -> Option<String>,
    ) -> Self {
        Walker { command, resolve }.walk(0..command.len(), dir, MAX_QUOTES)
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

    fn step(&mut self, at: usize, dir: &str) {
        let dir = dir.to_owned();
        self.steps.push(Step { at, dir });
    }

    fn part(&mut self, text: Range<usize>) {
        let is_code = false;
        self.parts.push(Part { text, is_code });
    }
}

struct Walker<'a> {
    command: &'a str,
    resolve: &'a dyn Fn(&str, &str) -> Option<String>,
}

impl<'a> Walker<'a> {
    /// The walk of the script that stands at `script`, and runs in `dir`.
    fn walk(&self, script: Range<usize>, dir: String, depth: usize) -> Walk {
        let mut walk = Walk::default();
        walk.step(script.start, &dir);
        let mut bodies = Vec::new();
        self.follow(script, dir, depth, &mut walk, &mut bodies);
        if depth > 0 {
            self.run(&bodies, depth - 1, &mut walk);
        }
        walk
    }

    /// Adds the runs of the scripts in `bodies`.
    fn run(&self, bodies: &[Body], depth: usize, walk: &mut Walk) {
        let (mut steps, mut parts) = (0, 0);
        for body in bodies {
            let script = &self.command[body.text.clone()];
            let later = |file: &str| {
                let parts = walk.parts.iter();
                let parts = parts.filter(|part| part.text.start >= body.text.end);
                let runs = parts.filter_map(|part| {
                    let (reader, at) = runs_file(&self.command[part.text.clone()], file, script)?;
                    Some((reader, part.text.start + at))
                });
                runs.take(MAX_PLACES).collect()
            };
            let runs: Vec<_> = match (body.reader, body.file) {
                (Some(reader), _) => vec![reader],
                (None, Some(file)) => later(file),
                (None, None) => Vec::new(),
            };
            for (reader, at) in runs {
                if steps >= MAX_STEPS || parts >= MAX_STEPS {
                    return;
                }
                let dir = walk.dir_at(at);
                let inside = match reader {
                    Reader::Shell => self.walk(body.text.clone(), dir, depth),
                    Reader::Interpreter => {
                        let mut code = Walk::default();
                        code.step(body.text.start, &dir);
                        code.parts.push(Part {
                            text: body.text.clone(),
                            is_code: true,
                        });
                        code
                    }
                };
                steps += inside.steps.len();
                parts += inside.parts.len();
                walk.runs.push(Run {
                    script: body.text.clone(),
                    at,
                    walk: inside,
                });
            }
        }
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
        let (mut from, mut opened, mut part) = (0, 0, 0);
        while let Some(found) = TOKEN.captures_at(text, from) {
            let Some(all) = found.get(0).filter(|_| walk.steps.len() < MAX_STEPS) else {
                break;
            };
            // Past the limit the rest is one part.
            let is_split = walk.parts.len() < MAX_STEPS;
            from = all.end();
            if found.name("comment").is_some() {
                let before = text[..all.start()].chars().next_back();
                // `a#b` is a word.
                if before.is_none_or(|c| c.is_whitespace() || ";&|()".contains(c)) {
                    from = text[from..].find('\n').map_or(text.len(), |at| from + at);
                    if is_split {
                        walk.part(start + part..start + all.start());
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
                let before = text[..all.start()].rsplit('\n').next().unwrap_or_default();
                let reader = Reader::of(before, rest.trim_end());
                heredocs.push(Heredoc {
                    delimiter,
                    reader: reader.map(|reader| (reader, start + all.start())),
                    file: written_file(before, rest),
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
                    walk.part(start + part..start + all.start());
                    part = all.end();
                }
                let (steps, parts) = (walk.steps.len(), walk.parts.len());
                if depth > 0 {
                    let mut inner_bodies = Vec::new();
                    let inner = start + inner.start..start + inner.end;
                    self.follow(inner, dir.clone(), depth - 1, walk, &mut inner_bodies);
                    if runs {
                        bodies.append(&mut inner_bodies);
                    } else {
                        walk.parts.truncate(parts);
                    }
                }
                // Where a child goes changes nothing here.
                if walk.steps.len() > steps {
                    walk.step(start + all.end(), &dir);
                }
                continue;
            }
            let is_cut = ["next", "job", "end"]
                .iter()
                .any(|name| found.name(name).is_some());
            if is_split && (is_cut || matches!(all.as_str(), "(" | ")")) {
                walk.part(start + part..start + all.start());
                part = all.end();
            }
            let next = if let Some(to) = found.name("dir") {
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
                walk.step(start + all.start(), &dir);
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
        walk.part(start + part..start + text.len());
    }
}

impl Reader {
    /// What gets a heredoc, from the line before it and after it.
    fn of(before: &str, rest: &str) -> Option<Self> {
        static QUOTED: LazyLock<Regex> =
            LazyLock::new(|| text::pattern(r#""(?:[^"\\]|\\.)*"|'[^']*'"#));
        /// `cat <<EOF | sudo bash`.
        static PIPED: LazyLock<Regex> = LazyLock::new(|| {
            let names = any_of(SHELLS);
            text::pattern(&format!(
                r"^[^;&\n]*\|[ \t]*(?:sudo[ \t]+)?(?:[\w./]*/)?(?:{names})\b"
            ))
        });
        /// A line that ends in the arguments of a shell.
        static SHELL: LazyLock<Regex> = LazyLock::new(|| {
            let names = any_of(SHELLS);
            text::pattern(&format!(r"(?:^|[\s;&|(/])(?:{names})(?:[ \t][^|;&\n]*)?$"))
        });
        let before = QUOTED.replace_all(before, "");
        if SHELL.is_match(&before) || PIPED.is_match(rest) {
            return Some(Self::Shell);
        }
        (runs_code(&before) || runs_code(rest)).then_some(Self::Interpreter)
    }
}

/// What runs `file` in one command, and where in it the file stands.
fn runs_file(command: &str, file: &str, script: &str) -> Option<(Reader, usize)> {
    static SHELL: LazyLock<Regex> = LazyLock::new(|| {
        let names = any_of(SHELLS);
        text::pattern(&format!(r"^(?:(?:\S*/)?(?:{names})(?:\.exe)?|source|\.)\s"))
    });
    static CODE: LazyLock<Regex> = LazyLock::new(|| {
        let names = any_of(INTERPRETERS);
        text::pattern(&format!(
            r"^(?:(?:\S*/)?(?:{names})[\d.]*(?:\.exe)?|uv\s+run|tsx|ts-node)\s"
        ))
    });
    let is_quote = |c| matches!(c, '"' | '\'');
    let file = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let command_start = leading(command);
    command.match_indices(file).find_map(|(at, _)| {
        let after = command[at + file.len()..].chars().next();
        let before = command.get(command_start..at)?;
        let words = before.trim_end_matches(|c: char| !c.is_whitespace() && !is_quote(c));
        let path = &before[words.len()..];
        let is_whole = path.is_empty() || path.ends_with(['/', '\\']);
        if !is_whole || after.is_some_and(|c| !c.is_whitespace() && !is_quote(c)) {
            return None;
        }
        let program = words.trim_end_matches(is_quote);
        if program.is_empty() {
            // `./up.sh`, where the first line of the file can name the program.
            let first = script.lines().next().unwrap_or_default();
            let is_code = first.starts_with("#!") && runs_code(first);
            let reader = if is_code {
                Reader::Interpreter
            } else {
                Reader::Shell
            };
            return (!path.is_empty()).then_some((reader, at));
        }
        // `echo "bash x.sh"` only says it, and `bash -n x.sh` only checks it.
        let is_checked = program
            .split_whitespace()
            .any(|word| matches!(word, "-m" | "-n"));
        if is_checked || program.contains(is_quote) {
            None
        } else if SHELL.is_match(program) {
            Some((Reader::Shell, at))
        } else {
            CODE.is_match(program).then_some((Reader::Interpreter, at))
        }
    })
}

/// Where the program of a command stands, after `then`, `sudo`, `A=1` and the like.
pub(super) fn leading(command: &str) -> usize {
    static LEADING: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(concat!(
            r"^\s*(?:(?:then|do|else|elif|if|while|until|!|\{|time|sudo|env|nohup|exec|command|",
            r"(?:poetry|pipenv|pdm|hatch)\s+run|timeout\s+\S+|[A-Za-z_]\w*=[^\s'\x22]*)\s+",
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
            r#"(?:^|[\s;&|(/"'`])(?:(?:{names})[\d.]*(?:\.exe)?|uv[ \t]+run|tsx|ts-node)(?:\s|$)"#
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

/// The file that a line with a heredoc sends the body to.
fn written_file<'t>(before: &'t str, rest: &'t str) -> Option<&'t str> {
    static TARGET: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(r#"(?:>>?|\btee(?:[ \t]+-a)?[ \t])[ \t]*["']?([^\s;&|<>"']+)"#)
    });
    let after = TARGET.captures_iter(rest);
    let targets = after.chain(TARGET.captures_iter(before));
    let mut targets = targets.filter_map(|target| Some(target.get(1)?.as_str()));
    targets.find(|file| !file.starts_with("/dev/"))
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
