use super::*;
use crate::shell::{self, Size};

fn is_destination(command: &str, word: &str) -> bool {
    let limit = Size {
        chars: 1_000,
        substitutions: 10,
    };
    destinations(&shell::read(command, "/repo", limit)).contains(word)
}

#[test]
fn unpacking_and_copying_a_folder_is_bulk() {
    for command in [
        "tar xzf a.tgz -C bin",
        "sudo tar -x --directory=bin -f a.tar",
        "tar xf a.tar -Cbin",
        "unzip -o a.zip -d bin",
        "rsync -a pkg/ bin",
        "ditto pkg bin",
        "cp -R pkg/. bin",
        "cp -fa pkg bin",
        "cp --recursive pkg bin",
        "cp -r --target-directory=bin pkg",
    ] {
        assert!(is_destination(command, "bin"), "{command}");
    }
    for command in [
        "cp tool bin",
        "cp -f tool bin",
        "mv pkg bin",
        "install -m 755 tool bin",
        "echo rsync > bin",
        "tar xf a.tar -C lib; cp tool bin",
    ] {
        assert!(!is_destination(command, "bin"), "{command}");
    }
}
