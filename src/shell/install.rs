//! Installs: which packages a command brings onto this machine, by name.
//!
//! What is not a registry name, such as a path or a git URL, is left out. No
//! registry can be asked about one, and asking would give a false block.

use super::invocation::name;
use super::words::{strip_quotes, without_quotes};
use crate::text::trim;
use std::borrow::Cow;
use std::iter::Peekable;
use std::slice::Iter;

/// One command that installs packages, or runs one that may not be installed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Install {
    /// The program, such as `npm`, `pip3` or `npx`. `python3 -m pip` is `pip`.
    pub(crate) manager: String,
    /// The subcommand, empty for `npx` and its like and for a bare `yarn`.
    pub(crate) subcommand: String,
    /// Without their versions. Empty when it installs what a manifest pins.
    pub(crate) packages: Vec<String>,
    /// The files `-r` names.
    pub(crate) requirement_files: Vec<String>,
    /// A `-r` names a URL, so a list of any names at all comes from there.
    pub(crate) remote_requirement: bool,
    /// It installs from a URL or a repository, which no registry vouches for.
    pub(crate) remote_source: bool,
    /// `xargs` runs it, so the packages can come from the input and not from the text.
    pub(crate) from_xargs: bool,
    /// `--prefix app` and the like: a JavaScript package manager works there.
    pub(crate) dir: Option<String>,
    /// `npm i -g`, which reads no manifest.
    pub(crate) global: bool,
    /// The Python projects on this machine it installs, as in `pip install -e ./app[dev]`.
    pub(crate) projects: Vec<String>,
}

pub(crate) fn is_installer(program: &str) -> bool {
    install_subcommands(program).is_some()
}

/// The subcommands that install by name. `None` for any other program, so
/// `npm run build` is no install.
fn install_subcommands(program: &str) -> Option<&'static [&'static str]> {
    Some(match program {
        "npm" | "pnpm" => &["install", "i", "add", "ci", "create", "dlx", "exec"],
        "yarn" => &["install", "add", "create", "dlx", "exec"],
        "bun" => &["install", "i", "add", "create", "x"],
        "uv" => &["install", "add", "pip", "tool", "run"],
        "poetry" | "pdm" => &["add"],
        "cargo" => &["add", "install"],
        "go" => &["get", "install"],
        "pipx" => &["install", "run"],
        "pip" | "pip3" | "gem" | "apt" | "apt-get" | "brew" | "dnf" | "yum" => &["install"],
        // They take the package first and have no subcommand.
        "npx" | "pnpx" | "bunx" | "uvx" => &[],
        _ => return None,
    })
}

/// The flags before a JavaScript package manager's subcommand whose value is always skipped,
/// even one named like a subcommand, as in `npm --prefix i i x`. Any other flag's value is
/// skipped only when it is no subcommand. To pnpm, `-w` and `--workspace` take none.
fn before_subcommand(program: &str) -> &'static [&'static str] {
    match program {
        "npm" => &["--prefix", "-C", "--registry", "--workspace", "-w"],
        "pnpm" => &["--dir", "-C", "--registry", "--filter", "-F"],
        "yarn" => &["--cwd", "--registry"],
        "bun" => &["--cwd"],
        _ => &[],
    }
}

/// What npm's other names for a subcommand stand for, as `ins` for `install`.
fn alias<'a>(program: &str, subcommand: &'a str) -> &'a str {
    if program != "npm" {
        return subcommand;
    }
    match subcommand {
        "in" | "ins" | "inst" | "it" | "install-test" => "install",
        "x" => "exec",
        "init" => "create",
        "cit" | "install-ci-test" | "clean-install" => "ci",
        other => other,
    }
}

/// Flags whose next word is a value, not a package.
const VALUED_FLAGS: [&str; 25] = [
    "--registry",
    "--prefix",
    "--cwd",
    "-C",
    "--workspace",
    "-w",
    "--filter",
    "-F",
    "--index-url",
    "-i",
    "--extra-index-url",
    "--find-links",
    "-f",
    "--target",
    "-t",
    "--constraint",
    "-c",
    "--python",
    "-p",
    "--platform",
    "--group",
    "-G",
    "--optional",
    "-E",
    "--extras",
];

/// Flags before the package that runs. Any other, unless it has a `=`, makes every word
/// after it count. So a list has only those that all of its programs read in one way.
const SWITCHES: &str = "--yes -y --no --no-install --quiet -q --silent -s --verbose -v --offline \
    --prefer-offline --prefer-online --ignore-scripts --legacy-peer-deps --ignore-existing";
const PYTHON_SWITCHES: &str = "--native-tls --isolated --refresh --upgrade -U -n";
const PYTHON_VALUES: &str = "--python -p --index --default-index --index-url -i --extra-index-url \
    --find-links --constraints -c --directory --project --env-file --color --pip-args \
    --with-requirements --with-editable --prerelease --index-strategy";
const NPM_VALUES: &str = "--registry --prefix --workspace -w -C";

type Words<'a> = Peekable<Iter<'a, String>>;

/// The installs `program` does when run with `args`. The package that one runs can be an
/// installer too, as in `npx npm@10 i x`, and then the words after it are its own.
/// `from_xargs`: `xargs` runs it.
pub(super) fn read(program: &str, args: &[String], from_xargs: bool) -> Vec<Install> {
    let mut installs = Vec::new();
    let mut words = args.iter().peekable();
    let mut next = Some(program.to_owned());
    while let Some(mut program) = next {
        if is_interpreter(&program) {
            let Some(module) = python_module(&mut words) else {
                break;
            };
            program = module;
        }
        let Some((install, runs)) = read_one(&program, &mut words) else {
            break;
        };
        installs.push(Install {
            from_xargs,
            ..install
        });
        next = runs;
    }
    installs
}

/// `python3`, `python3.12` or `py`.
fn is_interpreter(program: &str) -> bool {
    program == "py" || program.strip_prefix("python").is_some_and(is_version)
}

fn is_version(text: &str) -> bool {
    text.bytes().all(|b| b == b'.' || b.is_ascii_digit())
}

/// The `pip` of `python3 -m pip`, `-mpip` and `-Im pip`.
fn python_module(words: &mut Words) -> Option<String> {
    loop {
        let letters = words.next()?.strip_prefix('-')?;
        match letters.split_once('m') {
            Some((before, module)) if !before.contains(['W', 'X', 'c']) => {
                return match module {
                    "" => words.next().cloned(),
                    attached => Some(attached.to_owned()),
                };
            }
            _ if matches!(letters, "W" | "X") => drop(words.next()),
            _ => {}
        }
    }
}

/// The install, and the name of the program it runs.
fn read_one(program: &str, words: &mut Words) -> Option<(Install, Option<String>)> {
    // `npm.exe` and `npm.cmd` on Windows.
    let lower = program.to_ascii_lowercase();
    let program = [".exe", ".cmd"]
        .iter()
        .find_map(|suffix| lower.strip_suffix(suffix))
        .unwrap_or(&lower);
    // `pip3.12` is `pip`. `pip3` keeps its name.
    let versioned = program != "pip3" && program.strip_prefix("pip").is_some_and(is_version);
    let program = if versioned { "pip" } else { program };
    let subcommands = install_subcommands(program)?;
    let mut install = Install {
        manager: program.to_owned(),
        ..Install::default()
    };
    let all = words.clone();
    if !subcommands.is_empty() {
        // With no subcommand it installs from the lockfile, as a bare `yarn` does. A
        // flag before it can take a value, as in `npm --prefix d i x`.
        let mut subcommand = "";
        let (mut after_flag, mut took_value) = (false, false);
        while let Some(word) = words.next() {
            if !word.starts_with('-') {
                let named = alias(program, word);
                // An unlisted flag's value, as in `apt-get -o a=b install x`.
                if after_flag && !subcommands.contains(&named) {
                    (after_flag, took_value) = (false, true);
                    continue;
                }
                subcommand = named;
                break;
            }
            // `--flag=value` is the program's syntax, not the shell's: the parser hands it over
            // as one word.
            after_flag = !word.contains('=');
            if before_subcommand(program).contains(&word.as_str()) {
                words.next();
                after_flag = false;
            }
        }
        if subcommand.is_empty() {
            read_place(&mut install, all);
            // The word taken for a value was the subcommand, as in `yarn -s build`.
            return (!took_value).then_some((install, None));
        }
        if !subcommands.contains(&subcommand) {
            return None;
        }
        install.subcommand = subcommand.to_owned();
        // `uv pip install x` and `uv tool install x`.
        if matches!(subcommand, "pip" | "tool") && words.next_if_eq(&"install").is_some() {
            install.subcommand = "pip install".to_owned();
        } else if subcommand == "tool" && words.next_if_eq(&"run").is_some() {
            install.subcommand = "tool run".to_owned();
        }
    }
    match &*install.subcommand {
        // It installs only what the lockfile pins.
        "ci" => {}
        "" | "exec" | "dlx" | "x" | "create" | "run" | "tool run" => {
            let runs = read_run(&mut install, words);
            return Some((install, runs));
        }
        _ => {
            read_place(&mut install, all);
            read_names(&mut install, words);
        }
    }
    Some((install, None))
}

/// Where an install of `words` works. Not for a program that runs another, as `npx` does:
/// each one in a chain would read all the words after it.
fn read_place(install: &mut Install, mut words: Words) {
    if !is_javascript(&install.manager) {
        return;
    }
    while let Some(word) = words.next().filter(|word| *word != "--") {
        let (flag, attached) = match word.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (word.as_str(), None),
        };
        match flag {
            // To pnpm, `-C` and `--dir` are one flag. bun and yarn have `--cwd`.
            "--prefix" | "-C" | "--dir" | "--cwd" => {
                let value = attached.or_else(|| words.next().map(String::as_str));
                install.dir = value.map(str::to_owned);
            }
            "-g" | "--global" => install.global = attached != Some("false"),
            _ => {}
        }
    }
}

/// Short switches with `-r` as the last one, as in `pip install -Ur dev.txt`.
fn ends_in_requirement(word: &str) -> bool {
    let switches = word
        .strip_prefix('-')
        .and_then(|word| word.strip_suffix('r'));
    switches.is_some_and(|all| !all.is_empty() && all.chars().all(|one| "UqvI".contains(one)))
}

/// The packages of `npm i a b`.
fn read_names(install: &mut Install, words: &mut Words) {
    while let Some(word) = words.next() {
        let requirement = match word.strip_prefix("--requirement=") {
            Some(file) => Some(file),
            None if matches!(word.as_str(), "-r" | "--requirement")
                || (is_python(&install.manager) && ends_in_requirement(word)) =>
            {
                match words.next() {
                    Some(file) => Some(file.as_str()),
                    None => break,
                }
            }
            // `-rdev.txt`.
            None if is_python(&install.manager) && !word.starts_with("--") => {
                word.strip_prefix("-r")
            }
            None => None,
        };
        // To pip its value is a path, and to poetry and uv's `add` it is a switch.
        let is_editable = matches!(word.as_str(), "-e" | "--editable")
            && matches!(&*install.subcommand, "install" | "pip install")
            && is_python(&install.manager);
        if let Some(file) = requirement {
            install.add_requirement(file);
        } else if let Some(project) = words.next_if(|_| is_editable) {
            match is_remote(project, &install.manager) {
                true => install.remote_source = true,
                false => install.projects.push(without_quotes(project).to_owned()),
            }
        } else if word.starts_with('-') {
            // `--git=https://…`, `--editable=git+https://…` and uv's `--with=git+…`.
            let names_source = |flag: &str| match flag {
                "--git" => true,
                "--with" | "-w" | "--from" => is_python(&install.manager),
                _ => false,
            };
            match word.split_once('=') {
                Some(("--editable", value)) => install.add(value),
                Some((flag, value)) if names_source(flag) && is_remote(value, &install.manager) => {
                    install.remote_source = true;
                }
                _ if VALUED_FLAGS.contains(&word.as_str()) => drop(words.next()),
                _ => {}
            }
        } else {
            install.add(word);
        }
    }
}

/// The package of `npx -y a b`, and the command it runs. The words after that are its own,
/// unless its subcommand is not `run`, as with `npm exec`, and they can be an install too.
/// Then every word counts.
fn read_run(install: &mut Install, words: &mut Words) -> Option<String> {
    let program = install.manager.clone();
    let mut named_by_flag = false;
    // Whether the next bare word is the command. If not, each word can be the package.
    let mut sure = true;
    // `uv run` runs a file or a project's command, and installs only what `--with` names.
    let runs_local = program == "uv" && install.subcommand == "run";
    let rest_can_install = !matches!(&*install.subcommand, "" | "run");
    let is_plain = |word: &str| !has_operator(word) && !(rest_can_install && names_installer(word));
    while let Some(word) = words.next() {
        if word == "--" {
            continue;
        }
        sure &= is_plain(word);
        if !word.starts_with('-') {
            // `pipx run x.py` runs a file.
            if program == "pipx" && word.ends_with(".py") {
                return None;
            }
            if is_redirect(word) {
                // The next word can be its file.
                sure = false;
                continue;
            }
            // `npx`, `bunx`, `uvx`, `pipx run` and `uv run` take no flags after the command,
            // and the caller reads on when that is an installer.
            let is_plain_run = !names_installer(word) && are_arguments(words);
            sure &= !rest_can_install || is_plain_run;
            if is_remote(word, &program) {
                install.remote_source = true;
                continue;
            }
            // What `uv run` runs is no package. Past a flag it does not list, an installer is
            // still the command, as in `uv run --frozen /usr/bin/npm i x`. The word is a path
            // the parser has already unquoted, not shell.
            if runs_local {
                if sure || names_installer(word) {
                    return Some(name(word).to_owned());
                }
                continue;
            }
            let Some(name) = package_name(word, &program) else {
                continue;
            };
            // `uvx python` only runs Python. `py` is a package.
            let interpreter =
                matches!(program.as_str(), "uv" | "uvx") && name != "py" && is_interpreter(&name);
            if !(sure && (named_by_flag || interpreter)) {
                install.packages.push(name.clone());
            }
            if sure {
                return Some(name);
            }
        }
        let (flag, attached) = match word.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (word.as_str(), None),
        };
        let python = is_python(&program);
        let names_package = match flag {
            "--from" | "--spec" => python,
            "--package" => !python,
            // `npm exec` and `pnpm dlx` read it in another way.
            "-p" => matches!(program.as_str(), "npx" | "yarn" | "bun" | "bunx"),
            _ => false,
        };
        let names_extra = python && matches!(flag, "--with" | "-w");
        let values = match program.as_str() {
            _ if python => PYTHON_VALUES,
            "npm" | "npx" => NPM_VALUES,
            // To pnpm, `-w` is a switch.
            _ => "--registry",
        };
        let has_value = names_package || names_extra || listed(values, flag);
        // npm gives some of these a value, as uv does `--no-binary-package`.
        let is_bun_switch = flag == "--bun" && matches!(program.as_str(), "bun" | "bunx");
        let is_python_switch = python
            && (listed(PYTHON_SWITCHES, flag)
                || (flag.starts_with("--no-") && !flag.ends_with("-package")));
        if !has_value && (is_python_switch || is_bun_switch || listed(SWITCHES, flag)) {
            // npm takes a `true` after a switch.
            let value = |next: &&String| matches!(next.as_str(), "true" | "false" | "null");
            sure &= !words.peek().is_some_and(value);
            continue;
        }
        // npm does not take a flag for a value.
        let is_value = |next: &&String| !next.starts_with('-') && !is_redirect(next);
        let next = words.next_if(|next| has_value && attached.is_none() && is_value(next));
        let Some(value) = attached.or(next.map(String::as_str)) else {
            sure = false;
            continue;
        };
        sure &= is_plain(value);
        if names_package {
            let before = install.packages.len();
            install.add(value);
            // `npm create` runs its first word all the same. After a URL the command counts,
            // as the only name there is to check.
            // No Python package has a `/` in its name, or is called `x.whl`.
            let is_path =
                value.starts_with(['.', '~']) || value.contains('/') || value.ends_with(".whl");
            let is_local = python && is_path && !value.contains(':');
            let added = is_local || install.packages.len() > before;
            named_by_flag |= added && sure && install.subcommand != "create";
        } else if names_extra && is_remote(value, &program) {
            install.remote_source = true;
        } else if python && flag == "--with-requirements" {
            install.add_requirement(value);
        } else if names_extra && !value.contains(':') {
            // The commas of a URL would separate nothing.
            let names = without_extras(value);
            names.split(',').for_each(|name| install.add(name));
        } else if !sure && !runs_local {
            install.add(value);
        }
    }
    None
}

/// Whether `words`, after the command that runs, are nothing but its arguments. No list
/// of installers is complete, but most need a verb and a package after their name. So two
/// words can be an install, whatever the command is called.
fn are_arguments(words: &Words) -> bool {
    let mut words = words.clone();
    let mut bare = 0;
    while let Some(word) = words.next() {
        // A last `&` only sends the command to the background.
        if word == "&" && words.peek().is_none() {
            break;
        }
        let is_flag = word.starts_with('-');
        bare += usize::from(!is_flag && word != "--" && !is_redirect(word));
        let names_package = is_flag && word.to_ascii_lowercase().contains("package");
        if bare > 1 || has_operator(word) || names_package || names_installer(word) {
            return false;
        }
    }
    true
}

/// A part of `word` can start another command, as the `&` in `a&npm` and the `$(` in
/// `$(npm`. `2>&1` cannot.
fn has_operator(word: &str) -> bool {
    let target = word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '>' || c == '<');
    let to_descriptor = target.strip_prefix('&').is_some_and(|descriptor| {
        is_redirect(word) && !word.starts_with('&') && is_descriptor(descriptor)
    });
    // `&>out` sends both outputs to a file.
    let word = word.strip_prefix("&>").unwrap_or(word);
    !to_descriptor && word.contains(['&', '`', '(', ';', '|', '\n'])
}

fn is_descriptor(text: &str) -> bool {
    text == "-" || (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
}

/// A part of `word` is an installer, as in `npm@10`, `/usr/bin/npm.cmd` or `-mpip`.
fn names_installer(word: &str) -> bool {
    let word = strip_quotes(word).to_ascii_lowercase();
    let mut parts = word.split(|c: char| !c.is_ascii_alphanumeric());
    word.contains("easy_install")
        || parts.any(|part| {
            let name = part.trim_end_matches(|c: char| c.is_ascii_digit());
            matches!(name, "python" | "pypy" | "pnpx" | "pnx" | "yarnpkg")
                || (word.starts_with('-') && name.ends_with("mpip"))
                || install_subcommands(name).is_some()
        })
}

impl Install {
    fn add(&mut self, word: &str) {
        if is_remote(word, &self.manager) {
            self.remote_source = true;
        } else if is_python(&self.manager) && is_directory(word) {
            self.projects.push(without_quotes(word).to_owned());
        } else {
            self.packages.extend(package_name(word, &self.manager));
        }
    }

    /// A file of requirements, which can name any package at all when it is a URL. A URL is
    /// not shell, so a string test reads it.
    fn add_requirement(&mut self, file: &str) {
        if scheme_end(file).is_some_and(|rest| rest.starts_with("//")) {
            self.remote_requirement = true;
        } else {
            self.requirement_files.push(file.to_owned());
        }
    }
}

/// pip takes a word with a `/` for a path, and `.` for the current directory.
fn is_directory(word: &str) -> bool {
    let word = without_quotes(word);
    let is_file = [".whl", ".zip", ".gz"]
        .iter()
        .any(|end| word.ends_with(end));
    !is_file && (word.starts_with(['.', '~']) || word.contains('/'))
}

/// `>`, `2>&1` and the like, with or without a file.
fn is_redirect(word: &str) -> bool {
    let operator = word.trim_start_matches(|c: char| c == '&' || c.is_ascii_digit());
    operator.starts_with(['<', '>'])
}

fn listed(flags: &str, flag: &str) -> bool {
    flags.split_ascii_whitespace().any(|one| one == flag)
}

fn is_javascript(program: &str) -> bool {
    matches!(program, "npm" | "pnpm" | "yarn" | "bun" | "npx" | "bunx")
}

fn is_python(program: &str) -> bool {
    matches!(
        program,
        "pip" | "pip3" | "pipx" | "uv" | "uvx" | "poetry" | "pdm"
    )
}

/// What follows the `:` of a word that starts with a URL scheme.
fn scheme_end(word: &str) -> Option<&str> {
    let (scheme, rest) = word.split_once(':')?;
    let rest_of_scheme = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-');
    let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic());
    (named && scheme.bytes().all(rest_of_scheme)).then_some(rest)
}

/// `word` names a URL or a repository: `git+https://…`, `git@host:…`, `github:owner/repo`,
/// or to the JavaScript managers a bare `owner/repo`. A Go module is named by its URL.
fn is_remote(word: &str, program: &str) -> bool {
    let word = trim(without_quotes(word));
    if program == "go" {
        return false;
    }
    if word.starts_with("git@") {
        return true;
    }
    // An alias to one, as in `lodash@github:o/r`.
    if let Some((name, spec)) = word.rsplit_once('@')
        && !name.is_empty()
        && !name.ends_with('/')
        && spec.contains(':')
    {
        return is_remote(spec, program);
    }
    // A URL, or a scheme of a code host. Any other scheme is local or a registry's:
    // `file:../x`, `C:/x`, `npm:@s/x`, `x@workspace:*`.
    if let Some((scheme, rest)) = word.split_once(':')
        && !scheme.contains('/')
    {
        let url = rest.starts_with("//") && !scheme.ends_with("file");
        let scheme = scheme.to_ascii_lowercase();
        return url || matches!(&*scheme, "github" | "gitlab" | "bitbucket" | "gist");
    }
    is_javascript(program)
        && word.split_once('/').is_some_and(|(owner, repo)| {
            !owner.is_empty()
                && !word.starts_with(['.', '~', '@', '/'])
                && !repo.contains('/')
                && !word.ends_with(".tgz")
                && !word.ends_with(".tar.gz")
        })
}

/// The registry name in `word`, without its version.
fn package_name(word: &str, program: &str) -> Option<String> {
    // A Go module's name has slashes. Elsewhere one means a path or a URL.
    let go = program == "go";
    let word = trim(without_quotes(word));
    let archive = |suffix: &&str| {
        let end = word.len().checked_sub(suffix.len());
        let end = end.and_then(|at| word.as_bytes().get(at..));
        end.is_some_and(|end| end.eq_ignore_ascii_case(suffix.as_bytes()))
    };
    // `x@npm:@s/y` installs `@s/y` under the name `x`, and its `/` is no path. A package
    // spec is not shell, so a string split reads it.
    if let Some((alias, spec)) = word.split_once("@npm:")
        && !alias.is_empty()
        && is_javascript(program)
    {
        return package_name(spec, program);
    }
    if word.starts_with(['.', '~', '/'])
        || (word.contains('/') && !word.starts_with('@') && !go)
        || scheme_end(word).is_some()
        || [".tgz", ".tar.gz", ".whl", ".zip", ".gem"]
            .iter()
            .any(archive)
    {
        return None;
    }
    let name = if is_python(program) && !word.starts_with('@') {
        let marker = word.split(';').next().unwrap_or_default();
        let mut name = without_extras(marker);
        let end = name.find(['=', '<', '>', '!', '~', ' ', '@']);
        name.truncate(end.unwrap_or(name.len()));
        Cow::Owned(name)
    } else {
        // The first `@` of a scoped name is part of it.
        let scope = usize::from(word.starts_with('@'));
        let version = word[scope..].find('@').map(|at| at + scope);
        Cow::Borrowed(&word[..version.unwrap_or(word.len())])
    };
    let name = trim(&name);
    let allowed = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-');
    let part =
        |part: &str| !part.is_empty() && part.bytes().all(|b| allowed(b) || (go && b == b'~'));
    let unscoped = match name.strip_prefix('@') {
        Some(rest) if !go => rest,
        _ => name,
    };
    let valid = unscoped.split('/').all(part) && (go || unscoped.split('/').count() <= 2);
    if !valid {
        return None;
    }
    // A name of many thousands of characters is slow to check. npm allows 214. With the
    // `…`, what is left is never the name of a package in the project.
    Some(match name.get(..214) {
        Some(cut) if cut != name => format!("{cut}…"),
        _ => name.to_owned(),
    })
}

/// `requests[socks]` without its `[socks]`.
fn without_extras(word: &str) -> String {
    let mut out = String::new();
    let mut rest = word;
    while let Some((before, extras)) = rest.split_once('[') {
        let Some((_, after)) = extras.split_once(']') else {
            break;
        };
        out.push_str(before);
        rest = after;
    }
    out + rest
}

#[cfg(test)]
mod tests;
