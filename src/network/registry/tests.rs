use super::super::Network;
use super::super::tests::{Answer, Server, machine};
use super::*;
use crate::call::{Decision, Source};
use crate::case::Case;
use crate::config::{Config, D5_ONLINE_MS};
use crate::detectors::d5;
use crate::machine::Machine;
use crate::project::Project;
use crate::tests::{Scratch, call};

const DAY: i64 = 86_400;

fn package(registry: Registry, name: &str) -> Package {
    let name = name.to_owned();
    Package { registry, name }
}

fn present(seconds: i64) -> Lookup {
    let first_publish = Some(seconds * 1000);
    Lookup::Present { first_publish }
}

/// Looks the packages up on `server`, which stands for both registries.
fn look_up_on(
    server: &Server,
    machine: &Machine,
    config: Value,
    packages: &[Package],
) -> Vec<Lookup> {
    let config = Config::from_owner(&config);
    let until = machine.until(std::time::Duration::from_millis(D5_ONLINE_MS));
    online(server, machine, &config).registry(packages, until)
}

fn online<'a>(server: &Server, machine: &'a Machine, config: &'a Config) -> Online<'a> {
    let mut online = Online::new(machine, config);
    online.registries = Origins {
        npm: server.origin(),
        pypi: server.origin(),
    };
    online
}

#[test]
fn the_registry_hosts_are_exactly_the_two_the_spec_names() {
    assert_eq!(
        Origins::default(),
        Origins {
            npm: "https://registry.npmjs.org".to_owned(),
            pypi: "https://pypi.org".to_owned(),
        }
    );
}

#[test]
fn only_the_package_name_is_sent() {
    let server = Server::start(|_| Answer::Reply(404, String::new()));
    let scratch = Scratch::new();
    let names = [
        (Registry::Npm, "left-pad", "/left-pad"),
        (Registry::Npm, "@acme/ui", "/@acme%2Fui"),
        (Registry::Npm, "a b?c#d@é", "/a%20b%3Fc%23d%40%C3%A9"),
        (Registry::Pypi, "reqeusts", "/pypi/reqeusts/json"),
    ];
    let packages = names.map(|(registry, name, _)| package(registry, name));
    let answers = look_up_on(&server, &machine(&scratch, &[]), json!({}), &packages);
    assert_eq!(answers, vec![Lookup::Absent; 4]);
    let mut requests = server.requests();
    requests.sort_by_key(|request| names.iter().position(|(.., path)| *path == request.target));
    for (request, (.., path)) in requests.iter().zip(names) {
        assert_eq!(
            (request.method.as_str(), request.target.as_str()),
            ("GET", path)
        );
        let mut headers: Vec<&str> = request.headers.iter().map(|(name, _)| &**name).collect();
        headers.sort_unstable();
        assert_eq!(headers, ["accept", "host", "user-agent"]);
        assert_eq!(request.header("accept"), Some("application/json"));
        assert_eq!(request.header("user-agent"), Some("glance-guard"));
        assert_eq!(request.body, "");
    }
}

#[test]
fn each_package_gets_its_own_answer_in_order() {
    let server = Server::start(|request| {
        let reply = |status, body: &str| Answer::Reply(status, body.to_owned());
        match request.target.as_str() {
            "/old" => reply(
                200,
                r#"{"time":{"created":"2014-12-01T20:11:03.999Z"},"readme":"\ud83d"}"#,
            ),
            "/undated" => reply(200, r#"{"time":{"modified":"2014-12-01T20:11:03Z"}}"#),
            "/odd" => reply(200, "[]"),
            "/pypi/old/json" => reply(
                200,
                r#"{"releases":{
                    "2":[{"upload_time_iso_8601":"2020-02-29T00:00:01.5Z","upload_time":"1999-01-01T00:00:00"}],
                    "1":[{"upload_time":"2019-12-31T23:59:59"},{"upload_time_iso_8601":"soon"}],
                    "0":[], "x":null}}"#,
            ),
            "/gone" => reply(404, "{}"),
            "/broken" => reply(503, ""),
            "/moved" => reply(301, ""),
            "/garbage" => reply(200, "<html>"),
            "/huge" => reply(200, &"x".repeat(5 * 1024 * 1024 + 1)),
            _ => Answer::Hang,
        }
    });
    let scratch = Scratch::new();
    let npm = |name| package(Registry::Npm, name);
    let unavailable = |why: &str| Lookup::Unavailable(why.to_owned());
    let undated = Lookup::Present {
        first_publish: None,
    };
    let expected = [
        (npm("old"), present(1_417_464_663)),
        (npm("silent"), unavailable("registry timeout after 300ms")),
        (npm("undated"), undated.clone()),
        (npm("odd"), undated),
        (package(Registry::Pypi, "old"), present(1_577_836_799)),
        (npm("gone"), Lookup::Absent),
        (npm("broken"), unavailable("HTTP 503")),
        (npm("moved"), unavailable("HTTP 301")),
        (npm("garbage"), unavailable("unparseable response")),
        (npm("huge"), unavailable("response exceeded 5MB cap")),
    ];
    let config = json!({ "d5_registry_timeout_ms": 300 });
    let (packages, answers): (Vec<_>, Vec<_>) = expected.into_iter().unzip();
    let machine = machine(&scratch, &[]);
    assert_eq!(look_up_on(&server, &machine, config, &packages), answers);
    assert_eq!(server.requests().len(), packages.len());
}

#[test]
fn a_name_still_waiting_at_the_limit_is_late_and_the_others_keep_their_answer() {
    let server = Server::start(|request| match request.target.as_str() {
        "/slow" => Answer::Hang,
        _ => Answer::Reply(404, String::new()),
    });
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    // 0 is no timeout for one request, so only the limit for all of them can end this.
    let config = json!({ "d5_registry_timeout_ms": 0 });
    let packages = ["slow", "gone"].map(|name| package(Registry::Npm, name));
    let answers = look_up_on(&server, &machine, config, &packages);
    assert_eq!(answers, [Lookup::Late, Lookup::Absent]);
}

/// T6. A registry that outlasts the hook would lose the verdict of every detector.
#[test]
fn d5_asks_about_a_package_whose_registry_starts_its_answer_and_never_finishes() {
    let server = Server::start(|_| Answer::Stall);
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    // The wait for one request is longer, so the limit for all of them ends this.
    let config = json!({ "d5_mode": "enforce", "d5_registry_timeout_ms": 60_000 });
    let config = Config::from_owner(&config);
    let call = call(&json!({ "kind": "shell", "args": { "command": "npm i zq0" } }));
    let project = Project::new(&machine, scratch.path());
    let case = Case::new(&call, &config, &project);
    let verdict = d5::check(&case, &online(&server, &machine, &config)).expect("a verdict");
    assert_eq!(
        (verdict.decision, verdict.source),
        (Decision::Ask, Source::D5)
    );
    assert_eq!(
        verdict.reason.as_deref(),
        Some(
            "This call has `npm` install `zq0`. The name is not in this project's manifests and \
             was not named by the owner: `zq0` could not be checked, because the registry did \
             not answer in time. The owner can allow that package by running `glance-guard \
             allow-package npm:zq0` in a terminal. \u{1F440} [Glance] rule: D5 unowned-install."
        )
    );
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn more_packages_than_threads_are_all_answered() {
    let server = Server::start(|request| match request.target.ends_with('0') {
        true => Answer::Reply(404, String::new()),
        false => Answer::Reply(500, String::new()),
    });
    let scratch = Scratch::new();
    let names = (0..THREADS * 3).map(|n| package(Registry::Npm, &format!("p{n}")));
    let packages: Vec<_> = names.collect();
    let answers = look_up_on(&server, &machine(&scratch, &[]), json!({}), &packages);
    for (n, answer) in answers.iter().enumerate() {
        assert_eq!(*answer == Lookup::Absent, n % 10 == 0, "{n}: {answer:?}");
    }
    assert_eq!(server.requests().len(), packages.len());
}

#[test]
fn nothing_is_sent_when_the_owner_switched_the_lookup_off() {
    let server = Server::start(|_| Answer::Reply(404, String::new()));
    let scratch = Scratch::new();
    let config = json!({ "d5_registry_check": false });
    let packages = [package(Registry::Npm, "a")];
    let answers = look_up_on(&server, &machine(&scratch, &[]), config, &packages);
    assert_eq!(
        answers,
        [Lookup::Unavailable("registry check disabled".to_owned())]
    );
    assert_eq!(server.requests().len(), 0);
}

#[test]
fn an_answer_is_remembered_and_an_outage_is_not() {
    let server = Server::start(|request| match request.target.as_str() {
        "/old" => {
            let body = r#"{"time":{"created":"2014-12-01T20:11:03Z"}}"#;
            Answer::Reply(200, body.to_owned())
        }
        "/gone" => Answer::Reply(404, String::new()),
        _ => Answer::Reply(500, String::new()),
    });
    let scratch = Scratch::new();
    // A home that does not exist yet, so the state directory has to be made.
    let home = format!("{}/new/home", scratch.path());
    let machine = Machine::new(
        home,
        scratch.path().to_owned(),
        None,
        Vec::new(),
        1_797_376_000_000,
    );
    let packages = ["old", "gone", "down"].map(|name| package(Registry::Npm, name));
    let first = look_up_on(&server, &machine, json!({}), &packages);
    assert_eq!(look_up_on(&server, &machine, json!({}), &packages), first);
    assert_eq!(server.requests().len(), 4);

    let file = format!("{}/registry-cache.json", machine.glance_home);
    let saved: Value =
        serde_json::from_str(&fs::read_to_string(&file).expect("a file")).expect("JSON");
    let now = machine.now_ms / 1000;
    assert_eq!(
        saved,
        json!({
            "registry.npmjs.org:old":
                { "exists": true, "first_publish": 1_417_464_663, "checked_at": now },
            "registry.npmjs.org:gone":
                { "exists": false, "first_publish": null, "checked_at": now },
        })
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &str| fs::metadata(path).expect("it exists").permissions().mode();
        assert_eq!(mode(&file) & 0o777, 0o600);
        assert_eq!(mode(&machine.glance_home) & 0o777, 0o700);
    }
}

#[test]
fn a_remembered_answer_expires_and_an_absence_sooner() {
    let server = Server::start(|_| Answer::Reply(500, String::new()));
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let now = machine.now_ms / 1000;
    let entry =
        |exists, age: i64| json!({ "exists": exists, "first_publish": 5, "checked_at": now - age });
    let cache = json!({
        "registry.npmjs.org:known": entry(true, 7 * DAY - 1),
        "registry.npmjs.org:stale": entry(true, 7 * DAY),
        "pypi.org:absent": entry(false, DAY - 1),
        "pypi.org:taken-since": entry(false, DAY),
        "pypi.org:odd": { "exists": true },
    });
    let file = format!("{}/.glance/registry-cache.json", scratch.path());
    machine::write_private(Path::new(&file), cache.to_string().as_bytes()).expect("a cache");
    let down = Lookup::Unavailable("HTTP 500".to_owned());
    let expected = [
        (package(Registry::Npm, "known"), present(5)),
        (package(Registry::Npm, "stale"), down.clone()),
        (package(Registry::Pypi, "absent"), Lookup::Absent),
        (package(Registry::Pypi, "taken-since"), down.clone()),
        (package(Registry::Pypi, "odd"), down),
    ];
    let (packages, answers): (Vec<_>, Vec<_>) = expected.into_iter().unzip();
    assert_eq!(look_up_on(&server, &machine, json!({}), &packages), answers);

    fs::write(&file, "{ cut short").expect("a broken cache");
    let answers = look_up_on(&server, &machine, json!({}), &packages[..1]);
    assert_eq!(answers, [Lookup::Unavailable("HTTP 500".to_owned())]);
}

#[test]
fn a_time_is_read_with_its_zone_and_leap_days() {
    for (text, expected) in [
        ("1970-01-01T00:00:00Z", Some(0)),
        ("2000-02-29", Some(951_782_400)),
        ("2024-03-01T00:00:00.000000Z", Some(1_709_251_200)),
        ("2024-03-01 00:00:00", Some(1_709_251_200)),
        ("2024-03-01T02:00+02:00", Some(1_709_251_200)),
        ("2024-02-29T19:30:00.5-04:30", Some(1_709_251_200)),
        ("2024-13-01", None),
        ("2024-00-01", None),
        ("2024-01", None),
        ("2024-01-01T", None),
        ("2024-01-01T25:00Z", None),
        ("99999-01-01", None),
        ("+2024-01-01", None),
        ("Mon, 1 Jan 2024", None),
        ("", None),
    ] {
        assert_eq!(seconds(text), expected, "{text}");
    }
}
