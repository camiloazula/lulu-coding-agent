//! The canonical tools: a name lulu gives one contract, whoever serves it.
//!
//! The model sees `web_search(query, max_results)` with one description, one
//! schema and one set of flags whichever plugin's MCP server serves
//! it (`docs/design/plugins.md`, "Canonical
//! tools"). The contract is written here once, and the MCP capability publishes a
//! plugin's alias from it, so two plugins' aliases cannot drift.
//!
//! The names are a closed list ([`CanonicalTool`]): a plugin cannot make up
//! a canonical name, only alias one of these. A plugin declares the alias in
//! the `tools` stanza of its `dev.lulu/hooks.json` ([`ToolAliasDeclaration`]),
//! the loader checks it into a [`ToolAlias`], and one plugin at a time owns
//! each name ([`ToolClaims`]).

use std::collections::{BTreeMap, BTreeSet};
use std::marker::PhantomData;
use std::path::PathBuf;

use model::{Tool, ToolDef};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tool_macro::ToolArgs;

use crate::error::{ReadCallError, ResultsLimitError, ToolAliasError};
use crate::ToolIdentity;

// The derives of `tool-macro` name the tool types by `capabilities_core::`, as
// every other crate writes it: the canonical tools' argument type derives
// `ToolArgs` here, so that name is the crate that declares them.
use tool_types as capabilities_core;

/// The arguments of `web_search`: the contract every plugin's alias
/// serves. Field names and `#[field]`
/// descriptions are the schema the model sees.
#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub struct WebSearchArgs {
    #[field(description = "Search query.")]
    pub query: String,
    #[field(description = "How many results to return.")]
    pub max_results: Option<u64>,
}

/// The tool argument a result range is published on.
pub const MAX_RESULTS_ARG: &str = "max_results";

/// The counts a search accepts, as its schema says them: `1..=max`, and the
/// count a search with none uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultRange {
    pub max: u64,
    pub default: u64,
}

/// The result range of `web_search`: 1 to 20, 10 by default. Twenty is the
/// most each vendor server a plugin wraps takes (Brave's `count` is 1–20,
/// Tavily's `max_results` stops at 20), so the alias never promises a count
/// its vendor refuses.
pub const WEB_SEARCH_RESULTS: ResultRange = ResultRange {
    max: 20,
    default: 10,
};

/// The contract of `web_search`.
pub const WEB_SEARCH: ToolContract<WebSearchArgs> = ToolContract {
    tool: CanonicalTool::WebSearch,
    description: "Search the web for information. Use it for what the workspace cannot tell you.",
    read_only: true,
    external_content: true,
    deferred: true,
    result_range: Some(WEB_SEARCH_RESULTS),
    args: PhantomData,
};

/// Accept a requested result count only inside `1..=max`. A count outside it
/// is the model's mistake and is reported, not corrected: a clamp would hide
/// the limit and the model would ask for it again.
///
/// # Errors
/// The message names the accepted range and the value received.
pub fn check_results(requested: u64, max: u64) -> Result<u64, ResultsLimitError> {
    if (1..=max).contains(&requested) {
        Ok(requested)
    } else {
        Err(ResultsLimitError { requested, max })
    }
}

/// Publish a `max_results` range in a tool's input schema, so the model reads
/// the range and the default instead of finding them by error. `default` is
/// left out when `None`. A tool whose schema has no `max_results` property is
/// left untouched. This is the result-range note of the contract.
pub fn advertise_result_range(def: &mut ToolDef, max: u64, default: Option<u64>) {
    let Some(property) = def
        .parameters
        .pointer_mut(&format!("/properties/{MAX_RESULTS_ARG}"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    property.insert("minimum".into(), 1.into());
    property.insert("maximum".into(), max.into());
    match default {
        Some(default) => property.insert("default".into(), default.into()),
        None => property.remove("default"),
    };
}

/// The names lulu gives one contract whoever serves them. A closed list: a
/// plugin aliases one of these and never invents another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CanonicalTool {
    /// `web_search(query, max_results)`.
    WebSearch,
}

impl CanonicalTool {
    pub const ALL: &'static [Self] = &[Self::WebSearch];

    /// The tool's name, as the model calls it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.identity().as_str()
    }

    /// The canonical name `name` is, if it is one.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|tool| tool.as_str() == name)
    }

    /// The tool identity the name has everywhere else (the run loop's
    /// filters, the permission gate, how a call reads to a person).
    #[must_use]
    pub const fn identity(self) -> ToolIdentity {
        match self {
            Self::WebSearch => ToolIdentity::WebSearch,
        }
    }

    /// Whether `cfg` switches the name off (`tools: { web_search: { enabled:
    /// false } }`): then
    /// nobody serves it, not even a plugin's alias, and
    /// the server tool an alias names is withheld too.
    #[must_use]
    pub fn switched_off(self, cfg: &config::Config) -> bool {
        cfg.tool_switched_off(self.as_str())
    }

    /// The names `cfg` switches off ([`Self::switched_off`]).
    #[must_use]
    pub fn switched_off_in(cfg: &config::Config) -> BTreeSet<Self> {
        Self::ALL
            .iter()
            .copied()
            .filter(|tool| tool.switched_off(cfg))
            .collect()
    }

    /// The definition the model is sent: the contract's name, description,
    /// schema with its result range, deferral and display.
    #[must_use]
    pub fn tool_def(self) -> ToolDef {
        match self {
            Self::WebSearch => WEB_SEARCH.tool_def(),
        }
    }

    /// Whether the contract's tool only reads.
    #[must_use]
    pub const fn read_only(self) -> bool {
        match self {
            Self::WebSearch => WEB_SEARCH.read_only,
        }
    }

    /// The contract's flags on `tool`: read-only, external content.
    #[must_use]
    pub fn conform<D>(self, tool: Tool<D>) -> Tool<D> {
        match self {
            Self::WebSearch => WEB_SEARCH.conform(tool),
        }
    }

    /// The contract's arguments by name, each with whether it is required.
    #[must_use]
    pub fn arguments(self) -> Vec<(String, bool)> {
        match self {
            Self::WebSearch => WEB_SEARCH.arguments(),
        }
    }

    /// The arguments of a call as the contract reads them: loose literals a
    /// weak model writes coerced to the declared types, then checked against
    /// the contract (a required argument, a type, the result range). What
    /// comes back holds exactly the arguments the call sent that the contract
    /// has, none added and none defaulted.
    ///
    /// # Errors
    /// What is wrong with the call, in words for the model.
    pub fn read_call(self, args: Value) -> Result<Map<String, Value>, ReadCallError> {
        match self {
            Self::WebSearch => WEB_SEARCH.read_call(args),
        }
    }
}

/// What a canonical tool is: its name, the text and flags the model reads,
/// its argument type `A` (the schema), and the result range it publishes.
#[derive(Debug)]
pub struct ToolContract<A> {
    pub tool: CanonicalTool,
    pub description: &'static str,
    /// Runs without an approval prompt: it only reads.
    pub read_only: bool,
    /// Its results are text written outside the session, marked as evidence.
    pub external_content: bool,
    /// Withheld from the tool list until `search_tools` loads it.
    pub deferred: bool,
    /// The `max_results` range its schema publishes, when it has one.
    pub result_range: Option<ResultRange>,
    args: PhantomData<fn() -> A>,
}

impl<A: crate::ToolArgs> ToolContract<A> {
    /// The definition the model is sent.
    #[must_use]
    pub fn tool_def(&self) -> ToolDef {
        let schema = serde_json::to_value(schemars::schema_for!(A))
            .unwrap_or_else(|_| serde_json::json!({ "type": "object" }));
        let mut def = ToolDef::new(
            self.tool.as_str(),
            self.description,
            model::slim_schema(schema),
        )
        .with_display(self.tool.identity().display());
        if self.deferred {
            def = def.deferred();
        }
        if let Some(range) = self.result_range {
            advertise_result_range(&mut def, range.max, Some(range.default));
        }
        def
    }

    /// `tool` with the contract's flags.
    #[must_use]
    pub fn conform<D>(&self, tool: Tool<D>) -> Tool<D> {
        let tool = if self.read_only {
            tool.read_only()
        } else {
            tool
        };
        if self.external_content {
            tool.external_content()
        } else {
            tool
        }
    }

    /// The schema's properties, each with whether it is required.
    #[must_use]
    pub fn arguments(&self) -> Vec<(String, bool)> {
        let def = self.tool_def();
        let required: Vec<&str> = def
            .parameters
            .get("required")
            .and_then(Value::as_array)
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        def.parameters
            .get("properties")
            .and_then(Value::as_object)
            .map(|properties| {
                properties
                    .keys()
                    .map(|name| (name.clone(), required.contains(&name.as_str())))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// See [`CanonicalTool::read_call`].
    ///
    /// # Errors
    /// What is wrong with the call, in words for the model.
    pub fn read_call(&self, args: Value) -> Result<Map<String, Value>, ReadCallError> {
        let def = self.tool_def();
        let args = match args {
            Value::Null => Value::Object(Map::new()),
            other => other,
        };
        let args = model::coerce_loose_args(args, &def.parameters);
        serde_json::from_value::<A>(args.clone())
            .map_err(|error| ReadCallError::Arguments { error })?;
        let Value::Object(sent) = args else {
            return Err(ReadCallError::NotAnObject);
        };
        if let (Some(range), Some(count)) = (self.result_range, sent.get(MAX_RESULTS_ARG)) {
            if let Some(count) = count.as_u64() {
                check_results(count, range.max).map_err(ReadCallError::Results)?;
            }
        }
        let known: Vec<String> = self.arguments().into_iter().map(|(name, _)| name).collect();
        Ok(sent
            .into_iter()
            .filter(|(name, value)| known.contains(name) && !value.is_null())
            .collect())
    }
}

// ---------------------------------------------------------------------------
// A plugin's alias
// ---------------------------------------------------------------------------

/// The longest name a `tools` entry may hold, in characters.
pub const MAX_ALIAS_NAME: usize = 64;

/// One entry of the `tools` stanza of a plugin's `dev.lulu/hooks.json`: which
/// tool of which of the plugin's MCP servers serves the canonical name the
/// entry is under, and how the canonical arguments are named there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolAliasDeclaration {
    /// The name of a server in the plugin's `mcp.json`.
    pub server: String,
    /// The name of the tool that server lists, such as `search`.
    pub tool: String,
    /// The canonical arguments, each mapped to the name the server's tool
    /// gives it: `{ "query": "query", "max_results": "numResults" }`. Every
    /// required canonical argument is mapped; one left out of the map is not
    /// sent to the server.
    pub args: BTreeMap<String, String>,
}

/// An alias the loader accepted: `tool` of the plugin's server `server`
/// serves the canonical `canonical`, its arguments renamed by `args`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolAlias {
    pub canonical: CanonicalTool,
    /// The server's name in the plugin's `mcp.json`.
    pub server: String,
    /// The tool's name on that server.
    pub tool: String,
    /// Canonical argument name to the server's argument name.
    pub args: BTreeMap<String, String>,
}

/// Whether `name` is a plain name: 1 to [`MAX_ALIAS_NAME`] characters of
/// ASCII letters, digits, `_`, `-` and `.`, so it can only ever name a thing,
/// never a path, a pattern or a template.
#[must_use]
pub fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_ALIAS_NAME
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
}

impl ToolAlias {
    /// Check the entry `name` of a `tools` stanza.
    ///
    /// # Errors
    /// Why the entry cannot be used, in words for the plugin's row: a name
    /// lulu does not know, a value that is not a plain name, an argument the
    /// contract does not have, a required one left unmapped, or two mapped to
    /// one server argument.
    pub fn check(name: &str, entry: &Value) -> Result<Self, ToolAliasError> {
        let Some(canonical) = CanonicalTool::parse(name) else {
            let known: Vec<&str> = CanonicalTool::ALL
                .iter()
                .map(|tool| tool.as_str())
                .collect();
            // The name is from a file: quoted, and cut to a name's length.
            let shown: String = name.chars().take(MAX_ALIAS_NAME).collect();
            return Err(ToolAliasError::UnknownTool {
                shown,
                known: known.join(", "),
            });
        };
        let declared: ToolAliasDeclaration =
            serde_json::from_value(entry.clone()).map_err(ToolAliasError::Declaration)?;
        for (what, value) in [("server", &declared.server), ("tool", &declared.tool)] {
            if !is_plain_name(value) {
                return Err(ToolAliasError::NotPlainName {
                    what,
                    value: value.clone(),
                });
            }
        }
        let arguments = canonical.arguments();
        let mut seen = BTreeSet::new();
        for (from, to) in &declared.args {
            if !arguments.iter().any(|(known, _)| known == from) {
                return Err(ToolAliasError::UnknownArgument {
                    from: from.clone(),
                    tool: canonical.as_str(),
                });
            }
            if !is_plain_name(to) {
                return Err(ToolAliasError::ArgumentNotPlain {
                    from: from.clone(),
                    to: to.clone(),
                });
            }
            if !seen.insert(to.as_str()) {
                return Err(ToolAliasError::SharedArgument { to: to.clone() });
            }
        }
        if let Some((missing, _)) = arguments
            .iter()
            .find(|(name, required)| *required && !declared.args.contains_key(name))
        {
            return Err(ToolAliasError::Unmapped {
                missing: missing.clone(),
                tool: canonical.as_str(),
            });
        }
        Ok(Self {
            canonical,
            server: declared.server,
            tool: declared.tool,
            args: declared.args,
        })
    }

    /// The arguments the server's tool is called with: each canonical one
    /// the call sent, renamed by the map. One the map does not name is left
    /// out (the server would not know it); none is added.
    #[must_use]
    pub fn rename(&self, sent: Map<String, Value>) -> Map<String, Value> {
        sent.into_iter()
            .filter_map(|(name, value)| self.args.get(&name).map(|to| (to.clone(), value)))
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Who owns a name
// ---------------------------------------------------------------------------

/// Where a plugin that declares an alias stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimState {
    /// On, trusted, its entry valid, and first in plugin order: its alias
    /// serves the name.
    Owns,
    /// On and valid, but the named plugin is before it and owns the name.
    Shadowed { by: String },
    /// Switched off.
    Off,
    /// A project plugin not trusted yet: nothing of it runs.
    Untrusted,
    /// Its entry cannot be used; the reason is on its row.
    Refused(String),
    /// On and valid, but the config switches the name off
    /// ([`CanonicalTool::switched_off`]): nobody serves it.
    SwitchedOff,
}

/// One plugin's claim on a canonical name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolClaim {
    pub tool: CanonicalTool,
    /// The plugin's name.
    pub plugin: String,
    /// What the plugin's manifest says it is.
    pub description: String,
    pub state: ClaimState,
    /// The keys the alias server is owed from the credential store, when it
    /// declares any: what `ctrl+e` on the plugin in `/websearch` opens.
    pub keys: Option<crate::ServerSecrets>,
}

/// The plugins' claims on the canonical names, from the plugins capability
/// (`Capability::provide`), so the agent can tell who owns a
/// name and switch it without depending on that crate.
pub trait ToolClaims: Send + Sync {
    /// Every installed plugin whose hooks declare an alias, for each name it
    /// declares, under `cfg` for a session in `workspace_dirs`: in plugin
    /// order (global before project, then by name). None while `cfg` switches
    /// the plugins capability off; a name `cfg` switches off has no owner
    /// ([`ClaimState::SwitchedOff`]). `storage` is where the agent being
    /// built keeps its files, which bundle assembly knows before it binds the
    /// capability; `None` reads where the capability would.
    fn claims(
        &self,
        cfg: &config::Config,
        workspace_dirs: &[PathBuf],
        storage: Option<&config::StorageDirs>,
    ) -> Vec<ToolClaim>;

    /// Make `plugin` the owner of `tool` in `cfg`: turn it on and every other
    /// claimant of `tool` off. `None` turns every claimant off, so nothing
    /// serves the name. Whether `plugin` could be chosen (it
    /// claims `tool` and is not refused or untrusted).
    fn choose(
        &self,
        cfg: &mut config::Config,
        workspace_dirs: &[PathBuf],
        tool: CanonicalTool,
        plugin: Option<&str>,
    ) -> bool;
}

/// The plugin that owns `tool` among `claims`.
#[must_use]
pub fn owner_of(claims: &[ToolClaim], tool: CanonicalTool) -> Option<&str> {
    claims
        .iter()
        .find(|claim| claim.tool == tool && claim.state == ClaimState::Owns)
        .map(|claim| claim.plugin.as_str())
}

/// Decide each claim's state from the claimants in plugin order: `on` says a
/// plugin is switched on and trusted, `trusted` that it is trusted (a global
/// plugin always is), `refused` why its alias cannot be used. The first on, valid
/// claimant of a name owns it and every later one is shadowed by it.
#[must_use]
pub fn decide_claims(claimants: impl IntoIterator<Item = Claimant>) -> Vec<ToolClaim> {
    let mut owners: BTreeMap<CanonicalTool, String> = BTreeMap::new();
    claimants
        .into_iter()
        .map(|claimant| {
            let state = match (&claimant.refused, claimant.on, claimant.trusted) {
                (Some(why), _, _) => ClaimState::Refused(why.clone()),
                (None, _, false) => ClaimState::Untrusted,
                (None, false, true) => ClaimState::Off,
                (None, true, true) => {
                    if let Some(by) = owners.get(&claimant.tool) {
                        ClaimState::Shadowed { by: by.clone() }
                    } else {
                        owners.insert(claimant.tool, claimant.plugin.clone());
                        ClaimState::Owns
                    }
                }
            };
            ToolClaim {
                tool: claimant.tool,
                plugin: claimant.plugin,
                description: claimant.description,
                state,
                keys: claimant.keys,
            }
        })
        .collect()
}

/// `claims` with every claim on a name in `switched_off` that would serve it
/// (an owner, or one it shadows) marked [`ClaimState::SwitchedOff`]: nobody
/// owns a name the config switches off.
#[must_use]
pub fn switch_off_claims(
    mut claims: Vec<ToolClaim>,
    switched_off: &BTreeSet<CanonicalTool>,
) -> Vec<ToolClaim> {
    for claim in &mut claims {
        if switched_off.contains(&claim.tool)
            && matches!(claim.state, ClaimState::Owns | ClaimState::Shadowed { .. })
        {
            claim.state = ClaimState::SwitchedOff;
        }
    }
    claims
}

/// One plugin that declares an alias, as [`decide_claims`] reads it.
#[derive(Debug, Clone)]
pub struct Claimant {
    pub tool: CanonicalTool,
    pub plugin: String,
    pub description: String,
    /// Switched on (not in the off list).
    pub on: bool,
    /// Trusted: global, or a project plugin pinned to its content.
    pub trusted: bool,
    /// Why its entry cannot be used, in the words of its row (the plugin
    /// keeps them, cleaned, from [`ToolAlias::check`]); `None` when it can.
    pub refused: Option<String>,
    /// The keys the alias server is owed from the credential store.
    pub keys: Option<crate::ServerSecrets>,
}

impl ClaimState {
    /// What a row says of the claim after the name: `shadowed by lulu-exa`.
    /// `None` for an owner.
    #[must_use]
    pub fn words(&self) -> Option<String> {
        match self {
            Self::Owns => None,
            Self::Shadowed { by } => Some(format!("shadowed by {by}")),
            Self::Off => Some("off".to_owned()),
            Self::Untrusted => Some("asks before it loads".to_owned()),
            Self::Refused(why) => Some(why.clone()),
            Self::SwitchedOff => Some("switched off by the config".to_owned()),
        }
    }
}

// The schema of the `tools` stanza, for the golden file.
#[cfg(test)]
#[derive(JsonSchema)]
#[schemars(rename = "tools")]
#[expect(dead_code, reason = "only its schema is read")]
/// The `tools` stanza: each canonical tool lulu knows (`web_search`) mapped to
/// the tool of one of the plugin's MCP servers that serves it.
struct ToolsStanza(BTreeMap<String, ToolAliasDeclaration>);

#[cfg(test)]
mod tests;
