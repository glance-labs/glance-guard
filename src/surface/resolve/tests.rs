use super::*;
use crate::tests::Scratch;

fn machine(home: &str, env: &[(&str, &str)]) -> Machine {
    let env = env.iter().map(|&(k, v)| (k.to_owned(), v.to_owned()));
    Machine::new(home.into(), "/process".into(), None, env.collect(), 0)
}

#[test]
fn a_known_variable_is_replaced_only_where_a_whole_name_ends_with_it() {
    let machine = machine("/h", &[("CLAUDE_CONFIG_DIR", "cfg")]);
    let expand = |raw| expand(&machine, raw);
    assert_eq!(expand("~"), "/h");
    assert_eq!(expand("~/a/~/b"), "/h/a/~/b");
    assert_eq!(expand("~user/a"), "~user/a");
    assert_eq!(expand("$HOME/a:${HOME}/b$HOME"), "/h/a:/h/b/h");
    assert_eq!(
        expand("$HOMEX/a/$HOME.d/$HOME$HOME"),
        "$HOMEX/a/$HOME.d/$HOME/h"
    );
    assert_eq!(expand("$HOME}/a/${HOME/b"), "/h/a//h/b");
    assert_eq!(expand("$PWD/a/$$PWD"), "/process/a/$/process");
    let config = machine::resolve("/process", "cfg");
    assert_eq!(
        expand(" \u{feff}$CLAUDE_CONFIG_DIR/a\n"),
        format!("{config}/a")
    );
}

#[test]
fn a_config_directory_that_is_not_set_stays_unresolved() {
    let machine = machine("/h", &[]);
    assert_eq!(
        resolve(&machine, "$CLAUDE_CONFIG_DIR/x", "/"),
        Err("contains unresolvable shell expansion \"$CLAUDE_CONFIG_DIR\"".into())
    );
}

#[test]
fn the_first_expansion_the_guard_cannot_know_is_named() {
    for (path, expansion) in [
        ("a/$X/b", Some("$X")),
        ("a/${X}b", Some("${X}")),
        ("a/${X", Some("${X")),
        ("$_x1-y", Some("$_x1")),
        ("$1/$(ls)", Some("$(")),
        ("é$é`x`", Some("`")),
        ("$1/$/${1}/$", None),
        ("${(x)}", None),
        ("a/b", None),
    ] {
        assert_eq!(unresolved(path), expansion, "{path}");
    }
}

#[test]
fn an_empty_path_and_a_nul_are_refused() {
    let machine = machine("/h", &[]);
    let refused = |raw| resolve(&machine, raw, "/").expect_err("no path");
    assert_eq!(refused(""), "empty or non-string path");
    assert_eq!(refused("a\0b"), "path contains a NUL byte");
}

#[test]
fn only_a_path_without_a_root_depends_on_the_working_directory() {
    let machine = machine(if cfg!(windows) { r"C:\h" } else { "/h" }, &[]);
    for raw in ["~/x", "$HOME/x", "/x", " /x"] {
        assert!(!is_cwd_relative(&machine, raw), "{raw}");
    }
    for raw in ["x", "./x", "../x", "$X/x", "", "~x"] {
        assert!(is_cwd_relative(&machine, raw), "{raw}");
    }
}

#[cfg(windows)]
#[test]
fn a_windows_path_resolves_with_either_separator() {
    let scratch = Scratch::new();
    let machine = machine(scratch.path(), &[]);
    let file = format!(r"{}\.claude\new.json", scratch.path());
    let slashes = file.replace('\\', "/");
    for raw in [
        &file,
        &slashes,
        r"~\.claude\new.json",
        r"$HOME\.claude/new.json",
    ] {
        assert_eq!(resolve(&machine, raw, "/").as_ref(), Ok(&file), "{raw}");
    }
}

#[cfg(windows)]
#[test]
fn a_git_bash_drive_and_a_local_admin_share_resolve_to_the_drive() {
    let scratch = Scratch::new();
    let machine = machine(scratch.path(), &[]);
    let file = format!(r"{}\.glance\config.json", scratch.path());
    let (drive, tail) = file.split_once(r":\").expect("a drive");
    let (lower, tail) = (drive.to_lowercase(), tail.replace('\\', "/"));
    for raw in [
        format!("/{lower}/{tail}"),
        format!("/{drive}/{tail}"),
        format!("///{lower}/{tail}"),
        format!("/tmp/../{lower}/{tail}"),
        format!("/cygdrive/{lower}/{tail}"),
        format!("//localhost/{lower}$/{tail}"),
        format!(r"\\127.0.0.1\{drive}$\{tail}"),
        format!("/proc/cygdrive/{lower}/{tail}"),
        format!("/proc/self/root/{lower}/{tail}"),
        format!("/proc/self/root/proc/cygdrive/{lower}/{tail}"),
        format!("//127.0.0.2/{lower}$/{tail}"),
        format!("//localhost./{lower}$/{tail}"),
        format!("//0--1.ipv6-literal.net/{lower}$/{tail}"),
        format!("//this-machine.local/{lower}$/{tail}"),
        format!("//?/UNC/localhost/{lower}$/{tail}"),
        format!(r"\\?\unc\other\{drive}$\{tail}"),
        format!("/proc/self/root/../{lower}/{tail}"),
        format!("/proc/cygdrive/../{lower}/{tail}"),
        format!("/dev/fd/../root/{lower}/{tail}"),
        format!("/proc/$$/root/{lower}/{tail}"),
    ] {
        assert_eq!(resolve(&machine, &raw, "/").as_ref(), Ok(&file), "{raw}");
    }
}

#[cfg(windows)]
#[test]
fn only_a_drive_spelling_becomes_a_drive() {
    let machine = machine(r"C:\h", &[]);
    for (raw, path) in [
        ("/c", "c:/"),
        ("/c/$X/../y", "c:/$X/../y"),
        (r"\c\x", r"\c\x"),
        ("//c/x", "//c/x"),
        ("/cc/x", "/cc/x"),
        ("/cygdrive/x", "x:/"),
        ("/cygdrive/xx", "/cygdrive/xx"),
        ("//other/c$/x", "c:/x"),
        ("//other/cc$/x", "//other/cc$/x"),
        ("//?/c:/x", "//?/c:/x"),
        ("/proc/cygdrive", "/"),
        ("/proc/cygdrive/xx", "/proc/cygdrive/xx"),
        ("/proc/self/cwd/x/y", "./x/y"),
        ("/proc/321/cwd/../x", "./../x"),
        ("/dev/fd/../cwd/../x", "./../x"),
        ("/proc/self/root/proc/self/cwd/x", "./x"),
        ("/proc/self/root/../c/x", "c:/x"),
        ("/proc/cygdrive/..", "/"),
        ("/c/x/y/../..", "c:/"),
        ("/c/x/../..", "/"),
        ("/dev/fd/c/x", "/dev/fd/c/x"),
        ("/PROC/cygdrive/c/x", "/PROC/cygdrive/c/x"),
        ("//localhost/c/x", "//localhost/c/x"),
        ("c/x", "c/x"),
    ] {
        assert_eq!(expand(&machine, raw), path, "{raw}");
    }
}

#[cfg(windows)]
#[test]
fn a_path_under_the_git_bash_root_starts_with_its_drive() {
    let scratch = Scratch::new();
    let machine = machine(scratch.path(), &[]);
    let file = format!(r"{}\.glance\config.json", scratch.path());
    let (drive, tail) = file.split_once(r":\").expect("a drive");
    let below = format!("{}/{}", drive.to_lowercase(), tail.replace('\\', "/"));
    for dir in [
        "/",
        "//",
        "/usr/..",
        "/c/..",
        "/proc/cygdrive",
        "/proc/self/root",
        "/proc/321/root",
        "/proc/self/root/..",
        "/proc/cygdrive/..",
    ] {
        let root = resolve(&machine, dir, r"C:\project").expect("a directory");
        assert_eq!(root, "/", "{dir}");
        assert_eq!(
            resolve(&machine, &below, &root).as_ref(),
            Ok(&file),
            "{dir}"
        );
    }
    assert_eq!(resolve(&machine, ".", "/").as_deref(), Ok("/"));
    let (folder, rest) = below.split_once('/').expect("a drive");
    let on_drive = resolve(&machine, folder, "/").expect("a directory");
    assert_eq!(resolve(&machine, rest, &on_drive), Ok(file));
}

#[cfg(windows)]
#[test]
fn a_drive_relative_path_is_under_the_working_directory_only_on_its_drive() {
    let machine = machine(r"C:\h", &[]);
    // A drive that exists comes back in the case the file system gives it.
    let resolve = |raw, cwd| resolve(&machine, raw, cwd).map(|path| path.to_lowercase());
    let path = |path: &str| Ok(path.to_owned());
    assert_eq!(resolve("e:a/b", r"E:\project"), path(r"e:\project\a\b"));
    assert_eq!(resolve(r"E:..\a", r"e:\project"), path(r"e:\a"));
    assert_eq!(resolve("e:a/b", r"C:\project"), path(r"e:\a\b"));
    assert_eq!(resolve("e:", r"C:\project"), path("e:\\"));
    assert_eq!(resolve("e:a/b", "/"), path(r"e:\a\b"));
    for (raw, relative) in [
        ("e:a", true),
        (" E:", true),
        ("e:/a", false),
        ("ee:a", false),
    ] {
        assert_eq!(is_drive_relative(&machine, raw), relative, "{raw}");
    }
}

#[cfg(windows)]
#[test]
fn the_shells_own_directory_under_proc_is_the_working_directory() {
    let machine = machine(r"C:\h", &[]);
    assert!(is_cwd_relative(&machine, "/proc/self/cwd/a"));
    assert_eq!(
        resolve(&machine, "/proc/self/cwd/a/b", r"E:\project").as_deref(),
        Ok(r"E:\project\a\b")
    );
    for raw in [
        "/proc/self/cwd/../home/a",
        "/proc/321/cwd/../home/a",
        "/dev/fd/../cwd/../home/a",
        "/proc/self/root/proc/self/cwd/../home/a",
    ] {
        let path = resolve(&machine, raw, r"E:\project");
        assert_eq!(path.as_deref(), Ok(r"E:\home\a"), "{raw}");
    }
}

#[cfg(unix)]
#[test]
fn every_spelling_of_a_file_resolves_to_one_path() {
    let scratch = Scratch::new();
    let root = scratch.path();
    std::fs::create_dir_all(format!("{root}/p/.claude")).expect("a directory");
    std::os::unix::fs::symlink(".claude", format!("{root}/p/link")).expect("a link");
    std::os::unix::fs::symlink("p", format!("{root}/q")).expect("a link");
    let machine = machine(root, &[("CLAUDE_CONFIG_DIR", root)]);
    let cwd = format!("{root}/p");
    let file = format!("{root}/p/.claude/new/settings.json");
    for raw in [
        ".claude/new/settings.json",
        ".claude/../.claude/new/settings.json",
        "link/new/settings.json",
        "../q/link/new//./settings.json",
        "~/q/.claude/new/settings.json",
        "${HOME}/p/link/new/settings.json/",
        "$CLAUDE_CONFIG_DIR/p/link/new/settings.json",
    ] {
        assert_eq!(resolve(&machine, raw, &cwd).as_ref(), Ok(&file), "{raw}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_to_a_missing_file_resolves_to_itself() {
    let scratch = Scratch::new();
    let link = format!("{}/link", scratch.path());
    std::os::unix::fs::symlink("missing", &link).expect("a link");
    let loops = format!("{}/loop", scratch.path());
    std::os::unix::fs::symlink("loop", &loops).expect("a link");
    let machine = machine("/h", &[]);
    for path in [link, loops] {
        assert_eq!(resolve(&machine, &path, "/").as_ref(), Ok(&path));
    }
}

#[test]
fn a_huge_path_is_still_resolved() {
    let machine = machine("/h", &[]);
    for part in ["a/", "../", "a/../", "$HOME/", "${", "é/"] {
        // Only finishing matters: each of these once grew with the square of its length.
        let _ = resolve(&machine, &part.repeat(200_000), "/");
    }
}
