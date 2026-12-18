//! The web search section of the capabilities page: which plugins can serve
//! web search, what the chooser says, and the choice of one.

use std::path::PathBuf;
use std::sync::Arc;

use capabilities_core::{
    capability_statuses, owner_of, CanonicalTool, CapabilityStatus, ClaimState, Provided, Registry,
    ToolClaims,
};
use config::Config;

use super::Member;
use crate::settings::config_writer::{apply_config_change, ConfigWriter};

/// The web search section's heading.
pub const WEB_SEARCH_GROUP: &str = "Web search";

/// What the web search chooser says under the plugins while one serves web
/// search; with none on, [`web_search_notice`] speaks instead.
#[must_use]
pub fn web_search_note(on: bool) -> Option<String> {
    on.then(|| "Web search uses one plugin at a time, from the next turn.".to_string())
}

/// The id prefix of a web search member that is a plugin: `plugin:<name>`.
pub const PLUGIN_MEMBER: &str = "plugin:";

/// The plugins' claims on the canonical names, from the capability that
/// keeps them (the plugins capability), when `cfg` loads one: a capability
/// the config switches off is passed over, as [`build_bundle`](crate::build_bundle)
/// passes it over.
fn tool_claims(cfg: &Config, registry: &Registry) -> Option<Arc<dyn ToolClaims>> {
    Provided::first::<dyn ToolClaims>(
        capability_statuses(cfg, registry)
            .iter()
            .filter(|status| status.active())
            .map(CapabilityStatus::capability),
    )
}

/// The choices of `/websearch` (Settings › Integrations › Web search) for a
/// session in `workspace_dirs`: every installed plugin that declares a
/// `web_search` alias, and whether web search is on (a plugin owns the name).
/// Every frontend lists these.
#[must_use]
pub fn web_search_members(
    cfg: &Config,
    registry: &Registry,
    workspace_dirs: &[PathBuf],
) -> (Vec<Member>, bool) {
    let claims: Vec<_> = tool_claims(cfg, registry)
        .map(|provider| provider.claims(cfg, workspace_dirs, None))
        .unwrap_or_default()
        .into_iter()
        .filter(|claim| claim.tool == CanonicalTool::WebSearch)
        .collect();
    let on = owner_of(&claims, CanonicalTool::WebSearch).is_some();
    let members = claims
        .into_iter()
        .map(|claim| Member {
            id: format!("{PLUGIN_MEMBER}{}", claim.plugin),
            chosen: claim.state == ClaimState::Owns,
            name: claim.plugin,
            description: claim.description,
            // Its key rows are the alias server's own (Settings › Integrations ›
            // MCP servers › <plugin>/<server>), not a capability setting.
            has_settings: claim.keys.is_some(),
            keys: claim.keys,
            claim: claim.state,
        })
        .collect();
    (members, on)
}

/// The search plugins of lulu's registry, the first the one to start with:
/// what the chooser names when no web search plugin is installed.
pub const WEB_SEARCH_PLUGINS: &[&str] = &["lulu-tavily", "lulu-brave", "lulu-exa"];

/// What the web search chooser says when no installed plugin declares a
/// `web_search` alias: that plainly, and the command that adds one. `None`
/// when one does. Every frontend shows it under the choices.
#[must_use]
pub fn web_search_no_plugin(members: &[Member]) -> Option<String> {
    if members.iter().any(|member| member.plugin().is_some()) {
        return None;
    }
    let (first, rest) = WEB_SEARCH_PLUGINS.split_first()?;
    Some(format!(
        "Lulu has no web search of its own. Add a plugin with `lulu plugin add {first}` (or {}).",
        rest.join(", ")
    ))
}

/// What the web search chooser says under its choices, the same in every
/// frontend: that the config switches web search off here (a project that
/// forbids it), else that no search plugin is installed
/// ([`web_search_no_plugin`]), else nothing.
#[must_use]
pub fn web_search_notice(cfg: &Config, members: &[Member]) -> Option<String> {
    if CanonicalTool::WebSearch.switched_off(cfg) {
        return Some(crate::present::web_search_switched_off());
    }
    web_search_no_plugin(members)
}

/// The member of `members` that `text` names: its id, or its name without
/// regard to case (`brave`, `lulu-tavily`).
#[must_use]
pub fn web_search_member_named<'a>(members: &'a [Member], text: &str) -> Option<&'a Member> {
    let text = text.trim();
    members
        .iter()
        .find(|member| member.id == text)
        .or_else(|| {
            members
                .iter()
                .find(|member| member.name.eq_ignore_ascii_case(text))
        })
        .or_else(|| {
            members
                .iter()
                .find(|member| member.plugin().is_some_and(|plugin| plugin == text))
        })
}

/// Make member `id` of [`web_search_members`] the one web search uses, in
/// `cfg`: the plugin is turned on and every other plugin that claims
/// `web_search` off. Whether `id` could be chosen.
pub fn apply_web_search_choice(
    cfg: &mut Config,
    registry: &Registry,
    workspace_dirs: &[PathBuf],
    id: &str,
) -> bool {
    let Some(plugin) = id.strip_prefix(PLUGIN_MEMBER) else {
        return false;
    };
    tool_claims(cfg, registry).is_some_and(|claims| {
        claims.choose(cfg, workspace_dirs, CanonicalTool::WebSearch, Some(plugin))
    })
}

/// What `/websearch [name]` asks for, the same in every frontend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebSearchAsk {
    /// No name: show the choices (the TUI's and the app's Integrations ›
    /// Web search, ACP's table).
    Open,
    /// Choose member `id` with [`apply_web_search_choice`], save it, rebuild,
    /// and say `said`.
    Choose { id: String, said: String },
    /// Nothing to change: say this.
    Say(String),
    /// The name is no choice, or one that cannot serve: say this as a failure.
    Error(String),
}

/// Read `/websearch [name]` against the choices of [`web_search_members`].
#[must_use]
pub fn web_search_ask(
    cfg: &Config,
    registry: &Registry,
    workspace_dirs: &[PathBuf],
    arg: &str,
) -> WebSearchAsk {
    if arg.trim().is_empty() {
        return WebSearchAsk::Open;
    }
    // Nothing chosen here would serve: the config switches web search off.
    if CanonicalTool::WebSearch.switched_off(cfg) {
        return WebSearchAsk::Error(crate::present::web_search_switched_off());
    }
    let (members, on) = web_search_members(cfg, registry, workspace_dirs);
    let Some(member) = web_search_member_named(&members, arg) else {
        return WebSearchAsk::Error(crate::present::unknown_web_search(arg, &members));
    };
    if member.chosen && on {
        return WebSearchAsk::Say(crate::present::web_search_already(&member.name));
    }
    let mut probe = cfg.clone();
    if !apply_web_search_choice(&mut probe, registry, workspace_dirs, &member.id) {
        return WebSearchAsk::Error(crate::present::web_search_refused(member));
    }
    WebSearchAsk::Choose {
        id: member.id.clone(),
        said: crate::present::web_search_chosen(&member.name),
    }
}

/// [`apply_web_search_choice`], saved: `enter` on a web search row. Whether
/// `id` is a member that could be chosen; the frontend reloads the agent
/// when it is.
pub fn choose_web_search(
    id: &str,
    registry: &Registry,
    workspace_dirs: &[PathBuf],
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> bool {
    // Judged once, on the config in force: the save applies the same choice.
    let mut probe = (**cfg).clone();
    if !apply_web_search_choice(&mut probe, registry, workspace_dirs, id) {
        return false;
    }
    apply_config_change(cfg, global_cfg, writer, |edited_cfg| {
        apply_web_search_choice(edited_cfg, registry, workspace_dirs, id);
    });
    true
}
