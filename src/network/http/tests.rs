use super::*;

#[test]
fn a_proxy_in_the_environment_is_never_used() {
    // The crate fills this in from `HTTPS_PROXY` and the like unless it is told not to.
    let agent = agent(None, None, Trust::default());
    assert!(agent.config().proxy().is_none());
    assert_eq!(agent.config().max_redirects(), 0);
}

#[test]
fn a_url_with_a_login_is_logged_without_it() {
    let url = Url::parse("http://owner:secret@proxy.example:8080/x").expect("a URL");
    assert_eq!(url.origin(), "http://proxy.example:8080");
    assert_eq!(url.host(), "proxy.example");
    for text in [
        "http://a:b@",
        "http://",
        "no scheme",
        "http://a b/",
        "http://x:1:2/",
    ] {
        assert!(Url::parse(text).is_none(), "{text}");
    }
}

#[test]
fn an_error_never_quotes_a_url() {
    let error = describe(Error::BadUri("http://owner:secret@proxy".to_owned()));
    assert_eq!(error, "a URL cannot be used");
    assert_eq!(
        status_line("proxy server responded 502/502"),
        "HTTP/1.1 502 Bad Gateway"
    );
    assert_eq!(
        status_line("proxy server did not respond"),
        "proxy server did not respond"
    );
}
