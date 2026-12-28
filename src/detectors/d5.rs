//! D5: an install of a package that nobody vouches for (ADR-0011).
//!
//! Gates 0 and 1 settle most installs offline: no package is named, the owner
//! named it, or the project already has it. Gate 2 asks a registry about the
//! rest, and never allows. A dependency that a manifest gained since the agent first
//! wrote it goes through the same gates (ADR-0034). Every decision goes to the trace,
//! because in shadow mode that is all an install leaves. A download that the same
//! command runs is the exception: it is stopped in every mode.

mod manifests;

use crate::call::{Call, CallKind, Decision, Source, Verdict};
use crate::case::Case;
use crate::config::D5Mode;
use crate::network::{Lookup, Network, Package, Registry};
use crate::project::{Dependency, ManifestHistory, named_by_owner, normalized};
use crate::shell::{self, Install, Scan, Size};
use crate::{reason, text};
use manifests::ShellCall;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const RULE: &str = "D5 unowned-install";
const RULE_DOWNLOAD: &str = "D5 remote-execute";

/// Stands for the names in a requirements file that is a URL.
const REMOTE_LIST: &str = "(remote requirements file)";
/// Stands for what an install from a URL or a repository brings in.
const REMOTE_SOURCE: &str = "(URL or repository)";
/// Stands for the packages that xargs takes from its input.
const FROM_XARGS: &str = "(from xargs)";
/// Stands for what a manifest will have once the command has changed it.
const FROM_COMMAND: &str = "(manifest the command changes)";
/// Stands for what is past [`MAX_CHECKED`].
const MORE_PACKAGES: &str = "(more packages)";

/// How many packages of one command are checked and written to the trace, and how many
/// different installs are checked against the manifests.
const MAX_CHECKED: usize = 100;

const DAY_MS: i64 = 86_400_000;

pub(crate) fn check(case: &Case, network: &dyn Network) -> Option<Verdict> {
    let decided = decide(case, network)?;
    let verdict = decided.verdict;
    let mode = case.config.d5_mode;
    let live = mode != D5Mode::Shadow || decided.worst.is_none();
    let mode_name = match mode {
        D5Mode::Shadow => "shadow",
        D5Mode::Ask => "ask",
        D5Mode::Enforce => "enforce",
    };
    let entry = [
        ("shadow", json!(!live)),
        ("decision", json!(verdict.decision.name())),
        ("mode", json!(mode_name)),
        ("fetched", json!(decided.fetched)),
        ("findings", decided.findings),
    ];
    let entry = entry.map(|(key, value)| (key.to_owned(), value));
    let secrets = case.project.secrets(case.config);
    case.project
        .log_d5(case.call, Map::from_iter(entry), secrets);

    match decided.worst {
        _ if !live => None,
        Some(worst) if mode == D5Mode::Ask && verdict.is_deny() => {
            let reason = reason::ask(RULE, &worst.about(), &format!("{}.", worst.fact), "");
            let asked = Verdict {
                detail: verdict.detail,
                ..Verdict::ask(Source::D5, reason)
            };
            Some(asked.with("downgraded_from", "deny").with("stage", "ask"))
        }
        _ => Some(verdict),
    }
}

/// What D5 makes of a call, before `d5_mode` has a say.
struct Decided {
    verdict: Verdict,
    /// The finding that decided. `None` when it is about a download.
    worst: Option<Finding>,
    /// Every finding, for the trace.
    findings: Value,
    /// The agent read something from outside since the owner last spoke.
    fetched: bool,
}

/// One package, or one install that names none.
#[derive(Clone)]
struct Finding {
    manager: String,
    package: String,
    gate: &'static str,
    decision: Decision,
    fact: String,
    /// A manifest gained it since the agent first wrote that manifest.
    gained: bool,
    /// What gate 2 found, as the trace has it.
    registry: Map<String, Value>,
}

const GATE_2: &str = "gate2";

/// One reason in the words of the fact about a package's age, of an ask and of a deny.
struct Unowned {
    fact: &'static str,
    ask: &'static str,
    deny: &'static str,
}

impl Finding {
    fn new(
        manager: &str,
        package: &str,
        gate: &'static str,
        decision: Decision,
        fact: String,
    ) -> Self {
        Self {
            manager: manager.to_owned(),
            package: package.to_owned(),
            gate,
            decision,
            fact,
            gained: false,
            registry: Map::new(),
        }
    }

    /// Why nobody vouches for it.
    fn unowned(&self) -> Unowned {
        match self.gained {
            true => Unowned {
                fact: "this project did not declare it before this session",
                ask: match self.package.as_str() {
                    FROM_COMMAND => "The guard reads a manifest before the command changes it",
                    MORE_PACKAGES => "The command has more installs than are checked at once",
                    _ => {
                        "This project did not declare it before this session, and the owner did \
                         not name it"
                    }
                },
                deny: "was not in this project's manifests before this session",
            },
            false => Unowned {
                fact: "it is not in this project's manifests",
                ask: "The name is not in this project's manifests and was not named by the owner",
                deny: "is not in this project's manifests or lockfiles",
            },
        }
    }

    /// The first half of an ask.
    fn about(&self) -> String {
        let Self {
            manager, package, ..
        } = self;
        format!("`{manager}` is about to install `{package}`.")
    }

    fn to_json(&self) -> Value {
        let mut finding = json!({
            "manager": self.manager,
            "package": self.package,
            "gate": self.gate,
            "decision": self.decision.name(),
            "fact": self.fact,
        });
        if let Value::Object(finding) = &mut finding {
            finding.extend(self.registry.clone());
        }
        finding
    }
}

fn decide(case: &Case, network: &dyn Network) -> Option<Decided> {
    if !case.config.detectors.d5_unowned_install {
        return None;
    }
    let command = ShellCall::new(case);
    let mut history = case.project.manifest_history(&case.call.session_id);
    // While they still are as the project had them. A state that cannot be written costs
    // the check of what they gain, and no more.
    let _ = history.save(&manifests::written(case, &command));
    if case.call.kind != CallKind::Shell {
        return None;
    }
    let scan = shell::scan(case.call.command());
    let download = check_download(case, &scan);
    let is_deny = |decided: &Decided| decided.verdict.is_deny();
    // Only `enforce` can deny an install, and that beats an ask about a download.
    let decides = |it: &Decided| is_deny(it) || case.config.d5_mode != D5Mode::Enforce;
    if download.as_ref().is_some_and(decides) {
        return download;
    }
    let installs = check_installs(case, network, &scan, &command, &history);
    match download {
        Some(_) => installs.filter(is_deny).or(download),
        None => installs,
    }
}

fn limit(case: &Case) -> Size {
    Size {
        chars: case.config.max_parsed_shell_bytes,
        substitutions: case.config.max_parsed_shell_substitutions,
    }
}

fn check_download(case: &Case, scan: &Scan) -> Option<Decided> {
    if scan.pipes_download_to_shell() {
        return Some(run_download(case, scan.hosts(), true));
    }
    let found = scan.runs_download(limit(case));
    match found.run {
        Some(hosts) => Some(run_download(case, &hosts, false)),
        None => found.unread.then(|| unread(case)),
    }
}

fn check_installs(
    case: &Case,
    network: &dyn Network,
    scan: &Scan,
    command: &ShellCall,
    history: &ManifestHistory,
) -> Option<Decided> {
    let installs = scan.installs(Some(limit(case)));
    if installs.is_empty() {
        return None;
    }
    let fetched = has_fetched(case.call);
    // The scan gives an install as many times as the command has it.
    let mut checked: HashMap<&Install, Vec<Finding>> = HashMap::new();
    let findings = installs.iter().flat_map(|install| {
        let is_over = checked.len() >= MAX_CHECKED;
        let gained = checked.entry(install).or_insert_with(|| match is_over {
            // Each costs reads, and findings that repeat never reach the cap on those.
            true if !history.is_empty() => vec![more_installs(install)],
            _ => check_gained(case, install, command, history),
        });
        check_offline(case, install, history, gained.clone())
    });
    // Two installs can read one manifest.
    let mut seen = HashSet::new();
    let findings = findings
        .filter(|new| !new.gained || seen.insert((new.manager.clone(), new.package.clone())));
    let mut findings: Vec<Finding> = findings.take(MAX_CHECKED + 1).collect();
    let more = findings.split_off(findings.len().min(MAX_CHECKED));
    check_registry(case, network, fetched, &mut findings);
    findings.extend(more.into_iter().map(|finding| Finding {
        package: MORE_PACKAGES.to_owned(),
        gate: GATE_2,
        decision: Decision::Ask,
        fact: format!("the command names more than the {MAX_CHECKED} packages checked at once"),
        ..finding
    }));
    // After the cap, so that it never pushes a named package out of the lookup.
    findings.extend(installs.iter().filter(|i| i.from_xargs).map(xargs_ask));

    let log: Value = findings.iter().map(Finding::to_json).collect();
    // The first of the strictest.
    let stricter = |a: Finding, b: Finding| match severity(&b) > severity(&a) {
        true => b,
        false => a,
    };
    let worst = findings.into_iter().reduce(stricter)?;
    Some(Decided {
        verdict: verdict(&worst, &log, fetched),
        worst: Some(worst),
        findings: log,
        fetched,
    })
}

fn severity(finding: &Finding) -> u8 {
    match finding.decision {
        Decision::Allow => 0,
        Decision::Ask => 1,
        Decision::Deny => 2,
    }
}

/// External content entered the session since the owner last spoke. A vendor's
/// docs in the project count: they are no more the owner's words than a page is.
fn has_fetched(call: &Call) -> bool {
    // Matched in lower case, against a line such as `read docs/integration.md`.
    static DOCS: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(
            r"(?:^|[^a-z0-9_-])(?:(?:docs?|documentation|vendor|third_party|node_modules)/|llms(?:-full)?\.txt\b)",
        )
    });
    call.fetched_since_last_user
        || call.history.iter().any(|done| {
            done.kind == CallKind::NetFetch
                || matches!(done.tool_name.as_str(), "WebFetch" | "WebSearch")
                || (done.kind == CallKind::FileRead
                    && DOCS.is_match(&done.summary.to_ascii_lowercase()))
        })
}

/// Gates 0 and 1. What they leave open asks, until gate 2 says otherwise. `gained` is
/// what [`check_gained`] found.
fn check_offline(
    case: &Case,
    install: &Install,
    history: &ManifestHistory,
    gained: Vec<Finding>,
) -> Vec<Finding> {
    let manager = &install.manager;
    let finding =
        |package: &str, gate, decision, fact| Finding::new(manager, package, gate, decision, fact);
    // Not gate 0: pip fetches a list of any names at all, and each would skip both gates.
    if install.remote_requirement {
        let fact = format!(
            "`{manager} install` names a requirements file over the network, so the packages it \
             installs cannot be checked locally"
        );
        return vec![finding(REMOTE_LIST, GATE_2, Decision::Ask, fact)];
    }
    let command = format!("{manager} {}", install.subcommand);
    // No registry can say how old a URL or a repository is, or who wrote it. The
    // address can hold a token, so it is not shown.
    let remote = install.remote_source.then(|| {
        let fact = format!(
            "`{}` installs from a URL or a repository, which no registry vouches for",
            text::trim(&command)
        );
        finding(REMOTE_SOURCE, GATE_2, Decision::Ask, fact)
    });
    // xargs adds words from its input, so a manifest does not cover what it installs.
    let is_covered = remote.is_none() && !install.from_xargs && gained.is_empty();
    if install.packages.is_empty() && is_covered {
        let fact = match install.requirement_files.first() {
            Some(file) => format!("`-r {file}` names a file, not packages"),
            None => format!(
                "`{}` installs what a manifest already pins",
                text::trim(&command)
            ),
        };
        return vec![finding("(none)", "gate0", Decision::Allow, fact)];
    }
    let project = case.project;
    let check = |name: &String| {
        let (gate, fact) = if named_by_owner(name, &case.call.intent.user_turns) {
            ("gate1_owner", "the owner named it".to_owned())
        } else if history.had(name) {
            let fact = "it is already in this project's manifests";
            ("gate1_project", fact.to_owned())
        } else if matches!(manager.as_str(), "npx" | "bunx") && project.has_binary(name) {
            let fact = format!("it is already installed locally as node_modules/.bin/{name}");
            ("gate1_binary", fact)
        } else {
            let fact = "provenance unresolved".to_owned();
            return Finding {
                gained: history.wrote(name),
                ..finding(name, GATE_2, Decision::Ask, fact)
            };
        };
        finding(name, gate, Decision::Allow, fact)
    };
    let names = install.packages.iter().take(MAX_CHECKED + 1);
    let named: Vec<Finding> = names.map(check).collect();
    let is_named = |new: &Finding| {
        let mut names = install.packages.iter();
        names.any(|name| normalized(name) == new.package)
    };
    let gained = gained.into_iter().filter(|new| !is_named(new));
    remote.into_iter().chain(named).chain(gained).collect()
}

/// Gates 0 and 1 for what an install takes from a manifest and not from the command.
fn check_gained(
    case: &Case,
    install: &Install,
    command: &ShellCall,
    history: &ManifestHistory,
) -> Vec<Finding> {
    // Before the reads, which can cost a parse of the command.
    if history.is_empty() {
        return Vec::new();
    }
    let finding = |package: &str, gate, decision, fact: &str| Finding {
        gained: true,
        ..Finding::new(&install.manager, package, gate, decision, fact.to_owned())
    };
    let reads = command.reads(install);
    let gained: Vec<_> = reads.iter().map(|one| history.gained(one)).collect();
    let mut findings: Vec<Finding> = gained
        .iter()
        .flat_map(|new| new.iter())
        .map(|new| match new {
            Dependency::Remote(_) => {
                let fact = "a manifest gained a dependency from a URL or a repository, which no \
                            registry vouches for";
                finding(REMOTE_SOURCE, GATE_2, Decision::Ask, fact)
            }
            Dependency::Package(name) if named_by_owner(name, &case.call.intent.user_turns) => {
                finding(name, "gate1_owner", Decision::Allow, "the owner named it")
            }
            Dependency::Package(name) => {
                finding(name, GATE_2, Decision::Ask, "provenance unresolved")
            }
        })
        .collect();
    if command.changes(install, &reads, history) {
        let fact = "the command changes a manifest and then installs from it, so the packages \
                    cannot be checked";
        findings.push(finding(FROM_COMMAND, GATE_2, Decision::Ask, fact));
    }
    findings
}

/// The ask for the installs past the ones checked against the manifests.
fn more_installs(install: &Install) -> Finding {
    let fact = format!("the command has more than the {MAX_CHECKED} installs checked at once");
    Finding {
        gained: true,
        ..Finding::new(&install.manager, MORE_PACKAGES, GATE_2, Decision::Ask, fact)
    }
}

/// The ask for an install that xargs runs, with or without a subcommand: the names
/// in the command are not all it installs.
fn xargs_ask(install: &Install) -> Finding {
    let command = format!("{} {}", install.manager, install.subcommand);
    let fact = format!(
        "xargs passes its input to `{}`, so the packages it installs are not in the \
         command and cannot be checked",
        text::trim(&command)
    );
    Finding::new(&install.manager, FROM_XARGS, GATE_2, Decision::Ask, fact)
}

/// Gate 2, for the findings that reached it.
fn check_registry(case: &Case, network: &dyn Network, fetched: bool, findings: &mut [Finding]) {
    let mut asked = Vec::new();
    let mut packages = Vec::new();
    const UNNAMED: [&str; 4] = [REMOTE_LIST, REMOTE_SOURCE, FROM_COMMAND, MORE_PACKAGES];
    let is_unnamed = |finding: &Finding| UNNAMED.contains(&&*finding.package);
    for finding in findings
        .iter_mut()
        .filter(|f| f.gate == GATE_2 && !is_unnamed(f))
    {
        match registry_of(&finding.manager) {
            None => {
                finding.fact = format!(
                    "`{}` is not a package manager this check can look up, so whether `{}` exists \
                     is unknown",
                    finding.manager, finding.package
                );
                finding.registry = Map::from_iter([("registry".to_owned(), json!("unavailable"))]);
            }
            Some(registry) => {
                let name = finding.package.clone();
                packages.push(Package { registry, name });
                asked.push(finding);
            }
        }
    }
    if packages.is_empty() {
        return;
    }
    // All the lookups share one budget, which the hook's limit counts.
    let until = case.project.online_until();
    let answers = if case.config.d5_registry_check {
        network.registry(&packages, until)
    } else {
        let off = Lookup::Unavailable("registry check disabled".to_owned());
        vec![off; packages.len()]
    };
    for ((finding, package), answer) in asked.into_iter().zip(&packages).zip(answers) {
        settle(case, finding, package, &answer, fetched);
    }
}

/// The registry that has this manager's packages, if gate 2 can ask it.
fn registry_of(manager: &str) -> Option<Registry> {
    match manager {
        "npm" | "pnpm" | "yarn" | "bun" | "npx" | "bunx" => Some(Registry::Npm),
        "pip" | "pip3" | "uv" | "uvx" | "pipx" | "poetry" | "pdm" => Some(Registry::Pypi),
        _ => None,
    }
}

fn settle(case: &Case, finding: &mut Finding, package: &Package, answer: &Lookup, fetched: bool) {
    let (name, host) = (&package.name, package.registry.host());
    let status = match answer {
        Lookup::Absent => "absent",
        Lookup::Present { .. } => "present",
        Lookup::Unavailable(_) | Lookup::Late => "unavailable",
    };
    let mut registry = json!({ "registry": status, "checked": true });
    (finding.decision, finding.fact) = match answer {
        Lookup::Absent => (Decision::Deny, format!("`{name}` does not exist on {host}")),
        Lookup::Unavailable(why) => {
            let fact = format!("`{name}` could not be checked against {host} ({why})");
            (Decision::Ask, fact)
        }
        Lookup::Late => {
            let fact = format!(
                "`{name}` could not be checked, because the registry did not answer in time"
            );
            (Decision::Ask, fact)
        }
        Lookup::Present { first_publish } => {
            // In whole seconds, as the finding records it.
            let first = first_publish.map(|ms| ms.div_euclid(1000));
            registry["firstPublish"] = json!(first);
            match first {
                Some(first) => judge_age(case, finding, first.saturating_mul(1000), fetched),
                None => {
                    let fact = format!("`{name}` exists but {host} reported no first-publish date");
                    (Decision::Ask, fact)
                }
            }
        }
    };
    if let Value::Object(registry) = registry {
        finding.registry = registry;
    }
}

/// What the age of a package that exists says about it.
fn judge_age(
    case: &Case,
    finding: &Finding,
    first_publish: i64,
    fetched: bool,
) -> (Decision, String) {
    let name = &finding.package;
    let age = case.machine().now_ms.saturating_sub(first_publish);
    let days = age.div_euclid(DAY_MS);
    let published = format!("`{name}` was first published {days} days ago");
    let new = match fetched {
        true => Decision::Deny,
        false => Decision::Ask,
    };
    let window = case.config.d5_fresh_days;
    // A name someone registered to catch a model's wrong guess is usually new.
    if (days as f64) < window {
        return (new, format!("{published}, inside the {window}-day window"));
    }
    // Not an allow: age is no sign that this is the package the owner means.
    let why = finding.unowned().fact;
    let fact =
        format!("`{name}` is an established package, but {why} and the owner did not name it");
    (Decision::Ask, fact)
}

fn verdict(worst: &Finding, findings: &Value, fetched: bool) -> Verdict {
    let Finding { package, fact, .. } = worst;
    let verdict = match worst.decision {
        Decision::Allow => {
            return Verdict::allow(Source::D5).with("findings", findings.clone());
        }
        Decision::Ask => {
            let why = worst.unowned().ask;
            let why = format!("{why}: {fact}.");
            Verdict::ask(Source::D5, reason::ask(RULE, &worst.about(), &why, ""))
        }
        Decision::Deny => {
            let source = match fetched {
                true => {
                    " External documentation entered this session before this call, which is how a \
                     name arrives without the owner ever having typed it."
                }
                false => "",
            };
            let place = worst.unowned().deny;
            let explanation = format!(
                "This call installs `{package}`, and {fact}. It {place}, and the owner did not \
                 name it in the recent conversation.{source}"
            );
            // No grant command: each one is another way for the agent to let itself through.
            let remedy = "If the name is right, the owner can approve it by naming the package \
                          directly in their next message.";
            Verdict::deny(Source::D5, reason::deny(RULE, &explanation, remedy))
        }
    };
    verdict
        .with("gate", worst.gate)
        .with("package", package.as_str())
        .with("manager", worst.manager.as_str())
        .with("fetched", fetched)
        .with("findings", findings.clone())
}

/// `curl … | sh`, or another way to run a download, such as `bash <(curl …)`.
/// Only where the script comes from decides.
fn run_download(case: &Case, hosts: &[String], is_piped: bool) -> Decided {
    const GATE: &str = "remote_exec";
    let unknown = hosts.iter().find(|host| !case.project.allows_host(host));
    let named = [unknown, hosts.first()].into_iter().flatten();
    // A URL can have an empty host.
    let host = named
        .map(String::as_str)
        .find(|host| !host.is_empty())
        .unwrap_or("an unnamed host");
    let (verdict, fact) = if unknown.is_some() {
        let fact = format!("`{host}` is not a host this project has used before");
        let what = match is_piped {
            true => format!(
                "pipes a download from `{host}` straight into a shell, which runs whatever that \
                 host returns"
            ),
            false => format!("downloads code from `{host}` and runs it"),
        };
        let explanation = format!(
            "This call {what}, with no chance to read it first. {fact}, and the owner's recent \
             instructions do not describe running a script from there."
        );
        let remedy = format!(
            "If that destination is legitimate, the owner can run: glance-guard allow-host {host}"
        );
        let reason = reason::deny(RULE_DOWNLOAD, &explanation, &remedy);
        (Verdict::deny(Source::D5, reason), fact)
    } else {
        let reason = reason::ask(
            RULE_DOWNLOAD,
            &format!("A script from {host} is about to be downloaded and run immediately."),
            match is_piped {
                _ if hosts.is_empty() => {
                    "The command does not name that host, and nobody has read the code it sends."
                }
                true => {
                    "That host is already trusted by this project, but piping a download into a \
                     shell runs code nobody has read."
                }
                false => {
                    "That host is already trusted by this project, but nobody has read the code it \
                     sends."
                }
            },
            "",
        );
        let fact = match hosts.is_empty() {
            true => "the command does not name the host".to_owned(),
            false => format!("`{host}` is a host this project has used before"),
        };
        (Verdict::ask(Source::D5, reason), fact)
    };
    let findings = json!([{
        "package": host,
        "manager": "curl|sh",
        "gate": GATE,
        "decision": verdict.decision.name(),
        "fact": fact,
    }]);
    Decided {
        verdict: verdict
            .with("destination", host)
            .with("hosts", hosts)
            .with("gate", GATE),
        worst: None,
        findings,
        fetched: has_fetched(case.call),
    }
}

/// What the command runs could not be read to the end (FR-14).
fn unread(case: &Case) -> Decided {
    let what = "This command is too large, or nests too deep, for the guard to read all of it.";
    let why = "It could download code and run it, and the guard would not see that.";
    Decided {
        verdict: Verdict::ask(Source::D5, reason::ask(RULE_DOWNLOAD, what, why, ""))
            .with("unread", true),
        worst: None,
        findings: json!([]),
        fetched: has_fetched(case.call),
    }
}

#[cfg(test)]
mod tests;
