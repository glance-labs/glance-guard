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
        self.git(&["commit", "-qm", "x"]);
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
        let Some(verdict) = self.check(command, "do some work") else {
            return Vec::new();
        };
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
        "npx Left_pad",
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
        it.asks_about(command, UNREAD);
    }
    let verdict = it.check("echo > package.json; npm i", "do some work");
    let what = "This call has `npm` install `(manifests not read)`.";
    let why = "The name is not in this project's last commit and was not named by the owner: the \
        same command writes `package.json`, so what it installs cannot be read before it runs.";
    let want = reason::ask(RULE, what, why, "").text();
    assert_eq!(verdict.expect("a verdict").reason, Some(want));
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

    let addresses = "-e git+https://h.invalid/o/foo.git@v1\nhttps://h.invalid/bar-1-py3-none-any.whl\n\
        git+https://h.invalid/x#egg=baz\n";
    it.write("requirements.txt", addresses);
    assert_eq!(it.stopped("pip install -r requirements.txt").len(), 3);
    for name in ["foo", "bar", "baz"] {
        it.write(
            &format!("venv/Lib/site-packages/{name}-1.dist-info/METADATA"),
            "",
        );
    }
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
    for command in [
        "npm --prefix ex install",
        "npm install --prefix=ex",
        "pnpm --dir=ex i",
    ] {
        it.asks_about(command, "c");
    }
    it.is_silent("git -C ex status && npm install");
}

#[test]
fn an_extra_counts_only_when_the_command_names_it() {
    let it = Repository::new();
    let text = "[project]\ndependencies = [\"flask\"]\n[project.optional-dependencies]\n\
        docs = [\"sphinx\"]\n[dependency-groups]\ndev = [\"pytest\"]\n";
    it.write("pyproject.toml", text);
    it.is_silent("pip install -e .");
    it.is_silent("pip install '.[other]'");
    it.asks_about("pip install -e '.[other,docs]'", "sphinx");
    it.asks_about("pip install pytest", "pytest");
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

/// The command installs `ghost`, and D5 does not see it.
fn gap(it: &Repository, command: &str) {
    let stopped = it.stopped(command);
    assert!(!stopped.is_empty(), "known gap (FR-15): {command}");
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_program_that_changes_the_manifest_unnamed_asks() {
    gap(
        &Repository::new(),
        "npm pkg set dependencies.ghost=1 && npm install",
    );
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_package_that_only_a_lockfile_gained_asks() {
    let it = Repository::new();
    it.write(
        "package-lock.json",
        r#"{"packages": {"node_modules/ghost": {"version": "1"}}}"#,
    );
    gap(&it, "npm ci");
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_package_that_another_managers_manifest_gained_asks() {
    let it = Repository::new();
    it.write("Cargo.toml", "[dependencies]\nghost = \"1\"\n");
    gap(&it, "cargo add ghost");
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_project_installed_by_its_path_is_read() {
    let it = Repository::new();
    it.write(
        "lib/pyproject.toml",
        "[project]\ndependencies = [\"ghost\"]\n",
    );
    gap(&it, "pip install ./lib");
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_requirements_file_that_a_substitution_names_is_read() {
    let it = Repository::new();
    it.write("requirements.txt", "ghost\n");
    gap(&it, "pip install -r \"$(ls req*.txt)\"");
}

const GHOST: &str = r#"{"dependencies": {"ghost": "1"}}"#;

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_manifest_over_the_size_limit_is_read() {
    let it = Repository::new();
    it.write("package.json", &(GHOST.to_owned() + &" ".repeat(2 << 20)));
    gap(&it, "npm install");
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_manifest_past_the_first_200_is_read() {
    let it = Repository::new();
    it.write("package.json", r#"{"workspaces": ["p/*"]}"#);
    for member in 0..201 {
        it.write(&format!("p/{member:03}/package.json"), "{}");
    }
    it.write("p/200/package.json", GHOST);
    gap(&it, "npm install");
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_directory_past_the_first_20_is_followed() {
    let it = Repository::new();
    it.write("ui/package.json", GHOST);
    gap(&it, &("cd .;".repeat(20) + "cd ui && npm install"));
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_an_extra_that_a_flag_names_is_read() {
    let it = Repository::new();
    let extra = "[project.optional-dependencies]\ndev = [\"ghost\"]\n";
    it.write("pyproject.toml", extra);
    gap(&it, "uv pip install -r pyproject.toml --extra dev");
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_an_install_command_that_d5_does_not_know_is_checked() {
    let it = Repository::new();
    it.write("pyproject.toml", "[project]\ndependencies = [\"ghost\"]\n");
    gap(&it, "uv sync");
}

#[test]
fn a_package_is_found_after_many_others() {
    let it = Repository::new();
    let many = (0..300).map(|n| format!(r#""a{n}": "1""#));
    let many = many.collect::<Vec<_>>().join(",");
    let body = format!(r#"{{"dependencies": {{{many}, "ghost": "1"}}}}"#);
    it.write("package.json", &body);
    assert_eq!(
        it.stopped("npx ghost"),
        [("ghost".to_owned(), "deny".to_owned())]
    );

    let named = (0..300).map(|n| format!("a{n}")).collect::<Vec<_>>();
    let verdict = it.check("npm install", &named.join(" "));
    let verdict = verdict.expect("a verdict");
    assert!(verdict.is_deny());
    assert_eq!(verdict.detail["package"], "ghost");
}

#[test]
fn a_python_package_is_checked_beside_an_npm_one_of_its_name() {
    let it = Repository::new();
    it.write("requirements.txt", "flask\nreact\n");
    it.asks_about("npm i react && pip install -r requirements.txt", "react");
}

#[test]
fn every_requirements_file_that_a_command_names_is_read() {
    let it = Repository::new();
    let files = (0..30).map(|n| format!("-r r{n}.txt "));
    let files: String = files.collect();
    for n in 0..30 {
        it.write(&format!("r{n}.txt"), "flask\n");
    }
    it.write("r29.txt", "numpy\n");
    it.asks_about(&format!("pip install {files}"), "numpy");
}

#[test]
fn only_files_that_are_there_count_against_the_limit() {
    let it = Repository::new();
    it.write("requirements.txt", "flask\n-r more.txt\n");
    it.write("more.txt", "numpy\n");
    let missing = "-r missing.txt ".repeat(50);
    let command = "cd .;".repeat(10) + "pip install -r requirements.txt " + &missing;
    it.asks_about(&command, "numpy");
    let again = "-r gone.txt ".repeat(300);
    it.asks_about(&format!("pip install {again} -r requirements.txt"), "numpy");
    let many: String = (0..201).map(|n| format!("-r gone{n}.txt ")).collect();
    it.asks_about(&format!("pip install {many} -r requirements.txt"), UNREAD);
}
