//! The rows every Settings page draws whatever the config holds, one
//! function for each group of the sections, in the sections' order.

use std::collections::HashMap;

use agent::choices::{EFFORT_DESCRIPTION, EFFORT_GROUP, THINKING_DESCRIPTION, THINKING_GROUP};
use agent::commands::security::{GUARDS_GROUP, KEYS_GROUP, PROTECTED_GROUP};
use agent::config::schema::CapabilityEntry;
use agent::config::Profile;
use agent::mcp_config::{
    self, ServerFormKind, CONFIG_SERVERS, HTTP, MCP_CAPABILITY, SECONDS_UNIT, STDIO,
};
use agent::provider_form::STRICT_DETAIL;
use agent::settings_fields::logs;
use agent::Config;
use capability_permission::Mode;

use super::{nothing, Needs, Setting, SettingsTarget};
use crate::nav_sections::NavSection;
use crate::views::settings::{app_prefs, appearance, context, kit, mcp_servers, plugins, skills};

/// The Model group's rows: Providers, Defaults, Effort and Context.
pub(super) fn model_rows() -> Vec<Setting> {
    use NavSection::{Context, Defaults, Effort, Providers};
    let any_provider = Needs::Provider { openai: false };
    let mut rows = vec![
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
    rows.extend(context::LIMITS.into_iter().map(|limit| {
        Setting::new(Context, limit.field.label(), limit.field.detail())
            .row(limit.id)
            .typed(limit.key)
            .needing(Needs::Model)
    }));
    rows
}

/// The Agent group's rows: Permissions, Security, Profiles, Capabilities,
/// Skills and Plugins.
pub(super) fn agent_rows() -> Vec<Setting> {
    use NavSection::{Capabilities, Permissions, Plugins, Profiles, Security, Skills};
    vec![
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
    ]
}

/// The Integrations group's rows: MCP servers, with a server form's
/// fields, and Web search.
pub(super) fn integration_rows() -> Vec<Setting> {
    use NavSection::{Mcp, WebSearch};
    let mut rows =
        vec![Setting::new(Mcp, "Servers", "Servers whose tools lulu may call").listed(nothing)];
    rows.extend(mcp_form_rows());
    rows.push(
        Setting::new(
            WebSearch,
            "Search plugin",
            "Which plugin serves web search, and its key",
        )
        .listed(nothing),
    );
    rows
}

/// The App group's rows: Editor, Appearance and Logs, whose logging line
/// names the folder under `home`.
pub(super) fn app_rows(home: &str) -> Vec<Setting> {
    use NavSection::{Appearance, Editor, Logs};
    vec![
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
    ]
}

/// The fields of an MCP server's form, read from the SDK's form of a stdio
/// and of an HTTP server (the two differ in some of their fields), so that the
/// labels and notes are the form's own. A field both forms have under one name
/// is any server's; one only a transport's form has (Command, Headers) is that
/// transport's, for its id (`mcp.primary`, `mcp.map`) is the same in both.
pub(super) fn mcp_form_rows() -> Vec<Setting> {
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
                        .row(mcp_servers::mcp_key(*typed))
                        .typed(format!("i.{}", mcp_servers::mcp_key(*typed))),
                    ServerFormKind::Seconds { field: typed, .. } => {
                        named(format!("{} ({SECONDS_UNIT})", field.label))
                            .row(mcp_servers::mcp_key(*typed))
                            .typed(format!("i.{}", mcp_servers::mcp_key(*typed)))
                    }
                    ServerFormKind::Transport { .. } => {
                        named(field.label.clone()).row(("mcp-transport", at))
                    }
                    ServerFormKind::Trusted { .. } => {
                        named(field.label.clone()).row(mcp_servers::MCP_TRUSTED)
                    }
                    ServerFormKind::Delete { .. } => return None,
                })
            })
            .collect()
    };
    let (stdio, http) = (of(STDIO), of(HTTP));
    let same = |first: &Setting, second: &Setting| match (&first.show.place, &second.show.place) {
        (SettingsTarget::Row(first_spot), SettingsTarget::Row(second_spot)) => {
            first_spot.id == second_spot.id && first.name == second.name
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
