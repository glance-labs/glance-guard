//! The command line: what the owner types, and the one place that prints.
//!
//! The commands that grant an exemption or switch the guard are the owner's
//! alone, so they refuse to run inside an agent session (ADR-0003). D2 stops an
//! agent that starts one as well, because the caller can unset what is read here.
//! The grant commands, `pause` and `disable` also refuse when stdin is not a
//! terminal, which an agent's tool call cannot supply (ADR-0029).

mod card;

use crate::config::Config;
use crate::detectors::d2::{OWNER_ONLY_COMMANDS, SWITCHES_OFF};
use crate::detectors::d7;
use crate::harness::{self, CursorStatus, EnvValue, HARNESSES, Harness, Unreadable};
use crate::hook;
use crate::install::{self, Binary};
use crate::machine::{self, Machine, StateDirFrom};
use crate::project::{PACKAGE_SOURCES, PAUSES, Project, Switch, package_id};
use crate::{surface, text};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::io::{IsTerminal, Read as _, Write as _};
use std::process::ExitCode;

// Not 2: a harness reads a hook's exit 2 as a block.
const FAILED: u8 = 1;
/// A block, to the harness. Returned when an owner's command runs in an agent
/// session or without a terminal, and for a hook command the hook cannot run.
const REFUSED: u8 = 2;
/// The LSB code for "program is not running" (ADR-0007).
const NOT_RUNNING: u8 = 3;
/// The width `guard status` pads each label to.
const LABEL_WIDTH: usize = 19;

const GRANTS_EXEMPTION: &str = "This command grants an exemption from the guard.";
const REVOKES: &str = "This command changes the exemptions the owner granted.";
const SWITCHES: &str = "This command changes whether the guard runs.";

struct Command {
    /// `guard <name>`. A command that does not need `guard` runs with it too.
    name: &'static str,
    needs_guard: bool,
    /// What its argument is, when it takes one. With `...` in it, one or more.
    takes: Option<&'static str>,
    options: &'static [Opt],
    about: &'static str,
    /// Why only the owner may run it, shown when it refuses in an agent session. Every
    /// command that grants an exemption or changes whether the guard runs sets this.
    agent_refusal: Option<&'static str>,
    run: fn(&Typed) -> Answer,
}

struct Opt {
    name: &'static str,
    short: Option<&'static str>,
    value: Option<&'static str>,
    about: &'static str,
}

impl Opt {
    const fn flag(name: &'static str, about: &'static str) -> Self {
        Self {
            name,
            short: None,
            value: None,
            about,
        }
    }
}

const MANAGED: &str = "--managed";
const HARNESS: &str = "--harness";
const HARNESS_OPT: Opt = Opt {
    name: HARNESS,
    short: None,
    value: Some("<name>"),
    about: "Only claude-code or cursor; repeat it, or list them with commas",
};

const COMMANDS: &[Command] = &[
    Command {
        name: "install",
        needs_guard: true,
        takes: None,
        options: &[
            HARNESS_OPT,
            Opt::flag(
                MANAGED,
                "Register it for every user of this machine, in each harness's managed settings",
            ),
        ],
        about: "Register the hook in each harness on this machine",
        agent_refusal: Some("This command changes which guard code runs on every tool call."),
        run: install,
    },
    Command {
        name: "uninstall",
        needs_guard: true,
        takes: None,
        options: &[
            HARNESS_OPT,
            Opt::flag(MANAGED, "Remove the hook from the managed settings"),
        ],
        about: "Remove the guard's hook, and leave other hooks alone",
        agent_refusal: Some("This command switches the guard off."),
        run: uninstall,
    },
    Command {
        name: "status",
        needs_guard: true,
        takes: None,
        options: &[],
        about: "Show whether the hook is installed, and whether each harness will run it here",
        agent_refusal: None,
        run: status,
    },
    Command {
        name: "show",
        needs_guard: true,
        takes: None,
        options: &[Opt::flag("--json", "Print them as JSON")],
        about: "Show the exemptions granted for this project",
        agent_refusal: None,
        run: show,
    },
    Command {
        name: "log",
        needs_guard: false,
        takes: None,
        options: &[
            Opt {
                name: "--limit",
                short: Some("-n"),
                value: Some("<n>"),
                about: "How many to show (default: 20)",
            },
            Opt::flag("--json", "Print each as a line of JSON"),
            Opt::flag("--compact", "Print each as one line of text"),
            Opt::flag(
                "--trace",
                "Read the trace, which has every call made while trace was on",
            ),
        ],
        about: "Show recent blocks, asks and judged calls for this project",
        agent_refusal: None,
        run: log,
    },
    Command {
        name: "pause",
        needs_guard: false,
        takes: Some("<20m|1h|4h|8h>"),
        options: &[],
        about: "Switch the guard off for a while; it comes back on by itself",
        agent_refusal: Some(SWITCHES),
        run: pause,
    },
    Command {
        name: "resume",
        needs_guard: false,
        takes: None,
        options: &[],
        about: "Switch the guard back on now, after pause or disable",
        agent_refusal: Some(SWITCHES),
        run: switch_on,
    },
    Command {
        name: "disable",
        needs_guard: false,
        takes: None,
        options: &[],
        about: "Switch the guard off until you run enable",
        agent_refusal: Some(SWITCHES),
        run: disable,
    },
    Command {
        name: "enable",
        needs_guard: false,
        takes: None,
        options: &[],
        about: "Switch the guard back on, after disable or pause",
        agent_refusal: Some(SWITCHES),
        run: switch_on,
    },
    Command {
        name: "allow-write",
        needs_guard: false,
        takes: Some("<path>"),
        options: &[],
        about: "Exempt a path from the self-write rule (D2)",
        agent_refusal: Some(GRANTS_EXEMPTION),
        run: allow_write,
    },
    Command {
        name: "allow-host",
        needs_guard: false,
        takes: Some("<host>"),
        options: &[],
        about: "Add a host to this project's egress allowlist (D3, D4)",
        agent_refusal: Some(GRANTS_EXEMPTION),
        run: allow_host,
    },
    Command {
        name: "allow-package",
        needs_guard: false,
        takes: Some("<source:name>"),
        options: &[],
        about: "Let the agent install a package, such as npm:lodash or pypi:requests (D5)",
        agent_refusal: Some(GRANTS_EXEMPTION),
        run: allow_package,
    },
    Command {
        name: "approve-tool",
        needs_guard: false,
        takes: Some("<name>"),
        options: &[Opt::flag(
            "--session",
            "Also let the tool through every check in this project",
        )],
        about: "Accept an MCP tool's current definition as its new baseline (D1)",
        agent_refusal: Some(GRANTS_EXEMPTION),
        run: approve_tool,
    },
    // Unlike a grant, it runs without a terminal: it can only make the guard stricter.
    Command {
        name: "revoke",
        needs_guard: false,
        takes: Some("<exemption>"),
        options: &[],
        about: "Stop allowing a host, path, package or tool that `guard show` lists",
        agent_refusal: Some(REVOKES),
        run: revoke,
    },
    Command {
        name: "scan",
        needs_guard: false,
        takes: Some("<files...>"),
        options: &[Opt::flag("--json", "Print the findings as JSON")],
        about: "Check prompts or documents for an installer that spreads by pasting (D7)",
        agent_refusal: None,
        run: scan,
    },
];

/// What the owner typed after a command's name, and where.
struct Typed<'a> {
    machine: &'a Machine,
    color: bool,
    /// As many as the command takes.
    arguments: Vec<String>,
    options: Vec<(&'static str, String)>,
}

impl Typed<'_> {
    /// The argument of a command that takes one.
    fn argument(&self) -> &str {
        self.arguments.first().map_or("", String::as_str)
    }

    fn option(&self, name: &str) -> Option<&str> {
        let found = self.options.iter().rev().find(|(given, _)| *given == name);
        found.map(|(_, value)| value.as_str())
    }

    fn project(&self) -> Project<'_> {
        Project::new(self.machine, &self.machine.process_dir)
    }
}

/// What a command prints, without the last line's end, and exits with.
#[derive(Debug, Default, PartialEq)]
struct Answer {
    out: String,
    err: String,
    status: u8,
}

impl Answer {
    fn done(out: String) -> Self {
        Self {
            out,
            ..Self::default()
        }
    }

    fn failed(err: impl Into<String>) -> Self {
        Self {
            err: err.into(),
            status: FAILED,
            ..Self::default()
        }
    }
}

/// Runs the command in this process's arguments.
pub fn run() -> ExitCode {
    let args = std::env::args_os().skip(1);
    let args: Vec<String> = args.map(|arg| arg.to_string_lossy().into_owned()).collect();
    // The harness's command and not the owner's: it answers on its own terms.
    if let Some(at) = install::hook_position(&args) {
        let mut arguments = args;
        arguments.remove(at);
        return run_hook(arguments);
    }
    // Claude Code before 2.1.139 drops the hook's `args` and pipes the call to the bare command.
    if args.is_empty() && !std::io::stdin().is_terminal() {
        return refuse_hook(
            "glance-guard hook: Claude Code started the guard without its arguments.\n\
             The guard blocks every tool call until Claude Code is 2.1.139 or newer."
                .to_owned(),
        );
    }
    let (state_dir, args) = match take_state_dir(args) {
        Ok(found) => found,
        Err(wrong) => return print(&Answer::failed(wrong)),
    };
    let machine = with_installed_state_dir(Machine::read(state_dir.as_deref()));
    let color = card::wants_color(&machine, std::io::stdout().is_terminal());
    let typed = std::io::stdin().is_terminal();
    print(&execute(&args, &machine, color, typed))
}

/// Runs the hook, or blocks every call when its command has an argument it does not take.
fn run_hook(arguments: Vec<String>) -> ExitCode {
    match hook_state_dir(arguments.clone()) {
        Ok(state_dir) => hook::run(state_dir),
        Err(problem) => {
            let ReinstallHint {
                command, effect, ..
            } = reinstall_hint(&arguments);
            refuse_hook(format!(
                "glance-guard hook: the hook command has {problem}.\n\
                 The guard blocks every tool call until the owner runs\n\
                 `{command}` in their own terminal,\n\
                 which rewrites it and {effect}."
            ))
        }
    }
}

/// Blocks the call and shows the agent `reason`. Not exit 1: the harness would run the
/// call unchecked, and nobody would notice that the guard is off.
fn refuse_hook(reason: String) -> ExitCode {
    // The harness may still be writing the payload, and a closed pipe is another failure.
    let mut payload = Vec::new();
    if !std::io::stdin().is_terminal() {
        let _ = std::io::stdin().read_to_end(&mut payload);
    }
    if let Some(deny) = harness::refusal(&payload, reason.clone()) {
        return print(&Answer::done(deny));
    }
    print(&Answer {
        status: REFUSED,
        ..Answer::failed(reason)
    })
}

/// `machine` in the installed hook's state directory, unless the owner gave one.
/// Else a grant made without `--state-dir` goes where the hook never looks.
fn with_installed_state_dir(machine: Machine) -> Machine {
    if machine.state_dir_from.is_some() {
        return machine;
    }
    match harness::installed_hook(&machine).map(|(_, arguments)| hook_state_dir(arguments)) {
        Some(Ok(Some(dir))) => machine.with_state_dir(&dir, StateDirFrom::Hook),
        _ => machine,
    }
}

/// The state directory in what the hook's command passes besides `hook`, or what
/// in it the hook cannot take.
fn hook_state_dir(arguments: Vec<String>) -> Result<Option<String>, String> {
    let no_path = |_| "--state-dir without a <path>".to_owned();
    let (state_dir, rest) = take_state_dir(arguments).map_err(no_path)?;
    match rest.first() {
        Some(extra) => Err(format!("{extra}, which the hook does not take")),
        None => Ok(state_dir),
    }
}

/// The state directory a hook command names, even one the hook cannot run.
fn named_state_dir(arguments: &[String]) -> Option<String> {
    take_state_dir(arguments.to_vec()).ok()?.0
}

/// The command that rewrites a broken hook command, and what it does to the state.
struct ReinstallHint {
    command: String,
    effect: &'static str,
    /// The folder the broken command names, which `command` keeps.
    state_dir: Option<String>,
}

/// How to fix a broken hook command with these arguments, keeping the folder it names.
fn reinstall_hint(arguments: &[String]) -> ReinstallHint {
    let state_dir = named_state_dir(arguments);
    let (command, effect) = match &state_dir {
        Some(dir) => (
            format!(
                "glance-guard guard install --state-dir {}",
                install::quote(dir)
            ),
            "keeps the state where it is",
        ),
        None => (
            "glance-guard guard install".to_owned(),
            "puts the state back in ~/.glance",
        ),
    };
    ReinstallHint {
        command,
        effect,
        state_dir,
    }
}

/// Takes `--state-dir <path>` out of the arguments, from anywhere before `--`.
fn take_state_dir(args: Vec<String>) -> Result<(Option<String>, Vec<String>), String> {
    let mut state_dir = None;
    let mut rest = Vec::new();
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        let Some((path, taken)) = install::state_dir_flag(&args[at..]) else {
            if arg == "--" {
                rest.extend_from_slice(&args[at..]);
                break;
            }
            rest.push(arg.clone());
            at += 1;
            continue;
        };
        at += taken;
        // Another option in its place is a missing path, not a folder named `--json`.
        let path = path.filter(|path| !path.is_empty() && !path.starts_with('-'));
        let path =
            path.ok_or("--state-dir needs <path>\nRun `glance-guard --help` to see the commands.")?;
        state_dir = Some(path.to_owned());
    }
    Ok((state_dir, rest))
}

/// Prints what a command answered, and gives its exit status.
fn print(answer: &Answer) -> ExitCode {
    // `println!` panics when the reader is gone, as in `log | head`.
    let line = |text: &str| match text {
        "" => String::new(),
        text => format!("{text}\n"),
    };
    let _ = std::io::stdout().write_all(line(&answer.out).as_bytes());
    let _ = std::io::stderr().write_all(line(&answer.err).as_bytes());
    ExitCode::from(answer.status)
}

fn execute(args: &[String], machine: &Machine, color: bool, stdin_is_terminal: bool) -> Answer {
    let own = args.split(|arg| arg == "--").next().unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("-V" | "--version") => return Answer::done(env!("CARGO_PKG_VERSION").to_owned()),
        Some("help") => return Answer::done(usage()),
        // Anywhere, so that asking what a command does never runs it.
        _ if own.iter().any(|arg| arg == "-h" || arg == "--help") => {
            return Answer::done(usage());
        }
        _ => {}
    }
    let guard = args.first().is_some_and(|arg| arg == "guard");
    let Some((name, rest)) = args.get(usize::from(guard)..).and_then(<[_]>::split_first) else {
        return Answer::failed(usage());
    };
    let mut commands = COMMANDS.iter();
    let Some(command) =
        commands.find(|command| command.name == name && (guard || !command.needs_guard))
    else {
        return Answer::failed(format!("Unknown command: {name}\n\n{}", usage()));
    };
    let typed = match parse(command, rest, machine, color) {
        Ok(typed) => typed,
        Err(wrong) => {
            let name = command.full_name();
            return Answer::failed(format!(
                "{name}: {wrong}\nRun `glance-guard --help` to see the commands."
            ));
        }
    };
    let session = in_agent_session(machine);
    if let (Some(why), Some(variable)) = (command.agent_refusal, session) {
        let name = command.full_name();
        return Answer {
            status: REFUSED,
            ..Answer::failed(format!(
                "{name}: refusing to run inside an agent session.\n\n\
                 {why} Run it yourself from\n\
                 your own terminal, outside the agent, so the decision is a person's.\n\n\
                 If you are the owner and this is your own shell, unset {variable} first."
            ))
        };
    }
    // No variable switches this off, because an agent can set variables too.
    if !stdin_is_terminal && OWNER_ONLY_COMMANDS.contains(&command.name) {
        let name = command.full_name();
        let does = match SWITCHES_OFF.contains(&command.name) {
            true => "switches the guard off",
            false => "grants an exemption from the guard's rules",
        };
        return Answer {
            status: REFUSED,
            ..Answer::failed(format!(
                "{name} {does}, so it is only allowed \
                 to run from your own terminal.\n\n\
                 It was refused because its input is not a terminal. That happens when a \
                 script, a pipe or an agent runs it.\n\n\
                 Type the command yourself, in your own terminal."
            ))
        };
    }
    // Grants and the log are kept for each directory, so a deleted one has none.
    if machine.process_dir.is_empty() {
        return Answer::failed("Cannot tell which directory this is. Change to one that exists.");
    }
    (command.run)(&typed)
}

/// The variable that marks this process as an agent's, when one does.
fn in_agent_session(machine: &Machine) -> Option<&'static str> {
    HARNESSES
        .iter()
        .find_map(|harness| harness.in_session(machine))
}

fn parse<'a>(
    command: &Command,
    args: &[String],
    machine: &'a Machine,
    color: bool,
) -> Result<Typed<'a>, String> {
    let mut arguments = Vec::new();
    let mut options = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            arguments.extend(args.by_ref().cloned());
        } else if !arg.starts_with('-') || arg == "-" {
            arguments.push(arg.clone());
        } else {
            let (option, joined) = command
                .option(arg)
                .ok_or_else(|| format!("unknown option {arg}"))?;
            let value = match (option.value, joined) {
                (None, None) => String::new(),
                (None, Some(_)) => return Err(format!("{} takes no value", option.name)),
                (Some(_), Some(joined)) => joined.to_owned(),
                (Some(value), None) => args
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("{} needs {value}", option.name))?,
            };
            options.push((option.name, value));
        }
    }
    let most = match command.takes {
        None => 0,
        Some(takes) if takes.contains("...") => usize::MAX,
        Some(_) => 1,
    };
    if let Some(extra) = arguments.get(most) {
        return Err(format!("unexpected argument {extra}"));
    }
    if let Some(takes) = command.takes.filter(|_| arguments.is_empty()) {
        return Err(format!("missing {takes}"));
    }
    Ok(Typed {
        machine,
        color,
        arguments,
        options,
    })
}

impl Command {
    fn full_name(&self) -> String {
        let guard = if self.needs_guard { "guard " } else { "" };
        format!("glance-guard {guard}{}", self.name)
    }

    /// The option `arg` names, and its value when they are written as one word:
    /// `--limit=5` or `-n5`.
    fn option<'a>(&self, arg: &'a str) -> Option<(&'static Opt, Option<&'a str>)> {
        self.options.iter().find_map(|option| {
            let long = arg.strip_prefix(option.name);
            let short = option.short.and_then(|short| arg.strip_prefix(short));
            match (long, short) {
                (Some(""), _) | (_, Some("")) => Some((option, None)),
                (Some(rest), _) => Some((option, Some(rest.strip_prefix('=')?))),
                (_, Some(rest)) => Some((option, Some(rest))),
                _ => None,
            }
        })
    }
}

fn usage() -> String {
    let mut out = "\
Usage: glance-guard <command> [options]

Checks each tool call an AI coding agent makes before it runs.

Commands:"
        .to_owned();
    for command in COMMANDS {
        let name = command.full_name();
        let name = name.trim_start_matches("glance-guard ");
        let left = format!("{name} {}", command.takes.unwrap_or_default());
        let _ = write!(out, "\n  {left:<23} {}", command.about);
        for option in command.options {
            let short = option.short.map(|short| format!("{short}, "));
            let left = format!(
                "{}{} {}",
                short.unwrap_or_default(),
                option.name,
                option.value.unwrap_or_default()
            );
            let _ = write!(out, "\n    {left:<21} {}", option.about);
        }
    }
    out.push_str(
        "

Options:
  --state-dir <path>      Keep the guard's state in <path>, not in ~/.glance.
                          `guard install` puts it in the hook's command too.
  -h, --help              Print this help
  -V, --version           Print the version

The commands that install, uninstall, pause, resume, disable, enable, allow,
approve or revoke are the owner's. They refuse to run inside an agent session.
The ones that pause, disable, allow or approve also refuse unless you type them
in your own terminal.",
    );
    out
}

fn install(typed: &Typed) -> Answer {
    let managed = typed.option(MANAGED).is_some();
    let named = typed.option(HARNESS).is_some();
    // A managed install runs as root, and the harnesses are in the home of who typed it.
    let before_sudo = managed.then(|| typed.machine.before_sudo());
    let look_on = before_sudo.as_ref().unwrap_or(typed.machine);
    let harnesses = match chosen_harnesses(typed, Some(look_on)) {
        Ok(chosen) => chosen,
        Err(why) => return Answer::failed(why),
    };
    let for_claude_code = harnesses.contains(&Harness::ClaudeCode);
    let mut out = String::new();
    if !named {
        if harnesses.is_empty() {
            let flag = if managed { " --managed" } else { "" };
            return Answer::failed(format!(
                "Found no harness on this machine. Start Claude Code or Cursor once, then run: {}{flag}",
                suggest(typed.machine, "guard install")
            ));
        }
        let titles: Vec<&str> = harnesses.iter().map(|harness| harness.title()).collect();
        let _ = writeln!(out, "Found:     {}", titles.join(", "));
    }
    // A managed install leaves the user's hook as it is.
    let replaced = (!managed)
        .then(|| broken_hook_note(typed.machine, &harnesses))
        .flatten();
    let mut backups = String::new();
    for harness in harnesses {
        let installed = match harness.install(typed.machine, managed) {
            Ok(installed) => installed,
            Err(why) => {
                // A harness written before this one keeps its backup line.
                out.push_str(&backups);
                return Answer {
                    out,
                    ..Answer::failed(why)
                };
            }
        };
        let _ = writeln!(out, "Installed. settings: {}", installed.settings);
        if let Some(backup) = installed.backup {
            let _ = writeln!(backups, "Backup:    {backup}");
        }
    }
    if managed {
        if for_claude_code {
            out.push_str("No project's settings can switch Claude Code's hook off.\n");
        }
        out.push_str(
            "It runs this copy of glance-guard for every user of this machine, so keep\n\
             the file where they can run it and only an administrator can change it.\n",
        );
    }
    out.push_str(&backups);
    if !managed && typed.machine.given_state_dir().is_some() {
        let _ = writeln!(out, "State dir: {}", state_dir(typed.machine));
    }
    out.push_str(&replaced.unwrap_or_default());
    out.push_str(
        "\nThe hook engages on your next agent session.\n\
         To switch it off for a while: glance-guard pause <20m|1h|4h|8h>",
    );
    Answer::done(out)
}

/// The harnesses `guard install` or `guard uninstall` works on: the ones
/// `--harness` names, else every one. With `look_on`, each has to be on that machine.
fn chosen_harnesses(typed: &Typed, look_on: Option<&Machine>) -> Result<Vec<Harness>, String> {
    let named = named_harnesses(typed)?;
    let found = |harness: &Harness| look_on.is_none_or(|machine| harness.found(machine));
    // Writing a harness's settings before its first start could change what it does then.
    let missing = named.iter().flatten().find(|harness| !found(harness));
    if let Some(harness) = missing {
        return Err(format!(
            "{0} is not set up on this machine. Start {0} once first.",
            harness.title()
        ));
    }
    Ok(match named {
        Some(named) => named,
        None => HARNESSES.into_iter().filter(found).collect(),
    })
}

/// The harnesses `--harness` names, in the order given, or `None` without it.
fn named_harnesses(typed: &Typed) -> Result<Option<Vec<Harness>>, String> {
    let given = typed.options.iter().filter(|(name, _)| *name == HARNESS);
    let names = given.flat_map(|(_, value)| value.split(',')).map(str::trim);
    let mut harnesses = Vec::new();
    for name in names {
        let Some(harness) = HARNESSES.into_iter().find(|harness| harness.name() == name) else {
            let known: Vec<&str> = HARNESSES.iter().map(|harness| harness.name()).collect();
            return Err(format!(
                "The guard does not support the harness {name}. It supports: {}.",
                known.join(", ")
            ));
        };
        if !harnesses.contains(&harness) {
            harnesses.push(harness);
        }
    }
    Ok((!harnesses.is_empty()).then_some(harnesses))
}

fn uninstall(typed: &Typed) -> Answer {
    let managed = typed.option(MANAGED).is_some();
    let named = typed.option(HARNESS).is_some();
    // A managed hook outlives the folder that says its harness is here.
    let look_on = (!managed).then_some(typed.machine);
    let harnesses = match chosen_harnesses(typed, look_on) {
        Ok(chosen) => chosen,
        Err(why) => return Answer::failed(why),
    };
    let mut said = Vec::new();
    if harnesses.is_empty() {
        said.push("Not installed: found no harness on this machine.".to_owned());
    }
    let mut removed = Vec::new();
    for &harness in &harnesses {
        said.push(match harness.uninstall(typed.machine, managed) {
            Err(why) => {
                return Answer {
                    out: said.join("\n"),
                    ..Answer::failed(why)
                };
            }
            Ok(done) if done.removed == 0 => format!("Not installed ({})", done.settings),
            Ok(done) => {
                removed.push(harness.title());
                let entries = if done.removed == 1 {
                    "entry"
                } else {
                    "entries"
                };
                format!(
                    "Removed {} hook {entries} from {}",
                    done.removed, done.settings
                )
            }
        });
    }
    if named {
        let kept = HARNESSES.into_iter().filter(|harness| {
            !harnesses.contains(harness) && !harness.installed_hooks(typed.machine).is_empty()
        });
        let kept: Vec<&str> = kept.map(|harness| harness.title()).collect();
        for (line, titles) in [("Uninstalled from", removed), ("Still installed in", kept)] {
            if !titles.is_empty() {
                said.push(format!("{line}: {}", titles.join(", ")));
            }
        }
    }
    // Cursor takes the hooks in `~/.claude/settings.json` alone, not the managed ones
    // or those in a folder that CLAUDE_CONFIG_DIR names. Its own managed hook replaces them.
    let config_dir_moved = typed.machine.var("CLAUDE_CONFIG_DIR").is_some();
    let claude_code_hook_count = Harness::ClaudeCode.installed_hooks(typed.machine).len();
    let claude_code_is_managed = Harness::ClaudeCode
        .managed_hook_file(typed.machine)
        .is_some();
    if !managed
        && harnesses.contains(&Harness::Cursor)
        && Harness::Cursor.managed_hook_file(typed.machine).is_none()
        && !config_dir_moved
        && claude_code_hook_count > usize::from(claude_code_is_managed)
    {
        said.push(format!(
            "Cursor also runs Claude Code's hook, so the guard still checks some calls there.\n\
             To stop that too, run: {} {HARNESS} {}",
            suggest(typed.machine, "guard uninstall"),
            Harness::ClaudeCode.name()
        ));
    }
    let mut out = said.join("\n");
    // Under `sudo` the user's settings may not be the ones read here, so that hint is not checked.
    let other = match managed {
        true => Some("If your user settings have a hook too, it stays.".to_owned()),
        false => {
            let managed_files = HARNESSES.iter();
            let managed_files: Vec<_> = managed_files
                .filter_map(|harness| harness.managed_hook_file(typed.machine))
                .collect();
            let still_installed = format!(
                "A hook is still in the managed settings ({}).",
                managed_files.join(", ")
            );
            (!managed_files.is_empty()).then_some(still_installed)
        }
    };
    if let Some(other) = other {
        let flag = if managed { "" } else { " --managed" };
        let remove = suggest(typed.machine, "guard uninstall");
        let _ = write!(out, "\n{other} To remove it, run: {remove}{flag}");
    }
    Answer::done(out)
}

/// Where a plain `guard install` keeps the state when the hook command it
/// replaces is broken, as that command's folder is not read then.
fn broken_hook_note(machine: &Machine, harnesses: &[Harness]) -> Option<String> {
    if machine.given_state_dir().is_some() {
        return None;
    }
    let mut hooks = harnesses
        .iter()
        .flat_map(|harness| harness.installed_hooks(machine));
    let (_, arguments) = hooks.next()?;
    let problem = hook_state_dir(arguments.clone()).err()?;
    let mut note = format!(
        "State dir: {}, as the old hook command had {problem}.\n",
        machine.glance_home
    );
    let hint = reinstall_hint(&arguments);
    if hint.state_dir.is_some() {
        let _ = writeln!(
            note,
            "To keep the old hook's folder instead, run: {}",
            hint.command
        );
    }
    Some(note)
}

fn status(typed: &Typed) -> Answer {
    let machine = typed.machine;
    let project = typed.project();
    // Claude Code sees the directory with its symlinks resolved, so the files are named so.
    let cwd = project.real_dir().to_owned();
    let status = harness::claude_code_status(machine, &cwd);
    // A machine without Claude Code is judged by the harnesses it has.
    let claude_code = status.hook.is_some() || Harness::ClaudeCode.found(machine);
    let runs = hook_runs(machine, &status.hook, Harness::ClaudeCode);
    let off = &status.hooks_off;
    let switch = project.switch();
    let broken = hook_state_dir(status.hook_arguments.clone()).err();
    // Beside a managed Cursor hook, a plain install would add one that runs as well.
    let cursor_is_managed = Harness::Cursor.managed_hook_file(machine).is_some();
    let only_claude_code_flag = match cursor_is_managed {
        true => format!(" {HARNESS} {}", Harness::ClaudeCode.name()),
        false => String::new(),
    };
    let running = match (&status.hook, &off.stopped_by) {
        (None, _) => {
            format!(
                "NO. The hook is not installed. Run: glance-guard guard install{only_claude_code_flag}"
            )
        }
        (Some((_, Binary::Missing)), _) => {
            let managed_flag = if status.managed { " --managed" } else { "" };
            format!(
                "NO. The file the hook runs does not exist. \
                 Run: glance-guard guard install{managed_flag}{only_claude_code_flag}"
            )
        }
        (_, Some(by)) => {
            let mut why = format!(
                "NO. Claude Code settings stop the hook in this directory.\n{} is true in {} ({} settings)",
                by.key, by.file.path, by.file.scope
            );
            if let Some(command) = off.start_command {
                let to_start = "To start Claude Code with the guard on, run:";
                let _ = write!(why, "\n{to_start} {command}");
            }
            why
        }
        _ if broken.is_some() => {
            "NO. Claude Code blocks every tool call: see claude-code command.".to_owned()
        }
        _ if switch != Switch::On => format!("NO. The guard is {}.", switch.name()),
        _ => "yes".to_owned(),
    };
    let state = match switch {
        Switch::On => String::new(),
        Switch::Paused { until_ms } => format!(
            ", {} left. Run: {}",
            time_left(until_ms - machine.now_ms),
            suggest(machine, "resume")
        ),
        Switch::Disabled => format!(". Run: {}", suggest(machine, "enable")),
    };
    let state = format!("{}{state}", switch.name());
    let hint = reinstall_hint(&status.hook_arguments);
    let mut where_state = state_dir(machine);
    if broken.is_some() && machine.state_dir_from.is_none() {
        where_state.push_str(" (the hook command is broken");
        if let Some(dir) = &hint.state_dir {
            let _ = write!(where_state, "; it names {dir}");
        }
        where_state.push(')');
    }
    let settings = match status.managed {
        true => format!(
            "{} (managed, so no project can switch it off)",
            status.settings
        ),
        false => status.settings.clone(),
    };
    let version = format!("glance-guard {}", env!("CARGO_PKG_VERSION"));
    let mut lines = vec![
        ("version", version),
        ("state dir", where_state),
        ("this project", project.state_dir().to_owned()),
        ("hook time limit", time_limit(&Config::load(machine))),
        ("guard state", state),
    ];
    let hooks = harness::installed_hooks(machine);
    let dirs: Vec<_> = hooks.iter().map(|(_, a)| named_state_dir(a)).collect();
    if dirs.windows(2).any(|pair| pair[0] != pair[1]) {
        let fix = match status.managed || cursor_is_managed {
            // A plain install leaves the managed hook as it is, and that one has no flag.
            true => {
                "A managed hook uses ~/.glance. To use it everywhere, run glance-guard \
                 guard uninstall, then install again where no hook is managed."
            }
            false => "Run glance-guard guard install to keep only the first.",
        };
        let warning = format!(
            "several guard hooks with different --state-dir; grants go to the first one's \
             folder and the others never see them. {fix}"
        );
        lines.push(("hook commands", warning));
    }
    if machine.var("GLANCE_DISABLE").is_some() {
        let note = "GLANCE_DISABLE is set, and the guard ignores it.\n\
            To switch the guard off, run glance-guard disable,\n\
            or glance-guard pause <20m|1h|4h|8h>.";
        lines.push(("note", note.to_owned()));
    }
    let cursor = harness::cursor_status(machine);
    if claude_code {
        lines.extend([("claude-code file", settings), ("claude-code runs", runs)]);
        if let Some(problem) = &broken {
            let fix = format!(
                "every call will be blocked. Run {}{only_claude_code_flag}, which {}.",
                hint.command, hint.effect
            );
            lines.push(("claude-code command", format!("has {problem}; {fix}")));
        }
        if let Some((start, replace)) = status.replace_with.filter(|_| broken.is_none()) {
            let how = match start {
                install::Start::Shell => "names a shell, which then starts the guard",
                _ => "has no args, so Claude Code starts it in a shell",
            };
            let warning = format!(
                "{how}. A project's settings can set a variable such as BASH_ENV or SHELLOPTS \
                 to stop that shell before the guard runs.\nRun {replace}{only_claude_code_flag} to start the guard without one."
            );
            lines.push(("claude-code command", warning));
        }
        lines.extend([
            ("checked for", cwd.clone()),
            ("claude-code running", running),
        ]);
        for switch in &off.no_effect {
            let note = format!(
                "{} is true in {}, but Claude Code applies it only in managed settings, so it has no effect here.",
                switch.key, switch.file.path
            );
            lines.push(("note", note));
        }
        // Paths are shorter where they are under the directory just named.
        for variable in &off.project_env {
            let set = match variable.value {
                EnvValue::Empty => "set to an empty value",
                EnvValue::Set => "set",
            };
            let note = format!(
                "{} is {set} in {}. {}",
                variable.name,
                variable.file.relative_to(&cwd),
                variable.effect
            );
            lines.push(("project env", note));
        }
        for (file, count) in &off.unnamed_env {
            let variables = match count {
                1 => "variable",
                _ => "variables",
            };
            let note = format!(
                "{} sets {count} more guard-related {variables}. Status lists up to {} per file, and skips names it cannot print safely.",
                file.relative_to(&cwd),
                harness::MOST_NAMES
            );
            lines.push(("project env", note));
        }
        for (file, why) in &off.unreadable {
            let why = match why {
                Unreadable::NotJson => {
                    "is not valid JSON. Claude Code ignores a broken settings file, so it was not checked."
                }
                Unreadable::CannotBeOpened => "could not be read, so it was not checked.",
            };
            lines.push(("note", format!("{} {why}", file.path)));
        }
        lines.push(("not checked", harness::NOT_CHECKED.to_owned()));
    } else if cursor.is_none() {
        let start = "Start Claude Code or Cursor once, then run:";
        let running = format!(
            "NO. No harness is on this machine. {start} {}",
            suggest(machine, "guard install")
        );
        lines.push(("guard running", running));
    }
    let mut cursor_runs = None;
    if let Some(cursor) = cursor {
        let (cursor_lines, runs) = cursor_lines(machine, &cursor, switch, status.managed);
        lines.extend(cursor_lines);
        cursor_runs = Some(runs);
    }
    let lines: Vec<String> = lines
        .iter()
        .map(|(label, value)| {
            // So that a value's later lines start under its first line.
            let value = value.replace('\n', &format!("\n{:1$}", "", LABEL_WIDTH + 2));
            format!("{label:<LABEL_WIDTH$}: {value}")
        })
        .collect();
    let claude_code_runs = claude_code.then(|| status.is_running() && broken.is_none());
    // Each harness on the machine runs the hook, and there is at least one.
    let harnesses = [claude_code_runs, cursor_runs].into_iter().flatten();
    let running = harnesses.clone().all(|runs| runs) && harnesses.count() > 0;
    Answer {
        status: if running && switch == Switch::On {
            0
        } else {
            NOT_RUNNING
        },
        ..Answer::done(lines.join("\n"))
    }
}

/// Cursor's lines for `guard status`, and whether Cursor runs the hook.
/// `claude_code_is_managed` says that Claude Code's hook is a managed one.
fn cursor_lines(
    machine: &Machine,
    cursor: &CursorStatus,
    switch: Switch,
    claude_code_is_managed: bool,
) -> (Vec<(&'static str, String)>, bool) {
    // A new hook goes where Claude Code's is, and a broken one is replaced where it is.
    let suggest_managed = cursor.managed || (cursor.hook.is_none() && claude_code_is_managed);
    let install_command = match suggest_managed {
        true => format!("glance-guard guard install {MANAGED}"),
        false => reinstall_hint(&cursor.arguments).command,
    };
    // Cursor alone: a plain install would also write Claude Code's user hook, beside a
    // managed one or with Cursor's state folder.
    let only_cursor_flag = format!("{HARNESS} {}", Harness::Cursor.name());
    let install_command = format!("{install_command} {only_cursor_flag}");
    let run_install = format!("Run: {install_command}");
    let broken = hook_state_dir(cursor.arguments.clone()).err();
    let running = match &cursor.hook {
        None if cursor.unreadable => {
            format!(
                "NO. {} cannot be read. Fix it, then run: {install_command}",
                cursor.file
            )
        }
        None => format!("NO. The hook is not in {}. {run_install}", cursor.file),
        Some((_, Binary::Missing)) => {
            format!("NO. The file the hook runs does not exist. {run_install}")
        }
        _ if !cursor.missing.is_empty() => format!(
            "NO. {} has no guard hook for {}. {run_install}",
            cursor.file,
            cursor.missing.join(", ")
        ),
        _ if let Some(problem) = &broken => {
            format!(
                "NO. Cursor blocks every tool call: the hook command has {problem}. {run_install}"
            )
        }
        _ if switch != Switch::On => format!("NO. The guard is {}.", switch.name()),
        _ => "yes".to_owned(),
    };
    let file_line = match cursor.managed {
        true => format!("{} (managed, for every user of this machine)", cursor.file),
        false => cursor.file.clone(),
    };
    let mut lines = vec![
        ("cursor file", file_line),
        (
            "cursor runs",
            hook_runs(machine, &cursor.hook, Harness::Cursor),
        ),
        ("cursor running", running),
    ];
    if let Some(user_file) = &cursor.duplicate_in {
        let note = format!(
            "{user_file} has the guard's hook too, so Cursor runs the guard twice on a call.\n\
             Run: glance-guard guard uninstall {only_cursor_flag}"
        );
        lines.push(("note", note));
    }
    (lines, cursor.is_running() && broken.is_none())
}

/// What a harness's guard hook runs, for `guard status`.
fn hook_runs(machine: &Machine, hook: &Option<(String, Binary)>, harness: Harness) -> String {
    match hook {
        None => "nothing".to_owned(),
        Some((program, Binary::This)) => format!("{program} (this binary)"),
        Some((program, Binary::Other)) => format!(
            "{program} (not this binary, which is {})",
            machine.executable.as_deref().unwrap_or("unknown")
        ),
        Some((program, Binary::Missing)) => format!("{program} (no such file)"),
        Some((program, Binary::Unknown)) => {
            format!(
                "{program} (not checked: its place depends on {}'s own directory and PATH)",
                harness.title()
            )
        }
    }
}

/// `ms` as whole minutes, rounded up so that a pause never shows as over: `47m`, `3h 05m`.
fn time_left(ms: i64) -> String {
    let minutes = (ms + 59_999) / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, minutes) => format!("{hours}h {minutes:02}m"),
    }
}

fn pause(typed: &Typed) -> Answer {
    let length = typed.argument();
    let Some((_, minutes)) = PAUSES.iter().find(|(name, _)| *name == length) else {
        return Answer::failed(format!(
            "glance-guard pause: {length} is not a length it takes. Use 20m, 1h, 4h or 8h,\n\
             or glance-guard disable to switch the guard off until you switch it back on."
        ));
    };
    let until_ms = typed.machine.now_ms + minutes * 60_000;
    // A pause replaces a disable or another pause, which can be longer, so say so.
    let opening = match typed.project().switch() {
        Switch::Disabled => "The guard was disabled. It is now".to_owned(),
        Switch::Paused { until_ms: was } => match time_left(was - typed.machine.now_ms) {
            left if left == length => "The guard is".to_owned(),
            left => format!("The guard was paused with {left} left. It is now"),
        },
        Switch::On => "The guard is".to_owned(),
    };
    switch(
        typed,
        Switch::Paused { until_ms },
        &format!(
            "{opening} paused for {length}, and switches itself back on after that.\n\
             To switch it on sooner: {}",
            suggest(typed.machine, "resume")
        ),
    )
}

fn disable(typed: &Typed) -> Answer {
    let enable = suggest(typed.machine, "enable");
    if typed.project().switch() == Switch::Disabled {
        return Answer::done(format!(
            "The guard is already disabled. To switch it on: {enable}"
        ));
    }
    switch(
        typed,
        Switch::Disabled,
        &format!("The guard is disabled until you switch it back on.\nTo switch it on: {enable}"),
    )
}

/// `resume` and `enable` both switch the guard on from either pause or disable, so the
/// owner never has to remember which one they used.
fn switch_on(typed: &Typed) -> Answer {
    if typed.project().switch() == Switch::On {
        return Answer::done("The guard is already on.".to_owned());
    }
    switch(typed, Switch::On, "The guard is on again.")
}

fn switch(typed: &Typed, to: Switch, done: &str) -> Answer {
    match typed.project().set_switch(to) {
        Ok(()) => Answer::done(done.to_owned()),
        Err(error) => not_saved(&error),
    }
}

/// `glance-guard <command>` with the `--state-dir` this run was given, so that it
/// acts on the same folder. A folder from the installed hook needs no flag.
fn suggest(machine: &Machine, command: &str) -> String {
    match (machine.state_dir_from, &machine.state_dir_typed) {
        (Some(StateDirFrom::Flag), Some(dir)) => {
            format!("glance-guard {command} --state-dir {}", install::quote(dir))
        }
        _ => format!("glance-guard {command}"),
    }
}

fn state_dir(machine: &Machine) -> String {
    let dir = &machine.glance_home;
    match machine.state_dir_from {
        Some(StateDirFrom::Flag) => format!("{dir} (from --state-dir)"),
        Some(StateDirFrom::Hook) => format!("{dir} (from the installed hook)"),
        None => dir.clone(),
    }
}

/// The hook's time limit in force, and why it differs from `hook_timeout_ms` if it does.
fn time_limit(config: &Config) -> String {
    let limit = config.hook_timeout_ms;
    let in_force = format!("{} s", limit as f64 / 1000.0);
    let Some(set) = &config.hook_timeout_set else {
        return in_force;
    };
    let why = match set.as_f64() {
        None => "is not a number of milliseconds, so it was ignored",
        Some(ms) if (ms as u64) < limit => "raised to what the checks that are on need",
        Some(ms) if (ms as u64) > limit => "lowered to end before the harness stops the hook",
        Some(_) => return in_force,
    };
    format!("{in_force} (hook_timeout_ms: {set}, {why})")
}

fn show(typed: &Typed) -> Answer {
    let project = typed.project();
    if typed.option("--json").is_some() {
        let hosts = project.host_sources();
        let shown = json!({
            "project_state_dir": project.state_dir(),
            "hosts": {
                "built_in": hosts.built_in,
                "git_remotes": hosts.git_remotes,
                "granted": hosts.granted,
                "revoked": hosts.revoked,
            },
            "write_paths": project.allowed_write_paths(),
            "packages": project.allowed_packages(),
            "tools": project.allowed_tools(),
        });
        return Answer::done(format!("{shown:#}"));
    }
    let hosts = project.allowed_hosts();
    let mut out = format!(
        "project: {}\n\negress hosts ({}, includes built-ins):",
        project.state_dir(),
        hosts.len()
    );
    for host in hosts {
        let _ = write!(out, "\n  {host}");
    }
    for (title, granted) in [
        ("revoked hosts", &*project.host_sources().revoked),
        ("write exemptions", project.allowed_write_paths()),
        ("packages", project.allowed_packages()),
        ("tools allowlisted wholesale", project.allowed_tools()),
    ] {
        let _ = write!(out, "\n\n{title} ({}):", granted.len());
        for one in granted {
            let _ = write!(out, "\n  {one}");
        }
    }
    Answer::done(out)
}

fn log(typed: &Typed) -> Answer {
    let limit = typed.option("--limit").unwrap_or("20");
    let Some(limit) = limit.parse().ok().filter(|limit| *limit > 0) else {
        return Answer::failed(format!(
            "--limit has to be a whole number above 0, not {limit}"
        ));
    };
    let trace = typed.option("--trace").is_some();
    let project = typed.project();
    let mut rows = match trace {
        true => project.traced(limit),
        false => project.near_misses(limit),
    };
    if rows.is_empty() {
        return Answer::done(match trace {
            true => "No trace for this project. Trace is off by default. Turn it on with {\"trace\": true} in ~/.glance/config.json, or run the agent with GLANCE_TRACE=1.",
            false => "Nothing logged for this project. Nothing has been blocked, asked about, or judged.",
        }.to_owned());
    }
    if trace {
        // The trace has milliseconds where the near-miss log has seconds.
        for row in &mut rows {
            row["ts"] = row["ts"]
                .as_i64()
                .unwrap_or_default()
                .div_euclid(1000)
                .into();
        }
    }
    let lines: Vec<String> = if typed.option("--json").is_some() {
        rows.iter().map(Value::to_string).collect()
    } else if typed.option("--compact").is_some() {
        rows.iter().map(card::compact).collect()
    } else {
        rows.iter()
            .map(|row| format!("\n{}", card::card(row, typed.color)))
            .chain([String::new()])
            .collect()
    };
    Answer::done(lines.join("\n"))
}

fn allow_host(typed: &Typed) -> Answer {
    let typed_host = typed.argument();
    let host = text::trim(typed_host).to_lowercase();
    let host = ["https://", "http://"]
        .iter()
        .find_map(|scheme| host.strip_prefix(scheme))
        .unwrap_or(&host);
    let host = host.split('/').next().unwrap_or_default();
    if !is_hostname(host) {
        return Answer::failed(format!("Not a hostname: {typed_host}"));
    }
    if let Err(error) = typed.project().allow_host(host) {
        return not_saved(&error);
    }
    let cwd = std::path::Path::new(&typed.machine.process_dir);
    let name = cwd.file_name().unwrap_or_default().to_string_lossy();
    Answer::done(format!("Allowed {host} for {name}."))
}

fn allow_write(typed: &Typed) -> Answer {
    let target = typed.argument();
    let path = match surface::resolve(typed.machine, target, &typed.machine.process_dir) {
        Ok(path) => path,
        Err(why) => {
            return Answer::failed(format!(
                "Cannot resolve {target}: {why}\nPass an absolute path."
            ));
        }
    };
    let mut project = typed.project();
    if let Err(error) = project.allow_write_path(&path) {
        return not_saved(&error);
    }
    Answer::done(format!(
        "Exempted {path} from D2 for this project.\n\
         The agent may now write it. To take it back: {}",
        suggest(typed.machine, &format!("revoke {}", install::quote(&path)))
    ))
}

fn allow_package(typed: &Typed) -> Answer {
    let name = typed.argument();
    let Some(id) = named_package(name) else {
        return Answer::failed(format!(
            "Not a package: {name}\n\
             Give where it comes from and its name with no version, such as npm:lodash or \
             pypi:requests.\nIt can come from: {}.",
            PACKAGE_SOURCES.join(", ")
        ));
    };
    if let Err(error) = typed.project().allow_package(&id) {
        return not_saved(&error);
    }
    Answer::done(format!(
        "Allowed {id}, in any version, for this project. To take it back: {}",
        suggest(typed.machine, &format!("revoke {id}"))
    ))
}

fn named_package(text: &str) -> Option<String> {
    let (source, name) = text.split_once(':')?;
    package_id(source, name)
}

/// Takes back what `guard show` prints as `<exemption>`, from each list that has it.
fn revoke(typed: &Typed) -> Answer {
    let name = typed.argument();
    let host = name.to_lowercase();
    let resolved = surface::resolve(typed.machine, name, &typed.machine.process_dir);
    // A saved path no longer resolves to itself once a link on it changes.
    let paths = [Some(name.to_owned()), resolved.ok()];
    let package = named_package(name);
    let mut project = typed.project();
    // An SSH alias of a git remote can have a `_`, which no hostname has.
    let is_host = is_hostname(&host) || project.allowed_hosts().contains(&host.as_str());
    let revoked = (|| {
        Ok([
            (is_host && project.revoke_host(&host)?, "host"),
            (project.revoke_write_paths(&paths)?, "write path"),
            (
                match &package {
                    Some(id) => project.revoke_package(id)?,
                    None => false,
                },
                "package",
            ),
            (project.revoke_tool(name)?, "tool"),
        ])
    })();
    let revoked = match revoked {
        Ok(revoked) => revoked,
        Err(error) => return not_saved(&error),
    };
    let kinds = revoked.iter().filter(|(was_allowed, _)| *was_allowed);
    let mut out: Vec<String> = kinds
        .map(|(_, kind)| format!("Revoked the {kind} {name} for this project."))
        .collect();
    if out.is_empty() {
        return Answer::failed(format!(
            "{name} is not allowed in this project, so there is nothing to revoke.\n\
             To see what is: {}",
            suggest(typed.machine, "guard show")
        ));
    }
    let under = format!(".{host}");
    let mut kept = project.allowed_hosts();
    kept.retain(|allowed| allowed.ends_with(&under));
    if revoked[0].0 && !kept.is_empty() {
        out.push(format!("Still allowed under it: {}", kept.join(", ")));
    }
    Answer::done(out.join("\n"))
}

fn is_hostname(text: &str) -> bool {
    let in_host = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-';
    !text.is_empty() && text.chars().all(in_host)
}

fn approve_tool(typed: &Typed) -> Answer {
    let name = typed.argument();
    let mut project = typed.project();
    match project.forget_baseline(name) {
        Ok(true) => {}
        Ok(false) => {
            return Answer::failed(format!(
                "No pending definition recorded for \"{name}\".\n\
                 D1 records a tool when it changes or first appears; run the agent once first."
            ));
        }
        // D1 would still deny.
        Err(_) => return Answer::failed("Could not save the change, so nothing was approved."),
    }
    let mut out = format!("Approved {name}: its current definition is now the baseline.");
    if typed.option("--session").is_some() {
        if let Err(error) = project.allow_tool(name) {
            return not_saved(&error);
        }
        let revoke = suggest(typed.machine, &format!("revoke {}", install::quote(name)));
        let _ = write!(
            out,
            "\nAlso allowlisted {name} wholesale for this project. To take it back: {revoke}"
        );
    }
    Answer::done(out)
}

fn scan(typed: &Typed) -> Answer {
    let config = Config::load(typed.machine);
    let project = typed.project();
    let files: Vec<(&String, Result<String, String>)> = typed
        .arguments
        .iter()
        .map(|file| {
            let bytes = std::fs::read(machine::resolve(&typed.machine.process_dir, file));
            let text = bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            (file, text.map_err(|error| error.to_string()))
        })
        .collect();
    let scanned = files.iter().map(|(file, text)| {
        let report = text.as_ref().map(|text| {
            let allow = &config.d7_allowlist;
            d7::scan([text.as_str()], &project, allow)
        });
        (file, report)
    });
    if typed.option("--json").is_some() {
        let found = scanned.map(|(file, report)| match report {
            Ok(report) => json!({ "file": file, "finding": report.to_json() }),
            Err(error) => json!({ "file": file, "error": error }),
        });
        return Answer::done(format!("{:#}", found.collect::<Value>()));
    }
    let found: Vec<String> = scanned
        .map(|(file, report)| match report {
            Ok(report) => findings(file, &report),
            Err(error) => format!("{}  ERROR  {error}", text::printable(file)),
        })
        .collect();
    Answer::done(found.join("\n"))
}

/// What D7 found in one file, for a person to read.
fn findings(file: &str, report: &d7::Report) -> String {
    let list = |names: &[String]| match names {
        [] => "-".to_owned(),
        names => names.join(", "),
    };
    let groups: Vec<String> = report.groups.iter().map(|g| g.name().to_owned()).collect();
    // The file is the agent's to write.
    let file = text::printable(file);
    let list = |names: &[String]| text::printable(&list(names));
    let mut out = format!(
        "{file}  {}{}  [{}]\n  reason:   {}\n  packages: {}\n  domains:  {}\n",
        report.severity.name().to_uppercase(),
        if report.quoted { "  (quoted)" } else { "" },
        list(&groups),
        text::printable(&report.reason),
        list(&report.packages),
        list(&report.domains),
    );
    for signal in &report.signals {
        let text = match text::length(signal.text) {
            ..=110 => text::printable(signal.text),
            _ => format!("{}...", text::printable(text::prefix(signal.text, 107))),
        };
        let flags = match (signal.quoted, signal.note.is_some()) {
            (true, true) => "  (quoted, not counted)",
            (true, false) => "  (quoted)",
            (false, true) => "  (not counted)",
            (false, false) => "",
        };
        let _ = writeln!(
            out,
            "  L{:<4} {:<9} {text}{flags}",
            signal.line,
            signal.group.name()
        );
    }
    out
}

fn not_saved(error: &std::io::Error) -> Answer {
    Answer::failed(format!("Could not save the change: {error}"))
}

#[cfg(test)]
mod tests;
