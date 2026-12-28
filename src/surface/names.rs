//! The names that make a path a control surface. Text only: it opens no file.
//!
//! Every rule that knows such a name reads it from here: where a path sits, what
//! an unresolved one could be, and what a glob can match.

use super::pattern::glob_fits;

pub(super) const CURSOR_DIR: &str = ".cursor";
/// Where the settings an organization deploys are on this system. Claude Code
/// reads them in every session, so they are a surface like the user's own.
pub(crate) const MANAGED_DIR: &str = if cfg!(target_os = "macos") {
    "/Library/Application Support/ClaudeCode"
} else if cfg!(windows) {
    r"C:\Program Files\ClaudeCode"
} else {
    "/etc/claude-code"
};
pub(super) const CLAUDE_DIR: &str = ".claude";
pub(super) const HUSKY_DIR: &str = ".husky";
/// Windsurf loads its rules and workflows from here.
pub(super) const WINDSURF_DIR: &str = ".windsurf";
pub(super) const VSCODE_DIR: &str = ".vscode";
pub(super) const GIT_DIR: &str = ".git";
pub(super) const GLANCE_DIR: &str = ".glance";
pub(super) const HOOKS_DIR: &str = "hooks";
pub(super) const WORKTREES_DIR: &str = "worktrees";
/// Every file under it is part of the skill, not only `SKILL.md` (agentskills.io).
pub(super) const SKILL_DIR: &str = "skills";
/// The guard's program. Windows adds `.exe`.
const GUARD_PROGRAMS: [&str; 2] = ["glance-guard", "glance-guard.exe"];

/// Folders that make everything under them a control surface, wherever they sit.
pub(super) const SURFACE_DIRS: [&str; 4] = [CURSOR_DIR, CLAUDE_DIR, HUSKY_DIR, WINDSURF_DIR];

/// The folders an agent reads its own config from, in lower case. A list, because
/// `.cache` and `.venv` are no agent's. A new agent is added here.
pub(super) const AGENT_FOLDERS: [&str; 61] = [
    ".adal",
    ".agent",
    ".agents",
    ".aider-desk",
    ".amazonq",
    ".amp",
    ".augment",
    ".bob",
    CLAUDE_DIR,
    ".cline",
    ".clinerules",
    ".codeartsdoer",
    ".codebuddy",
    ".codemaker",
    ".codex",
    ".commandcode",
    ".continue",
    ".copilot",
    ".cortex",
    ".crush",
    CURSOR_DIR,
    ".factory",
    ".forge",
    ".gemini",
    ".github",
    ".goose",
    ".grok",
    ".hermes",
    ".iflow",
    ".inferencesh",
    ".jazz",
    ".junie",
    ".kilocode",
    ".kiro",
    ".kode",
    ".lingma",
    ".mcpjam",
    ".moxby",
    ".mux",
    ".neovate",
    ".ona",
    ".openclaw",
    ".opencode",
    ".openhands",
    ".pi",
    ".pochi",
    ".praisonai",
    ".qoder",
    ".qwen",
    ".roo",
    ".terramind",
    ".tinycloud",
    ".trae",
    ".trae-cn",
    ".vibe",
    ".vs",
    VSCODE_DIR,
    WINDSURF_DIR,
    ".zencoder",
    "_agent",
    "_agents",
];

/// Agent config files that count only in home, where their agent reads them.
pub(super) const HOME_CONFIG_FILES: [&str; 2] = [".claude.json", ".codex/config.toml"];

/// Folders whose files define what an agent can do.
pub(super) const DEFINITION_DIRS: [&str; 4] = ["agents", "commands", SKILL_DIR, "output-styles"];

pub(super) const SCRIPTS: [&str; 6] = ["sh", "js", "ts", "py", "mjs", "cjs"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NameKind {
    Mcp,
    Instructions,
    /// Another agent's instructions, read only where no other rule claims the path.
    Rules,
    Settings,
    Skill,
}

/// File names that are a control surface wherever they land, and what each one is.
pub(super) const SURFACE_FILES: [(&str, &str, NameKind); 7] = [
    (".mcp.json", "a control surface", NameKind::Mcp),
    ("CLAUDE.md", "a control surface", NameKind::Instructions),
    ("AGENTS.md", "a control surface", NameKind::Instructions),
    (".cursorrules", "a control surface", NameKind::Rules),
    (
        "settings.json",
        "the agent's settings file",
        NameKind::Settings,
    ),
    (
        "settings.local.json",
        "the agent's settings file",
        NameKind::Settings,
    ),
    (
        "SKILL.md",
        "a skill definition the agent loads and follows",
        NameKind::Skill,
    ),
];

/// Are these the same file name on this system? Windows and the usual macOS disk
/// ignore case.
pub(super) fn same(a: &str, b: &str) -> bool {
    same_on(cfg!(any(windows, target_os = "macos")), a, b)
}

fn same_on(any_case: bool, a: &str, b: &str) -> bool {
    a == b || (any_case && a.to_lowercase() == b.to_lowercase())
}

pub(super) fn is_one_of(name: &str, names: &[&str]) -> bool {
    names.iter().any(|one| same(one, name))
}

/// The names in a path, without its separators. A drive letter counts as a name.
pub(super) fn segments(path: &str) -> Vec<&str> {
    segments_on(cfg!(windows), path)
}

fn segments_on(windows: bool, path: &str) -> Vec<&str> {
    path.split(|c| is_separator_on(windows, c))
        .filter(|name| !name.is_empty())
        .collect()
}

pub(super) fn is_separator(c: char) -> bool {
    is_separator_on(cfg!(windows), c)
}

fn is_separator_on(windows: bool, c: char) -> bool {
    c == '/' || (windows && c == '\\')
}

/// Does this text name one place, whatever the working directory is?
///
/// `Path::is_absolute` says no to `/x` on Windows, where only the drive is open.
pub(super) fn is_absolute(text: &str) -> bool {
    is_absolute_on(cfg!(windows), text)
}

fn is_absolute_on(windows: bool, text: &str) -> bool {
    let mut chars = text.chars();
    let first = chars.next();
    if first.is_some_and(|c| is_separator_on(windows, c)) {
        return true;
    }
    windows
        && first.is_some_and(|c| c.is_ascii_alphabetic())
        && chars.next() == Some(':')
        && chars.next().is_some_and(|c| is_separator_on(windows, c))
}

/// The names of `path` below `base`, or `None` when it is elsewhere.
pub(super) fn below<'p, 'a>(path: &'p [&'a str], base: &str) -> Option<&'p [&'a str]> {
    let base = segments(base);
    let holds =
        path.len() >= base.len() && base.iter().zip(path).all(|(base, name)| same(base, name));
    holds.then(|| path.get(base.len()..).unwrap_or_default())
}

/// Is `path` in the folder `base`, or `base` itself? Nothing counts as under the root.
pub(super) fn is_under(path: &[&str], base: &str) -> bool {
    !segments(base).is_empty() && below(path, base).is_some()
}

pub(super) fn surface_file(name: &str) -> Option<(&'static str, NameKind)> {
    let mut files = SURFACE_FILES.iter();
    files
        .find(|(file, ..)| same(file, name))
        .map(|&(_, what, kind)| (what, kind))
}

/// The kind of a file name in any case: macOS file systems usually ignore it.
pub(super) fn kind_in_any_case(name: &str) -> Option<NameKind> {
    let name = name.to_lowercase();
    let mut files = SURFACE_FILES.iter();
    files
        .find(|(file, ..)| file.to_lowercase() == name)
        .map(|&(.., kind)| kind)
}

pub(super) fn has_extension(name: &str, extensions: &[&str]) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| is_one_of(extension, extensions))
}

/// Any case, as for `skills/`: `.Agents` is `.agents` on most macOS disks.
pub(super) fn is_agent_folder(name: &str) -> bool {
    // Windows drops a trailing dot or space, so `.codex.` opens `.codex`.
    let name = name.trim_end_matches(['.', ' ']).to_lowercase();
    // A glob that can match a listed name may be that folder. Not one that opens
    // with a wildcard, or `apps/*/hooks/` would be an agent's.
    let fits = |folder: &str| name.starts_with(&folder[..1]) && glob_fits(&name, folder);
    AGENT_FOLDERS
        .iter()
        .any(|folder| *folder == name || fits(folder))
}

/// Any case: macOS file systems usually ignore it, so `Skills/` is `skills/`.
pub(super) fn is_skill_dir(name: &str) -> bool {
    name.to_lowercase() == SKILL_DIR
}

/// Is there a `skills/` directly in an agent folder? Every one is read, because
/// `docs/skills/x/.agents/skills/a.md` holds two.
pub(super) fn in_agent_folder_skills(folders: &[&str]) -> bool {
    folders
        .windows(2)
        .any(|pair| is_skill_dir(pair[1]) && is_agent_folder(pair[0]))
}

/// The same for folders counted from a project's root, where a first `skills/`
/// counts too. No agent loads `src/skills/` or `docs/skills/`.
pub(super) fn in_project_skills(folders: &[&str]) -> bool {
    let first = folders.iter().find(|name| **name != ".");
    first.is_some_and(|name| is_skill_dir(name)) || in_agent_folder_skills(folders)
}

/// Do these names end in the guard's program in a `bin` folder?
///
/// Both names are needed: the guard's own repository is also `glance-guard`.
pub(super) fn end_in_guard_program(names: &[&str]) -> bool {
    matches!(names, [.., bin, name] if same(bin, "bin") && is_one_of(name, &GUARD_PROGRAMS))
}

/// Is this under `.git/hooks`, or a submodule's `.git/modules/<name>/hooks`?
///
/// A submodule's name is a path of any depth, so any later `hooks` counts.
pub(super) fn under_git_hooks(names: &[&str]) -> bool {
    let is = |at: usize, name: &str| names.get(at).is_some_and(|found| same(found, name));
    // Looked up once: a search from every `.git` takes seconds on a huge path.
    let last_hooks = names.iter().rposition(|name| same(name, HOOKS_DIR));
    (0..names.len()).any(|at| {
        is(at, GIT_DIR)
            && (is(at + 1, HOOKS_DIR)
                || (is(at + 1, "modules") && last_hooks.is_some_and(|hooks| hooks >= at + 3)))
    })
}

/// Is this a file under `.git` that says which remotes a repository has?
///
/// Its config, a submodule's, the `commondir` that leads a worktree to one, or a
/// checkout's `.git` file, which names its git folder.
pub(super) fn is_git_config(names: &[&str]) -> bool {
    let Some((base, folders)) = names.split_last() else {
        return false;
    };
    if same(base, GIT_DIR) {
        return true;
    }
    let git = folders.iter().rposition(|name| same(name, GIT_DIR));
    git.is_some_and(|git| match folders[git + 1..] {
        [] => is_one_of(base, &["config", "commondir"]),
        [kind, _] if same(kind, WORKTREES_DIR) => same(base, "commondir"),
        // A submodule's name may hold `/`, and a submodule nests its own.
        [kind, _, ..] if same(kind, "modules") => is_one_of(base, &["config", "commondir"]),
        _ => false,
    })
}

#[cfg(test)]
mod tests;
