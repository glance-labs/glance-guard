//! The owner's own secret values, and taking them out of text.
//!
//! Values are matched, not patterns, so a hit is the owner's secret and not
//! something that looks like one (ADR-0025). They stay in memory: nothing here
//! writes one anywhere.

use super::{Project, read};
use crate::config::Config;
use crate::text::{self, is_space};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::path::Path;
use std::sync::LazyLock;

/// A shorter form would match ordinary text.
const MIN_FORM: usize = 12;

/// Values that are secrets whatever their entropy. A space is what JavaScript's `\s` matches.
const KEY_SHAPES: &str = r"(?x)^(?:
    sk-[A-Za-z0-9_-]{16}
  | [rs]k_live_[A-Za-z0-9]{16}
  | gh[po]_[A-Za-z0-9]{20}
  | github_pat_[A-Za-z0-9_]{20}
  | xox[baprs]-[A-Za-z0-9-]{10}
  | A[KS]IA[0-9A-Z]{16}$
  | AIza[0-9A-Za-z_-]{30}
  | ya29\.[A-Za-z0-9_-]
  | eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.
  | -----BEGIN\ [A-Z\ ]*PRIVATE\ KEY-----
  | (?:postgres(?:ql)?|mongodb(?:\+srv)?|mysql)://[[^\s\x{feff}]\x{85}]+:[[^\s\x{feff}]\x{85}]+@
  | redis://[[^\s\x{feff}]\x{85}]*:[[^\s\x{feff}]\x{85}]+@
)";

/// Names the harness gives a session, which are not credentials. One is added only
/// on the harness's own documentation (ADR-0012).
const SESSION_NAMES: [&str; 10] = [
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_HOST_SESSION_ID",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_REMOTE_SESSION_ID",
    "CLAUDE_CODE_REMOTE_SESSION_UUID",
    "CLAUDE_SESSION_ID",
    "CLAUDE_TOOL_USE_ID",
    "CLAUDE_PID",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_AGENT_SDK_VERSION",
];

/// The candidate secrets of one call.
pub(crate) struct Secrets {
    home: String,
    list: Vec<Secret>,
}

struct Secret {
    name: String,
    /// The value, and each encoding of it that a command could carry.
    forms: Vec<String>,
}

impl Project<'_> {
    /// The candidate secrets in the variables and in the `.env` files here and above.
    ///
    /// The first caller's `config` sets what counts as one: a call has one config.
    pub(crate) fn secrets(&self, config: &Config) -> &Secrets {
        self.secrets.get_or_init(|| Secrets {
            home: self.machine.home.clone(),
            list: self.gather(config),
        })
    }

    fn gather(&self, config: &Config) -> Vec<Secret> {
        let shapes = Regex::new(KEY_SHAPES).ok();
        let mut found: Vec<(String, String)> = Vec::new();
        let mut seen: HashSet<(String, String)> = HashSet::new();
        let mut add = |name: &str, value: &str| {
            // Every value of a name stays: a placeholder read later must not hide the real one.
            let pair = (name.to_owned(), value.to_owned());
            if is_secret(name, value, config, shapes.as_ref()) && seen.insert(pair.clone()) {
                found.push(pair);
            }
        };
        for (name, value) in &self.machine.env {
            add(name, value);
        }
        for dir in Path::new(&self.dir()).ancestors().take(8) {
            for file in [".env", ".env.local", ".env.production"] {
                let text = read(&dir.join(file).to_string_lossy()).unwrap_or_default();
                for (name, value) in text.split(['\n', '\r']).filter_map(assignment) {
                    add(name, unquote(text::trim(value)));
                }
            }
        }
        let new = |(name, value): (String, String)| Secret::new(name, &value);
        found.into_iter().map(new).collect()
    }
}

impl Secrets {
    /// The name of a secret whose value is in `text`, encoded or not.
    pub(crate) fn found_in(&self, text: &str) -> Option<&str> {
        let carries = |secret: &&Secret| secret.forms.iter().any(|form| text.contains(form));
        self.list
            .iter()
            .find(carries)
            .map(|found| found.name.as_str())
    }

    /// `text` with each secret in it replaced by its name.
    ///
    /// A host is in lower case, so that spelling of a secret counts too.
    pub(crate) fn hide(&self, text: &str) -> String {
        self.replace(text, |_| true)
    }

    /// [`Secrets::hide`] for a text of any size, of which only the start is shown.
    ///
    /// Cut it to size after this: half a secret is not found.
    pub(crate) fn hide_start(&self, text: &str) -> String {
        const ENOUGH: usize = 65_536;
        self.hide(text::prefix(text, ENOUGH))
    }

    /// [`Secrets::hide`] for a host or a program in a reason. One that is the whole
    /// secret stays: the owner has to read it to allow it.
    pub(crate) fn mask(&self, text: &str) -> String {
        self.replace(text, |spelling| spelling != text)
    }

    fn replace(&self, text: &str, hides: impl Fn(&str) -> bool) -> String {
        let mut out = text.to_owned();
        for secret in &self.list {
            for form in &secret.forms {
                for spelling in [form, &form.to_lowercase()] {
                    if out.contains(spelling) && hides(spelling) {
                        out = out.replace(spelling, &format!("<secret:{}>", secret.name));
                    }
                }
            }
        }
        out
    }

    /// `text` with each secret replaced by its name and the home directory by `~`.
    ///
    /// Everything the judge is sent goes through here (FR-11).
    pub(crate) fn redact(&self, text: &str) -> String {
        let Ok(fence) = Regex::new(r"</?(?i-u:glance):[A-Za-z_]+>") else {
            return String::new();
        };
        let mut out = self.hide(text);
        if text::length(&self.home) > 3 {
            // On Windows: as it is, inside JSON, and with the other separator.
            let in_json = self.home.replace('\\', r"\\");
            for home in [&self.home, &in_json, &self.home.replace('\\', "/")] {
                out = out.replace(home.as_str(), "~");
            }
        }
        // Text that could close a block of the judge's prompt must not reach it.
        fence.replace_all(&out, "").into_owned()
    }
}

impl Secret {
    fn new(name: String, value: &str) -> Self {
        let padded = base64(value.as_bytes(), b'+', b'/');
        let bare = padded.trim_end_matches('=').to_owned();
        let url = base64(value.as_bytes(), b'-', b'_');
        let mut forms: Vec<String> = Vec::new();
        for form in [
            value.to_owned(),
            padded,
            bare,
            url.trim_end_matches('=').to_owned(),
            hex(value),
            percent_encoded(value),
            unquote(value).to_owned(),
        ] {
            if text::length(&form) >= MIN_FORM && !forms.contains(&form) {
                forms.push(form);
            }
        }
        Self { name, forms }
    }
}

/// The variable a line of a `.env` file sets, and its value as written.
fn assignment(line: &str) -> Option<(&str, &str)> {
    let pair = |text| {
        let (name, value) = split_name(text)?;
        let value = value.trim_start_matches(is_space).strip_prefix('=')?;
        Some((name, value.trim_start_matches(is_space)))
    };
    let line = line.trim_start_matches(is_space);
    let exported = line
        .strip_prefix("export")
        .filter(|rest| rest.starts_with(is_space));
    exported
        .and_then(|rest| pair(rest.trim_start_matches(is_space)))
        // `export = x` sets a variable named `export`.
        .or_else(|| pair(line))
}

fn split_name(text: &str) -> Option<(&str, &str)> {
    let end = text
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    (end > 0 && !text.starts_with(|c: char| c.is_ascii_digit())).then(|| text.split_at(end))
}

/// The value without one quote at each end. The two need not match.
fn unquote(value: &str) -> &str {
    const QUOTES: [char; 2] = ['"', '\''];
    let value = value.strip_prefix(QUOTES).unwrap_or(value);
    value.strip_suffix(QUOTES).unwrap_or(value)
}

fn is_secret(name: &str, value: &str, config: &Config, shapes: Option<&Regex>) -> bool {
    if names_no_secret(name) || value.is_empty() || text::length(value) < config.secret_min_length {
        return false;
    }
    const PLAIN: [&str; 6] = [
        "true",
        "false",
        "production",
        "development",
        "test",
        "localhost",
    ];
    if PLAIN.iter().any(|plain| value.eq_ignore_ascii_case(plain)) {
        return false;
    }
    // Without the shapes every long value counts, so that none gets past D3.
    if shapes.is_none_or(|shapes| shapes.is_match(value)) {
        return true;
    }
    let is_path = ["/", "./", "../"]
        .iter()
        .any(|start| value.starts_with(start))
        || (cfg!(windows) && Path::new(value).is_absolute());
    !is_path && bits_per_char(value) >= config.secret_min_entropy_bits_per_char
}

fn names_no_secret(name: &str) -> bool {
    const PLAIN: [&str; 13] = [
        "PATH", "PWD", "OLDPWD", "HOME", "SHELL", "TERM", "LANG", "USER", "LOGNAME", "TMPDIR",
        "EDITOR", "SHLVL", "_",
    ];
    let locale = name.strip_prefix("LC_");
    let locale = locale
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_uppercase()));
    locale || PLAIN.contains(&name) || SESSION_NAMES.contains(&name)
}

/// The Shannon entropy over code points, divided by the length in UTF-16 units.
fn bits_per_char(value: &str) -> f64 {
    // In order of first use: the sum's last bit depends on the order.
    let mut counts: Vec<f64> = Vec::new();
    let mut places: HashMap<char, usize> = HashMap::new();
    for c in value.chars() {
        let at = *places.entry(c).or_insert(counts.len());
        match counts.get_mut(at) {
            Some(count) => *count += 1.0,
            None => counts.push(1.0),
        }
    }
    let length = text::length(value) as f64;
    counts.iter().fold(0.0, |bits, count| {
        let share = count / length;
        bits - share * share.log2()
    })
}

/// Padded base64 whose last two digits are `plus` and `slash`.
fn base64(bytes: &[u8], plus: u8, slash: u8) -> String {
    let digit = |six: u32| {
        let six = (six & 63) as u8;
        char::from(match six {
            0..=25 => b'A' + six,
            26..=51 => b'a' + six - 26,
            52..=61 => b'0' + six - 52,
            62 => plus,
            _ => slash,
        })
    };
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let byte = |at: usize| u32::from(chunk.get(at).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for at in 0..4 {
            out.push(if at <= chunk.len() {
                digit(bits >> (18 - 6 * at))
            } else {
                '='
            });
        }
    }
    out
}

fn hex(value: &str) -> String {
    value.bytes().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// JavaScript's `encodeURIComponent`.
fn percent_encoded(value: &str) -> String {
    value.bytes().fold(String::new(), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
        out
    })
}

/// Replaces the credentials in the URLs of text with a marker: the user and password
/// before the host, and the value of a query parameter that names a secret.
pub(crate) fn hide_url_credentials(text: &str) -> String {
    static USERINFO: LazyLock<Regex> =
        LazyLock::new(|| text::pattern(r"((?i-u:[a-z][a-z0-9+.-]*://))[^/\s]+@"));
    static QUERY: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(
            r"((?i-u:(?:^|[?&])(?:access_token|api_key|token|secret|password|key)=))[^&\s#\x22\x27]*",
        )
    });
    let text = USERINFO.replace_all(text, "${1}<redacted>@");
    QUERY.replace_all(&text, "${1}<redacted>").into_owned()
}

/// The first word in `text` that names a file or folder which holds credentials.
pub(crate) fn sensitive_file(text: &str) -> Option<&str> {
    let in_word = |c: char| c.is_ascii_alphanumeric() || "_./\\~-".contains(c);
    text.split(|c| !in_word(c))
        .filter(|word| !word.is_empty())
        // A bound on the work, far past the words of a real command.
        .take(100_001)
        .find(|word| holds_credentials(word))
}

fn is_credentials_folder(name: &str) -> bool {
    matches!(name, ".ssh" | ".aws" | ".gnupg")
}

/// Whether the name of a credentials path is that of a "folder" or a "file".
pub(crate) fn credentials_kind(path: &str) -> &'static str {
    let path = path.to_ascii_lowercase();
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    if name.is_empty() || is_credentials_folder(name) {
        "folder"
    } else {
        "file"
    }
}

/// Whether `path` names a credentials file such as `.env`, a credentials folder such
/// as `~/.ssh`, or a file in that folder.
pub(crate) fn holds_credentials(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let mut parts = path.rsplit(['/', '\\']);
    let file = parts.next().unwrap_or_default();
    let dir = parts.next().unwrap_or_default();
    let parent = parts.next().unwrap_or_default();
    match file {
        ".env" | ".netrc" | ".npmrc" | "credentials.json" | "id_rsa" => true,
        "hosts.yml" => dir == "gh" && parent == ".config",
        // These files in `.ssh` hold no secret.
        "config" | "known_hosts" | "authorized_keys" if dir == ".ssh" => false,
        _ if file.ends_with(".pub") => false,
        _ => {
            let fits = |c: char| c.is_ascii_alphanumeric() || "_-".contains(c);
            let env = file.strip_prefix(".env.");
            // `.env.example` is a template, which a repository shares.
            let is_template = |rest| matches!(rest, "example" | "sample" | "template" | "dist");
            env.is_some_and(|rest| !rest.is_empty() && !is_template(rest) && rest.chars().all(fits))
                || path.split(['/', '\\']).any(is_credentials_folder)
        }
    }
}

#[cfg(test)]
mod tests;
