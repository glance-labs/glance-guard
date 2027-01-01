//! Installs in a repository whose manifests differ from the last commit (ADR-0034).

use super::*;
use crate::project::Project;
use std::path::Path;
use std::process::Command;

const PACKAGE: &str = r#"{"name": "app", "dependencies": {"react": "1", "@acme/ui": "1"}}"#;

struct Repository {
    scratch: Scratch,
    machine: Machine,
}

impl Repository {
    fn new() -> Self {
        let scratch = Scratch::new();
        let root = scratch.path().to_owned();
        let home = format!("{root}/home");
        let machine = Machine::new(home, root, None, Vec::new(), NOW * 1000);
        let it = Self { scratch, machine };
        it.write("package.json", PACKAGE);
        it.write("requirements.txt", "flask==3\nrequests[socks]>=2\n");
        it.write(
            "pyproject.toml",
            "[project]\nname = \"app\"\ndependencies = [\"flask\"]\n",
        );
        it.git(&["init", "-q"]);
        it.commit();
        it
    }

    fn write(&self, name: &str, text: &str) {
        let path = Path::new(self.scratch.path()).join("app").join(name);
        fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        fs::write(path, text).expect("a file");
    }

    fn git(&self, args: &[&str]) {
        self.git_in("", args);
    }

    fn git_in(&self, folder: &str, args: &[&str]) {
        let app = format!("{}/app/{folder}", self.scratch.path());
        let config = [
            "-c",
            "user.name=a",
            "-c",
            "user.email=a@b.invalid",
            "-c",
            "commit.gpgsign=false",
        ];
        let mut git = Command::new("git");
        git.args(["-C", &app]).args(config).args(args);
        let out = git.output().expect("git runs");
        assert!(out.status.success(), "{out:?}");
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["-c", "commit.gpgsign=false", "commit", "-qm", "x"]);
    }

    fn check(&self, command: &str, said: &str) -> Option<Verdict> {
        let call = call(&json!({
            "kind": "shell", "cwd": format!("{}/app", self.scratch.path()),
            "args": { "command": command }, "intent": { "user_turns": [said] },
        }));
        let config = Config::from_owner(&json!({ "d5_mode": "enforce" }));
        let project = Project::new(&self.machine, &call.cwd);
        let registry = Fake::new(|package: &Package| match &*package.name {
            "ghost" => Lookup::Absent,
            _ => Lookup::Present {
                first_publish: Some(0),
            },
        });
        check(&Case::new(&call, &config, &project), &registry)
    }

    /// The packages that stopped the command, each with its decision.
    fn stopped(&self, command: &str) -> Vec<(String, String)> {
        let verdict = self.check(command, "do some work").expect("an install");
        let findings = verdict.detail["findings"].as_array().expect("findings");
        let findings = findings.iter().filter(|one| one["decision"] != "allow");
        let part = |one: &Value, key: &str| text(&one[key]).to_owned();
        findings
            .map(|one| (part(one, "package"), part(one, "decision")))
            .collect()
    }

    fn is_silent(&self, command: &str) {
        assert_eq!(self.stopped(command), [], "{command}");
    }

    fn asks_about(&self, command: &str, package: &str) {
        let want = [(package.to_owned(), "ask".to_owned())];
        assert_eq!(self.stopped(command), want, "{command}");
    }
}

#[test]
fn what_the_last_commit_has_is_never_asked_about() {
    let it = Repository::new();
    for command in [
        "npm install",
        "npm ci",
        "npm i react",
        "pip install -r requirements.txt",
        "pip install -e .",
    ] {
        it.is_silent(command);
    }
    // Neither a new version, a script, nor the order is a new package.
    it.write(
        "package.json",
        r#"{"name": "renamed", "scripts": {"t": "x"}, "dependencies": {"@acme/ui": "2", "react": "9"}}"#,
    );
    it.write(
        "requirements.txt",
        "requests==9\nflask==4 # why\n\n-i https://a.invalid\n",
    );
    it.is_silent("npm install");
    it.is_silent("pip install -r requirements.txt");
}

#[test]
fn only_an_uncommitted_package_is_asked_about() {
    let it = Repository::new();
    it.write(
        "package.json",
        r#"{"dependencies": {"react": "1", "@acme/ui": "1", "Left_pad": "1"}}"#,
    );
    for command in [
        "npm install",
        "npm i Left_pad",
        "yarn",
        "mkdir x; cd x && pnpm add react",
        "bash -c 'npm install'",
    ] {
        it.asks_about(command, "Left_pad");
    }
    it.is_silent("npm ci");
    it.is_silent("pip install -r requirements.txt");

    it.write("requirements.txt", "flask\nrequests\nnumpy>=1 # x\n");
    it.asks_about("pip install -r requirements.txt", "numpy");
    it.asks_about("pip install numpy", "numpy");
    it.is_silent("pip install -e .");
}

#[test]
fn a_committed_package_is_settled_whoever_added_it() {
    let it = Repository::new();
    it.write("requirements.txt", "flask\nrequests\nnumpy\n");
    it.asks_about("pip install -r requirements.txt", "numpy");
    it.commit();
    it.is_silent("pip install -r requirements.txt");
}

#[test]
fn an_installed_package_is_not_asked_about_again() {
    let it = Repository::new();
    it.write(
        "package.json",
        r#"{"dependencies": {"react": "1", "@new/a": "1"}}"#,
    );
    it.asks_about("npm install", "@new/a");
    it.write("node_modules/@new/a/package.json", "{}");
    it.is_silent("npm install");

    it.write("requirements.txt", "flask\ntyping-extensions\n");
    it.asks_about("pip install -r requirements.txt", "typing-extensions");
    it.write(
        ".venv/lib/python3.13/site-packages/typing_extensions-4.1.dist-info/METADATA",
        "",
    );
    it.is_silent("pip install -r requirements.txt");
}

#[test]
fn one_reason_names_every_uncommitted_package() {
    let it = Repository::new();
    it.write(
        "package.json",
        r#"{"dependencies": {"react": "1", "ghost": "1", "b": "1"}}"#,
    );
    let verdict = it.check("npm install", "do some work").expect("a verdict");
    let why = "This call installs `ghost`, and `ghost` does not exist on registry.npmjs.org (not \
        committed yet: `ghost`, `b`). It is not in this project's last commit, and the owner did \
        not name it in the recent conversation.";
    let remedy = "If the name is right, the owner can approve it by naming the package directly \
        in their next message.";
    assert!(verdict.is_deny());
    assert_eq!(verdict.reason, Some(reason::deny(RULE, why, remedy)));

    it.write(
        "package.json",
        r#"{"dependencies": {"react": "1", "b": "1"}}"#,
    );
    let verdict = it.check("npm install", "do some work").expect("a verdict");
    let why = "The name is not in this project's last commit and was not named by the owner: `b` \
        is an established package, but it is not in this project's last commit and the owner did \
        not name it.";
    let what = "This call has `npm` install `b`.";
    assert_eq!(
        verdict.reason,
        Some(reason::ask(RULE, what, why, "").text())
    );
    let named = it.check("npm install", "add b please").expect("a verdict");
    assert_eq!(named.decision, Decision::Allow);
}

#[test]
fn a_command_that_writes_the_manifest_it_installs_from_asks() {
    let it = Repository::new();
    for command in [
        "echo ghost >> requirements.txt && pip install -r requirements.txt",
        "cp /tmp/x package.json && npm install",
        "sed -i s/a/b/ package.json; npm i",
    ] {
        it.asks_about(command, FROM_COMMAND);
    }
    it.is_silent("echo x >> notes.txt && npm install");
    it.is_silent("cat package.json && npm install");
    it.is_silent("cp package.json ../package.json && npm install");
}

#[test]
fn a_package_of_the_workspace_or_a_path_is_not_asked_about() {
    let it = Repository::new();
    it.write(
        "package.json",
        r#"{"workspaces": ["packages/*"], "dependencies": {"react": "1", "ui": "1", "a": "workspace:*", "b": "file:../b"}}"#,
    );
    it.write(
        "packages/ui/package.json",
        r#"{"name": "ui", "dependencies": {"new": "1"}}"#,
    );
    it.asks_about("npm install", "new");
    it.asks_about("cd packages/ui && npm install", "new");
    it.write("requirements.txt", "flask\n./local\n-e .\n");
    it.is_silent("pip install -r requirements.txt");
}

#[test]
fn an_uncommitted_address_asks_and_is_not_shown() {
    let it = Repository::new();
    it.write(
        "package.json",
        r#"{"dependencies": {"react": "1", "p": "git+https://u:tok3n@h.invalid/p.git"}}"#,
    );
    it.asks_about("npm install", REMOTE_SOURCE);
    let verdict = it.check("npm install", "").expect("a verdict");
    assert!(!format!("{verdict:?}").contains("tok3n"));
    it.write("requirements.txt", "flask\np @ git+https://h.invalid/p\n");
    it.asks_about("pip install -r requirements.txt", REMOTE_SOURCE);
}

#[test]
fn without_a_commit_the_manifests_vouch_for_what_they_have() {
    let it = Repository::new();
    it.write("package.json", r#"{"dependencies": {"new": "1"}}"#);
    fs::remove_dir_all(format!("{}/app/.git", it.scratch.path())).expect("removed");
    it.is_silent("npm install");
    it.git(&["init", "-q"]);
    it.is_silent("npm install");
}

#[test]
fn a_repository_inside_another_is_compared_with_its_own_commit() {
    let it = Repository::new();
    it.write(
        "package.json",
        r#"{"workspaces": ["p/*"], "dependencies": {"react": "1"}}"#,
    );
    it.write("p/sub/package.json", r#"{"dependencies": {"ghost": "1"}}"#);
    it.git_in("p/sub", &["init", "-q"]);
    it.git_in("p/sub", &["add", "-A"]);
    it.git_in("p/sub", &["commit", "-qm", "x"]);
    it.is_silent("npm install");
    it.is_silent("cd p/sub && npm install");
    it.is_silent("npm install --prefix p/sub");
    it.write(
        "p/sub/package.json",
        r#"{"dependencies": {"ghost": "1", "b": "1"}}"#,
    );
    it.asks_about("npm install", "b");
}

#[test]
fn a_package_is_found_by_the_name_it_is_installed_under() {
    let it = Repository::new();
    it.write(
        "package.json",
        r#"{"dependencies": {"react": "patch:react@1#x", "hub": "github:o/hub", "four": "npm:lodash@4"}}"#,
    );
    let ask = |name: &str| (name.to_owned(), "ask".to_owned());
    let mut stopped = it.stopped("npm install");
    stopped.sort();
    assert_eq!(stopped, [ask(REMOTE_SOURCE), ask("lodash")]);
    it.write("node_modules/hub/package.json", "{}");
    it.write("node_modules/four/package.json", "{}");
    it.is_silent("npm install");

    it.write("requirements.txt", "flask\nruamel.yaml\n");
    it.asks_about("pip install -r requirements.txt", "ruamel.yaml");
    it.write(
        "venv/Lib/site-packages/ruamel_yaml-0.18.dist-info/METADATA",
        "",
    );
    it.is_silent("pip install -r requirements.txt");
}

#[test]
fn a_package_that_the_command_does_not_install_is_not_asked_about() {
    let it = Repository::new();
    it.write("requirements-dev.txt", "black\n");
    it.is_silent("pip install -r requirements.txt");
    it.write("requirements.txt", "flask\n-r requirements-dev.txt\n");
    it.asks_about("pip install -r requirements.txt", "black");

    it.write("package.json", r#"{"dependencies": {"b": "1"}}"#);
    it.asks_about("npm install -g typescript", "typescript");
    it.write("package.json", PACKAGE);
    it.write("ex/package.json", r#"{"dependencies": {"c": "1"}}"#);
    it.is_silent("npm install");
    it.asks_about("npm --prefix ex install", "c");
}

#[test]
fn a_python_project_is_known_by_every_spelling_of_a_name() {
    let it = Repository::new();
    let text = "[project]\nname = \"My_App\"\ndependencies = [\"flask\"]\n\
        [project.optional-dependencies]\nall = [\"my-app[dev]\"]\n";
    it.write("pyproject.toml", text);
    it.is_silent("pip install -e .");
    it.write("requirements.txt", "flask\nnot_real\n");
    it.asks_about("pip install not_real", "not_real");
    it.asks_about("pip install not-real", "not-real");
}

#[test]
fn a_reason_about_a_named_package_lists_the_uncommitted_ones_too() {
    let it = Repository::new();
    it.write(
        "package.json",
        r#"{"dependencies": {"react": "1", "b": "1"}}"#,
    );
    let verdict = it.check("npm install ghost", "do some work");
    let reason = verdict.expect("a verdict").reason.expect("a reason");
    assert!(
        reason.contains("`ghost` does not exist on registry.npmjs.org (not committed yet: `b`)")
    );
}

/// `npm pkg set` writes the file without naming it.
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_program_that_changes_the_manifest_unnamed_asks() {
    let it = Repository::new();
    let stopped = it.stopped("npm pkg set dependencies.ghost=1 && npm install");
    assert!(!stopped.is_empty(), "known gap (FR-15): npm pkg set");
}
