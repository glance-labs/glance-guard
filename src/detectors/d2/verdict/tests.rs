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
fn a_long_target_keeps_its_ends() {
    let shown = |target: &str| shorten(target, "/home/me");
    let long = format!("/home/me/.claude/{}/memory/a.md", "x".repeat(60));
    #[cfg(unix)]
    assert_eq!(shown(&long), "~/.claude/…/memory/a.md");
    assert_eq!(shown("/home/me2/a"), "/home/me2/a");
    assert_eq!(
        shown(&long.replace('x', "")),
        long.replace('x', "").replace("/home/me", "~")
    );
    let few = format!("a/b/c/{}", "x".repeat(80));
    assert_eq!(shown(&few), few);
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
