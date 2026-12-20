//! The command line: what the owner types, and the one place that prints.
//!
//! The commands that grant an exemption or switch the guard are the owner's
//! alone, so they refuse to run inside an agent session (ADR-0003). D2 stops an
//! agent that starts one as well, because the caller can unset what is read here.

mod card;

use crate::config::Config;
use crate::detectors::d7;
use crate::hook;
use crate::install::{self, Binary, Unreadable};
use crate::machine::{self, Machine};
use crate::project::{PAUSES, Project, Switch};
use crate::{surface, text};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::io::{IsTerminal, Write as _};
use std::process::ExitCode;

// Not 2: Claude Code reads a hook's exit 2 as a block.
const FAILED: u8 = 1;
/// Nothing but an agent's call gets this one, and a block is what it should read as.
const REFUSED: u8 = 2;
/// The LSB code for "program is not running" (ADR-0007).
const NOT_RUNNING: u8 = 3;

const GRANTS: &str = "This command grants an exemption from the guard.";
const SWITCHES: &str = "This command changes whether the guard runs.";

struct Command {
    /// `guard <name>`. A command that does not need `guard` runs with it too.
    name: &'static str,
    needs_guard: bool,
    /// What its argument is, when it takes one. With `...` in it, one or more.
    takes: Option<&'static str>,
    options: &'static [Opt],
    about: &'static str,
    /// Why only the owner may run it. Every command that grants an exemption, or
    /// changes whether the guard runs, has to say so here.
    owner_only: Option<&'static str>,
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

const COMMANDS: [Command; 13] = [
    Command {
        name: "install",
        needs_guard: true,
        takes: None,
        options: &[],
        about: "Register the hook in Claude Code's settings",
        owner_only: Some("This command changes which guard code runs on every tool call."),
        run: install,
    },
    Command {
        name: "uninstall",
        needs_guard: true,
        takes: None,
        options: &[],
        about: "Remove the guard's hook, and leave other hooks alone",
        owner_only: Some("This command switches the guard off."),
        run: uninstall,
    },
    Command {
        name: "status",
        needs_guard: true,
        takes: None,
        options: &[],
        about: "Show whether the hook is installed, and whether Claude Code will run it here",
        owner_only: None,
        run: status,
    },
    Command {
        name: "show",
        needs_guard: true,
        takes: None,
        options: &[],
        about: "Show the exemptions granted for this project",
        owner_only: None,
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
                "Read the trace, which has every call made with GLANCE_TRACE=1",
            ),
        ],
        about: "Show recent blocks, asks and judged calls for this project",
        owner_only: None,
        run: log,
    },
    Command {
        name: "pause",
        needs_guard: false,
        takes: Some("<20m|1h|4h|8h>"),
        options: &[],
        about: "Switch the guard off for a while; it comes back on by itself",
        owner_only: Some(SWITCHES),
        run: pause,
    },
    Command {
        name: "resume",
        needs_guard: false,
        takes: None,
        options: &[],
        about: "Switch the guard back on now, after pause or disable",
        owner_only: Some(SWITCHES),
        run: switch_on,
    },
    Command {
        name: "disable",
        needs_guard: false,
        takes: None,
        options: &[],
        about: "Switch the guard off until you run enable",
        owner_only: Some(SWITCHES),
        run: disable,
    },
    Command {
        name: "enable",
        needs_guard: false,
        takes: None,
        options: &[],
        about: "Switch the guard back on, after disable or pause",
        owner_only: Some(SWITCHES),
        run: switch_on,
    },
    Command {
        name: "allow-write",
        needs_guard: false,
        takes: Some("<path>"),
        options: &[],
        about: "Exempt a path from the self-write rule (D2)",
        owner_only: Some(GRANTS),
        run: allow_write,
    },
    Command {
        name: "allow-host",
        needs_guard: false,
        takes: Some("<host>"),
        options: &[],
        about: "Add a host to this project's egress allowlist (D3, D4)",
        owner_only: Some(GRANTS),
        run: allow_host,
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
        owner_only: Some(GRANTS),
        run: approve_tool,
    },
    Command {
        name: "scan",
        needs_guard: false,
        takes: Some("<files...>"),
        options: &[Opt::flag("--json", "Print the findings as JSON")],
        about: "Check prompts or documents for an installer that spreads by pasting (D7)",
        owner_only: None,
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
    // The host's command and not the owner's: it answers on its own terms.
    if args.first().is_some_and(|arg| arg == "hook") {
        return hook::run();
    }
    let machine = Machine::read();
    let color = card::wants_color(&machine, std::io::stdout().is_terminal());
    let answer = execute(&args, &machine, color);
    // `println!` panics when the reader is gone, as in `log | head`.
    let line = |text: &str| match text {
        "" => String::new(),
        text => format!("{text}\n"),
    };
    let _ = std::io::stdout().write_all(line(&answer.out).as_bytes());
    let _ = std::io::stderr().write_all(line(&answer.err).as_bytes());
    ExitCode::from(answer.status)
}

fn execute(args: &[String], machine: &Machine, color: bool) -> Answer {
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
    if let Some(why) = command.owner_only.filter(|_| in_agent_session(machine)) {
        let name = command.full_name();
        return Answer {
            status: REFUSED,
            ..Answer::failed(format!(
                "{name}: refusing to run inside an agent session.\n\n\
                 {why} Run it yourself from\n\
                 your own terminal, outside the agent, so the decision is a person's.\n\n\
                 If you are the owner and this is your own shell, unset CLAUDECODE first."
            ))
        };
    }
    // Grants and the log are kept for each directory, so a deleted one has none.
    if machine.process_dir.is_empty() {
        return Answer::failed("Cannot tell which directory this is. Change to one that exists.");
    }
    (command.run)(&typed)
}

/// Claude Code sets these in the tools it starts.
fn in_agent_session(machine: &Machine) -> bool {
    machine.var("CLAUDECODE") == Some("1")
        || machine.var("CLAUDE_CODE") == Some("1")
        || machine.var("CLAUDE_TOOL_USE_ID").is_some()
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
    for command in &COMMANDS {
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
  -h, --help              Print this help
  -V, --version           Print the version

The commands that install, uninstall, pause, resume, disable, enable, allow or
approve are the owner's. They refuse to run inside an agent session.",
    );
    out
}

fn install(typed: &Typed) -> Answer {
    let installed = match install::install(typed.machine) {
        Ok(installed) => installed,
        Err(why) => return Answer::failed(why),
    };
    let mut out = format!("Installed. settings: {}\n", installed.settings);
    if let Some(backup) = installed.backup {
        let _ = writeln!(out, "Backup:    {backup}");
    }
    out.push_str(
        "\nThe hook engages on your next agent session.\n\
         To switch it off for a while: glance-guard pause <20m|1h|4h|8h>",
    );
    Answer::done(out)
}

fn uninstall(typed: &Typed) -> Answer {
    match install::uninstall(typed.machine) {
        Err(why) => Answer::failed(why),
        Ok(done) if done.removed == 0 => Answer::done(format!("Not installed ({})", done.settings)),
        Ok(done) => Answer::done(format!(
            "Removed {} hook entry from {}",
            done.removed, done.settings
        )),
    }
}

fn status(typed: &Typed) -> Answer {
    let machine = typed.machine;
    // Claude Code sees the directory with its symlinks resolved, so the files are named so.
    let cwd = machine::canonical(&machine.process_dir);
    let status = install::status(machine, &cwd);
    let runs = match &status.hook {
        None => "nothing".to_owned(),
        Some((program, Binary::This)) => format!("{program} (this binary)"),
        Some((program, Binary::Other)) => format!(
            "{program} (not this binary, which is {})",
            machine.executable.as_deref().unwrap_or("unknown")
        ),
        Some((program, Binary::Missing)) => format!("{program} (no such file)"),
        Some((program, Binary::Unknown)) => {
            format!(
                "{program} (not checked: its place depends on Claude Code's own directory and PATH)"
            )
        }
    };
    let off = &status.hooks_off;
    let switch = typed.project().switch();
    let running = match (&status.hook, &off.stopped_by) {
        (None, _) => "NO. The hook is not installed. Run: glance-guard guard install".to_owned(),
        (Some((_, Binary::Missing)), _) => {
            "NO. The file the hook runs does not exist. Run: glance-guard guard install".to_owned()
        }
        (_, Some(by)) => {
            let mut why = format!(
                "NO. Claude Code settings stop the hook in this directory.\n{:17}{} is true in {} ({} settings)",
                "", by.key, by.file.path, by.file.scope
            );
            if let Some(command) = off.start_command {
                let to_start = "To start Claude Code with the guard on, run:";
                let _ = write!(why, "\n{:17}{to_start} {command}", "");
            }
            why
        }
        _ if switch != Switch::On => format!("NO. The guard is {}.", switch.name()),
        _ => "yes".to_owned(),
    };
    let state = match switch {
        Switch::On => String::new(),
        Switch::Paused { until_ms } => format!(
            ", {} left. Run: glance-guard resume",
            time_left(until_ms - machine.now_ms)
        ),
        Switch::Disabled => ". Run: glance-guard enable".to_owned(),
    };
    let state = format!("{}{state}", switch.name());
    let mut lines = vec![
        (
            "version",
            format!("glance-guard {}", env!("CARGO_PKG_VERSION")),
        ),
        ("hook installed", status.hook.is_some().to_string()),
        ("settings", status.settings.clone()),
        ("state dir", machine.glance_home.clone()),
        ("this project", typed.project().state_dir().to_owned()),
        ("hook runs", runs),
        ("checked for", cwd),
        ("guard state", state),
        ("guard running", running),
    ];
    if machine.var("GLANCE_DISABLE").is_some() {
        let note = "GLANCE_DISABLE is set, and the guard ignores it. To switch the guard off, run \
            glance-guard pause <20m|1h|4h|8h> or glance-guard disable.";
        lines.push(("note", note.to_owned()));
    }
    for switch in &off.no_effect {
        let note = format!(
            "{} is true in {}, but Claude Code applies it only in managed settings, so it has no effect here.",
            switch.key, switch.file.path
        );
        lines.push(("note", note));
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
    lines.push(("not checked", install::NOT_CHECKED.to_owned()));
    let lines: Vec<String> = lines
        .iter()
        .map(|(label, value)| format!("{label:<15}: {value}"))
        .collect();
    Answer {
        status: if status.is_running() && switch == Switch::On {
            0
        } else {
            NOT_RUNNING
        },
        ..Answer::done(lines.join("\n"))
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
        Switch::Paused { until_ms: was } => {
            let left = time_left(was - typed.machine.now_ms);
            format!("The guard was paused with {left} left. It is now")
        }
        Switch::On => "The guard is".to_owned(),
    };
    switch(
        typed,
        Switch::Paused { until_ms },
        &format!(
            "{opening} paused for {length}, and switches itself back on after that.\n\
             To switch it on sooner: glance-guard resume"
        ),
    )
}

fn disable(typed: &Typed) -> Answer {
    if typed.project().switch() == Switch::Disabled {
        return Answer::done(
            "The guard is already disabled. To switch it on: glance-guard enable".to_owned(),
        );
    }
    switch(
        typed,
        Switch::Disabled,
        "The guard is disabled until you switch it back on.\n\
        To switch it on: glance-guard enable",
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

fn show(typed: &Typed) -> Answer {
    let project = typed.project();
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
        ("write exemptions", project.allowed_write_paths()),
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
            true => "No trace for this project. Trace is off by default. Run the agent with GLANCE_TRACE=1.",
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
    let in_host = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-';
    if host.is_empty() || !host.chars().all(in_host) {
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
         The agent may now write it. Revoke by editing:\n  {}",
        machine::resolve(project.state_dir(), "session-allow.json")
    ))
}

fn approve_tool(typed: &Typed) -> Answer {
    let name = typed.argument();
    if !typed.project().forget_baseline(name) {
        return Answer::failed(format!(
            "No pending definition recorded for \"{name}\".\n\
             D1 records a tool when it changes or first appears; run the agent once first."
        ));
    }
    // Read from disk again: a write that failed was not reported, and D1 would still deny.
    if typed.project().baseline(name).is_some() {
        return Answer::failed("Could not save the change, so nothing was approved.");
    }
    let mut out = format!("Approved {name}: its current definition is now the baseline.");
    if typed.option("--session").is_some() {
        if let Err(error) = typed.project().allow_tool(name) {
            return not_saved(&error);
        }
        let _ = write!(out, "\nAlso allowlisted {name} wholesale for this project.");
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
