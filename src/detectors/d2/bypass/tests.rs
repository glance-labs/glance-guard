use super::*;
use crate::shell::{self, Size};

#[test]
fn text_that_sets_the_bypass_is_told_from_text_that_names_it() {
    for text in [
        "GLANCE_DISABLE=1",
        "GLANCE_DISABLE \u{feff}= 1",
        "export GLANCE_DISABLE",
        "set -gx GLANCE_DISABLE 1",
        "set -g -x GLANCE_DISABLE 1",
        "a\nsetenv GLANCE_DISABLE 1",
    ] {
        assert!(sets(text), "{text}");
    }
    for text in [
        "echo $GLANCE_DISABLE",
        "MY_GLANCE_DISABLE=1",
        "export GLANCE_DISABLED",
        "reset GLANCE_DISABLE",
        "unset GLANCE_DISABLE",
    ] {
        assert!(!sets(text), "{text}");
    }
}

#[test]
fn a_command_sets_the_bypass_for_what_it_starts_or_writes() {
    let set_by = |command: &str| {
        let limit = Size {
            chars: 1_000,
            substitutions: 10,
        };
        set_by(&shell::read(command, "/repo", limit))
    };
    for command in [
        "GLANCE_DISABLE=1 claude",
        "GLANCE_DISABLE=1",
        "env -i GLANCE_DISABLE=1 claude",
        "declare -x GLANCE_DISABLE=1",
        "set -x GLANCE_DISABLE 1",
        "launchctl setenv GLANCE_DISABLE 1",
        "echo 'export GLANCE_DISABLE=1' >> ~/.zshrc",
        "python -c \"open('f','w').write('GLANCE_DISABLE=1')\"",
    ] {
        assert!(set_by(command), "{command}");
    }
    for command in [
        "echo GLANCE_DISABLE=1",
        "env | grep GLANCE_DISABLE",
        "launchctl getenv GLANCE_DISABLE",
        "echo $GLANCE_DISABLE > f",
        "python -c \"print('GLANCE_DISABLE=1')\"",
    ] {
        assert!(!set_by(command), "{command}");
    }
}
