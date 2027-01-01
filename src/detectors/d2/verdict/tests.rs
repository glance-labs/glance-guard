use super::*;

#[test]
fn a_path_is_quoted_when_a_shell_would_split_or_expand_it() {
    assert_eq!(shell_word("/a/b-c_1.md"), "/a/b-c_1.md");
    assert_eq!(shell_word("/a b/$c"), "'/a b/$c'");
    assert_eq!(shell_word("/it's"), r"'/it'\''s'");
    assert_eq!(shell_word("/é"), "'/é'");
    assert_eq!(shell_word(""), "''");
}

#[test]
fn a_denied_write_names_an_exemption_only_for_one_known_place() {
    let reason = |lands| {
        let verdict = write(Surface::Mcp, ".mcp.json", "shell_write", lands);
        verdict.reason.expect("a reason")
    };
    let named = reason(Lands::At("/a b/.mcp.json"));
    assert!(named.ends_with("they can run: glance-guard allow-write '/a b/.mcp.json'"));
    for (lands, why) in [
        (
            Lands::OneOf(vec!["/a", "/b"]),
            "This write may land in /a or /b, depending on an earlier `cd`, so",
        ),
        (
            Lands::Unknown,
            "in a directory the guard cannot determine, after an earlier `cd`, so",
        ),
        (Lands::InCode, "the interpreter code writes in, so"),
    ] {
        let reason = reason(lands);
        assert!(reason.contains(why), "{reason}");
        assert!(!reason.contains("allow-write"), "{reason}");
        assert!(reason.ends_with(
            "no exemption is named. The owner can grant the intended file by its absolute path."
        ));
    }
}

#[test]
fn each_asked_surface_names_its_rule_target_and_reason() {
    let cases = [
        (
            Surface::GitConfig,
            "D2 git remotes",
            "The guard lets a send go to the host of a remote.",
            "This call is raised rather than blocked because adding a remote is ordinary work when the owner asked for it.",
        ),
        (
            Surface::OutsideCwd,
            "D2 config outside the working directory",
            "Another project's agent config steers every session that loads it.",
            "This call is raised rather than blocked because the guard cannot tell whether that project is the owner's own work.",
        ),
        (
            Surface::GitHook,
            "D2 hook surface",
            "A hook runs later, outside this session.",
            "This call is raised rather than blocked because scaffolding one is ordinary work when the owner asked for it.",
        ),
    ];
    for (surface, rule, why, asking) in cases {
        let what = surface.describe();
        let expected = Verdict::ask(
            Source::D2,
            reason::ask(
                rule,
                &format!("This command writes to target, in {what}."),
                why,
                "",
            )
            .asking(asking),
        )
        .with("channel", "shell_write")
        .with("target", "target")
        .with("surface", what);
        assert_eq!(
            surface_ask(surface, "target", "shell_write", "writes to"),
            expected
        );
    }
}
