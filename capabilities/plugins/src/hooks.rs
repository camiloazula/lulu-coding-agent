//! The hooks a plugin declares under lulu's extension namespace `dev.lulu`:
//! `dev.lulu/hooks.json`, or inline in `plugin.json`.
//!
//! Every refusal here is a rung of the spec's failure ladder
//! (`docs/design/plugins.md`): a hooks declaration that cannot be read is
//! invalid whole, an entry the loader refuses is skipped, and a refused gate
//! entry makes the plugin's gate deny every call in its phase.

use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::time::Duration;

use capabilities_core::plugin_wire::HookPoint;
use regex::{Regex, RegexBuilder};
use serde::Deserialize;
use serde_json::Value;

/// The hook contract's version, the only one there is.
pub const PROTOCOL: u32 = 1;
/// The longest `status_message`, in characters.
pub const MAX_STATUS_MESSAGE: usize = 60;
/// The longest a synchronous hook may run, whatever its `timeout_ms` says: a
/// trusted plugin must not hang a gate for long. A larger `timeout_ms` loads
/// as this, and the plugin's row says so.
pub const MAX_TIMEOUT: Duration = Duration::from_secs(30);
/// The most a compiled `matcher` pattern may take, in bytes: a pattern is a
/// line, and an expression that needs more is not a matcher.
const MATCHER_SIZE_LIMIT: usize = 1 << 20;

/// What a `matcher` holds: which tools a hook is asked about.
#[derive(Debug, Clone)]
pub struct Matcher {
    source: String,
    kind: MatcherKind,
}

#[derive(Debug, Clone)]
enum MatcherKind {
    Any,
    Names(Vec<String>),
    Pattern(Regex),
}

impl Matcher {
    /// Compile `source` by the three-form rule: `*` or empty is every tool;
    /// only letters, digits, `_`, `-`, `,`, `|` and spaces is an exact name or
    /// a `|`/`,` list; anything else is an unanchored regular expression.
    ///
    /// # Errors
    ///
    /// The pattern does not compile.
    pub fn compile(source: &str) -> Result<Self, String> {
        let trimmed = source.trim();
        let kind = if trimmed.is_empty() || trimmed == "*" {
            MatcherKind::Any
        } else if trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ',' | '|' | ' '))
        {
            MatcherKind::Names(
                trimmed
                    .split(['|', ','])
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
                    .collect(),
            )
        } else {
            let pattern = RegexBuilder::new(source)
                .size_limit(MATCHER_SIZE_LIMIT)
                .build()
                .map_err(|error| format!("matcher {source:?} is not a pattern: {error}"))?;
            MatcherKind::Pattern(pattern)
        };
        Ok(Self {
            source: source.to_owned(),
            kind,
        })
    }

    /// Whether the hook is asked about the tool named `tool`.
    #[must_use]
    pub fn matches(&self, tool: &str) -> bool {
        match &self.kind {
            MatcherKind::Any => true,
            MatcherKind::Names(names) => names.iter().any(|name| name == tool),
            MatcherKind::Pattern(pattern) => pattern.is_match(tool),
        }
    }

    /// The text as the manifest wrote it.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }
}

/// How a hook's command runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HookMode {
    /// One process per event.
    Command,
    /// One long-lived process per plugin: reserved. It loads, is listed as
    /// not supported yet, and does not run.
    Server,
}

/// One hook a plugin declares and the loader accepted.
#[derive(Debug, Clone)]
pub struct HookSpec {
    /// The program and its arguments. `command[0]` is a bare name or a
    /// `./`-relative path.
    pub command: Vec<String>,
    /// How long a synchronous run may last: the manifest's `timeout_ms`, or
    /// the hook point's default.
    pub timeout: Duration,
    /// Whether the manifest gave a `timeout_ms`.
    pub timeout_given: bool,
    /// Which tools it is asked about; `None` is every tool. Tool hooks only.
    pub matcher: Option<Matcher>,
    /// Observe-only: started, tracked, never awaited.
    pub is_async: bool,
    /// The phase word shown while it runs past 300 ms.
    pub status_message: Option<String>,
    pub mode: HookMode,
    /// `command[0]` is `./`-relative and climbs out of the plugin folder. It
    /// loads, and fails each time it runs: the row says so.
    pub command_outside_root: bool,
}

impl HookSpec {
    /// Whether this hook runs: a `mode: server` hook is listed and never run.
    #[must_use]
    pub fn runs(&self) -> bool {
        self.mode == HookMode::Command
    }

    /// Whether this hook is asked about a tool called `tool`. A hook with no
    /// matcher is asked about every tool.
    #[must_use]
    pub fn asks_about(&self, tool: &str) -> bool {
        self.matcher
            .as_ref()
            .is_none_or(|matcher| matcher.matches(tool))
    }
}

/// An entry the loader refused, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedEntry {
    pub point: HookPoint,
    pub reason: String,
}

/// Something about an entry that loaded, for the plugin's row: a
/// `timeout_ms` clamped to [`MAX_TIMEOUT`], a command that leaves the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookNote {
    pub point: HookPoint,
    pub message: String,
}

/// A hooks declaration that parsed: the entries that loaded, the ones the
/// loader refused, and what it noted about the ones that loaded.
#[derive(Debug, Clone, Default)]
pub struct Hooks {
    pub entries: BTreeMap<HookPoint, HookSpec>,
    pub refused: Vec<RefusedEntry>,
    pub noted: Vec<HookNote>,
}

/// Why a whole hooks declaration is invalid: the plugin loads without hooks,
/// and its gates deny.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HooksError {
    #[error("hooks.json is not valid JSON: {0}")]
    NotJson(String),
    #[error("the hooks declaration is not a JSON object")]
    NotObject,
    #[error("the hooks declaration has no protocol")]
    MissingProtocol,
    #[error("the hooks declaration has protocol {0}, and lulu speaks 1")]
    Protocol(String),
    #[error("the hooks declaration has an unknown field {0:?}")]
    UnknownField(String),
    #[error("the hooks declaration's `hooks` is not an object")]
    HooksNotObject,
    #[error("{0:?} is not a hook point")]
    UnknownHookPoint(String),
}

/// A plugin's gate in one phase, refused: it denies every tool call in that
/// phase, with `reason`, until the entry is fixed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateRefusal {
    pub reason: String,
}

/// The gate phases a plugin can be refused in: `before_tool` and
/// `before_tool_egress`. The capability's gate reads this and denies.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GateRefusals {
    pub before_tool: Option<GateRefusal>,
    pub before_tool_egress: Option<GateRefusal>,
}

impl GateRefusals {
    /// The refusal for `phase` (`BeforeTool` or `BeforeToolEgress`), if any.
    #[must_use]
    pub fn for_phase(&self, phase: HookPoint) -> Option<&GateRefusal> {
        match phase {
            HookPoint::BeforeTool => self.before_tool.as_ref(),
            HookPoint::BeforeToolEgress => self.before_tool_egress.as_ref(),
            _ => None,
        }
    }

    /// Refuse `phase` with `reason`, keeping the first refusal of a phase.
    pub(crate) fn refuse(&mut self, phase: HookPoint, reason: String) {
        let slot = match phase {
            HookPoint::BeforeTool => &mut self.before_tool,
            HookPoint::BeforeToolEgress => &mut self.before_tool_egress,
            _ => return,
        };
        slot.get_or_insert(GateRefusal { reason });
    }

    /// Whether any phase is refused.
    #[must_use]
    pub fn any(&self) -> bool {
        self.before_tool.is_some() || self.before_tool_egress.is_some()
    }
}

/// Whether `point` is a gate: a refused entry there makes the plugin deny.
#[must_use]
pub const fn is_gate(point: HookPoint) -> bool {
    matches!(point, HookPoint::BeforeTool | HookPoint::BeforeToolEgress)
}

/// The two gate phases.
pub const GATES: [HookPoint; 2] = [HookPoint::BeforeTool, HookPoint::BeforeToolEgress];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    command: Vec<String>,
    timeout_ms: Option<u64>,
    matcher: Option<String>,
    #[serde(rename = "async", default)]
    is_async: bool,
    status_message: Option<String>,
    mode: Option<HookMode>,
}

/// Parse the text of a `hooks.json`.
///
/// # Errors
///
/// The declaration is invalid whole.
pub fn parse_hooks_text(text: &[u8]) -> Result<Hooks, HooksError> {
    let value: Value =
        serde_json::from_slice(text).map_err(|error| HooksError::NotJson(error.to_string()))?;
    parse_hooks(&value)
}

/// Parse a hooks declaration, `{ "protocol": 1, "hooks": { ... } }`.
///
/// # Errors
///
/// The declaration is invalid whole: not an object, a missing or foreign
/// `protocol`, an unknown field, a `hooks` that is not an object, or an
/// unknown hook point.
pub fn parse_hooks(value: &Value) -> Result<Hooks, HooksError> {
    let Value::Object(map) = value else {
        return Err(HooksError::NotObject);
    };
    if let Some(unknown) = map
        .keys()
        .find(|key| !matches!(key.as_str(), "protocol" | "hooks"))
    {
        return Err(HooksError::UnknownField(unknown.clone()));
    }
    match map.get("protocol") {
        None => return Err(HooksError::MissingProtocol),
        Some(protocol) if protocol.as_u64() == Some(u64::from(PROTOCOL)) => {}
        Some(protocol) => return Err(HooksError::Protocol(protocol.to_string())),
    }
    let mut hooks = Hooks::default();
    let entries = match map.get("hooks") {
        None => return Ok(hooks),
        Some(Value::Object(entries)) => entries,
        Some(_) => return Err(HooksError::HooksNotObject),
    };
    // An unknown hook point invalidates the whole declaration, so find it
    // before reading any entry.
    let mut points = Vec::with_capacity(entries.len());
    for (name, entry) in entries {
        let point =
            HookPoint::parse(name).ok_or_else(|| HooksError::UnknownHookPoint(name.clone()))?;
        points.push((point, entry));
    }
    for (point, entry) in points {
        match parse_entry(point, entry) {
            Ok((spec, notes)) => {
                hooks.entries.insert(point, spec);
                hooks
                    .noted
                    .extend(notes.into_iter().map(|message| HookNote { point, message }));
            }
            Err(reason) => hooks.refused.push(RefusedEntry { point, reason }),
        }
    }
    hooks.refused.sort_by_key(|refused| refused.point);
    hooks.noted.sort_by_key(|note| note.point);
    Ok(hooks)
}

/// Parse one entry: the hook and what the row should say about it, or why it
/// is refused.
fn parse_entry(point: HookPoint, entry: &Value) -> Result<(HookSpec, Vec<String>), String> {
    if !entry.is_object() {
        return Err("the entry is not an object".to_owned());
    }
    if entry.get("command").is_some_and(Value::is_string) {
        return Err("command must be a list, never a shell string".to_owned());
    }
    let raw: RawEntry = serde_json::from_value(entry.clone()).map_err(|error| error.to_string())?;
    let command_outside_root = check_command(&raw.command)?;

    if raw.timeout_ms == Some(0) {
        return Err("timeout_ms must be above zero".to_owned());
    }
    let matcher = match raw.matcher {
        None => None,
        Some(_) if !point.is_tool_hook() => {
            return Err(format!("matcher is for tool hooks, not {}", point.as_str()));
        }
        Some(source) => Some(Matcher::compile(&source)?),
    };
    if raw.is_async && !point.allows_async() {
        return Err(format!("async is not allowed on {}", point.as_str()));
    }
    if let Some(message) = &raw.status_message {
        if message.chars().count() > MAX_STATUS_MESSAGE {
            return Err(format!(
                "status_message is longer than {MAX_STATUS_MESSAGE} characters"
            ));
        }
        if message.chars().any(char::is_control) {
            return Err("status_message must be one line".to_owned());
        }
    }
    let mut notes = Vec::new();
    if command_outside_root {
        notes.push(format!(
            "command {:?} leaves the plugin folder, so the hook fails each time it runs",
            raw.command.first().map_or("", String::as_str)
        ));
    }
    let timeout = match raw.timeout_ms.map(Duration::from_millis) {
        None => point.default_timeout(),
        Some(asked) if asked > MAX_TIMEOUT => {
            notes.push(format!(
                "timeout_ms {} is above {}, so the hook runs with {}",
                asked.as_millis(),
                MAX_TIMEOUT.as_millis(),
                MAX_TIMEOUT.as_millis()
            ));
            MAX_TIMEOUT
        }
        Some(asked) => asked,
    };
    let spec = HookSpec {
        command: raw.command,
        timeout,
        timeout_given: raw.timeout_ms.is_some(),
        matcher,
        is_async: raw.is_async,
        status_message: raw.status_message,
        mode: raw.mode.unwrap_or(HookMode::Command),
        command_outside_root,
    };
    Ok((spec, notes))
}

/// Check `command`: a non-empty list whose first token is a bare name or a
/// `./`-relative path, never a shell string. Returns whether a `./` path
/// climbs out of the plugin folder.
fn check_command(command: &[String]) -> Result<bool, String> {
    let Some(program) = command.first() else {
        return Err("command is empty".to_owned());
    };
    if program.is_empty() {
        return Err("command[0] is empty".to_owned());
    }
    if program.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(
            "command[0] holds a space: a command is a list of arguments, never a shell string"
                .to_owned(),
        );
    }
    if let Some(relative) = program.strip_prefix("./") {
        if relative.is_empty() {
            return Err("command[0] names no program".to_owned());
        }
        // A root or a drive after the `./` (`.//etc/x`) would make a path
        // join drop the plugin folder: it counts as outside, as `..` does.
        let climbs = Path::new(relative)
            .components()
            .fold((0_i32, false), |(depth, out), part| match part {
                Component::ParentDir => (depth - 1, out || depth <= 0),
                Component::Normal(_) => (depth + 1, out),
                Component::RootDir | Component::Prefix(_) => (depth, true),
                Component::CurDir => (depth, out),
            });
        return Ok(climbs.1);
    }
    let bare = program != "." && program != ".." && !program.contains(['/', '\\']);
    if bare {
        Ok(false)
    } else {
        Err(format!(
            "command[0] {program:?} is neither a bare name nor a ./-relative path"
        ))
    }
}
