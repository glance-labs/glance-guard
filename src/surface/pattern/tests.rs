use super::*;

fn lit(text: &str) -> Part {
    Part::Literal(text.to_owned())
}

fn glob(text: &str) -> Part {
    Part::Glob(text.to_owned())
}

const UNKNOWN: Part = Part::Unknown { splits: false };

fn surface(parts: &[Part]) -> Option<&'static str> {
    glob_surface(&Word(parts.to_vec()))
}

#[test]
fn an_unknown_name_with_a_harmless_extension_keeps_its_folder() {
    let named = |parts: &[Part]| with_inert_name(&Word(parts.to_vec()));
    assert_eq!(
        named(&[
            lit("a/.claude/b"),
            lit("c-"),
            UNKNOWN,
            lit("-x"),
            lit(".txt")
        ]),
        Some(Word(vec![lit("a/.claude/"), lit("__glance_inert__-x.txt")]))
    );
    assert_eq!(
        named(&[UNKNOWN, lit("/a/"), glob("*"), lit(".log")]),
        Some(Word(vec![UNKNOWN, lit("/a/"), lit("__glance_inert__.log")]))
    );
    for parts in [
        vec![lit("a/b.txt")],
        vec![UNKNOWN, lit(".txt")],
        vec![lit("a/"), UNKNOWN, lit(".md")],
        vec![lit("a/"), UNKNOWN, lit("/b.txt")],
        vec![lit("a/"), UNKNOWN, lit("txt")],
        vec![lit("a/"), UNKNOWN],
        vec![lit("a/"), Part::Unknown { splits: true }, lit(".txt")],
        vec![],
    ] {
        assert_eq!(named(&parts), None, "{parts:?}");
    }
}

#[test]
fn a_glob_is_matched_against_every_surface_name() {
    for (text, name) in [
        (".cl*", ".claude"),
        ("*", ".cursor"),
        (".mcp.js?n", ".mcp.json"),
        ("[A-C]LAUDE.md", "CLAUDE.md"),
        ("[^b]ettings.local.json", "settings.local.json"),
        ("@(x|y)", ".cursor"),
        ("[!x]", ".cursor"),
    ] {
        assert_eq!(
            surface(&[lit("a/"), glob(text), lit("/b")]),
            Some(name),
            "{text}"
        );
    }
    for text in ["*.txt", "?", ".cl*x", "[", "[a", "\\*", ".claud[a-d]", "b*"] {
        assert_eq!(surface(&[glob(text)]), None, "{text}");
    }
    // Only a component with a glob in it: the rest is another rule's.
    assert_eq!(surface(&[lit(".claude/"), UNKNOWN]), None);
    assert_eq!(surface(&[lit(".claude/"), glob("b*")]), None);
    assert_eq!(
        surface(&[lit(".cl"), UNKNOWN, glob("?"), lit("e/x")]),
        Some(".claude")
    );
}

#[test]
fn a_glob_names_a_skills_folder_only_where_an_agent_reads_it() {
    let skills = Some("skills");
    assert_eq!(surface(&[glob("skill?")]), skills);
    assert_eq!(surface(&[lit("./"), glob("skill?"), lit("/a")]), skills);
    assert_eq!(surface(&[lit("a/.agents/"), glob("skill?")]), skills);
    assert_eq!(surface(&[lit(".OpenCode/"), glob("skill?")]), skills);
    assert_eq!(surface(&[lit(".cache/"), glob("skill?")]), None);
    // A name the guard cannot read may be an agent folder.
    assert_eq!(surface(&[glob(".a*"), lit("/skills/a")]), skills);
    assert_eq!(surface(&[glob("_agent?"), lit("/skills")]), skills);
    assert_eq!(surface(&[glob(".cache?"), lit("/skills/a")]), None);
    assert_eq!(
        surface(&[lit("."), UNKNOWN, lit("/"), glob("skill?")]),
        skills
    );
    assert_eq!(surface(&[lit("src/"), glob("skill?")]), None);
    assert_eq!(surface(&[lit("/"), glob("skill?")]), None);
    assert_eq!(surface(&[UNKNOWN, lit("/"), glob("skill?")]), None);
    assert_eq!(surface(&[glob("b*"), lit("/skills/a")]), None);
}

#[test]
fn a_character_class_is_read_as_the_recorded_version_read_it() {
    let fits = |text: &str, name: &str| matches(&tokens(&glob(text)), name);
    assert!(fits("[a-cx-z]", "b") && fits("[a-cx-z]", "y") && !fits("[a-cx-z]", "d"));
    assert!(fits("[a-]", "-") && fits("[-a]", "-") && fits("[a-c-e]", "-"));
    assert!(fits("[\\.]", "\\") && fits("[\\.]", "."));
    assert!(fits("[^]", "[") && fits("[^]]", "a]") && !fits("[^]]", "a"));
    assert!(fits("[[:alpha:]]", "a]") && !fits("[[:alpha:]]", "z]"));
    assert!(!fits("[]a]", "a") && !fits("[]a]", "]"));
    assert!(fits("[é-ü]", "ö"));
    // A class no shell can match is not proof that the word is harmless.
    assert!(fits("[z-a]", "q"));
}

#[test]
fn a_huge_glob_is_still_matched() {
    for text in ["[", "[a", "*", "*?", "[]", "[z-a]", "("] {
        let _ = surface(&[glob(&text.repeat(200_000)), lit(&"/x".repeat(200_000))]);
    }
    let many = vec![glob("*a"); 50_000];
    assert_eq!(surface(&many), None);
}

#[test]
fn only_a_glob_fits_another_name() {
    for text in [
        "*",
        "glance*",
        "gl?nce-guard",
        "[a-g]lance-guard",
        "[!a]lance-guard",
        "+(x)",
    ] {
        assert_eq!(glob_fits(text, "glance-guard"), text != "+(x)", "{text}");
    }
    // Before a `(` these open an extended glob, which can be anything.
    assert!(glob_fits("@(a|b)*", "glance-guard"));
    for text in [
        "glance-guard",
        "a@*",
        "a+*",
        "[!g]lance-guard",
        "glance",
        "*.bak",
    ] {
        assert!(!glob_fits(text, "glance-guard"), "{text}");
    }
}

#[test]
fn a_glob_can_name_the_windsurf_folder() {
    let rules = [glob(".winds*"), lit("/rules/a.md")];
    assert_eq!(surface(&rules), Some(".windsurf"));
}
