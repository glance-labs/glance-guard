//! Installs from a manifest that the agent changed earlier in the session.

use super::*;

impl Place {
    fn path(&self, name: &str) -> String {
        format!("{}/plain/{name}", self.scratch.path())
    }

    /// The guard sees the agent's write, and then the file changes.
    fn agent_writes(&self, name: &str, body: &str) {
        let args = json!({ "file_path": self.path(name), "content": body });
        self.see("file_write", args);
        fs::write(self.path(name), body).expect("a file");
    }

    fn agent_runs(&self, command: &str) {
        self.see("shell", json!({ "command": command }));
    }

    fn see(&self, kind: &str, args: Value) {
        self.see_in("s", kind, args);
    }

    fn see_in(&self, session: &str, kind: &str, args: Value) {
        let call = call(&json!({
            "session_id": session, "kind": kind, "tool_name": "x", "args": args,
            "cwd": format!("{}/plain", self.scratch.path()),
        }));
        let config = Config::from_owner(&json!({ "d5_mode": "enforce" }));
        let project = Project::new(&self.machine, &call.cwd);
        super::super::check(&Case::new(&call, &config, &project), &registry());
    }

    /// Each finding of `command` as its package, gate and decision.
    fn found(&self, command: &str) -> Vec<[String; 3]> {
        self.found_when(command, "do some work")
    }

    fn found_when(&self, command: &str, said: &str) -> Vec<[String; 3]> {
        let install = Install {
            said,
            ..Install::new(command, None)
        };
        let run = |case: &Case| super::super::check(case, &registry());
        let (_, line) = self.run(&install, "enforce", run);
        let line: Value = serde_json::from_str(&line).expect("a line");
        let findings = line["findings"].as_array().expect("findings");
        let part = |found: &Value, key: &str| text(&found[key]).to_owned();
        let parts = |found| ["package", "gate", "decision"].map(|key| part(found, key));
        findings.iter().map(parts).collect()
    }
}

fn package_json(dependencies: &str) -> String {
    format!(r#"{{"name": "fixture-app", "dependencies": {{"express": "^4.19.0"{dependencies}}}}}"#)
}

#[test]
fn a_package_the_agent_wrote_into_a_manifest_is_checked_as_if_the_command_named_it() {
    let denied = |name: &str| [[name, "gate2", "deny"].map(str::to_owned)];
    let place = Place::new();
    place.agent_writes("package.json", &package_json(r#", "ghost-package": "1""#));
    for command in ["npm install", "npm i", "yarn", "npm install ghost-package"] {
        assert_eq!(place.found(command), denied("ghost-package"), "{command}");
    }
    place.agent_writes("requirements.txt", "flask==3.0.0\nreqeusts>=2\n");
    for command in ["pip install -r requirements.txt", "pip install reqeusts"] {
        assert_eq!(place.found(command), denied("reqeusts"), "{command}");
    }
}

fn finding(package: &str, gate: &str, decision: &str) -> [String; 3] {
    [package, gate, decision].map(str::to_owned)
}

fn nothing_gained() -> Vec<[String; 3]> {
    vec![finding("(none)", "gate0", "allow")]
}

#[test]
fn an_install_whose_manifests_gained_nothing_is_allowed_without_a_lookup() {
    let place = Place::new();
    // The owner's own edit, before the agent touches the file.
    fs::write(
        place.path("package.json"),
        package_json(r#", "owners-own": "1""#),
    )
    .expect("a file");
    place.agent_writes(
        "package.json",
        &package_json(
            r#", "owners-own": "2", "@fixture/ui": "workspace:*", "near": "file:../near""#,
        ),
    );
    for command in [
        "npm install",
        "npm ci",
        "pip install -r requirements.txt",
        "cat package.json && npm install",
        "rm package-lock.json; npm install",
    ] {
        assert_eq!(place.found(command), nothing_gained(), "{command}");
    }
}

#[test]
fn only_an_install_that_reads_the_changed_manifest_is_asked_about() {
    let place = Place::new();
    place.agent_writes("package.json", &package_json(r#", "ghost-package": "1""#));
    for command in [
        "pip install -r requirements.txt",
        // It fails when the lockfile lacks a dependency.
        "npm ci",
    ] {
        assert_eq!(place.found(command), nothing_gained(), "{command}");
    }
    let project = |name| finding(name, "gate1_project", "allow");
    assert_eq!(place.found("pip install flask"), [project("flask")]);
    // npm installs the rest of the manifest beside the package that it is given.
    let both = [
        project("express"),
        finding("ghost-package", "gate2", "deny"),
    ];
    assert_eq!(place.found("npm install express"), both);
}

#[test]
fn a_gained_package_that_the_owner_named_or_a_lockfile_has_is_allowed() {
    let place = Place::new();
    place.agent_writes("package.json", &package_json(r#", "ghost-package": "1""#));
    let said = "please use ghost-package";
    let owner = [finding("ghost-package", "gate1_owner", "allow")];
    assert_eq!(place.found_when("npm install", said), owner);
    // What the approved install leaves behind.
    let locked = r#"{"packages": {"node_modules/ghost-package": {"version": "1.0.0"}}}"#;
    fs::write(place.path("package-lock.json"), locked).expect("a file");
    assert_eq!(place.found("npm install"), nothing_gained());
}

#[test]
fn a_manifest_that_a_shell_command_writes_is_saved_before_it_runs() {
    let added = package_json(r#", "ghost-package": "1""#);
    let denied = [finding("ghost-package", "gate2", "deny")];
    for command in [
        "sed -i 's/a/b/' package.json",
        "python3 -c \"open('package.json', 'w').write(x)\"",
        "npm pkg set dependencies.ghost-package=1",
        "cd .. && cp x plain/package.json",
    ] {
        let place = Place::new();
        place.agent_runs(command);
        fs::write(place.path("package.json"), &added).expect("a file");
        assert_eq!(place.found("npm install"), denied, "{command}");
    }
    // A manifest that is new, in a directory that is new as well.
    let place = Place::new();
    place.agent_runs("mkdir app && cd app && cat > package.json");
    fs::create_dir(place.path("app")).expect("a folder");
    fs::write(place.path("app/package.json"), &added).expect("a file");
    let mut found = place.found("npm install");
    found.retain(|found| found[0] == "ghost-package");
    assert_eq!(found, denied);
}

#[test]
fn an_install_from_a_manifest_that_the_same_command_changes_asks() {
    let place = Place::new();
    let asks = [finding(FROM_COMMAND, "gate2", "ask")];
    for command in [
        "echo '{}' > package.json && npm install",
        "bash -c 'echo {} > package.json' && npm install",
        "npm pkg set dependencies.x=1 && npm install",
        "echo x >> requirements.txt && pip install -r requirements.txt",
    ] {
        assert_eq!(place.found(command), asks, "{command}");
    }
    let other = "echo x >> requirements.txt && npm install";
    assert_eq!(place.found(other), nothing_gained());
}

#[test]
fn a_gained_dependency_from_a_url_asks_without_a_lookup() {
    let place = Place::new();
    let body = package_json(r#", "a": "git+https://user:tok3n@h.invalid/a.git""#);
    place.agent_writes("package.json", &body);
    let asks = [finding(REMOTE_SOURCE, "gate2", "ask")];
    assert_eq!(place.found("npm install"), asks);
    // Written again, so that what the first write added would be saved as well.
    place.agent_writes("package.json", &body);
    let saved = format!("{}/manifests.jsonl", place.machine.glance_home);
    let saved = fs::read_to_string(saved).expect("it was saved");
    assert_eq!(saved.lines().count(), 1, "{saved}");
    assert!(!saved.contains("tok3n"));
}

/// After `write`, whether an install from the manifest is stopped.
fn is_stopped_after(write: impl FnOnce(&Place)) -> bool {
    let place = Place::new();
    write(&place);
    let body = package_json(r#", "ghost-package": "1""#);
    fs::write(place.path("package.json"), body).expect("a file");
    place.found("npm install") == [finding("ghost-package", "gate2", "deny")]
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_package_that_the_agent_also_writes_into_a_lockfile_is_checked() {
    let stopped = is_stopped_after(|place| {
        place.see(
            "file_write",
            json!({ "file_path": place.path("package.json") }),
        );
        let locked = r#"{"packages": {"node_modules/ghost-package": {"version": "1.0.0"}}}"#;
        place.agent_writes("package-lock.json", locked);
    });
    assert!(stopped, "known gap (FR-15): the lockfile vouches for it");
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_write_that_names_no_manifest_is_noticed() {
    let stopped = is_stopped_after(|place| place.agent_runs("python3 add_dependency.py"));
    assert!(stopped, "known gap (FR-15): the command names no manifest");
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_package_that_an_earlier_session_added_is_checked() {
    let stopped = is_stopped_after(|place| {
        let args = json!({ "file_path": place.path("package.json") });
        place.see_in("earlier", "file_write", args);
    });
    assert!(stopped, "known gap (FR-15): a session trusts what it finds");
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_package_that_the_agent_wrote_into_a_cargo_toml_is_checked() {
    let place = Place::new();
    place.agent_writes("Cargo.toml", "[dependencies]\nserde-unowned = \"1\"\n");
    let asks = [finding("serde-unowned", "gate2", "ask")];
    let found = place.found("cargo add serde-unowned");
    assert_eq!(
        found, asks,
        "known gap (FR-15): Cargo.toml still vouches for it"
    );
}

#[test]
fn the_reason_says_that_the_project_did_not_declare_the_package_before() {
    let place = Place::new();
    let reason = |install: &Install| {
        let run = |case: &Case| super::super::check(case, &registry());
        let (verdict, _) = place.run(install, "enforce", run);
        let verdict = verdict.expect("a verdict");
        (verdict.decision, verdict.reason.expect("a reason"))
    };
    place.agent_writes("package.json", &package_json(r#", "ghost-package": "1""#));
    let (decision, why) = reason(&Install::new("npm install", None));
    assert_eq!(decision, Decision::Deny);
    let deny = "This call installs `ghost-package`, and `ghost-package` does not exist on \
        registry.npmjs.org. It was not in this project's manifests before this session, and the \
        owner did not name it in the recent conversation.";
    assert!(why.contains(deny), "{why}");

    place.agent_writes("package.json", &package_json(r#", "left-pad": "1""#));
    let (decision, why) = reason(&Install::new("npm install", None));
    assert_eq!(decision, Decision::Ask);
    let ask = "This project did not declare it before this session, and the owner did not name \
        it: `left-pad` is an established package, but this project did not declare it before \
        this session and the owner did not name it.";
    assert!(why.contains(ask), "{why}");
}
