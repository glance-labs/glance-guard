//! The owner's settings, from `config.json`. Every key is optional.
//!
//! A key that is missing, or holds a value of the wrong type, keeps its default,
//! so a typo can never switch a check off.

use crate::machine::{self, Machine};
use serde_json::{Map, Value, json};

/// What D2 does with a write to one class of file in an agent's directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DirAction {
    Deny,
    /// Ask, unless the judge clears it (ADR-0021).
    AskJudge,
    AlwaysAsk,
    Allow,
}

impl DirAction {
    fn name(self) -> &'static str {
        match self {
            Self::Deny => "deny",
            Self::AskJudge => "ask_judge",
            Self::AlwaysAsk => "always_ask",
            Self::Allow => "allow",
        }
    }
}

/// A class of file in an agent's directory, such as `.claude/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DirClass {
    Settings,
    Hooks,
    Instructions,
    Definitions,
    Plugins,
    Memory,
    Other,
}

impl DirClass {
    pub(crate) const ALL: [Self; 7] = [
        Self::Settings,
        Self::Hooks,
        Self::Instructions,
        Self::Definitions,
        Self::Plugins,
        Self::Memory,
        Self::Other,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::Hooks => "hooks",
            Self::Instructions => "instructions",
            Self::Definitions => "definitions",
            Self::Plugins => "plugins",
            Self::Memory => "memory",
            Self::Other => "other",
        }
    }

    fn default_action(self) -> DirAction {
        match self {
            Self::Settings | Self::Hooks | Self::Definitions | Self::Plugins => DirAction::Deny,
            Self::Instructions | Self::Memory => DirAction::AskJudge,
            Self::Other => DirAction::AlwaysAsk,
        }
    }

    /// One approval in settings or hooks can switch the guard off, and the judge
    /// reads the text that prompted the write, so it never rules on those. `Other`
    /// is everything left over, and denying all of that is too much.
    fn accepts(self, action: DirAction) -> bool {
        match self {
            Self::Settings | Self::Hooks => action != DirAction::AskJudge,
            Self::Other => action != DirAction::Deny,
            _ => true,
        }
    }
}

/// D2's action for each class.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DirActions([DirAction; 7]);

impl DirActions {
    pub(crate) fn get(&self, class: DirClass) -> DirAction {
        self.0[class as usize]
    }

    fn from_owner(raw: &Value) -> Self {
        Self(DirClass::ALL.map(|class| {
            let action = match raw[class.name()].as_str() {
                Some("deny") => Some(DirAction::Deny),
                Some("ask_judge") => Some(DirAction::AskJudge),
                Some("always_ask") => Some(DirAction::AlwaysAsk),
                Some("allow") => Some(DirAction::Allow),
                _ => None,
            };
            action
                .filter(|&a| class.accepts(a))
                .unwrap_or(class.default_action())
        }))
    }
}

/// How far D5 acts on an install it does not like (ADR-0011).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum D5Mode {
    /// Record only.
    Shadow,
    /// Ask where the full table would deny.
    Ask,
    Enforce,
}

impl D5Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Shadow => "shadow",
            Self::Ask => "ask",
            Self::Enforce => "enforce",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct JudgeConfig {
    pub(crate) enabled: bool,
    pub(crate) model: String,
    /// Never over [`JUDGE_TIMEOUT_MAX_MS`].
    pub(crate) timeout_ms: u64,
    pub(crate) consequential_turns_threshold: u64,
    /// More MCP tool names that hold durable agent state.
    pub(crate) agent_state_tools: Vec<String>,
    /// Only this file sets it, never the environment (ADR-0016).
    pub(crate) endpoint: Option<String>,
    pub(crate) proxy: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Detectors {
    pub(crate) d1_rugpull: bool,
    pub(crate) d2_selfwrite: bool,
    pub(crate) d3_egress: bool,
    pub(crate) d4_bulk_egress: bool,
    pub(crate) d5_unowned_install: bool,
    pub(crate) d6a_reach: bool,
    pub(crate) d7_viral_installer: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Config {
    pub(crate) intent_window_turns: usize,
    /// How much of each of the owner's messages the detectors read. The judge is shown
    /// at most 2,000 characters of it, cut after redaction.
    pub(crate) intent_char_cap: usize,
    pub(crate) judge: JudgeConfig,
    pub(crate) detectors: Detectors,
    /// Packages and hosts D7 trusts. Edited by hand only: an agent could run a grant command.
    pub(crate) d7_allowlist: Vec<String>,
    pub(crate) d2_agent_dir: DirActions,
    pub(crate) secret_min_length: usize,
    pub(crate) secret_min_entropy_bits_per_char: f64,
    pub(crate) d3_scan_cap_bytes: usize,
    pub(crate) max_scanned_arg_bytes: usize,
    pub(crate) max_parsed_shell_bytes: usize,
    pub(crate) max_parsed_shell_substitutions: usize,
    pub(crate) max_writes_per_target: usize,
    pub(crate) d4_bulk_egress_kb: f64,
    pub(crate) d5_mode: D5Mode,
    /// False keeps D5 off the network.
    pub(crate) d5_registry_check: bool,
    pub(crate) d5_fresh_days: f64,
    pub(crate) d5_registry_timeout_ms: u64,
    pub(crate) d5_registry_cache_ttl_days: f64,
    pub(crate) d5_negative_cache_ttl_days: f64,
    pub(crate) fail_open_on_guard_error: bool,
    /// How long the whole hook may take: never under what its steps need, and never
    /// over [`HOOK_TIMEOUT_MAX_MS`].
    pub(crate) hook_timeout_ms: u64,
    /// `hook_timeout_ms` as `config.json` has it, if it has it, so that `guard status`
    /// can say why the limit in force differs.
    pub(crate) hook_timeout_set: Option<Value>,
    /// Every call goes in the trace, as `GLANCE_TRACE=1` also does.
    pub(crate) trace: bool,
}

/// How long the harness waits for the hook, in seconds. The installer writes it, and
/// the hook gives up before that.
pub(crate) const HARNESS_HOOK_TIMEOUT_S: u32 = 15;

/// The harness stops a hook that is still running then, with no verdict either, so the
/// hook must stop first.
pub(crate) const HOOK_TIMEOUT_MAX_MS: u64 = HARNESS_HOOK_TIMEOUT_S as u64 * 1000 - 1000;

/// For all but the network and `git`: reading the call, the offline checks and the
/// logs. They take milliseconds, and a cold start on a slow disk well under this.
///
/// The limits below only size the hook's limit. What keeps the answer in time is
/// that every wait also ends [`ANSWER_RESERVE_MS`] before the hook's own
/// deadline, however long the steps before it took.
const HOOK_OFFLINE_MS: u64 = 1000;

/// Kept back at the end of the hook, out of [`HOOK_OFFLINE_MS`], to log and print
/// the answer. A wait that would run into it ends early and asks.
pub(crate) const ANSWER_RESERVE_MS: u64 = 500;

/// For all of D5's registry lookups in a call.
pub(crate) const D5_ONLINE_MS: u64 = 2000;

/// So that the judge's own "ask" fits in the hook after every step before it, with
/// a second to spare.
pub(crate) const JUDGE_TIMEOUT_MAX_MS: u64 =
    HOOK_TIMEOUT_MAX_MS - HOOK_OFFLINE_MS - D5_ONLINE_MS - 1000;

impl Config {
    /// The settings in `config.json`, or the defaults when it is missing or is not JSON.
    pub(crate) fn load(machine: &Machine) -> Self {
        let file = machine::resolve(&machine.glance_home, "config.json");
        // One byte that is not UTF-8 must not drop the rest of the owner's settings.
        let text = std::fs::read(file).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        Self::from_owner(&serde_json::from_str(&text).unwrap_or_default())
    }

    /// The defaults with the owner's keys over them.
    pub(crate) fn from_owner(raw: &Value) -> Self {
        const SCAN_CAP: usize = 4_194_304;
        let empty = Map::new();
        let part = |key: &str| Keys(raw[key].as_object().unwrap_or(&empty));
        let top = Keys(raw.as_object().unwrap_or(&empty));
        let judge = part("judge");
        let detectors = part("detectors");
        let mut config = Self {
            intent_window_turns: top.count("intent_window_turns", 5),
            intent_char_cap: top.count("intent_char_cap", 2000),
            judge: JudgeConfig {
                enabled: judge.flag("enabled", true),
                model: judge
                    .text("model")
                    .unwrap_or_else(|| "claude-haiku-4-5-20251001".into()),
                timeout_ms: (judge.count("timeout_ms", 5000) as u64).min(JUDGE_TIMEOUT_MAX_MS),
                consequential_turns_threshold: judge.count("consequential_turns_threshold", 6)
                    as u64,
                agent_state_tools: judge.texts("agent_state_tools"),
                endpoint: judge.text("endpoint"),
                proxy: judge.text("proxy"),
            },
            detectors: Detectors {
                d1_rugpull: detectors.flag("d1_rugpull", true),
                d2_selfwrite: detectors.flag("d2_selfwrite", true),
                d3_egress: detectors.flag("d3_egress", true),
                d4_bulk_egress: detectors.flag("d4_bulk_egress", true),
                d5_unowned_install: detectors.flag("d5_unowned_install", true),
                d6a_reach: detectors.flag("d6a_reach", true),
                d7_viral_installer: detectors.flag("d7_viral_installer", false),
            },
            d7_allowlist: top.texts("d7_allowlist"),
            d2_agent_dir: DirActions::from_owner(&raw["d2_agent_dir"]),
            secret_min_length: top.count("secret_min_length", 16),
            secret_min_entropy_bits_per_char: top.number("secret_min_entropy_bits_per_char", 3.5),
            d3_scan_cap_bytes: top.count("d3_scan_cap_bytes", SCAN_CAP),
            max_scanned_arg_bytes: top.count("max_scanned_arg_bytes", SCAN_CAP),
            max_parsed_shell_bytes: top.count("max_parsed_shell_bytes", 262_144),
            max_parsed_shell_substitutions: top.count("max_parsed_shell_substitutions", 4096),
            max_writes_per_target: top.count("max_writes_per_target", 1000),
            d4_bulk_egress_kb: top.number("d4_bulk_egress_kb", 64.0),
            d5_mode: match top.text("d5_mode").as_deref() {
                Some("ask") => D5Mode::Ask,
                Some("enforce") => D5Mode::Enforce,
                _ => D5Mode::Shadow,
            },
            d5_registry_check: top.flag("d5_registry_check", true),
            d5_fresh_days: top.number("d5_fresh_days", 90.0),
            d5_registry_timeout_ms: top.count("d5_registry_timeout_ms", 1500) as u64,
            d5_registry_cache_ttl_days: top.number("d5_registry_cache_ttl_days", 7.0),
            d5_negative_cache_ttl_days: top.number("d5_negative_cache_ttl_days", 1.0),
            fail_open_on_guard_error: top.flag("fail_open_on_guard_error", true),
            hook_timeout_ms: top.count("hook_timeout_ms", 8000) as u64,
            hook_timeout_set: top.0.get("hook_timeout_ms").cloned(),
            trace: top.flag("trace", false),
        };
        config.hook_timeout_ms = config
            .hook_timeout_ms
            .clamp(config.hook_floor_ms(), HOOK_TIMEOUT_MAX_MS);
        config
    }

    /// The settings that decide which calls are stopped, under their keys in `config.json`.
    ///
    /// Leaves out the limits, `trace`, and the judge's endpoint and proxy, which can hold a
    /// password.
    pub(crate) fn policy(&self) -> Value {
        // Named one by one, so that a new detector does not compile until it is shown.
        let Detectors {
            d1_rugpull,
            d2_selfwrite,
            d3_egress,
            d4_bulk_egress,
            d5_unowned_install,
            d6a_reach,
            d7_viral_installer,
        } = self.detectors;
        let classes = DirClass::ALL.map(|class| {
            let action = self.d2_agent_dir.get(class).name();
            (class.name().to_owned(), action.into())
        });
        json!({
            "detectors": {
                "d1_rugpull": d1_rugpull,
                "d2_selfwrite": d2_selfwrite,
                "d3_egress": d3_egress,
                "d4_bulk_egress": d4_bulk_egress,
                "d5_unowned_install": d5_unowned_install,
                "d6a_reach": d6a_reach,
                "d7_viral_installer": d7_viral_installer,
            },
            "d2_agent_dir": Map::from_iter(classes),
            "d5_mode": self.d5_mode.name(),
            "d5_registry_check": self.d5_registry_check,
            "d7_allowlist": self.d7_allowlist,
            "judge": {
                "enabled": self.judge.enabled,
                "model": self.judge.model,
                "agent_state_tools": self.judge.agent_state_tools,
            },
            "fail_open_on_guard_error": self.fail_open_on_guard_error,
        })
    }

    /// The shortest time the hook may take: enough for every step that is on, as they
    /// run one after the other. A shorter limit would still answer, but would cut
    /// those steps short and ask about calls they would have cleared.
    fn hook_floor_ms(&self) -> u64 {
        let d5 = self.detectors.d5_unowned_install && self.d5_registry_check;
        let d5_ms = if d5 { D5_ONLINE_MS } else { 0 };
        let judge_ms = if self.judge.enabled {
            self.judge.timeout_ms
        } else {
            0
        };
        HOOK_OFFLINE_MS + d5_ms + judge_ms
    }
}

/// The owner's keys, read one at a time with a default for each.
struct Keys<'a>(&'a Map<String, Value>);

impl Keys<'_> {
    fn flag(&self, key: &str, default: bool) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(default)
    }

    fn number(&self, key: &str, default: f64) -> f64 {
        self.0.get(key).and_then(Value::as_f64).unwrap_or(default)
    }

    fn count(&self, key: &str, default: usize) -> usize {
        // `as` takes a negative or huge number to the nearest end of the range.
        self.0
            .get(key)
            .and_then(Value::as_f64)
            .map_or(default, |n| n as usize)
    }

    fn text(&self, key: &str) -> Option<String> {
        let text = self.0.get(key)?.as_str()?;
        (!text.is_empty()).then(|| text.to_owned())
    }

    fn texts(&self, key: &str) -> Vec<String> {
        let items = self
            .0
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        items.filter_map(Value::as_str).map(str::to_owned).collect()
    }
}

#[cfg(test)]
mod tests;
