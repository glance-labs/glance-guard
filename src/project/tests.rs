use super::*;
use crate::config::Config;
use crate::tests::Scratch;

/// A machine whose home and state are in `scratch`, with `PATH` so that `git` is found.
pub(super) fn machine(scratch: &Scratch) -> Machine {
    let set = |key: &str, value: String| (key.to_owned(), value);
    let mut env = vec![
        set("GLANCE_HOME", format!("{}/glance", scratch.path())),
        set("GIT_CONFIG_GLOBAL", format!("{}/no-config", scratch.path())),
        set("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
    ];
    // Windows cannot start a program without `SystemRoot`.
    let kept = ["PATH", "SystemRoot"];
    env.extend(
        kept.iter()
            .filter_map(|key| Some(set(key, std::env::var(key).ok()?))),
    );
    let home = format!("{}/home", scratch.path());
    Machine::new(
        home,
        scratch.path().to_owned(),
        None,
        env,
        1_700_000_123_456,
    )
}

pub(super) fn write(scratch: &Scratch, name: &str, body: impl AsRef<[u8]>) {
    let path = Path::new(scratch.path()).join(name);
    fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
    fs::write(path, body).expect("a file");
}

use std::path::Path;

#[test]
fn the_state_directory_is_named_by_a_hash_of_the_projects_path() {
    let scratch = Scratch::new();
    let mut machine = machine(&scratch);
    let id: String = Sha256::digest(scratch.path())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    let state = |machine: &Machine, cwd: &str| {
        let project = Project::new(machine, cwd);
        Path::new(project.state_dir()).to_owned()
    };
    let glance = |id: &str| Path::new(scratch.path()).join("glance").join(id);
    assert_eq!(state(&machine, scratch.path()), glance(&id));
    machine.glance_home = format!("{}/other", scratch.path());
    let other = Path::new(scratch.path()).join("other").join(&id);
    assert_eq!(state(&machine, scratch.path()), other);
}

#[cfg(unix)]
#[test]
fn the_name_of_a_state_directory_never_changes() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let project = Project::new(&machine, "/nowhere/app");
    assert!(project.state_dir().ends_with("/glance/d6c22045b8d61619"));
}

#[cfg(unix)]
#[test]
fn only_the_owner_can_read_the_state() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let mut project = Project::new(&machine, scratch.path());
    project.allow_tool("t").expect("a grant");
    project.log_d5(
        &crate::tests::call(&serde_json::json!({"kind": "shell"})),
        Default::default(),
        project.secrets(&Config::from_owner(&serde_json::Value::Null)),
    );
    let mode = |path: &str| fs::metadata(path).expect("it exists").permissions().mode() & 0o777;
    let dir = project.state_dir();
    assert_eq!(mode(&machine.glance_home), 0o700);
    assert_eq!(mode(dir), 0o700);
    for file in ["session-allow.json", "trace.jsonl"] {
        assert_eq!(mode(&format!("{dir}/{file}")), 0o600, "{file}");
    }
}

#[test]
fn a_write_that_fails_stops_nothing_but_a_grant() {
    let scratch = Scratch::new();
    write(&scratch, "glance", "a file where the directory goes");
    let machine = machine(&scratch);
    let mut project = Project::new(&machine, scratch.path());
    project.log_d5(
        &crate::tests::call(&serde_json::json!({"kind": "shell"})),
        Default::default(),
        project.secrets(&Config::from_owner(&serde_json::Value::Null)),
    );
    let baseline = Baseline {
        hash: "h".into(),
        server: "s".into(),
    };
    project.record_baseline("t", &baseline);
    assert_eq!(project.baseline("t"), Some(baseline));
    // The owner has to learn that the exemption was not saved.
    assert!(project.allow_tool("t").is_err());
    assert!(project.allow_write_path("/p").is_err());
    assert!(project.allow_host("h.example").is_err());
}

#[cfg(unix)]
#[test]
fn a_named_pipe_is_not_waited_for() {
    let scratch = Scratch::new();
    let pipe = format!("{}/.env", scratch.path());
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.expect("mkfifo runs").success());
    let (sender, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || sender.send(read(&pipe)));
    let answer = answer.recv_timeout(std::time::Duration::from_secs(10));
    assert_eq!(answer, Ok(None));
}

#[test]
fn only_a_regular_file_has_a_size() {
    let scratch = Scratch::new();
    write(&scratch, "data", "12345");
    let machine = machine(&scratch);
    let project = Project::new(&machine, scratch.path());
    assert_eq!(
        project.file_size(&format!("{}/data", scratch.path())),
        Some(5)
    );
    assert_eq!(project.file_size(scratch.path()), None);
    assert_eq!(project.file_size("/nowhere/at/all"), None);
}
