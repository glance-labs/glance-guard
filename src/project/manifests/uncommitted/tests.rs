use super::*;

fn names(file: &str, text: &str) -> Vec<String> {
    let found = declared(file, text).dependencies.into_iter();
    found
        .map(|one| one.package.unwrap_or_else(|| "(remote)".to_owned()))
        .collect()
}

#[test]
fn a_pyproject_declares_its_lists_and_poetry_tables_only() {
    let text = r#"
[project]
name = "app"
keywords = ["cli"]
dependencies = [
  "flask[async]>=3", # a ] or an "x"
  "lib @ git+https://h.invalid/lib",
]
classifiers = ["Topic"]

[project.optional-dependencies]
dev = ["pytest"]
docs = [ "sphinx",
  "furo" ]

[dependency-groups]
lint = [{include-group = "docs"}, "ruff", "member"]

[tool.uv.sources]
member = { workspace = true }

[tool.poetry.group.dev.dependencies]
python = "^3.12"
black = "^24"
local = { path = "../local" }
fork = { git = "https://h.invalid/fork" }

[tool.ruff]
select = ["E"]
"#;
    let want = [
        "flask", "(remote)", "pytest", "sphinx", "furo", "ruff", "black", "(remote)",
    ];
    assert_eq!(names("pyproject.toml", text), want);
}

#[test]
fn a_package_json_declares_what_npm_would_fetch() {
    let text = r#"{"name": "app", "overrides": {"x": "1"}, "devDependencies": {
        "a": "^1", "alias": "npm:@real/one@2", "link": "link:../l", "dir": "../d",
        "hub": "owner/repo", "cat": "catalog:"}}"#;
    let want = ["a", "@real/one", "(remote)", "cat"];
    let mut found = names("package.json", text);
    found.sort_by_key(|name| want.iter().position(|one| one == name));
    assert_eq!(found, want);
    assert_eq!(names("package.json", "{ not json"), [""; 0]);
}
