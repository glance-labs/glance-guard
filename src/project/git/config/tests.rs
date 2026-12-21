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
    // By remote, then by key.
    let want = [
        "https://three.example/a b",
        "https://four.example/x",
        "https://five.example/#x tail\t\\",
        "https://seven.example/r",
        "https://six.example/r",
        "git@two.example:o/r.git",
        "https://one.example/o/r.git",
    ];
    assert_eq!(remote_urls(config), want);
}

#[test]
fn an_include_or_an_alias_adds_no_address() {
    let config = "[include]\n\tpath = other\n\
        [includeIf \"gitdir:/\"]\n\tpath = other\n\
        [url \"https://real.example/\"]\n\tinsteadOf = gh:\n\
        [remote \"origin\"]\n\turl = gh:o/r.git\n";
    assert_eq!(remote_urls(config), ["gh:o/r.git"]);
}

const REMOTE: &str = "[remote \"a\"]\n\turl = https://a.example/r\n";

#[test]
fn text_that_git_refuses_names_no_remote() {
    assert_eq!(remote_urls(REMOTE), ["https://a.example/r"]);
    for broken in [
        "[remote \"b\"\n",
        "[remote \"b\n\"]\n",
        "[remote \"b\" ]\n",
        "[remote b]\n",
        "[re mote]\n",
        "[remote \"b\"] x]\n",
        "[core",
        "[]\n",
        "\turl = \"https://b.example/r\n",
        "\turl = https://b.example/\\x\n",
        "\turl https://b.example/r\n",
        "\turl\n",
        "\tpushurl\n",
        "\tprune # a comment\n",
        "\ta_b = 1\n",
        "= https://b.example/r\n",
        "\u{c}\turl = https://b.example/r\n",
        "\u{a0}url = https://b.example/r\n",
        "\u{2028}url = https://b.example/r\n",
    ] {
        assert_eq!(
            remote_urls(&format!("{REMOTE}{broken}")),
            [""; 0],
            "{broken}"
        );
    }
    assert_eq!(
        remote_urls(&format!("\u{feff}\u{feff}{REMOTE}")),
        [""; 0],
        "two marks"
    );
    assert_eq!(remote_urls(""), [""; 0]);
}

#[test]
fn text_that_git_reads_is_refused_where_the_guard_is_stricter() {
    for odd in [
        "\tnote = a\0b\n",
        "# a\0b\n",
        "\r\turl = https://b.example/r\r \n",
        "\turl = https://b.example/r\\",
    ] {
        assert_eq!(remote_urls(&format!("{REMOTE}{odd}")), [""; 0], "{odd:?}");
    }
}

/// Each answer is what `git remote -v` 2.53 lists for the same file.
#[test]
fn the_addresses_are_the_ones_git_lists() {
    let cases: [(&str, &[&str]); 13] = [
        ("\tprune\n\t\n", &["https://a.example/r"]),
        (
            "[.]\n\turl = https://b.example/r\n",
            &["https://a.example/r"],
        ),
        ("\turl =\n", &[]),
        (
            "\turl = \n\turl = https://b.example/r\n",
            &["https://b.example/r"],
        ),
        (
            "\tpushurl = https://p.example/r\n\tpushurl = \"\"\n",
            &["https://a.example/r"],
        ),
        (
            "[remote \"/b\"]\n\turl = https://b.example/r\n\
             [remote \"c/d\"]\n\turl = https://c.example/r\n",
            &["https://a.example/r", "https://c.example/r"],
        ),
        (
            "[remote \"A\"]\n\turl =\n\turl = https://b.example/r\n",
            &["https://b.example/r", "https://a.example/r"],
        ),
        (
            "[remote.A]\n\turl = https://b.example/r\n",
            &["https://a.example/r", "https://b.example/r"],
        ),
        (
            "[remote\t\"b\"] url = https://b.example/r\n",
            &["https://a.example/r", "https://b.example/r"],
        ),
        (
            "[remote \"b\\tc\"]\n\turl = https://b.example/r\u{b}\n",
            &["https://a.example/r", "https://b.example/r\u{b}"],
        ),
        (
            "[remote]\n\turl = https://b.example/r\n",
            &["https://a.example/r"],
        ),
        ("[core]\n\turl\n\tpushurl = \n", &["https://a.example/r"]),
        (
            "\turl = b \\\n  c  \n\turl = d \\\n  \n\turl = e\\\n  \n",
            &["https://a.example/r", "b   c", "d ", "e"],
        ),
    ];
    for (more, want) in cases {
        assert_eq!(remote_urls(&format!("{REMOTE}{more}")), want, "{more:?}");
    }
}
