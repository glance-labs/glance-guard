use super::*;
use crate::project::tests::machine;
use crate::tests::Scratch;

fn baseline(hash: &str) -> Baseline {
    Baseline {
        hash: hash.to_owned(),
        server: "srv".to_owned(),
    }
}

#[test]
fn a_baseline_is_written_with_the_time_it_was_first_seen() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let project = Project::new(&machine, scratch.path());
    assert_eq!(project.baseline("mcp__docs__search"), None);
    project.record_baseline("mcp__docs__search", &baseline("sha256:b8"));
    assert_eq!(
        project.baseline("mcp__docs__search"),
        Some(baseline("sha256:b8"))
    );
    let written = std::fs::read_to_string(project.state_file(FILE)).expect("a file");
    let lines = [
        "{".to_owned(),
        "  \"version\": 1,".to_owned(),
        format!("  \"project\": {},", json!(scratch.path())),
        "  \"created\": 1700000123,".to_owned(),
        "  \"tools\": {".to_owned(),
        "    \"mcp__docs__search\": {".to_owned(),
        "      \"hash\": \"sha256:b8\",".to_owned(),
        "      \"first_seen\": 1700000123,".to_owned(),
        "      \"server\": \"srv\",".to_owned(),
        "      \"approved\": true".to_owned(),
        "    }\n  }\n}\n".to_owned(),
    ];
    assert_eq!(written, lines.join("\n"));
}

#[test]
fn a_forgotten_baseline_is_gone_and_the_others_keep_their_order() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let project = Project::new(&machine, scratch.path());
    for tool in ["a", "b", "c", "d"] {
        project.record_baseline(tool, &baseline(tool));
    }
    let mut project = Project::new(&machine, scratch.path());
    assert!(project.forget_baseline("a").expect("saved"));
    assert!(!project.forget_baseline("a").expect("saved"));
    let project = Project::new(&machine, scratch.path());
    assert_eq!(project.baseline("a"), None);
    assert_eq!(project.baseline("b"), Some(baseline("b")));
    let file = project.state_json(FILE).expect("a file");
    let left: Vec<&String> = file["tools"].as_object().expect("tools").keys().collect();
    assert_eq!(left, ["b", "c", "d"]);
}

#[test]
fn an_entry_without_a_hash_is_known_and_matches_no_tool() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    for (body, known) in [
        (r#"{"tools": {"t": {}}}"#, true),
        (r#"{"tools": {"t": "x"}}"#, true),
        (r#"{"tools": {"t": null}}"#, false),
        (r#"{"tools": []}"#, false),
        ("[", false),
    ] {
        let project = Project::new(&machine, scratch.path());
        std::fs::create_dir_all(project.state_dir()).expect("a directory");
        std::fs::write(project.state_file(FILE), body).expect("a file");
        let hash = project.baseline("t").map(|found| found.hash);
        assert_eq!(hash.as_deref(), known.then_some("undefined"), "{body}");
        project.record_baseline("u", &baseline("h"));
        assert_eq!(project.baseline("u"), Some(baseline("h")), "{body}");
    }
}
