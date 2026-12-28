use super::*;
use crate::project::tests::{machine, write};
use crate::tests::Scratch;

/// The key of each dependency, `#` for one from a URL or a repository.
fn keys(file: &str, body: &str) -> Vec<String> {
    let found = declared(file, body);
    let key = |found: &Dependency| match &found.source {
        Source::Registry(name) => name.clone(),
        Source::Remote(_) => "#".to_owned(),
    };
    found.iter().map(key).collect()
}

#[test]
fn a_package_json_declares_what_npm_would_fetch() {
    let body = r#"{
        "name": "app", "exports": {"default": {"types": "./x.d.ts"}},
        "dependencies": {"A_b": "^1", "alias": "npm:@s/real@2", "bare": "npm:real", "tag": "latest"},
        "devDependencies": {"g": "git+https://h.invalid/g.git", "r": "owner/repo"},
        "peerDependencies": {"p": ">=1"}, "optionalDependencies": {"o": "", "n": 1},
        "peerDependenciesMeta": {"p": {"optional": true}}
    }"#;
    let want = ["a-b", "@s/real", "real", "tag", "#", "#", "o", "p"];
    assert_eq!(keys("package.json", body), want);
    let local = r#"{"dependencies": {"a": "workspace:*", "b": "file:../b", "c": "link:c",
        "d": "portal:d", "e": "../e", "f": "/f", "g": "~/g"}}"#;
    assert_eq!(keys("package.json", local), [""; 0]);
    assert_eq!(keys("package.json", "{"), [""; 0]);
}

#[test]
fn a_requirements_file_declares_a_package_on_each_line() {
    let body = "# comment\n--index-url https://h.invalid/simple\n-r other.txt\nFlask[async]>=3 # why\n\
        requests==2; python_version > '3'\n\n-e git+https://h.invalid/a.git#egg=a\n-e .\n./near\n\
        pkg @ https://h.invalid/p.whl\r\nfile:///x.whl\n";
    let want = ["flask", "requests", "#", "#"];
    assert_eq!(keys("requirements-dev.txt", body), want);
}

#[test]
fn a_python_toml_declares_the_items_of_its_dependency_lists_and_tables() {
    let body = r#"
        [build-system]
        requires = ["hatchling"]
        [project]
        name = "app"
        dependencies = [
            "flask[async]>=3",  # neither a ] nor an "x" here counts
            'near',
        ]
        requires-python = ">=3.9"
        keywords = ["web"]
        [project.optional-dependencies]
        dev = ["pytest", "g @ git+https://h.invalid/g.git"]
        [tool.poetry.dependencies]
        python = "^3.12"
        rich = "^13"
        httpx = { version = "1", extras = ["http2"] }
        there = { path = "../there" }
        [tool.poetry.group.test.dependencies]
        nox = "*"
        [tool.uv.sources]
        near = { workspace = true }
        [tool.setuptools.packages.find]
        where = ["src"]
    "#;
    let want = ["hatchling", "flask", "pytest", "#", "rich", "httpx", "nox"];
    assert_eq!(keys("pyproject.toml", body), want);
    let pipfile = "[packages]\nrequests = \"*\"\n[dev-packages]\npytest = \"*\"\n[requires]\npython_version = \"3\"\n";
    assert_eq!(keys("Pipfile", pipfile), ["requests", "pytest"]);
}

#[test]
fn a_command_names_the_manifests_in_its_text() {
    for (command, want) in [
        ("cat > a/package.json <<EOF", &["a/package.json"][..]),
        ("x>package.json;y", &["package.json"]),
        (
            "python -c \"open('p/Pipfile')\" Requirements-Dev.TXT",
            &["p/Pipfile", "Requirements-Dev.TXT"],
        ),
        ("cat package-lock.json tsconfig.json my-package.json", &[]),
        ("npm install", &[]),
    ] {
        assert_eq!(named_manifests(command), want, "{command}");
    }
}

#[test]
fn a_manifest_is_found_again_from_another_directory_and_spelling() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    write(&scratch, "p/package.json", "{}");
    write(&scratch, "p/sub/x", "");
    let at = |dir: &str| Project::new(&machine, &machine::resolve(scratch.path(), dir));
    at("p/sub").save_manifest("s", "../package.json");
    write(
        &scratch,
        "p/package.json",
        r#"{"dependencies": {"new": "1"}}"#,
    );
    assert!(at("p").has_gained("s", "New"));
    assert!(!at("p").has_gained("t", "new"), "another session");
}

#[cfg(unix)]
#[test]
fn a_manifest_behind_a_link_is_the_same_manifest() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    write(&scratch, "real/package.json", "{}");
    let at = |dir: &str| machine::resolve(scratch.path(), dir);
    std::os::unix::fs::symlink(at("real"), at("link")).expect("a link");
    let link = Project::new(&machine, &at("link"));
    link.save_manifest("s", "package.json");
    write(
        &scratch,
        "real/package.json",
        r#"{"dependencies": {"new": "1"}}"#,
    );
    assert!(Project::new(&machine, &at("real")).has_gained("s", "new"));
}
