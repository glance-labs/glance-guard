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
        format!("//127.0.0.2/{lower}$/{tail}"),
        format!("//localhost./{lower}$/{tail}"),
        format!("//0--1.ipv6-literal.net/{lower}$/{tail}"),
        format!("//this-machine.local/{lower}$/{tail}"),
        format!("//?/UNC/localhost/{lower}$/{tail}"),
        format!("//./{drive}:/{tail}"),
        format!(r"\\?\unc\other\{drive}$\{tail}"),
        format!("/proc/../{lower}/{tail}"),
        format!("/dev/../{lower}/{tail}"),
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
        // A `..` after a link stays: only the shell knows the link's parent.
        ("/proc/self/root/../c/x", "/proc/self/root/../c/x"),
        ("/dev/fd/../cwd/../x", "/dev/fd/../cwd/../x"),
        ("/dev/./fd/3/../x", "/dev/fd/3/../x"),
        ("/dev/shm/../x", "/dev/x"),
        ("/c/x/y/../..", "c:/"),
        ("/c/x/../..", "/"),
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
    for dir in ["/", "//", "/usr/..", "/c/..", "/proc/..", "/dev/.."] {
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
        assert_eq!(cd_reading(&machine, raw).is_some(), relative, "{raw}");
    }
}

#[cfg(windows)]
#[test]
fn a_relative_path_that_climbs_above_its_drive_is_under_the_git_bash_root() {
    let machine = machine(r"C:\h", &[]);
    // A drive that exists comes back in the case the file system gives it.
    let resolve = |raw, cwd| resolve(&machine, raw, cwd).map(|path| path.to_lowercase());
    for (raw, cwd, path) in [
        ("../../x", r"E:\a\b", r"e:\x"),
        ("../../../e/x", r"E:\a\b", r"e:\x"),
        (r"..\..\..\..\..\e\x", r"E:\a\b", r"e:\x"),
        ("../../../c/x", r"E:\a\b", r"c:\x"),
        ("../../..", r"E:\a\b", "/"),
        ("E:/a/../../c/x", r"E:\a\b", r"c:\x"),
        // No drive: under the root of the directory's drive.
        ("../../../usr/x", r"E:\a\b", r"e:\usr\x"),
    ] {
        assert_eq!(resolve(raw, cwd), Ok(path.to_owned()), "{raw}");
    }
}

#[cfg(windows)]
#[test]
fn a_path_through_a_link_stays_as_written_and_is_a_link() {
    let machine = machine(r"C:\h", &[]);
    for (raw, cwd, kept) in [
        ("/proc/self/root/e/x", r"E:\a", "/proc/self/root/e/x"),
        ("/proc/cygdrive/e/x", r"E:\a", "/proc/cygdrive/e/x"),
        (
            "/proc/321/cwd/./../../e/x",
            r"E:\a",
            "/proc/321/cwd/../../e/x",
        ),
        ("/proc/$$/fd/3/x", r"E:\a", "/proc/$$/fd/3/x"),
        ("/proc/$X/root/e", r"E:\a", "/proc/$X/root/e"),
        ("/proc/cpuinfo", r"E:\a", "/proc/cpuinfo"),
        ("/dev/fd/../cwd/x", r"E:\a", "/dev/fd/../cwd/x"),
        ("/dev/fd/3/x", r"E:\a", "/dev/fd/3/x"),
        ("/dev/stdin/../x", r"E:\a", "/dev/stdin/../x"),
        ("../../proc/self/root/e", r"E:\a", "/proc/self/root/e"),
        // After a `cd` to the link, or to a folder above it.
        ("e/x", "/proc/self/root", "/proc/self/root/e/x"),
        ("../root/e", "/proc/self/cwd", "/proc/self/cwd/../root/e"),
        ("self/root/e", "/proc", "/proc/self/root/e"),
        ("fd/3/x", "/dev", "/dev/fd/3/x"),
        ("x", "/dev/fd/3", "/dev/fd/3/x"),
    ] {
        let path = resolve(&machine, raw, cwd).expect("a path");
        assert_eq!(path, kept, "{raw}");
        assert!(is_link(&path), "{raw}");
    }
    // The link alone, and what is no link.
    for raw in [
        "/dev/null",
        "/dev/stdin",
        "/dev/stderr",
        "/dev/fd/3",
        "/dev/fd",
        "/dev/shm/x",
        "/dev/stdinx/y",
        "/proc",
    ] {
        let path = resolve(&machine, raw, r"E:\a").expect("a path");
        assert_eq!(path, raw);
        assert!(!is_link(&path), "{raw}");
    }
    let path = resolve(&machine, "/tmp/$X/../proc/self/root", r"E:\a");
    assert_eq!(
        path,
        Err("contains unresolvable shell expansion \"$X\"".to_owned())
    );
    assert!(!is_link("//proc/self/root"));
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
