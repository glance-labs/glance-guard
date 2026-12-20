//! D5's lookup of a package name, and the file that remembers the answers (ADR-0011).
//!
//! A package name is the only thing sent, to two fixed hosts. Do not add a third
//! host, a query string, or a header that says anything about this machine.

use super::{Lookup, Online, Package, Registry, http};
use crate::config::D5_ONLINE_MS;
use crate::machine;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

pub(super) const NPM: &str = "registry.npmjs.org";
pub(super) const PYPI: &str = "pypi.org";

/// For all of a call's lookups together. The configured timeout starts over whenever
/// data arrives, so a slow answer could outlast the hook and lose every verdict.
const LIMIT: Duration = Duration::from_millis(D5_ONLINE_MS);

/// A command can name thousands of packages.
const THREADS: usize = 32;

/// The scheme and host of each registry.
#[derive(Debug, PartialEq)]
pub(super) struct Origins {
    pub(super) npm: String,
    pub(super) pypi: String,
}

impl Default for Origins {
    fn default() -> Self {
        Self {
            npm: format!("https://{NPM}"),
            pypi: format!("https://{PYPI}"),
        }
    }
}

impl Origins {
    fn url(&self, package: &Package) -> String {
        // What `encodeURIComponent` leaves alone.
        let encode = |name| http::encode(name, b"-_.!~*'()");
        let name = package.name.as_str();
        match (package.registry, name.strip_prefix('@')) {
            // npm wants the `@` of a scope as it is, and the slash after it encoded.
            (Registry::Npm, Some(scoped)) => format!("{}/@{}", self.npm, encode(scoped)),
            (Registry::Npm, None) => format!("{}/{}", self.npm, encode(name)),
            (Registry::Pypi, _) => format!("{}/pypi/{}/json", self.pypi, encode(name)),
        }
    }
}

pub(super) fn look_up(packages: &[Package], online: &Online) -> Vec<Lookup> {
    if !online.config.d5_registry_check {
        let off = Lookup::Unavailable("registry check disabled".to_owned());
        return vec![off; packages.len()];
    }
    let mut cache = Cache::open(online);
    let mut answers: Vec<Option<Lookup>> = packages.iter().map(|p| cache.get(p)).collect();
    let waiting: Vec<usize> = (0..packages.len())
        .filter(|&at| answers[at].is_none())
        .collect();
    let timed_out = ask(packages, waiting, online, |at, answer| {
        cache.put(&packages[at], &answer);
        answers[at] = Some(answer);
    });
    cache.save();
    let missing = match timed_out {
        true => Lookup::Late,
        false => Lookup::Unavailable("the lookup could not run".to_owned()),
    };
    let answers = answers.into_iter();
    answers
        .map(|answer| answer.unwrap_or_else(|| missing.clone()))
        .collect()
}

/// Asks the registries about the packages in `waiting`, and says whether time ran out first.
fn ask(
    packages: &[Package],
    waiting: Vec<usize>,
    online: &Online,
    mut answered: impl FnMut(usize, Lookup),
) -> bool {
    let deadline = Instant::now() + LIMIT;
    let idle_ms = online.config.d5_registry_timeout_ms;
    let jobs: Vec<(usize, Registry, String)> = waiting
        .into_iter()
        .map(|at| {
            (
                at,
                packages[at].registry,
                online.registries.url(&packages[at]),
            )
        })
        .collect();
    let mut left = jobs.len();
    let jobs = Arc::new((jobs, AtomicUsize::new(0)));
    let (done, answers) = mpsc::channel();
    for _ in 0..left.min(THREADS) {
        let (jobs, done, trust) = (jobs.clone(), done.clone(), online.trust.clone());
        // Not a scoped thread: the scope would wait for a slow lookup past the limit.
        let started = thread::Builder::new().spawn(move || {
            while Instant::now() < deadline
                && let Some((at, registry, url)) =
                    jobs.0.get(jobs.1.fetch_add(1, Ordering::Relaxed))
            {
                let answer = match http::get(url, idle_ms, trust.clone()) {
                    Ok(reply) => read(*registry, &reply),
                    Err(why) => Lookup::Unavailable(why),
                };
                if done.send((*at, answer)).is_err() {
                    return;
                }
            }
        });
        if started.is_err() {
            break;
        }
    }
    drop(done);
    while left > 0 {
        let time = deadline.saturating_duration_since(Instant::now());
        match answers.recv_timeout(time) {
            Ok((at, answer)) => answered(at, answer),
            Err(RecvTimeoutError::Timeout) => return true,
            // The threads stop at the deadline by themselves, or never started.
            Err(RecvTimeoutError::Disconnected) => return Instant::now() >= deadline,
        }
        left -= 1;
    }
    false
}

fn read(registry: Registry, reply: &http::Reply) -> Lookup {
    match reply.status {
        404 => Lookup::Absent,
        200 => match serde_json::from_str::<&RawValue>(&reply.body) {
            Ok(body) => Lookup::Present {
                first_publish: first_publish(registry, body),
            },
            Err(_) => Lookup::Unavailable("unparseable response".to_owned()),
        },
        code => Lookup::Unavailable(format!("HTTP {code}")),
    }
}

/// An object whose values are not read yet. Nobody but the package's author
/// controls most of an answer, so a value the guard does not need cannot spoil it.
type Fields<'a> = BTreeMap<String, &'a RawValue>;

fn fields(json: &RawValue) -> Option<Fields<'_>> {
    serde_json::from_str(json.get()).ok()
}

fn first_publish(registry: Registry, body: &RawValue) -> Option<i64> {
    let body = fields(body)?;
    let seconds = |json: &RawValue| seconds(&serde_json::from_str::<String>(json.get()).ok()?);
    let first = match registry {
        Registry::Npm => seconds(fields(body.get("time")?)?.get("created")?)?,
        Registry::Pypi => {
            let releases = fields(body.get("releases")?)?;
            let files = releases
                .values()
                .filter_map(|files| serde_json::from_str::<Vec<&RawValue>>(files.get()).ok());
            let uploads = files.flatten().filter_map(|file| {
                let file = fields(file)?;
                let time = file.get("upload_time_iso_8601");
                seconds(time.or_else(|| file.get("upload_time"))?)
            });
            uploads.min()?
        }
    };
    first.checked_mul(1000)
}

/// Seconds since 1970 of an ISO 8601 time, such as `2014-12-01T20:11:03.123Z`.
/// One without a zone counts as UTC, which is what PyPI means by it.
fn seconds(text: &str) -> Option<i64> {
    let number = |text: &str, most: i64| {
        let digits =
            !text.is_empty() && text.len() <= 4 && text.bytes().all(|b| b.is_ascii_digit());
        let number = digits.then(|| text.parse::<i64>().ok())??;
        (number <= most).then_some(number)
    };
    let (date, time) = text.split_once(['T', ' ']).unwrap_or((text, "00:00"));
    let mut date = date.splitn(3, '-');
    let year = number(date.next()?, 9999)?;
    let month = number(date.next()?, 12).filter(|&month| month > 0)?;
    let day = number(date.next()?, 31).filter(|&day| day > 0)?;
    let clock = |text: &str| {
        let mut parts = text.splitn(3, ':');
        let hours = number(parts.next()?, 24)?;
        let minutes = number(parts.next()?, 59)?;
        let seconds = match parts.next() {
            Some(text) => number(text.split('.').next()?, 59)?,
            None => 0,
        };
        Some(hours * 3600 + minutes * 60 + seconds)
    };
    let time = time.strip_suffix('Z').unwrap_or(time);
    let (time, offset) = match time.find(['+', '-']) {
        Some(at) => {
            let offset = clock(&time[at + 1..])?;
            let ahead = time[at..].starts_with('+');
            (&time[..at], if ahead { offset } else { -offset })
        }
        None => (time, 0),
    };
    // Days since 1970, with the year counted from March so that a leap day comes last.
    let (year, month) = match month {
        1 | 2 => (year - 1, month + 9),
        _ => (year, month - 3),
    };
    let days = 365 * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day;
    Some((days - 719_469) * 86_400 + clock(time)? - offset)
}

/// The answers of earlier calls. The agent cannot plant one: D2 protects the directory.
struct Cache<'a> {
    online: &'a Online<'a>,
    entries: Map<String, Value>,
    changed: bool,
}

impl<'a> Cache<'a> {
    fn open(online: &'a Online<'a>) -> Self {
        let text = fs::read_to_string(Self::file(online)).unwrap_or_default();
        Self {
            online,
            entries: serde_json::from_str(&text).unwrap_or_default(),
            changed: false,
        }
    }

    fn file(online: &Online) -> String {
        machine::resolve(&online.machine.glance_home, "registry-cache.json")
    }

    /// Named by the registry's real host, whatever address `Origins` sends the lookup to.
    fn key(package: &Package) -> String {
        format!("{}:{}", package.registry.host(), package.name)
    }

    fn now(&self) -> i64 {
        self.online.machine.now_ms / 1000
    }

    fn get(&self, package: &Package) -> Option<Lookup> {
        let entry = self.entries.get(&Self::key(package))?;
        let exists = entry["exists"] == true;
        let config = self.online.config;
        // A name nobody has taken can be registered tomorrow, by an attacker.
        let days = match exists {
            true => config.d5_registry_cache_ttl_days,
            false => config.d5_negative_cache_ttl_days,
        };
        let age = self.now() as f64 - entry["checked_at"].as_f64()?;
        (age < days * 86_400.0).then(|| match exists {
            true => Lookup::Present {
                first_publish: entry["first_publish"]
                    .as_i64()
                    .and_then(|seconds| seconds.checked_mul(1000)),
            },
            false => Lookup::Absent,
        })
    }

    fn put(&mut self, package: &Package, answer: &Lookup) {
        let first_publish = match answer {
            Lookup::Present { first_publish } => first_publish.map(|ms| ms / 1000),
            Lookup::Absent => None,
            Lookup::Unavailable(_) | Lookup::Late => return,
        };
        let entry = json!({
            "exists": *answer != Lookup::Absent,
            "first_publish": first_publish,
            "checked_at": self.now(),
        });
        self.entries.insert(Self::key(package), entry);
        self.changed = true;
    }

    /// Writes the new answers. A file that cannot be written costs a lookup next time.
    fn save(self) {
        if self.changed {
            let text = Value::Object(self.entries).to_string();
            let _ = write_private(Path::new(&Self::file(self.online)), &text);
        }
    }
}

/// Writes a file that only the owner can read, and its directory.
fn write_private(file: &Path, text: &str) -> io::Result<()> {
    let mut dir = fs::DirBuilder::new();
    let mut open = fs::File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        dir.mode(0o700);
        open.mode(0o600);
    }
    if let Some(parent) = file.parent() {
        dir.recursive(true).create(parent)?;
    }
    let mut file = open.write(true).create(true).truncate(true).open(file)?;
    file.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests;
