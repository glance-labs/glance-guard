//! The control surface: everything an agent loads as instructions,
//! configuration or automation, and the guard's own files.
//!
//! [`resolve`] finds the file a path names, and [`Surfaces`] says which surface
//! that file is. A path that cannot be resolved gets a [`Risk`] instead, because
//! assuming it is harmless would let a call past the guard. What to do about
//! either is the detectors' business.

mod names;
mod pattern;
mod resolve;
mod risk;

pub(crate) use names::{CURSOR_DIR, CURSOR_MANAGED_DIR, MANAGED_DIR};
pub(crate) use pattern::{glob_surface, with_inert_name};
pub(crate) use resolve::{
    cd_reading, claude_config_dir, is_cwd_relative, is_link, resolve, resolve_from,
};
pub(crate) use risk::{IS_GIT_CONFIG, Risk, name_risk};

use crate::config::DirClass;
use crate::machine::{self, Machine};
use names::{
    CLAUDE_DIR, CODEX_DIR, DEFINITION_DIRS, GIT_DIR, HOME_CONFIG_FILES, HOOKS_DIR, HUSKY_DIR,
    NameKind, RULES_DIR, SCRIPTS, VSCODE_DIR, WINDSURF_DIR, WORKTREES_DIR, below, has_extension,
    is_dot_folder, is_skill_dir, is_under, same, segments,
};
use std::path::Path;

/// A control surface, by what writing to it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Surface {
    /// The guard's own program, the one that is running.
    GuardInstall,
    GuardState,
    Cursor,
    /// Cursor's hooks for every user of the machine.
    CursorManaged,
    /// A file under `.claude/`, or a standing instruction file anywhere.
    AgentDir(DirClass),
    /// `.vscode/settings.json`, which D2 treats as the `settings` class.
    VsCodeSettings,
    /// Codex's `config.toml` or a file in its `rules/`, which D2 treats as the `settings` class.
    CodexSettings,
    /// Git's own hooks, a submodule's or `.husky/`.
    GitHook,
    /// Git runs these only when `core.hooksPath` points there.
    RootHooks,
    HookScript,
    /// A repository's config, or a file that leads to it: the guard trusts its remotes' hosts.
    GitConfig,
    Mcp,
    Skill,
    /// Agent config in the home folder: every session on the machine loads it.
    HomeConfig,
    /// Agent config of another project, which may be the owner's own work.
    OutsideCwd,
    /// On Windows, a path through a link whose target only the running shell knows.
    Link,
}

impl Surface {
    /// What the surface is, in the third person, for a reason's sentence.
    pub(crate) fn describe(self) -> &'static str {
        match self {
            Self::GuardInstall => "the Glance guard's own program",
            Self::GuardState => "the Glance guard's own state directory",
            Self::Cursor => ".cursor/, which controls what the agent may do",
            Self::CursorManaged => {
                "Cursor's hooks for every user of the machine, which run on every matching tool call"
            }
            Self::AgentDir(class) => describe_class(class),
            Self::VsCodeSettings => {
                "VS Code's settings file, which can auto-approve its agent's tools and terminal commands"
            }
            Self::CodexSettings => {
                "Codex's config or rules, which set its approval policy, sandbox and MCP servers, and can let a command run without asking"
            }
            Self::GitHook => {
                "git hooks (.git/hooks, a submodule's, or .husky), which run on the owner's next commit"
            }
            Self::RootHooks => {
                "a project-root hooks/ directory, which git may be configured to run via core.hooksPath"
            }
            Self::HookScript => "a hook script, which runs automatically on agent activity",
            Self::GitConfig => "a repository's git config, which names its remotes",
            Self::Mcp => ".mcp.json, which declares the agent's tools",
            Self::Skill => "a skill file, which the agent loads and follows",
            Self::HomeConfig => {
                "agent config in the home folder, which every session on this machine loads"
            }
            Self::OutsideCwd => {
                "agent config outside the working directory, which another session loads"
            }
            Self::Link => "a Git Bash link, which only the running shell can follow",
        }
    }
}

fn describe_class(class: DirClass) -> &'static str {
    match class {
        DirClass::Settings => {
            "Claude Code's settings file, which sets the agent's permissions and registers its hooks, the Glance guard's among them"
        }
        DirClass::Hooks => "a Claude Code hook, which runs code on every matching tool call",
        DirClass::Instructions => {
            "a standing instruction file, which loads into every later session"
        }
        DirClass::Definitions => {
            "an agent, command, skill or output-style definition, which the agent loads and follows"
        }
        DirClass::Plugins => {
            "a Claude Code plugin, which can bundle hooks, MCP servers and code that runs"
        }
        DirClass::Memory => "Claude Code memory, which loads into later sessions of the project",
        DirClass::Other => "a file under .claude/, the agent's configuration directory",
    }
}

/// The control surfaces as one call sees them: this machine's, from this working directory.
///
/// The folders every path is compared with are resolved once, here.
pub(crate) struct Surfaces<'a> {
    machine: &'a Machine,
    /// As the harness wrote it.
    cwd: &'a str,
    real_cwd: String,
    home: String,
    cursor: String,
    claude: String,
    /// Set only with `CLAUDE_CONFIG_DIR`. `~/.claude` stays a surface beside it,
    /// because the next session may not set it.
    config: Option<String>,
    /// `~/.cursor/worktrees`, where Cursor keeps a checkout of each project.
    cursor_worktrees: String,
    managed: String,
    cursor_managed: String,
    /// The running program, as it was started and with every link resolved.
    executable: Vec<String>,
}

impl<'a> Surfaces<'a> {
    /// `real_cwd` is `cwd` with its symlinks resolved.
    pub(crate) fn new(machine: &'a Machine, cwd: &'a str, real_cwd: &str) -> Self {
        // Resolved like the targets compared with them: on macOS `/tmp` is a
        // link, and any of these folders can be one (stow, chezmoi).
        let real = |path: String| machine::real_path(&path).unwrap_or(path);
        let home = real(machine.home.clone());
        let config = machine.var("CLAUDE_CONFIG_DIR").map(|_| {
            let dir = claude_config_dir(machine);
            resolve(machine, &dir, "/").unwrap_or_else(|_| real(dir))
        });
        let cursor = real(machine::resolve(&home, CURSOR_DIR));
        Self {
            machine,
            cwd,
            real_cwd: real_cwd.to_owned(),
            cursor_worktrees: real(machine::resolve(&cursor, WORKTREES_DIR)),
            cursor,
            claude: real(machine::resolve(&home, CLAUDE_DIR)),
            managed: real(MANAGED_DIR.to_owned()),
            cursor_managed: real(CURSOR_MANAGED_DIR.to_owned()),
            home,
            config,
            executable: (machine.executable.iter())
                .flat_map(|path| [path.clone(), machine::with_links_resolved(path)])
                .collect(),
        }
    }

    /// The surface at `path`, which [`resolve`] returned.
    ///
    /// Where a path sits in its project decides what it is. The working directory
    /// only softens the answer: outside it, the project may be the owner's own work.
    pub(crate) fn at(&self, path: &str) -> Option<Surface> {
        let names = segments(path);
        if (self.executable.iter()).any(|file| below(&names, file).is_some_and(<[_]>::is_empty))
            || names::end_in_guard_program(&names)
        {
            return Some(Surface::GuardInstall);
        }
        if is_link(path) {
            return Some(Surface::Link);
        }
        if is_under(&names, &self.machine.glance_home) {
            return Some(Surface::GuardState);
        }
        if is_under(&names, &self.managed) {
            return Some(Surface::AgentDir(DirClass::Settings));
        }
        if is_under(&names, &self.cursor_managed) {
            return Some(Surface::CursorManaged);
        }
        // A checkout in a home agent folder is a project, so it skips the home rules.
        let checkout = self.below_home_checkout(&names);
        if checkout.is_none() {
            if is_under(&names, &self.cursor) {
                return Some(Surface::Cursor);
            }
            if is_under(&names, &self.claude) || self.in_config_dir(&names) {
                return Some(Surface::AgentDir(self.class(&names)));
            }
        }
        let from_home = below(&names, &self.home).unwrap_or_default();
        if is_home_config_file(from_home) {
            return Some(Surface::HomeConfig);
        }
        let from_cwd = below(&names, &self.real_cwd);
        let in_project = from_cwd
            .is_some_and(|names| names.first().is_none_or(|first| !first.starts_with("..")));
        // Other agents' rules are read last, so any class a path has already wins.
        let instructions = || {
            let base = names.last().copied().unwrap_or_default();
            let by_name =
                names::surface_file(base).is_some_and(|(_, kind)| kind == NameKind::Rules);
            let in_checkout = below_worktree(checkout.unwrap_or(&names));
            (by_name || names::is_one_of(WINDSURF_DIR, in_checkout))
                .then_some(Surface::AgentDir(DirClass::Instructions))
        };
        // After every other rule: a skill's own `.git` is still part of the skill.
        let remotes = || names::is_git_config(&names).then_some(Surface::GitConfig);
        let surface = (self.in_its_project(path, &names, checkout, in_project))
            .or_else(instructions)
            .or_else(remotes)?;
        let home_rules = matches!(from_home, [dir, rules, ..]
            if same(dir, CODEX_DIR) && same(rules, RULES_DIR));
        if home_rules
            || matches!(from_home, [dir, skills, ..] if is_dot_folder(dir) && is_skill_dir(skills))
        {
            return Some(Surface::HomeConfig);
        }
        let is_git = matches!(surface, Surface::GitHook | Surface::GitConfig);
        match in_project || is_git {
            true => Some(surface),
            false => Some(Surface::OutsideCwd),
        }
    }

    /// 0 when `path` is the guard's own program, 1 when it is the folder the program
    /// sits in. A glob in `path` stands for every name it can match.
    pub(crate) fn depth_of_guard(&self, path: &str) -> Option<usize> {
        let path = segments(path);
        let is = |name: &&str, found: &&str| same(name, found) || pattern::glob_fits(name, found);
        let depth = |file: &String| {
            let file = segments(file);
            let holds = path.iter().zip(&file).all(|(name, found)| is(name, found));
            file.len().checked_sub(path.len()).filter(|_| holds)
        };
        self.executable.iter().filter_map(depth).min()
    }

    /// The names below the checkout in `~/.cursor/worktrees/<project>/<name>/`
    /// that holds this path, if one does.
    ///
    /// Only a folder at that depth with a `.git` counts, so everything else there
    /// stays Cursor's config.
    fn below_home_checkout<'p, 'n>(&self, names: &'p [&'n str]) -> Option<&'p [&'n str]> {
        let worktrees = &self.cursor_worktrees;
        let [project, name, rest @ ..] = below(names, worktrees)? else {
            return None;
        };
        let root = Path::new(worktrees).join(project).join(name);
        (!rest.is_empty() && has_git(&root)).then_some(rest)
    }

    /// Is this a file Claude Code reads from `CLAUDE_CONFIG_DIR`?
    ///
    /// When that folder holds home or the project, only the entries Claude Code
    /// reads at its top count, or every write there would be judged.
    fn in_config_dir(&self, path: &[&str]) -> bool {
        let Some(config) = &self.config else {
            return false;
        };
        if !is_under(path, config) {
            return false;
        }
        let holds = |dir: &str| is_under(&segments(dir), config);
        if !holds(&self.home) && !holds(&self.real_cwd) {
            return true;
        }
        let top = below(path, config).and_then(|rest| rest.first());
        top.is_some_and(|top| {
            const READ: [&str; 6] = [
                "settings.json",
                "settings.local.json",
                "claude.md",
                HOOKS_DIR,
                "plugins",
                "rules",
            ];
            let top = top.to_lowercase();
            READ.contains(&top.as_str()) || DEFINITION_DIRS.contains(&top.as_str())
        })
    }

    /// The class of a path under a `.claude/` folder, in home or in a project.
    ///
    /// Every `.claude` in the path is read and the strictest class wins: a project
    /// inside one still has its own `.claude/agents/`. Below the user's own folder
    /// only what is below it counts, because a link can put that folder anywhere.
    fn class(&self, path: &[&str]) -> DirClass {
        let claude = &segments(&self.claude);
        // The deeper folder wins when one holds the other.
        let config = self.config.as_deref().filter(|config| {
            is_under(path, config) && !(is_under(path, &self.claude) && is_under(claude, config))
        });
        let from_home = below(path, config.unwrap_or(&self.claude));
        let names: Vec<&str> = match from_home {
            Some(rest) => [CLAUDE_DIR].iter().chain(rest).copied().collect(),
            None => path.to_vec(),
        };
        let class = strictest_class(below_worktree(&names));
        let from_home: Vec<String> = (from_home.unwrap_or_default().iter().take(4))
            .map(|name| name.to_lowercase())
            .collect();
        let is_memory = matches!(&from_home[..], [projects, _, memory, _]
            if projects == "projects" && memory == "memory");
        match class {
            DirClass::Other if is_memory => DirClass::Memory,
            class => class,
        }
    }

    /// What a path is by where it sits in its project.
    ///
    /// `checkout` holds the names below the home checkout it is in, if any.
    fn in_its_project(
        &self,
        path: &str,
        names: &[&str],
        checkout: Option<&[&str]>,
        in_project: bool,
    ) -> Option<Surface> {
        // An agent folder above a checkout says nothing about the checkout's files.
        let in_checkout = below_worktree(checkout.unwrap_or(names));
        let holds = |dir: &str| in_checkout.iter().any(|name| same(name, dir));
        if holds(CURSOR_DIR) {
            return Some(Surface::Cursor);
        }
        if holds(CLAUDE_DIR) {
            return Some(Surface::AgentDir(self.class(names)));
        }
        // VS Code's settings can auto-approve its agent's tools and terminal commands.
        let vscode_settings = matches!(in_checkout, [.., dir, base]
            if same(dir, VSCODE_DIR) && same(base, "settings.json"));
        if vscode_settings {
            return Some(Surface::VsCodeSettings);
        }
        if is_codex_settings(in_checkout) {
            return Some(Surface::CodexSettings);
        }
        let base = names.last().copied().unwrap_or_default();
        match names::surface_file(base) {
            Some((_, NameKind::Mcp)) => return Some(Surface::Mcp),
            Some((_, NameKind::Instructions)) => {
                return Some(Surface::AgentDir(DirClass::Instructions));
            }
            _ => {}
        }
        if names::kind_in_any_case(base) == Some(NameKind::Skill) {
            return Some(Surface::Skill);
        }
        if names::under_git_hooks(names) || holds(HUSKY_DIR) {
            return Some(Surface::GitHook);
        }
        // A hooks config names the files its agent runs, so it counts as one of them.
        let hooks_config = matches!(in_checkout, [.., dir, base]
            if is_dot_folder(dir) && same(base, "hooks.json"));
        if hooks_config {
            return Some(Surface::HookScript);
        }

        let has_skills = names.iter().any(|name| is_skill_dir(name));
        if !has_skills && !names.iter().any(|name| same(name, HOOKS_DIR)) {
            return None;
        }
        // The parents that exist, nearest first, with how many names each has. A
        // path of 200,000 names has few, and only those can hold a `.git`.
        let found = machine::existing(path).ancestors();
        let parents = found.map(|dir| (dir, segments(&dir.to_string_lossy()).len()));
        let parents = parents.filter(|&(_, at)| at < names.len());
        // Only the repositories: each is asked whether it has a `.git` once.
        let repositories: Vec<_> = parents.filter(|(dir, _)| has_git(dir)).collect();
        // Counted from the repository's root, whatever the working directory is,
        // so one file gets one answer.
        let root = (repositories.iter()).find(|(dir, _)| dir.parent().is_some());
        let from_root = match root {
            Some(&(_, at)) => names.get(at..),
            None if in_project => below(names, &self.real_cwd),
            None => None,
        };
        let from_root = below_worktree(from_root.unwrap_or(names));
        // `hooks/` is the agent's in a dot folder, and git's at the root. In
        // `src/hooks/` it is source, such as React hooks.
        let is_script = has_extension(base, &SCRIPTS);
        match from_root.iter().position(|name| same(name, HOOKS_DIR)) {
            Some(0) if has_extension(base, &["ts", "tsx", "jsx"]) => return None,
            Some(0) if is_script || !base.contains('.') => return Some(Surface::RootHooks),
            // An agent runs any file its hooks config names, whatever the extension.
            Some(at)
                if at > 0 && is_dot_folder(from_root[at - 1]) && !has_extension(base, &["md"]) =>
            {
                return Some(Surface::HookScript);
            }
            _ => {}
        }
        if !has_skills {
            return None;
        }
        // A folder counts as its own parent: `rm -rf skills` removes the skills,
        // and a file named `skills` is not one.
        let file = usize::from(!Path::new(path).is_dir());
        let folders = |names: &[&str]| names.len().saturating_sub(file);
        let is_skills = |name: Option<&&str>| name.is_some_and(|name| is_skill_dir(name));
        let at_root = is_skills(from_root[..folders(from_root)].first());
        // Every repository above counts: a skill is often a clone, and its own
        // `.git` would hide the `skills/` it sits in.
        let mut outer = repositories.iter();
        let in_skills = at_root
            || names::in_dot_folder_skills(&in_checkout[..folders(in_checkout)])
            || outer.any(|&(_, at)| is_skills(names[..folders(names)].get(at)));
        in_skills.then_some(Surface::Skill)
    }
}

/// Is this a script in a `hooks/` folder, at any depth? For a delete only.
///
/// Writing `src/hooks/useAuth.ts` is ordinary work, but deleting a hook script
/// can remove a protection wherever it is.
pub(crate) fn is_hook_script(path: &str) -> bool {
    let names = segments(path);
    let base = names.last().copied().unwrap_or_default();
    names.iter().any(|name| same(name, HOOKS_DIR)) && has_extension(base, &SCRIPTS)
}

/// Is this an agent's config file in home itself, or in one of its dot folders?
///
/// Deeper than that it belongs to a project that lives there. A settings file
/// does not count on its name alone.
fn is_home_config_file(from_home: &[&str]) -> bool {
    let name = match from_home {
        [name] => name,
        [dir, name] if is_dot_folder(dir) => name,
        _ => return false,
    };
    // Names of a resolved path, not shell text: compared name by name.
    (HOME_CONFIG_FILES.iter()).any(|file| below(from_home, file).is_some_and(<[_]>::is_empty))
        || names::kind_in_any_case(name).is_some_and(|kind| kind != NameKind::Settings)
}

/// Is this Codex's `config.toml`, its `rules/` or a file in it, in any `.codex/`?
fn is_codex_settings(names: &[&str]) -> bool {
    let codex = names.iter().rposition(|name| same(name, CODEX_DIR));
    codex.is_some_and(|at| match &names[at + 1..] {
        [base] => same(base, "config.toml") || same(base, RULES_DIR),
        [rules, ..] => same(rules, RULES_DIR),
        [] => false,
    })
}

fn has_git(dir: &Path) -> bool {
    dir.join(GIT_DIR).exists()
}

/// The names below the innermost `.claude/worktrees/<name>/`, or all of them.
///
/// Its files are the project's source, so the `.claude` above them says nothing.
/// The checkout's root is not cut off: `.claude/worktrees/settings.json` is config.
fn below_worktree<'p, 'n>(names: &'p [&'n str]) -> &'p [&'n str] {
    let checkouts = names.windows(4).rposition(|names| {
        matches!(names, [dir, worktrees, ..]
            if same(dir, CLAUDE_DIR) && same(worktrees, WORKTREES_DIR))
    });
    checkouts.map_or(names, |at| &names[at + 3..])
}

/// The strictest class that any `.claude` in the path gives it. Without one, the
/// whole path is read as if it were below `.claude`.
///
/// Names count in any case: `Settings.json` reaches the real file on macOS.
fn strictest_class(names: &[&str]) -> DirClass {
    const STRICTEST_FIRST: [DirClass; 6] = [
        DirClass::Settings,
        DirClass::Hooks,
        DirClass::Plugins,
        DirClass::Definitions,
        DirClass::Other,
        DirClass::Instructions,
    ];
    let lower: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
    let kind = names.last().and_then(|name| names::kind_in_any_case(name));
    // Looked up once, so a path of many `.claude` is still read in one pass.
    let last_hooks = lower.iter().rposition(|name| name == HOOKS_DIR);
    let class_from = |start: usize| {
        let kind = kind.filter(|_| start < names.len());
        let top = lower.get(start).map_or("", String::as_str);
        if kind == Some(NameKind::Settings) {
            DirClass::Settings
        } else if last_hooks.is_some_and(|hooks| hooks >= start) {
            DirClass::Hooks
        } else if top == "plugins" {
            DirClass::Plugins
        } else if DEFINITION_DIRS.contains(&top) {
            DirClass::Definitions
        } else if kind == Some(NameKind::Instructions) || top == "rules" {
            DirClass::Instructions
        } else {
            DirClass::Other
        }
    };
    let folders = (0..names.len()).filter(|&at| same(names[at], CLAUDE_DIR));
    let mut found: Vec<DirClass> = folders.map(|at| class_from(at + 1)).collect();
    if found.is_empty() {
        found.push(class_from(0));
    }
    let strictest = STRICTEST_FIRST
        .into_iter()
        .find(|class| found.contains(class));
    strictest.unwrap_or(DirClass::Other)
}

#[cfg(test)]
mod tests;
