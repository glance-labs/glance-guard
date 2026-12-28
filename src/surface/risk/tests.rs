use super::*;
use crate::machine::Machine;

fn unresolved(home: &str, raw: &str) -> Option<String> {
    let machine = Machine::new(home.into(), home.into(), None, Vec::new(), 0);
    let risk = Surfaces::new(&machine, home).unresolved(raw);
    risk.map(|risk| risk.describe().to_owned())
}

#[test]
fn an_unresolved_path_says_why_it_could_be_a_surface() {
    let home = "it is under the guard's or the agent's home config directory";
    let hooks = "it is under a git hooks folder, a control surface";
    let agent_hooks = "it may be a hook script or a hooks config in an agent folder";
    let skills = "it is under skills/, which the agent loads as a skill";
    for (raw, why) in [
        (
            "$X/.mcp.json",
            ".mcp.json is a control surface, whatever directory it resolves to",
        ),
        (
            "$X/settings.json",
            "settings.json is the agent's settings file, whatever directory it resolves to",
        ),
        (
            "$X\\SKILL.md",
            "SKILL.md is a skill definition the agent loads and follows, whatever directory it resolves to",
        ),
        (
            "a/${X}.md",
            "the file name itself contains an unresolved expansion (\"${X}\")",
        ),
        ("$X/a.mjs", "it writes an executable script (\"a.mjs\")"),
        ("$X/.claude/a.md", "it is under .claude/, a control surface"),
        ("$X/.husky/a", "it is under .husky/, a control surface"),
        ("$X/.git/modules/a/b/hooks/pre-commit", hooks),
        ("$X/.codex/hooks.json", agent_hooks),
        (".$X/hooks.json", agent_hooks),
        (".$X/hooks/x.cfg", agent_hooks),
        ("~/.$X/hooks.json", agent_hooks),
        ("$X/.git//hooks/pre-commit", hooks),
        (
            "$X/.git/config",
            "it is a repository's git config, which names its remotes",
        ),
        ("skills//$X/a.md", skills),
        ("skills/$X/a.md", skills),
        ("$X/.agents/skills/a.md", skills),
        ("$X/.OpenCode/skills/a.md", skills),
        // An unknown name that opens with `.` may be an agent folder.
        (".$X/skills/a/b.md", skills),
        ("~/.glance/$X/a.md", home),
        (
            "~/.cursor/$X/a.md",
            "it is under .cursor/, a control surface",
        ),
    ] {
        assert_eq!(unresolved("/nowhere", raw).as_deref(), Some(why), "{raw}");
    }
}

#[test]
fn an_unknown_folder_alone_is_no_risk() {
    for raw in [
        "$X/a.md",
        "$X/skills/a.md",
        "$X/hooks/a.md",
        "$X/hooks.json",
        "$X/.cache/hooks.json",
        "$X/.cache/hooks/x.cfg",
        ".$X/hooks/a.md",
        "$X/.cache/skills/a.md",
        "/skills/$X/a.md",
        "src/$X/a.txt",
    ] {
        assert_eq!(unresolved("/nowhere", raw), None, "{raw}");
    }
    // Resolvable, so its surface is the answer.
    assert_eq!(unresolved("/nowhere", "~/.claude/settings.json"), None);
}

#[cfg(unix)]
#[test]
fn a_link_neither_hides_nor_leaves_the_guards_folder() {
    let scratch = crate::tests::Scratch::new();
    let root = scratch.path();
    for dir in [".glance/away", "elsewhere"] {
        std::fs::create_dir_all(format!("{root}/{dir}")).expect("a directory");
    }
    std::os::unix::fs::symlink(".glance", format!("{root}/into")).expect("a link");
    std::os::unix::fs::symlink("../elsewhere", format!("{root}/.glance/out")).expect("a link");
    for raw in ["into/$X/a.md", ".glance/out/$X/a.md"] {
        assert!(unresolved(root, raw).is_some(), "{raw}");
    }
    assert_eq!(unresolved(root, "elsewhere/$X/a.md"), None);
}

#[test]
fn an_unknown_folder_does_not_hide_the_guards_program() {
    let program = "its literal text names bin/glance-guard, the Glance guard's own program";
    for raw in [
        "$(brew --prefix)/bin/glance-guard",
        "${CARGO_HOME}/bin/glance-guard",
        "$X/bin/glance-guard.exe",
    ] {
        let why = unresolved("/nowhere", raw);
        assert_eq!(why.as_deref(), Some(program), "{raw}");
    }
    // The guard's own repository has this name, and another package may.
    for raw in ["$X/glance-guard/a.md", "$X/node_modules/glance-guard/a.txt"] {
        assert_eq!(unresolved("/nowhere", raw), None, "{raw}");
    }
}

#[test]
fn a_name_is_a_surface_wherever_it_lands() {
    let skills = "it is under skills/, which the agent loads as a skill";
    for (raw, why) in [
        (
            " CLAUDE.md ",
            "CLAUDE.md is a control surface, wherever it lands",
        ),
        (
            "a\\settings.local.json",
            "settings.local.json is the agent's settings file, wherever it lands",
        ),
        ("a/.cursor/b", "it is under .cursor/, a control surface"),
        ("./Skills/a", skills),
        ("docs/.agents/skills/a", skills),
        (".$X/skills/a", skills),
        (
            "hooks/a.md",
            "it is under hooks/, which the agent loads as behaviour",
        ),
        (
            "agents/a.md",
            "it is under agents/, which the agent loads as behaviour",
        ),
        (
            ".git/hooks",
            "it is under a git hooks folder, a control surface",
        ),
        (
            "$X/.git//hooks/pre-commit",
            "it is under a git hooks folder, a control surface",
        ),
    ] {
        assert_eq!(name_risk(raw).as_deref(), Some(why), "{raw}");
    }
    for raw in [
        "",
        " ",
        "out.txt",
        "index.ts",
        "src/hooks/useAuth.ts",
        "app/commands/build.py",
        "docs/skills/a.md",
        "docs/.cache/skills/a",
        "skills",
        "claude.md",
    ] {
        assert_eq!(
            name_risk(raw).is_some(),
            cfg!(any(windows, target_os = "macos")) && raw == "claude.md",
            "{raw}"
        );
    }
}

/// `T10`, and the same for the other rules that look ahead.
#[test]
fn a_path_that_repeats_one_part_200_000_times_is_still_judged() {
    let part = ".git/modules/".repeat(200_000);
    assert_eq!(unresolved("/nowhere", &format!("$X/{part}x")), None);
    assert_eq!(name_risk(&format!("{part}x")), None);
    for part in [
        "$(npm root ",
        "$(npm root `npm root`",
        "`npm root",
        "$(",
        "node_modules/",
        "a/",
        "skills/",
    ] {
        let _ = unresolved("/nowhere", &format!("{}$X/x", part.repeat(200_000)));
    }
}

#[test]
fn a_windsurf_folder_is_a_surface_unresolved_or_by_name() {
    let why = "it is under .windsurf/, a control surface";
    let home = "/home/u";
    assert_eq!(
        unresolved(home, "$X/.windsurf/rules/a.md").as_deref(),
        Some(why)
    );
    assert_eq!(name_risk("a/.windsurf/rules/a.md").as_deref(), Some(why));
}
