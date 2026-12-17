//! The palette's tests: what it lists, its groups, the slash, queries and the index.
use super::*;
use crate::catalog::SkillRow;
use crate::views::settings::index;

/// The sheet's index with no provider, server or capability of the
/// config's own.
fn settings() -> Vec<Setting> {
    index::settings(
        index::IndexSources {
            cfg: &agent::Config::default(),
            global_cfg: &agent::Config::default(),
            registry: None,
            skills: &crate::views::settings::skills::FoundSkills::default(),
            plugins: &crate::views::settings::plugins::FoundPlugins::default(),
            home: "~/.lulu",
        },
        index::FrontSession::default(),
    )
}

fn session(id: &str, cwd: &str, title: &str, turns: usize) -> SessionMeta {
    SessionMeta {
        id: id.to_string(),
        timestamp: "2026-10-17T10:00:00Z".to_string(),
        model: String::new(),
        cwd: cwd.to_string(),
        turns,
        title: Some(title.to_string()),
        archived: false,
        pinned: None,
    }
}

fn board() -> Vec<PaletteEntry> {
    let catalog = Catalog {
        skills: vec![
            SkillRow {
                name: "release-model".to_string(),
                description: "Take a project to a public release".to_string(),
                aliases: Vec::new(),
                usage: None,
            },
            SkillRow {
                name: "debug".to_string(),
                description: "Find a fault".to_string(),
                aliases: Vec::new(),
                usage: None,
            },
        ],
        tools: Vec::new(),
    };
    let values = SettingValues {
        model: "nemotron-3.5-lightning".to_string(),
        mode: "manual".to_string(),
        reasoning: "Effort: low".to_string(),
        profile: "default".to_string(),
    };
    let sessions = [
        session("a", "/w/lulu-coding-agent", "Chips take syn_* colours", 14),
        session("b", "/w/coco-mcp-inspector", "Refactor the bridge", 8),
        session("c", "/w/x", "Long paste as a chip", 3),
    ];
    entries(&catalog, &values, &settings(), &sessions, None)
}

/// What the transcripts hold: the memory capability's search answers it.
fn quotes() -> HashMap<String, String> {
    HashMap::from([(
        "b".to_string(),
        "…we should move the runtime to its own thread…".to_string(),
    )])
}

fn labels(rows: &[PaletteRow], group: PaletteGroup) -> Vec<&str> {
    rows.iter()
        .filter(|row| row.group == group)
        .map(|row| row.label.as_str())
        .collect()
}

fn ago(id: &str) -> String {
    format!("when {id}")
}

fn find(query: &str, scope: PaletteScope) -> (Vec<PaletteRow>, usize) {
    matching(&board(), query, scope, ago, &quotes())
}

/// The Palette board: `mo` lists `/mode` and `/model` with their keys,
/// settings that hold it, a skill, and the sessions whose text does.
#[test]
fn mo_lists_what_the_palette_board_shows() {
    let (rows, focus) = find("mo", PaletteScope::Everything);
    // Both start with `mo`, so the table's order (alphabetical) decides,
    // as it does in the terminal's palette; the board lists `/model`
    // first (see app.md §9.13).
    assert_eq!(rows[focus].label, "/mode", "the first row has the focus");
    let commands = labels(&rows, PaletteGroup::Commands);
    assert_eq!(&commands[..2], ["/mode", "/model"]);
    let mode = rows.iter().find(|row| row.label == "/mode").unwrap();
    assert_eq!(mode.key.as_deref(), Some("⇧⇥"));
    assert!(
        mode.description.ends_with("· alias: /permissions"),
        "{}",
        mode.description
    );
    assert_eq!(
        rows.iter().find(|row| row.label == "/model").unwrap().hits,
        [0, 1, 2],
        "the slash is marked with what was typed"
    );
    let settings = labels(&rows, PaletteGroup::Settings);
    assert_eq!(settings, ["Defaults › Model", "Permissions › Mode"]);
    assert_eq!(
        rows.iter()
            .find(|row| row.label == "Permissions › Mode")
            .unwrap()
            .value,
        "manual"
    );
    assert_eq!(labels(&rows, PaletteGroup::Skills), ["/release-model"]);
    let sessions = labels(&rows, PaletteGroup::Sessions);
    assert_eq!(sessions, ["Refactor the bridge"], "{sessions:?}");
    let bridge = rows
        .iter()
        .find(|row| row.group == PaletteGroup::Sessions)
        .unwrap();
    assert!(
        bridge
            .description
            .starts_with("coco-mcp-inspector · 8 turns · \"…we should move"),
        "{}",
        bridge.description
    );
    assert_eq!(bridge.value, "when b");
}

#[test]
fn groups_keep_their_order_and_a_name_typed_whole_takes_the_focus() {
    let (rows, focus) = find("", PaletteScope::Everything);
    let order: Vec<PaletteGroup> =
        rows.iter()
            .map(|row| row.group)
            .fold(Vec::new(), |mut groups, group| {
                if groups.last() != Some(&group) {
                    groups.push(group);
                }
                groups
            });
    assert_eq!(order, PaletteGroup::ALL);
    assert_eq!(focus, 0);
    let (rows, focus) = find("profile", PaletteScope::Everything);
    assert_eq!(rows[focus].label, "/profile");
    let (rows, focus) = find("/mode", PaletteScope::Everything);
    assert_eq!(rows[focus].label, "/mode", "the exact name beats /model");
    let (rows, focus) = find("permissions", PaletteScope::Everything);
    assert_eq!(rows[focus].label, "/mode", "an alias names it exactly");
}

#[test]
fn the_slash_lists_only_commands_and_skills_and_a_session_shows_five_when_empty() {
    let (rows, _) = find("re", PaletteScope::Commands);
    assert!(rows
        .iter()
        .all(|row| matches!(row.group, PaletteGroup::Commands | PaletteGroup::Skills)));
    assert!(rows.iter().any(|row| row.label == "/resume"));
    let many: Vec<SessionMeta> = (0..9)
        .map(|n| session(&format!("s{n}"), "/w", &format!("t{n}"), 1))
        .collect();
    let entries = entries(
        &Catalog::default(),
        &SettingValues::default(),
        &settings(),
        &many,
        None,
    );
    let (rows, _) = matching(&entries, "", PaletteScope::Everything, ago, &HashMap::new());
    assert_eq!(labels(&rows, PaletteGroup::Sessions).len(), RECENT_SESSIONS);
}

#[test]
fn an_archived_session_is_left_out_of_the_list_and_found_and_marked_by_a_query() {
    let mut away = session("z", "/w/lulu", "Plan the archive", 4);
    away.archived = true;
    let kept = session("y", "/w/lulu", "Plan the sidebar", 2);
    let entries = entries(
        &Catalog::default(),
        &SettingValues::default(),
        &settings(),
        &[away, kept],
        None,
    );
    let (rows, _) = matching(&entries, "", PaletteScope::Everything, ago, &HashMap::new());
    assert_eq!(labels(&rows, PaletteGroup::Sessions), ["Plan the sidebar"]);
    let (rows, _) = matching(
        &entries,
        "plan",
        PaletteScope::Everything,
        ago,
        &HashMap::new(),
    );
    assert_eq!(
        labels(&rows, PaletteGroup::Sessions),
        ["Plan the archive", "Plan the sidebar"]
    );
    let values: Vec<_> = rows
        .iter()
        .filter(|row| row.group == PaletteGroup::Sessions)
        .map(|row| row.value.as_str())
        .collect();
    assert_eq!(
        values,
        ["when z · archived", "when y"],
        "marked, the other not"
    );
}

/// The session in front is pinned or unpinned from the palette once it
/// is saved: the one row that applies, and none before.
#[test]
fn the_session_in_front_is_pinned_and_unpinned_from_the_palette() {
    let sessions = [session("q", "/w/lulu", "Plain one", 2)];
    let acts = |front: Option<bool>| -> Vec<Act> {
        entries(
            &Catalog::default(),
            &SettingValues::default(),
            &settings(),
            &sessions,
            front,
        )
        .into_iter()
        .filter_map(|entry| match entry.target {
            PaletteTarget::Act(act @ (Act::PinSession | Act::UnpinSession)) => Some(act),
            _ => None,
        })
        .collect()
    };
    assert_eq!(acts(Some(false)), [Act::PinSession]);
    assert_eq!(acts(Some(true)), [Act::UnpinSession]);
    assert!(acts(None).is_empty(), "nothing saved to pin");
    let entries = entries(
        &Catalog::default(),
        &SettingValues::default(),
        &settings(),
        &sessions,
        Some(false),
    );
    let (rows, _) = matching(
        &entries,
        "pin",
        PaletteScope::Everything,
        ago,
        &HashMap::new(),
    );
    assert!(labels(&rows, PaletteGroup::Settings).contains(&"Sessions › Pin session"));
    let (rows, _) = matching(
        &entries,
        "project",
        PaletteScope::Everything,
        ago,
        &HashMap::new(),
    );
    let found = labels(&rows, PaletteGroup::Settings);
    assert!(found.contains(&"Sessions › Create project"), "{found:?}");
    assert!(found.contains(&"Sessions › Edit project"), "{found:?}");
}

#[test]
fn the_sidebars_views_are_in_the_settings_group() {
    let (rows, _) = find("sidebar", PaletteScope::Everything);
    let views: Vec<_> = rows
        .iter()
        .filter(|row| matches!(row.target, PaletteTarget::View(_)))
        .map(|row| (row.label.as_str(), row.group))
        .collect();
    assert_eq!(
        views,
        [
            ("Sidebar › By project", PaletteGroup::Settings),
            ("Sidebar › By time", PaletteGroup::Settings),
            ("Sidebar › Archived", PaletteGroup::Settings)
        ]
    );
    let (rows, _) = find("sidebar by time", PaletteScope::Everything);
    assert!(rows
        .iter()
        .any(|row| row.target == PaletteTarget::View(SidebarList::Time)));
    let (rows, _) = find("sidebar archived", PaletteScope::Everything);
    assert!(rows
        .iter()
        .any(|row| row.target == PaletteTarget::View(SidebarList::Archived)));
}

#[test]
fn tab_completes_a_command_or_skill_with_its_slash_and_a_space() {
    let (rows, _) = find("deb", PaletteScope::Everything);
    let debug = rows.iter().find(|row| row.label == "/debug").unwrap();
    assert_eq!(debug.completes.as_deref(), Some("/debug "));
    let setting = find("Permissions", PaletteScope::Everything)
        .0
        .into_iter()
        .find(|row| row.group == PaletteGroup::Settings)
        .unwrap();
    assert_eq!(setting.completes, None);
}

#[test]
fn a_description_word_finds_a_command_under_the_palette_but_not_under_the_slash() {
    // `/context` is found by a word of its description (`usage`) under
    // the palette only; `/expand` is the terminal's, so nothing lists it.
    let by_word = |scope| {
        find("usage", scope)
            .0
            .iter()
            .any(|row| row.label == "/context")
    };
    assert!(by_word(PaletteScope::Everything));
    assert!(!by_word(PaletteScope::Commands));
    assert!(!find("detail", PaletteScope::Everything)
        .0
        .iter()
        .any(|row| row.label == "/expand"));
}

#[test]
fn the_rest_of_the_sheets_index_is_found_by_a_query_and_never_listed_by_an_empty_one() {
    let (rows, _) = find("", PaletteScope::Everything);
    let listed = labels(&rows, PaletteGroup::Settings);
    assert!(listed.contains(&"Appearance › Theme"), "{listed:?}");
    assert!(
        !listed.iter().any(|label| label.ends_with("› Sound")),
        "the palette does not grow a long list: {listed:?}"
    );
    // Held whole in a row's `NavSection › Name`, a tail row is found, and
    // marked; letters apart do not list the tail.
    let (rows, _) = find("sound", PaletteScope::Everything);
    let sound = rows
        .iter()
        .find(|row| row.label == "Editor and notifications › Sound")
        .expect("Sound is found");
    assert_eq!(sound.hits.len(), 5);
    assert!(
        matches!(&sound.target, PaletteTarget::Setting(show) if show.section == Some(NavSection::Editor))
    );
    // A provider form's field is a row only where there is a provider
    // whose form draws it.
    let (rows, _) = find("api key", PaletteScope::Everything);
    assert!(!labels(&rows, PaletteGroup::Settings).contains(&"Providers › API key"));
    let mut config = agent::Config::default();
    config.add_provider(
        agent::ProviderName::new("local").unwrap(),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            ..Default::default()
        },
    );
    let with_provider = entries(
        &Catalog::default(),
        &SettingValues::default(),
        &index::settings(
            index::IndexSources {
                cfg: &config,
                global_cfg: &config,
                registry: None,
                skills: &crate::views::settings::skills::FoundSkills::default(),
                plugins: &crate::views::settings::plugins::FoundPlugins::default(),
                home: "~/.lulu",
            },
            index::FrontSession::default(),
        ),
        &[],
        None,
    );
    let (rows, _) = matching(
        &with_provider,
        "api key",
        PaletteScope::Everything,
        ago,
        &quotes(),
    );
    assert!(labels(&rows, PaletteGroup::Settings).contains(&"Providers › API key"));
    let (rows, _) = find("sd", PaletteScope::Everything);
    assert!(!labels(&rows, PaletteGroup::Settings).contains(&"Editor and notifications › Sound"));
}

#[test]
fn a_row_with_a_short_name_is_found_by_its_whole_name() {
    let mut config = agent::Config::default();
    config.capabilities.insert(
        agent::mcp_config::MCP_CAPABILITY.to_string(),
        agent::config::schema::CapabilityEntry {
            enabled: true,
            configurations: HashMap::from([(
                agent::mcp_config::CONFIG_SERVERS.to_string(),
                serde_json::json!({ "gh": { "transport": agent::mcp_config::STDIO } }),
            )]),
        },
    );
    let entries = entries(
        &Catalog::default(),
        &SettingValues::default(),
        &index::settings(
            index::IndexSources {
                cfg: &config,
                global_cfg: &config,
                registry: None,
                skills: &crate::views::settings::skills::FoundSkills::default(),
                plugins: &crate::views::settings::plugins::FoundPlugins::default(),
                home: "~/.lulu",
            },
            index::FrontSession::default(),
        ),
        &[],
        None,
    );
    let found = |query: &str| {
        let (rows, _) = matching(&entries, query, PaletteScope::Everything, ago, &quotes());
        rows.into_iter()
            .filter(|row| matches!(row.target, PaletteTarget::Setting(_)))
            .map(|row| row.label)
            .collect::<Vec<_>>()
    };
    assert!(
        found("gh").iter().any(|label| label.ends_with("› gh")),
        "{:?}",
        found("gh")
    );
    assert!(found("GH ").iter().any(|label| label.ends_with("› gh")));
    for query in ["e", "pr"] {
        assert!(
            found(query).iter().all(|label| !label.ends_with("› gh")),
            "`{query}` lists a tail row"
        );
    }
    assert!(
        found("g").iter().all(|label| !label.ends_with("› gh")),
        "a part of the name is still under the floor"
    );
}

#[test]
fn a_short_query_lists_none_of_the_tail_and_the_sessions_stay_in_view() {
    let (rows, _) = find("", PaletteScope::Everything);
    let headlines: Vec<String> = labels(&rows, PaletteGroup::Settings)
        .into_iter()
        .map(str::to_string)
        .collect();
    for query in ["e", "pr", "lo"] {
        let (rows, _) = find(query, PaletteScope::Everything);
        let settings: Vec<&str> = rows
            .iter()
            .filter(|row| matches!(row.target, PaletteTarget::Setting(_)))
            .map(|row| row.label.as_str())
            .collect();
        assert!(
            settings
                .iter()
                .all(|label| headlines.iter().any(|headline| headline == label)),
            "`{query}` lists a row of the tail: {settings:?}"
        );
    }
    let (rows, _) = find("e", PaletteScope::Everything);
    assert!(
        labels(&rows, PaletteGroup::Sessions).len() >= 2,
        "the sessions are listed, not pushed out by the index"
    );
    // A section's name does not list its rows; a row's own name does, at
    // the start of a word.
    let (rows, _) = find("telemetry", PaletteScope::Everything);
    let settings = labels(&rows, PaletteGroup::Settings);
    assert!(
        !settings.contains(&"Logs and telemetry › Endpoint"),
        "`telemetry` is a section's word, not the row's: {settings:?}"
    );
    let (rows, _) = find("log", PaletteScope::Everything);
    let settings = labels(&rows, PaletteGroup::Settings);
    assert!(
        settings.contains(&"Logs and telemetry › Log files"),
        "{settings:?}"
    );
    assert!(
        !settings.contains(&"Logs and telemetry › Endpoint"),
        "{settings:?}"
    );
    let (rows, _) = find("sound", PaletteScope::Everything);
    assert!(labels(&rows, PaletteGroup::Settings).contains(&"Editor and notifications › Sound"));
    let (rows, _) = find("files", PaletteScope::Everything);
    assert!(
        labels(&rows, PaletteGroup::Settings).contains(&"Logs and telemetry › Log files"),
        "a later word of the name starts a word"
    );
}

#[test]
fn the_settings_sheets_search_lists_the_palettes_setting_rows_by_section() {
    assert!(
        find_settings(&settings(), "  ").is_empty(),
        "nothing typed, nothing listed"
    );
    // A row is found by its name: the palette's rules, so `mode` holds
    // in `Model` too.
    let hits = find_settings(&settings(), "mode");
    let found: Vec<(NavSection, &str)> = hits
        .iter()
        .map(|hit| (hit.section, hit.row.as_str()))
        .collect();
    assert!(
        found.contains(&(NavSection::Permissions, "Mode")),
        "{found:?}"
    );
    assert!(
        found.contains(&(NavSection::Defaults, "Model")),
        "{found:?}"
    );
    let mode = hits.iter().find(|hit| hit.row == "Mode").unwrap();
    assert_eq!(mode.row_hits, [0, 1, 2, 3]);
    assert!(mode.section_hits.is_empty());
    assert!(!mode.description.is_empty());
    // A section's name finds its rows, marked in the section.
    let hits = find_settings(&settings(), "perm");
    assert_eq!(hits[0].section, NavSection::Permissions);
    assert_eq!(hits[0].section_hits, [0, 1, 2, 3]);
    assert!(hits[0].row_hits.is_empty());
    // Only the sheet's rows: the palette's sidebar views and worktree
    // item are not settings.
    assert!(find_settings(&settings(), "archived").is_empty());
    assert!(find_settings(&settings(), "worktree").is_empty());
    assert!(find_settings(&settings(), "zzzz").is_empty());
    // The sheet holds no values: the palette shows `none` for an empty
    // effort, and the sheet must not find Reasoning by it (letters of
    // `none` found apart in other rows are the palette's rule).
    assert!(find_settings(&settings(), "none")
        .iter()
        .all(|hit| hit.row != "Reasoning"));
}
