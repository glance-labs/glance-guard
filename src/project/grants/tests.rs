use super::*;
use crate::project::tests::machine;
use crate::tests::Scratch;

#[test]
fn a_grant_is_written_beside_the_ones_before_it() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let mut project = Project::new(&machine, scratch.path());
    let file = project.state_file(FILE);
    let read = || std::fs::read_to_string(&file).expect("the grants");
    project.allow_write_path("/repo/notes.md").expect("a grant");
    assert_eq!(
        read(),
        "{\n  \"allow\": [],\n  \"write_paths\": [\n    \"/repo/notes.md\"\n  ]\n}\n"
    );
    let mut later = Project::new(&machine, scratch.path());
    later.allow_tool("mcp__x__y").expect("a grant");
    assert_eq!(
        read(),
        "{\n  \"allow\": [\n    \"mcp__x__y\"\n  ],\n  \"write_paths\": [\n    \
         \"/repo/notes.md\"\n  ]\n}\n"
    );
    assert_eq!(later.allowed_tools(), ["mcp__x__y"]);
    assert_eq!(later.allowed_write_paths(), ["/repo/notes.md"]);
}

#[test]
fn a_grant_is_saved_once_and_keeps_one_made_meanwhile() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let mut project = Project::new(&machine, scratch.path());
    assert!(project.allowed_tools().is_empty());
    let mut other = Project::new(&machine, scratch.path());
    other.allow_tool("a").expect("a grant");
    project.allow_tool("b").expect("a grant");
    project.allow_tool("b").expect("a grant");
    assert_eq!(project.allowed_tools(), ["a", "b"]);
}

#[test]
fn a_package_is_named_one_way_and_only_with_its_source() {
    for (source, name, id) in [
        ("npm", "lodash", Some("npm:lodash")),
        ("npm", "JSONStream", Some("npm:JSONStream")),
        ("npm", "@acme/ui", Some("npm:@acme/ui")),
        ("pypi", "Typing_Extensions", Some("pypi:typing-extensions")),
        ("pypi", "zope.interface", Some("pypi:zope-interface")),
        ("go", "example.com/~a/b", Some("go:example.com/~a/b")),
        ("npm", "lodash@4", None),
        ("npm", "@acme/ui@1", None),
        ("npm", "owner/repo", None),
        ("pypi", "@acme/ui", None),
        ("pypi", "requests==2", None),
        ("npm", "", None),
        ("npm", "@", None),
        ("npm", "a b", None),
        ("npm", "$(id)", None),
        ("npx", "lodash", None),
    ] {
        assert_eq!(package_id(source, name).as_deref(), id, "{source} {name}");
    }
}

#[test]
fn a_package_is_saved_beside_the_other_grants_and_revoked() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let project = || Project::new(&machine, scratch.path());
    project().allow_tool("t").expect("a grant");
    project().allow_package("npm:a").expect("a grant");
    project().allow_package("npm:b").expect("a grant");
    assert_eq!(project().allowed_packages(), ["npm:a", "npm:b"]);
    assert!(project().revoke_package("npm:a").expect("a change"));
    assert!(!project().revoke_package("npm:a").expect("no change"));
    assert_eq!(project().allowed_packages(), ["npm:b"]);
    assert_eq!(project().allowed_tools(), ["t"]);
}

#[test]
fn a_file_that_cannot_be_read_grants_nothing() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    for body in [
        "{",
        "null",
        "[]",
        r#"{"allow": "t", "write_paths": {"0": "/p"}, "packages": "npm:a"}"#,
    ] {
        let project = Project::new(&machine, scratch.path());
        std::fs::create_dir_all(project.state_dir()).expect("a directory");
        std::fs::write(project.state_file(FILE), body).expect("a file");
        assert!(project.allowed_tools().is_empty(), "{body}");
        assert!(project.allowed_write_paths().is_empty(), "{body}");
        assert!(project.allowed_packages().is_empty(), "{body}");
    }
}
