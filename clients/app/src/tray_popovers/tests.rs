//! The tray's popovers from the facts: mode, profile, model, provider and effort menus.

use agent::present::ActionWords;
use std::sync::{Arc, Mutex};

use super::*;
use crate::popover_rows::PopoverRowKind;

fn loaded(provider: &str, models: &[&str]) -> ModelList {
    ModelList {
        provider: ProviderName::new(provider).unwrap(),
        state: Arc::new(Mutex::new(ModelListState::Loaded(
            models.iter().map(ToString::to_string).collect(),
        ))),
        fetch: None,
        words: ActionWords::App,
    }
}

fn with_state(provider: &str, state: ModelListState) -> ModelList {
    ModelList {
        provider: ProviderName::new(provider).unwrap(),
        state: Arc::new(Mutex::new(state)),
        fetch: None,
        words: ActionWords::App,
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
        ChoiceScope::Saved,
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
    assert!(matches!(
        current.kind,
        PopoverRowKind::Choice { chosen: true }
    ));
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
        .all(|row| matches!(row.kind, PopoverRowKind::Choice { chosen: false })));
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
            ModelListState::Error(ActionWords::App.no_api_key().into()),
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
    assert!(matches!(groq.kind, PopoverRowKind::Link));
    assert_eq!(
        provider_of(&groq.id),
        Some(ProviderName::new("groq").unwrap())
    );
    assert_eq!(browse("lab")[0].describe, "loading models…");
    assert!(!browse("lab")[0].failing);
    assert_eq!(browse("empty")[0].describe, "no models");
    // What the config says wins over a list that answered.
    let openai = ProviderName::new("openai").unwrap();
    let remembered = ProviderProblem::plain("It cannot be used: no protocol.");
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
        (name.as_str() == "groq").then(|| ProviderProblem::plain("connection refused"))
    });
    let rows = sheet.rows();
    let chosen: Vec<_> = rows
        .iter()
        .filter(|row| matches!(row.kind, PopoverRowKind::Choice { chosen: true }))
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
    assert!(matches!(last.kind, PopoverRowKind::Link));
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
        ModelListState::Error(reason.line(ActionWords::App).into()),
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
    assert_eq!(all[1].kind, PopoverRowKind::Choice { chosen: true });
    assert_eq!(all[0].kind, PopoverRowKind::Choice { chosen: false });
    assert_eq!(all[2].id, OPEN_FOLDER);
    assert_eq!(all[2].label, "Open project…");
    assert_eq!(all[2].value, "⌘O");
    assert_ne!(all[2].group, all[0].group, "a rule above it");
    assert_eq!(workspace_of(&all[1].id), Some("/w/coco"));
    assert_eq!(workspace_of(OPEN_FOLDER), None);
    assert_eq!(sheet.focused().unwrap().id, all[1].id, "on the one in use");
}
