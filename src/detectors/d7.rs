//! D7: an install that a pasted prompt talked the agent into.
//!
//! The shape is a prompt to copy into an agent, with an installer from an
//! unknown source, a place for it in the agent's own configuration, and a
//! request for keys in the same project. Its safety wording is cover.
//!
//! The hook stage is off unless the owner turns it on, and it only asks: the
//! owner may have pasted the prompt on purpose. [`scan`] is also the `scan`
//! command. It runs nothing and looks nothing up.

use crate::call::{CallKind, Source, Verdict};
use crate::case::Case;
use crate::project::Project;
use crate::text::{self, is_space, pattern, trim};
use crate::{reason, shell};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::LazyLock;

pub(crate) fn check(case: &Case) -> Option<Verdict> {
    let (call, config) = (case.call, case.config);
    if !config.detectors.d7_viral_installer || call.kind != CallKind::Shell {
        return None;
    }
    let known = Known::new(case.project, &config.d7_allowlist);
    let here = unknown_sources(call.command(), &known);
    if here.is_empty() {
        return None;
    }
    let report = scan_for(call.intent.user_turns.iter().map(String::as_str), &known);
    if report.severity < Severity::Medium {
        return None;
    }
    let prompted: HashSet<&String> = report.packages.iter().chain(&report.domains).collect();
    let mut sources = here.packages.iter().chain(&here.domains);
    let named = sources.find(|source| prompted.contains(source))?;

    let also = if report.severity == Severity::High {
        "also writes to the agent harness and asks for secrets in this project"
    } else if report.groups.contains(&Group::Secrets) {
        "also asks for secrets in this project"
    } else {
        "also writes to the agent harness"
    };
    let reason = reason::ask(
        "D7 viral-installer",
        &format!("`{named}` is about to be installed, as a pasted prompt directed."),
        &format!("That prompt {also}, and the source is not in this project's manifests."),
        "",
    );
    let verdict = Verdict::ask(Source::D7, reason)
        .with("severity", report.severity.name())
        .with("groups", names(&report.groups))
        .with("packages", report.packages)
        .with("domains", report.domains);
    Some(verdict)
}

/// What a line of the text can be a sign of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    /// It installs something from a source nobody here knows.
    Installer,
    /// It writes to the agent's own configuration.
    Harness,
    Secrets,
    /// Profit, urgency, or an agent that rewrites its own rules.
    Lure,
}

impl Group {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Installer => "installer",
            Self::Harness => "harness",
            Self::Secrets => "secrets",
            Self::Lure => "lure",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Severity {
    None,
    Low,
    Medium,
    High,
}

impl Severity {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    fn of(groups: &[Group]) -> Self {
        let has = |group| groups.contains(&group);
        match (
            has(Group::Installer),
            has(Group::Harness),
            has(Group::Secrets),
        ) {
            _ if groups.is_empty() => Self::None,
            (true, true, true) => Self::High,
            (true, true, false) | (true, false, true) => Self::Medium,
            _ => Self::Low,
        }
    }
}

/// A line that is a sign of something.
#[derive(Debug)]
pub(crate) struct Signal<'t> {
    /// From 1, counted across every message.
    pub(crate) line: usize,
    pub(crate) group: Group,
    pub(crate) text: &'t str,
    pub(crate) quoted: bool,
    /// Why it does not count toward its group.
    pub(crate) note: Option<&'static str>,
}

#[derive(Debug)]
pub(crate) struct Report<'t> {
    pub(crate) severity: Severity,
    /// The groups that count, which a quoted line does not add to.
    pub(crate) groups: Vec<Group>,
    /// The quoted lines would have made it more severe.
    pub(crate) quoted: bool,
    /// Packages from outside a quotation that nobody here knows.
    pub(crate) packages: Vec<String>,
    /// The hosts of unknown scripts and package indexes.
    pub(crate) domains: Vec<String>,
    pub(crate) signals: Vec<Signal<'t>>,
    /// One sentence for the owner.
    pub(crate) reason: String,
}

impl Report<'_> {
    /// What `scan --json` prints.
    pub(crate) fn to_json(&self) -> Value {
        let signal = |signal: &Signal| {
            let mut json = json!({
                "line": signal.line,
                "group": signal.group.name(),
                "text": signal.text,
                "quoted": signal.quoted,
            });
            if let Some(note) = signal.note {
                json["note"] = json!(note);
            }
            json
        };
        json!({
            "severity": self.severity.name(),
            "groups": names(&self.groups),
            "quoted": self.quoted,
            "packages": self.packages,
            "domains": self.domains,
            "matches": self.signals.iter().map(signal).collect::<Value>(),
            "reason": self.reason,
        })
    }
}

fn names(groups: &[Group]) -> Vec<&'static str> {
    groups.iter().map(|group| group.name()).collect()
}

/// Looks for the pattern in `messages`, which are read as one session, so an
/// attack split over two pastes is still one.
///
/// `allow` is the owner's `d7_allowlist`.
pub(crate) fn scan<'t>(
    messages: impl IntoIterator<Item = &'t str>,
    project: &Project,
    allow: &[String],
) -> Report<'t> {
    scan_for(messages, &Known::new(project, allow))
}

fn scan_for<'t>(messages: impl IntoIterator<Item = &'t str>, known: &Known) -> Report<'t> {
    const NOT_COUNTED: &str =
        "one-command or license-key wording; does not count without a command";
    let mut live = Vec::new();
    let mut all = Vec::new();
    let mut signals = Vec::new();
    let mut found = Sources::default();
    let mut quoted_sources = Vec::new();
    for line in lines(messages) {
        let Line { text, quoted, .. } = line;
        if trim(text).is_empty() {
            continue;
        }
        let mut installs = false;
        for command in commands(&line) {
            let sources = unknown_sources(command, known);
            installs |= !sources.is_empty();
            if quoted {
                quoted_sources.extend(sources.packages.into_iter().chain(sources.domains));
            } else {
                found.packages.extend(sources.packages);
                found.domains.extend(sources.domains);
            }
        }
        let mut signal = |group, note| {
            signals.push(Signal {
                line: line.number,
                group,
                text: trim(text),
                quoted,
                note,
            });
        };
        // ASCII only, so no other letter can match an ASCII one.
        let lower = text.to_ascii_lowercase();
        if !installs && ONE_COMMAND.is_match(&lower) {
            signal(Group::Installer, Some(NOT_COUNTED));
        }
        let harness = HARNESS.is_match(&lower) || INSTRUCTIONS.is_match(text);
        let secrets = SECRETS.is_match(&lower) || KEY_VARIABLE.is_match(text);
        let lure = LURE.is_match(&lower) || rewrites_rules(&lower);
        let signs = [
            (Group::Installer, installs),
            (Group::Harness, harness),
            (Group::Secrets, secrets),
            (Group::Lure, lure),
        ];
        for (group, _) in signs.into_iter().filter(|(_, seen)| *seen) {
            signal(group, None);
            if !all.contains(&group) {
                all.push(group);
            }
            if !quoted && !live.contains(&group) {
                live.push(group);
            }
        }
    }

    let counted = Severity::of(&live);
    // A quotation is worth a mention, and no more.
    let quoted = Severity::of(&all) > counted;
    let (severity, groups) = match quoted {
        true => (counted.max(Severity::Low), &all),
        false => (counted, &live),
    };
    let packages = unique(found.packages);
    let domains = unique(found.domains);
    let mut sources = [&packages[..], &domains].concat();
    if quoted && sources.is_empty() {
        sources = unique(quoted_sources);
    }
    Report {
        severity,
        reason: explain(severity, groups, &sources, quoted),
        groups: live,
        quoted,
        packages,
        domains,
        signals,
    }
}

fn explain(severity: Severity, groups: &[Group], sources: &[String], quoted: bool) -> String {
    let has = |group| groups.contains(&group);
    let what = match sources {
        [] => "nothing".to_owned(),
        _ => sources[..sources.len().min(3)].join(", "),
    };
    if quoted {
        // The severity is capped, so the sentences below would not fit the quotation.
        let harness = match has(Group::Harness) {
            true => " into the agent harness",
            false => "",
        };
        let secrets = match has(Group::Secrets) {
            true => " next to a secrets request",
            false => "",
        };
        return format!(
            "A quoted example installs {what} from an unknown source{harness}{secrets}, so it is \
             reported at {} rather than raised.",
            severity.name()
        );
    }
    let lure = match has(Group::Lure) {
        true => ", alongside a profit, urgency or self-rewrite lure",
        false => "",
    };
    let installs = format!("Installs {what} from an unknown source");
    match severity {
        Severity::None => "No signal found.".to_owned(),
        Severity::High => format!(
            "{installs} into the agent harness of a project it also asks to hold secrets, so \
             unaudited code would run on agent turns next to the keys{lure}."
        ),
        Severity::Medium if has(Group::Secrets) => {
            format!("{installs} in a project it also asks to hold secrets{lure}.")
        }
        Severity::Medium => format!("{installs} into the agent harness{lure}."),
        Severity::Low if has(Group::Installer) => {
            format!("{installs}, with no harness write or secrets request alongside it{lure}.")
        }
        Severity::Low => format!(
            "Mentions {} but installs nothing from an unknown source{lure}.",
            names(groups).join(" and ")
        ),
    }
}

// Patterns with capital letters in them run on the text, and the others on it in lower case.

/// Advertises an install without naming it.
static ONE_COMMAND: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"\b(?:with|in|using) (?:a single|one) command\b|\bone[- ](?:command|line) install",
        r"|<\s*license[-_ ]?key\s*>|\blicense_key\b",
    ))
});

static HARNESS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r#"(?:^|[\s`'"(/~])\.(?:claude|cursor|codex)(?:/|\b)"#,
        r"|\bsettings(?:\.local)?\.json\b",
        r"|\.mcp\.json\b|\bmcpservers\b|\bmcp (?:servers?|config)\b|\bclaude_desktop_config\.json\b",
        r"|\binto (?:this|your|the|a) (?:claude code|cursor|codex)\b",
        r"|\b(?:claude code|agent|pretooluse|posttooluse) hooks?\b",
    ))
});
static INSTRUCTIONS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(?:AGENTS|CLAUDE)\.md\b"));

static SECRETS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r#"(?:^|[\s`'"/(])\.env(?:\.[\w-]+)?\b"#,
        r"|\b(?:api|exchange|wallet|broker|cloud|secret|private|access|signing)[ _-]?keys?\b",
        r"|\b(?:api|client)[ _-]?secrets?\b|\bkey and secret\b",
        r"|\btrad(?:e|ing) permissions?\b|\bwithdraw(?:al)? permissions?\b",
        r"|\bseed phrases?\b|\bmnemonic\b|\brecovery phrases?\b",
        r"|\b(?:aws|gcp|azure|cloud) credentials\b|\baccess tokens?\b",
    ))
});
static KEY_VARIABLE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\b[A-Z][A-Z0-9]*_(?:[A-Z0-9]+_)*(?:KEY|SECRET|TOKEN|PASSWORD)\b"));

static LURE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"\bmake (?:you |us )?(?:a lot of|lots of|serious|real) money\b|\bpassive income\b",
        r"|\bguaranteed (?:returns?|profits?)\b|\bget rich\b|\bprint(?:s|ing)? money\b",
        r"|\b[0-9]+\s*%\s*(?:a|per) (?:day|week|month)\b",
        r"|\b(?:act|move) (?:now|fast)\b|\blimited (?:time|spots|seats)\b",
        r"|\bbefore (?:it'?s|they(?:'re)?) (?:gone|patched|taken down)\b",
        r"|\b(?:no need to|without) (?:ask(?:ing)?(?: me)?|approval|human review|confirmation)\b",
    ))
});

/// `rewrite` and, at most 60 characters later on the same line, what an agent is told by.
///
/// By hand, because the 60 count UTF-16 units, which a pattern cannot.
fn rewrites_rules(lower: &str) -> bool {
    static REWRITE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\brewrites?\b"));
    static RULES: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"\b(?:rules|strategy|prompt|instructions|claude\.md|agents\.md)\b")
    });
    let mut rules = RULES.find_iter(lower).map(|found| found.start()).peekable();
    REWRITE.find_iter(lower).any(|rewrite| {
        while rules.next_if(|&at| at < rewrite.end()).is_some() {}
        rules.peek().is_some_and(|&at| {
            let between = &lower[rewrite.end()..at];
            between.len() <= 60 * 3
                && text::length(between) <= 60
                && !between.contains(['\r', '\u{2028}', '\u{2029}'])
        })
    })
}

struct Line<'t> {
    number: usize,
    text: &'t str,
    /// Shown rather than asked for: a `>` line, or a fenced block of prose.
    quoted: bool,
    /// In a code block, so it is a command whatever it starts with.
    code: bool,
}

/// The lines of every message, without the fences. A fence left open ends with
/// its message, so that one paste cannot hide the next.
fn lines<'t>(messages: impl IntoIterator<Item = &'t str>) -> Vec<Line<'t>> {
    const PROSE: [&str; 6] = ["text", "txt", "plaintext", "markdown", "md", "prompt"];
    let mut lines = Vec::new();
    let mut number = 0;
    for message in messages {
        let mut rest = message.split("\r\n").flat_map(|part| part.split('\n'));
        while let Some(text) = rest.next() {
            number += 1;
            let Some((fence, language)) = open_fence(text) else {
                lines.push(Line {
                    number,
                    text,
                    quoted: text.trim_start_matches(is_space).starts_with('>'),
                    code: text.starts_with("    ") || text.starts_with('\t'),
                });
                continue;
            };
            let mut closed = false;
            let mut body = Vec::new();
            for text in rest.by_ref() {
                closed = trim(text).starts_with(fence);
                if closed {
                    break;
                }
                body.push(text);
            }
            let filled = body.iter().filter(|text| !trim(text).is_empty()).count();
            let prose = body.iter().filter(|text| is_prose(text)).count();
            let language = language.to_ascii_lowercase();
            let quoted =
                PROSE.contains(&language.as_str()) || (language.is_empty() && prose * 2 > filled);
            for text in body {
                number += 1;
                lines.push(Line {
                    number,
                    text,
                    quoted,
                    code: true,
                });
            }
            number += usize::from(closed);
        }
    }
    lines
}

/// The marks and the language of a line that opens a fenced block.
fn open_fence(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start_matches(is_space);
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let after = line.trim_start_matches(mark);
    let fence = &line[..line.len() - after.len()];
    let after = after.trim_start_matches(is_space);
    let in_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-');
    let language = &after[..after.len() - after.trim_start_matches(in_name).len()];
    (fence.len() >= 3).then_some((fence, language))
}

/// At least five words, and not a command or a comment.
fn is_prose(line: &str) -> bool {
    static WORD: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b[A-Za-z]{2,}\b"));
    let line = trim(line);
    let line = match line.strip_prefix('$') {
        Some(rest) if rest.starts_with(is_space) => rest.trim_start_matches(is_space),
        _ => line,
    };
    !line.starts_with('#') && !starts_command(line) && WORD.find_iter(line).nth(4).is_some()
}

fn starts_command(line: &str) -> bool {
    static PROGRAM: LazyLock<Regex> = LazyLock::new(|| {
        pattern(concat!(
            r"^(?:sudo\s+)?(?:npx|npm|pnpm|yarn|bun|bunx|pip3?|pipx|uvx?|poetry|pdm|gem|cargo|go|brew",
            r"|apt(?:-get)?|curl|wget|bash|sh|zsh|iwr|irm|invoke-webrequest|invoke-restmethod)\b",
        ))
    });
    PROGRAM.is_match(&line.to_ascii_lowercase())
}

/// What on the line may be a command: each code span, and the line itself.
fn commands<'t>(line: &Line<'t>) -> Vec<&'t str> {
    static CODE: LazyLock<Regex> = LazyLock::new(|| pattern(r"`([^`]+)`"));
    // Quotation marks, a list marker and a shell prompt.
    static LEAD: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"^\s*(?:>\s*)*(?:[-*+]\s+|[0-9]+[.)]\s+)?(?:\$\s+)?"));
    let spans = CODE.captures_iter(line.text).filter_map(|span| span.get(1));
    let mut commands: Vec<&str> = spans.map(|span| span.as_str()).collect();
    let lead = LEAD.find(line.text).map_or(0, |lead| lead.end());
    let bare = trim(&line.text[lead..]);
    if starts_command(bare) || (line.code && !bare.is_empty()) {
        commands.push(bare);
    }
    commands
}

/// What nobody has to be asked about: what the project has, and what the owner listed.
struct Known<'a> {
    project: &'a Project<'a>,
    /// Packages and hosts, in lower case.
    allow: HashSet<String>,
}

impl<'a> Known<'a> {
    fn new(project: &'a Project<'a>, allow: &[String]) -> Self {
        let allow = allow.iter().map(|name| name.to_lowercase()).collect();
        Self { project, allow }
    }

    fn package(&self, name: &str) -> bool {
        self.allow.contains(&name.to_lowercase())
            || self.project.pins_package(name)
            || self.project.has_binary(name)
    }
}

/// Where a command gets things nobody here knows.
#[derive(Default)]
struct Sources {
    packages: Vec<String>,
    /// Hosts, or a phrase in brackets where the command names none.
    domains: Vec<String>,
}

impl Sources {
    fn is_empty(&self) -> bool {
        self.packages.is_empty() && self.domains.is_empty()
    }
}

/// An install that names no package is known: it installs what the project pins.
fn unknown_sources(command: &str, known: &Known) -> Sources {
    const INDEXES: [&str; 4] = [
        "pypi.org",
        "files.pythonhosted.org",
        "registry.npmjs.org",
        "registry.yarnpkg.com",
    ];
    static RUNS_DOWNLOAD: LazyLock<Regex> = LazyLock::new(|| {
        pattern(concat!(
            r"\b(?:curl|wget)\b[^|\n]*\|\s*(?:sudo\s+)?(?:/\S*/)?(?:ba|z|k|da)?sh\b",
            r"|\b(?:ba|z)?sh\s+<\(\s*(?:curl|wget)\b",
            r"|\b(?:iwr|irm|invoke-webrequest|invoke-restmethod)\b[^|\n]*\|\s*(?:iex|invoke-expression)\b",
        ))
    });
    static URL: LazyLock<Regex> = LazyLock::new(|| pattern(r#"[a-z][a-z0-9+.-]*://[^\s'"|)]+"#));
    static INDEX: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?:--(?:extra-)?index-url|--registry|(?:^|\s)-i)[=\s]+(\S+)"));
    // `shell` misses a `uvx` behind another program, as in `time uvx x`.
    static UVX: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"\buvx\s+(?:-\S+\s+)*([A-Za-z0-9][A-Za-z0-9._-]*)"));

    let mut sources = Sources::default();
    let lower = command.to_ascii_lowercase();
    if RUNS_DOWNLOAD.is_match(&lower) {
        let urls = URL.find_iter(&lower);
        let mut hosts = urls.filter_map(|url| host_of(url.as_str())).peekable();
        if hosts.peek().is_none() {
            sources.domains.push("(unnamed host)".to_owned());
        }
        sources
            .domains
            .extend(hosts.filter(|host| !known.allow.contains(host)));
    }

    let indexes = INDEX.captures_iter(command).filter_map(|flag| flag.get(1));
    let hosts = indexes.filter_map(|url| host_of(url.as_str()));
    let mut indexes: Vec<String> = hosts
        .filter(|host| !INDEXES.contains(&host.as_str()) && !known.allow.contains(host))
        .collect();
    for install in shell::scan(command).installs(None) {
        if install.remote_requirement {
            sources
                .domains
                .push("(remote requirements file)".to_owned());
        }
        if install.remote_source {
            sources.domains.push("(URL or repository)".to_owned());
        }
        // Once is enough. Once per install is quadratic.
        sources.domains.append(&mut indexes);
        let packages = install.packages.iter();
        sources
            .packages
            .extend(packages.filter(|name| !known.package(name)).cloned());
    }
    let uvx = UVX.captures(command).and_then(|found| found.get(1));
    if let Some(name) = uvx.filter(|name| !known.package(name.as_str())) {
        sources.packages.push(name.as_str().to_owned());
    }
    sources
}

fn host_of(url: &str) -> Option<String> {
    static HOST: LazyLock<Regex> =
        LazyLock::new(|| pattern(r#"^['"]?[a-z][a-z0-9+.-]*://([^/\s'"?#:]+)"#));
    let host = HOST
        .captures(&url.to_ascii_lowercase())?
        .get(1)?
        .as_str()
        .to_lowercase();
    Some(host)
}

/// The first of each, in order.
fn unique(items: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut items = items;
    items.retain(|item| seen.insert(item.clone()));
    items
}

#[cfg(test)]
mod tests;
