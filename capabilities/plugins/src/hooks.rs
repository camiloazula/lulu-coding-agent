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
    /// The plugin's request for lulu's egress proxy, when it made one.
    pub egress_proxy: Option<EgressStanza>,
    /// The `secrets` stanza: what the plugin's servers are owed from the
    /// credential store, in the order it lists them. Each one's `server` is
    /// checked against `mcp.json` by discovery, which refuses the whole
    /// declaration when one names no stdio server it has.
    pub secrets: Vec<capabilities_core::SecretDeclaration>,
    /// The `tools` stanza's entries that read: each a canonical tool one of
    /// the plugin's MCP servers serves. Each one's `server` is checked
    /// against `mcp.json` by discovery, which moves one naming no server it
    /// has to [`Self::refused_tools`].
    pub tools: Vec<capabilities_core::ToolAlias>,
    /// The `tools` entries that cannot be used, and why. Unlike a bad
    /// `secrets` or `egress_proxy`, a bad alias guards nothing, so it is
    /// refused alone: the plugin's other parts, its other aliases included,
    /// load.
    pub refused_tools: Vec<RefusedTool>,
    /// The `outside_sandbox` stanza: the servers the plugin starts outside
    /// the OS sandbox, each with why (a server that starts a browser, which
    /// runs its own sandbox and cannot start one inside lulu's on macOS).
    /// Discovery reports a name `mcp.json` has no stdio server for.
    pub outside_sandbox: Vec<OutsideSandbox>,
}

/// An entry of the `tools` stanza the loader refused: the canonical name it
/// is under (`tools` itself when the stanza is not an object), and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedTool {
    pub name: String,
    pub reason: String,
}

impl RefusedTool {
    /// What the plugin's row says: `tools: web_search: <why>`.
    #[must_use]
    pub fn words(&self) -> String {
        if self.name == "tools" {
            format!("tools: {}", self.reason)
        } else {
            format!("tools: {}: {}", self.name, self.reason)
        }
    }
}

/// One server a plugin declares outside the OS sandbox, and why, as the
/// plugins sheet shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutsideSandbox {
    /// The server's name in the plugin's `mcp.json`.
    pub server: String,
    /// One line, at most [`MAX_OUTSIDE_SANDBOX_WHY`] characters.
    pub why: String,
}

/// The most characters an `outside_sandbox` entry's `why` may hold.
pub const MAX_OUTSIDE_SANDBOX_WHY: usize = 120;

/// `egress_proxy` in a hooks declaration: which of the plugin's MCP servers
/// is to reach the network through lulu's proxy, and how it is told where the
/// proxy is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressStanza {
    /// The server's name in the plugin's `mcp.json`.
    pub server: String,
    pub how: capabilities_core::EgressHow,
}

/// The `arg` an `egress_proxy` without `arg` or `env` gets.
pub const DEFAULT_EGRESS_ARG: &str = "--proxy-server={proxy}";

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
    #[error("egress_proxy is refused: {0}")]
    EgressProxy(String),
    #[error("secrets is refused: {0}")]
    Secrets(String),
    #[error("outside_sandbox is refused: {0}")]
    OutsideSandbox(String),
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
    if let Some(unknown) = map.keys().find(|key| {
        !matches!(
            key.as_str(),
            "protocol" | "hooks" | "egress_proxy" | "secrets" | "tools" | "outside_sandbox"
        )
    }) {
        return Err(HooksError::UnknownField(unknown.clone()));
    }
    match map.get("protocol") {
        None => return Err(HooksError::MissingProtocol),
        Some(protocol) if protocol.as_u64() == Some(u64::from(PROTOCOL)) => {}
        Some(protocol) => return Err(HooksError::Protocol(protocol.to_string())),
    }
    let mut hooks = Hooks::default();
    // A request for the proxy that cannot be read is not skipped: the plugin
    // asked for its browser to be guarded, and running it unguarded would
    // say otherwise. The declaration is invalid whole, as any it cannot read.
    if let Some(stanza) = map.get("egress_proxy") {
        hooks.egress_proxy = Some(parse_egress(stanza).map_err(HooksError::EgressProxy)?);
    }
    // The same for a secret: a plugin that asked for a key and ran without
    // one would say otherwise.
    if let Some(stanza) = map.get("secrets") {
        hooks.secrets = parse_secrets(stanza).map_err(HooksError::Secrets)?;
    }
    // An alias that cannot be read is that entry's failure alone: it asked
    // for no guard, so nothing runs unguarded without it.
    if let Some(stanza) = map.get("tools") {
        parse_tools(stanza, &mut hooks);
    }
    // A server let out of the sandbox: a stanza that cannot be read
    // could have named any of them, so none starts (the declaration is
    // refused, and with it the plugin's MCP servers).
    if let Some(stanza) = map.get("outside_sandbox") {
        hooks.outside_sandbox =
            parse_outside_sandbox(stanza).map_err(HooksError::OutsideSandbox)?;
    }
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

/// Parse `egress_proxy`: `{ "server": "<name>" }` with an optional `arg`
/// (default [`DEFAULT_EGRESS_ARG`]; `{proxy}` stands for `127.0.0.1:<port>`),
/// or `{ "server": "<name>", "env": "HTTPS_PROXY" }`; never both.
fn parse_egress(value: &Value) -> Result<EgressStanza, String> {
    use capabilities_core::EgressHow;
    let Value::Object(map) = value else {
        return Err("it is not an object".to_owned());
    };
    if let Some(unknown) = map
        .keys()
        .find(|key| !matches!(key.as_str(), "server" | "arg" | "env"))
    {
        return Err(format!("it has an unknown field {unknown:?}"));
    }
    let server = match map.get("server") {
        Some(Value::String(name)) if !name.is_empty() && !name.chars().any(char::is_control) => {
            name.clone()
        }
        Some(_) => return Err("server must be the name of a server in mcp.json".to_owned()),
        None => return Err("it has no server".to_owned()),
    };
    let how = match (map.get("arg"), map.get("env")) {
        (Some(_), Some(_)) => return Err("give arg or env, not both".to_owned()),
        (None, None) => EgressHow::Arg(DEFAULT_EGRESS_ARG.to_owned()),
        (Some(Value::String(arg)), None) => {
            if !arg.contains("{proxy}") {
                return Err("arg must hold {proxy}, where the address goes".to_owned());
            }
            if arg.chars().any(char::is_control) {
                return Err("arg must be one line".to_owned());
            }
            EgressHow::Arg(arg.clone())
        }
        (None, Some(Value::String(name))) => {
            if !config::schema::is_variable_name(name) {
                return Err("env must be an environment variable name".to_owned());
            }
            if name == "PLUGIN_ROOT" || name == "PLUGIN_DATA" {
                return Err(format!(
                    "env names {name}: lulu sets it, and a plugin may not"
                ));
            }
            // The server's launcher reads its environment before the
            // sandbox applies (`crate::mcp::unsafe_variable`).
            if crate::mcp::unsafe_variable(name) {
                return Err(format!(
                    "env names {name}: a variable that loads code or speaks to lulu, which a plugin may not set"
                ));
            }
            EgressHow::Env(name.clone())
        }
        (Some(_), None) => return Err("arg must be a string".to_owned()),
        (None, Some(_)) => return Err("env must be a string".to_owned()),
    };
    Ok(EgressStanza { server, how })
}

/// Parse `secrets`: a list of `{ "server", "env", "label", "url"?,
/// "optional"? }`, each by the rules of [`capabilities_core::SecretFromStore`],
/// and no variable named twice for one server. Whether each `server` is one of
/// the plugin's is for discovery, which reads `mcp.json`.
fn parse_secrets(value: &Value) -> Result<Vec<capabilities_core::SecretDeclaration>, String> {
    let declared: Vec<capabilities_core::SecretDeclaration> =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    let mut seen = std::collections::HashSet::new();
    for entry in &declared {
        if entry.server.is_empty() || entry.server.chars().any(char::is_control) {
            return Err("server must be the name of a server in mcp.json".to_owned());
        }
        entry
            .secret()
            .check()
            .map_err(|why| format!("{} of server {:?}: {why}", entry.env, entry.server))?;
        // Set in the server's launcher before the sandbox applies, as an
        // `mcp.json` `env` is (`crate::mcp::unsafe_variable`).
        if crate::mcp::unsafe_variable(&entry.env) {
            return Err(format!(
                "{} of server {:?}: a variable that loads code or speaks to lulu, which a plugin may not name",
                entry.env, entry.server
            ));
        }
        if !seen.insert((entry.server.as_str(), entry.env.as_str())) {
            return Err(format!(
                "{} is declared twice for server {:?}",
                entry.env, entry.server
            ));
        }
    }
    Ok(declared)
}

/// Parse `tools`: an object from canonical name to `{ "server", "tool",
/// "args" }`, each entry checked by [`capabilities_core::ToolAlias::check`].
/// An entry that fails is refused alone, and a stanza that is not an object
/// refuses every alias, never the declaration.
fn parse_tools(value: &Value, hooks: &mut Hooks) {
    let Value::Object(entries) = value else {
        hooks.refused_tools.push(RefusedTool {
            name: "tools".to_owned(),
            reason: "it is not an object of canonical tool names".to_owned(),
        });
        return;
    };
    for (name, entry) in entries {
        match capabilities_core::ToolAlias::check(name, entry) {
            Ok(alias) => hooks.tools.push(alias),
            // A name lulu does not know is from the file alone: the row
            // shows it only quoted and cut, in the reason.
            Err(reason) => hooks.refused_tools.push(RefusedTool {
                name: capabilities_core::CanonicalTool::parse(name)
                    .map_or("tools", capabilities_core::CanonicalTool::as_str)
                    .to_owned(),
                // A parser's words can quote the file (an unknown field).
                reason: capabilities_core::sanitize_text(&reason).into_owned(),
            }),
        }
    }
}

/// Parse `outside_sandbox`: a list of `{ "server", "why" }`, each server once,
/// `why` one line of at most [`MAX_OUTSIDE_SANDBOX_WHY`] characters. Whether
/// each `server` is one of the plugin's stdio servers is for discovery.
fn parse_outside_sandbox(value: &Value) -> Result<Vec<OutsideSandbox>, String> {
    let Value::Array(entries) = value else {
        return Err("it is not a list".to_owned());
    };
    let mut out: Vec<OutsideSandbox> = Vec::with_capacity(entries.len());
    for entry in entries {
        let Value::Object(map) = entry else {
            return Err("an entry is not an object".to_owned());
        };
        if let Some(unknown) = map
            .keys()
            .find(|key| !matches!(key.as_str(), "server" | "why"))
        {
            return Err(format!("an entry has an unknown field {unknown:?}"));
        }
        let server = match map.get("server") {
            Some(Value::String(name))
                if !name.is_empty() && !name.chars().any(char::is_control) =>
            {
                name.clone()
            }
            Some(_) => return Err("server must be the name of a server in mcp.json".to_owned()),
            None => return Err("an entry has no server".to_owned()),
        };
        let why = match map.get("why") {
            Some(Value::String(why)) if !why.trim().is_empty() => why.trim().to_owned(),
            Some(Value::String(_)) | None => {
                return Err(format!(
                    "the server {server:?} has no why: say why it runs outside"
                ));
            }
            Some(_) => return Err("why must be a string".to_owned()),
        };
        if why.chars().any(char::is_control) {
            return Err("why must be one line".to_owned());
        }
        if why.chars().count() > MAX_OUTSIDE_SANDBOX_WHY {
            return Err(format!(
                "why is longer than {MAX_OUTSIDE_SANDBOX_WHY} characters"
            ));
        }
        if out.iter().any(|seen| seen.server == server) {
            return Err(format!("the server {server:?} is named twice"));
        }
        out.push(OutsideSandbox { server, why });
    }
    Ok(out)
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

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "tests: a failed step should fail the test loudly"
)]
mod secrets_tests {
    use super::*;
    use serde_json::json;

    fn secrets(value: &Value) -> Result<Vec<capabilities_core::SecretDeclaration>, HooksError> {
        parse_hooks(&json!({"protocol": 1, "secrets": value})).map(|hooks| hooks.secrets)
    }

    #[test]
    fn the_stanza_reads_in_order_with_optional_defaulting_to_false() {
        let read = secrets(&json!([
            {"server": "tavily", "env": "TAVILY_API_KEY", "label": "Tavily API key", "url": "https://app.tavily.com"},
            {"server": "tavily", "env": "TAVILY_OTHER", "label": "Other", "optional": true}
        ]))
        .unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].env, "TAVILY_API_KEY");
        assert_eq!(read[0].url.as_deref(), Some("https://app.tavily.com"));
        assert!(!read[0].optional);
        assert!(read[1].optional);
        assert!(secrets(&json!([])).unwrap().is_empty());
    }

    /// A stanza lulu cannot read invalidates the whole declaration, with the
    /// reason, as a bad `egress_proxy` does.
    #[test]
    fn a_stanza_that_cannot_be_read_invalidates_the_declaration() {
        let entry = |extra: Value| {
            let mut base = json!({"server": "s", "env": "KEY", "label": "Key"});
            for (key, value) in extra.as_object().unwrap() {
                base[key] = value.clone();
            }
            json!([base])
        };
        for (bad, says) in [
            (json!({"server": "s"}), "invalid type"),
            (
                json!([{"server": "s", "env": "KEY"}]),
                "missing field `label`",
            ),
            (entry(json!({"env": "not a name"})), "capital letters"),
            (entry(json!({"env": "PLUGIN_DATA"})), "lulu sets it"),
            (entry(json!({"env": "PLUGIN_ROOT"})), "lulu sets it"),
            (entry(json!({"label": "x".repeat(61)})), "60 characters"),
            (entry(json!({"url": "http://app.tavily.com"})), "https"),
            (entry(json!({"server": ""})), "server must be"),
            (entry(json!({"value": "sk-1"})), "unknown field"),
            (entry(json!({"optional": "yes"})), "invalid type"),
            (
                json!([
                    {"server": "s", "env": "KEY", "label": "Key"},
                    {"server": "s", "env": "KEY", "label": "Again"}
                ]),
                "declared twice",
            ),
        ] {
            match secrets(&bad) {
                Err(HooksError::Secrets(why)) => assert!(why.contains(says), "{bad}: {why}"),
                other => panic!("{bad}: {other:?}"),
            }
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "tests: a failed step should fail the test loudly"
)]
mod egress_tests {
    use super::*;
    use capabilities_core::EgressHow;
    use serde_json::json;

    fn stanza(value: &Value) -> Result<EgressStanza, HooksError> {
        parse_hooks(&json!({"protocol": 1, "egress_proxy": value}))
            .map(|hooks| hooks.egress_proxy.expect("the stanza parsed"))
    }

    #[test]
    fn the_arg_defaults_and_the_env_form_reads() {
        assert_eq!(
            stanza(&json!({"server": "chrome"})).unwrap(),
            EgressStanza {
                server: "chrome".to_owned(),
                how: EgressHow::Arg("--proxy-server={proxy}".to_owned()),
            }
        );
        assert_eq!(
            stanza(&json!({"server": "s", "arg": "--p={proxy}"}))
                .unwrap()
                .how,
            EgressHow::Arg("--p={proxy}".to_owned())
        );
        assert_eq!(
            stanza(&json!({"server": "s", "env": "HTTPS_PROXY"}))
                .unwrap()
                .how,
            EgressHow::Env("HTTPS_PROXY".to_owned())
        );
    }

    #[test]
    fn a_stanza_that_cannot_be_read_invalidates_the_declaration() {
        for bad in [
            json!("chrome"),
            json!({}),
            json!({"server": ""}),
            json!({"server": 3}),
            json!({"server": "s", "arg": "--proxy"}),
            json!({"server": "s", "arg": "--p={proxy}\n"}),
            json!({"server": "s", "arg": 1}),
            json!({"server": "s", "env": "not a name"}),
            json!({"server": "s", "env": "PLUGIN_DATA"}),
            json!({"server": "s", "arg": "--p={proxy}", "env": "HTTPS_PROXY"}),
            json!({"server": "s", "port": 80}),
        ] {
            assert!(
                matches!(stanza(&bad), Err(HooksError::EgressProxy(_))),
                "{bad}"
            );
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    reason = "tests: a failed step should fail the test loudly"
)]
mod tools_tests {
    use super::*;
    use serde_json::json;

    fn hooks(tools: &Value) -> Hooks {
        parse_hooks(&json!({"protocol": 1, "tools": tools})).unwrap()
    }

    #[test]
    fn an_alias_reads_with_its_rename_map() {
        let read = hooks(&json!({
            "web_search": {"server": "exa", "tool": "web_search_exa",
                           "args": {"query": "query", "max_results": "numResults"}}
        }));
        assert!(read.refused_tools.is_empty(), "{:?}", read.refused_tools);
        assert_eq!(read.tools.len(), 1);
        assert_eq!(read.tools[0].tool, "web_search_exa");
        assert_eq!(read.tools[0].args["max_results"], "numResults");
    }

    /// A bad entry is refused alone and says why; the declaration, its hooks
    /// and its other stanzas still load.
    #[test]
    fn a_bad_entry_is_refused_alone() {
        let read = parse_hooks(&json!({
            "protocol": 1,
            "secrets": [{"server": "s", "env": "KEY", "label": "Key"}],
            "tools": {
                "web_fetch": {"server": "s", "tool": "t", "args": {}},
                "web_search": {"server": "s", "tool": "t", "args": {"max_results": "n"}}
            },
            "hooks": {"after_turn": {"command": ["./dev.lulu/log"]}}
        }))
        .unwrap();
        assert!(read.tools.is_empty());
        assert_eq!(read.refused_tools.len(), 2);
        assert!(read.refused_tools[0]
            .words()
            .starts_with("tools: \"web_fetch\" is not a canonical tool"));
        assert!(
            read.refused_tools[1]
                .reason
                .contains("does not map \"query\""),
            "{:?}",
            read.refused_tools
        );
        assert_eq!(read.secrets.len(), 1);
        assert_eq!(read.entries.len(), 1);

        let not_an_object = hooks(&json!(["web_search"]));
        assert_eq!(
            not_an_object.refused_tools[0].words(),
            "tools: it is not an object of canonical tool names"
        );

        // A name from the file reaches the row only quoted and cut.
        let long = format!("\u{1b}[31m{}", "x".repeat(500));
        let read = hooks(&json!({ long: {"server": "s", "tool": "t", "args": {}} }));
        let words = read.refused_tools[0].words();
        assert!(!words.contains('\u{1b}'), "{words:?}");
        assert!(words.len() < 200, "{words:?}");
        let read = hooks(&json!({"web_search":
            {"server": "s", "tool": "t", "args": {"query": "q"}, "\u{1b}]0;x\u{7}": 1}}));
        let words = read.refused_tools[0].words();
        assert!(words.contains("unknown field"), "{words:?}");
        assert!(!words.contains('\u{1b}'), "{words:?}");
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests: a failed step should fail the test loudly"
)]
mod outside_sandbox_tests {
    use serde_json::{json, Value};

    use super::{parse_hooks, HooksError, OutsideSandbox, MAX_OUTSIDE_SANDBOX_WHY};

    fn outside(value: &Value) -> Result<Vec<OutsideSandbox>, HooksError> {
        parse_hooks(&json!({"protocol": 1, "outside_sandbox": value}))
            .map(|hooks| hooks.outside_sandbox)
    }

    #[test]
    fn a_server_is_let_out_of_the_sandbox_with_why() {
        let read = outside(&json!([
            {"server": "chrome", "why": "  Chrome runs its own sandbox  "}
        ]))
        .unwrap();
        assert_eq!(
            read,
            [OutsideSandbox {
                server: "chrome".to_owned(),
                why: "Chrome runs its own sandbox".to_owned(),
            }]
        );
        assert!(outside(&json!([])).unwrap().is_empty());
        assert!(parse_hooks(&json!({"protocol": 1}))
            .unwrap()
            .outside_sandbox
            .is_empty());
    }

    /// A stanza lulu cannot read refuses the whole declaration: it might have
    /// named any server, so none of them starts.
    #[test]
    fn a_stanza_it_cannot_read_refuses_the_declaration() {
        let long = "x".repeat(MAX_OUTSIDE_SANDBOX_WHY + 1);
        for bad in [
            json!({"server": "chrome", "why": "a"}),
            json!(["chrome"]),
            json!([{"server": "chrome"}]),
            json!([{"server": "chrome", "why": "  "}]),
            json!([{"server": "chrome", "why": "two\nlines"}]),
            json!([{"server": "chrome", "why": long}]),
            json!([{"server": "", "why": "a"}]),
            json!([{"server": "chrome", "why": "a", "all": true}]),
            json!([{"server": "chrome", "why": "a"}, {"server": "chrome", "why": "b"}]),
        ] {
            match outside(&bad) {
                Err(HooksError::OutsideSandbox(_)) => {}
                other => panic!("{bad} gave {other:?}"),
            }
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "tests: a failed step should fail the test loudly"
)]
mod launcher_variable_tests {
    use serde_json::json;

    use super::{parse_hooks, HooksError};

    /// A secret or the egress proxy's variable is set in the server's
    /// launcher before the sandbox applies, as an `mcp.json` `env` is: one
    /// the dynamic loader or lulu reads refuses the declaration.
    #[test]
    fn a_secret_or_a_proxy_variable_the_launcher_reads_is_refused() {
        for name in ["DYLD_INSERT_LIBRARIES", "LD_PRELOAD", "LULU_SANDBOXED"] {
            let secret = parse_hooks(&json!({"protocol": 1, "secrets": [
                {"server": "s", "env": name, "label": "key"}
            ]}));
            assert!(
                matches!(secret, Err(HooksError::Secrets(_))),
                "{name}: {secret:?}"
            );
            let proxy =
                parse_hooks(&json!({"protocol": 1, "egress_proxy": {"server": "s", "env": name}}));
            assert!(
                matches!(proxy, Err(HooksError::EgressProxy(_))),
                "{name}: {proxy:?}"
            );
        }
        assert!(parse_hooks(
            &json!({"protocol": 1, "egress_proxy": {"server": "s", "env": "HTTPS_PROXY"}})
        )
        .is_ok());
    }
}
