//! The one place that opens a connection: HTTPS, certificates and the owner's proxy.
//!
//! It follows no redirect, reads no proxy from the environment (ADR-0016) and
//! reads no more than [`BODY_MAX`] of an answer.

use std::sync::Arc;
use std::time::Duration;
use ureq::http::{StatusCode, Uri};
use ureq::tls::{RootCerts, TlsConfig};
use ureq::{Agent, Error, Proxy};

/// No useful answer is this long, so a longer one is dropped and not stored (FR-14).
const BODY_MAX: u64 = 5 * 1024 * 1024;

/// Whose certificates are accepted. The default is Mozilla's list, built in.
#[derive(Clone)]
pub(super) struct Trust(RootCerts);

impl Default for Trust {
    fn default() -> Self {
        Self(RootCerts::WebPki)
    }
}

impl Trust {
    #[cfg(test)]
    pub(super) fn only(certificate: Vec<u8>) -> Self {
        let certificate = ureq::tls::Certificate::from_der(&certificate).to_owned();
        Self(RootCerts::Specific(Arc::new(vec![certificate])))
    }
}

pub(super) struct Reply {
    pub(super) status: u16,
    /// The status in words, such as `Not Found`.
    pub(super) phrase: &'static str,
    pub(super) body: String,
}

/// An absolute URL with a host.
#[derive(Clone)]
pub(super) struct Url(Uri);

impl Url {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let (scheme, rest) = crate::text::trim(text).split_once("://")?;
        let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        let (login, host) = match authority.rsplit_once('@') {
            Some((login, host)) => (format!("{}@", encode(login, b"!$&'()*+,-.:;=_~%")), host),
            None => (String::new(), authority),
        };
        let scheme = scheme.to_ascii_lowercase();
        let uri: Uri = format!("{scheme}://{login}{host}{path}").parse().ok()?;
        // `Uri` takes a port that is no number, and the default port would be used for it.
        let port = host.strip_prefix(uri.host()?)?;
        let known = port.is_empty() || port == ":" || uri.port_u16().is_some();
        known.then_some(Self(uri))
    }

    pub(super) fn scheme(&self) -> &str {
        self.0.scheme_str().unwrap_or_default()
    }

    pub(super) fn host(&self) -> &str {
        self.0.host().unwrap_or_default()
    }

    /// The URL up to its path, without a login, so it can be logged.
    pub(super) fn origin(&self) -> String {
        let port = self.0.port_u16();
        let port = port.map(|port| format!(":{port}")).unwrap_or_default();
        format!("{}://{}{port}", self.scheme(), self.host())
    }
}

/// `text` percent-encoded, except for ASCII letters, digits and `keep`.
pub(super) fn encode(text: &str, keep: &[u8]) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || keep.contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// A GET of `url` that gives up when nothing arrives for `idle_ms`, or never when that is 0.
pub(super) fn get(url: &str, idle_ms: u64, trust: Trust) -> Result<Reply, String> {
    let idle = (idle_ms > 0).then(|| Duration::from_millis(idle_ms));
    let agent = agent(None, idle, trust);
    // npm's short form of an answer leaves out the publish date.
    let sent = agent.get(url).header("accept", "application/json").call();
    sent.and_then(read).map_err(|error| match error {
        Error::Timeout(_) => format!("registry timeout after {idle_ms}ms"),
        error => describe(error),
    })
}

/// A POST of `json`, through `proxy` if there is one.
pub(super) fn post(
    url: &Url,
    headers: &[(&str, &str)],
    json: &str,
    proxy: Option<&Url>,
    trust: Trust,
) -> Result<Reply, String> {
    let through = match proxy {
        Some(proxy) => Some(Proxy::new(&proxy.0.to_string()).map_err(describe)?),
        None => None,
    };
    let mut request = agent(through, None, trust)
        .post(&url.0)
        .header("content-type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.send(json).and_then(read).map_err(|error| {
        let answer = match &error {
            Error::ConnectProxyFailed(answer) => answer,
            _ => return describe(error),
        };
        let port = url.0.port_u16().unwrap_or(443);
        let via = proxy.map(Url::origin).unwrap_or_default();
        format!(
            "Failed to establish tunnel to {}:{port} via {via}/: {}",
            url.host(),
            status_line(answer)
        )
    })
}

fn agent(proxy: Option<Proxy>, idle: Option<Duration>, trust: Trust) -> Agent {
    #[expect(
        deprecated,
        reason = "marked for its lack of post-quantum key exchange, and the others need CMake or a recent CPU"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = TlsConfig::builder()
        .unversioned_rustls_crypto_provider(provider)
        .root_certs(trust.0)
        .build();
    Agent::config_builder()
        .tls_config(tls)
        // Without this line the crate takes a proxy from the environment.
        .proxy(proxy)
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent("glance-guard")
        .timeout_connect(idle)
        .timeout_per_read(idle)
        .timeout_per_write(idle)
        .build()
        .new_agent()
}

fn read(mut response: ureq::http::Response<ureq::Body>) -> Result<Reply, Error> {
    let status = response.status();
    let body = response.body_mut().with_config().limit(BODY_MAX);
    Ok(Reply {
        status: status.as_u16(),
        phrase: status.canonical_reason().unwrap_or_default(),
        body: String::from_utf8_lossy(&body.read_to_vec()?).into_owned(),
    })
}

/// The error for the log. It never quotes a URL, which can hold the proxy's password.
fn describe(error: Error) -> String {
    use std::io::ErrorKind;
    let known = match &error {
        Error::Io(io) => match io.kind() {
            ErrorKind::ConnectionRefused => "ECONNREFUSED",
            ErrorKind::ConnectionReset => "ECONNRESET",
            _ => return error.to_string(),
        },
        Error::HostNotFound => "ENOTFOUND",
        Error::BodyExceedsLimit(_) => "response exceeded 5MB cap",
        Error::BadUri(_) | Error::InvalidProxyUrl => "a URL cannot be used",
        _ => return error.to_string(),
    };
    known.to_owned()
}

/// The proxy's status line, from the crate's `proxy server responded 407/407`.
fn status_line(answer: &str) -> String {
    let code = answer.rsplit(['/', ' ']).next().unwrap_or_default();
    match StatusCode::from_bytes(code.as_bytes()) {
        Ok(status) => format!("HTTP/1.1 {status}"),
        Err(_) => answer.to_owned(),
    }
}

#[cfg(test)]
mod tests;
