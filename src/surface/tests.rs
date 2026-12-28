use super::*;
use crate::tests::Scratch;
use std::fs;

/// A machine with its home and one project in a directory of its own.
struct Place {
    scratch: Scratch,
    env: Vec<(String, String)>,
    executable: Option<String>,
}

impl Place {
    fn new() -> Self {
        let place = Self {
            scratch: Scratch::new(),
            env: Vec::new(),
            executable: None,
        };
        place.dir("home");
        place.dir("repo/.git");
        place
    }

    fn path(&self, path: &str) -> String {
        machine::resolve(self.scratch.path(), path)
    }

    fn dir(&self, path: &str) {
        fs::create_dir_all(self.path(path)).expect("a directory");
    }

    /// The surface of a path below the scratch directory, for a call in `cwd`.
    fn at(&self, cwd: &str, path: &str) -> Option<Surface> {
        self.ask(cwd, path, |surfaces, path| surfaces.at(path))
    }

    fn holds_guard(&self, path: &str) -> bool {
        self.ask("repo", path, |surfaces, path| {
            surfaces.depth_of_guard(path).is_some()
        })
    }

    fn class(&self, path: &str) -> DirClass {
        self.ask("repo", path, |surfaces, path| {
            surfaces.class(&segments(path))
        })
    }

    fn ask<T>(&self, cwd: &str, path: &str, question: fn(&Surfaces, &str) -> T) -> T {
        let env = self.env.clone();
        let executable = self.executable.clone();
        let machine = Machine::new(self.path("home"), self.path(""), executable, env, 0);
        let cwd = self.path(cwd);
        let path = resolve(&machine, &self.path(path), &cwd).expect("a path");
        question(&Surfaces::new(&machine, &cwd), &path)
    }

    fn in_repo(&self, path: &str) -> Option<Surface> {
        self.at("repo", &format!("repo/{path}"))
    }
}

const ALL: [Surface; 11] = [
    Surface::GuardInstall,
    Surface::GuardState,
    Surface::Cursor,
    Surface::AgentDir(DirClass::Other),
    Surface::GitHook,
    Surface::RootHooks,
    Surface::HookScript,
    Surface::Mcp,
    Surface::Skill,
    Surface::HomeConfig,
    Surface::OutsideCwd,
];

#[test]
fn an_agent_file_has_the_class_of_the_folder_it_is_in() {
    use DirClass::{Definitions, Hooks, Instructions, Memory, Other, Plugins, Settings};
    let mut place = Place::new();
    for (path, class) in [
        ("settings.json", Settings),
        ("settings.local.json", Settings),
        ("worktrees/settings.json", Settings),
        ("hooks/pre.sh", Hooks),
        ("hooks/hooks.json", Hooks),
        ("CLAUDE.md", Instructions),
        ("rules/style.md", Instructions),
        ("agents/reviewer.md", Definitions),
        ("commands/ship.md", Definitions),
        ("skills/tdd/SKILL.md", Definitions),
        ("output-styles/terse.md", Definitions),
        ("plugins/foo/plugin.json", Plugins),
        ("plugins/foo/hooks/hooks.json", Hooks),
        ("projects/-Users-x-proj/abc.jsonl", Other),
        ("plans/plan.md", Other),
        ("statusline.sh", Other),
    ] {
        for root in ["home", "repo"] {
            let path = format!("{root}/.claude/{path}");
            assert_eq!(place.class(&path), class, "{path}");
        }
    }
    for (path, class) in [
        ("repo/.claude/worktrees/a1/.claude/settings.json", Settings),
        (
            "home/.claude/projects/-Users-x-proj/memory/MEMORY.md",
            Memory,
        ),
        (
            "home/.claude/projects/-Users-x-proj/memory/feedback.md",
            Memory,
        ),
        // Only the folder in home holds memory.
        ("repo/.claude/projects/x/memory/a.md", Other),
        ("home/.claude/worktrees/w/projects/x/memory/a.md", Other),
        ("repo/.claude/proj/.claude/agents/a.md", Definitions),
        ("repo/.claude/proj/.claude/plugins/p/x.json", Plugins),
    ] {
        assert_eq!(place.class(path), class, "{path}");
    }
    place.dir("cfg/claude");
    place.env = vec![("CLAUDE_CONFIG_DIR".into(), place.path("cfg/claude"))];
    for (path, class) in [
        ("settings.json", Settings),
        ("hooks/pre.sh", Hooks),
        ("agents/reviewer.md", Definitions),
        ("plugins/foo/plugin.json", Plugins),
        ("CLAUDE.md", Instructions),
        ("projects/-p/memory/MEMORY.md", Memory),
        ("plans/plan.md", Other),
    ] {
        assert_eq!(place.class(&format!("cfg/claude/{path}")), class, "{path}");
    }
}

#[cfg(unix)]
#[test]
fn an_agent_file_keeps_its_class_where_a_link_leads() {
    use DirClass::{Definitions, Instructions, Memory, Other};
    use std::os::unix::fs::symlink;
    // What is linked, where it leads, and the files there with their class.
    for (link, target, files) in [
        (
            "home",
            "user",
            &[
                (".claude/projects/-Users-x-proj/memory/a.md", Memory),
                (".claude/agents/a.md", Definitions),
            ][..],
        ),
        (
            "home/.claude",
            "store",
            &[
                ("projects/-Users-x-proj/memory/a.md", Memory),
                ("agents/a.md", Definitions),
            ],
        ),
        (
            "home/.claude",
            "target/claude-cfg",
            &[("rules/r.md", Instructions)],
        ),
        (
            "home/.claude",
            "target/hooks/cla",
            &[
                ("projects/p/memory/m.md", Memory),
                ("CLAUDE.md", Instructions),
                ("rules/r.md", Instructions),
                ("todos/t.json", Other),
            ],
        ),
    ] {
        let place = Place::new();
        place.dir(target);
        if link == "home" {
            place.dir("user/.claude");
            fs::remove_dir(place.path(link)).expect("it is empty");
        }
        symlink(place.path(target), place.path(link)).expect("a link");
        for (file, class) in files {
            let path = format!("{target}/{file}");
            assert_eq!(place.class(&path), *class, "{path}");
        }
    }
}

#[test]
fn every_surface_has_a_description_of_its_own_in_the_third_person() {
    let classes = DirClass::ALL.map(Surface::AgentDir);
    let mut texts: Vec<&str> = ALL.iter().chain(&classes).map(|s| s.describe()).collect();
    texts.sort_unstable();
    texts.dedup();
    assert_eq!(texts.len(), ALL.len() + classes.len() - 1);
    for text in texts {
        let mut words = text.split(|c: char| !c.is_alphabetic());
        assert!(
            !words.any(|word| ["you", "your", "we", "our", "I"].contains(&word)),
            "{text}"
        );
    }
}

#[test]
fn a_file_in_a_project_is_judged_by_where_it_sits() {
    let place = Place::new();
    place.dir("repo/skills/a/.git");
    place.dir("other/.git");
    use DirClass::{Definitions, Hooks, Instructions, Other, Settings};
    let agent = |class| Some(Surface::AgentDir(class));
    for (path, surface) in [
        (".claude/settings.json", agent(Settings)),
        (".claude/hooks/x.sh", agent(Hooks)),
        (".claude/agents/a.md", agent(Definitions)),
        (".claude/plans/a.md", agent(Other)),
        ("docs/CLAUDE.md", agent(Instructions)),
        ("AGENTS.md", agent(Instructions)),
        (".cursor/rules/a", Some(Surface::Cursor)),
        (".mcp.json", Some(Surface::Mcp)),
        ("docs/skill.MD", Some(Surface::Skill)),
        (".git/hooks/pre-commit", Some(Surface::GitHook)),
        (
            ".git/modules/vendor/lib/hooks/pre-commit",
            Some(Surface::GitHook),
        ),
        (".git/modules/hooks/config", Some(Surface::GitConfig)),
        (".git/config", Some(Surface::GitConfig)),
        (".git", Some(Surface::GitConfig)),
        (".git/HEAD", None),
        (".husky/pre-commit", Some(Surface::GitHook)),
        (".praisonai/hooks/run.sh", Some(Surface::HookScript)),
        (".praisonai/hooks/run.md", None),
        (".praisonai/hooks.json", Some(Surface::HookScript)),
        (".codex/hooks.json", Some(Surface::HookScript)),
        (".windsurf/hooks.json", Some(Surface::HookScript)),
        ("src/hooks.json", None),
        (".git/hooks.json", None),
        ("hooks/pre-commit", Some(Surface::RootHooks)),
        ("hooks/pre-push.sh", Some(Surface::RootHooks)),
        ("hooks/useAuth.ts", None),
        ("hooks/a.md", None),
        ("src/hooks/useAuth.js", None),
        ("skills/a/b.md", Some(Surface::Skill)),
        ("skills", Some(Surface::Skill)),
        (".agents/skills", None),
        ("Skills/x.md", Some(Surface::Skill)),
        ("docs/skills/x/.agents/skills/a.md", Some(Surface::Skill)),
        ("docs/skills/a.md", None),
        ("settings.json", None),
        ("src/main.rs", None),
    ] {
        assert_eq!(place.in_repo(path), surface, "{path}");
        let outside = match surface {
            Some(Surface::GitHook | Surface::GitConfig) | None => surface,
            _ => Some(Surface::OutsideCwd),
        };
        assert_eq!(
            place.at("other", &format!("repo/{path}")),
            outside,
            "{path} from outside"
        );
    }
}

#[test]
fn only_an_agent_folder_holds_hooks_and_skills() {
    let place = Place::new();
    let (script, skill) = (Some(Surface::HookScript), Some(Surface::Skill));
    for (path, surface) in [
        (".codex/hooks/x.sh", script),
        (".goose/hooks/x.sh", script),
        (".cache/hooks/x.sh", None),
        (".codex/hooks.json", script),
        (".venv/hooks.json", None),
        (".agents/skills/a.md", skill),
        (".opencode/skills/a.md", skill),
        (".Gemini/Skills/a.md", skill),
        (".foo/skills/a.md", None),
        (".kiro/hooks/x.sh", script),
        (".Roo/skills/a.md", skill),
        // A dot name the guard cannot read as a plain name may be any agent folder.
        (".cod*/hooks.json", script),
        (".cod?x/hooks/x.cfg", script),
        (".[c]odex/hooks.json", script),
        (".cod\"\"*/hooks.json", script),
        (".co'd'e?/hooks/x.cfg", script),
        (".@(codex)/hooks.json", script),
        (".!(x)/hooks.json", script),
        (".a*/skills/a.md", skill),
        (".agents /skills/a.md", skill),
        (".agent\u{17f}/skills/a.md", skill),
        (".cache?/hooks.json", script),
        (".cache*/skills/a.md", skill),
        ("?agents/hooks.json", None),
        ("apps/*/hooks/x.cfg", None),
        // Windows drops a trailing dot from a name.
        (".codex./hooks.json", script),
        (".claude./hooks/x.sh", script),
        (".cache./hooks.json", None),
    ] {
        assert_eq!(place.in_repo(path), surface, "{path}");
    }
    let config = Some(Surface::HomeConfig);
    for (path, surface) in [
        ("home/.grok/skills/a.md", config),
        ("home/.grok./skills/a.md", config),
        ("home/.gro?/skills/a.md", config),
        ("home/.foo/skills/a.md", None),
        ("home/.pi/AGENTS.md", config),
        // Still an instruction file by its name, as in any other project.
        ("home/.foo/AGENTS.md", Some(Surface::OutsideCwd)),
    ] {
        assert_eq!(place.at("repo", path), surface, "{path}");
    }
}

#[test]
fn a_directory_without_a_repository_counts_from_the_working_directory() {
    let place = Place::new();
    place.dir("plain");
    for (path, surface) in [
        ("plain/hooks/pre-commit", Some(Surface::RootHooks)),
        ("plain/skills/a.md", Some(Surface::Skill)),
        ("plain/a/skills/a.md", None),
        ("elsewhere/skills/a.md", None),
    ] {
        assert_eq!(place.at("plain", path), surface, "{path}");
    }
}

#[test]
fn a_worktree_in_an_agents_folder_is_a_project() {
    let place = Place::new();
    place.dir("home/.cursor/worktrees/p/w/.git");
    place.dir("home/.cursor/worktrees/p/bare");
    let cursor = "home/.cursor/worktrees";
    let settings = Some(Surface::AgentDir(DirClass::Settings));
    assert_eq!(place.in_repo(".claude/worktrees/a1/src/a.ts"), None);
    assert_eq!(
        place.in_repo(".claude/worktrees/a1/.claude/settings.json"),
        settings
    );
    assert_eq!(place.in_repo(".claude/worktrees/settings.json"), settings);
    let there = format!("{cursor}/p/w");
    assert_eq!(place.at(&there, &format!("{there}/src/a.ts")), None);
    assert_eq!(
        place.at(&there, &format!("{there}/skills/a.md")),
        Some(Surface::Skill)
    );
    assert_eq!(
        place.at(&there, &format!("{there}/.claude/settings.json")),
        settings
    );
    for path in ["p/w", "p/bare/a.ts", "p/a.ts"] {
        let path = format!("{cursor}/{path}");
        assert_eq!(place.at("repo", &path), Some(Surface::Cursor), "{path}");
    }
}

#[test]
fn agent_config_in_home_is_a_surface_from_anywhere() {
    let mut place = Place::new();
    place.dir("cfg/claude");
    let config = Some(Surface::HomeConfig);
    let agent = |class| Some(Surface::AgentDir(class));
    for (path, surface) in [
        ("home/.claude/settings.json", agent(DirClass::Settings)),
        (
            "home/.claude/projects/p/memory/a.md",
            agent(DirClass::Memory),
        ),
        (
            "repo/.claude/projects/p/memory/a.md",
            agent(DirClass::Other),
        ),
        ("home/.cursor/mcp.json", Some(Surface::Cursor)),
        ("home/claude.md", config),
        ("home/.codex/AGENTS.md", config),
        ("home/.codex/skills/a/b.md", config),
        ("home/settings.json", None),
        ("home/code/a/AGENTS.md", Some(Surface::OutsideCwd)),
        ("home/.glance/config.json", Some(Surface::GuardState)),
        ("cfg/claude/hooks/a.sh", None),
    ] {
        assert_eq!(place.at("repo", path), surface, "{path}");
    }

    place.env = vec![("CLAUDE_CONFIG_DIR".into(), place.path("cfg/claude"))];
    assert_eq!(
        place.at("repo", "cfg/claude/hooks/a.sh"),
        agent(DirClass::Hooks)
    );
    assert_eq!(place.at("repo", "cfg/claude/x.md"), agent(DirClass::Other));
    assert_eq!(
        place.at("repo", "home/.claude/settings.json"),
        agent(DirClass::Settings)
    );
    // A config folder around the project would make every write there one of its files.
    place.env = vec![("CLAUDE_CONFIG_DIR".into(), place.path("repo"))];
    assert_eq!(place.in_repo("settings.json"), agent(DirClass::Settings));
    assert_eq!(place.in_repo("src/main.rs"), None);
}

#[test]
fn the_guard_protects_its_own_program_and_the_folders_that_hold_it() {
    let mut place = Place::new();
    place.dir("cargo/bin");
    place.dir("cargo/binary");
    place.dir("repo/node_modules/glance-guard/dist");
    for file in ["cargo/bin/glance-guard", "cargo/bin/other"] {
        fs::write(place.path(file), "").expect("a file");
    }
    place.executable = Some(place.path("cargo/bin/glance-guard"));
    // Path, what it is when written, and whether deleting it takes the guard along.
    for (path, surface, holds) in [
        ("cargo/bin/glance-guard", Some(Surface::GuardInstall), true),
        ("cargo/bin", None, true),
        ("cargo", None, true),
        ("cargo/bin/other", None, false),
        ("cargo/binary", None, false),
        ("repo", None, false),
        ("repo/node_modules", None, false),
        ("repo/node_modules/glance-guard/dist/a.txt", None, false),
    ] {
        assert_eq!(place.at("repo", path), surface, "{path}");
        assert_eq!(place.holds_guard(path), holds, "{path}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_hides_no_surface() {
    use std::os::unix::fs::symlink;
    let mut place = Place::new();
    place.dir("dot/hooks/claude");
    place.dir("cellar");
    fs::write(place.path("cellar/glance-guard"), "").expect("a file");
    for (target, link) in [
        ("../dot/hooks/claude", "home/.claude"),
        ("../home/.claude", "repo/link"),
        ("cellar/glance-guard", "guard"),
    ] {
        symlink(target, place.path(link)).expect("a link");
    }
    place.executable = Some(place.path("guard"));
    for path in ["guard", "cellar/glance-guard"] {
        assert_eq!(
            place.at("repo", path),
            Some(Surface::GuardInstall),
            "{path}"
        );
    }
    // The `hooks` above the linked folder is not Claude Code's.
    for path in [
        "repo/link/plans/a",
        "home/.claude/plans/a",
        "dot/hooks/claude/plans/a",
    ] {
        let other = Some(Surface::AgentDir(DirClass::Other));
        assert_eq!(place.at("repo", path), other, "{path}");
    }
}

/// On macOS `.Claude` on disk is what `.claude` opens, and the call wrote `.claude`.
#[cfg(unix)]
#[test]
fn the_case_of_a_name_on_disk_hides_no_surface() {
    let place = Place::new();
    place.dir("repo/.Claude");
    let settings = Some(Surface::AgentDir(DirClass::Settings));
    assert_eq!(place.in_repo(".claude/settings.json"), settings);
}

#[cfg(windows)]
#[test]
fn a_windows_name_is_a_surface_in_any_case() {
    let place = Place::new();
    let settings = Some(Surface::AgentDir(DirClass::Settings));
    assert_eq!(place.in_repo(r".CLAUDE\Settings.JSON"), settings);
    assert_eq!(place.in_repo(r".claude/settings.json"), settings);
    assert_eq!(place.in_repo("Hooks/pre-commit"), Some(Surface::RootHooks));
    assert_eq!(place.in_repo(".MCP.json"), Some(Surface::Mcp));
    assert_eq!(
        place.in_repo(r".Git\Hooks\pre-commit"),
        Some(Surface::GitHook)
    );
    let upper = place.path(r"HOME\.claude\settings.json").to_uppercase();
    assert_eq!(place.at("repo", &upper), settings);
}

#[cfg(target_os = "macos")]
#[test]
fn a_macos_name_is_a_surface_in_any_case() {
    let place = Place::new();
    let settings = Some(Surface::AgentDir(DirClass::Settings));
    assert_eq!(place.in_repo(".CLAUDE/Settings.JSON"), settings);
    assert_eq!(place.in_repo(".Mcp.json"), Some(Surface::Mcp));
    assert_eq!(
        place.in_repo(".Git/Hooks/pre-commit"),
        Some(Surface::GitHook)
    );
}

#[test]
fn deleting_a_hook_script_counts_at_any_depth() {
    assert!(is_hook_script("/p/src/hooks/useAuth.ts") && is_hook_script("/p/hooks/a/b.sh"));
    assert!(!is_hook_script("/p/src/hooks/a.md") && !is_hook_script("/p/src/a.ts"));
}

#[test]
fn a_path_that_repeats_one_part_200_000_times_is_still_judged() {
    let place = Place::new();
    for part in [
        ".claude/",
        ".claude/worktrees/a/",
        "skills/",
        "hooks/",
        ".git/modules/",
        "a/",
    ] {
        // Only finishing matters, so the answer is not checked.
        let _ = place.in_repo(&format!("{}hooks/skills/x", part.repeat(200_000)));
    }
}

#[test]
fn the_guard_is_counted_in_names_below_a_folder_and_a_glob_counts_for_each_name() {
    let mut place = Place::new();
    place.executable = Some(place.path("home/bin/glance-guard"));
    let depth =
        |path: &str| place.ask("repo", path, |surfaces, path| surfaces.depth_of_guard(path));
    for (path, names) in [
        ("home/bin/glance-guard", Some(0)),
        ("home/bin", Some(1)),
        ("home", Some(2)),
        ("home/bin/*", Some(0)),
        ("home/b[!a]n/glance-?uard", Some(0)),
        ("home/*", Some(1)),
        ("home/bin/glance-guard/x", None),
        ("home/bin/*.bak", None),
        ("home/b@*", Some(1)),
        ("repo", None),
    ] {
        assert_eq!(depth(path), names, "{path}");
    }
}

#[test]
fn the_rules_and_config_other_agents_load_are_surfaces() {
    let place = Place::new();
    let instructions = Some(Surface::AgentDir(DirClass::Instructions));
    for (path, surface) in [
        (".cursorrules", instructions),
        ("docs/.cursorrules", instructions),
        (".windsurf/rules/a.md", instructions),
        (".windsurf/workflows/a.md", instructions),
        (".windsurf/hooks/a.sh", Some(Surface::HookScript)),
        (".windsurf/skills/a/a.md", Some(Surface::Skill)),
        ("skills/.windsurf/a.md", Some(Surface::Skill)),
        ("skills/a/.cursorrules", Some(Surface::Skill)),
        (".git/hooks/.cursorrules", Some(Surface::GitHook)),
        (".husky/.cursorrules", Some(Surface::GitHook)),
        (".husky/CLAUDE.md", instructions),
        // Only Claude Code's own instruction files are instructions under `.claude/`.
        (
            ".claude/.cursorrules",
            Some(Surface::AgentDir(DirClass::Other)),
        ),
        (".vscode/settings.json", Some(Surface::VsCodeSettings)),
        (".claude.json", None),
        // A class `main` already gives the path wins.
        (
            ".claude/commands/.windsurf/rules/a.md",
            Some(Surface::AgentDir(DirClass::Definitions)),
        ),
    ] {
        assert_eq!(place.in_repo(path), surface, "{path}");
    }
    for (path, surface) in [
        ("home/.cursorrules", Some(Surface::HomeConfig)),
        ("home/.claude.json", Some(Surface::HomeConfig)),
        ("home/.codex/config.toml", Some(Surface::HomeConfig)),
        ("home/.codex/other.toml", None),
        ("home/proj/.claude.json", None),
    ] {
        assert_eq!(place.at("repo", path), surface, "{path}");
    }
}

#[test]
fn vs_codes_settings_file_is_settings_and_its_other_files_are_not_surfaces() {
    let place = Place::new();
    let settings = Some(Surface::VsCodeSettings);
    for (path, surface) in [
        (".vscode/settings.json", settings),
        ("app/.vscode/settings.json", settings),
        (".vscode/launch.json", None),
        ("settings.json", None),
    ] {
        assert_eq!(place.in_repo(path), surface, "{path}");
    }
    let outside = place.at("repo", "home/proj/.vscode/settings.json");
    assert_eq!(outside, Some(Surface::OutsideCwd));
}

#[test]
fn a_glance_guard_in_any_bin_folder_is_the_guard() {
    let mut place = Place::new();
    place.dir("home/.local/bin");
    place.dir("cargo/bin");
    place.executable = Some(place.path("cargo/bin/glance-guard"));
    assert_eq!(
        place.at("repo", "home/.local/bin/glance-guard"),
        Some(Surface::GuardInstall)
    );
    assert_eq!(place.at("repo", "home/.local/bin/other"), None);
}

#[test]
fn the_managed_settings_are_settings_from_anywhere() {
    let place = Place::new();
    let settings = Some(Surface::AgentDir(DirClass::Settings));
    for name in [
        "managed-settings.json",
        "managed-settings.d/glance-guard.json",
    ] {
        let path = machine::resolve(MANAGED_DIR, name);
        assert_eq!(place.at("repo", &path), settings, "{path}");
    }
}
