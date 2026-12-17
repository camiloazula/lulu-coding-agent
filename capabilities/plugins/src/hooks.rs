//! The hooks a plugin declares under lulu's extension namespace `dev.lulu`:
//! `dev.lulu/hooks.json`, or inline in `plugin.json`.
//!
//! Every refusal here is a rung of the spec's failure ladder
//! (`docs/design/plugins.md`): a hooks declaration that cannot be read is
//! invalid whole, an entry the loader refuses is skipped, and a refused gate
//! entry makes the plugin's gate deny every call in its phase.

use std::collections::BTreeMap;
use std::time::Duration;

use capabilities_core::plugin_wire::HookPoint;
use regex::{Regex, RegexBuilder};
use serde::Deserialize;

mod hooks_error;
pub use hooks_error::{
    EgressStanzaError, HookEntryError, HooksError, MatcherError, OutsideSandboxError,
    SecretsStanzaError,
};
mod parse;
mod stanzas;
pub use parse::{parse_hooks, parse_hooks_text};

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
    pub fn compile(source: &str) -> Result<Self, MatcherError> {
        let trimmed = source.trim();
        let kind = if trimmed.is_empty() || trimmed == "*" {
            MatcherKind::Any
        } else if trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | ',' | '|' | ' '))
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
                .map_err(|error| MatcherError {
                    pattern: source.to_owned(),
                    error,
                })?;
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
    /// not supported, and does not run.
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
pub struct PluginHooks {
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
