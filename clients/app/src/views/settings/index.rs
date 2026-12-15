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

use std::collections::HashMap;

use agent::capabilities_core::sandbox as sandbox_keys;
use agent::capabilities_core::Registry;
use agent::capability_rows::{
    build_rows, capability_page_fields, setting_fields, web_search_members, CapabilityRow as Node,
    SettingField, SettingFieldKind, SLOT_DESCRIPTION,
};
use agent::choices::{
    self, EFFORT_DESCRIPTION, EFFORT_GROUP, THINKING_DESCRIPTION, THINKING_GROUP,
};
use agent::commands::security::{GUARDS_GROUP, KEYS_GROUP, PROTECTED_GROUP, SANDBOX_KEYS};
use agent::config::schema::CapabilityEntry;
use agent::config::Profile;
use agent::mcp_config::{
    self, ServerFormKind, CONFIG_SERVERS, HTTP, MCP_CAPABILITY, SECONDS_UNIT, STDIO,
};
use agent::present::provider_summaries;
use agent::provider_form::STRICT_DETAIL;
use agent::settings_fields::logs;
use agent::{BackendProtocol, Config, ProviderName};
use capability_permission::Mode;
use gpui_kit::ElementId;

use super::{app_prefs, appearance, context, integrations, kit, plugins, skills, Show};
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
    /// `config` is the effective one, `global` the user's (what the MCP page
    /// lists).
    fn held(&self, config: &Config, global: &Config, front: FrontSession) -> bool {
        match self {
            Self::Nothing | Self::Expanded(_) => true,
            Self::Provider { openai } => config
                .provider_names()
                .iter()
                .any(|provider| !openai || speaks_openai(config, provider)),
            Self::Server(transport) => mcp_config::server_ids(global).iter().any(|id| {
                transport
                    .is_none_or(|transport| mcp_config::server_transport(global, id) == transport)
            }),
            Self::Model => front.model || config.model.is_some(),
            Self::Session => front.session,
            Self::Reasoning => {
                let facts = Facts::new(config.clone(), config.model.clone());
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
pub fn speaks_openai(config: &Config, provider: &ProviderName) -> bool {
    config.protocol_of(provider) == Some(BackendProtocol::OpenAi)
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

/// The rows the config's data adds to [`statics`]: the providers, the MCP
/// servers (`global` is what the page lists), the skills and skill folders
/// of the session in front (`skills`, as the page last read them), its plugins
/// (`plugins`, the same), and, where the agent's registry is at
/// hand, the capabilities and the Web search members with their settings. A
/// row tied to a kind the config has none of is left out, and so is one that
/// is drawn only for a session when none is in front (`front`).
#[must_use]
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
pub fn settings(
    config: &Config,
    global: &Config,
    registry: Option<&Registry>,
    skills: &skills::FoundSkills,
    plugins: &plugins::FoundPlugins,
    home: &str,
    front: FrontSession,
) -> Vec<Setting> {
    let mut all = statics(home);
    all.extend(provider_rows(config));
    all.extend(server_rows(global));
    all.extend(skill_rows(skills));
    all.extend(plugin_rows(plugins));
    if let Some(registry) = registry {
        all.extend(capability_rows(config, registry));
        all.extend(member_rows(config, registry, &plugins.at.folders));
    }
    all.retain(|setting| match &setting.show.place {
        SettingsTarget::Row(spot) => spot.needs.held(config, global, front),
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
/// is up), in the sections' order.
#[must_use]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub fn statics(home: &str) -> Vec<Setting> {
    use NavSection::{
        Appearance, Capabilities, Context, Defaults, Editor, Effort, Logs, Mcp, Permissions,
        Plugins, Profiles, Providers, Security, Skills, WebSearch,
    };
    let any_provider = Needs::Provider { openai: false };
    let mut all = vec![
        Setting::new(
            Providers,
            "Providers",
            "The providers lulu talks to: add, edit or remove one",
        )
        .listed(nothing),
        Setting::new(Providers, "Name", "")
            .row("provider-name")
            .typed("p.name")
            .needing(any_provider.clone()),
        Setting::new(Providers, "Protocol", "")
            .row("provider-protocol-field")
            .needing(any_provider.clone()),
        Setting::new(Providers, "Base URL", "")
            .row("provider-url")
            .typed("p.url")
            .needing(any_provider.clone()),
        Setting::new(Providers, "API key", "")
            .row("provider-key")
            .typed("p.key")
            .needing(any_provider.clone()),
        Setting::new(Providers, "API key variable", "")
            .row("provider-env")
            .typed("p.env")
            .needing(any_provider.clone()),
        Setting::new(Providers, "Strict tool calls", STRICT_DETAIL)
            .row("provider-strict")
            .needing(Needs::Provider { openai: true }),
        Setting::new(Providers, "Engine", "")
            .row("provider-engine-field")
            .needing(any_provider),
        Setting::new(Defaults, "Provider", "Browse the list of one provider")
            .row("defaults-provider"),
        Setting::new(Defaults, "Model", "The model new sessions use")
            .row("defaults-model")
            .listed(|values| values.model.clone()),
        Setting::new(
            Effort,
            "Reasoning",
            "The reasoning effort, and thinking on or off",
        )
        .listed(|values| {
            if values.reasoning.is_empty() {
                "none".to_string()
            } else {
                values.reasoning.clone()
            }
        }),
        Setting::new(Effort, THINKING_GROUP, THINKING_DESCRIPTION)
            .row("effort-thinking")
            .needing(Needs::Reasoning),
        Setting::new(Effort, EFFORT_GROUP, EFFORT_DESCRIPTION)
            .row("effort-effort")
            .needing(Needs::Reasoning),
        Setting::new(Context, "Context", agent::present::CONTEXT_SECTION).listed(nothing),
        Setting::new(
            Context,
            context::COMPACT_LABEL,
            context::COMPACT_DESCRIPTION,
        )
        .row(context::COMPACT_ID)
        .needing(Needs::Session),
    ];
    all.extend(context::LIMITS.into_iter().map(|limit| {
        Setting::new(Context, limit.field.label(), limit.field.detail())
            .row(limit.id)
            .typed(limit.key)
            .needing(Needs::Model)
    }));
    all.extend([
        Setting::new(
            Permissions,
            "Mode",
            "What lulu asks before it changes your files or machine, or reads beyond the workspace",
        )
        .row(("permission", Mode::ALL[0] as usize))
        .listed(|values| values.mode.clone()),
        Setting::new(
            Security,
            "Security",
            "The sandbox, permissions, guards and where keys are kept",
        )
        .listed(nothing),
        Setting::new(
            Security,
            "Permission mode",
            "The same choice as Permissions: what lulu asks before it changes your files or machine",
        )
        .row(("security-mode", Mode::ALL[0] as usize)),
        Setting::new(
            Security,
            GUARDS_GROUP,
            "What lulu does with a finding of each guard",
        )
        .row(kit::heading_id(GUARDS_GROUP)),
        Setting::new(
            Security,
            PROTECTED_GROUP,
            "Lulu's own folders, and what the mode in force does with a write or delete there",
        )
        .row(kit::heading_id(PROTECTED_GROUP)),
        Setting::new(
            Security,
            KEYS_GROUP,
            "Where provider keys are kept, and the keyring service they are under",
        )
        .row(kit::heading_id(KEYS_GROUP)),
        Setting::new(
            Security,
            "Key store",
            "Where provider keys are kept: the OS keyring or the environment (from the next start)",
        )
        .row(("security-keys", agent::config::KeyStore::ALL[0] as usize)),
        Setting::new(Profiles, "Profile", "Which convention files lulu reads")
            .row(("profile", Profile::ALL[0] as usize))
            .listed(|values| values.profile.clone()),
        Setting::new(Capabilities, "Capabilities", "Turn capabilities on or off").listed(nothing),
        Setting::new(
            Skills,
            "Skills",
            "Turn skills on or off, trust them, add or remove one",
        )
        .listed(nothing),
        Setting::new(Skills, skills::PROJECT, "Skills found in this project")
            .row(kit::heading_id(skills::PROJECT)),
        Setting::new(Skills, skills::GLOBAL, "Skills found in your home")
            .row(kit::heading_id(skills::GLOBAL)),
        Setting::new(Skills, skills::FOLDERS, "Where skills are read from")
            .row(kit::heading_id(skills::FOLDERS)),
        Setting::new(
            Skills,
            skills::ADD_FOLDER_LABEL,
            skills::ADD_FOLDER_DESCRIPTION,
        )
        .row(skills::ADD_FOLDER_ID),
        Setting::new(
            Skills,
            capability_skills::sheet::RELOAD_LABEL,
            capability_skills::sheet::RELOAD_DESCRIPTION,
        )
        .row(skills::RELOAD_ID),
        Setting::new(Skills, skills::ADD, "Write a new skill in lulu's folder")
            .row(kit::heading_id(skills::ADD)),
        Setting::new(Skills, skills::NAME, skills::NAME_NOTE)
            .row(skills::NAME_ID)
            .typed(skills::NAME_KEY),
        Setting::new(Skills, skills::WHERE[0].0, skills::WHERE[0].1)
            .row((skills::WHERE_ID, 0usize)),
        Setting::new(
            Plugins,
            "Plugins",
            "Turn plugins on or off, trust them, remove one",
        )
        .listed(nothing),
        Setting::new(Plugins, plugins::REGISTRY, "Plugins the registry offers")
            .row(kit::heading_id(plugins::REGISTRY)),
        Setting::new(Mcp, "Servers", "Servers whose tools lulu may call").listed(nothing),
    ]);
    all.extend(mcp_form_rows());
    all.extend([
        Setting::new(
            WebSearch,
            "Search plugin",
            "Which plugin serves web search, and its key",
        )
        .listed(nothing),
        Setting::new(
            Editor,
            "Editor",
            "Where a path opens, and what the system is told",
        )
        .row("editor-editor")
        .typed("a.editor")
        .listed(nothing),
        Setting::new(
            Editor,
            "Notifications",
            app_prefs::NOTIFICATIONS_DESCRIPTION,
        )
        .row("editor-notifications"),
        Setting::new(Editor, "macOS", "").row("editor-macos"),
        Setting::new(Editor, "Sound", app_prefs::SOUND_DESCRIPTION).row("editor-sound"),
        Setting::new(Appearance, "Theme", "A preset, its colours and the font")
            .row("appearance-theme")
            .listed(nothing),
        Setting::new(Appearance, appearance::VISUAL_STYLE, "")
            .row(kit::heading_id(appearance::VISUAL_STYLE)),
        Setting::new(Appearance, "Colour mode", appearance::MODE_DESCRIPTION)
            .row("appearance-mode"),
        Setting::new(Appearance, "Accent", appearance::ACCENT_DESCRIPTION)
            .row("appearance-accent")
            .typed("a.accent"),
        Setting::new(Appearance, "Background", appearance::BACKGROUND_DESCRIPTION)
            .row("appearance-background")
            .typed("a.background"),
        Setting::new(Appearance, "Foreground", appearance::FOREGROUND_DESCRIPTION)
            .row("appearance-foreground")
            .typed("a.foreground"),
        Setting::new(Appearance, "Font", appearance::FONT_DESCRIPTION).row("appearance-font"),
        Setting::new(Appearance, "Font size", appearance::FONT_SIZE_DESCRIPTION)
            .row("appearance-font-size"),
        Setting::new(Logs, "Files", "The daily log files and span export").listed(nothing),
        Setting::new(Logs, logs::LOGGING.label, logs::logging_description(home))
            .row("logs-logging"),
        Setting::new(Logs, logs::LEVEL_GROUP, "").row("log-level"),
        Setting::new(Logs, "Log files", "").row("logs-folder"),
        Setting::new(Logs, logs::TELEMETRY_GROUP, logs::TELEMETRY_NOTE)
            .row(kit::heading_id(logs::TELEMETRY_GROUP)),
        Setting::new(Logs, logs::TELEMETRY_ENABLED.label, logs::TELEMETRY_NOTE)
            .row("telemetry-enabled"),
        Setting::new(
            Logs,
            logs::TELEMETRY_PAYLOADS.label,
            logs::PAYLOADS_DESCRIPTION,
        )
        .row("telemetry-payloads"),
        Setting::new(Logs, logs::TELEMETRY_ENDPOINT.label, "")
            .row("telemetry-endpoint")
            .typed("a.endpoint"),
        Setting::new(
            Logs,
            logs::TELEMETRY_EXPERIMENT.label,
            logs::EXPERIMENT_NOTE,
        )
        .row("telemetry-experiment")
        .typed("a.experiment"),
    ]);
    all
}

/// The fields of an MCP server's form, read from the SDK's form of a stdio
/// and of an HTTP server (the two differ in some of their fields), so that the
/// labels and notes are the form's own. A field both forms have under one name
/// is any server's; one only a transport's form has (Command, Headers) is that
/// transport's, for its id (`mcp.primary`, `mcp.map`) is the same in both.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn mcp_form_rows() -> Vec<Setting> {
    let servers = serde_json::json!({
        "stdio": { "transport": STDIO },
        "http": { "transport": HTTP },
    });
    let mut config = Config::default();
    config.capabilities.insert(
        MCP_CAPABILITY.to_string(),
        CapabilityEntry {
            enabled: true,
            configurations: HashMap::from([(CONFIG_SERVERS.to_string(), servers)]),
        },
    );
    let of = |transport: &'static str| -> Vec<Setting> {
        let Some(form) = mcp_config::server_form(&config, transport) else {
            return Vec::new();
        };
        form.fields
            .iter()
            .enumerate()
            .filter_map(|(at, field)| {
                let named =
                    |name: String| Setting::new(NavSection::Mcp, name, field.detail.clone());
                Some(match &field.kind {
                    ServerFormKind::Text { field: typed, .. } => named(field.label.clone())
                        .row(integrations::mcp_key(*typed))
                        .typed(format!("i.{}", integrations::mcp_key(*typed))),
                    ServerFormKind::Seconds { field: typed, .. } => {
                        named(format!("{} ({SECONDS_UNIT})", field.label))
                            .row(integrations::mcp_key(*typed))
                            .typed(format!("i.{}", integrations::mcp_key(*typed)))
                    }
                    ServerFormKind::Transport { .. } => {
                        named(field.label.clone()).row(("mcp-transport", at))
                    }
                    ServerFormKind::Trusted { .. } => {
                        named(field.label.clone()).row(integrations::MCP_TRUSTED)
                    }
                    ServerFormKind::Delete { .. } => return None,
                })
            })
            .collect()
    };
    let (stdio, http) = (of(STDIO), of(HTTP));
    let same = |a: &Setting, b: &Setting| match (&a.show.place, &b.show.place) {
        (SettingsTarget::Row(a_spot), SettingsTarget::Row(b_spot)) => {
            a_spot.id == b_spot.id && a.name == b.name
        }
        _ => false,
    };
    let mut rows = Vec::new();
    for row in &stdio {
        let needs = if http.iter().any(|other| same(row, other)) {
            Needs::Server(None)
        } else {
            Needs::Server(Some(STDIO))
        };
        rows.push(row.clone().needing(needs));
    }
    for row in http {
        if !stdio.iter().any(|other| same(other, &row)) {
            rows.push(row.needing(Needs::Server(Some(HTTP))));
        }
    }
    rows
}

/// Each provider, by name: its form.
fn provider_rows(config: &Config) -> impl Iterator<Item = Setting> {
    provider_summaries(config).into_iter().map(|provider| {
        Setting::new(
            NavSection::Providers,
            provider.name.to_string(),
            provider.key_words(),
        )
        .at(SettingsTarget::Provider(provider.name))
    })
}

/// Each MCP server, by name: its form.
fn server_rows(global: &Config) -> impl Iterator<Item = Setting> + '_ {
    mcp_config::server_ids(global).into_iter().map(|id| {
        let state = mcp_config::server_state(&id, None, global);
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
fn capability_rows(config: &Config, registry: &Registry) -> Vec<Setting> {
    let mut rows = Vec::new();
    for (at, node) in build_rows(config, registry).iter().enumerate() {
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
fn member_rows(
    config: &Config,
    registry: &Registry,
    folders: &[std::path::PathBuf],
) -> Vec<Setting> {
    let (members, _) = web_search_members(config, registry, folders);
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
