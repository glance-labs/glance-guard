use super::*;
use crate::project::tests::{machine, write};
use crate::tests::Scratch;

const NEW: &str = r#"{"dependencies": {"New": "1"}}"#;

/// What an install in `dir` gained in session `s`, after a save of `path`.
fn gained(scratch: &Scratch, saved_as: &str, dir: &str, session: &str) -> Vec<Dependency> {
    let machine = machine(scratch);
    let at = |path: &str| machine::resolve(scratch.path(), path);
    let real = |path: &str| machine::canonical(&at(path));
    write(scratch, "real/package.json", "{}");
    let project = Project::new(&machine, scratch.path());
    let mut history = project.manifest_history("s");
    history.save(&[real(saved_as)]).expect("it is saved");
    write(scratch, "real/package.json", NEW);
    let history = project.manifest_history(session);
    history.gained(&Reads::Npm(at(dir))).to_vec()
}

#[test]
fn a_manifest_is_found_again_from_another_directory_and_spelling() {
    let scratch = Scratch::new();
    write(&scratch, "real/sub/x", "");
    let new = [Dependency::Package("new".to_owned())];
    let path = "real/sub/../package.json";
    assert_eq!(gained(&scratch, path, "real/sub", "s"), new);
    assert_eq!(gained(&scratch, path, "real", "another"), []);
}

#[cfg(unix)]
#[test]
fn a_manifest_behind_a_link_is_the_same_manifest() {
    let scratch = Scratch::new();
    write(&scratch, "real/x", "");
    let at = |dir: &str| machine::resolve(scratch.path(), dir);
    std::os::unix::fs::symlink(at("real"), at("link")).expect("a link");
    let new = [Dependency::Package("new".to_owned())];
    assert_eq!(gained(&scratch, "link/package.json", "real", "s"), new);
}

/// What was saved before the limit still counts.
#[test]
fn a_session_saves_manifests_up_to_a_limit() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let names: Vec<String> = (0..150_000).map(|n| format!("\"p{n}\":\"1\"")).collect();
    let body = format!("{{\"dependencies\":{{{}}}}}", names.join(","));
    let project = Project::new(&machine, scratch.path());
    for n in 0..8 {
        let name = format!("d{n}/package.json");
        write(&scratch, &name, &body);
        let path = machine::canonical(&machine::resolve(scratch.path(), &name));
        let mut history = project.manifest_history("s");
        history.save(&[path]).expect("saved, or over the limit");
    }
    let saved = project.manifest_history("s").written.len();
    assert!((1..8).contains(&saved), "{saved}");
}

#[test]
fn a_manifest_too_large_to_read_gains_nothing() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    write(&scratch, "package.json", " ".repeat(2 * 1024 * 1024 + 1));
    let project = Project::new(&machine, scratch.path());
    let mut history = project.manifest_history("s");
    let path = machine::canonical(&machine::resolve(scratch.path(), "package.json"));
    history.save(&[path]).expect("nothing to save");
    assert!(history.is_empty());
}
