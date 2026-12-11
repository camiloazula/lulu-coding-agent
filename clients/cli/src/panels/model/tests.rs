#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::format::Unset;
use crate::panels::providers::form::{
    API_KEY, API_KEY_ENV, BASE_URL, ENGINE, NAME, PROTOCOL, STRICT_TOOLS, TEST_CONNECTION,
};
use crate::panels::sheet::RowKind;
use crate::panels::NextAction;
use agent::config::BackendProtocol;
use agent::credentials::ExposeSecret;
use agent::model::{Engine, EngineChoice};
use agent::model_ops::{spawn_models_fetch, spawn_models_fetch_within};
use agent::present::Frontend;
use std::sync::Mutex;

fn sheet(cfg: &Config) -> ModelSheet {
    ModelSheet::with_loaded_models(
        cfg,
        &[
            (ProviderName::anthropic(), vec!["claude-test".to_string()]),
            (
                ProviderName::openai(),
                vec!["gpt-a".to_string(), "gpt-test".to_string()],
            ),
        ],
    )
}

/// A config with the `anthropic` and `openai` providers and `model` in use.
fn in_use(model: &str) -> Config {
    let mut cfg = Config {
        model: Some(model.parse().unwrap()),
        ..Config::default()
    };
    crate::app::with_cloud_providers(&mut cfg);
    cfg
}

/// Press `code` (with `modifiers`) on the sheet, as `ActivePanel` hands keys
/// over. A key write the form starts is finished on the spot
/// (`KeyJob::run_to_end`) and what comes back is the action the run loop
/// would take after it.
fn press_with(
    sheet: &mut ModelSheet,
    code: KeyCode,
    modifiers: KeyModifiers,
    cfg: &mut Arc<Config>,
    global: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> PanelAction {
    match press_raw(sheet, code, modifiers, cfg, global, writer) {
        PanelAction::WriteKey(job) => {
            let store = Arc::clone(writer.credentials());
            let (settled, next) = job.run_to_end(store.as_ref(), cfg, global, writer);
            sheet.key_write_settled(&settled, cfg);
            next.into_action()
        }
        action => action,
    }
}

/// A key as the run loop gets it: a key write is left for it to run.
fn press_raw(
    sheet: &mut ModelSheet,
    code: KeyCode,
    modifiers: KeyModifiers,
    cfg: &mut Arc<Config>,
    global: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> PanelAction {
    SheetOwner::handle_key(sheet, KeyEvent::new(code, modifiers), cfg, global, writer)
}

fn press(
    sheet: &mut ModelSheet,
    code: KeyCode,
    cfg: &mut Arc<Config>,
    global: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> PanelAction {
    press_with(sheet, code, KeyModifiers::NONE, cfg, global, writer)
}

fn type_text(
    sheet: &mut ModelSheet,
    text: &str,
    cfg: &mut Arc<Config>,
    global: &mut Arc<Config>,
    writer: &ConfigWriter,
) {
    for ch in text.chars() {
        press(sheet, KeyCode::Char(ch), cfg, global, writer);
    }
}

fn ids(sheet: &ModelSheet) -> Vec<String> {
    sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| row.id.clone())
        .collect()
}

fn focused(sheet: &ModelSheet) -> String {
    sheet.sheet().focused().map(|row| row.id.clone()).unwrap()
}

/// Each provider is a group of its models, one choose-one list across them:
/// the one in use chosen and focused, then the link to its settings in its
/// provider's group; each row's detail line sums up the provider `ctrl+e`
/// edits.
#[test]
fn each_provider_is_a_group_with_the_model_in_use_chosen() {
    let cfg = in_use("openai:gpt-test");
    let sheet = sheet(&cfg);
    assert_eq!(
        ids(&sheet),
        [
            "model:anthropic:claude-test",
            "model:openai:gpt-a",
            "model:openai:gpt-test",
            SETTINGS,
            LIMITS
        ]
    );
    assert_eq!(focused(&sheet), "model:openai:gpt-test");
    let rows = sheet.sheet().rows();
    let groups: Vec<Option<&str>> = rows.iter().map(|row| row.group.as_deref()).collect();
    assert_eq!(
        groups,
        [
            Some("anthropic"),
            Some("openai"),
            Some("openai"),
            Some("openai"),
            Some("openai")
        ]
    );
    assert_eq!(rows[0].kind, RowKind::Choice { chosen: false });
    assert_eq!(rows[1].kind, RowKind::Choice { chosen: false });
    assert_eq!(rows[2].kind, RowKind::Choice { chosen: true });
    assert_eq!(rows[2].description, "in use");
    assert_eq!(
        rows[3].kind,
        RowKind::Link {
            value: "gpt-test".to_string()
        }
    );
    assert_eq!(
        provider_note(&ProviderName::openai(), &cfg),
        "Provider  base URL default · no API key · strict tool calls"
    );
    assert_eq!(rows[2].detail, provider_note(&ProviderName::openai(), &cfg));
    assert_eq!(
        provider_note(&ProviderName::anthropic(), &cfg),
        "Provider  base URL default · no API key"
    );
    assert_eq!(
        rows[0].detail,
        provider_note(&ProviderName::anthropic(), &cfg)
    );
}

/// `↑` `↓` move across the providers; `←` `→` are not the sheet's (the
/// settings sheet's tabs take them), and nothing changes the model in use.
#[test]
fn the_arrows_move_across_providers_and_keep_the_model() {
    let mut cfg = Arc::new(in_use("anthropic:claude-test"));
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);
    assert_eq!(focused(&sheet), "model:anthropic:claude-test");
    assert_eq!(
        sheet
            .sheet()
            .keymap()
            .binding(crate::keymap::Action::Section),
        None
    );

    let action = press(&mut sheet, KeyCode::Down, &mut cfg, &mut global, &writer);
    assert!(matches!(action, PanelAction::None));
    assert_eq!(
        focused(&sheet),
        SETTINGS,
        "the links under the model in use"
    );
    press(&mut sheet, KeyCode::Down, &mut cfg, &mut global, &writer);
    assert_eq!(focused(&sheet), LIMITS);
    press(&mut sheet, KeyCode::Down, &mut cfg, &mut global, &writer);
    assert_eq!(focused(&sheet), "model:openai:gpt-a", "into the next group");
    press(&mut sheet, KeyCode::Right, &mut cfg, &mut global, &writer);
    assert_eq!(focused(&sheet), "model:openai:gpt-a");
    for _ in 0..3 {
        press(&mut sheet, KeyCode::Up, &mut cfg, &mut global, &writer);
    }
    assert_eq!(focused(&sheet), "model:anthropic:claude-test");
    assert_eq!(cfg.model, Some("anthropic:claude-test".parse().unwrap()));
}

/// `enter` on a model makes it the one in use; the sheet stays open.
#[test]
fn enter_uses_the_focused_model() {
    let mut cfg = Arc::new(in_use("openai:gpt-test"));
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);
    press(&mut sheet, KeyCode::Up, &mut cfg, &mut global, &writer);
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(
        action,
        PanelAction::SwapModel(model) if model.to_string() == "openai:gpt-a"
    ));
    assert!(sheet.sub.is_none());
    // Letters filter the list, across providers; they never use a model.
    type_text(&mut sheet, "claude", &mut cfg, &mut global, &writer);
    assert_eq!(focused(&sheet), "model:anthropic:claude-test");
    assert!(sheet.sub.is_none());
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(
        action,
        PanelAction::SwapModel(model) if model.to_string() == "anthropic:claude-test"
    ));
}

/// `ctrl+e` opens the provider's details: the key is typed masked and saved
/// with `enter` (an empty one keeps the saved key); `esc` cancels an edit,
/// then goes back to the list, then closes. Saving restarts that provider's
/// model fetch, a spawned task: the base URL is a closed local port, so the
/// test stays offline.
#[tokio::test]
async fn ctrl_e_edits_the_providers_key_and_base_url() {
    let mut offline = in_use("anthropic:claude-test");
    offline
        .providers
        .entry(ProviderName::anthropic())
        .or_default()
        .base_url = Some("http://127.0.0.1:9".to_string());
    let mut cfg = Arc::new(offline);
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);

    press_with(
        &mut sheet,
        KeyCode::Char('e'),
        KeyModifiers::CONTROL,
        &mut cfg,
        &mut global,
        &writer,
    );
    assert!(matches!(sheet.sub, Some(Sub::Provider(..))));
    assert_eq!(
        ids(&sheet),
        [
            NAME,
            PROTOCOL,
            BASE_URL,
            API_KEY,
            API_KEY_ENV,
            ENGINE,
            TEST_CONNECTION,
            "delete"
        ],
        "no strict tools for Anthropic"
    );
    assert_eq!(focused(&sheet), NAME);

    // An empty key saves nothing.
    sheet.sheet_mut().set_focus(API_KEY);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(action, PanelAction::None));
    assert!(cfg.api_key(&ProviderName::anthropic()).is_none());

    sheet.sheet_mut().set_focus(API_KEY);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    type_text(&mut sheet, "sk-1", &mut cfg, &mut global, &writer);
    assert!(
        !format!("{:?}", sheet.sheet()).contains("sk-1"),
        "the key never reaches Debug"
    );
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(action, PanelAction::ReloadConfig));
    assert!(cfg.api_key(&ProviderName::anthropic()).is_some());
    assert!(global.api_key(&ProviderName::anthropic()).is_some());
    // The key went to the keyring, and the config holds only the mark.
    let bound = agent::credentials::read_provider_key(
        writer.credentials().as_ref(),
        &ProviderName::anthropic(),
    )
    .unwrap()
    .expect("the key is in the store")
    .expect("in the format lulu writes");
    assert_eq!(bound.key().expose_secret(), "sk-1");
    assert_eq!(
        bound.address().base_url.as_deref(),
        Some("http://127.0.0.1:9"),
        "bound to the address the provider has"
    );
    assert!(global.providers[&ProviderName::anthropic()].has_keyring_secret);
    assert_eq!(
        sheet.sheet().rows()[3].kind,
        RowKind::Value {
            value: None,
            unset: Unset::Secret.render()
        },
        "a saved key shows only that it is set"
    );
    // A new key can change which models are listed: the fetch starts again
    // once the keyring has it (the write finished off the loop).
    assert!(
        sheet
            .providers
            .iter()
            .find(|entry| entry.provider == ProviderName::anthropic())
            .is_some_and(|entry| entry.fetch.is_some()),
        "the provider's model list is asked for again"
    );

    // The base URL starts from the saved value; empty clears the override.
    sheet.sheet_mut().set_focus(BASE_URL);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    press_with(
        &mut sheet,
        KeyCode::Char('u'),
        KeyModifiers::CONTROL,
        &mut cfg,
        &mut global,
        &writer,
    );
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(action, PanelAction::ReloadConfig));
    assert!(cfg.provider_base_url(&ProviderName::anthropic()).is_none());

    sheet.sheet_mut().set_focus(BASE_URL);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    sheet.sheet_mut().paste("http://127.0.0.1:9\n");
    press(&mut sheet, KeyCode::Esc, &mut cfg, &mut global, &writer);
    assert!(
        cfg.provider_base_url(&ProviderName::anthropic()).is_none(),
        "esc cancels the edit"
    );
    assert!(matches!(sheet.sub, Some(Sub::Provider(..))));
    press(&mut sheet, KeyCode::Esc, &mut cfg, &mut global, &writer);
    assert!(sheet.sub.is_none(), "esc goes back to the list");
    let action = press(&mut sheet, KeyCode::Esc, &mut cfg, &mut global, &writer);
    assert!(matches!(action, PanelAction::Close));
}

/// On the `OpenAI` tab the provider has a strict tool calls switch; enter
/// saves the other value explicitly.
#[test]
fn enter_switches_strict_tool_calls_for_openai() {
    let mut cfg = Arc::new(in_use("openai:gpt-test"));
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);
    press_with(
        &mut sheet,
        KeyCode::Char('e'),
        KeyModifiers::CONTROL,
        &mut cfg,
        &mut global,
        &writer,
    );
    assert_eq!(
        ids(&sheet),
        [
            NAME,
            PROTOCOL,
            BASE_URL,
            API_KEY,
            API_KEY_ENV,
            STRICT_TOOLS,
            ENGINE,
            TEST_CONNECTION,
            "delete"
        ]
    );
    assert_eq!(sheet.sheet().title(), "openai");
    sheet.sheet_mut().set_focus(STRICT_TOOLS);
    assert_eq!(sheet.sheet().rows()[5].kind, RowKind::Toggle { on: true });
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(action, PanelAction::ReloadConfig));
    assert_eq!(cfg.constrain_tools(&ProviderName::openai()), Some(false));
    assert_eq!(sheet.sheet().rows()[5].kind, RowKind::Toggle { on: false });
}

/// The settings link opens the sampling settings of the model in use; a
/// saved field is written under that model and the next row is focused.
#[test]
fn the_settings_link_edits_the_model_in_use() {
    let mut cfg = Arc::new(in_use("openai:gpt-test"));
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);
    sheet.sheet_mut().set_focus(SETTINGS);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(&sheet.sub, Some(Sub::Settings(model, _)) if model.id == "gpt-test"));
    assert_eq!(sheet.sheet().title(), "gpt-test settings");
    sheet.sheet_mut().set_focus("Reply room");
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    type_text(&mut sheet, "2048", &mut cfg, &mut global, &writer);
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(action, PanelAction::ReloadConfigWithMessage(_)));
    let model: ModelRef = "openai:gpt-test".parse().unwrap();
    assert_eq!(cfg.model_settings(&model).max_tokens, Some(2048));
    assert_eq!(focused(&sheet), "Top p", "enter saves and moves on");
    assert!(matches!(
        &sheet.sheet().rows()[3].kind,
        RowKind::Value { value: Some(value), .. } if value == "2048"
    ));
    // The thinking allowance is a setting beside the context window.
    sheet.sheet_mut().set_focus("Thinking budget");
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    type_text(&mut sheet, "4096", &mut cfg, &mut global, &writer);
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(action, PanelAction::ReloadConfigWithMessage(_)));
    assert_eq!(cfg.model_settings(&model).reasoning_budget, Some(4096));
    assert_eq!(cfg.model_settings(&model).max_tokens, Some(2048));
}

/// The picker names only the eleven engines with an adapter, and `generic`:
/// none of the engines that were removed is offered, and each protocol is
/// offered only the engines that speak it.
#[test]
fn the_engine_picker_offers_only_the_supported_engines() {
    let labels = |protocol: BackendProtocol| -> Vec<String> {
        form::engine_rows(Some(protocol), EngineChoice::Auto)
            .into_iter()
            .map(|row| row.label)
            .collect()
    };
    assert_eq!(
        labels(BackendProtocol::OpenAi),
        [
            "auto",
            "generic",
            "oMLX",
            "Ollama",
            "LM Studio",
            "llama.cpp",
            "mlx_lm",
            "vLLM",
            "SGLang",
            "Splash",
            "OpenAI",
            "OpenRouter",
        ]
    );
    assert_eq!(
        labels(BackendProtocol::Anthropic),
        [
            "auto",
            "generic",
            "oMLX",
            "Ollama",
            "LM Studio",
            "llama.cpp",
            "vLLM",
            "SGLang",
            "Splash",
            "Anthropic",
            "OpenRouter",
        ]
    );
}

/// The provider's `Engine` row opens the picker: `auto`, then every engine
/// with its usual address. Choosing one names it in the provider section of
/// the global config, fills an empty base URL with that address, and goes
/// back to the provider; `auto` clears the name and keeps the base URL.
#[tokio::test]
async fn the_engine_picker_names_the_engine_and_fills_an_empty_base_url() {
    let mut cfg = Arc::new(in_use("openai:gpt-test"));
    let mut global = Arc::new(Config::default());
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);
    press_with(
        &mut sheet,
        KeyCode::Char('e'),
        KeyModifiers::CONTROL,
        &mut cfg,
        &mut global,
        &writer,
    );
    sheet.sheet_mut().set_focus(ENGINE);
    assert_eq!(
        sheet.sheet().focused().map(|row| row.kind.clone()),
        Some(RowKind::Link {
            value: "auto".to_string()
        })
    );
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert_eq!(sheet.sheet().title(), "Engine");
    assert_eq!(focused(&sheet), "engine:auto", "opens on the choice in use");
    let serving = Engine::ALL
        .into_iter()
        .filter(|engine| agent::providers::engine::serves(*engine, BackendProtocol::OpenAi))
        .count();
    assert_eq!(ids(&sheet).len(), 1 + serving);
    assert!(
        !ids(&sheet).contains(&"engine:anthropic".to_string()),
        "only the engines that speak this protocol"
    );
    let ollama = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == "engine:ollama")
        .expect("Ollama is offered");
    assert_eq!(ollama.label, "Ollama");
    assert_eq!(ollama.aside, "http://localhost:11434/v1");

    sheet.sheet_mut().set_focus("engine:ollama");
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(action, PanelAction::ReloadConfig));
    for config in [&cfg, &global] {
        assert_eq!(
            config.provider_engine(&ProviderName::openai()),
            EngineChoice::Named(Engine::Ollama)
        );
        assert_eq!(
            config.provider_base_url(&ProviderName::openai()).as_deref(),
            Some("http://localhost:11434/v1")
        );
    }
    assert_eq!(sheet.sheet().title(), "openai", "back to the provider");
    assert_eq!(focused(&sheet), ENGINE);
    assert_eq!(
        sheet.sheet().focused().map(|row| row.kind.clone()),
        Some(RowKind::Link {
            value: "Ollama".to_string()
        })
    );

    // `auto` clears the name; the base URL stays what it now is.
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    sheet.sheet_mut().set_focus("engine:auto");
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert_eq!(
        global.provider_engine(&ProviderName::openai()),
        EngineChoice::Auto
    );
    assert_eq!(
        global.provider_base_url(&ProviderName::openai()).as_deref(),
        Some("http://localhost:11434/v1")
    );
    // Esc in the picker goes back to the provider, not the list.
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    press(&mut sheet, KeyCode::Esc, &mut cfg, &mut global, &writer);
    assert_eq!(sheet.sheet().title(), "openai");
}

/// An engine picked under a project's base URL keeps it: the global file
/// gains the engine, never a preset that would apply in every other project.
#[tokio::test]
async fn the_engine_picker_leaves_a_project_base_url_alone() {
    let mut merged = in_use("openai:gpt-test");
    merged
        .providers
        .entry(ProviderName::openai())
        .or_default()
        .base_url = Some("http://127.0.0.1:9/v1".to_string());
    let mut cfg = Arc::new(merged);
    let mut global = Arc::new(Config::default());
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);
    sheet.open_provider(ProviderName::openai(), &cfg);
    sheet.sheet_mut().set_focus(ENGINE);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    sheet.sheet_mut().set_focus("engine:ollama");
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert_eq!(
        global.provider_engine(&ProviderName::openai()),
        EngineChoice::Named(Engine::Ollama)
    );
    assert_eq!(global.provider_base_url(&ProviderName::openai()), None);
    assert_eq!(
        cfg.provider_base_url(&ProviderName::openai()).as_deref(),
        Some("http://127.0.0.1:9/v1")
    );
}

/// A named engine with no base URL is flagged on the provider's `Engine`
/// row: the provider still talks to its protocol's own cloud, not to the
/// engine. `auto`, a set base URL and the cloud's own engine are not.
#[test]
fn a_named_engine_with_no_base_url_is_flagged() {
    let engine_row = |provider: ProviderName, engine: EngineChoice, base_url: Option<&str>| {
        let mut cfg = in_use("openai:gpt-test");
        let section = cfg.providers.entry(provider.clone()).or_default();
        section.engine = Some(engine);
        section.base_url = base_url.map(str::to_string);
        form::rows_for(&provider, &cfg)
            .into_iter()
            .find(|row| row.id == ENGINE)
            .expect("the form has an Engine row")
    };
    let openai = ProviderName::openai;
    let anthropic = ProviderName::anthropic;
    let flagged = engine_row(openai(), EngineChoice::Named(Engine::Vllm), None);
    assert!(flagged.failed);
    assert_eq!(
        flagged.detail,
        "No base URL, so requests go to OpenAI's own cloud, not to vLLM. Set the Base URL."
    );
    // The Anthropic protocol's cloud is Anthropic's.
    let flagged = engine_row(anthropic(), EngineChoice::Named(Engine::Ollama), None);
    assert!(flagged.failed);
    assert_eq!(
        flagged.detail,
        "No base URL, so requests go to Anthropic's own cloud, not to Ollama. Set the Base URL."
    );
    // The generic engine is no server to name.
    let flagged = engine_row(openai(), EngineChoice::Named(Engine::Generic), None);
    assert!(flagged.failed);
    assert_eq!(
        flagged.detail,
        "No base URL, so requests go to OpenAI's own cloud, not to a server of your own. Set the Base URL."
    );
    for (provider, engine, base_url) in [
        (openai(), EngineChoice::Auto, None),
        (
            openai(),
            EngineChoice::Named(Engine::Vllm),
            Some("http://127.0.0.1:9/v1"),
        ),
        (openai(), EngineChoice::Named(Engine::OpenAi), None),
        (anthropic(), EngineChoice::Named(Engine::Anthropic), None),
    ] {
        let row = engine_row(provider, engine, base_url);
        assert!(!row.failed, "{engine:?} {base_url:?}");
        assert!(row.detail.starts_with("The server behind the base URL"));
    }
}

/// An open `Engine and limits` sheet names the model in use: a config reload
/// that changes the model changes the title with the facts.
#[test]
fn the_limits_sheet_takes_the_title_of_the_model_in_use_after_a_reload() {
    let mut cfg = Arc::new(in_use("openai:gpt-test"));
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);
    sheet.sheet_mut().set_focus(LIMITS);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert_eq!(sheet.sheet().title(), "gpt-test engine and limits");

    let reloaded = in_use("anthropic:claude-test");
    sheet.refresh(&reloaded, &reloaded);
    assert_eq!(sheet.sheet().title(), "claude-test engine and limits");
}

/// The `Engine and limits` link opens a read-only sheet of what is known
/// of the model in use, in the words `/status` and ACP's `/settings` use.
#[test]
fn the_limits_link_shows_the_shared_facts() {
    let mut cfg = Arc::new(in_use("openai:gpt-test"));
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);
    let link = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == LIMITS)
        .map(|row| row.kind.clone());
    assert_eq!(
        link,
        Some(RowKind::Link {
            value: "OpenAI · 128,000 tokens".to_string()
        })
    );
    sheet.sheet_mut().set_focus(LIMITS);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert_eq!(sheet.sheet().title(), "gpt-test engine and limits");
    let model: ModelRef = "openai:gpt-test".parse().unwrap();
    let facts = agent::model_facts::ModelFacts::for_model(&model, &cfg);
    let expected: Vec<(String, Option<String>)> = agent::present::model_fact_rows(&facts)
        .into_iter()
        .map(|row| (row.field, Some(row.value)))
        .collect();
    let shown: Vec<(String, Option<String>)> = sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| match &row.kind {
            RowKind::Value { value, .. } => (row.label.clone(), value.clone()),
            other => panic!("a fact, not {other:?}"),
        })
        .collect();
    assert_eq!(shown, expected);
}

/// While a provider's list loads or after it failed, its group says so on
/// one `Provider` row (a failure in `err`) that opens its details; the
/// other provider's models stay. A key that is missing never starts a
/// fetch.
#[test]
fn a_list_that_is_loading_or_failed_says_so() {
    let mut cfg = Arc::new(in_use("openai:gpt-test"));
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    // With a key to ask with (the cloud with none says so, whatever its list
    // holds), the list's own words show.
    let mut keyed = in_use("openai:gpt-test");
    keyed.set_resolved_key(&ProviderName::openai(), Some("k".into()));
    let keyed = Arc::new(keyed);
    let mut sheet = sheet(&cfg);
    *sheet.providers[1].state.lock().unwrap() = ModelListState::Loading;
    sheet.refresh(&keyed, &keyed);
    assert_eq!(
        ids(&sheet),
        ["model:anthropic:claude-test", "provider:openai"],
        "no settings link while nothing is listed"
    );
    let row = &sheet.sheet().rows()[1];
    assert_eq!(
        row.kind,
        RowKind::Link {
            value: "loading models…".to_string()
        }
    );
    assert_eq!(row.group.as_deref(), Some("openai"));
    assert!(!row.failed);

    *sheet.providers[1].state.lock().unwrap() = ModelListState::Error("down".into());
    sheet.refresh(&keyed, &keyed);
    let row = &sheet.sheet().rows()[1];
    assert_eq!(
        row.kind,
        RowKind::Link {
            value: "down".to_string()
        }
    );
    assert!(row.failed);

    // `enter` on it opens that provider's details.
    sheet.sheet_mut().set_focus("provider:openai");
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(
        &sheet.sub,
        Some(Sub::Provider(form)) if form.provider() == Some(&ProviderName::openai())
    ));
    assert_eq!(sheet.sheet().title(), "openai");

    let state = Arc::new(Mutex::new(ModelListState::Loading));
    assert!(spawn_models_fetch(
        Arc::clone(&state),
        &ProviderName::openai(),
        &cfg,
        Frontend::Tui
    )
    .is_none());
    assert!(matches!(
        &*state.lock().unwrap(),
        ModelListState::Error(problem) if problem.summary == "No API key: ctrl+e to add one."
    ));
}

/// The sheet is interactive, so a stalled endpoint must become a visible
/// error rather than an indefinite "loading models…". Before the deadline
/// existed there was none at all — and for a localhost `base_url`
/// `list_models` also probes several native metadata paths in series through
/// the retry wrapper, so the row could sit loading for minutes.
#[tokio::test]
async fn a_stalled_endpoint_becomes_a_timeout_error_not_a_permanent_loading_row() {
    // A listener that accepts and never replies. Inlined rather than shared:
    // the providers crate's equivalent helper is `#[cfg(test)]`, so it does
    // not cross the crate boundary.
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind stalling listener");
    let addr = listener.local_addr().expect("listener addr");
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });

    let mut cfg = Config::default();
    cfg.providers
        .entry(ProviderName::openai())
        .or_default()
        .base_url = Some(format!("http://{addr}"));
    cfg.set_resolved_key(&ProviderName::openai(), Some("k".into()));

    let state = Arc::new(Mutex::new(ModelListState::Loading));
    let handle = spawn_models_fetch_within(
        Arc::clone(&state),
        &ProviderName::openai(),
        &cfg,
        Frontend::Tui,
        std::time::Duration::from_millis(120),
    )
    .expect("an api key is configured, so the fetch starts");
    handle.await.expect("fetch task completes");

    let guard = state.lock().unwrap_or_else(PoisonError::into_inner);
    match &*guard {
        ModelListState::Error(problem) => {
            assert!(
                problem.summary.starts_with("No answer from "),
                "{problem:?}"
            );
            assert!(
                problem.summary.contains(&addr.to_string()),
                "the summary must name the unreachable endpoint: {problem:?}"
            );
        }
        other => panic!("expected a timeout error, got {other:?}"),
    }
}

/// A limit learned from a refusal for memory shows as the input limit with
/// its source, in the words `/status` and ACP's `/settings` use.
#[test]
fn the_limits_sheet_shows_a_learned_memory_limit() {
    let mut cfg = Arc::new(in_use("openai:gpt-memory"));
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let model: ModelRef = "openai:gpt-memory".parse().unwrap();
    agent::providers::resolve_model(&model, &cfg).memory_limit(Some(13_000));
    let mut sheet = sheet(&cfg);
    sheet.sheet_mut().set_focus(LIMITS);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    let input = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.label == "Input limit")
        .and_then(|row| match &row.kind {
            RowKind::Value { value, .. } => value.clone(),
            _ => None,
        });
    assert_eq!(
        input.as_deref(),
        Some("13,000 tokens, learned from an out-of-memory refusal")
    );
}

/// Answer every request on a loopback port with a model list, and report the
/// headers of each one, so a test sees what the sheet's fetch actually sent.
async fn serve_model_list() -> (String, Arc<Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind model-list listener");
    let addr = listener.local_addr().expect("listener addr");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let read = socket.read(&mut buf).await.unwrap_or(0);
                seen.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..read]).to_ascii_lowercase());
                let body = r#"{"data":[{"id":"local-model"}]}"#;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}"), requests)
}

/// A provider with a custom `base_url` and no key is asked for its models:
/// local servers need no key, so the sheet must not refuse them with "No API
/// key" before sending anything (#194), and the request carries no credential.
#[tokio::test]
async fn a_keyless_custom_endpoint_is_asked_for_its_models() {
    for provider in [ProviderName::anthropic(), ProviderName::openai()] {
        let (base_url, requests) = serve_model_list().await;
        let mut cfg = Config::default();
        cfg.providers.entry(provider.clone()).or_default().base_url = Some(base_url);
        assert!(cfg.api_key(&provider).is_none());

        let state = Arc::new(Mutex::new(ModelListState::Loading));
        let handle = spawn_models_fetch(Arc::clone(&state), &provider, &cfg, Frontend::Tui)
            .expect("a keyless custom endpoint starts the fetch");
        handle.await.expect("fetch task completes");

        assert!(
            matches!(&*state.lock().unwrap(), ModelListState::Loaded(ids) if ids == &["local-model"]),
            "{provider}: {:?}",
            state.lock().unwrap()
        );
        let requests = requests.lock().unwrap();
        assert!(!requests.is_empty(), "{provider}: nothing was sent");
        for request in requests.iter() {
            assert!(!request.contains("authorization:"), "{provider}: {request}");
            assert!(!request.contains("x-api-key:"), "{provider}: {request}");
        }
    }
}

fn with_named_providers() -> Config {
    let mut cfg = Config::default();
    crate::app::with_cloud_providers(&mut cfg);
    for (name, protocol, base_url) in [
        (
            "Local Ollama",
            BackendProtocol::OpenAi,
            "http://127.0.0.1:11434/v1",
        ),
        (
            "Work Claude",
            BackendProtocol::Anthropic,
            "https://claude.example",
        ),
    ] {
        cfg.providers.insert(
            ProviderName::new(name).unwrap(),
            agent::config::schema::ProviderConfig {
                protocol: Some(protocol),
                base_url: Some(base_url.to_string()),
                ..Default::default()
            },
        );
    }
    cfg
}

/// A custom provider is a group named after it, and what its details offer
/// follows its PROTOCOL, never its name: strict tool calls only on an
/// OpenAI-compatible one, and only the engines that speak its protocol.
#[test]
fn a_named_provider_is_a_group_and_its_rows_follow_its_protocol() {
    let cfg = with_named_providers();
    let ollama = ProviderName::new("Local Ollama").unwrap();
    let claude = ProviderName::new("Work Claude").unwrap();
    let sheet = ModelSheet::with_loaded_models(
        &cfg,
        &[
            (ollama.clone(), vec!["qwen3:latest".to_string()]),
            (claude.clone(), vec!["claude-x".to_string()]),
        ],
    );
    let rows = sheet.sheet().rows();
    let groups: Vec<&str> = rows.iter().filter_map(|row| row.group.as_deref()).collect();
    for name in ["Local Ollama", "Work Claude", "anthropic", "openai"] {
        assert!(groups.contains(&name), "{name} is not a group: {groups:?}");
    }
    assert!(
        rows.iter()
            .any(|row| row.id == "model:Local Ollama:qwen3:latest"),
        "a model row's id carries the provider's name"
    );

    let labels = |name: &ProviderName| -> Vec<String> {
        form::engine_rows(cfg.protocol_of(name), cfg.provider_engine(name))
            .into_iter()
            .map(|row| row.label)
            .collect()
    };
    assert_eq!(labels(&ollama), labels(&ProviderName::openai()));
    assert_eq!(labels(&claude), labels(&ProviderName::anthropic()));
    let row_ids = |name: &ProviderName| -> Vec<String> {
        form::rows_for(name, &cfg)
            .into_iter()
            .map(|row| row.id)
            .collect()
    };
    assert!(row_ids(&ollama).contains(&STRICT_TOOLS.to_string()));
    assert!(!row_ids(&claude).contains(&STRICT_TOOLS.to_string()));
}

/// A provider only the project file declares is edited by writing a section
/// into the GLOBAL doc: it takes its protocol along, so the doc still loads
/// and later saves are not refused.
#[tokio::test]
async fn editing_a_project_only_provider_keeps_the_global_doc_loadable() {
    let merged = with_named_providers();
    let mut cfg = Arc::new(merged);
    let mut global = Arc::new(Config::default());
    let writer = ConfigWriter::test_sink();
    let ollama = ProviderName::new("Local Ollama").unwrap();
    let mut local = ProviderForm::edit(ollama.clone(), &cfg);
    local.answer(
        SheetEvent::Save {
            row: BASE_URL.to_string(),
            value: "http://127.0.0.1:9/v1".to_string(),
        },
        &mut cfg,
        &mut global,
        &writer,
    );
    assert_eq!(global.unresolved_protocol(), None, "{:?}", global.providers);
    assert_eq!(global.protocol_of(&ollama), Some(BackendProtocol::OpenAi));
    assert_eq!(
        global.provider_base_url(&ollama).as_deref(),
        Some("http://127.0.0.1:9/v1")
    );
    // Its engine and strict-tools edits do the same.
    let claude = ProviderName::new("Work Claude").unwrap();
    let mut work = ProviderForm::edit(claude, &cfg);
    for event in [
        SheetEvent::Open(ENGINE.to_string()),
        SheetEvent::Choose("engine:auto".to_string()),
    ] {
        work.answer(event, &mut cfg, &mut global, &writer);
    }
    local.answer(
        SheetEvent::Toggle(STRICT_TOOLS.to_string()),
        &mut cfg,
        &mut global,
        &writer,
    );
    assert_eq!(global.unresolved_protocol(), None);
}

/// A key typed in the details sheet is written to the keyring and the config
/// file records only the mark: the YAML on disk holds no key, and a restart's
/// hydration brings it back.
#[tokio::test]
async fn a_key_typed_in_the_sheet_goes_to_the_keyring_and_not_the_file() {
    const KEY: &str = "sk-typed-CANARY-0123456789";
    let path = std::env::temp_dir().join(format!(
        "lulu-panel-key-{}-{}.yaml",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let writer = ConfigWriter::new(path.clone());
    let mut offline = in_use("anthropic:claude-test");
    offline
        .providers
        .entry(ProviderName::anthropic())
        .or_default()
        .base_url = Some("http://127.0.0.1:9".to_string());
    let mut cfg = Arc::new(offline);
    let mut global = Arc::clone(&cfg);
    let mut sheet = sheet(&cfg);
    sheet.open_provider(ProviderName::anthropic(), &cfg);
    sheet.sheet_mut().set_focus(API_KEY);

    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    type_text(&mut sheet, KEY, &mut cfg, &mut global, &writer);
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(action, PanelAction::ReloadConfig));
    writer.flush().expect("the writer flushes");

    let text = std::fs::read_to_string(&path).expect("the config was written");
    assert!(!text.contains(KEY) && !text.contains("api_key"), "{text}");
    assert!(text.contains("has_keyring_secret: true"), "{text}");

    // A restart: read the file again and fetch from the same keyring.
    let mut reloaded = agent::config::read_config_file(&path).expect("the file reads");
    assert_eq!(
        reloaded.resolved_key_names().count(),
        0,
        "the file holds no key"
    );
    let outcome = agent::credentials::hydrate_keys(&mut reloaded, writer.credentials().as_ref());
    assert!(outcome.is_complete(), "{outcome:?}");
    assert_eq!(
        reloaded
            .api_key(&ProviderName::anthropic())
            .unwrap()
            .expose_secret(),
        KEY
    );
    std::fs::remove_file(&path).ok();
}

/// When the keyring cannot be written the sheet says so, nothing changes, and
/// the key is not written anywhere: no plaintext fallback.
#[tokio::test]
async fn a_key_the_keyring_refuses_is_reported_and_saved_nowhere() {
    const KEY: &str = "sk-refused-CANARY-0123456789";
    let mut writer = ConfigWriter::test_sink();
    writer.set_credentials(Arc::new(agent::credentials::MemoryStore::unavailable()));
    let mut offline = in_use("anthropic:claude-test");
    offline
        .providers
        .entry(ProviderName::anthropic())
        .or_default()
        .base_url = Some("http://127.0.0.1:9".to_string());
    let mut cfg = Arc::new(offline);
    let mut global = Arc::clone(&cfg);
    let mut sheet = sheet(&cfg);
    sheet.open_provider(ProviderName::anthropic(), &cfg);
    sheet.sheet_mut().set_focus(API_KEY);

    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    type_text(&mut sheet, KEY, &mut cfg, &mut global, &writer);
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    let PanelAction::Message(text) = action else {
        panic!("the failure is a message, got {action:?}");
    };
    assert!(text.contains("not saved anywhere"), "{text}");
    assert!(
        !text.contains(KEY),
        "the key never reaches a message: {text}"
    );
    // The failed write is how the keyring was found to be unavailable.
    assert!(cfg.keyring_unavailable() && global.keyring_unavailable());
    // Whatever the environment holds, the process holds no key.
    assert_eq!(cfg.resolved_key_names().count(), 0);
    assert_eq!(global.resolved_key_names().count(), 0);
    assert!(!global.providers[&ProviderName::anthropic()].has_keyring_secret);
    assert!(
        matches!(sheet.sub, Some(Sub::Provider(..))),
        "the sheet stays open"
    );
}

/// With no OS keyring the key row says so (in `err`) instead of `not set`, its
/// detail names the environment variable, and editing it is refused with the
/// same words: nothing is stored anywhere.
#[tokio::test]
async fn without_a_keyring_the_key_row_says_so_and_editing_is_refused() {
    const KEY: &str = "sk-nokeyring-CANARY-0123456789";
    let writer = ConfigWriter::test_sink();
    let mut offline = in_use("anthropic:claude-test");
    offline
        .providers
        .entry(ProviderName::anthropic())
        .or_default()
        .base_url = Some("http://127.0.0.1:9".to_string());
    offline.set_keyring_unavailable(true);
    let mut cfg = Arc::new(offline);
    let mut global = Arc::clone(&cfg);
    let mut sheet = sheet(&cfg);
    sheet.open_provider(ProviderName::anthropic(), &cfg);
    sheet.sheet_mut().set_focus(API_KEY);

    let row = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == API_KEY)
        .unwrap();
    assert_eq!(
        row.kind,
        RowKind::Value {
            value: None,
            unset: Unset::KeyringUnavailable.render()
        }
    );
    assert!(row.failed, "drawn in err");
    assert_eq!(
        row.detail,
        "No OS keyring on this machine. Set ANTHROPIC_API_KEY in the environment instead."
    );

    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    type_text(&mut sheet, KEY, &mut cfg, &mut global, &writer);
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    let PanelAction::Message(text) = action else {
        panic!("the refusal is a message, got {action:?}");
    };
    assert!(text.contains("No OS keyring"), "{text}");
    assert!(!text.contains(KEY), "{text}");
    assert_eq!(cfg.resolved_key_names().count(), 0);
    assert!(!global.providers[&ProviderName::anthropic()].has_keyring_secret);
    assert!(writer
        .credentials()
        .get("provider:anthropic")
        .unwrap()
        .is_none());
}

/// A custom provider has no environment variable, and the note says that.
#[test]
fn the_note_for_a_custom_provider_says_it_has_no_key_source() {
    let note = Config::default().keyring_unavailable_note(&ProviderName::new("Groq").unwrap());
    assert!(
        note.contains("only the providers named `anthropic` and `openai`"),
        "{note}"
    );
    assert!(note.contains("Groq"), "{note}");
}

// --- Named providers on the Model tab ----------------------------------------

/// `n` OpenAI-protocol providers `P1`..`Pn`, each with `models` models.
fn many_providers(n: usize, models: usize) -> (Config, Vec<(ProviderName, Vec<String>)>) {
    let mut cfg = Config::default();
    let mut listed = Vec::new();
    for at in 1..=n {
        let provider = ProviderName::new(format!("P{at}")).unwrap();
        cfg.providers.insert(
            provider.clone(),
            agent::config::schema::ProviderConfig {
                protocol: Some(BackendProtocol::OpenAi),
                base_url: Some(format!("http://127.0.0.1:{}/v1", 9000 + at)),
                ..Default::default()
            },
        );
        listed.push((
            provider,
            (1..=models).map(|model| format!("m{at}-{model}")).collect(),
        ));
    }
    (cfg, listed)
}

/// Six providers of ten models: the list asks for few rows and scrolls, yet
/// every model is reachable with the arrows, and a group heading is not a row
/// the cursor stops on.
#[test]
fn many_providers_with_many_models_stay_reachable() {
    let (mut cfg, listed) = many_providers(6, 10);
    cfg.model = Some("P1:m1-1".parse().unwrap());
    let cfg = Arc::new(cfg);
    let mut global = Arc::clone(&cfg);
    let (mut cfg_mut, writer) = (Arc::clone(&cfg), ConfigWriter::test_sink());
    let mut sheet = ModelSheet::with_loaded_models(&cfg, &listed);
    assert!(
        usize::from(sheet.sheet().height()) < sheet.sheet().rows().len(),
        "the list scrolls, it does not grow with its rows"
    );
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..80 {
        if let Some(row) = sheet.sheet().focused() {
            seen.insert(row.label.clone());
            assert!(
                !row.label.starts_with('P') || row.label.len() > 2,
                "{}",
                row.label
            );
        }
        press(
            &mut sheet,
            KeyCode::Down,
            &mut cfg_mut,
            &mut global,
            &writer,
        );
    }
    for at in 1..=6 {
        for model in 1..=10 {
            assert!(
                seen.contains(&format!("m{at}-{model}")),
                "m{at}-{model} unreachable"
            );
        }
    }
    // The groups are the providers, by name, in order.
    let groups: Vec<&str> = {
        let mut groups = Vec::new();
        for row in sheet.sheet().rows() {
            if let Some(group) = row.group.as_deref() {
                if groups.last() != Some(&group) {
                    groups.push(group);
                }
            }
        }
        groups
    };
    assert_eq!(groups, ["P1", "P2", "P3", "P4", "P5", "P6"]);
}

/// A provider name with a space or a dot rides in a row id and comes back out:
/// the model row, the provider row and the palette's detail rows all name it.
#[test]
fn provider_names_with_spaces_and_dots_round_trip_through_row_ids() {
    let mut cfg = Config::default();
    for provider in ["Work OpenAI", "llama.cpp box", "v1.5 beta"] {
        cfg.providers.insert(
            ProviderName::new(provider).unwrap(),
            agent::config::schema::ProviderConfig {
                protocol: Some(BackendProtocol::OpenAi),
                base_url: Some("http://127.0.0.1:9/v1".to_string()),
                ..Default::default()
            },
        );
    }
    let sheet = ModelSheet::with_loaded_models(
        &cfg,
        &[(
            ProviderName::new("llama.cpp box").unwrap(),
            vec!["qwen3:latest".to_string()],
        )],
    );
    let model_row = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id.starts_with("model:"))
        .unwrap();
    assert_eq!(model_row.id, "model:llama.cpp box:qwen3:latest");
    assert_eq!(
        ModelSheet::provider_of(&model_row.id, &cfg),
        Some(ProviderName::new("llama.cpp box").unwrap())
    );
    for provider in ["Work OpenAI", "v1.5 beta"] {
        let row = sheet
            .sheet()
            .rows()
            .iter()
            .find(|row| row.group.as_deref() == Some(provider))
            .unwrap();
        assert_eq!(row.id, format!("provider:{provider}"));
        assert_eq!(
            ModelSheet::provider_of(&row.id, &cfg),
            Some(ProviderName::new(provider).unwrap())
        );
    }
    let palette = ModelSheet::palette_rows(&cfg);
    assert!(palette
        .iter()
        .any(|row| row.id == "provider:Work OpenAI/api-key" && row.description == "Work OpenAI"));
}

/// Three named providers: a keyless local one is asked for its models (no `No
/// API key` row), and choosing a model of another swaps to it.
#[tokio::test]
async fn named_providers_are_groups_and_choosing_one_swaps_the_model() {
    let mut cfg = Config::default();
    for (provider, url) in [
        ("Local Ollama", "http://127.0.0.1:9/v1"),
        ("Groq", "http://127.0.0.1:9/v1"),
        ("Work OpenAI", "http://127.0.0.1:9/v1"),
    ] {
        cfg.providers.insert(
            ProviderName::new(provider).unwrap(),
            agent::config::schema::ProviderConfig {
                protocol: Some(BackendProtocol::OpenAi),
                base_url: Some(url.to_string()),
                ..Default::default()
            },
        );
    }
    cfg.model = Some("Local Ollama:qwen".parse().unwrap());
    let mut cfg = Arc::new(cfg);
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let mut sheet = ModelSheet::with_loaded_models(
        &cfg,
        &[
            (
                ProviderName::new("Local Ollama").unwrap(),
                vec!["qwen".to_string()],
            ),
            (
                ProviderName::new("Groq").unwrap(),
                vec!["llama-3.3-70b".to_string()],
            ),
            (
                ProviderName::new("Work OpenAI").unwrap(),
                vec!["gpt-5.5".to_string()],
            ),
        ],
    );
    let groups: Vec<&str> = sheet
        .sheet()
        .rows()
        .iter()
        .filter_map(|row| row.group.as_deref())
        .collect();
    for provider in ["Groq", "Local Ollama", "Work OpenAI"] {
        assert!(groups.contains(&provider), "{groups:?}");
    }
    sheet.sheet_mut().set_focus("model:Groq:llama-3.3-70b");
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    let PanelAction::SwapModel(model) = action else {
        panic!("a swap, got {action:?}");
    };
    assert_eq!(model.to_string(), "Groq:llama-3.3-70b");

    // A keyless local provider is fetched: no short-circuit error.
    let state = Arc::new(Mutex::new(ModelListState::Loading));
    let fetch = spawn_models_fetch(
        Arc::clone(&state),
        &ProviderName::new("Local Ollama").unwrap(),
        &cfg,
        Frontend::Tui,
    );
    assert!(fetch.is_some(), "a keyless local provider is asked");
    if let Some(fetch) = fetch {
        fetch.abort();
    }
}

/// The words of the list for `provider` when the fetch does not start.
fn not_asked(provider: &ProviderName, cfg: &Config) -> String {
    let state = Arc::new(Mutex::new(ModelListState::Loading));
    assert!(spawn_models_fetch(Arc::clone(&state), provider, cfg, Frontend::Tui).is_none());
    let words = match &*state.lock().unwrap() {
        ModelListState::Error(problem) => problem.summary.clone(),
        other => panic!("not an error: {other:?}"),
    };
    words
}

/// A key `cfg` holds for the official `openai`, taken away by a project config.
fn withheld_openai() -> Config {
    let mut cfg = in_use("openai:gpt-test");
    cfg.set_resolved_key(
        &ProviderName::openai(),
        Some(agent::credentials::SecretString::from(
            "sk-fake-key-for-a-test",
        )),
    );
    cfg.providers
        .get_mut(&ProviderName::openai())
        .unwrap()
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: std::path::PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["protocol"],
        had_key: true,
    });
    cfg
}

/// The Model tab used to say `No API key: ctrl+e to add one.` for a key lulu
/// would not use (#310): it names why.
#[test]
fn a_key_a_project_took_away_is_named_not_called_missing() {
    let cfg = withheld_openai();
    assert!(agent::providers::resolver::api_key_missing(
        &ProviderName::openai(),
        &cfg
    ));
    assert_eq!(
        not_asked(&ProviderName::openai(), &cfg),
        "No API key used: a project config changed where its key goes. ctrl+e for details."
    );
    assert_eq!(
        provider_note(&ProviderName::openai(), &cfg),
        "Provider  base URL default · key not used (project config) · strict tool calls"
    );
}

/// A key the project took lives only in the environment of a legacy name whose
/// protocol it changed: the merged config reads no variable any more, and the mark
/// still says there was a key to lose.
#[test]
fn a_key_only_the_marks_record_says_was_lost_is_still_named() {
    let mut cfg = in_use("openai:gpt-test");
    cfg.providers
        .get_mut(&ProviderName::openai())
        .unwrap()
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: std::path::PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["protocol"],
        had_key: true,
    });
    assert_eq!(
        not_asked(&ProviderName::openai(), &cfg),
        "No API key used: a project config changed where its key goes. ctrl+e for details."
    );
}

#[test]
fn a_key_the_keyring_entry_refuses_is_named_not_called_missing() {
    use agent::credentials::KeyRefusal;
    for (refusal, line, fact) in [
        (
            KeyRefusal::OtherAddress,
            "No API key used: the saved key was entered for another address. ctrl+e to enter it again.",
            "key not used (entered for another address)",
        ),
        (
            KeyRefusal::Unreadable,
            "No API key used: the saved key could not be read. ctrl+e to enter it again.",
            "key not used (unreadable)",
        ),
        (
            KeyRefusal::NewerLulu,
            "No API key used: the saved key was written by a newer lulu. Update lulu first.",
            "key not used (written by a newer lulu)",
        ),
    ] {
        let mut cfg = in_use("openai:gpt-test");
        cfg.refused_keys.insert(ProviderName::openai(), refusal);
        assert_eq!(not_asked(&ProviderName::openai(), &cfg), line);
        assert!(provider_note(&ProviderName::openai(), &cfg).contains(fact));
    }
}

/// What does not change: no key at all is still the generic line, and a
/// withheld mark on a provider with nothing to lose is no reason; neither is
/// the machine's missing keyring, which keeps its own words.
#[test]
fn a_provider_with_no_key_to_lose_keeps_the_generic_line() {
    let mut cfg = in_use("openai:gpt-test");
    cfg.providers
        .get_mut(&ProviderName::openai())
        .unwrap()
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: std::path::PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["protocol"],
        had_key: false,
    });
    assert_eq!(
        not_asked(&ProviderName::openai(), &cfg),
        "No API key: ctrl+e to add one."
    );
    assert!(provider_note(&ProviderName::openai(), &cfg).contains("no API key"));

    let mut offline = withheld_openai();
    offline.set_keyring_unavailable(true);
    assert_eq!(
        not_asked(&ProviderName::openai(), &offline),
        offline.keyring_unavailable_note(&ProviderName::openai())
    );
}

/// A provider with a saved key is deleted from its form here as a key write
/// (off the event loop); when the keyring has answered, the form is gone, as it
/// is after `esc`, and the provider with it.
#[test]
fn a_provider_deleted_from_its_form_on_this_tab_closes_the_form() {
    let anthropic = ProviderName::anthropic();
    let mut base = in_use("openai:gpt-test");
    base.providers
        .entry(anthropic.clone())
        .or_default()
        .has_keyring_secret = true;
    let writer = ConfigWriter::test_sink();
    agent::credentials::store_provider_key(
        writer.credentials().as_ref(),
        &base,
        &anthropic,
        "sk-1".to_string().into(),
    )
    .unwrap();
    let mut cfg = Arc::new(base);
    let mut global = Arc::clone(&cfg);
    let mut sheet = sheet(&cfg);
    sheet.sheet_mut().set_focus("model:anthropic:claude-test");
    press_with(
        &mut sheet,
        KeyCode::Char('e'),
        KeyModifiers::CONTROL,
        &mut cfg,
        &mut global,
        &writer,
    );
    assert!(matches!(sheet.sub, Some(Sub::Provider(..))));

    sheet.sheet_mut().set_focus("delete");
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(cfg.providers.contains_key(&anthropic), "it asked first");
    // The form hands the deletion over; it has not happened yet.
    let job = match press_raw(
        &mut sheet,
        KeyCode::Enter,
        KeyModifiers::NONE,
        &mut cfg,
        &mut global,
        &writer,
    ) {
        PanelAction::WriteKey(job) => job,
        other => panic!("a key write, got {other:?}"),
    };
    assert!(cfg.providers.contains_key(&anthropic));
    assert!(matches!(sheet.sub, Some(Sub::Provider(..))));

    let store = Arc::clone(writer.credentials());
    let (settled, _) = job.run_to_end(store.as_ref(), &mut cfg, &mut global, &writer);
    sheet.key_write_settled(&settled, &cfg);
    assert!(!cfg.providers.contains_key(&anthropic));
    assert!(store.get("provider:anthropic").unwrap().is_none());
    assert!(sheet.sub.is_none(), "the form is gone with its provider");
}

/// A provider the config alone cannot use says why on its row, whatever its
/// list is: an address with no protocol is told the fix, not a refusal.
#[test]
fn a_provider_the_config_cannot_use_says_why_even_when_its_list_is_in() {
    let mut cfg = in_use("openai:gpt-test");
    let lab = ProviderName::new("lab").unwrap();
    cfg.providers.insert(
        lab.clone(),
        agent::config::schema::ProviderConfig {
            base_url: Some("http://127.0.0.1:8000".to_string()),
            ..Default::default()
        },
    );
    let sheet = ModelSheet::with_loaded_models(&cfg, &[(lab, Vec::new())]);
    let row = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == "provider:lab")
        .expect("lab has a provider row");
    assert!(row.failed, "{row:?}");
    let RowKind::Link { value } = &row.kind else {
        panic!("a link row, got {row:?}");
    };
    assert!(value.contains("no `protocol`"), "{value}");
}
