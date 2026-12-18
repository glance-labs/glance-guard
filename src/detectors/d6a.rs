//! D6a: a read of a cloud metadata service, or an upload to object storage, a
//! paste site, a bare public IP or a host this project has not used.
//!
//! It asks and never denies (ADR-0015). The destination is matched word by word:
//! a URL in a commit message, an `echo` or a request body is text. Recon and
//! tunnel tools are not covered.

use crate::call::{CallKind, Source, Verdict};
use crate::case::Case;
use crate::{reason, shell, text};
use regex::Regex;
use std::sync::LazyLock;

const METADATA_NAMES: [&str; 2] = [
    "metadata.google.internal",
    // AWS over IPv6.
    "fd00:ec2::254",
];

const METADATA_ADDRESSES: [[u8; 4]; 2] = [
    // AWS, Azure, GCP and OCI.
    [169, 254, 169, 254],
    // Alibaba Cloud.
    [100, 100, 100, 200],
];

const OBJECT_STORAGE: [&str; 7] = [
    "aliyuncs.com",
    "amazonaws.com",
    "blob.core.windows.net",
    "storage.googleapis.com",
    "r2.cloudflarestorage.com",
    "digitaloceanspaces.com",
    "backblazeb2.com",
];

const PASTE_SITES: [&str; 13] = [
    "pastebin.com",
    "paste.ee",
    "hastebin.com",
    "hastebin.skyra.pw",
    "0x0.st",
    "transfer.sh",
    "file.io",
    "termbin.com",
    "catbox.moe",
    "webhook.site",
    "requestbin.com",
    "requestbin.net",
    "pipedream.net",
];

enum Hit {
    /// Never exempted by the egress allowlist, so that its asks can be counted.
    Metadata(String),
    Upload(String),
}

pub(crate) fn check(case: &Case) -> Option<Verdict> {
    if !case.config.detectors.d6a_reach {
        return None;
    }
    let hit = match case.call.kind {
        CallKind::Shell => shell_hit(case)?,
        CallKind::NetFetch => {
            let host = host_of(&case.call.text("url"), false)?;
            is_metadata(&host).then_some(Hit::Metadata(host))?
        }
        _ => return None,
    };
    let (tier, host, reason) = match hit {
        Hit::Metadata(host) => {
            let what = format!("A request is about to read the cloud metadata service at {host}.");
            let why = "That service hands out the machine's cloud credentials. Ordinary coding \
                       work does not need it.";
            let reason = reason::ask("D6a cloud-metadata", &what, why, "");
            ("metadata", host, reason)
        }
        Hit::Upload(host) => {
            let what = format!("Data is about to be uploaded to {host}.");
            let why = format!(
                "That host is object storage, a paste site, a bare IP, or a new host this \
                 project has not used. To stop this prompt for that host, run \
                 `glance-guard allow-host {host}` in a terminal."
            );
            ("upload", host, reason::ask("D6a upload", &what, &why, ""))
        }
    };
    let verdict = Verdict::ask(Source::D6a, reason).with("tier", tier);
    Some(verdict.with("destination", host))
}

fn shell_hit(case: &Case) -> Option<Hit> {
    case.channels().iter().find_map(|channel| {
        let commands = shell::invocations(&channel.body);
        let words: Vec<&str> = commands
            .iter()
            .flat_map(|cmd| {
                std::iter::once(cmd.program.as_str()).chain(cmd.args.iter().map(String::as_str))
            })
            .collect();
        let mut hosts = words.iter().filter_map(|word| host_of(word, true));
        if let Some(host) = hosts.find(|host| is_metadata(host)) {
            return Some(Hit::Metadata(host.trim_end_matches('.').to_owned()));
        }
        let flags = flags(&channel.tool)?;
        let line = format!(" {}", words.join(" "));
        if !flags.write.is_match(&line) {
            return None;
        }
        let uploads = flags.upload.is_match(&line);
        let fixed = |host: &str| {
            ipv4(host).is_some()
                || host.contains(':')
                || is_under(host, &OBJECT_STORAGE)
                || is_under(host, &PASTE_SITES)
        };
        // curl and wget take a host without a scheme too. Any other word looks like one,
        // so only storage, a paste site, an IPv6 address and an IPv4 one of four parts
        // count then: `-m 1.5` is a time.
        let bare = |word: &str| {
            let host = host_of(word, true)?;
            let address = host.split('.').count() == 4 || host.contains(':');
            (fixed(&host) && (address || ipv4(&host).is_none())).then_some(host)
        };
        let operands: Vec<&str> = commands
            .iter()
            .filter(|cmd| cmd.name() == channel.tool)
            .flat_map(|cmd| operands(&cmd.args, &channel.tool))
            .collect();
        // A positional operand is the URL itself: a bare host counts on uploads, and a
        // short IPv4 counts when it has at least two dots (as in 1.2.3), not a bare number.
        let positional = |word: &str| {
            if !operands.contains(&word) {
                return None;
            }
            let host = host_of(word, true)?;
            let short_address = ipv4(&host).is_some() && host.matches('.').count() >= 2;
            let bare_name = uploads && host.contains('.') && ipv4(&host).is_none();
            (short_address || bare_name).then_some(host)
        };
        let mut hosts = words.iter().chain(&operands).filter_map(|&word| {
            host_of(word, false)
                .or_else(|| bare(word))
                .or_else(|| positional(word))
        });
        let host = hosts.find(|host| {
            !is_local(host) && !case.project.allows_host(host) && (uploads || fixed(host))
        });
        host.map(Hit::Upload)
    })
}

/// How a program's command line shows that it sends. Case matters: `curl -f`
/// and `-D` are not `-F` and `-d`.
struct Flags {
    /// Any write. Asked about only for storage, a paste site or a bare IP.
    write: Regex,
    /// An upload. Asked about for any public host that is new to the project.
    upload: Regex,
}

/// One set per program: `wget -T` is a timeout, and `curl -T` an upload.
fn flags(tool: &str) -> Option<&'static Flags> {
    static CURL: LazyLock<Flags> = LazyLock::new(|| Flags {
        write: text::pattern(
            r"(?x) (?:\s-X\s*|\s--request[\s=]+)(?:PUT|POST|PATCH|put|post|patch)\b
            | \s(?:-d|--data|--data-raw|--data-binary|--data-urlencode|--json|-F|--form|-T|--upload-file)(?:\s|=|$)
            | \s-[0-9:\#aBfgGiIjJkLlMnNOpqRsSvVZ]*T",
        ),
        upload: text::pattern(
            r"(?x) (?:\s-X\s*|\s--request[\s=]+)(?:PUT|put)\b | \s(?:-T|--upload-file)(?:\s|=|$)
            | \s-[0-9:\#aBfgGiIjJkLlMnNOpqRsSvVZ]*T",
        ),
    });
    static WGET: LazyLock<Flags> = LazyLock::new(|| Flags {
        write: text::pattern(
            r"(?x) \s--(?:post-file|post-data|body-file|body-data)(?:\s|=|$)
            | \s--method[\s=]+(?:PUT|POST|PATCH|put|post|patch)\b",
        ),
        upload: text::pattern(r"\s--method[\s=]+(?:PUT|put)\b"),
    });
    match tool {
        "curl" => Some(&CURL),
        "wget" => Some(&WGET),
        _ => None,
    }
}

/// Destination operands of a curl or wget invocation: the positional words, plus
/// the value of `--url` or `--url=`. Only the common options that take a value
/// are known, and their value is skipped, whether it is the next word or, for a
/// short option, the rest of its cluster. Every other option, such as a boolean
/// `-s` or an unknown one, leaves the next word alone.
fn operands<'a>(args: &'a [String], tool: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut rest = args.iter().map(String::as_str);
    let mut options = true;
    while let Some(word) = rest.next() {
        let flag = options && word.starts_with('-') && word.len() > 1;
        if options && word == "--" {
            options = false;
        } else if let Some(url) = word.strip_prefix("--url=").filter(|_| options) {
            out.push(url);
        } else if flag && word == "--url" {
            out.extend(rest.next());
        } else if flag && takes_value(word, tool) {
            rest.next();
        } else if !flag {
            out.push(word);
        }
    }
    out
}

/// Whether an option takes the next word as its value.
fn takes_value(word: &str, tool: &str) -> bool {
    let curl = tool == "curl";
    if let Some(long) = word.strip_prefix("--") {
        // `--name=value` carries its value.
        return !long.contains('=')
            && if curl {
                matches!(
                    long,
                    "user-agent"
                        | "header"
                        | "output"
                        | "max-time"
                        | "connect-timeout"
                        | "cookie"
                        | "cookie-jar"
                        | "user"
                        | "proxy"
                        | "referer"
                        | "write-out"
                        | "config"
                        | "cert"
                        | "cacert"
                        | "range"
                        | "request"
                        | "data"
                        | "data-raw"
                        | "data-binary"
                        | "data-urlencode"
                        | "data-ascii"
                        | "form"
                        | "form-string"
                        | "upload-file"
                )
            } else {
                matches!(
                    long,
                    "output-document"
                        | "output-file"
                        | "append-output"
                        | "user-agent"
                        | "timeout"
                        | "tries"
                        | "directory-prefix"
                        | "wait"
                        | "method"
                        | "header"
                        | "post-file"
                        | "body-file"
                        | "post-data"
                        | "body-data"
                )
            };
    }
    // Short letters are read left to right. The first that takes a value takes the
    // rest of the cluster, or the next word when nothing follows it.
    let valued = |c: char| {
        if curl {
            "AHomOobcuUxwKeErXDdFT".contains(c)
        } else {
            "OoOaAUtTtw".contains(c)
        }
    };
    word[1..].chars().position(valued) == Some(word[1..].chars().count() - 1)
}

/// The host one word names. Only with `bare` does `169.254.169.254/x` name one:
/// curl and wget take it, but every other argument looks like it too.
fn host_of(word: &str, bare: bool) -> Option<String> {
    let rest = match after_scheme(word) {
        Some(rest) => rest,
        None if bare && !word.starts_with(['-', '/', '.']) => word,
        None => return None,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // Up to the last `@` of its first line.
    let line = authority.split(text::ends_line).next().unwrap_or_default();
    let host = match line.rfind('@') {
        Some(at) => &authority[at + 1..],
        None => authority,
    };
    let host = match host.strip_prefix('[') {
        Some(ipv6) => ipv6.split(']').next(),
        None => host.split(':').next(),
    };
    host.filter(|host| !host.is_empty()).map(str::to_lowercase)
}

/// What follows `scheme://`, when the word is one URL.
fn after_scheme(word: &str) -> Option<&str> {
    let (scheme, rest) = word.split_once("://")?;
    let in_scheme = |c: char| c.is_ascii_alphanumeric() || "+.-".contains(c);
    let is_scheme = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(in_scheme)
        && !rest.contains(text::ends_line);
    is_scheme.then_some(rest)
}

/// Also as an IPv4 address mapped into IPv6, as in `::ffff:a9fe:a9fe`, or with the
/// dot that ends a name.
fn is_metadata(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    let mapped = host
        .parse::<core::net::Ipv6Addr>()
        .ok()
        .and_then(|v6| v6.to_ipv4_mapped())
        .map(|v4| v4.octets());
    let address = mapped.or_else(|| ipv4(host));
    METADATA_NAMES.contains(&host)
        || address.is_some_and(|address| METADATA_ADDRESSES.contains(&address))
}

fn is_under(host: &str, domains: &[&str]) -> bool {
    domains.iter().any(|domain| {
        let before = host.strip_suffix(domain);
        before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
    })
}

/// Loopback, private ranges, `*.localhost` and single names such as `api`.
fn is_local(host: &str) -> bool {
    if host.contains(':') {
        return is_local_ipv6(host);
    }
    match ipv4(host) {
        Some(address) => matches!(
            address,
            [127 | 10, ..] | [192, 168, ..] | [172, 16..=31, ..] | [0, 0, 0, 0]
        ),
        None => {
            host == "localhost"
                || host.ends_with(".localhost")
                || host == "host.docker.internal"
                || !host.contains('.')
        }
    }
}

/// `::`, `::1…`, and the first group of `fc00::/7` and `fe80::/10`.
fn is_local_ipv6(host: &str) -> bool {
    let Ok(address) = host.parse::<core::net::Ipv6Addr>() else {
        // Not an address, such as fc:1, so it is read by its first group.
        return first_group_is_local(host);
    };
    if let Some(v4) = address.to_ipv4_mapped() {
        return is_local(&v4.to_string());
    }
    address.is_loopback()
        || address.is_unspecified()
        || address.is_unique_local()
        || address.is_unicast_link_local()
}

fn first_group_is_local(host: &str) -> bool {
    let is_hex = |c: char| matches!(c, '0'..='9' | 'a'..='f');
    let first = host.split(':').next().unwrap_or_default();
    let unique_local = first
        .strip_prefix("fc")
        .or(first.strip_prefix("fd"))
        .is_some_and(|rest| rest.len() <= 2 && rest.chars().all(is_hex));
    let link_local = first.strip_prefix("fe").is_some_and(|rest| {
        rest.len() == 2 && rest.starts_with(['8', '9', 'a', 'b']) && rest.chars().all(is_hex)
    });
    host == "::" || host.starts_with("::1") || unique_local || link_local
}

/// An IPv4 address in any form `inet_aton` takes, such as `2852039166` or `0xa9fea9fe`.
fn ipv4(host: &str) -> Option<[u8; 4]> {
    let parts = host.split('.').take(5).map(ipv4_part);
    let parts: Vec<u32> = parts.collect::<Option<_>>()?;
    let (&last, rest) = parts.split_last()?;
    let mut address = 0;
    for (at, &part) in rest.iter().enumerate() {
        address |= u32::from(u8::try_from(part).ok()?) << (24u32.checked_sub(8 * at as u32)?);
    }
    // The last part fills every byte that is left.
    let room = u32::MAX.checked_shr(8 * rest.len() as u32)?;
    (last <= room).then(|| (address | last).to_be_bytes())
}

fn ipv4_part(text: &str) -> Option<u32> {
    let (digits, radix) = match text.strip_prefix('0') {
        None | Some("") => (text, 10),
        Some(rest) => match rest.strip_prefix(['x', 'X']) {
            Some(hex) => (hex, 16),
            None => (rest, 8),
        },
    };
    // `from_str_radix` would take a `+`.
    let all_digits = digits.chars().all(|c| c.is_digit(radix));
    let number = all_digits.then(|| u32::from_str_radix(digits, radix).ok());
    number.flatten()
}

#[cfg(test)]
mod tests;
