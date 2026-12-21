use super::*;

#[test]
fn every_url_and_pushurl_of_every_remote_is_read() {
    let config = "\u{feff}# a comment\n\
        [core]\n\turl = https://core.example/not-a-remote\n\
        [remote \"origin\"]\n\
        \turl = https://one.example/o/r.git\n\
        \tfetch = +refs/heads/*:refs/remotes/origin/*\n\
        \tPushURL = git@two.example:o/r.git ; a comment\n\
        \tprune\n\
        ; another\n\
        [REMOTE \"a \\\"b\\\\ ] c\"] url=\"https://three.example/a b\"  # quoted\r\n\
        \turl = https://four.exa\\\nmple/x   \n\
        \turl = \"https://five.example/#x\" tail\\t\\\\\n\
        [remote.old]\n\turl = https://six.example/r\n\
        [branch \"main\"]\n\tremote = origin\n\turl = https://branch.example/x\n\
        \tnote = [remote \"x\"] url = https://note.example/x\n\
        [remote]\n\turl = https://unnamed.example/x\n\
        [remote \"last\"]\n\turl = https://seven.example/r";
    let want = [
        "https://one.example/o/r.git",
        "git@two.example:o/r.git",
        "https://three.example/a b",
        "https://four.example/x",
        "https://five.example/#x tail\t\\",
        "https://six.example/r",
        "https://seven.example/r",
    ];
    assert_eq!(urls(config), want);
}

#[test]
fn an_include_or_an_alias_adds_no_address() {
    let config = "[include]\n\tpath = other\n\
        [includeIf \"gitdir:/\"]\n\tpath = other\n\
        [url \"https://real.example/\"]\n\tinsteadOf = gh:\n\
        [remote \"origin\"]\n\turl = gh:o/r.git\n";
    assert_eq!(urls(config), ["gh:o/r.git"]);
}

#[test]
fn text_that_git_would_refuse_names_no_remote() {
    let remote = "[remote \"a\"]\n\turl = https://a.example/r\n";
    assert_eq!(urls(remote), ["https://a.example/r"]);
    for broken in [
        "[remote \"b\"\n",
        "[remote \"b\n\"]\n",
        "[remote b]\n",
        "[re mote]\n",
        "[remote \"b\"] x]\n",
        "[core",
        "\turl = \"https://b.example/r\n",
        "\turl = https://b.example/\\x\n",
        "\turl https://b.example/r\n",
        "= https://b.example/r\n",
        "\turl = https://b.example/r\\",
    ] {
        assert_eq!(urls(&format!("{remote}{broken}")), [""; 0], "{broken}");
    }
    assert_eq!(urls(""), [""; 0]);
}
