use super::*;
use crate::project::tests::{machine, write};
use crate::tests::Scratch;

#[test]
fn this_machine_the_built_in_hosts_and_their_subdomains_are_allowed() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let project = Project::new(&machine, scratch.path());
    for host in [
        "localhost",
        "127.0.0.1",
        "::1",
        "printer.LOCAL",
        "GitHub.com",
        "a.b.github.com",
    ] {
        assert!(project.allows_host(host), "{host}");
    }
    for host in [
        "",
        "evilgithub.com",
        "github.com.evil.example",
        "com",
        "github.com.",
    ] {
        assert!(!project.allows_host(host), "{host}");
    }
    assert_eq!(project.allowed_hosts().len(), BUILT_IN.len());
}

#[test]
fn a_host_of_a_million_names_does_not_hang_the_guard() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let project = Project::new(&machine, scratch.path());
    let names = "a.".repeat(1_000_000);
    assert!(!project.allows_host(&names));
    assert!(project.allows_host(&format!("{names}github.com")));
}

#[test]
fn the_hosts_in_the_remotes_and_in_the_package_file_are_allowed() {
    let scratch = Scratch::new();
    // Enough of a repository for `git remote`.
    write(&scratch, ".git/HEAD", "ref: refs/heads/main\n");
    write(&scratch, ".git/objects/x", "");
    write(&scratch, ".git/refs/x", "");
    write(
        &scratch,
        ".git/config",
        "[remote \"a\"]\n\turl = git@Git.One.example:o/r.git\n\
         [remote \"b\"]\n\turl = https://user@two.example/o/r.git\n\
         [remote \"c\"]\n\turl = https://three.example:8443/o/r.git\n\
         [remote \"d\"]\n\turl = /srv/local.example/r.git\n",
    );
    write(
        &scratch,
        "package.json",
        r#"{"homepage": "http://home.example/x", "bugs": {"url": "https://bugs.example"},
            "repository": "git+https://repo.example/r", "publishConfig": {"registry": "https://npm.example/"},
            "description": "https://other.example"}"#,
    );
    let machine = machine(&scratch);
    let project = Project::new(&machine, scratch.path());
    let added: Vec<&str> = project
        .allowed_hosts()
        .into_iter()
        .filter(|host| !BUILT_IN.contains(host))
        .collect();
    let want = [
        "bugs.example",
        "git.one.example",
        "home.example",
        "npm.example",
        "repo.example",
        "three.example",
        "two.example",
    ];
    assert_eq!(added, want);
}

#[test]
fn a_host_the_owner_adds_is_saved_once_and_counts_at_once() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let mut project = Project::new(&machine, scratch.path());
    assert!(!project.allows_host("a.new.example"));
    project.allow_host("New.example").expect("a grant");
    project.allow_host("new.example").expect("a grant");
    assert!(project.allows_host("a.new.example"));
    let saved = read(&project.state_file(FILE));
    let want = "{\n  \"hosts\": [\n    \"new.example\"\n  ]\n}\n";
    assert_eq!(saved.as_deref(), Some(want));
    assert!(Project::new(&machine, scratch.path()).allows_host("new.example"));
}

#[test]
fn a_file_that_cannot_be_read_allows_no_host() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    for body in [
        "",
        "{",
        "null",
        "[]",
        r#"{"hosts": "a.example"}"#,
        r#"{"hosts": [null, 3]}"#,
    ] {
        let project = Project::new(&machine, scratch.path());
        let file = project.state_file(FILE).replace(scratch.path(), "");
        write(&scratch, file.trim_start_matches(['/', '\\']), body);
        write(&scratch, "package.json", body);
        assert_eq!(project.allowed_hosts().len(), BUILT_IN.len(), "{body}");
    }
}
