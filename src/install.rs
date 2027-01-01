//! What every harness's installer and its part of `guard status` share: the guard's
//! own program, the words of the hook command a harness runs and what is wrong with
//! it, and settings files written whole.
//!
//! A settings file is the owner's. Every key and hook the guard did not write
//! stays, a file it cannot read is never written, and a write is whole or does
//! not happen. An `Err` is a message for the owner.

use crate::machine::{self, Machine, StateDirFrom};
use crate::{surface, text};
use serde_json::{Map, Value};
use std::borrow::Cow;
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

/// How a harness starts a hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Start {
    /// It has no `args`, so the harness hands its `command` to a shell.
    NoArgs,
    /// Its `command` is a shell, which runs the guard from its `args`.
    Shell,
    /// The harness starts the program in `command` itself.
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

pub(crate) fn start(hook: &Value) -> Start {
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
    /// Where it is depends on the `PATH` or the directory the harness has.
    Unknown,
}

pub(crate) fn this_program(machine: &Machine) -> String {
    let program = machine.executable.as_deref().unwrap_or_default();
    machine::resolve(&machine.process_dir, program)
}

/// [`this_program`], unless the file there will not last.
///
/// A harness lets every call through when the hook's file is gone, and says nothing
/// the owner would notice (ADR-0002).
pub(crate) fn durable_program(machine: &Machine) -> Result<String, String> {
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
    match short_lived_place(&program, Path::new(&machine.temp_dir)) {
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
    let real = machine::real_path(program).filter(|real| real != program);
    let programs = [Some(program.to_owned()), real];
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
pub(crate) fn for_shell(program: &str) -> String {
    match cfg!(windows) {
        true => program.replace('\\', "/"),
        false => program.to_owned(),
    }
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

/// The arguments of a hook that the harness starts without a shell.
fn direct_args(hook: &Value) -> Option<&Vec<Value>> {
    hook.get("args")?.as_array()
}

/// The guard's program in a hook's entry, and its other arguments. In a shell's
/// command they end at a redirect or the next command. `None` when it is another tool's hook.
///
/// `this` is the running binary, which the owner may have given another name.
pub(crate) fn registered_program(hook: &Value, this: &str) -> Option<(String, Vec<String>)> {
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

/// The state directory in what the hook's command passes besides `hook`, or what
/// in it the hook cannot take.
pub(crate) fn hook_state_dir(arguments: Vec<String>) -> Result<Option<String>, String> {
    let no_path = |_| "--state-dir without a <path>".to_owned();
    let (state_dir, rest) = take_state_dir(arguments).map_err(no_path)?;
    match rest.first() {
        Some(extra) => Err(format!("{extra}, which the hook does not take")),
        None => Ok(state_dir),
    }
}

/// The state directory a hook command names, even one the hook cannot run.
pub(crate) fn named_state_dir(arguments: &[String]) -> Option<String> {
    take_state_dir(arguments.to_vec()).ok()?.0
}

/// The command that rewrites a broken hook command, and what it does to the state.
pub(crate) struct ReinstallHint {
    pub(crate) command: String,
    pub(crate) effect: &'static str,
    /// The folder the broken command names, which `command` keeps.
    pub(crate) state_dir: Option<String>,
}

/// How to fix a broken hook command with these arguments, keeping the folder it names.
pub(crate) fn reinstall_hint(arguments: &[String]) -> ReinstallHint {
    let state_dir = named_state_dir(arguments);
    let (command, effect) = match &state_dir {
        Some(dir) => (
            format!("glance-guard guard install --state-dir {}", quote(dir)),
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
pub(crate) fn take_state_dir(args: Vec<String>) -> Result<(Option<String>, Vec<String>), String> {
    let mut state_dir = None;
    let mut rest = Vec::new();
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        let Some((path, taken)) = state_dir_flag(&args[at..]) else {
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
                // Outside quotes, `'\''` is how sh writes a `'` in a quoted word.
                let bare = |next: &char| quote.is_none() && [' ', '\''].contains(next);
                let next = rest.next_if(|next| ESCAPED.contains(next) || bare(next));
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

pub(crate) fn identify(machine: &Machine, program: &str, this: &str) -> Binary {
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

/// What a harness's guard hook runs, for `guard status`. `title` is the harness's.
pub(crate) fn hook_runs(machine: &Machine, hook: &Option<(String, Binary)>, title: &str) -> String {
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
                "{program} (not checked: its place depends on {title}'s own directory and PATH)"
            )
        }
    }
}

/// The settings, or `None` when there are none yet. Anything else that cannot be
/// read in full is an error, because a write would lose it.
pub(crate) fn read_settings(file: &str) -> Result<Option<Map<String, Value>>, String> {
    Ok(read_settings_bytes(file)?.map(|(_, settings)| settings))
}

/// Settings, and the bytes they were read from.
pub(crate) type ReadSettings = (Vec<u8>, Map<String, Value>);

/// [`read_settings`], with the bytes they were read from.
pub(crate) fn read_settings_bytes(file: &str) -> Result<Option<ReadSettings>, String> {
    read_settings_as(file, |bytes| Cow::Borrowed(bytes))
}

/// [`read_settings_bytes`] for a harness that takes more than JSON. `json` turns the
/// file into the JSON the harness reads.
pub(crate) fn read_settings_as(
    file: &str,
    json: fn(&[u8]) -> Cow<'_, [u8]>,
) -> Result<Option<ReadSettings>, String> {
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
    let settings = match is_blank {
        true => Map::new(),
        false => serde_json::from_slice(&json(&bytes)).map_err(|error| {
            format!(
                "{file} cannot be read as a JSON object ({error}),\n\
                 so it was not changed. Fix the file, then run this again."
            )
        })?,
    };
    Ok(Some((bytes, settings)))
}

/// The list of hooks for `event` in a settings file, made when there is none.
pub(crate) fn hook_list<'a>(
    settings: &'a mut Map<String, Value>,
    event: &str,
    file: &str,
) -> Result<&'a mut Vec<Value>, String> {
    let wrong = |key: &str, kind: &str| {
        format!("{key} in {file} is not {kind}, so the file was not changed.")
    };
    let hooks = settings.entry("hooks").or_insert(Value::Null);
    if hooks.is_null() {
        *hooks = serde_json::json!({});
    }
    let hooks = hooks.as_object_mut();
    let hooks = hooks.ok_or_else(|| wrong("`hooks`", "an object"))?;
    let entries = hooks.entry(event).or_insert(Value::Null);
    if entries.is_null() {
        *entries = serde_json::json!([]);
    }
    let entries = entries.as_array_mut();
    entries.ok_or_else(|| wrong(&format!("`hooks.{event}`"), "a list"))
}

/// Writes a user's settings file whole, after a backup of `read`, the bytes the
/// settings came from, and makes the state directory the hook will need. Returns
/// the backup's path.
pub(crate) fn save(
    machine: &Machine,
    file: &str,
    read: Option<Vec<u8>>,
    text: &str,
) -> Result<Option<String>, String> {
    let failed = |error| format!("Could not write {file}: {error}. It was not changed.");
    if let Some(dir) = Path::new(file).parent() {
        fs::create_dir_all(dir).map_err(failed)?;
    }
    make_state_dir(&machine.glance_home).map_err(failed)?;
    let backup = back_up_settings(machine, file, read).map_err(failed)?;
    write_whole(file, text).map_err(failed)?;
    Ok(backup)
}

/// Keeps a copy of a harness's settings file, such as `settings.json` or `hooks.json`,
/// next to it before the guard writes it, and returns the copy's path. `old` is what the
/// file holds now, or `None` when there is no file yet.
fn back_up_settings(
    machine: &Machine,
    file: &str,
    old: Option<Vec<u8>>,
) -> io::Result<Option<String>> {
    let Some(bytes) = old else { return Ok(None) };
    let copy = format!("{file}.glance-backup-{}", machine.now_ms);
    // Settings can hold keys, so only the owner may read the copy.
    machine::write_private(Path::new(&copy), &bytes)?;
    Ok(Some(copy))
}

/// The state directory a hook's command names. A managed hook is every user's, so it
/// names no one's, and a `--state-dir` typed for one is refused.
pub(crate) fn hook_command_state_dir(
    machine: &Machine,
    managed: bool,
) -> Result<Option<&str>, String> {
    if managed && machine.state_dir_from == Some(StateDirFrom::Flag) {
        return Err(
            "A managed hook runs for every user of this machine, and each keeps their \
             state in their own ~/.glance, so --managed does not take --state-dir."
                .to_owned(),
        );
    }
    Ok(machine.given_state_dir().filter(|_| !managed))
}

/// [`save`] for a file that every user of the machine reads. It makes no state
/// directory: under `sudo` that would be root's.
pub(crate) fn save_managed_settings(
    machine: &Machine,
    file: &str,
    read: Option<Vec<u8>>,
    text: &str,
) -> Result<Option<String>, String> {
    let failed = |error: io::Error| {
        let hint = admin_rights_hint(machine, &error);
        format!("Could not write {file}: {error}. It was not changed.{hint}")
    };
    // Made one by one, so that each new folder can be opened to its readers.
    let dirs: Vec<&Path> = Path::new(file).ancestors().skip(1).collect();
    for dir in dirs.into_iter().rev().filter(|dir| !dir.exists()) {
        fs::create_dir(dir).map_err(failed)?;
        make_readable_by_all(dir, 0o755).map_err(failed)?;
    }
    // An administrator's own file keeps the permissions they gave it.
    let is_new_file = read.is_none();
    let backup = back_up_settings(machine, file, read).map_err(failed)?;
    write_whole(file, text).map_err(failed)?;
    if is_new_file {
        make_readable_by_all(Path::new(file), 0o644).map_err(failed)?;
    }
    Ok(backup)
}

/// Root writes the managed settings, under any umask, and the harness reads them
/// as the owner.
#[cfg_attr(not(unix), expect(unused_variables, clippy::unnecessary_wraps))]
fn make_readable_by_all(path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

/// How to run this managed command again with the rights the managed folder needs,
/// when `error` is the lack of them.
pub(crate) fn admin_rights_hint(machine: &Machine, error: &io::Error) -> String {
    if error.kind() != ErrorKind::PermissionDenied {
        return String::new();
    }
    match cfg!(windows) {
        true => "\nManaged settings need administrator rights. Run this again from a \
                 terminal you started as administrator."
            .to_owned(),
        false => {
            let typed_arguments = std::env::args_os().skip(1);
            let typed_arguments = typed_arguments.map(|arg| quote(&arg.to_string_lossy()));
            let typed_arguments: Vec<String> = typed_arguments.collect();
            format!(
                "\nManaged settings need administrator rights. Run:\n\n\x20 sudo {} {}",
                quote(&this_program(machine)),
                typed_arguments.join(" ")
            )
        }
    }
}

/// Only the owner can read the guard's state.
fn make_state_dir(dir: &str) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Settings as the text of a file.
pub(crate) fn to_text(settings: Map<String, Value>) -> String {
    format!("{:#}\n", Value::Object(settings))
}

/// Replaces the settings file in one step, so that a crash leaves the old one or the new one.
pub(crate) fn write_whole(file: &str, text: &str) -> io::Result<()> {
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
    let written = write_draft(&draft, text, old).and_then(|()| fs::rename(&draft, &target));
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
