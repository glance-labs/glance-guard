use super::*;

#[test]
fn a_command_names_the_manifests_in_its_text() {
    for (command, want) in [
        ("cat > a/package.json <<EOF", &["a/package.json"][..]),
        ("x>package.json;y", &["package.json"]),
        (
            "python -c \"open('p/Pipfile')\" Requirements-Dev.TXT",
            &["p/Pipfile", "Requirements-Dev.TXT"],
        ),
        (
            "cat package-lock.json tsconfig.json my-package.json Pipfile.lock",
            &[],
        ),
        ("npm install", &[]),
    ] {
        assert_eq!(named(command).collect::<Vec<_>>(), want, "{command}");
    }
}

/// A manifest that the pattern misses would be saved at an edit and not at a command.
#[test]
fn a_command_can_name_every_manifest() {
    for name in MANIFESTS {
        assert_eq!(named(name).collect::<Vec<_>>(), [name]);
    }
}
