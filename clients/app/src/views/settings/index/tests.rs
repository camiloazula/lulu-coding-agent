//! The settings index's tests: each section's rows, and rows listed only where drawn.

use std::collections::HashMap;

use agent::choices::{EFFORT_GROUP, THINKING_GROUP};
use agent::config::schema::CapabilityEntry;
use agent::mcp_config::{CONFIG_SERVERS, HTTP, MCP_CAPABILITY, STDIO};

use super::statics::mcp_form_rows;
use super::*;

#[test]
fn every_section_has_a_headline_row_the_palette_lists() {
    let headlines: Vec<NavSection> = statics("~/.lulu")
        .into_iter()
        .filter(|setting| setting.listed.is_some())
        .map(|setting| setting.section)
        .collect();
    assert_eq!(headlines, NavSection::ALL, "one for each section, in order");
}

#[test]
fn a_row_with_a_text_box_names_a_key_the_pages_use() {
    let keys: Vec<String> = statics("~/.lulu")
        .into_iter()
        .filter_map(|setting| match setting.show.place {
            SettingsTarget::Row(spot) => spot.field,
            _ => None,
        })
        .collect();
    for key in &keys {
        let (page, _) = key.split_once('.').unwrap();
        assert!(["p", "m", "a", "i", "s"].contains(&page), "{key}");
    }
    assert!(keys.contains(&"i.mcp.primary".to_string()));
}

fn rows_named(all: &[Setting], name: &str) -> Vec<PageRow> {
    all.iter()
        .filter(|setting| setting.name == name)
        .filter_map(|setting| match &setting.show.place {
            SettingsTarget::Row(spot) => Some(spot.clone()),
            _ => None,
        })
        .collect()
}

fn provider(protocol: BackendProtocol) -> agent::config::schema::ProviderConfig {
    agent::config::schema::ProviderConfig {
        protocol: Some(protocol),
        ..Default::default()
    }
}

fn server(transport: &str) -> serde_json::Value {
    serde_json::json!({ "transport": transport })
}

fn with_servers(servers: &[(&str, &str)]) -> Config {
    let map: serde_json::Map<String, serde_json::Value> = servers
        .iter()
        .map(|(id, transport)| ((*id).to_string(), server(transport)))
        .collect();
    let mut config = Config::default();
    config.capabilities.insert(
        MCP_CAPABILITY.to_string(),
        CapabilityEntry {
            enabled: true,
            configurations: HashMap::from([(
                CONFIG_SERVERS.to_string(),
                serde_json::Value::Object(map),
            )]),
        },
    );
    config
}

#[test]
fn a_servers_field_is_listed_only_for_a_transport_the_config_holds() {
    let stdio = with_servers(&[("local", STDIO)]);
    let all = settings(
        IndexSources {
            cfg: &stdio,
            global_cfg: &stdio,
            registry: None,
            skills: &skills::FoundSkills::default(),
            plugins: &plugins::FoundPlugins::default(),
            home: "~/.lulu",
        },
        FrontSession::default(),
    );
    assert!(
        rows_named(&all, "Headers").is_empty(),
        "no HTTP server draws it"
    );
    assert!(rows_named(&all, "URL").is_empty());
    let env = rows_named(&all, "Env");
    assert_eq!(env.len(), 1);
    assert_eq!(env[0].needs, Needs::Server(Some(STDIO)));
    let name = rows_named(&all, "Name")
        .into_iter()
        .find(|spot| spot.id == "mcp.name".into());
    assert_eq!(
        name.unwrap().needs,
        Needs::Server(None),
        "any server draws it"
    );

    let both = with_servers(&[("local", STDIO), ("web", HTTP)]);
    let all = settings(
        IndexSources {
            cfg: &both,
            global_cfg: &both,
            registry: None,
            skills: &skills::FoundSkills::default(),
            plugins: &plugins::FoundPlugins::default(),
            home: "~/.lulu",
        },
        FrontSession::default(),
    );
    let headers = rows_named(&all, "Headers");
    assert_eq!(headers.len(), 1);
    assert_eq!(headers[0].needs, Needs::Server(Some(HTTP)));
    assert_eq!(
        headers[0].id,
        rows_named(&all, "Env")[0].id,
        "the id is shared"
    );

    let none = Config::default();
    let all = settings(
        IndexSources {
            cfg: &none,
            global_cfg: &none,
            registry: None,
            skills: &skills::FoundSkills::default(),
            plugins: &plugins::FoundPlugins::default(),
            home: "~/.lulu",
        },
        FrontSession::default(),
    );
    assert!(
        rows_named(&all, "Env").is_empty()
            && rows_named(&all, "Name")
                .iter()
                .all(|spot| spot.id != "mcp.name".into())
    );
}

#[test]
fn a_providers_rows_are_listed_only_where_a_form_draws_them() {
    let none = Config::default();
    assert!(rows_named(
        &settings(
            IndexSources {
                cfg: &none,
                global_cfg: &none,
                registry: None,
                skills: &skills::FoundSkills::default(),
                plugins: &plugins::FoundPlugins::default(),
                home: "~/.lulu",
            },
            FrontSession::default(),
        ),
        "API key"
    )
    .is_empty());
    let mut config = Config::default();
    config.add_provider(
        ProviderName::new("claude").unwrap(),
        provider(BackendProtocol::Anthropic),
    );
    let all = settings(
        IndexSources {
            cfg: &config,
            global_cfg: &config,
            registry: None,
            skills: &skills::FoundSkills::default(),
            plugins: &plugins::FoundPlugins::default(),
            home: "~/.lulu",
        },
        FrontSession::default(),
    );
    assert_eq!(rows_named(&all, "API key").len(), 1);
    assert!(
        rows_named(&all, "Strict tool calls").is_empty(),
        "only an OpenAI-protocol provider draws it"
    );
    config.add_provider(
        ProviderName::new("local").unwrap(),
        provider(BackendProtocol::OpenAi),
    );
    let all = settings(
        IndexSources {
            cfg: &config,
            global_cfg: &config,
            registry: None,
            skills: &skills::FoundSkills::default(),
            plugins: &plugins::FoundPlugins::default(),
            home: "~/.lulu",
        },
        FrontSession::default(),
    );
    let strict = rows_named(&all, "Strict tool calls");
    assert_eq!(strict.len(), 1);
    assert_eq!(strict[0].needs, Needs::Provider { openai: true });
}

#[test]
fn a_new_providers_draft_leaves_out_what_would_replace_it_or_it_does_not_draw() {
    let mut config = Config::default();
    config.add_provider(
        ProviderName::new("local").unwrap(),
        provider(BackendProtocol::OpenAi),
    );
    let held = |openai: bool| {
        let mut all = settings(
            IndexSources {
                cfg: &config,
                global_cfg: &config,
                registry: None,
                skills: &skills::FoundSkills::default(),
                plugins: &plugins::FoundPlugins::default(),
                home: "~/.lulu",
            },
            FrontSession::default(),
        );
        over_draft(&mut all, openai);
        all
    };
    for openai in [false, true] {
        let all = held(openai);
        assert!(
            all.iter()
                .all(|setting| !matches!(setting.show.place, SettingsTarget::Provider(_))),
            "a provider's own row would replace the draft"
        );
        assert_eq!(rows_named(&all, "API key").len(), 1, "the draft draws it");
    }
    assert!(rows_named(&held(false), "Strict tool calls").is_empty());
    assert_eq!(rows_named(&held(true), "Strict tool calls").len(), 1);
}

#[test]
fn the_effort_groups_are_listed_only_for_a_model_that_has_them() {
    let none = Config::default();
    let all = settings(
        IndexSources {
            cfg: &none,
            global_cfg: &none,
            registry: None,
            skills: &skills::FoundSkills::default(),
            plugins: &plugins::FoundPlugins::default(),
            home: "~/.lulu",
        },
        FrontSession::default(),
    );
    assert!(rows_named(&all, THINKING_GROUP).is_empty());
    assert!(rows_named(&all, EFFORT_GROUP).is_empty());
    assert!(
        all.iter().any(|setting| setting.name == "Reasoning"),
        "the section's headline stays"
    );
}

#[test]
fn the_context_pages_rows_are_listed_only_where_they_are_drawn() {
    let found = |cfg: &Config, front: FrontSession| {
        settings(
            IndexSources {
                cfg,
                global_cfg: cfg,
                registry: None,
                skills: &skills::FoundSkills::default(),
                plugins: &plugins::FoundPlugins::default(),
                home: "~/.lulu",
            },
            front,
        )
    };
    let in_front = |model| FrontSession {
        session: true,
        model,
    };
    let limits = ["Context window", "Reply room", "Thinking budget"];
    let none = Config::default();
    let all = found(&none, in_front(false));
    assert!(
        all.iter().any(|setting| setting.name == "Context"),
        "the section's headline stays"
    );
    for name in limits {
        assert!(
            rows_named(&all, name).is_empty(),
            "{name}: no model to set them for"
        );
    }
    let config = Config {
        model: Some("local:m".parse().unwrap()),
        ..Config::default()
    };
    let all = found(&config, FrontSession::default());
    for name in limits {
        assert_eq!(rows_named(&all, name).len(), 1, "{name}");
    }
    // A session's own model counts, though the config names none.
    let all_for_a_session_model = found(&none, in_front(true));
    for name in limits {
        assert_eq!(
            rows_named(&all_for_a_session_model, name).len(),
            1,
            "{name}"
        );
    }
    assert!(
        rows_named(&all, "Compact the conversation").is_empty(),
        "it is drawn for a session only"
    );
    let spot = &rows_named(&found(&config, in_front(true)), "Compact the conversation")[0];
    assert_eq!(spot.needs, Needs::Session);
    let window = &rows_named(&all, "Context window")[0];
    assert_eq!(window.field.as_deref(), Some("m.context-window"));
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
/// The Skills page's Add folder row is found by its label and its words
/// and stands before Reload, and each folder the page lists is a row by
/// its path, whatever its kind.
#[test]
fn the_skills_pages_add_folder_row_and_folder_rows_are_listed() {
    use capability_skills::sheet::FolderRow;
    use capability_skills::Folder;

    let none = Config::default();
    let found = skills::FoundSkills {
        folders: vec![
            FolderRow {
                label: "~/.lulu/skills".to_string(),
                count: 0,
                exists: true,
                on: true,
                folder: Folder::Lulu,
                key: None,
            },
            FolderRow {
                label: "~/shared".to_string(),
                count: 2,
                exists: true,
                on: true,
                folder: Folder::Added,
                key: Some("~/shared".to_string()),
            },
        ],
        ..skills::FoundSkills::default()
    };
    let all = settings(
        IndexSources {
            cfg: &none,
            global_cfg: &none,
            registry: None,
            skills: &found,
            plugins: &plugins::FoundPlugins::default(),
            home: "~/.lulu",
        },
        FrontSession::default(),
    );
    let add = rows_named(&all, skills::ADD_FOLDER_LABEL);
    assert_eq!(add.len(), 1);
    assert_eq!(add[0].id, skills::ADD_FOLDER_ID.into());
    assert_eq!(add[0].field, None, "a button, not a text box");
    let at = |name: &str| all.iter().position(|setting| setting.name == name).unwrap();
    assert!(
        at(skills::ADD_FOLDER_LABEL) < at(capability_skills::sheet::RELOAD_LABEL),
        "Add folder stands before Reload"
    );
    assert_eq!(
        rows_named(&all, "~/shared")[0].id,
        (skills::FOLDER_ID, 1usize).into()
    );
    assert_eq!(
        rows_named(&all, "~/.lulu/skills")[0].id,
        (skills::FOLDER_ID, 0usize).into()
    );
}
