//! What the Settings sheet's search finds (`app.md` §10), and the palette's
//! Settings group with it: an index of every row a page draws, each with its
//! section, its name (the label the page shows), its description or note
//! where it has one, and where `enter` goes to find it on the page.
//!
//! The rows a page always draws are in [`statics`], one table beside the
//! pages' code, with the id each page gives the row. The rows that depend on
//! the config come from its data when the sheet searches: each provider, each
//! MCP server, each capability and each Web search member. `tests/screenshots`
//! draws every page and checks the two against each other: an id a page draws
//! that the table lacks, or a table row no page draws, fails it.

use std::collections::HashMap;

use agent::capabilities_core::Registry;
use agent::capability_rows::{build_rows, slot_members, Row as Node, SLOT_DESCRIPTION, WEB_SEARCH};
use agent::choices::{EFFORT_GROUP, REASONING_NOTE, THINKING_GROUP};
use agent::config::schema::CapabilityEntry;
use agent::config::Profile;
use agent::mcp_config::{
    self, ServerFormKind, CONFIG_SERVERS, HTTP, MCP_CAPABILITY, SECONDS_UNIT, STDIO,
};
use agent::present::provider_summaries;
use agent::provider_form::STRICT_DETAIL;
use agent::settings_fields::{browser, logs};
use agent::{Config, ProviderName};
use capability_permission::Mode;
use gpui_kit::ElementId;

use super::{app_prefs, integrations, kit, Show};
use crate::palette::SettingValues;
use crate::sections::Section;

/// Where `enter` on a setting goes in its section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Place {
    /// The section, from its top.
    #[default]
    Top,
    /// Providers, on this provider's form.
    Provider(ProviderName),
    /// MCP servers, on this server's form.
    Server(String),
    /// A row of the page, brought into view.
    Row(Spot),
}

/// A row of a page: the id the page gave it, and the text box in it to give
/// the keyboard to (the key of `SettingsSheet::fields`), where it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spot {
    pub id: ElementId,
    pub field: Option<String>,
}

/// What the palette shows at the right of a row it lists with an empty
/// filter.
pub type Value = fn(&SettingValues) -> String;

/// One thing the sheet can take you to.
#[derive(Debug, Clone)]
pub struct Setting {
    pub section: Section,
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
    fn new(section: Section, name: impl Into<String>, description: impl Into<String>) -> Self {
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
        self.show.place = Place::Row(Spot {
            id: id.into(),
            field: None,
        });
        self
    }

    /// Its row has a text box, `key` in `SettingsSheet::fields`, which
    /// `enter` gives the keyboard to.
    fn typed(mut self, key: impl Into<String>) -> Self {
        if let Place::Row(spot) = &mut self.show.place {
            spot.field = Some(key.into());
        }
        self
    }

    /// It opens this provider, server or row.
    fn at(mut self, place: Place) -> Self {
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
/// servers (`global` is what the page lists), and, where the agent's registry
/// is at hand, the capabilities and the Web search members.
#[must_use]
pub fn settings(
    config: &Config,
    global: &Config,
    registry: Option<&Registry>,
    home: &str,
) -> Vec<Setting> {
    let mut all = statics(home);
    all.extend(provider_rows(config));
    all.extend(server_rows(global));
    if let Some(registry) = registry {
        all.extend(capability_rows(config, registry));
        all.extend(member_rows(config, registry));
    }
    all
}

/// The rows every page draws whatever the config holds (a form's, only when it
/// is up), in the sections' order.
#[must_use]
pub fn statics(home: &str) -> Vec<Setting> {
    use Section::{
        Appearance, Browser, Capabilities, Defaults, Editor, Effort, Logs, Mcp, Permissions,
        Profiles, Providers, WebSearch,
    };
    let mut all = vec![
        Setting::new(
            Providers,
            "Providers",
            "The providers lulu talks to: add, edit or remove one",
        )
        .listed(nothing),
        Setting::new(Providers, "Name", "")
            .row("provider-name")
            .typed("p.name"),
        Setting::new(Providers, "Protocol", "").row("provider-protocol-field"),
        Setting::new(Providers, "Base URL", "")
            .row("provider-url")
            .typed("p.url"),
        Setting::new(Providers, "API key", "")
            .row("provider-key")
            .typed("p.key"),
        Setting::new(Providers, "API key variable", "")
            .row("provider-env")
            .typed("p.env"),
        Setting::new(Providers, "Strict tool calls", STRICT_DETAIL).row("provider-strict"),
        Setting::new(Providers, "Engine", "").row("provider-engine-field"),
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
        Setting::new(Effort, THINKING_GROUP, REASONING_NOTE).row(kit::heading_id(THINKING_GROUP)),
        Setting::new(Effort, EFFORT_GROUP, REASONING_NOTE).row(kit::heading_id(EFFORT_GROUP)),
        Setting::new(
            Permissions,
            "Mode",
            "What lulu asks before a write or a command",
        )
        .row(("permission", Mode::ALL[0] as usize))
        .listed(|values| values.mode.clone()),
        Setting::new(Profiles, "Profile", "Which convention files lulu reads")
            .row(("profile", Profile::ALL[0] as usize))
            .listed(|values| values.profile.clone()),
        Setting::new(Capabilities, "Capabilities", "Turn capabilities on or off").listed(nothing),
        Setting::new(Mcp, "Servers", "Servers whose tools lulu may call").listed(nothing),
    ];
    all.extend(mcp_form_rows());
    all.extend([
        Setting::new(
            WebSearch,
            "Provider",
            "The provider it uses and each one's key",
        )
        .row(("web-search-provider", 0usize))
        .listed(nothing),
        Setting::new(
            Browser,
            browser::TITLE,
            "Headless, window size, Chrome path",
        )
        .listed(nothing),
        Setting::new(
            Browser,
            browser::HEADLESS.label,
            browser::HEADLESS_DESCRIPTION,
        )
        .row("browser-headless"),
        Setting::new(Browser, browser::WINDOW.label, browser::WINDOW_DETAIL)
            .row("browser-window")
            .typed("i.browser.window"),
        Setting::new(Browser, browser::CHROME.label, "")
            .row("browser-chrome")
            .typed("i.browser.chrome"),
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
        Setting::new(Appearance, "Theme", "Dark, light, or follow the system")
            .row(kit::heading_id("Theme"))
            .listed(nothing),
        Setting::new(Logs, "Files", "The daily log files and span export").listed(nothing),
        Setting::new(Logs, logs::LOGGING.label, logs::logging_description(home))
            .row("logs-logging"),
        Setting::new(Logs, "Log files", "").row("logs-folder"),
        Setting::new(Logs, logs::LEVEL_GROUP, "").row(kit::heading_id(logs::LEVEL_GROUP)),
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
/// labels and notes are the form's own.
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
    let mut rows: Vec<Setting> = Vec::new();
    for form in ["stdio", "http"]
        .into_iter()
        .filter_map(|id| mcp_config::server_form(&config, id))
    {
        for (at, field) in form.fields.iter().enumerate() {
            let named = |name: String| Setting::new(Section::Mcp, name, field.detail.clone());
            let setting = match &field.kind {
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
                ServerFormKind::Delete { .. } => continue,
            };
            let same = |other: &Setting| match (&other.show.place, &setting.show.place) {
                (Place::Row(a), Place::Row(b)) => a.id == b.id && other.name == setting.name,
                _ => false,
            };
            if !rows.iter().any(same) {
                rows.push(setting);
            }
        }
    }
    rows
}

/// Each provider, by name: its form.
fn provider_rows(config: &Config) -> impl Iterator<Item = Setting> {
    provider_summaries(config).into_iter().map(|provider| {
        Setting::new(
            Section::Providers,
            provider.name.to_string(),
            provider.key_words(),
        )
        .at(Place::Provider(provider.name))
    })
}

/// Each MCP server, by name: its form.
fn server_rows(global: &Config) -> impl Iterator<Item = Setting> + '_ {
    mcp_config::server_ids(global).into_iter().map(|id| {
        let state = mcp_config::server_state(&id, None, global);
        Setting::new(Section::Mcp, id.clone(), state.describe()).at(Place::Server(id))
    })
}

/// Each capability the Capabilities page lists, by name and description, and
/// each slot with alternatives (Web search) as its row says it. The row's id
/// is where the page puts it, among all the nodes.
fn capability_rows(config: &Config, registry: &Registry) -> Vec<Setting> {
    let mut rows = Vec::new();
    for (at, node) in build_rows(config, registry).iter().enumerate() {
        let (name, description) = match node {
            Node::Group { label, .. } => (label.clone(), SLOT_DESCRIPTION.to_string()),
            Node::Capability { level: 0, cap } => (cap.name.clone(), cap.description.clone()),
            // A slot's members are on the Web search page.
            Node::Capability { .. } => continue,
        };
        rows.push(Setting::new(Section::Capabilities, name, description).row(("capability", at)));
    }
    rows
}

/// Each Web search member, by name, with what its row says.
fn member_rows(config: &Config, registry: &Registry) -> Vec<Setting> {
    let (members, _) = slot_members(config, registry, WEB_SEARCH);
    members
        .into_iter()
        .enumerate()
        .map(|(at, member)| {
            Setting::new(
                Section::WebSearch,
                member.name,
                format!("{}  ·  {}", member.description, member.key.words()),
            )
            .row(("web-search-provider", at))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_section_has_a_headline_row_the_palette_lists() {
        let headlines: Vec<Section> = statics("~/.lulu")
            .into_iter()
            .filter(|setting| setting.listed.is_some())
            .map(|setting| setting.section)
            .collect();
        assert_eq!(headlines, Section::ALL, "one for each section, in order");
    }

    #[test]
    fn a_row_with_a_text_box_names_a_key_the_pages_use() {
        let keys: Vec<String> = statics("~/.lulu")
            .into_iter()
            .filter_map(|setting| match setting.show.place {
                Place::Row(spot) => spot.field,
                _ => None,
            })
            .collect();
        for key in &keys {
            let (page, _) = key.split_once('.').unwrap();
            assert!(["p", "a", "i"].contains(&page), "{key}");
        }
        assert!(keys.contains(&"i.mcp.primary".to_string()));
    }

    #[test]
    fn the_mcp_form_adds_the_fields_of_each_transport_once() {
        let names: Vec<String> = mcp_form_rows()
            .into_iter()
            .map(|setting| setting.name)
            .collect();
        for name in [
            "Name",
            "Command",
            "URL",
            "Args",
            "Bearer token",
            "Trusted",
            "Startup timeout (seconds)",
        ] {
            assert_eq!(
                names.iter().filter(|each| *each == name).count(),
                1,
                "{name}: {names:?}"
            );
        }
    }
}
