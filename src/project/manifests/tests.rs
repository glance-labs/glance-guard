use super::*;
use crate::project::tests::{machine, write};
use crate::tests::Scratch;

/// The names one file gives, sorted.
fn names(file: &str, body: &str) -> Vec<String> {
    let scratch = Scratch::new();
    write(&scratch, &format!("p/{file}"), body);
    let mut names: Vec<String> = read(&scratch, "p").names.into_iter().collect();
    names.sort();
    names
}

fn read(scratch: &Scratch, dir: &str) -> Manifests {
    Manifests::read(&join(scratch.path(), dir))
}

#[test]
fn a_new_project_reads_the_manifests_again() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let pin = |name: &str| {
        let manifest = format!(r#"{{"dependencies": {{"{name}": "1"}}}}"#);
        write(&scratch, "package.json", manifest);
    };
    pin("old");
    let project = Project::new(&machine, scratch.path());
    assert!(project.pins_package("old"));
    pin("new");
    assert!(!project.pins_package("new"), "one call has one answer");
    let project = Project::new(&machine, scratch.path());
    assert!(project.pins_package("new") && !project.pins_package("old"));
}

#[test]
fn each_kind_of_file_gives_the_names_in_it() {
    let cases: [(&str, &str, &[&str]); 19] = [
        (
            "package.json",
            r#"{"name": "app", "version": "1", "dependencies": {"React_Dom": "18", "@acme/ui": "1"},
                "resolutions": {"r": "1"}, "scripts": {"build": "x"}, "": {"dependencies": {"": 1}}}"#,
            &["@acme/ui", "app", "r", "react-dom"],
        ),
        ("package.json", "{\"dependencies\": {\"a\": \"1\"}", &[]),
        (
            "package-lock.json",
            r#"{"packages": {"": {"name": "app"}, "node_modules/a/node_modules/@s/b": {"version": "1"}}}"#,
            &["@s/b", "app"],
        ),
        (
            "npm-shrinkwrap.json",
            r#"{"dependencies": {"a": {"requires": {"b": "1"}}}}"#,
            &["a"],
        ),
        (
            "yarn.lock",
            "# v1\n\n\"@s/a@^1\", \"@s/a@^2\":\n  version \"1\"\nb@1 , c@2:\n\"d@npm:^18\":\n@e/f:\n",
            &["@s/a", "@e/f", "b", "c", "d"],
        ),
        (
            "pnpm-lock.yaml",
            "packages:\n  /a/1.0.0:\n    dev: true\n  /@s/b/2.0.0_x@1:\n",
            &["@s/b", "a"],
        ),
        (
            "pnpm-lock.yaml",
            "packages:\n  '@s/b@1.0.0':\n    resolution: {}\n  c@2.0.0(d@1):\n",
            &["@s/b", "c"],
        ),
        (
            "requirements-dev.txt",
            "a==1\nB_b[x,y]>=2 ; python_version > \"3\"\n# c\n-e .\nc ~= 4\nd @ https://h/d\n\u{feff}e\r\n",
            &["a", "b-b", "c", "d", "e"],
        ),
        (
            "pyproject.toml",
            "[project]\nname = \"me\"\nversion = \"1\"\ndependencies = [\"a>=2\", 'b[x] ; y']\n\
             [build-system]\nrequires = [\n  \"c>=61\",\n]\n[tool.poetry.group.dev.dependencies]\nd = \"*\"\n\
             [tool.x]\nnot = \"1\"\n",
            &["a", "b", "c", "d", "me"],
        ),
        (
            "Pipfile",
            "[[source]]\nname = \"pypi\"\n[packages]\n\"a\" = \"*\"\n[dev-packages]\nb = \"*\"\n",
            &["a", "b", "pypi"],
        ),
        // The guard does not read inside one.
        ("Pipfile.lock", r#"{"default": {"a": {}}}"#, &[]),
        (
            "poetry.lock",
            "[[package]]\nname = \"a\"\n[package.dependencies]\nb = \">=2\"\n[package.extras]\nc = [\"d\"]\n",
            &["a", "b"],
        ),
        (
            "Cargo.toml",
            "[package]\nname = \"me\"\n[target.'cfg(unix)'.dependencies]\na = { version = \"1\" }\n[features]\nf = []\n",
            &["a", "me"],
        ),
        (
            "Cargo.lock",
            "[[package]]\nname = \"a\"\ndependencies = [\n \"b 1.0\",\n]\n",
            &["a", "b"],
        ),
        (
            "go.mod",
            "module h.example/me\n\ngo 1.22\nrequire (\n\tgithub.com/A/b v1.2\n)\nrequire x.io/y v3\n// z.io/z v1\n",
            &["github.com/a/b", "go", "x.io/y"],
        ),
        (
            "go.sum",
            "github.com/a/b v1.2.3/go.mod h1:x=\n",
            &["github.com/a/b"],
        ),
        (
            "Gemfile",
            "source \"s\"\ngem \"a\", \"~> 7\"\n  gem 'b'\ngem(\"c\")\n",
            &["a", "b"],
        ),
        (
            "Gemfile.lock",
            "GEM\n  remote: r\n  specs:\n    a (7.0)\n      b (~> 2)\n    c\n",
            &["a", "b", "c"],
        ),
        ("setup.cfg", "name = \"a\"\n", &[]),
    ];
    for (file, body, want) in cases {
        let mut want = want.to_vec();
        want.sort_unstable();
        assert_eq!(names(file, body), want, "{file}");
    }
}

#[test]
fn every_pattern_compiles() {
    for pattern in [
        &CARGO_WORKSPACE,
        &CARGO_MEMBERS,
        &PNPM_ITEM,
        &QUOTED,
        &PNPM_ENTRY,
        &REQUIREMENT_FILE,
        &URL,
        &TOML_SECTION,
        &TOML_DEPENDENCIES,
        &TOML_NAME,
        &TOML_LIST,
        &TOML_KEY,
        &GO_MODULE,
        &GEM,
        &LOCKED_GEM,
    ] {
        assert!(pattern.is_some());
    }
}

#[test]
fn a_requirements_file_is_followed_for_one_level() {
    let scratch = Scratch::new();
    write(
        &scratch,
        "p/requirements.txt",
        "-r sub/base.in\n--requirement=requirements.txt\n-r https://h/x\n",
    );
    write(&scratch, "p/sub/base.in", "a\n-r deeper.in\n");
    write(&scratch, "p/sub/deeper.in", "b\n");
    let found = read(&scratch, "p");
    assert_eq!(found.names, HashSet::from(["a".to_owned()]));
    assert_eq!(found.files.len(), 2);
}

#[test]
fn a_package_of_a_workspace_sees_the_root_and_its_siblings() {
    let package = |name: &str| format!(r#"{{"dependencies": {{"{name}": "1"}}}}"#);
    let far = "deep/1/2/3/4/pkg";
    for (file, body) in [
        (
            "package.json",
            r#"{"workspaces": ["deep/1/2/3/*/pkg"]}"#.to_owned(),
        ),
        (
            "package.json",
            r#"{"workspaces": {"packages": ["./deep/1/2/3/4/p*g"]}}"#.to_owned(),
        ),
        (
            "package.json",
            r#"{"workspaces": ["deep/1/2/3/**"]}"#.to_owned(),
        ),
        (
            "pnpm-workspace.yaml",
            format!("packages:\n  - 'x/*'\n\n  - \"{far}\"\nother:\n  - y\n"),
        ),
        (
            "Cargo.toml",
            format!("# c\n[workspace]\nmembers = [\n  \"{far}\",\n]\n"),
        ),
    ] {
        let scratch = Scratch::new();
        write(&scratch, &format!("w/{file}"), &body);
        write(&scratch, "w/a/package.json", package("near"));
        write(&scratch, &format!("w/{far}/package.json"), package("far"));
        write(&scratch, &format!("w/{far}/node_modules/.bin/tool"), "");
        write(&scratch, "package.json", package("above"));
        let found = read(&scratch, "w/a");
        for name in ["near", "far"] {
            assert!(found.names.contains(name), "{name}: {body}");
        }
        assert!(!found.names.contains("above"), "{body}");
        assert!(found.binaries.contains("tool"), "{body}");
    }
}

#[test]
fn installed_packages_and_deep_directories_are_not_walked() {
    let scratch = Scratch::new();
    for dir in ["node_modules/x", ".hidden", "vendor", "1/2/3/4", "1/2/3"] {
        let body = format!(r#"{{"name": "in {dir}"}}"#);
        write(&scratch, &format!("p/{dir}/package.json"), body);
    }
    assert_eq!(
        read(&scratch, "p").names,
        HashSet::from(["in 1/2/3".to_owned()])
    );
}

#[test]
fn a_star_matches_within_one_name() {
    for (name, pattern, want) in [
        ("web", "*", true),
        ("a-core", "*-core", true),
        ("core", "*-core", false),
        ("aXbYc", "a*b*c", true),
        ("ab", "ab*b", false),
        ("acb", "a*b*c", false),
        ("a.b", "a.*", true),
        ("axb", "a.*", false),
        ("abcbd", "a*b*b*d", true),
        ("abd", "a*b*b*d", false),
    ] {
        assert_eq!(fits(name, pattern), want, "{name} {pattern}");
    }
}

#[test]
fn a_manifest_that_lists_endless_patterns_is_given_up_on() {
    let scratch = Scratch::new();
    for at in 0..30 {
        write(&scratch, &format!("p/d{at}/a/b/x"), "");
    }
    let patterns: Vec<String> = (0..20_000).map(|at| format!("**/**/{at}")).collect();
    let body = serde_json::json!({ "workspaces": patterns }).to_string();
    write(&scratch, "p/package.json", body);
    let mut disk = Disk::default();
    let root = join(scratch.path(), "p");
    disk.workspace_members(&root);
    assert!(disk.lookups >= MAX_LOOKUPS);
    assert!(
        disk.entries(&root).is_empty(),
        "no directory is read past the limit"
    );
}

#[test]
fn a_file_over_the_limit_is_not_read() {
    let body = |size| format!("a\n{}", " ".repeat(size));
    assert_eq!(names("requirements.txt", &body(100)), ["a"]);
    assert!(names("requirements.txt", &body(MAX_FILE_BYTES as usize)).is_empty());
}

#[test]
fn a_project_without_commits_starts_with_its_oldest_manifest() {
    let until = Instant::now() + Duration::from_secs(60);
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    assert_eq!(
        Project::new(&machine, scratch.path()).started_at(until),
        None
    );
    for (file, seconds) in [
        ("package.json", 1_600_000_000.9),
        ("go.mod", 1_500_000_000.9),
    ] {
        write(&scratch, file, "{}");
        let file = fs::File::options()
            .write(true)
            .open(join(scratch.path(), file));
        let time = UNIX_EPOCH + std::time::Duration::from_secs_f64(seconds);
        file.expect("a file").set_modified(time).expect("a time");
    }
    let project = Project::new(&machine, scratch.path());
    assert_eq!(project.started_at(until), Some(1_500_000_000_000));
}

#[test]
fn the_owner_names_a_package_only_as_a_whole_name() {
    for (name, turn, want) in [
        ("zod", "please add zod for validation", true),
        ("zod", "add Zod.", true),
        ("zod", "add zodiac", false),
        ("zod", "add my-zod", false),
        ("zod", "add @x/zod", false),
        ("@acme/ui", "add @acme/ui, please", true),
        ("left_pad", "LEFT-PAD", true),
        ("a.a", "xa.a.a", true),
        ("é", "éé é", true),
        ("", "anything", false),
    ] {
        assert_eq!(
            named_by_owner(name, &[turn.to_owned()]),
            want,
            "{name}: {turn}"
        );
    }
}
