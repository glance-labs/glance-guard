use super::*;

fn installs(line: &str) -> Vec<Install> {
    let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    read(&words[0], &words[1..])
}

fn install(line: &str) -> Option<Install> {
    let mut installs = installs(line);
    assert!(installs.len() < 2, "{line}");
    installs.pop()
}

fn packages(line: &str) -> Vec<String> {
    install(line).expect("an install").packages
}

#[test]
fn a_package_is_named_without_its_version() {
    assert_eq!(
        packages("npm i a@1 @s/b@^2 @s/c 'd'"),
        ["a", "@s/b", "@s/c", "d"]
    );
    assert_eq!(
        packages("pip install a==1 b[x,y]>=2 c~=1 d;m"),
        ["a", "b", "c", "d"]
    );
    assert_eq!(packages("go get example.com/a/b@v1"), ["example.com/a/b"]);
}

#[test]
fn what_no_registry_holds_is_no_package() {
    let line = "npm i ./a ~/b /c d/e git+ssh://f g.TGZ h.tar.gz @ @@i @s/j/k é l[";
    assert!(packages(line).is_empty());
    assert!(packages("go get @a a//b a/").is_empty());
}

#[test]
fn a_name_of_any_length_is_checked() {
    let long = "a".repeat(215);
    for line in [
        format!("npm i {long}"),
        format!("go get b.example/{long}@latest"),
    ] {
        let names = packages(&line);
        assert!(names[0].ends_with("a…"), "{line}");
        assert_eq!(names[0].chars().count(), 215, "{line}");
    }
}

#[test]
fn the_value_of_a_flag_is_no_package() {
    assert_eq!(
        packages("pip install --index-url https://x a -t dir b"),
        ["a", "b"]
    );
    assert_eq!(packages("npm --silent install --save-dev a"), ["a"]);
}

#[test]
fn npx_runs_the_first_package_it_names() {
    for (line, want) in [
        ("npx -y -p x ./local a b", "x"),
        ("npx -y ./local a b", "a"),
    ] {
        let install = install(line).expect("an install");
        assert_eq!(
            (install.subcommand.as_str(), &install.packages[..]),
            ("", &[want.to_owned()][..])
        );
    }
}

#[test]
fn what_follows_the_package_that_runs_is_its_arguments() {
    for line in [
        "npx a b",
        "bunx a b",
        "bunx --bun a b",
        "uvx a@1 b --with c",
        "npm exec a b",
        "npm create a b",
        "npm exec a b --fix 2>&1",
        "pnpm exec a b 2>/dev/null &",
        "npm exec a b >out",
        "npm exec a b &>out",
        "npx a b(c) &",
        "npx --no-install a b",
        "uvx --no-cache a b",
        "uvx -n a b",
        "pnpm dlx a b",
        "pnpm exec a b",
        "yarn dlx a b",
        "bun x a b",
        "uv tool run a b",
        "pipx run a b",
        "pipx run a b c d",
        "pipx run --python 3.12 a b c > out",
        "npx --no -- a --edit b",
        // The first word is a command of the package that a flag names.
        "npx -p a b c",
        "npx --package=a b c",
        "yarn dlx -p a b c",
        "bunx -p a b c",
        "npm exec --package a -- b c",
        "uvx --from a[x]==1 b c",
        "pipx run --spec a b c",
    ] {
        let want = if line == "npm create a b" {
            "create-a"
        } else {
            "a"
        };
        assert_eq!(packages(line), [want], "{line}");
    }
    // The command of a local project.
    for path in [".", "c/b", "dist/b-1.whl", "b-1.whl"] {
        assert!(packages(&format!("uvx --from {path} b")).is_empty());
    }
}

#[test]
fn a_flag_can_name_more_packages() {
    for line in [
        "npx -p a -p b c",
        "uvx --with a,b[x,y] --with https://h/c,d b",
        "uv tool run -w a b c",
        "npm exec a --package b",
        "npm create a --package=b",
    ] {
        let mut names = packages(line);
        names.sort();
        names.dedup();
        let want: &[&str] = match line {
            "npm create a --package=b" => &["b", "create-a"],
            _ => &["a", "b"],
        };
        assert_eq!(names, want, "{line}");
    }
}

#[test]
fn a_known_flag_before_the_package_hides_nothing() {
    for (program, flags) in [
        ("npx", SWITCHES),
        ("uvx", SWITCHES),
        ("uvx", PYTHON_SWITCHES),
    ] {
        for flag in flags.split_whitespace() {
            let line = format!("{program} {flag} a b");
            assert_eq!(packages(&line), ["a"], "{line}");
        }
    }
    for (program, flags) in [("npx", NPM_VALUES), ("uvx", PYTHON_VALUES)] {
        for flag in flags.split_whitespace() {
            let line = format!("{program} {flag} x a b");
            assert_eq!(packages(&line), ["a"], "{line}");
        }
    }
}

#[test]
fn every_word_counts_where_the_package_is_unclear() {
    for line in [
        "npx --new x a",
        "npx -n x a",
        "npx --isolated x a",
        "pnpm exec -w x b a",
        "pnpm dlx -w x i a",
        "yarn dlx --workspace x a",
        "npm exec --cwd a x",
        "npm exec --filter a x",
        "npx --yes true a",
        "npm exec -p a x",
        "npx -p https://h/x a",
        "uvx --from git+https://h/x a",
        "npm exec --tag --package=a x",
        "npm exec --workspace --package=x a",
        "npm exec --registry --cache x a",
        "npm exec --new npm i a",
        "pnpm dlx > x a",
        "uv tool run 2>&1 a",
        "yarn dlx --package 2>&1 a x",
        "uvx --no-binary-package x a",
        // A later word can bring in a package too.
        "npm exec b & npm i a",
        "pnpm exec b & pnpm add a",
        "npm exec b x --package a",
        "npm exec b ---package a",
        "npm exec b -- /usr/bin/npm i a",
        "npm exec npm@10 --loglevel error i a",
        "npm exec npm in a",
        "npm exec /usr/bin/npm i a",
        "npm exec ./b -- /usr/bin/npm i a",
        "npm exec yarn --package a",
        "pnpm dlx npm@10 i a",
        "bun x npm i a",
        "uv tool run pip --python 3.12 install a",
        "npm exec b --no-package a",
        "npm exec b -NO-package a",
        "npm exec b --no-package=a",
        "npm exec b >out&npm i a",
        "npm exec b 2>&1&npm i a",
        "pnpm exec b &>out&pnpm add a",
        "npm exec --package b ./x&npm i a",
        "npm exec --package b --yes=1&npm i a",
        "npx -p b ./x&npm i a",
        "uv tool run --from .&npm i a",
        "npm exec b $(npm i a )",
        "npm exec b `npm i a `",
        "npm exec b <(npm i a )",
        "npm exec b 2>&1& pip3.12 install a",
        "npm exec b -- python3 -mpip install a",
        "npm exec b -- npm.cmd i a",
        "npm exec b -- NPM i a",
        "npm exec b -- pnpx a",
        "npm exec yarnpkg add a",
        "npm exec b -- $PM i a",
        "npm exec b -- \"${PM}\" a",
        "npm exec b -- np? in a",
        "npm exec b -- py -Impip install a",
        "uv tool run b -- pypy3 -Impip wheel a",
        "npm exec b -- pipenv install a",
        "uv tool run b easy_install a",
        "uv tool run npm i @c/b a",
        "uv tool run --from b npm i python a",
        // No list has this installer.
        "npm exec c ins a",
        "npm exec --package=b -- ./c add a",
        "npm exec --package=b -- $PM add a",
        "pnpm exec /bin/c i a",
        "npm exec b/c add a",
        "npm exec b -- c it a",
        "npm exec b -- /bin/c --yes it a",
        // npm gives these a value.
        "npm exec --no-ca b a",
        "npm exec --no-omit dev a",
        "npm exec --yes null a",
        // bun knows no `--call`.
        "bun x --call a",
    ] {
        assert!(packages(line).contains(&"a".to_owned()), "{line}");
    }
}

#[test]
fn the_package_that_runs_can_be_an_installer() {
    let read = |line: &str| {
        let installs = installs(line).into_iter();
        installs
            .map(|one| (one.manager, one.packages))
            .collect::<Vec<_>>()
    };
    for (line, inner) in [
        ("npx npm@10 i a", "npm"),
        ("bunx npm i a", "npm"),
        ("npx pnpm@9 add a", "pnpm"),
        ("npx -p npm@10 npm i a", "npm"),
        ("uvx pip install a", "pip"),
        ("pipx run pip install a", "pip"),
        ("uvx python@3.12 -m pip install a", "pip"),
    ] {
        let found = read(line);
        assert_eq!(found.len(), 2, "{line}");
        assert_eq!(found[1], (inner.to_owned(), vec!["a".to_owned()]), "{line}");
    }
    assert_eq!(read("npx npx npx a").len(), 3);
    assert_eq!(read("npx npm run build").len(), 1);
    for line in ["uvx python@3.12 a", "pipx run a.py b", "pipx run ./a.py b"] {
        assert_eq!(read(line)[0].1, Vec::<String>::new(), "{line}");
    }
}

#[test]
fn python_runs_an_installer_as_a_module() {
    for line in [
        "python3 -m pip install a",
        "python -mpip install a",
        "py -3 -Im pip install a",
        "python3.12 -W ignore -X dev -m pip install a",
        "pip3.12 install a",
    ] {
        let install = install(line).expect("an install");
        assert_eq!(install.manager, "pip", "{line}");
        assert_eq!(install.packages, ["a"], "{line}");
    }
    for line in [
        "python3",
        "python3 a.py -m pip install a",
        "python3 -m",
        "pythonx -m pip install a",
    ] {
        assert_eq!(install(line), None, "{line}");
    }
}

#[test]
fn an_install_of_what_is_pinned_names_nothing() {
    for (line, subcommand) in [("yarn", ""), ("npm ci x", "ci"), ("npm install", "install")] {
        let install = install(line).expect("an install");
        assert_eq!(install.subcommand, subcommand, "{line}");
        assert!(install.packages.is_empty(), "{line}");
    }
    // An empty word stands where the subcommand would be.
    let empty = read("npm", &[String::new(), "x".to_owned()]);
    assert!(empty[0].packages.is_empty());
}

#[test]
fn a_requirements_file_is_local_or_remote() {
    let install = install("pip install -r a.txt --requirement=b.txt -r HTTPS://x/c.txt -r");
    let install = install.expect("an install");
    assert_eq!(install.requirement_files, ["a.txt", "b.txt"]);
    assert!(install.remote_requirement);
}

#[test]
fn uv_installs_through_two_words() {
    let install = install("uv pip install a").expect("an install");
    assert_eq!(install.subcommand, "pip install");
    assert_eq!(install.packages, ["a"]);
}

#[test]
fn another_program_or_subcommand_installs_nothing() {
    for line in ["npm run build", "ls install x", "cargo build"] {
        assert_eq!(install(line), None, "{line}");
    }
}

#[test]
fn every_word_counts_as_it_is_where_the_package_is_unclear() {
    let names = packages("uv tool run --from b npm i @c/a python");
    assert_eq!(names, ["b", "npm", "i", "@c/a", "python"]);
}

#[test]
fn a_huge_install_is_read_to_its_end() {
    let words = |line: String| line.split(' ').map(str::to_owned).collect::<Vec<_>>();
    let chain = read("npx", &words(format!("{}a", "npx ".repeat(20_000))));
    assert_eq!(chain.len(), 20_001);
    assert_eq!(chain[20_000].packages, ["a"]);

    let flags = read(
        "npm",
        &words(format!("exec {}-p a", "-p x ".repeat(20_000))),
    );
    assert!(flags[0].packages.contains(&"a".to_owned()));

    let names: String = (0..20_000).map(|at| format!(" a{at}")).collect();
    let many = read("npm", &words(format!("i{names}")));
    assert_eq!(many[0].packages.len(), 20_000);
}

#[test]
fn an_install_is_read_past_a_flag_an_alias_or_a_suffix() {
    for line in [
        "npm --prefix d i x",
        "pnpm -C d add x",
        "yarn --cwd d add x",
        "pnpm --filter app add x",
        "pnpm -F app add x",
        "npm -w app i x",
        "bun --cwd d add x",
        "npm ins x",
        "npm inst x",
        "npm it x",
        "npm x x",
        "npm init x",
        "pnpx x",
        "npm.exe i x",
        "NPM.CMD i x",
    ] {
        let want = if line == "npm init x" {
            "create-x"
        } else {
            "x"
        };
        assert_eq!(packages(line), [want], "{line}");
    }
    // To these, `-C` and `--workspace` take no value.
    for line in [
        "dnf -C install x",
        "yum -C install x",
        "pnpm --workspace add x",
    ] {
        assert_eq!(packages(line), ["x"], "{line}");
    }
    assert_eq!(
        install("npm init"),
        Some(Install {
            manager: "npm".to_owned(),
            subcommand: "create".to_owned(),
            ..Install::default()
        })
    );
}

#[test]
fn an_install_from_a_url_or_a_repository_names_no_package() {
    for line in [
        "pip install git+https://h/a.git",
        "pip install https://h/a-1.0-py3-none-any.whl",
        "uv pip install git+ssh://git@h/a.git",
        "pipx install git+https://h/a",
        "uvx --from git+https://h/a a",
        "uvx --with git+https://h/b a",
        "npm i github:owner/repo",
        "npm i owner/repo#main",
        "npm i git@github.com:owner/repo.git",
        "yarn add https://h/a.tgz",
        "npx github:owner/repo",
        "cargo install --git https://h/a",
        "cargo install --git=https://h/a",
        "uv tool install --with=git+https://h/b a",
        "uv tool install --from=git+https://h/a a",
        "npm i lodash@github:owner/repo",
        "npm i GitHub:owner/repo",
        "pip install --editable=git+https://h/a#egg=a",
    ] {
        let found = installs(line);
        assert!(found.iter().any(|install| install.remote_source), "{line}");
        let packages = found.iter().flat_map(|install| &install.packages);
        assert!(packages.filter(|name| *name != "a").count() == 0, "{line}");
    }
    for line in [
        "npm i ./dir @s/x",
        "pip install ./a requests",
        "go install github.com/a/b",
        "npm i file:../dir",
        "npm i file:dir/sub",
        "yarn add link:../pkg",
        "pnpm add workspace:*",
        "bun add C:/x",
        "pip install file:///tmp/a.whl",
        "pip install --index-url=https://h/simple requests",
        "npm i --registry=https://h lodash",
        "npm i npm:@s/x",
        "npm i lodash@npm:@s/x",
        "npm i jsr:@std/path",
        "npm i x@file:../d",
    ] {
        let found = installs(line);
        assert!(found.iter().all(|install| !install.remote_source), "{line}");
    }
    // A name before the URL, in one word: `pip install 'x @ git+https://h/a'`.
    let words = ["install".to_owned(), "x @ git+https://h/a".to_owned()];
    assert!(read("pip", &words)[0].remote_source);
}

#[test]
fn a_flag_before_the_subcommand_does_not_hide_the_install() {
    for (line, want) in [
        ("npm --loglevel warn i ghost", "ghost"),
        ("npm --userconfig c i ghost", "ghost"),
        ("npm --cache d i ghost", "ghost"),
        ("uv --directory d pip install ghost", "ghost"),
        ("uv --project p add ghost", "ghost"),
        ("pip --proxy http://p install ghost", "ghost"),
        ("pip3 --timeout 5 install ghost", "ghost"),
        ("pip --retries 2 install ghost", "ghost"),
        ("go -C dir get ghost.example/x", "ghost.example/x"),
    ] {
        assert_eq!(packages(line), [want], "{line}");
    }
}

#[test]
fn what_uv_run_installs_for_the_run_is_a_package() {
    for line in [
        "uv run --with ghost python",
        "uv run --with=ghost python",
        "uv run -w ghost python",
    ] {
        assert_eq!(packages(line), ["ghost"], "{line}");
    }
    // The command `uv run` starts is no package, and a file of requirements is a file.
    assert!(packages("uv run python").is_empty());
    for (line, file) in [
        ("uv run --with-requirements r.txt python", "r.txt"),
        ("uv run --with-editable ./p python", "./p"),
    ] {
        let install = install(line).expect("an install");
        assert!(install.packages.is_empty(), "{line}");
        assert_eq!(install.requirement_files, [file], "{line}");
    }
}

#[test]
fn an_npm_alias_is_checked_by_the_package_it_installs() {
    assert_eq!(packages("npm i x@npm:@ghost/y"), ["@ghost/y"]);
    assert_eq!(packages("npm i x@npm:ghost@^1"), ["ghost"]);
}

#[test]
fn a_js_initializer_is_named_by_the_package_it_runs() {
    for (line, want) in [
        ("npm create vite app", "create-vite"),
        ("npm init vite app", "create-vite"),
        ("npm create create-vite app", "create-vite"),
        ("npm create @scope app", "@scope/create"),
        ("npm create @scope/foo app", "@scope/create-foo"),
    ] {
        assert_eq!(packages(line), [want], "{line}");
    }
}

#[test]
fn an_option_of_uv_run_is_no_package() {
    for line in [
        "uv run --python 3.12 pytest",
        "uv run --python=3.12 pytest",
        "uv run --directory python pytest",
        "uv run -p 3.12 pytest",
    ] {
        assert!(packages(line).is_empty(), "{line}");
    }
    assert_eq!(
        packages("uv run --with ghost --python 3.12 pytest"),
        ["ghost"]
    );
}
