//! The tray's popovers, built from the agent's facts (`app.md` §9.12): the
//! mode, the provider, the model, the reasoning and the profile, each a
//! [`Sheet`]. The
//! words are the SDK's: `agent::choices` for the Effort groups and what a
//! profile reads, `Mode::blurb`, `agent::model_ops::provider_note` and
//! `agent::present` for the engine facts. Nothing here draws or touches a
//! window.

use agent::capabilities_core::RecoverPoisonedLock;
use agent::config::{Config, Profile};
use agent::model_facts::ModelFacts;
use agent::model_ops::{provider_note, ModelList, ModelListState};
use agent::provider_ops::Problem;
use agent::providers::resolver::host_of;
use agent::sheet::Filtering;
use agent::{choices, ModelRef, ProviderName, StatusReport};
use capability_permission::Mode;
use capability_skills::sheet::Entry as SkillEntry;
use lulu_sdk::capabilities::plugins::sheet::Entry as PluginEntry;

use crate::facts::Facts;
use crate::popover::{Row, Scope, Sheet};

/// What a model row's id starts with, then the model (`openai:gpt-4o`).
pub const MODEL: &str = "model:";
/// What the row of a provider that lists no model starts with, then the
/// provider.
pub const PROVIDER: &str = "provider:";

/// The id of the corner link to the Providers section of Settings.
pub const PROVIDERS_LINK: &str = "providers";

/// `/mode`: the three modes, the one in use chosen.
pub fn mode(current: Mode) -> Sheet {
    let rows = Mode::ALL
        .iter()
        .map(|mode| {
            Row::choice(mode.as_str(), mode.title(), *mode == current).describe(mode.blurb())
        })
        .collect();
    Sheet::new("Mode", Scope::Saved, Filtering::Off, rows)
}

/// `/profile`: the profiles, the one in use chosen, each saying what it reads.
pub fn profile(current: Profile) -> Sheet {
    let rows = Profile::ALL
        .iter()
        .map(|profile| {
            Row::choice(profile.as_str(), profile.title(), *profile == current)
                .describe(profile.description())
                .detail(&choices::profile_reads(*profile))
        })
        .collect();
    Sheet::new("Profile", Scope::Saved, Filtering::Off, rows)
}

/// `/effort` and `/thinking`: the Effort tab's two groups for the model in
/// use, thinking and effort, with the rows the engine locks. Each choice is
/// named by its title (`Low`, `Extra`); a locked row is left out while
/// another can be chosen, and with one group left the rows have no heading.
pub fn effort(facts: &Facts) -> Sheet {
    let choices = choices::reasoning(
        &facts.effort_levels(),
        &facts.effort(),
        facts.effort_unavailable(),
        facts.thinking().as_deref(),
    );
    let open = choices.iter().any(|choice| choice.locked.is_none());
    let kept: Vec<_> = choices
        .into_iter()
        .filter(|choice| !open || choice.locked.is_none())
        .collect();
    let grouped = kept.iter().any(|choice| choice.group != kept[0].group);
    let rows = kept
        .into_iter()
        .map(|choice| {
            let label = agent::present::effort_title(&choice.label);
            let row = match choice.locked {
                Some(why) => Row::locked(&choice.id, &label).describe(why),
                None => Row::choice(&choice.id, &label, choice.chosen),
            };
            if grouped {
                row.in_group(choice.group)
            } else {
                row
            }
        })
        .collect();
    Sheet::new("Effort", Scope::Saved, Filtering::Off, rows)
        .with_note(choices::REASONING_NOTE)
        .with_empty("no model yet: choose one on the Model popover")
}

/// `/model`: the models of one provider, `browsing` (the provider of the
/// model in use, or the one chosen on the provider menu), as a plain list
/// with the one in use chosen: the model the session runs, which is the
/// configured default until one is swapped in. A provider that does not work
/// (`remembered`: its config says so or the window last heard it failed; or its
/// list failed) has one row saying why, and
/// one that lists no model says that it loads or lists none; both link to
/// its form in Settings.
pub fn model(
    cfg: &Config,
    current: Option<&ModelRef>,
    browsing: Option<&ProviderName>,
    lists: &[ModelList],
    remembered: Option<&Problem>,
) -> Sheet {
    let Some(provider) = browsing else {
        return Sheet::new("Model", Scope::Saved, Filtering::Words, Vec::new())
            .with_empty("no providers yet: add one in Providers");
    };
    let state = lists.iter().find(|list| &list.provider == provider);
    let state = state.map(|list| list.state.lock().recover_poisoned());
    let reason = |words: &str| {
        Row::link(&provider_id(provider), "Provider")
            .describe(words)
            .value("fix in Providers")
            .detail(&provider_note(provider, cfg))
    };
    // What the window knows of the provider (its config, and what it last heard
    // of it) comes before what the list says.
    let failed = remembered
        .cloned()
        .or_else(|| state.as_deref().and_then(ModelListState::problem).cloned());
    let rows = match (failed, state.as_deref()) {
        (Some(why), _) => vec![reason(&why.summary).failing()],
        (None, Some(ModelListState::Loaded(models))) if !models.is_empty() => models
            .iter()
            .map(|bare| {
                let reference = ModelRef::new(provider.clone(), bare.clone());
                let chosen = current == Some(&reference);
                let row = Row::choice(&model_id(&reference), bare, chosen);
                if chosen {
                    row.describe(&agent::present::model_fact_summary(&ModelFacts::for_model(
                        &reference, cfg,
                    )))
                    .detail(&limits_line(&reference, cfg))
                } else {
                    row
                }
            })
            .collect(),
        (None, Some(ModelListState::Loaded(_))) => vec![reason("no models")],
        (None, Some(ModelListState::Loading | ModelListState::Error(_)) | None) => {
            vec![reason("loading models…")]
        }
    };
    Sheet::new("Model", Scope::Saved, Filtering::Words, rows)
        .with_corner("Providers…", PROVIDERS_LINK)
        .with_empty("no models")
}

/// The provider menu: every configured provider, the one whose models the
/// model menu lists chosen, and one that does not work (`problem` says why)
/// failing, its reason the row's words; last, a link to Providers in
/// Settings.
pub fn provider(
    cfg: &Config,
    current: Option<&ProviderName>,
    problem: impl Fn(&ProviderName) -> Option<Problem>,
) -> Sheet {
    let mut rows: Vec<Row> = cfg
        .provider_names()
        .iter()
        .map(|name| {
            let row = Row::choice(&provider_id(name), name.as_str(), current == Some(name));
            match problem(name) {
                Some(why) => row.describe(&why.summary).failing(),
                None => row.describe(&group_title(name, cfg)),
            }
        })
        .collect();
    rows.push(Row::link(PROVIDERS_LINK, "Providers…").in_group(PROVIDERS_LINK));
    Sheet::new("Provider", Scope::Saved, Filtering::Off, rows)
}

/// The model a row names, if it is a model row.
pub fn model_of(id: &str) -> Option<ModelRef> {
    id.strip_prefix(MODEL)?.parse().ok()
}

/// The provider a provider row names.
pub fn provider_of(id: &str) -> Option<ProviderName> {
    ProviderName::new(id.strip_prefix(PROVIDER)?).ok()
}

/// A model row's id.
fn model_id(model: &ModelRef) -> String {
    format!("{MODEL}{model}")
}

/// The id of the row a provider without models shows.
fn provider_id(provider: &ProviderName) -> String {
    format!("{PROVIDER}{provider}")
}

/// A provider's group heading: its name, and where it lives when it has an
/// address (`openai · 127.0.0.1:8080`).
fn group_title(provider: &ProviderName, cfg: &Config) -> String {
    let name = provider.as_str().to_string();
    match cfg.provider_base_url(provider).as_deref().map(host_of) {
        Some(host) if !host.is_empty() => format!("{name} · {host}"),
        _ => name,
    }
}

/// The model in use's engine and limits on the detail line, in the words of
/// `/status`: the engine, the window, the input limit and the reply room.
fn limits_line(model: &ModelRef, cfg: &Config) -> String {
    let rows = agent::present::model_fact_rows(&ModelFacts::for_model(model, cfg));
    let facts: Vec<String> = ["Engine", "Window", "Input limit", "Reply room"]
        .into_iter()
        .filter_map(|field| {
            rows.iter()
                .find(|row| row.field == field)
                .map(|row| format!("{} {}", field.to_lowercase(), row.value))
        })
        .collect();
    format!(
        "Engine and limits: {}",
        facts.join(agent::present::FACT_SEPARATOR)
    )
}

/// The id of `/clear`'s row that does it; the other keeps the conversation.
pub const CLEAR: &str = "clear";
/// The id of `/clear`'s row that keeps the conversation.
pub const KEEP: &str = "keep";

/// `/clear` while a turn runs: ending the conversation stops it, so it asks,
/// and the safe row, keep, has the focus.
pub fn clear_ask() -> Sheet {
    let rows = vec![
        Row::choice(KEEP, "Keep the conversation", false).describe("The turn goes on"),
        Row::choice(CLEAR, "Clear the conversation", false)
            .describe("Stops the turn and starts a new conversation"),
    ];
    let mut sheet = Sheet::new("Clear", Scope::Asks, Filtering::Off, rows);
    sheet.focus_on(KEEP);
    sheet
}

/// The Add menu's rows (§9.1): what the composer's `+` opens.
pub const ADD_FILES: &str = "add-files";
pub const ADD_FOLDER: &str = "add-folder";
pub const ADD_COMMANDS: &str = "add-commands";
pub const ADD_SKILLS: &str = "add-skills";
pub const ADD_PLUGINS: &str = "add-plugins";
/// What a plugin row's id starts with, then the plugin's folder.
pub const PLUGIN: &str = "plugin:";
/// The Plugins submenu's way to Settings › Plugins.
pub const PLUGINS_LINK: &str = "manage-plugins";
/// The Plugins submenu's row when no plugin is found.
pub const NO_PLUGINS: &str = "no-plugins";

/// The id of a workspace's row in the workspace menu: this, then its folder.
pub const WORKSPACE: &str = "workspace:";

/// The id of the workspace menu's way to open a folder.
pub const OPEN_FOLDER: &str = "open-folder";

/// The folder of the workspace a row of the workspace menu is: a row is
/// addressed by it, not by its place in a list that changes.
#[must_use]
pub fn workspace_of(id: &str) -> Option<&str> {
    id.strip_prefix(WORKSPACE)
}

/// The welcome's workspace menu: each workspace open in the sidebar with its
/// branch on the right (`rows` are name, folder and branch), the one the
/// session is in chosen, and under a rule Open project… with its key.
pub fn workspaces(rows: &[(String, String, Option<String>)], at: Option<usize>) -> Sheet {
    let mut list: Vec<Row> = rows
        .iter()
        .enumerate()
        .map(|(place, (name, folder, branch))| {
            Row::choice(&format!("{WORKSPACE}{folder}"), name, Some(place) == at)
                .describe(folder)
                .value(branch.as_deref().unwrap_or_default())
        })
        .collect();
    let key = crate::keymap::for_act(crate::keymap::Act::OpenWorkspace)
        .map(crate::keymap::Binding::label)
        .unwrap_or_default();
    list.push(
        Row::choice(OPEN_FOLDER, "Open project…", false)
            .value(&key)
            .in_group(OPEN_FOLDER),
    );
    Sheet::new("Project", Scope::Saved, Filtering::Off, list)
}

/// The composer's Add menu: files or photos (with their key), a folder, the
/// slash commands, and the skills and the plugins, each a submenu.
pub fn add() -> Sheet {
    let files_key = crate::keymap::for_act(crate::keymap::Act::AttachFiles)
        .map(crate::keymap::Binding::label)
        .unwrap_or_default();
    let rows = vec![
        Row::choice(ADD_FILES, "Add files or photos", false).value(&files_key),
        Row::choice(ADD_FOLDER, "Add folder", false),
        Row::choice(ADD_COMMANDS, "Slash commands", false),
        Row::choice(ADD_SKILLS, "Skills", false),
        Row::choice(ADD_PLUGINS, "Plugins", false),
    ];
    Sheet::new("Add", Scope::Saved, Filtering::Off, rows).quiet()
}

/// The Add menu's Plugins submenu: a switch for each plugin the session
/// finds (one that cannot be switched is locked, its state its tooltip),
/// then the way to Settings › Plugins under a rule.
pub fn plugins(entries: &[PluginEntry]) -> Sheet {
    let mut rows: Vec<Row> = entries
        .iter()
        .map(|entry| {
            let id = plugin_id(&entry.dir);
            if entry.can_switch {
                Row::toggle(&id, &entry.name, entry.on).describe(&entry.description)
            } else {
                Row::locked(&id, &entry.name).describe(&entry.state_words())
            }
        })
        .collect();
    if rows.is_empty() {
        rows.push(Row::locked(NO_PLUGINS, "No plugins"));
    }
    rows.push(Row::link(PLUGINS_LINK, "Manage plugins…").in_group(PLUGINS_LINK));
    Sheet::new("Plugins", Scope::Saved, Filtering::Off, rows).quiet()
}

/// A plugin row's id: its folder, which no two plugins share.
pub fn plugin_id(dir: &std::path::Path) -> String {
    format!("{PLUGIN}{}", dir.display())
}

/// What a skill row's id starts with, then the skill's root and name.
pub const SKILL: &str = "skill:";
/// The Skills submenu's way to Settings › Skills.
pub const SKILLS_LINK: &str = "manage-skills";
/// The Skills submenu's row when no skill is found.
pub const NO_SKILLS: &str = "no-skills";

/// The Add menu's Skills submenu: a switch for each skill the session finds,
/// project ones first as Settings › Skills lists them, what it does its
/// tooltip, then the way to Settings › Skills under a rule.
pub fn skills(entries: &[SkillEntry]) -> Sheet {
    let mut rows: Vec<Row> = entries
        .iter()
        .map(|entry| {
            Row::toggle(&skill_id(entry), &entry.skill.name, entry.on)
                .describe(&entry.skill.description)
        })
        .collect();
    if rows.is_empty() {
        rows.push(Row::locked(NO_SKILLS, "No skills"));
    }
    rows.push(Row::link(SKILLS_LINK, "Manage skills…").in_group(SKILLS_LINK));
    Sheet::new("Skills", Scope::Saved, Filtering::Off, rows).quiet()
}

/// A skill row's id: its root and its name, which no two skills share.
pub fn skill_id(entry: &SkillEntry) -> String {
    format!("{SKILL}{}", entry.id())
}

/// `/status` before the agent has answered.
pub fn status_loading() -> Sheet {
    Sheet::new("Status", Scope::ReadOnly, Filtering::Off, Vec::new())
        .with_empty("reading the status…")
}

/// `/status` with no report: `why` says so, in the SDK's words.
pub fn status_unavailable(why: &str) -> Sheet {
    Sheet::new("Status", Scope::ReadOnly, Filtering::Off, Vec::new()).with_empty(why)
}

/// `/status`: the report's groups, each fact a labelled row, then the
/// warnings. Read only; it opens on the first warning, when there is one.
pub fn status(report: &StatusReport) -> Sheet {
    let mut rows = Vec::new();
    for (group, facts) in report.groups() {
        rows.extend(facts.iter().map(|fact| {
            Row::fact(
                &format!("{group}/{}", fact.field),
                &agent::text::label(&fact.field),
                &fact.value,
            )
            .in_group(group)
        }));
    }
    rows.extend(report.warnings.iter().enumerate().map(|(at, warning)| {
        Row::fact(&format!("warning/{at}"), "Warning", warning)
            .failing()
            .in_group("Warnings")
    }));
    let mut sheet =
        Sheet::new("Status", Scope::ReadOnly, Filtering::Off, rows).with_note(report.note());
    sheet.focus_on("warning/0");
    sheet
}

#[cfg(test)]
mod tests {
    use agent::present::Frontend;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::popover::Kind;

    fn loaded(provider: &str, models: &[&str]) -> ModelList {
        ModelList {
            provider: ProviderName::new(provider).unwrap(),
            state: Arc::new(Mutex::new(ModelListState::Loaded(
                models.iter().map(ToString::to_string).collect(),
            ))),
            fetch: None,
            words: Frontend::App,
        }
    }

    fn with_state(provider: &str, state: ModelListState) -> ModelList {
        ModelList {
            provider: ProviderName::new(provider).unwrap(),
            state: Arc::new(Mutex::new(state)),
            fetch: None,
            words: Frontend::App,
        }
    }

    fn config() -> Config {
        Config {
            model: Some("openai:nemotron".parse().unwrap()),
            ..Config::default()
        }
    }

    #[test]
    fn the_mode_popover_has_three_rows_and_the_one_in_use_chosen() {
        let sheet = mode(Mode::Auto);
        let ids: Vec<_> = sheet.rows().iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["manual", "auto", "bypass"]);
        assert_eq!(sheet.focused().unwrap().id, "auto");
        assert_eq!(sheet.rows()[0].describe, Mode::Manual.blurb());
        assert_eq!(
            sheet.scope,
            Scope::Saved,
            "a choice is saved as the default"
        );
    }

    #[test]
    fn the_profile_popover_says_what_each_profile_reads() {
        let sheet = profile(Profile::Claude);
        assert_eq!(sheet.rows().len(), Profile::ALL.len());
        assert_eq!(sheet.focused().unwrap().id, "claude");
        let off = sheet.rows().iter().find(|row| row.id == "off").unwrap();
        assert_eq!(off.detail.as_deref(), Some("Reads no guide and no skills"));
    }

    #[test]
    fn the_model_popover_lists_one_providers_models_and_marks_the_one_in_use() {
        let cfg = config();
        let lists = [
            loaded("ollama", &["qwen3-coder:30b", "gemma3:27b"]),
            loaded("openai", &["nemotron", "gpt-oss-20b"]),
        ];
        let openai = ProviderName::new("openai").unwrap();
        let sheet = model(&cfg, cfg.model.as_ref(), Some(&openai), &lists, None);
        let ids: Vec<_> = sheet.rows().iter().map(|row| row.id.as_str()).collect();
        assert_eq!(
            ids,
            ["model:openai:nemotron", "model:openai:gpt-oss-20b"],
            "the browsed provider's models alone, with no group"
        );
        assert!(sheet.rows().iter().all(|row| row.group.is_none()));
        let current = sheet.focused().unwrap();
        assert_eq!(current.id, "model:openai:nemotron");
        assert!(matches!(current.kind, Kind::Choice { chosen: true }));
        assert!(
            current
                .detail
                .as_deref()
                .unwrap()
                .starts_with("Engine and limits: "),
            "the model in use says its engine and limits: {:?}",
            current.detail
        );
        assert_eq!(model_of(&current.id), cfg.model);

        // Another provider browsed: its models, none chosen.
        let ollama = ProviderName::new("ollama").unwrap();
        let sheet = model(&cfg, cfg.model.as_ref(), Some(&ollama), &lists, None);
        assert_eq!(sheet.rows().len(), 2);
        assert!(sheet
            .rows()
            .iter()
            .all(|row| matches!(row.kind, Kind::Choice { chosen: false })));
        // No provider at all.
        let sheet = model(&cfg, None, None, &[], None);
        assert!(sheet.rows().is_empty());
        assert!(sheet.empty.contains("no providers yet"));
    }

    #[test]
    fn a_provider_that_lists_no_model_says_why_and_links_to_settings() {
        let cfg = config();
        let lists = [
            loaded("openai", &["nemotron"]),
            with_state(
                "groq",
                ModelListState::Error(Frontend::App.no_api_key().into()),
            ),
            with_state("lab", ModelListState::Loading),
            with_state("empty", ModelListState::Loaded(Vec::new())),
        ];
        let browse = |name: &str| {
            let provider = ProviderName::new(name).unwrap();
            model(&cfg, cfg.model.as_ref(), Some(&provider), &lists, None)
                .rows()
                .to_vec()
        };
        let groq = &browse("groq")[0];
        assert_eq!(groq.id, "provider:groq");
        assert_eq!(groq.describe, "No API key.");
        assert!(groq.failing);
        assert_eq!(groq.value, "fix in Providers");
        assert!(matches!(groq.kind, Kind::Link));
        assert_eq!(
            provider_of(&groq.id),
            Some(ProviderName::new("groq").unwrap())
        );
        assert_eq!(browse("lab")[0].describe, "loading models…");
        assert!(!browse("lab")[0].failing);
        assert_eq!(browse("empty")[0].describe, "no models");
        // What the config says wins over a list that answered.
        let openai = ProviderName::new("openai").unwrap();
        let remembered = Problem::plain("It cannot be used: no protocol.");
        let sheet = model(
            &cfg,
            cfg.model.as_ref(),
            Some(&openai),
            &lists,
            Some(&remembered),
        );
        assert_eq!(sheet.rows().len(), 1);
        assert!(sheet.rows()[0].failing);
        assert_eq!(sheet.rows()[0].describe, "It cannot be used: no protocol.");
    }

    #[test]
    fn the_provider_menu_marks_the_one_in_use_and_the_ones_that_fail() {
        let mut cfg = config();
        for name in ["groq", "ollama", "openai"] {
            cfg.providers
                .entry(ProviderName::new(name).unwrap())
                .or_default()
                .base_url = Some("http://127.0.0.1:9".to_string());
        }
        let openai = ProviderName::new("openai").unwrap();
        let sheet = provider(&cfg, Some(&openai), |name| {
            (name.as_str() == "groq").then(|| Problem::plain("connection refused"))
        });
        let rows = sheet.rows();
        let chosen: Vec<_> = rows
            .iter()
            .filter(|row| matches!(row.kind, Kind::Choice { chosen: true }))
            .map(|row| row.id.as_str())
            .collect();
        assert_eq!(chosen, ["provider:openai"]);
        let groq = rows.iter().find(|row| row.id == "provider:groq").unwrap();
        assert!(groq.failing);
        assert_eq!(groq.describe, "connection refused");
        let ollama = rows.iter().find(|row| row.id == "provider:ollama").unwrap();
        assert!(!ollama.failing);
        assert_eq!(ollama.describe, "ollama · 127.0.0.1:9");
        let last = rows.last().unwrap();
        assert_eq!(last.id, PROVIDERS_LINK);
        assert!(matches!(last.kind, Kind::Link));
        assert!(!sheet.filterable(), "a few providers: letters jump");
    }

    #[test]
    fn the_effort_menu_names_its_levels_and_leaves_out_the_locked_thinking_row() {
        let mut cfg = config();
        let section = cfg
            .providers
            .entry(ProviderName::new("openai").unwrap())
            .or_default();
        section.base_url = Some("http://127.0.0.1:9/v1".to_string());
        section.effort_levels = Some(
            ["none", "low", "medium", "high", "xhigh"]
                .map(str::to_string)
                .to_vec(),
        );
        cfg.set_effort(&ProviderName::openai(), "low");
        let model = cfg.model.clone();
        let sheet = effort(&Facts::new(cfg, model));
        let labels: Vec<_> = sheet.rows().iter().map(|row| row.label.as_str()).collect();
        assert_eq!(labels, ["None", "Low", "Medium", "High", "Extra"]);
        assert!(
            sheet.rows().iter().all(|row| row.group.is_none()),
            "one group left: no heading"
        );
        assert_eq!(sheet.focused().unwrap().id, "low");
    }

    #[test]
    fn a_failed_list_says_what_the_sdk_says() {
        let cfg = config();
        let lists = [with_state(
            "openai",
            ModelListState::Error("connection refused".into()),
        )];
        let sheet = model(
            &cfg,
            cfg.model.as_ref(),
            Some(&ProviderName::new("openai").unwrap()),
            &lists,
            None,
        );
        assert_eq!(sheet.rows()[0].describe, "connection refused");
        assert!(sheet.rows()[0].failing);
    }

    #[test]
    fn the_group_names_where_a_provider_lives() {
        assert_eq!(host_of("http://127.0.0.1:8080/v1"), "127.0.0.1:8080");
        assert_eq!(host_of("https://api.groq.com"), "api.groq.com");
        assert_eq!(host_of("localhost:1234"), "localhost:1234");
    }

    #[test]
    fn the_effort_popover_has_the_two_groups_with_the_locked_rows() {
        let facts = Facts::new(Config::default(), None);
        let sheet = effort(&facts);
        assert!(sheet.rows().is_empty(), "no model, no row");
        assert!(sheet.empty.contains("no model yet"));
    }

    #[test]
    fn the_model_in_use_is_the_one_the_session_runs_not_the_saved_default() {
        let cfg = config();
        let lists = [loaded("openai", &["nemotron", "gpt-oss-20b"])];
        let running: ModelRef = "openai:gpt-oss-20b".parse().unwrap();
        let sheet = model(
            &cfg,
            Some(&running),
            Some(&ProviderName::openai()),
            &lists,
            None,
        );
        let in_use: Vec<_> = sheet
            .rows()
            .iter()
            .filter(|row| row.value == "in use")
            .map(|row| row.id.as_str())
            .collect();
        assert_eq!(in_use, ["model:openai:gpt-oss-20b"]);
        assert_eq!(sheet.focused().unwrap().id, "model:openai:gpt-oss-20b");
        assert!(sheet
            .focused()
            .unwrap()
            .detail
            .as_deref()
            .unwrap()
            .starts_with("Engine and limits: "));
    }

    #[test]
    fn the_status_popover_shows_the_reports_note_as_the_terminals_sheet_does() {
        use agent::StatusRow;
        let report = |warnings: &[&str]| StatusReport {
            workspace: vec![StatusRow::new("cwd", "lulu")],
            model: Vec::new(),
            limits: vec![StatusRow::new("context window", "32768 tokens")],
            openai: Vec::new(),
            capabilities: vec![StatusRow::new("changed files", "none")],
            checks: Vec::new(),
            warnings: warnings.iter().map(ToString::to_string).collect(),
        };
        // Opens on the first fact; no row has a detail of its own, so the
        // line under the list is the note.
        let sheet = status(&report(&[]));
        assert_eq!(sheet.focused().unwrap().id, "Project/cwd");
        assert_eq!(sheet.detail(), Some(agent::status_report::NO_WARNINGS_NOTE));
        let ids: Vec<_> = sheet.rows().iter().map(|row| row.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "Project/cwd",
                "Limits/context window",
                "Capabilities/changed files"
            ]
        );
        assert_eq!(sheet.rows()[1].label, "Context window");
        // With warnings it opens on the first, and the note says so.
        let sheet = status(&report(&["No API key is set.", "Old config."]));
        assert_eq!(sheet.focused().unwrap().id, "warning/0");
        assert!(sheet.focused().unwrap().failing);
        assert_eq!(sheet.detail(), Some(agent::status_report::WARNINGS_NOTE));
    }

    #[test]
    fn a_key_that_is_not_used_says_its_reason_without_the_tuis_keys() {
        let cfg = config();
        let reason = agent::present::KeyNotUsed::OtherAddress;
        let lists = [with_state(
            "groq",
            ModelListState::Error(reason.line(Frontend::App).into()),
        )];
        let sheet = model(
            &cfg,
            cfg.model.as_ref(),
            Some(&ProviderName::new("groq").unwrap()),
            &lists,
            None,
        );
        assert_eq!(sheet.rows()[0].describe, reason.reason());
        assert!(!sheet.rows()[0].describe.contains("ctrl+"));
    }

    #[test]
    fn only_the_open_ended_sheets_have_a_filter() {
        let cfg = config();
        let lists = [loaded("openai", &["nemotron", "gpt-oss-20b"])];
        let mut model = model(
            &cfg,
            cfg.model.as_ref(),
            Some(&ProviderName::new("openai").unwrap()),
            &lists,
            None,
        );
        assert!(model.filterable());
        "gpt".chars().for_each(|ch| model.type_char(ch));
        assert_eq!(model.filter(), "gpt", "letters filter the model list");
        let ids: Vec<_> = model.visible().iter().map(|row| row.id.clone()).collect();
        assert_eq!(ids, ["model:openai:gpt-oss-20b"]);

        let facts = Facts::new(Config::default(), None);
        let report = StatusReport {
            workspace: vec![agent::StatusRow::new("cwd", "lulu")],
            model: Vec::new(),
            limits: Vec::new(),
            openai: Vec::new(),
            capabilities: Vec::new(),
            checks: Vec::new(),
            warnings: Vec::new(),
        };
        for sheet in [
            mode(Mode::Auto),
            profile(Profile::Claude),
            effort(&facts),
            clear_ask(),
            status(&report),
            status_loading(),
            status_unavailable("no agent"),
        ] {
            assert!(!sheet.filterable(), "{} has no filter", sheet.title);
        }
    }

    #[test]
    fn a_letter_on_the_mode_popover_jumps_and_never_filters() {
        let mut sheet = mode(Mode::Manual);
        sheet.type_char('b');
        assert_eq!(sheet.focused().unwrap().id, "bypass");
        assert_eq!(sheet.filter(), "");
        assert_eq!(sheet.visible().len(), 3);
        sheet.type_char('a');
        assert_eq!(sheet.focused().unwrap().id, "auto");
    }

    #[test]
    fn the_workspace_menu_lists_each_workspace_with_its_branch_and_a_way_to_open_one() {
        let rows = [
            (
                "lulu".to_string(),
                "/w/lulu".to_string(),
                Some("main".to_string()),
            ),
            ("coco".to_string(), "/w/coco".to_string(), None),
        ];
        let sheet = workspaces(&rows, Some(1));
        let all = sheet.rows();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].value, "main", "the branch is on the right");
        assert_eq!(all[1].value, "", "none outside a repository, not `in use`");
        assert_eq!(all[1].kind, Kind::Choice { chosen: true });
        assert_eq!(all[0].kind, Kind::Choice { chosen: false });
        assert_eq!(all[2].id, OPEN_FOLDER);
        assert_eq!(all[2].label, "Open project…");
        assert_eq!(all[2].value, "⌘O");
        assert_ne!(all[2].group, all[0].group, "a rule above it");
        assert_eq!(workspace_of(&all[1].id), Some("/w/coco"));
        assert_eq!(workspace_of(OPEN_FOLDER), None);
        assert_eq!(sheet.focused().unwrap().id, all[1].id, "on the one in use");
    }
}
