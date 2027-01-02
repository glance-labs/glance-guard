use super::*;
use crate::tests::World;

/// What the search finds in a project with `files`.
fn found(files: &[&str], excludes: &[&str]) -> Option<String> {
    let world = World::new(&[]);
    for file in files {
        world.file(file, 0);
    }
    let excludes: Vec<String> = excludes.iter().map(|&one| one.to_owned()).collect();
    let project = Project::new(world.machine(), &world.project());
    project.credentials_in(&world.project(), &excludes, &[])
}

#[test]
fn the_credentials_nearest_the_top_are_found_by_name() {
    for (files, path) in [
        (&["a/b/.env", "z/.npmrc"][..], Some("z/.npmrc")),
        (&["a/.ssh/work.pem"], Some("a/.ssh")),
        (&[".config/gh/hosts.yml"], Some(".config/gh/hosts.yml")),
        (&[".env/bin/python", ".env.example", "a/key.pub"], None),
        (&["node_modules/a/.npmrc", ".git/.env"], None),
    ] {
        assert_eq!(found(files, &[]).as_deref(), path, "{files:?}");
    }
}

#[test]
fn an_exclude_leaves_out_a_name_a_path_or_a_simple_pattern() {
    for exclude in [
        ".env", "/.env", "./a/.env", "a", "a/", "a/*", ".env*", "*", "/*", "./*",
    ] {
        let files = match exclude {
            "/.env" => &[".env"],
            _ => &["a/.env"],
        };
        assert_eq!(found(files, &[exclude]), None, "{exclude}");
    }
    for exclude in ["b/.env", "env", ".env.*"] {
        assert!(found(&["a/.env"], &[exclude]).is_some(), "{exclude}");
    }
}

#[test]
fn a_folder_past_the_limit_is_not_searched_to_the_end() {
    let world = World::new(&[]);
    world.file("a/.env", 0);
    let project = Project::new(world.machine(), &world.project());
    project.names_left.set(1);
    assert_eq!(project.credentials_in(&world.project(), &[], &[]), None);
    project.names_left.set(2);
    assert!(project.credentials_in(&world.project(), &[], &[]).is_some());
}
