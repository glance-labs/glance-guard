use super::*;
use crate::tests::Scratch;
use http::Trust;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// A certificate for `judge.invalid`, a name that resolves nowhere, and its key.
const CERTIFICATE: &str = include_str!("../../tests/fixtures/tls/cert.hex");
const KEY: &str = include_str!("../../tests/fixtures/tls/key.hex");

fn unhex(text: &str) -> Vec<u8> {
    let digits: Vec<u32> = text.chars().filter_map(|c| c.to_digit(16)).collect();
    let pairs = digits.chunks(2);
    pairs.map(|pair| (pair[0] * 16 + pair[1]) as u8).collect()
}

#[derive(Clone, Debug)]
pub(super) struct Request {
    pub(super) method: String,
    pub(super) target: String,
    /// With lowercase names.
    pub(super) headers: Vec<(String, String)>,
    pub(super) body: String,
}

impl Request {
    pub(super) fn header(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(key, _)| key == name);
        found.map(|(_, value)| value.as_str())
    }
}

/// What a server does with a request.
#[derive(Clone)]
pub(super) enum Answer {
    Reply(u16, String),
    /// Reads the request and never answers.
    Hang,
    /// Starts an answer and never finishes it.
    Stall,
    /// Opens the tunnel a CONNECT asks for, to this port whatever host it names.
    Tunnel(u16),
}

/// A server on this machine that keeps what it was sent.
pub(super) struct Server {
    pub(super) port: u16,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    pub(super) fn start(answer: impl Fn(&Request) -> Answer + Send + Sync + 'static) -> Self {
        Self::listen(answer, |stream, requests, answer| {
            handle(stream, requests, answer)
        })
    }

    fn start_tls(answer: impl Fn(&Request) -> Answer + Send + Sync + 'static) -> Self {
        Self::listen(answer, |stream, requests, answer| {
            #[expect(deprecated, reason = "the provider the guard uses")]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let key = rustls::pki_types::PrivatePkcs8KeyDer::from(unhex(KEY));
            let config = rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("versions")
                .with_no_client_auth()
                .with_single_cert(vec![unhex(CERTIFICATE).into()], key.into())
                .expect("a certificate");
            let tls = rustls::ServerConnection::new(Arc::new(config)).expect("a connection");
            handle(rustls::StreamOwned::new(tls, stream), requests, answer);
        })
    }

    fn listen<A: Fn(&Request) -> Answer + Send + Sync + 'static>(
        answer: A,
        handle: impl Fn(TcpStream, &Mutex<Vec<Request>>, &A) + Copy + Send + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().expect("an address").port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (kept, answer) = (requests.clone(), Arc::new(answer));
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (kept, answer) = (kept.clone(), answer.clone());
                thread::spawn(move || handle(stream, &kept, &answer));
            }
        });
        Self { port, requests }
    }

    pub(super) fn requests(&self) -> Vec<Request> {
        self.requests.lock().expect("no panic").clone()
    }

    pub(super) fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

/// Reads one request, keeps it and answers it. A client that breaks off ends it.
fn handle<S: Read + Write + 'static>(
    stream: S,
    requests: &Mutex<Vec<Request>>,
    answer: &impl Fn(&Request) -> Answer,
) {
    let mut stream = BufReader::new(stream);
    let Some(request) = receive(&mut stream) else {
        return;
    };
    let answer = answer(&request);
    requests.lock().expect("no panic").push(request);
    let stream = stream.get_mut();
    let _ = match answer {
        Answer::Hang => loop {
            thread::park();
        },
        Answer::Stall => {
            let head = b"HTTP/1.1 200 X\r\nContent-Length: 9\r\n\r\n{";
            let _ = stream.write_all(head).and_then(|()| stream.flush());
            loop {
                thread::park();
            }
        }
        Answer::Tunnel(port) => {
            let opened = stream.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n");
            let plain = (stream as &mut dyn std::any::Any).downcast_mut::<TcpStream>();
            join(plain.expect("a plain proxy"), port);
            opened
        }
        Answer::Reply(status, body) => {
            let length = body.len();
            let head = format!(
                "HTTP/1.1 {status} X\r\nLocation: /elsewhere\r\nContent-Length: {length}\r\n\r\n"
            );
            stream
                .write_all((head + &body).as_bytes())
                .and_then(|()| stream.flush())
        }
    };
}

fn receive(stream: &mut impl BufRead) -> Option<Request> {
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        stream.read_line(&mut line).ok()?;
        match line.trim_end() {
            "" => break,
            line => lines.push(line.to_owned()),
        }
    }
    let mut first = lines.first()?.split(' ');
    let header = |line: &String| {
        let (name, value) = line.split_once(": ")?;
        Some((name.to_lowercase(), value.to_owned()))
    };
    let mut request = Request {
        method: first.next()?.to_owned(),
        target: first.next()?.to_owned(),
        headers: lines.iter().skip(1).filter_map(header).collect(),
        body: String::new(),
    };
    let length = request.header("content-length").unwrap_or("0");
    let mut body = vec![0; length.parse().ok()?];
    stream.read_exact(&mut body).ok()?;
    request.body = String::from_utf8(body).ok()?;
    Some(request)
}

/// Carries bytes both ways between a client and the server on `port`.
fn join(client: &mut TcpStream, port: u16) {
    let mut server = TcpStream::connect(("127.0.0.1", port)).expect("the server");
    let mut up = (
        client.try_clone().expect("a copy"),
        server.try_clone().expect("a copy"),
    );
    thread::spawn(move || {
        let _ = std::io::copy(&mut up.0, &mut up.1);
        let _ = up.1.shutdown(Shutdown::Write);
    });
    let _ = std::io::copy(&mut server, client);
}

pub(super) fn machine(scratch: &Scratch, env: &[(&str, &str)]) -> Machine {
    let env = env.iter().map(|(k, v)| (k.to_string(), v.to_string()));
    let home = scratch.path().to_owned();
    Machine::new(home.clone(), home, None, env.collect(), 1_797_376_000_000)
}

/// The model's reply, or the error, with the judge's settings in `judge`.
fn ask_model(judge: &Value, prompt: &Prompt, trust: Trust) -> Result<String, String> {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[("AI_API_KEY", "sk-ant-dummy-not-a-real-key")]);
    let config = Config::from_owner(&json!({ "judge": judge }));
    let mut online = Online::new(&machine, &config);
    online.trust = trust;
    online.model(prompt)
}

const HELLO: Prompt = Prompt {
    system: "s",
    user: "u",
};

const DENY: &str = r#"{"decision":"deny","reason":"the build folder is the release output"}"#;

/// The API's answer, whose first block is the model's thinking.
fn message() -> Answer {
    let body = json!({ "type": "message", "role": "assistant", "content": [
        { "type": "thinking", "thinking": r#"{"decision":"allow"}"#, "signature": "x" },
        { "type": "text", "text": DENY },
    ]});
    Answer::Reply(200, body.to_string())
}

fn always(answer: Answer) -> impl Fn(&Request) -> Answer + Send + Sync {
    move |_| answer.clone()
}

const SENT: &str = "{\"model\":\"claude-haiku-4-5-20251001\",\"max_tokens\":400,\"system\":\"s\",\
    \"messages\":[{\"role\":\"user\",\"content\":\"u\"}]}";

/// The request the API must get, with `host` for its address.
fn assert_api_call(request: &Request, host: &str) {
    assert_eq!(
        (request.method.as_str(), request.target.as_str()),
        ("POST", "/v1/messages")
    );
    assert_eq!(request.body, SENT);
    for (name, value) in [
        ("host", Some(host)),
        ("content-type", Some("application/json")),
        ("x-api-key", Some("sk-ant-dummy-not-a-real-key")),
        ("anthropic-version", Some("2023-06-01")),
        ("proxy-authorization", None),
    ] {
        assert_eq!(request.header(name), value, "{name}");
    }
}

#[test]
fn the_endpoint_gets_one_request_and_its_text_block_is_the_reply() {
    let unauthorized =
        r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#;
    for (answer, judge, want) in [
        (message(), json!({}), Ok(DENY)),
        (
            Answer::Reply(401, unauthorized.to_owned()),
            json!({}),
            Err("401 authentication_error: invalid x-api-key"),
        ),
        (
            Answer::Hang,
            json!({ "timeout_ms": 400 }),
            Err("The operation was aborted due to timeout"),
        ),
    ] {
        let api = Server::start(always(answer));
        let mut judge = judge;
        judge["endpoint"] = json!(format!("{}/v1/messages", api.origin()));
        let got = ask_model(&judge, &HELLO, Trust::default());
        assert_eq!(got.as_deref().map_err(String::as_str), want);
        let [request] = &api.requests()[..] else {
            panic!("not one request: {:?}", api.requests());
        };
        assert_api_call(request, &format!("127.0.0.1:{}", api.port));
    }
    let plain = json!({ "endpoint": "http://192.0.2.1:51182/v1/messages" });
    let refused = "judge.endpoint must be https, or http to a loopback address: \
        http://192.0.2.1:51182";
    assert_eq!(
        ask_model(&plain, &HELLO, Trust::default()),
        Err(refused.to_owned())
    );
}

/// A repository can set this variable, and the key must not go where it says.
#[test]
fn the_variable_that_moves_the_sdks_endpoint_is_ignored() {
    let elsewhere = Server::start(always(message()));
    let api = Server::start(always(message()));
    let scratch = Scratch::new();
    let origin = elsewhere.origin();
    let env = [("AI_API_KEY", "k"), ("ANTHROPIC_BASE_URL", &origin)];
    let machine = machine(&scratch, &env);
    let judge = json!({ "judge": { "endpoint": format!("{}/v1/messages", api.origin()) } });
    let config = Config::from_owner(&judge);
    let reply = Online::new(&machine, &config).model(&HELLO);
    assert_eq!(reply.as_deref(), Ok(DENY));
    assert_eq!(api.requests().len(), 1);
    assert!(elsewhere.requests().is_empty());
    let request = model::Request::new(&Config::from_owner(&json!({})).judge, "k", &HELLO);
    let request = request.map(|request| request.destination());
    assert_eq!(request.as_deref(), Ok("https://api.anthropic.com"));
}

#[test]
fn a_proxy_opens_a_tunnel_and_never_sees_the_key() {
    let api = Server::start_tls(always(message()));
    let proxy = Server::start(always(Answer::Tunnel(api.port)));
    let judge = json!({
        "endpoint": "https://judge.invalid/v1/messages", "proxy": proxy.origin(),
    });
    let trusted = Trust::only(unhex(CERTIFICATE));
    assert_eq!(ask_model(&judge, &HELLO, trusted).as_deref(), Ok(DENY));
    let [request] = &api.requests()[..] else {
        panic!("not one request: {:?}", api.requests());
    };
    assert_api_call(request, "judge.invalid");

    let error = ask_model(&judge, &HELLO, Trust::default()).expect_err("an unknown certificate");
    assert!(error.contains("UnknownIssuer"), "{error}");
    assert_eq!(api.requests().len(), 1, "it got a second request");

    let tunnels = proxy.requests();
    assert_eq!(tunnels.len(), 2);
    for tunnel in tunnels {
        assert_eq!(
            (tunnel.method.as_str(), tunnel.target.as_str()),
            ("CONNECT", "judge.invalid:443")
        );
        assert_eq!(tunnel.header("host"), Some("judge.invalid:443"));
        assert_eq!(tunnel.header("proxy-authorization"), None);
        assert!(!format!("{tunnel:?}").contains("sk-ant-dummy"));
    }
}

/// There is no direct call instead, and no error quotes the proxy's password.
#[test]
fn a_proxy_that_does_not_work_is_an_error() {
    let refuses = Server::start(always(Answer::Reply(407, String::new())));
    let hangs = Server::start(always(Answer::Hang));
    let tunnel = format!(
        "Failed to establish tunnel to judge.invalid:443 via {}/: \
         HTTP/1.1 407 Proxy Authentication Required",
        refuses.origin()
    );
    for (proxy, want) in [
        (
            format!("http://owner:hunter2@127.0.0.1:{}", refuses.port),
            tunnel.as_str(),
        ),
        (
            "http://owner:hunter2@127.0.0.1:1".to_owned(),
            "ECONNREFUSED",
        ),
        (hangs.origin(), "The operation was aborted due to timeout"),
        (
            "socks5://owner:hunter2@127.0.0.1:1".to_owned(),
            "judge.proxy must be an http or https URL",
        ),
        (
            "http://owner:hunter2@proxy:nope".to_owned(),
            "judge.proxy is not a URL",
        ),
    ] {
        let judge = json!({
            "endpoint": "https://judge.invalid/v1/messages", "proxy": proxy,
            "timeout_ms": if proxy == hangs.origin() { 400 } else { 5000 },
        });
        let got = ask_model(&judge, &HELLO, Trust::default());
        assert_eq!(got, Err(want.to_owned()), "{proxy}");
    }
    let requests = refuses.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].header("proxy-authorization"),
        Some("Basic b3duZXI6aHVudGVyMg==")
    );
    assert_eq!(hangs.requests().len(), 1);
}

#[test]
fn the_key_comes_from_ai_api_key_and_then_anthropic_api_key() {
    let scratch = Scratch::new();
    let key = |env: &[(&str, &str)]| model_key(&machine(&scratch, env)).map(str::to_owned);
    let claude = ("ANTHROPIC_API_KEY", "claude");
    assert_eq!(key(&[]), None);
    assert_eq!(key(&[claude]).as_deref(), Some("claude"));
    assert_eq!(
        key(&[("AI_API_KEY", "any"), claude]).as_deref(),
        Some("any")
    );
    assert_eq!(
        key(&[("AI_API_KEY", ""), claude]).as_deref(),
        Some("claude")
    );
    // A repository's settings can set any variable, and naming another provider
    // must not hide the owner's key and so turn the judge off.
    assert_eq!(
        key(&[("AI_PROVIDER", "openai"), claude]).as_deref(),
        Some("claude")
    );
}

#[test]
fn the_endpoint_is_fixed_unless_the_config_names_a_safe_one() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let origin = |judge: Value| {
        let config = Config::from_owner(&json!({ "judge": judge }));
        let request = model::Request::new(&config.judge, "k", &HELLO);
        drop(Online::new(&machine, &config));
        request.map(|request| request.destination())
    };
    let to = |endpoint: &str| origin(json!({ "endpoint": endpoint }));
    assert_eq!(
        origin(json!({})),
        Ok("https://api.anthropic.com".to_owned())
    );
    for (endpoint, reached) in [
        ("https://models.example/v1", "https://models.example"),
        (
            " HTTPS://models.example:8443",
            "https://models.example:8443",
        ),
        ("http://localhost:1/x", "http://localhost:1"),
        ("http://LOCALHOST:1/x", "http://LOCALHOST:1"),
        ("http://[::1]:1/x", "http://[::1]:1"),
    ] {
        assert_eq!(to(endpoint).as_deref(), Ok(reached));
    }
    for endpoint in [
        "http://models.example/v1",
        "http://127.0.0.1@models.example/",
        "http://127.0.0.1.models.example/",
        "ftp://127.0.0.1/",
    ] {
        let error = to(endpoint).expect_err(endpoint);
        assert!(error.starts_with("judge.endpoint must be https, or http to a loopback address: "));
    }
    for endpoint in [
        "models.example",
        "https://",
        "https://x:nope/",
        "https://x:70000/",
    ] {
        let error = format!("judge.endpoint is not a URL: {endpoint}");
        assert_eq!(to(endpoint), Err(error));
    }
}

#[test]
fn a_proxy_gets_the_login_however_it_is_written() {
    let proxy = Server::start(|_| Answer::Reply(407, String::new()));
    for (login, sent) in [
        ("owner:p%40ss", "owner:p@ss"),
        ("owner:p@s^s {1}", "owner:p@s^s {1}"),
        ("owner:a+b%2Bc", "owner:a+b+c"),
        ("owner", "owner:"),
    ] {
        let judge = json!({
            "endpoint": "https://judge.invalid/",
            "proxy": format!("http://{login}@127.0.0.1:{}", proxy.port),
        });
        let error = ask_model(&judge, &HELLO, Trust::default()).expect_err("refused");
        assert_eq!(
            error,
            format!(
                "Failed to establish tunnel to judge.invalid:443 via {}/: \
                 HTTP/1.1 407 Proxy Authentication Required",
                proxy.origin()
            )
        );
        let request = proxy.requests().pop().expect("a request");
        let login = request.header("proxy-authorization").expect("a login");
        assert_eq!(login, format!("Basic {}", base64(sent)));
        assert!(!format!("{request:?}").contains("sk-ant-dummy"));
    }
}

fn base64(text: &str) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let three = |bytes: &[u8]| {
        let bits = (0..3).fold(0, |bits, at| {
            bits << 8 | *bytes.get(at).unwrap_or(&0) as usize
        });
        let digit = |at: usize| match at <= bytes.len() {
            true => DIGITS[bits >> (18 - 6 * at) & 63] as char,
            false => '=',
        };
        [digit(0), digit(1), digit(2), digit(3)]
    };
    text.as_bytes().chunks(3).flat_map(three).collect()
}

#[test]
fn an_answer_that_is_no_verdict_is_an_error_or_empty() {
    let long = "x".repeat(5 * 1024 * 1024 + 1);
    let many = "y".repeat(400);
    for (status, body, reply) in [
        (
            200,
            r#"{"content":[{"type":"text","text":"yes"},{"type":"text","text":"no"}]}"#,
            Ok("yes"),
        ),
        (
            200,
            r#"{"content":[{"type":"text"},{"type":"text","text":"no"}]}"#,
            Ok(""),
        ),
        (200, r#"{"content":{"type":"text","text":"no"}}"#, Ok("")),
        (
            200,
            r#"{"content":[{"type":"text","text":"half a character: \ud83d"}]}"#,
            Ok(""),
        ),
        (200, "not json", Ok("")),
        (302, "", Err("302 Found")),
        (500, "<html>", Err("500 Internal Server Error")),
        (
            529,
            r#"{"error":{"type":"overloaded_error","message":7}}"#,
            Err("529 overloaded_error"),
        ),
        (200, &long, Err("response exceeded 5MB cap")),
        (
            400,
            &format!(r#"{{"error":{{"message":"{many}"}}}}"#),
            Err(&format!("400 {}", &many[..296])),
        ),
    ] {
        let answer = Answer::Reply(status, body.to_owned());
        let server = Server::start(move |_| answer.clone());
        let judge = json!({ "endpoint": format!("{}/v1", server.origin()) });
        let got = ask_model(&judge, &HELLO, Trust::default());
        assert_eq!(got.as_deref().map_err(String::as_str), reply, "{status}");
        // A redirect would hand the key to whoever the answer names.
        assert_eq!(server.requests().len(), 1);
    }
}

#[test]
fn the_wait_for_the_model_is_the_configured_one_whatever_it_is() {
    let server = Server::start(|_| Answer::Hang);
    let judge = json!({ "endpoint": server.origin(), "timeout_ms": 0 });
    let timeout = Err("The operation was aborted due to timeout".to_owned());
    assert_eq!(ask_model(&judge, &HELLO, Trust::default()), timeout);
    assert_eq!(within(Duration::MAX, || 1), Ok(1));
    let stopped = within(Duration::from_secs(60), || {
        std::panic::resume_unwind(Box::new(()))
    });
    assert_eq!(
        stopped,
        Err::<(), _>("the request stopped unexpectedly".to_owned())
    );
}

/// The steps before the judge used up the hook's time, as a huge transcript, a slow
/// disk or a slow `git` can. The judge then asks at once rather than wait past the
/// hook's deadline, where the hook would say nothing and the harness would decide.
#[test]
fn a_judge_with_no_time_left_in_the_hook_asks_without_sending() {
    use crate::call::{Source, Verdict};
    use crate::judge::{Evidence, judge};
    let allow = r#"{"decision":"allow","reason":"serves the request"}"#;
    let api = Server::start(always(Answer::Reply(200, allow.to_owned())));
    let scratch = Scratch::new();
    let mut machine = machine(&scratch, &[("AI_API_KEY", "sk-ant-dummy-not-a-real-key")]);
    machine.answer_by = Some(Instant::now());
    let config = Config::from_owner(&json!({ "judge": { "endpoint": api.origin() } }));
    let call = crate::tests::call(&json!({
        "kind": "shell", "tool_name": "Bash", "args": { "command": "curl https://example.com" },
    }));
    let evidence = Evidence {
        hosts: &["example.com".to_owned()],
        is_allowed: &|_| false,
        redact: &str::to_owned,
        detectors: serde_json::Map::new(),
    };
    let online = Online::new(&machine, &config);
    let verdict = judge(&call, &config.judge, &machine, &online, &evidence);
    let why = "The judge could not be reached. This call was raised for confirmation. \
               👀 [Glance] rule: judge unavailable.";
    let want = Verdict::ask_text(Source::Judge, why.to_owned())
        .with("error", "The operation was aborted due to timeout")
        .with("failed_closed", true);
    assert_eq!(verdict, want);
    assert!(api.requests().is_empty());
}
