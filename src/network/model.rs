//! The judge's request to the model, on the owner's own key.
//!
//! The request carries the key and the answer can allow a call. So only the
//! guard's own config chooses where it goes, never the environment (ADR-0016).

use super::Prompt;
use super::http::{self, Trust, Url};
use crate::config::JudgeConfig;
use crate::text;
use serde_json::{Value, json};

/// Where the request goes unless the config says otherwise.
const ENDPOINT: &str = "https://api.anthropic.com/v1/messages";
const API_VERSION: &str = "2023-06-01";
const LOOPBACK: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];

/// One request, ready to send from another thread.
pub(super) struct Request {
    endpoint: Url,
    proxy: Option<Url>,
    key: String,
    body: String,
}

impl Request {
    pub(super) fn new(config: &JudgeConfig, key: &str, prompt: &Prompt) -> Result<Self, String> {
        let endpoint = endpoint(config)?;
        let proxy = proxy(config)?;
        let body = json!({
            "model": config.model,
            "max_tokens": 400,
            "system": prompt.system,
            "messages": [{ "role": "user", "content": prompt.user }],
        });
        Ok(Self {
            // Plain http is only for this machine, where no proxy is needed.
            proxy: proxy.filter(|_| endpoint.scheme() == "https"),
            endpoint,
            key: key.to_owned(),
            body: body.to_string(),
        })
    }

    #[cfg(test)]
    pub(super) fn destination(&self) -> String {
        self.endpoint.origin()
    }

    /// The model's text, or `""` when a successful answer holds none.
    pub(super) fn send(&self, trust: Trust) -> Result<String, String> {
        let headers = [
            ("x-api-key", self.key.as_str()),
            ("anthropic-version", API_VERSION),
        ];
        let proxy = self.proxy.as_ref();
        let reply = http::post(&self.endpoint, &headers, &self.body, proxy, trust)?;
        let body: Value = serde_json::from_str(&reply.body).unwrap_or_default();
        if !(200..300).contains(&reply.status) {
            let parts = ["type", "message"].map(|key| body["error"][key].as_str());
            let parts: Vec<&str> = parts.into_iter().flatten().collect();
            let mut what = parts.join(": ");
            if what.is_empty() {
                what = reply.phrase.to_owned();
            }
            let error = format!("{} {what}", reply.status);
            return Err(text::prefix(text::trim(&error), 300).to_owned());
        }
        // An answer can open with a block of thinking.
        let blocks = body["content"].as_array().into_iter().flatten();
        let text = blocks
            .filter(|block| block["type"] == "text")
            .map(|block| block["text"].as_str().unwrap_or_default())
            .next();
        Ok(text.unwrap_or_default().to_owned())
    }
}

fn endpoint(config: &JudgeConfig) -> Result<Url, String> {
    let text = config.endpoint.as_deref().unwrap_or(ENDPOINT);
    let Some(url) = Url::parse(text) else {
        let start = text::prefix(text, 80);
        return Err(format!("judge.endpoint is not a URL: {start}"));
    };
    let local = LOOPBACK
        .iter()
        .any(|host| host.eq_ignore_ascii_case(url.host()));
    if url.scheme() == "https" || (url.scheme() == "http" && local) {
        return Ok(url);
    }
    Err(format!(
        "judge.endpoint must be https, or http to a loopback address: {}",
        url.origin()
    ))
}

/// The owner's proxy. An error here does not quote it: it can hold a password.
fn proxy(config: &JudgeConfig) -> Result<Option<Url>, String> {
    let Some(text) = &config.proxy else {
        return Ok(None);
    };
    let url = Url::parse(text).ok_or("judge.proxy is not a URL")?;
    if !["http", "https"].contains(&url.scheme()) {
        return Err("judge.proxy must be an http or https URL".to_owned());
    }
    Ok(Some(url))
}
