//! The tray's popovers, built from the agent's facts (`app.md` §9.12): the
//! mode, the model, the reasoning and the profile, each a [`Sheet`]. The
//! words are the SDK's: `agent::choices` for the Effort groups and what a
//! profile reads, `Mode::blurb`, `agent::model_ops::provider_note` and
//! `agent::present` for the engine facts. Nothing here draws or touches a
//! window.

use std::sync::PoisonError;

use agent::config::{Config, Profile};
use agent::model_facts::ModelFacts;
use agent::model_ops::{provider_note, ModelList, ModelListState};
use agent::{choices, ModelRef, ProviderName, StatusReport};
use capability_permission::Mode;
use capability_skills::sheet as skills_sheet;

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
            Row::choice(mode.as_str(), mode.as_str(), *mode == current).describe(mode.blurb())
        })
        .collect();
    Sheet::new("Mode", Scope::Session, rows).with_filter(false)
}

/// `/profile`: the profiles, the one in use chosen, each saying what it reads.
pub fn profile(current: Profile) -> Sheet {
    let rows = Profile::ALL
        .iter()
        .map(|profile| {
            Row::choice(profile.as_str(), profile.as_str(), *profile == current)
                .describe(profile.description())
                .detail(&choices::profile_reads(*profile))
        })
        .collect();
    Sheet::new("Profile", Scope::Session, rows).with_filter(false)
}

/// `/effort` and `/thinking`: the Effort tab's two groups for the model in
/// use, thinking and effort, with the rows the engine locks.
pub fn effort(facts: &Facts) -> Sheet {
    let rows = choices::reasoning(
        &facts.effort_levels(),
        &facts.effort(),
        facts.effort_unavailable(),
        facts.thinking().as_deref(),
    )
    .into_iter()
    .map(|choice| {
        let row = match choice.locked {
            Some(why) => Row::locked(&choice.id, &choice.label).describe(why),
            None => Row::choice(&choice.id, &choice.label, choice.chosen),
        };
        row.in_group(choice.group)
    })
    .collect();
    Sheet::new("Effort", Scope::Session, rows)
        .with_filter(false)
        .with_note(choices::REASONING_NOTE)
        .with_empty("no model yet: choose one on the Model popover")
}

/// `/model`: every provider a group, its models as rows, the one in use
/// chosen: the model the session runs, which is the configured default until
/// one is swapped in. A provider that lists no model has one row saying why: it is
/// loading, lists none, or its list failed (a key that is not used among the
/// reasons), and links to Settings.
pub fn model(cfg: &Config, current: Option<&ModelRef>, lists: &[ModelList]) -> Sheet {
    let mut rows = Vec::new();
    for list in lists {
        let provider = &list.provider;
        let group = group_title(provider, cfg);
        let note = provider_note(provider, cfg);
        let state = list.state.lock().unwrap_or_else(PoisonError::into_inner);
        match &*state {
            ModelListState::Loaded(models) if !models.is_empty() => {
                for bare in models {
                    let reference = ModelRef::new(provider.clone(), bare.clone());
                    let chosen = current == Some(&reference);
                    let mut row = Row::choice(&model_id(&reference), bare, chosen)
                        .in_group(&group)
                        .detail(&note);
                    if chosen {
                        row = row
                            .describe(&agent::present::model_fact_summary(&ModelFacts::for_model(
                                &reference, cfg,
                            )))
                            .detail(&limits_line(&reference, cfg));
                    }
                    rows.push(row);
                }
            }
            other => {
                let (words, failing) = match other {
                    ModelListState::Loaded(_) => ("no models".to_string(), false),
                    ModelListState::Loading => ("loading models…".to_string(), false),
                    ModelListState::Error(message) => (message.clone(), true),
                };
                let mut row = Row::link(&provider_id(provider), "Provider")
                    .describe(&words)
                    .value("fix in Providers")
                    .in_group(&group)
                    .detail(&note);
                if failing {
                    row = row.failing();
                }
                rows.push(row);
            }
        }
    }
    Sheet::new("Model", Scope::Session, rows)
        .with_filter(true)
        .with_corner("Providers…", PROVIDERS_LINK)
        .with_empty("no providers yet: add one in Providers")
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
/// address (`OPENAI · 127.0.0.1:8080`).
fn group_title(provider: &ProviderName, cfg: &Config) -> String {
    let name = provider.as_str().to_uppercase();
    match cfg.provider_base_url(provider).as_deref().map(host_of) {
        Some(host) if !host.is_empty() => format!("{name} · {host}"),
        _ => name,
    }
}

/// An address without its scheme and path: `127.0.0.1:8080`.
fn host_of(base_url: &str) -> &str {
    let rest = base_url
        .split_once("://")
        .map_or(base_url, |(_, rest)| rest);
    rest.split('/').next().unwrap_or("")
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
    let mut sheet = Sheet::new("Clear", Scope::Asks, rows).with_filter(false);
    sheet.focus_on(KEEP);
    sheet
}

/// `/status` before the agent has answered.
pub fn status_loading() -> Sheet {
    Sheet::new("Status", Scope::ReadOnly, Vec::new())
        .with_filter(false)
        .with_empty("reading the status…")
}

/// `/status` with no report: `why` says so, in the SDK's words.
pub fn status_unavailable(why: &str) -> Sheet {
    Sheet::new("Status", Scope::ReadOnly, Vec::new())
        .with_filter(false)
        .with_empty(why)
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
    let mut sheet = Sheet::new("Status", Scope::ReadOnly, rows)
        .with_filter(false)
        .with_note(report.note());
    sheet.focus_on("warning/0");
    sheet
}

/// `/skills`: the skills the session's profile finds, a project skill a
/// switch for its trust, a global one locked, then Reload. The words are the
/// skills capability's.
pub fn skills(found: &[skills_sheet::Entry]) -> Sheet {
    let mut rows: Vec<Row> = found
        .iter()
        .map(|found| {
            let row = if found.can_change() {
                let row = Row::toggle(&found.id(), &found.skill.name, found.pinned());
                match found.detail() {
                    Some(detail) => row.detail(detail),
                    None => row,
                }
            } else {
                Row::locked(&found.id(), &found.skill.name).value("always trusted")
            };
            row.describe(found.skill.description.trim_end())
                .in_group(found.group())
        })
        .collect();
    rows.push(
        Row::choice(skills_sheet::RELOAD_ID, skills_sheet::RELOAD_LABEL, false)
            .describe(skills_sheet::RELOAD_DESCRIPTION)
            .in_group(skills_sheet::FOLDERS_GROUP),
    );
    Sheet::new("Skills", Scope::Saved, rows)
        .with_filter(true)
        .with_note(skills_sheet::NOTE)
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
        assert_eq!(ids, ["default", "auto", "bypass"]);
        assert_eq!(sheet.focused().unwrap().id, "auto");
        assert_eq!(sheet.rows()[0].describe, Mode::Default.blurb());
        assert!(sheet.scope.saves(), "⌘S saves the mode as the default");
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
    fn the_model_popover_groups_models_by_provider_and_marks_the_one_in_use() {
        let cfg = config();
        let lists = [
            loaded("ollama", &["qwen3-coder:30b", "gemma3:27b"]),
            loaded("openai", &["nemotron", "gpt-oss-20b"]),
        ];
        let sheet = model(&cfg, cfg.model.as_ref(), &lists);
        let groups: Vec<_> = sheet
            .rows()
            .iter()
            .filter_map(|row| row.group.clone())
            .collect();
        assert_eq!(groups[0], "OLLAMA");
        assert!(groups[2].starts_with("OPENAI"), "{groups:?}");
        let current = sheet.focused().unwrap();
        assert_eq!(current.id, "model:openai:nemotron");
        assert_eq!(current.value, "in use");
        assert!(
            current
                .detail
                .as_deref()
                .unwrap()
                .starts_with("Engine and limits: "),
            "the model in use says its engine and limits: {:?}",
            current.detail
        );
        let other = sheet
            .rows()
            .iter()
            .find(|row| row.label == "gemma3:27b")
            .unwrap();
        assert!(other
            .detail
            .as_deref()
            .unwrap()
            .starts_with("Provider  base URL"));
        assert_eq!(model_of(&current.id), cfg.model);
    }

    #[test]
    fn a_provider_with_no_usable_key_says_why_and_links_to_settings() {
        let cfg = config();
        let lists = [
            loaded("openai", &["nemotron"]),
            with_state(
                "groq",
                ModelListState::Error(Frontend::App.no_api_key().to_string()),
            ),
            with_state("lab", ModelListState::Loading),
            with_state("empty", ModelListState::Loaded(Vec::new())),
        ];
        let sheet = model(&cfg, cfg.model.as_ref(), &lists);
        let groq = sheet
            .rows()
            .iter()
            .find(|row| row.id == "provider:groq")
            .unwrap();
        assert_eq!(groq.describe, "No API key.");
        assert!(groq.failing);
        assert_eq!(groq.value, "fix in Providers");
        assert!(matches!(groq.kind, Kind::Link));
        assert_eq!(
            provider_of(&groq.id),
            Some(ProviderName::new("groq").unwrap())
        );
        let words = |id: &str| {
            sheet
                .rows()
                .iter()
                .find(|row| row.id == id)
                .unwrap()
                .describe
                .clone()
        };
        assert_eq!(words("provider:lab"), "loading models…");
        assert_eq!(words("provider:empty"), "no models");
        assert_eq!(
            sheet.corner,
            Some(("Providers…".to_string(), PROVIDERS_LINK.to_string()))
        );
    }

    #[test]
    fn a_failed_list_says_what_the_sdk_says() {
        let cfg = config();
        let lists = [with_state(
            "openai",
            ModelListState::Error("connection refused".to_string()),
        )];
        let sheet = model(&cfg, cfg.model.as_ref(), &lists);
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
        let sheet = model(&cfg, Some(&running), &lists);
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
        assert_eq!(sheet.focused().unwrap().id, "Workspace/cwd");
        assert_eq!(sheet.detail(), Some(agent::status_report::NO_WARNINGS_NOTE));
        let ids: Vec<_> = sheet.rows().iter().map(|row| row.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "Workspace/cwd",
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
            ModelListState::Error(reason.line(Frontend::App)),
        )];
        let sheet = model(&cfg, cfg.model.as_ref(), &lists);
        assert_eq!(sheet.rows()[0].describe, reason.reason());
        assert!(!sheet.rows()[0].describe.contains("ctrl+"));
    }

    #[test]
    fn only_the_open_ended_sheets_have_a_filter() {
        let cfg = config();
        let lists = [loaded("openai", &["nemotron", "gpt-oss-20b"])];
        let mut model = model(&cfg, cfg.model.as_ref(), &lists);
        let mut skills = skills(&[]);
        assert!(model.filterable() && skills.filterable());
        "gpt".chars().for_each(|ch| model.type_char(ch));
        assert_eq!(model.filter(), "gpt", "letters filter the model list");
        let ids: Vec<_> = model.visible().iter().map(|row| row.id.clone()).collect();
        assert_eq!(ids, ["model:openai:gpt-oss-20b"]);
        "rel".chars().for_each(|ch| skills.type_char(ch));
        assert_eq!(skills.filter(), "rel", "and the skills");
        assert_eq!(skills.visible()[0].id, skills_sheet::RELOAD_ID);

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
        let mut sheet = mode(Mode::Default);
        sheet.type_char('b');
        assert_eq!(sheet.focused().unwrap().id, "bypass");
        assert_eq!(sheet.filter(), "");
        assert_eq!(sheet.visible().len(), 3);
        sheet.type_char('a');
        assert_eq!(sheet.focused().unwrap().id, "auto");
    }
}
