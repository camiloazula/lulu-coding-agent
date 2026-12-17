//! What the Settings sheet's search finds (`app.md` §10), and the palette's
//! Settings group with it: an index of every row a page draws, each with its
//! section, its name (the label the page shows), its description or note
//! where it has one, and where `enter` goes to find it on the page.
//!
//! The rows a page always draws are in [`statics`], one table beside the
//! pages' code, with the id each page gives the row. The rows that depend on
//! the config come from its data when the sheet searches: each provider, each
//! MCP server, each capability and each Web search member, and the settings
//! of the capabilities and members that have some. `tests/screenshots` draws
//! every page and checks the two against each other: an id a page draws that
//! the table lacks, or a table row no page draws, fails it.
//!
//! A result is listed only if the sheet can land on it now, and landing puts
//! the sheet in a state that draws it. A row that only some providers, servers
//! or models draw is tied to that kind ([`Needs`]): landing opens one of that
//! kind (the open one if it is, else the first in the config), and a config
//! with none of that kind does not list the row.

mod statics;

use agent::capabilities_core::sandbox as sandbox_keys;
use agent::capabilities_core::Registry;
use agent::capability_rows::{
    build_rows, capability_page_fields, setting_fields, web_search_members, CapabilityRow as Node,
    SettingField, SettingFieldKind, SLOT_DESCRIPTION,
};
use agent::choices;
use agent::commands::security::SANDBOX_KEYS;
use agent::mcp_config;
use agent::present::provider_summaries;
use agent::{BackendProtocol, Config, ProviderName};
use gpui_kit::ElementId;

use super::{context, kit, plugins, skills, Show};
use crate::facts::Facts;
use crate::nav_sections::NavSection;
use crate::palette_entries::SettingValues;

/// Where `enter` on a setting goes in its section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SettingsTarget {
    /// The section, from its top.
    #[default]
    Top,
    /// Providers, on this provider's form.
    Provider(ProviderName),
    /// MCP servers, on this server's form.
    Server(String),
    /// A row of the page, brought into view.
    Row(PageRow),
}

/// A row of a page: the id the page gave it, the text box in it to give the
/// keyboard to (the key of `SettingsSheet::fields`) where it has one, and what
/// the page must be showing to draw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRow {
    pub id: ElementId,
    pub field: Option<String>,
    pub needs: Needs,
}

/// What a row needs of the sheet to be drawn, beyond its section. Landing
/// brings it about where the sheet can (a form of that kind opened, a
/// capability's settings expanded), and the index lists the row only where the
/// config holds something that brings it about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Needs {
    /// Nothing: the page draws it.
    #[default]
    Nothing,
    /// A provider's form is up; `openai`: of a provider that speaks the
    /// `OpenAI` protocol (the strict switch is its own).
    Provider { openai: bool },
    /// An MCP server's form is up: of this transport, or of any.
    Server(Option<&'static str>),
    /// This capability's settings are open under its row.
    Expanded(String),
    /// The default model has reasoning to set (the Effort page's groups): the
    /// sheet cannot change the model, so this lists the row or does not.
    Reasoning,
    /// A model whose limits the Context page edits: the session in front's
    /// or the config's default.
    Model,
    /// A session is in front: what the Context page says of it is drawn for
    /// one only.
    Session,
}

impl Needs {
    /// Whether the config holds something that draws what is needed:
    /// `cfg` is the effective one, `global_cfg` the user's (what the MCP page
    /// lists).
    fn held(&self, cfg: &Config, global_cfg: &Config, front: FrontSession) -> bool {
        match self {
            Self::Nothing | Self::Expanded(_) => true,
            Self::Provider { openai } => cfg
                .provider_names()
                .iter()
                .any(|provider| !openai || speaks_openai(cfg, provider)),
            Self::Server(transport) => mcp_config::server_ids(global_cfg).iter().any(|id| {
                transport.is_none_or(|transport| {
                    mcp_config::server_transport(global_cfg, id) == transport
                })
            }),
            Self::Model => front.model || cfg.model.is_some(),
            Self::Session => front.session,
            Self::Reasoning => {
                let facts = Facts::new(cfg.clone(), cfg.model.clone());
                !choices::reasoning(
                    &facts.effort_levels(),
                    &facts.effort(),
                    facts.effort_unavailable(),
                    facts.thinking().as_deref(),
                )
                .is_empty()
            }
        }
    }
}

/// Whether `provider` speaks the `OpenAI` protocol, as its form says.
#[must_use]
pub fn speaks_openai(cfg: &Config, provider: &ProviderName) -> bool {
    cfg.protocol_of(provider) == Some(BackendProtocol::OpenAi)
}

/// What the sheet knows of the session in front, for what a page draws only
/// for one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrontSession {
    /// A session is in front.
    pub session: bool,
    /// The model it runs on is known.
    pub model: bool,
}

/// What the palette shows at the right of a row it lists with an empty
/// filter.
pub type Value = fn(&SettingValues) -> String;

/// One thing the sheet can take you to.
#[derive(Debug, Clone)]
pub struct Setting {
    pub section: NavSection,
    /// The label the page shows.
    pub name: String,
    /// The page's description or note for it; empty when it has none.
    pub description: String,
    /// Where `enter` goes.
    pub show: Show,
    /// Listed by the palette when its filter is empty, with this value: the
    /// headline row of each section. The others are found by a query only.
    pub listed: Option<Value>,
}

impl Setting {
    fn new(section: NavSection, name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            section,
            name: name.into(),
            description: description.into(),
            show: Show::section(section),
            listed: None,
        }
    }

    /// It is the row of the page with this id.
    fn row(mut self, id: impl Into<ElementId>) -> Self {
        self.show.place = SettingsTarget::Row(PageRow {
            id: id.into(),
            field: None,
            needs: Needs::Nothing,
        });
        self
    }

    /// Its row is drawn only when the sheet shows this.
    fn needing(mut self, needs: Needs) -> Self {
        if let SettingsTarget::Row(spot) = &mut self.show.place {
            spot.needs = needs;
        }
        self
    }

    /// Its row has a text box, `key` in `SettingsSheet::fields`, which
    /// `enter` gives the keyboard to.
    fn typed(mut self, key: impl Into<String>) -> Self {
        if let SettingsTarget::Row(spot) = &mut self.show.place {
            spot.field = Some(key.into());
        }
        self
    }

    /// It opens this provider, server or row.
    fn at(mut self, place: SettingsTarget) -> Self {
        self.show.place = place;
        self
    }

    /// The palette lists it with an empty filter, with `value` at its right.
    fn listed(mut self, value: Value) -> Self {
        self.listed = Some(value);
        self
    }
}

fn nothing(_: &SettingValues) -> String {
    String::new()
}

/// What the index is read from: the config of the session in front, the
/// user's own (`global_cfg`, what the MCP servers page lists), the agent's
/// registry where it is at hand, the skills and the plugins the session in
/// front finds (as the pages last read them), and the home folder the Logs
/// page names.
#[derive(Clone, Copy)]
pub struct IndexSources<'a> {
    pub cfg: &'a Config,
    pub global_cfg: &'a Config,
    pub registry: Option<&'a Registry>,
    pub skills: &'a skills::FoundSkills,
    pub plugins: &'a plugins::FoundPlugins,
    pub home: &'a str,
}

/// The rows the config's data adds to [`statics`]: the providers, the MCP
/// servers, the skills and skill folders, the plugins, and, where the
/// agent's registry is at hand, the capabilities and the Web search members
/// with their settings, all read from `sources`. A row tied to a kind the
/// config has none of is left out, and so is one that is drawn only for a
/// session when none is in front (`front`).
#[must_use]
pub fn settings(sources: IndexSources<'_>, front: FrontSession) -> Vec<Setting> {
    let IndexSources {
        cfg,
        global_cfg,
        registry,
        skills,
        plugins,
        home,
    } = sources;
    let mut all = statics(home);
    all.extend(provider_rows(cfg));
    all.extend(server_rows(global_cfg));
    all.extend(skill_rows(skills));
    all.extend(plugin_rows(plugins));
    if let Some(registry) = registry {
        all.extend(capability_rows(cfg, registry));
        all.extend(member_rows(cfg, registry, &plugins.at.folders));
    }
    all.retain(|setting| match &setting.show.place {
        SettingsTarget::Row(spot) => spot.needs.held(cfg, global_cfg, front),
        _ => true,
    });
    all
}

/// Leave out of `settings` what landing could only reach by replacing a new
/// provider's draft (`openai`: the protocol it has so far): a provider's own
/// row, and a provider-form row the draft does not draw.
pub fn over_draft(settings: &mut Vec<Setting>, openai: bool) {
    settings.retain(|setting| match &setting.show.place {
        SettingsTarget::Provider(_) => false,
        SettingsTarget::Row(PageRow {
            needs: Needs::Provider { openai: needed },
            ..
        }) => openai || !needed,
        _ => true,
    });
}

/// The rows every page draws whatever the config holds (a form's, only when it
/// is up), in the sections' order: the Model group's pages, the Agent
/// group's, the Integrations group's and the App group's.
#[must_use]
pub fn statics(home: &str) -> Vec<Setting> {
    [
        statics::model_rows(),
        statics::agent_rows(),
        statics::integration_rows(),
        statics::app_rows(home),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Each provider, by name: its form.
fn provider_rows(cfg: &Config) -> impl Iterator<Item = Setting> {
    provider_summaries(cfg).into_iter().map(|provider| {
        Setting::new(
            NavSection::Providers,
            provider.name.to_string(),
            provider.key_words(),
        )
        .at(SettingsTarget::Provider(provider.name))
    })
}

/// Each MCP server, by name: its form.
fn server_rows(global_cfg: &Config) -> impl Iterator<Item = Setting> + '_ {
    mcp_config::server_ids(global_cfg).into_iter().map(|id| {
        let state = mcp_config::server_state(&id, None, global_cfg);
        Setting::new(NavSection::Mcp, id.clone(), state.describe()).at(SettingsTarget::Server(id))
    })
}

/// Each skill the Skills page lists, by name and description, and each folder
/// it reads skills from, by its path and what it holds: the page's rows, in
/// its order, for the session in front's profile and folder.
fn skill_rows(found: &skills::FoundSkills) -> Vec<Setting> {
    let mut rows: Vec<Setting> = found
        .skills
        .iter()
        .enumerate()
        .map(|(row, entry)| {
            Setting::new(
                NavSection::Skills,
                entry.skill.name.clone(),
                entry.skill.description.clone(),
            )
            .row((skills::SKILL_ID, row))
        })
        .collect();
    rows.extend(found.folders.iter().enumerate().map(|(row, folder)| {
        Setting::new(NavSection::Skills, folder.label.clone(), folder.words())
            .row((skills::FOLDER_ID, row))
    }));
    rows
}

/// Each plugin the Plugins page lists, by name and what it says it is.
fn plugin_rows(found: &plugins::FoundPlugins) -> Vec<Setting> {
    use lulu_sdk::capabilities::plugins::Scope;
    // A scope's heading is on the page only while it has a plugin.
    let headings = [
        (
            Scope::Project,
            plugins::PROJECT,
            "Plugins found in this project",
        ),
        (Scope::Global, plugins::GLOBAL, "Plugins found in your home"),
    ]
    .into_iter()
    .filter(|(scope, _, _)| found.entries.iter().any(|entry| entry.scope == *scope))
    .map(|(_, heading, what)| {
        Setting::new(NavSection::Plugins, heading, what).row(kit::heading_id(heading))
    });
    headings
        .chain(found.entries.iter().enumerate().map(|(row, entry)| {
            Setting::new(
                NavSection::Plugins,
                entry.name.clone(),
                entry.description.clone(),
            )
            .row((plugins::PLUGIN_ID, row))
        }))
        .collect()
}

/// Each capability the Capabilities page lists, by name and description, with
/// its settings (opened by landing on one), and each slot with alternatives
/// (Web search) as its row says it. The row's id is where the page puts it,
/// among all the nodes.
fn capability_rows(cfg: &Config, registry: &Registry) -> Vec<Setting> {
    let mut rows = Vec::new();
    for (at, node) in build_rows(cfg, registry).iter().enumerate() {
        let (name, description) = match node {
            Node::Group { label, .. } => (label.clone(), SLOT_DESCRIPTION.to_string()),
            Node::Capability {
                level: 0,
                capability,
            } => (capability.name.clone(), capability.description.clone()),
            // A slot's members are on the Web search page.
            Node::Capability { .. } => continue,
        };
        rows.push(
            Setting::new(NavSection::Capabilities, name.clone(), description.clone())
                .row(("capability", at)),
        );
        // Compaction's switch is on the Context page too.
        if matches!(node, Node::Capability { level: 0, capability } if capability.id == context::COMPACTION)
        {
            rows.push(
                Setting::new(NavSection::Context, name, description).row(context::COMPACTION_ID),
            );
        }
        // The page offers a capability's settings, a locked one's too (io's
        // are the sandbox's switches).
        if let Node::Capability {
            level: 0,
            capability,
        } = node
        {
            rows.extend(
                setting_rows(
                    NavSection::Capabilities,
                    capability_page_fields(capability).0,
                    |_| capability.name.clone(),
                )
                .map(|setting| setting.needing(Needs::Expanded(capability.id.clone()))),
            );
            // The sandbox's switches are io's, and the Security page's.
            if capability.id == sandbox_keys::CAPABILITY {
                let sandbox: Vec<SettingField> = setting_fields(capability)
                    .into_iter()
                    .filter(|field| SANDBOX_KEYS.contains(&field.key))
                    .collect();
                rows.extend(setting_rows(NavSection::Security, sandbox, |field| {
                    sandbox_keys::description(field.key).to_string()
                }));
            }
        }
    }
    rows
}

/// Each Web search member, by name, with what its row says. A plugin that claims `web_search` is
/// one, for the session in `folders`.
fn member_rows(cfg: &Config, registry: &Registry, folders: &[std::path::PathBuf]) -> Vec<Setting> {
    let (members, _) = web_search_members(cfg, registry, folders);
    members
        .into_iter()
        .enumerate()
        .map(|(at, member)| {
            let said = format!("{}  ·  {}", member.description, member.aside());
            Setting::new(NavSection::WebSearch, member.name, said).row(("web-search-provider", at))
        })
        .collect()
}

/// The id a capability setting's row or field has on the page: the setting's
/// own (`set:io-local/sandbox`), stable whichever row comes first.
#[must_use]
pub fn setting_element(field: &SettingField) -> ElementId {
    ElementId::from(field.id.clone())
}

/// A capability's settings as rows of `section`, each named for its label with
/// the capability for its description, so two members' `API key` are told
/// apart. A text box or secret has its box.
fn setting_rows(
    section: NavSection,
    fields: Vec<SettingField>,
    describe: impl Fn(&SettingField) -> String,
) -> impl Iterator<Item = Setting> {
    fields.into_iter().map(move |field| {
        let row = Setting::new(section, field.label.clone(), describe(&field))
            .row(setting_element(&field));
        match field.kind {
            SettingFieldKind::Boolean { .. } => row,
            SettingFieldKind::Secret { .. } | SettingFieldKind::Text { .. } => {
                row.typed(format!("i.{}", field.id))
            }
        }
    })
}

#[cfg(test)]
mod tests;
