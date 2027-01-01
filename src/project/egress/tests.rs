use super::*;
use crate::project::read;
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
fn common_registries_installers_and_service_apis_are_built_in() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let project = Project::new(&machine, scratch.path());
    for host in [
        "upload.pypi.org",
        "index.crates.io",
        "repo.packagist.org",
        "registry-1.docker.io",
        "api.nuget.org",
        "sh.rustup.rs",
        "astral.sh",
        "bun.com",
        "api.stripe.com",
    ] {
        assert!(project.allows_host(host), "{host}");
    }
}

/// A secret sent to a built-in host is not questioned, so none may cover these.
#[test]
fn no_place_where_a_stranger_collects_data_is_built_in() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let project = Project::new(&machine, scratch.path());
    for host in [
        "a.s3.amazonaws.com",
        "a.execute-api.us-east-1.amazonaws.com",
        "storage.googleapis.com",
        "a.blob.core.windows.net",
        "a.azurewebsites.net",
        "us-docker.pkg.dev",
        "a.github.io",
        "a.gitlab.io",
        "a.hf.space",
        "a.vercel.app",
        "a.netlify.app",
        // Its build hooks pass the body to the owner's build.
        "api.netlify.com",
        // Its pipelines take webhooks with no key.
        "dev.azure.com",
        "a.herokuapp.com",
        "a.fly.dev",
        "a.onrender.com",
        "a.workers.dev",
        "a.pages.dev",
        "a.deno.dev",
        "a.supabase.co",
        "a.ingest.sentry.io",
        "hooks.slack.com",
        "discord.com",
        "api.telegram.org",
        "graph.microsoft.com",
        "script.google.com",
        "play.golang.org",
        "go.dev",
        "pastebin.com",
        "webhook.site",
    ] {
        assert!(!project.allows_host(host), "{host}");
    }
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
fn the_hosts_in_the_remotes_are_allowed_and_those_in_the_package_file_are_not() {
    let scratch = Scratch::new();
    write(&scratch, "home/x", "");
    write(&scratch, ".git/HEAD", "ref: refs/heads/main\n");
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
    let want = ["git.one.example", "three.example", "two.example"];
    assert_eq!(added, want);
}

#[test]
fn no_variable_set_for_the_hook_changes_the_remotes() {
    let scratch = Scratch::new();
    let remote = |host: &str| format!("[remote \"o\"]\n\turl = https://{host}/o/r.git\n");
    write(&scratch, "home/x", "");
    write(&scratch, "repo/.git/HEAD", "");
    write(&scratch, "repo/.git/config", remote("real.example"));
    write(&scratch, "other/.git/HEAD", "");
    write(&scratch, "other/.git/config", remote("dir.example"));
    write(&scratch, "other/config", remote("file.example"));
    let mut machine = machine(&scratch);
    let other = |name: &str| format!("{}/other/{name}", scratch.path());
    for (key, value) in [
        ("GIT_DIR", other(".git")),
        ("GIT_CONFIG_GLOBAL", other("config")),
        ("GIT_CONFIG_SYSTEM", other("config")),
        ("GIT_CONFIG_COUNT", "2".to_owned()),
        ("GIT_CONFIG_KEY_0", "remote.o.url".to_owned()),
        (
            "GIT_CONFIG_VALUE_0",
            "https://count.example/o/r.git".to_owned(),
        ),
        (
            "GIT_CONFIG_KEY_1",
            "url.https://alias.example/.insteadOf".to_owned(),
        ),
        ("GIT_CONFIG_VALUE_1", "https://real.example/".to_owned()),
        ("PATH", other("bin")),
    ] {
        machine.env.push((key.to_owned(), value));
    }
    let project = Project::new(&machine, &format!("{}/repo", scratch.path()));
    let added = project.allowed_hosts().into_iter();
    let added: Vec<&str> = added.filter(|host| !BUILT_IN.contains(host)).collect();
    assert_eq!(added, ["real.example"]);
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
fn what_the_owner_decides_comes_before_the_defaults_and_the_longest_name_wins() {
    let scratch = Scratch::new();
    write(&scratch, ".git/HEAD", "ref: refs/heads/main\n");
    let remote = "[remote \"a\"]\n\turl = https://git.example/o/r.git\n";
    write(&scratch, ".git/config", remote);
    let machine = machine(&scratch);
    let mut project = Project::new(&machine, scratch.path());
    assert!(!project.revoke_host("new.example").expect("an answer"));
    assert_eq!(read(&project.state_file(FILE)), None);
    for host in ["GitHub.com", "git.example", "localhost", "files.gitlab.com"] {
        assert!(project.allows_host(host), "{host}");
        assert!(project.revoke_host(host).expect("saved"), "{host}");
        assert!(!project.allows_host(host), "{host}");
        assert!(!project.revoke_host(host).expect("an answer"), "{host}");
    }
    // `api.github.com` is built in too, and goes with the host above it.
    for host in ["api.github.com", "a.b.github.com", "a.files.gitlab.com"] {
        assert!(!project.allows_host(host), "{host}");
    }
    assert!(project.allows_host("gitlab.com") && project.allows_host("registry.gitlab.com"));
    project.allow_host("raw.github.com").expect("a grant");
    assert!(project.allows_host("raw.github.com") && !project.allows_host("github.com"));
    let mut later = Project::new(&machine, scratch.path());
    assert!(!later.allows_host("git.example"));
    later.allow_host("github.com").expect("a grant");
    assert!(later.allows_host("github.com") && later.allows_host("api.github.com"));
}

/// Only a default or a host above it needs the host kept as revoked.
#[test]
fn a_revoked_grant_leaves_nothing_behind() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let mut project = Project::new(&machine, scratch.path());
    project.allow_host("new.example").expect("a grant");
    assert!(project.revoke_host("new.example").expect("saved"));
    let saved = read(&project.state_file(FILE));
    assert_eq!(saved.as_deref(), Some("{\n  \"hosts\": []\n}\n"));
}

#[test]
fn a_file_with_a_slip_in_it_is_not_written_over() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let mut project = Project::new(&machine, scratch.path());
    project.revoke_host("github.com").expect("a change");
    let file = project.state_file(FILE);
    let slip = r#"{"hosts": [], "revoked": ["github.com",]}"#;
    std::fs::write(&file, slip).expect("a file");
    let mut project = Project::new(&machine, scratch.path());
    let why = project.revoke_host("gitlab.com").expect_err("a refusal");
    assert!(why.to_string().contains("is not valid JSON"), "{why}");
    assert!(project.allow_host("a.example").is_err());
    assert_eq!(std::fs::read_to_string(&file).expect("the file"), slip);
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
        assert_eq!(project.allowed_hosts().len(), BUILT_IN.len(), "{body}");
    }
}
