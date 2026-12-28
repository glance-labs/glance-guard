use super::*;

/// The key of each dependency, `#` for one from a URL or a repository.
fn keys(file: &str, body: &str) -> Vec<String> {
    let found = declared(file, body, None);
    let key = |found: &Dependency| match found {
        Dependency::Package(name) => name.clone(),
        Dependency::Remote(_) => "#".to_owned(),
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
        fork = { git = "https://h.invalid/f.git" }
        [tool.poetry.dependencies.long]
        version = "1"
        [tool.poetry.dependencies.near-long]
        path = "../near"
        [tool.poetry.group.test.dependencies]
        nox = "*"
        [dependency-groups]
        all = [{include-group = "test"}, "ruff"]
        test = [
            {include-group = 'lint'},
            "coverage",
        ]
        [tool.uv.sources]
        near = { workspace = true }
        pytest = { git = "https://h.invalid/p.git" }
        [tool.setuptools.packages.find]
        where = ["src"]
    "#;
    let want = [
        "hatchling",
        "flask",
        "#",
        "rich",
        "httpx",
        "#",
        "long",
        "nox",
        "ruff",
        "coverage",
        "#",
    ];
    assert_eq!(keys("pyproject.toml", body), want);
}
