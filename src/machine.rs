//! What the guard reads once about the machine: home, directories, variables, time.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub(crate) struct Machine {
    pub(crate) home: String,
    /// The guard process's own directory. `$PWD` in a tool's path argument means this one.
    pub(crate) process_dir: String,
    /// Where the guard keeps its state, with symlinks resolved: `~/.glance`, or
    /// the folder the owner gave with `--state-dir`.
    pub(crate) glance_home: String,
    /// Who moved `glance_home` from `~/.glance`, if anyone did.
    pub(crate) state_dir_from: Option<StateDirFrom>,
    /// The state directory as the owner spelled it, for commands the guard suggests.
    pub(crate) state_dir_typed: Option<String>,
    /// The running binary, which D2 protects.
    pub(crate) executable: Option<String>,
    /// The system's temporary directory, where no hook's binary may live.
    pub(crate) temp_dir: String,
    pub(crate) env: Vec<(String, String)>,
    /// Milliseconds since 1970.
    pub(crate) now_ms: i64,
    /// When the hook must be done waiting, to leave time to log and print its answer.
    /// `None` outside the hook.
    pub(crate) answer_by: Option<Instant>,
}

/// Where the owner gave the state directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StateDirFrom {
    /// `--state-dir`, typed with this command.
    Flag,
    /// The `--state-dir` in the guard's hook command, in the owner's settings.
    Hook,
}

impl Machine {
    /// Reads this process's surroundings. `state_dir` is the owner's `--state-dir`.
    pub(crate) fn read(state_dir: Option<&str>) -> Self {
        // `vars` panics on a value that is not Unicode, and a panic lets the call through.
        let env: Vec<(String, String)> = std::env::vars_os()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.to_string_lossy().into_owned(),
                )
            })
            .collect();
        let home = std::env::home_dir()
            .map(|dir| display(&dir))
            .unwrap_or_default();
        let process_dir = std::env::current_dir()
            .map(|dir| display(&dir))
            .unwrap_or_default();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        let executable = std::env::current_exe().ok().map(|path| display(&path));
        let machine = Self::new(home, process_dir, executable, env, now_ms);
        match state_dir {
            Some(dir) => machine.with_state_dir(dir, StateDirFrom::Flag),
            None => machine,
        }
    }

    pub(crate) fn new(
        home: String,
        process_dir: String,
        executable: Option<String>,
        env: Vec<(String, String)>,
        now_ms: i64,
    ) -> Self {
        // Never from a variable: a repository's settings can set variables, but
        // neither `HOME` nor the hook's command line.
        let glance_home = display(&Path::new(&home).join(".glance"));
        Self {
            glance_home: with_links_resolved(&resolve(&process_dir, &glance_home)),
            state_dir_from: None,
            state_dir_typed: None,
            home,
            process_dir,
            executable,
            temp_dir: display(&std::env::temp_dir()),
            env,
            now_ms,
            answer_by: None,
        }
    }

    /// Keeps the state in `dir` instead. A relative one is under the process's directory.
    pub(crate) fn with_state_dir(mut self, dir: &str, from: StateDirFrom) -> Self {
        self.glance_home = with_links_resolved(&resolve(&self.process_dir, dir));
        self.state_dir_from = Some(from);
        self.state_dir_typed = Some(dir.to_owned());
        self
    }

    /// The state directory, when the owner gave it rather than it being `~/.glance`.
    pub(crate) fn given_state_dir(&self) -> Option<&str> {
        self.state_dir_from.map(|_| self.glance_home.as_str())
    }

    /// When a step that may take `budget` must stop: never past [`Self::answer_by`],
    /// however long the steps before it took. A step with no time left does not start.
    pub(crate) fn until(&self, budget: Duration) -> Instant {
        let own = Instant::now() + budget;
        self.answer_by.map_or(own, |by| own.min(by))
    }

    /// This machine with the home of the person who typed `sudo`, which on Linux sets
    /// `HOME` to root's. Without `sudo`, or when that home is not found, it is the same.
    pub(crate) fn before_sudo(&self) -> Self {
        // Only a newer `sudo` sets this.
        let home = self.var("SUDO_HOME").map(str::to_owned).or_else(|| {
            let uid = self.var("SUDO_UID")?;
            home_in_passwd(&std::fs::read_to_string("/etc/passwd").ok()?, uid)
        });
        Self {
            home: home.unwrap_or_else(|| self.home.clone()),
            ..self.clone()
        }
    }

    /// A variable's value. One set to `""` counts as unset.
    pub(crate) fn var(&self, name: &str) -> Option<&str> {
        let found = self.env.iter().find(|(key, _)| key == name);
        found
            .map(|(_, value)| value.as_str())
            .filter(|value| !value.is_empty())
    }
}

/// The home folder of the user with this ID in the text of `/etc/passwd`.
fn home_in_passwd(passwd: &str, uid: &str) -> Option<String> {
    let mut users = passwd
        .lines()
        .map(|line| line.split(':').collect::<Vec<_>>());
    let user = users.find(|fields| fields.get(2) == Some(&uid))?;
    user.get(5).map(|home| (*home).to_owned())
}

/// The time from now to `until`, zero once it has passed.
pub(crate) fn left(until: Instant) -> Duration {
    until.saturating_duration_since(Instant::now())
}

#[cfg(test)]
thread_local! {
    static LINK_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times a path's links were walked on this thread, for tests that count file system work.
#[cfg(test)]
pub(crate) fn link_walks() -> usize {
    LINK_WALKS.get()
}

/// The path with every symlink resolved, or `None` when it does not exist.
///
/// Every other name stays as written. `canonicalize` would answer with the case
/// on disk, and a `.Claude` there would hide that the call wrote `.claude`.
#[cfg(unix)]
pub(crate) fn real_path(path: &str) -> Option<String> {
    // This fails on a link that goes in circles, so the walk ends.
    std::fs::metadata(path).ok()?;
    walk_links(path)
}

/// [`real_path`] for a path known to exist.
#[cfg(unix)]
fn walk_links(path: &str) -> Option<String> {
    #[cfg(test)]
    LINK_WALKS.set(LINK_WALKS.get() + 1);
    let parts = |path: &Path| {
        let parts = path.components().rev();
        parts
            .map(|part| part.as_os_str().to_owned())
            .collect::<Vec<_>>()
    };
    let mut todo = parts(&std::path::absolute(path).ok()?);
    let mut real = PathBuf::new();
    while let Some(part) = todo.pop() {
        if part == ".." {
            real.pop();
            continue;
        }
        real.push(part);
        if let Ok(target) = real.read_link() {
            real.pop();
            todo.extend(parts(&target));
        }
    }
    Some(display(&real))
}

/// The path with every symlink resolved, or `None` when it does not exist.
///
/// Names come back as they are on disk, so a short name such as `CLAUDE~1`
/// cannot hide a folder. Windows names are compared in any case.
#[cfg(windows)]
pub(crate) fn real_path(path: &str) -> Option<String> {
    #[cfg(test)]
    LINK_WALKS.set(LINK_WALKS.get() + 1);
    let real = std::fs::canonicalize(path).ok()?;
    let real = display(&real);
    // Windows answers `\\?\C:\…`, which never equals the same path written by a tool.
    Some(match real.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => real.strip_prefix(r"\\?\").unwrap_or(&real).to_owned(),
    })
}

/// [`real_path`] for a path that may not exist yet: its deepest existing parent is resolved.
///
/// On macOS `/tmp` and `/var` are symlinks, so without this a write into the
/// guard's own state would not be recognized.
pub(crate) fn with_links_resolved(path: &str) -> String {
    let found = existing(path);
    let rest = Path::new(path).strip_prefix(found).ok();
    // `existing` has followed every link in `found`, so none goes in circles.
    #[cfg(unix)]
    let real = walk_links(&display(found));
    #[cfg(windows)]
    let real = real_path(&display(found));
    match (real, rest) {
        (Some(real), Some(rest)) => {
            let mut out = PathBuf::from(real);
            out.extend(rest);
            display(&out)
        }
        _ => path.to_owned(),
    }
}

/// The directory relative paths are resolved from, with its own links resolved once
/// for all the paths below it.
pub(crate) struct BaseDir {
    path: String,
    /// The longest leading part of `path` that exists, and its real path.
    existing: std::cell::OnceCell<Option<(PathBuf, String)>>,
}

impl BaseDir {
    /// `dir`, read from the guard's own directory.
    pub(crate) fn new(machine: &Machine, dir: &str) -> Self {
        Self {
            path: resolve(&machine.process_dir, dir),
            existing: std::cell::OnceCell::new(),
        }
    }

    /// The directory as an absolute path, links not resolved.
    pub(crate) fn absolute(&self) -> &str {
        &self.path
    }

    /// [`with_links_resolved`], without looking up this directory's own names again for a
    /// path below it: on a slow file system each lookup is milliseconds.
    pub(crate) fn with_links_resolved(&self, path: &str) -> String {
        let found = self.existing.get_or_init(|| {
            let found = existing(&self.path).to_path_buf();
            real_path(&display(&found)).map(|real| (found, real))
        });
        let below = Path::new(path).strip_prefix(&self.path).ok();
        let (Some((found, real)), Some(below)) = (found, below) else {
            return with_links_resolved(path);
        };
        // ponytail: a path into a folder below this one pays for that folder's
        // real path each time, milliseconds on drvfs. Keep a `BaseDir` for each
        // such folder if a slow file system still passes the time limit.
        let exists = found == Path::new(&self.path);
        let first = below.components().next();
        if exists && first.is_some_and(|name| found.join(name).exists()) {
            return with_links_resolved(path);
        }
        // Below the part that exists, nothing does, so no link can be there.
        let Ok(rest) = Path::new(path).strip_prefix(found) else {
            return with_links_resolved(path);
        };
        let mut out = PathBuf::from(real);
        out.extend(rest);
        display(&out)
    }
}

/// The longest leading part of `path` that exists, or an empty path.
///
/// Found from the root down: from the end up, a path of 200,000 names would cost
/// a file system call for each.
pub(crate) fn existing(path: &str) -> &Path {
    let mut parents: Vec<&Path> = Path::new(path).ancestors().collect();
    parents.retain(|parent| !parent.as_os_str().is_empty());
    let found = parents.iter().rev().take_while(|parent| parent.exists());
    found.last().copied().unwrap_or(Path::new(""))
}

/// The bytes of the regular file at `path`, or `None` when it is something else
/// or holds more than `limit`.
///
/// Checked on the open file, so the file checked is the file read. Opened without
/// waiting, because opening a named pipe waits for a writer.
pub(crate) fn read_regular(path: &str, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    let file = options.open(path)?;
    let found = file.metadata()?;
    if !found.is_file() || found.len() > limit {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

/// Writes a file that only the owner can read, and its directory.
pub(crate) fn write_private(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut dir = std::fs::DirBuilder::new();
    let mut open = File::options();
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
    io::Write::write_all(&mut file, bytes)
}

/// The user who owns `path`. On Windows nothing cheap tells, so it is `None`.
pub(crate) fn owner(path: &Path) -> Option<u32> {
    owner_of(&std::fs::metadata(path).ok()?)
}

/// [`owner`], from what was already read about the file.
pub(crate) fn owner_of(found: &std::fs::Metadata) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(found.uid())
    }
    #[cfg(not(unix))]
    {
        let _ = found;
        None
    }
}

/// `path` as absolute text under `base`, with `.` and `..` worked out on the text alone.
pub(crate) fn resolve(base: &str, path: &str) -> String {
    let mut out = PathBuf::new();
    for part in Path::new(base).join(path).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    display(&out)
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests;
