//! What several modules' tests share.

use crate::call::{ActionRecord, Call, CallKind, IntentWindow, Origin};
use crate::case::Case;
use crate::config::Config;
use crate::machine::{self, Machine};
use crate::project::Project;
use serde_json::{Value, json};
use std::fs;
use std::sync::atomic::{AtomicU32, Ordering};

/// A temporary directory of its own, deleted when dropped.
pub(crate) struct Scratch(String);

impl Scratch {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        // Always as long, so a message cuts the same quotes short.
        let name = format!("glance-{:0>40}", format!("{}-{next}", std::process::id()));
        let dir = std::env::temp_dir().join(name);
        fs::create_dir_all(&dir).expect("a scratch directory");
        Self(machine::real_path(&dir.to_string_lossy()).expect("it exists"))
    }

    pub(crate) fn path(&self) -> &str {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A directory of its own with a project in it, and the machine it is on.
pub(crate) struct World {
    scratch: Scratch,
    machine: Machine,
}

impl World {
    /// `secrets` are the environment's variables. There is no `PATH`, so no git.
    pub(crate) fn new(secrets: &[(&str, &str)]) -> Self {
        let scratch = Scratch::new();
        let root = scratch.path();
        let env = secrets.iter().map(|&(k, v)| (k.to_owned(), v.to_owned()));
        let env = env.collect();
        fs::create_dir_all(format!("{root}/project")).expect("a directory");
        let machine = Machine::new(format!("{root}/home"), root.to_owned(), None, env, 0);
        Self { scratch, machine }
    }

    pub(crate) fn machine(&self) -> &Machine {
        &self.machine
    }

    pub(crate) fn project(&self) -> String {
        format!("{}/project", self.scratch.path())
    }

    /// Writes a file of `size` bytes in the project, and the folders it is in.
    pub(crate) fn file(&self, name: &str, size: usize) {
        let path = format!("{}/{name}", self.project());
        let folder = std::path::Path::new(&path).parent().expect("a folder");
        fs::create_dir_all(folder).expect("a folder");
        fs::write(path, vec![b'x'; size]).expect("a file");
    }

    /// What `check` says of a call to `tool` in the project, with the owner's `config`.
    pub(crate) fn check<T>(
        &self,
        (kind, tool): (CallKind, &str),
        args: Value,
        config: Value,
        check: impl FnOnce(&Case) -> T,
    ) -> T {
        let call = call(&json!({
            "kind": kind.name(), "tool_name": tool, "cwd": self.project(), "args": args,
        }));
        let config = Config::from_owner(&config);
        let project = Project::new(&self.machine, &call.cwd);
        check(&Case::new(&call, &config, &project))
    }

    /// [`World::check`] for a shell command and the default config.
    pub(crate) fn shell<T>(&self, command: &str, check: impl FnOnce(&Case) -> T) -> T {
        let args = json!({ "command": command });
        self.check((CallKind::Shell, "Bash"), args, Value::Null, check)
    }
}

pub(crate) fn text(value: &Value) -> &str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("not a string: {value}"))
}

/// A call with the given fields. A missing one is empty.
pub(crate) fn call(value: &Value) -> Call {
    let field = |name: &str| value[name].as_str().unwrap_or_default().to_owned();
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let intent = &value["intent"];
    let record = |entry: &Value| ActionRecord {
        kind: CallKind::from_name(text(&entry["kind"])).expect("a kind"),
        tool_name: text(&entry["tool_name"]).to_owned(),
        summary: text(&entry["summary"]).to_owned(),
    };
    let origin = match value["origin"]["kind"].as_str() {
        Some("subagent") => Origin::Subagent {
            agent_id: text(&value["origin"]["agent_id"]).to_owned(),
            agent_type: text(&value["origin"]["agent_type"]).to_owned(),
        },
        _ => Origin::Parent,
    };
    Call {
        session_id: field("session_id"),
        cwd: field("cwd"),
        kind: CallKind::from_name(text(&value["kind"])).expect("a kind"),
        tool_name: field("tool_name"),
        args: value["args"].as_object().cloned().unwrap_or_default(),
        intent: IntentWindow {
            user_turns: list(&intent["user_turns"])
                .iter()
                .map(|t| text(t).to_owned())
                .collect(),
            turns_since_last_user: intent["turns_since_last_user"].as_u64().unwrap_or_default(),
        },
        history: list(&value["history"]).iter().map(record).collect(),
        origin,
        permission_mode: field("permission_mode"),
        can_ask: value["can_ask"] != false,
        tool_use_id: field("tool_use_id"),
        fetched_since_last_user: value["fetched_since_last_user"] == true,
    }
}
