//! Registers the hook in Claude Code's settings, and says whether it is on.
//!
//! The settings file is the owner's. Every key and hook the guard did not write
//! stays, a file it cannot read is never written, and a write is whole or does
//! not happen. An `Err` is a message for the owner.
//!
//! A managed install writes a file of the guard's own among the managed settings,
//! where no project's `disableAllHooks` reaches the hook (ADR-0030).

mod hooks_off;

pub(crate) use hooks_off::{EnvValue, HooksOff, MOST_NAMES, NOT_CHECKED, Unreadable};

use crate::config::HOST_HOOK_TIMEOUT_S;
use crate::machine::{self, Machine, StateDirFrom};
use crate::surface::MANAGED_DIR;
use crate::{surface, text};
use serde_json::{Map, Value, json};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::Path;

pub(crate) struct Installed {
    pub(crate) settings: String,
    pub(crate) backup: Option<String>,
}

pub(crate) struct Uninstalled {
    pub(crate) settings: String,
    pub(crate) removed: usize,
}

/// Whether Claude Code will call the guard from one directory.
pub(crate) struct Status {
    /// The file the hook is in, or the one a plain `install` would write.
    pub(crate) settings: String,
    /// Whether the hook is in the managed settings.
    pub(crate) managed: bool,
    /// The program the hook names, or `None` when there is no hook.
    pub(crate) hook: Option<(String, Binary)>,
    /// What the hook's command passes besides `hook`.
    pub(crate) hook_arguments: Vec<String>,
    /// How a hook that a shell starts is started, and the command that replaces it.
    pub(crate) replace_with: Option<(Start, &'static str)>,
    pub(crate) hooks_off: HooksOff,
}

/// How Claude Code starts a hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Start {
    /// It has no `args`, so Claude Code hands its `command` to a shell.
    NoArgs,
    /// Its `command` is a shell, which runs the guard from its `args`.
    Shell,
    /// Claude Code starts the program in `command` itself.
    Direct,
}

/// The programs that run a script given in their arguments.
const SHELLS: [&str; 9] = [
    "sh",
    "bash",
    "dash",
    "zsh",
    "ksh",
    "fish",
    "cmd",
    "powershell",
    "pwsh",
];

fn start(hook: &Value) -> Start {
    if direct_args(hook).is_none() {
        return Start::NoArgs;
    }
    let command = hook
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let name = command.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = name.to_ascii_lowercase();
    match SHELLS.contains(&name.strip_suffix(".exe").unwrap_or(&name)) {
        true => Start::Shell,
        false => Start::Direct,
    }
}

/// What the program a hook names turned out to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Binary {
    This,
    Other,
    Missing,
    /// Where it is depends on the `PATH` or the directory Claude Code has.
    Unknown,
}

impl Status {
    pub(crate) fn is_running(&self) -> bool {
        let found = |(_, binary): &(String, Binary)| *binary != Binary::Missing;
        self.hook.as_ref().is_some_and(found) && self.hooks_off.stopped_by.is_none()
    }
}

/// Registers this binary as the hook, in place of any earlier registration. A
/// state directory the owner gave goes in the hook's command. With `managed`, the
/// hook goes in the managed settings and the user's file is left alone.
pub(crate) fn install(machine: &Machine, managed: bool) -> Result<Installed, String> {
    install_from(
        machine,
        &std::env::temp_dir(),
        managed.then_some(MANAGED_DIR),
    )
}

/// [`install`], refusing a binary under `temp`. A test passes another folder, as its
/// scratch folders are under the real temporary directory, and its own managed folder.
fn install_from(
    machine: &Machine,
    temp: &Path,
    managed_dir: Option<&str>,
) -> Result<Installed, String> {
    if managed_dir.is_some() && machine.state_dir_from == Some(StateDirFrom::Flag) {
        return Err(
            "A managed hook runs for every user of this machine, and each keeps their \
             state in their own ~/.glance, so --managed does not take --state-dir."
                .to_owned(),
        );
    }
    let program = durable_program(machine, temp)?;
    // A managed hook is every user's, so it names no one's state directory.
    let state_dir = machine.given_state_dir().filter(|_| managed_dir.is_none());
    let entry = json!({
        "matcher": "*",
        "hooks": [hook_entry(&program, state_dir)],
    });
    if let Some(dir) = managed_dir {
        return install_managed(&managed_file(dir), &program, entry);
    }
    let file = settings_file(machine);
    let mut settings = read_settings(&file)?.unwrap_or_default();
    let entries = pre_tool_use(&mut settings, &file)?;
    remove_ours(entries, &program);
    entries.push(entry);

    let failed = |error| format!("Could not write {file}: {error}. It was not changed.");
    if let Some(dir) = Path::new(&file).parent() {
        fs::create_dir_all(dir).map_err(failed)?;
    }
    make_state_dir(&machine.glance_home).map_err(failed)?;
    let mut backup = None;
    if Path::new(&file).exists() {
        let copy = format!("{file}.glance-backup-{}", machine.now_ms);
        fs::copy(&file, &copy).map_err(failed)?;
        backup = Some(copy);
    }
    write_whole(&file, settings).map_err(failed)?;
    Ok(Installed {
        settings: file,
        backup,
    })
}

/// Writes the guard's own managed file whole. Nothing else is in it, so there is
/// nothing to keep, and the state directory is left to the hook: under `sudo` it
/// would be made as root's.
fn install_managed(file: &str, program: &str, entry: Value) -> Result<Installed, String> {
    let failed = |error: io::Error| {
        let hint = needs_admin(&error, program, "install");
        format!("Could not write {file}: {error}. It was not changed.{hint}")
    };
    // Made one by one, so that each new folder can be opened to its readers.
    let dirs: Vec<&Path> = Path::new(file).ancestors().skip(1).collect();
    for dir in dirs.into_iter().rev().filter(|dir| !dir.exists()) {
        fs::create_dir(dir).map_err(failed)?;
        readable_by_all(dir, 0o755).map_err(failed)?;
    }
    let mut settings = Map::new();
    settings.insert("hooks".to_owned(), json!({ "PreToolUse": [entry] }));
    write_whole(file, settings).map_err(failed)?;
    readable_by_all(Path::new(file), 0o644).map_err(failed)?;
    Ok(Installed {
        settings: file.to_owned(),
        backup: None,
    })
}

/// Root writes the managed settings, under any umask, and Claude Code reads them
/// as the owner.
#[cfg_attr(not(unix), expect(unused_variables, clippy::unnecessary_wraps))]
fn readable_by_all(path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

/// How to run a managed `command` again with the rights the managed folder needs,
/// when `error` is the lack of them.
fn needs_admin(error: &io::Error, program: &str, command: &str) -> String {
    if error.kind() != ErrorKind::PermissionDenied {
        return String::new();
    }
    match cfg!(windows) {
        true => "\nManaged settings need administrator rights. Run this again from a \
                 terminal you started as administrator."
            .to_owned(),
        false => format!(
            "\nManaged settings need administrator rights. Run:\n\n\
             \x20 sudo {} guard {command} --managed",
            quote(program)
        ),
    }
}

/// The guard's own file among the managed settings. Claude Code merges every
/// file in this folder, so `install` and `uninstall` touch nothing an
/// administrator wrote.
fn managed_file(managed_dir: &str) -> String {
    let drop_ins = machine::resolve(managed_dir, "managed-settings.d");
    machine::resolve(&drop_ins, "glance-guard.json")
}

/// Removes the guard's own hook and nothing else. With `managed`, the one in the
/// managed settings.
pub(crate) fn uninstall(machine: &Machine, managed: bool) -> Result<Uninstalled, String> {
    match managed {
        true => uninstall_managed(machine, &managed_file(MANAGED_DIR)),
        false => uninstall_user(machine),
    }
}

fn uninstall_managed(machine: &Machine, file: &str) -> Result<Uninstalled, String> {
    let removed = match fs::remove_file(file) {
        Ok(()) => 1,
        Err(error) if error.kind() == ErrorKind::NotFound => 0,
        Err(error) => {
            let hint = needs_admin(&error, &this_program(machine), "uninstall");
            return Err(format!("Could not remove {file}: {error}.{hint}"));
        }
    };
    Ok(Uninstalled {
        settings: file.to_owned(),
        removed,
    })
}

fn uninstall_user(machine: &Machine) -> Result<Uninstalled, String> {
    let file = settings_file(machine);
    let mut removed = 0;
    if let Some(mut settings) = read_settings(&file)? {
        let entries = settings
            .get_mut("hooks")
            .and_then(|hooks| hooks.get_mut("PreToolUse"));
        removed = entries
            .and_then(Value::as_array_mut)
            .map_or(0, |entries| remove_ours(entries, &this_program(machine)));
        if removed > 0 {
            write_whole(&file, settings)
                .map_err(|error| format!("Could not write {file}: {error}. It was not changed."))?;
        }
    }
    Ok(Uninstalled {
        settings: file,
        removed,
    })
}

/// `cwd` is the directory Claude Code would start in, with its symlinks resolved.
pub(crate) fn status(machine: &Machine, cwd: &str) -> Status {
    status_in(machine, cwd, MANAGED_DIR)
}

fn status_in(machine: &Machine, cwd: &str, managed_dir: &str) -> Status {
    let managed_file = managed_file(managed_dir);
    let managed_hooks = guard_hooks(machine, &managed_file);
    let user_hooks = guard_hooks(machine, &settings_file(machine));
    let managed = !managed_hooks.is_empty();
    let in_shell = |hooks: &[GuardHook]| {
        let mut starts = hooks.iter().map(|(hook, _)| start(hook));
        starts.find(|start| *start != Start::Direct)
    };
    let replace_with = match in_shell(&managed_hooks) {
        Some(start) => Some((start, "glance-guard guard install --managed")),
        None => in_shell(&user_hooks).map(|start| (start, "glance-guard guard install")),
    };
    let settings = match managed {
        true => managed_file,
        false => settings_file(machine),
    };
    let home = machine::canonical(&machine.home);
    let hooks_off = hooks_off::check(&hooks_off::Places {
        cwd,
        home: &home,
        managed: managed_dir,
        user: &surface::claude_config_dir(machine),
        managed_hook: managed,
    });
    let installed = managed_hooks.into_iter().chain(user_hooks).next();
    let (hook, hook_arguments) = match installed {
        Some((hook, (program, arguments))) => {
            // Without a shell nothing expands `~` or `$HOME`.
            let literal = start(&hook) == Start::Direct && program.starts_with(['~', '$']);
            let binary = match literal {
                true => Binary::Missing,
                false => identify(machine, &program, &this_program(machine)),
            };
            (Some((program, binary)), arguments)
        }
        None => (None, Vec::new()),
    };
    Status {
        settings,
        managed,
        hook,
        hook_arguments,
        replace_with,
        hooks_off,
    }
}

/// The guard hook that counts: the managed one, or else the first in the user's settings.
pub(crate) fn installed_hook(machine: &Machine) -> Option<(String, Vec<String>)> {
    installed_hooks(machine).into_iter().next()
}

/// The guard's hooks in the two files `install` writes, the managed one first:
/// each one's program, and what its command passes besides `hook`. Project
/// settings are never read, so a repository cannot change the answer.
pub(crate) fn installed_hooks(machine: &Machine) -> Vec<(String, Vec<String>)> {
    installed_hooks_in(machine, MANAGED_DIR)
}

fn installed_hooks_in(machine: &Machine, managed_dir: &str) -> Vec<(String, Vec<String>)> {
    let mut hooks = hooks_in(machine, &managed_file(managed_dir));
    hooks.extend(hooks_in(machine, &settings_file(machine)));
    hooks
}

/// The guard's hooks in one settings file.
fn hooks_in(machine: &Machine, file: &str) -> Vec<(String, Vec<String>)> {
    let hooks = guard_hooks(machine, file).into_iter();
    hooks.map(|(_, found)| found).collect()
}

/// A hook's entry in a file, with the guard's program and arguments in it.
type GuardHook = (Value, (String, Vec<String>));

fn guard_hooks(machine: &Machine, file: &str) -> Vec<GuardHook> {
    let settings = read_settings(file).ok().flatten();
    let entries = settings
        .as_ref()
        .and_then(|settings| settings.get("hooks")?.get("PreToolUse")?.as_array());
    let hooks = entries
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("hooks")?.as_array())
        .flatten();
    let this = this_program(machine);
    hooks
        .filter_map(|hook| Some((hook.clone(), registered_program(hook, &this)?)))
        .collect()
}

/// Claude Code reads the user's settings from here, and `install` writes them here.
fn settings_file(machine: &Machine) -> String {
    machine::resolve(&surface::claude_config_dir(machine), "settings.json")
}

fn this_program(machine: &Machine) -> String {
    let program = machine.executable.as_deref().unwrap_or_default();
    machine::resolve(&machine.process_dir, program)
}

/// [`this_program`], unless the file there will not last.
///
/// Claude Code lets every call through when the hook's file is gone, and says
/// nothing the owner would notice (ADR-0002).
fn durable_program(machine: &Machine, temp: &Path) -> Result<String, String> {
    let program = this_program(machine);
    // A path that is not Unicode was changed on the way here, so it names no file.
    if !Path::new(&program).is_file() {
        return Err(format!(
            "Refusing to install: cannot tell where this copy of glance-guard is ({program})."
        ));
    }
    let state_dir = machine
        .given_state_dir()
        .map(|dir| format!(" --state-dir {}", quote(dir)));
    let state_dir = state_dir.unwrap_or_default();
    match short_lived_place(&program, temp) {
        None => Ok(program),
        Some(place) => Err(format!(
            "Refusing to install: this copy of glance-guard is running from {place},\n\
             which can be deleted without warning. The hook would be written into your\n\
             settings pointing at a file that later disappears, and the guard would\n\
             stop running without telling you.\n\n\
             Install it durably first, then install the hook:\n\n\
             \x20 cargo install glance-guard --locked\n\
             \x20 glance-guard guard install{state_dir}\n\n\
             Or move the binary to a path that will not change, such as\n\
             ~/.local/bin/glance-guard, and run `guard install` from there."
        )),
    }
}

/// What to call the folder `program` is in when its files do not last.
fn short_lived_place(program: &str, temp: &Path) -> Option<&'static str> {
    // Both spellings: on macOS the temporary directory is behind a symlink.
    let temp = temp.to_string_lossy();
    let temps = [Some(temp.to_string()), machine::real_path(&temp)];
    let programs = [Some(program.to_owned()), machine::real_path(program)];
    let under_temp = programs.iter().flatten().any(|program| {
        let mut temps = temps.iter().flatten().filter(|temp| !temp.is_empty());
        temps.any(|temp| Path::new(program).starts_with(temp))
    });
    if under_temp {
        return Some("a temporary directory");
    }
    // Cargo puts this file in a `target` folder, whatever the folder is called.
    let mut dirs = programs
        .iter()
        .flatten()
        .flat_map(|program| Path::new(program).ancestors().skip(1));
    dirs.any(|dir| dir.join("CACHEDIR.TAG").is_file())
        .then_some("a build or cache folder")
}

/// A program's path as an older install wrote it for a shell, which drops `\`.
/// Windows takes `/` too, so two paths are the same when these are.
fn for_shell(program: &str) -> String {
    match cfg!(windows) {
        true => program.replace('\\', "/"),
        false => program.to_owned(),
    }
}

/// The hook's entry. With `args` Claude Code starts the program itself. Without it
/// a shell does, and a variable a project sets can stop that shell first.
///
/// `/` on Windows: a Claude Code too old for `args` hands `command` to Git Bash,
/// which must still find the guard so that it blocks the call.
fn hook_entry(program: &str, state_dir: Option<&str>) -> Value {
    let mut args = vec!["hook"];
    args.extend(state_dir.iter().flat_map(|dir| ["--state-dir", dir]));
    let command = for_shell(program);
    json!({ "type": "command", "command": command, "args": args, "timeout": HOST_HOOK_TIMEOUT_S })
}

/// `word` as one word for a shell.
pub(crate) fn quote(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+:@".contains(c);
    if word.chars().all(plain) {
        return word.to_owned();
    }
    let mut quoted = String::new();
    for c in word.chars() {
        if ESCAPED.contains(&c) {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    format!("\"{quoted}\"")
}

/// What a backslash makes literal between double quotes.
const ESCAPED: [char; 4] = ['"', '\\', '$', '`'];

/// The arguments of a hook that Claude Code starts without a shell.
fn direct_args(hook: &Value) -> Option<&Vec<Value>> {
    hook.get("args")?.as_array()
}

/// The guard's program in a hook's entry, and its other arguments. In a shell's
/// command they end at a redirect or the next command. `None` when it is another tool's hook.
///
/// `this` is the running binary, which the owner may have given another name.
fn registered_program(hook: &Value, this: &str) -> Option<(String, Vec<String>)> {
    let command = hook.get("command")?.as_str()?;
    let is_guard = |program: &str| {
        let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
        let name = name.to_ascii_lowercase();
        ["glance-guard", "glance-guard.exe"].contains(&name.as_str())
            || for_shell(program) == for_shell(this)
    };
    let found = |program: &str, mut arguments: Vec<String>| {
        arguments.remove(hook_position(&arguments)?);
        Some((program.to_owned(), arguments))
    };
    let in_script = |script: &str| {
        let words = words(script);
        let operator = |word: &&String| {
            let word = word.trim_start_matches(|c: char| c.is_ascii_digit());
            word.starts_with(['<', '>', '|', ';', '&'])
        };
        words.iter().enumerate().find_map(|(at, program)| {
            if !is_guard(program) {
                return None;
            }
            let after = words[at + 1..].iter().take_while(|word| !operator(word));
            found(program, after.cloned().collect())
        })
    };
    let args = direct_args(hook);
    match start(hook) {
        Start::NoArgs => in_script(command),
        // Any argument may be the script, as in `bash -lc` or `pwsh -NoProfile -Command`.
        Start::Shell => args?.iter().filter_map(Value::as_str).find_map(in_script),
        // No shell reads these, so no word of them is an operator or another command.
        Start::Direct => {
            let args = args?.iter().map(|arg| arg.as_str().map(str::to_owned));
            found(command, args.collect::<Option<_>>()?).filter(|_| is_guard(command))
        }
    }
}

/// Where `hook` is in the words after the guard's program. Only `--state-dir`
/// may come before it, as the binary reads its arguments. A last `hook` that the
/// flag would take as its path still counts, so the hook refuses the missing path.
pub(crate) fn hook_position(words: &[String]) -> Option<usize> {
    let mut at = 0;
    loop {
        if *words.get(at)? == "hook" {
            return Some(at);
        }
        let (path, taken) = state_dir_flag(&words[at..])?;
        if taken == 2 && path == Some("hook") && at + 2 == words.len() {
            return Some(at + 1);
        }
        at += taken;
    }
}

/// The `--state-dir` flag at the start of `words`, in either spelling: its path,
/// if it has one, and how many words it takes. `None` when it is not the flag.
pub(crate) fn state_dir_flag(words: &[String]) -> Option<(Option<&str>, usize)> {
    let first = words.first()?;
    if first == "--state-dir" {
        return Some((words.get(1).map(String::as_str), 2));
    }
    let joined = first.strip_prefix("--state-dir=")?;
    Some((Some(joined), 1))
}

/// A shell command's words with their quotes taken off. The owner may have put a
/// variable in front of the guard's program or a redirect behind it.
fn words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut rest = command.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '\\' if quote != Some('\'') => {
                let next = rest
                    .next_if(|next| ESCAPED.contains(next) || (quote.is_none() && *next == ' '));
                word.get_or_insert_default().push(next.unwrap_or(c));
            }
            '"' | '\'' if quote.is_none() => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            c if quote == Some(c) => quote = None,
            c if quote.is_none() && c.is_whitespace() => words.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

fn identify(machine: &Machine, program: &str, this: &str) -> Binary {
    if for_shell(program) == for_shell(this) {
        return Binary::This;
    }
    if surface::is_cwd_relative(machine, program) {
        return Binary::Unknown;
    }
    match surface::resolve(machine, program, &machine.process_dir) {
        Err(_) => Binary::Unknown,
        Ok(path) if !Path::new(&path).is_file() => Binary::Missing,
        Ok(path) if machine::real_path(this).is_some_and(|this| this == path) => Binary::This,
        Ok(_) => Binary::Other,
    }
}

/// Takes the guard's hooks out of `entries`, and says how many there were.
fn remove_ours(entries: &mut Vec<Value>, this: &str) -> usize {
    let mut removed = 0;
    entries.retain_mut(|entry| {
        let Some(hooks) = entry.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = hooks.len();
        hooks.retain(|hook| registered_program(hook, this).is_none());
        removed += before - hooks.len();
        // The owner may have added a hook of their own next to the guard's.
        hooks.len() == before || !hooks.is_empty()
    });
    removed
}

/// The list the hook goes in, made when the settings have none.
fn pre_tool_use<'a>(
    settings: &'a mut Map<String, Value>,
    file: &str,
) -> Result<&'a mut Vec<Value>, String> {
    let wrong = |key: &str, kind: &str| {
        format!("{key} in {file} is not {kind}, so the file was not changed.")
    };
    let hooks = settings.entry("hooks").or_insert(Value::Null);
    if hooks.is_null() {
        *hooks = json!({});
    }
    let hooks = hooks.as_object_mut();
    let hooks = hooks.ok_or_else(|| wrong("`hooks`", "an object"))?;
    let entries = hooks.entry("PreToolUse").or_insert(Value::Null);
    if entries.is_null() {
        *entries = json!([]);
    }
    let entries = entries.as_array_mut();
    entries.ok_or_else(|| wrong("`hooks.PreToolUse`", "a list"))
}

/// The settings, or `None` when there are none yet. Anything else that cannot be
/// read in full is an error, because a write would lose it.
fn read_settings(file: &str) -> Result<Option<Map<String, Value>>, String> {
    let bytes = match fs::read(file) {
        Ok(bytes) => bytes,
        // A link to a file that is gone is somebody's setup, and a write would break it.
        Err(error)
            if error.kind() == ErrorKind::NotFound && fs::symlink_metadata(file).is_err() =>
        {
            return Ok(None);
        }
        Err(error) => return Err(format!("Could not read {file}: {error}.")),
    };
    let is_blank = std::str::from_utf8(&bytes).is_ok_and(|text| text::trim(text).is_empty());
    if is_blank {
        return Ok(Some(Map::new()));
    }
    serde_json::from_slice(&bytes).map(Some).map_err(|error| {
        format!(
            "{file} cannot be read as a JSON object ({error}),\n\
             so it was not changed. Fix the file, then run this again."
        )
    })
}

/// Only the owner can read the guard's state.
fn make_state_dir(dir: &str) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Replaces the settings file in one step, so that a crash leaves the old one or the new one.
fn write_whole(file: &str, settings: Map<String, Value>) -> io::Result<()> {
    let text = serde_json::to_string_pretty(&Value::Object(settings))? + "\n";
    // Replacing a link would cut the file off from the dotfiles it lives in.
    let target = machine::real_path(file).unwrap_or_else(|| file.to_owned());
    let old = fs::metadata(&target).ok();
    if old.as_ref().is_some_and(|old| old.permissions().readonly()) {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "it is read-only",
        ));
    }
    let draft = format!("{target}.glance-{}.tmp", std::process::id());
    let written = write_draft(&draft, &text, old).and_then(|()| fs::rename(&draft, &target));
    if written.is_err() {
        let _ = fs::remove_file(&draft);
    }
    written
}

/// Writes `text` to a new file that has the old one's owner and permissions.
fn write_draft(draft: &str, text: &str, old: Option<fs::Metadata>) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    // Settings can hold keys, so nobody else may read the draft either.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(draft)?;
    file.write_all(text.as_bytes())?;
    if let Some(old) = old {
        // Under `sudo` the file would otherwise end up as root's.
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, fchown};
            let _ = fchown(&file, Some(old.uid()), Some(old.gid()));
        }
        file.set_permissions(old.permissions())?;
    }
    file.sync_all()
}

#[cfg(test)]
mod tests;
