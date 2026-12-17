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
fn a_file_that_cannot_be_read_grants_nothing() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    for body in [
        "{",
        "null",
        "[]",
        r#"{"allow": "t", "write_paths": {"0": "/p"}}"#,
    ] {
        let project = Project::new(&machine, scratch.path());
        std::fs::create_dir_all(project.state_dir()).expect("a directory");
        std::fs::write(project.state_file(FILE), body).expect("a file");
        assert!(project.allowed_tools().is_empty(), "{body}");
        assert!(project.allowed_write_paths().is_empty(), "{body}");
    }
}
