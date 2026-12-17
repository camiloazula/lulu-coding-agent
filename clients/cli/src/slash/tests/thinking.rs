//! Slash tests of thinking and effort: the switch, the saved effort and each engine's levels.

use super::*;
use crate::events::senders::LoopSenders;

/// An app on the `openai` provider, whose config names an engine (a
/// thinking switch is recorded for it, or not) and declares the effort levels
/// lulu can then back (it offers and sends none it cannot back).
fn thinking_app(engine: Option<agent::model::Engine>) -> App {
    thinking_app_declaring(engine, Some(["none", "low", "medium", "high", "xhigh"]))
}

/// [`thinking_app`] with `levels` declared under the provider (`None`: none).
fn thinking_app_declaring(engine: Option<agent::model::Engine>, levels: Option<[&str; 5]>) -> App {
    let mut cfg = agent::Config::default();
    cfg.providers.insert(
        agent::ProviderName::openai(),
        agent::ProviderConfig {
            engine: engine.map(agent::model::EngineChoice::Named),
            effort_levels: levels.map(|levels| levels.map(String::from).to_vec()),
            ..Default::default()
        },
    );
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(cfg.clone()),
        Arc::new(cfg),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app
}

/// The notices and errors the transcript holds, in order.
fn system_rows(app: &App) -> Vec<String> {
    app.conversation
        .transcript
        .pending_blocks
        .iter()
        .filter_map(|block| match block {
            TurnBlock::System { text } | TurnBlock::Error { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// `/thinking on|off` turns the session's thinking on or off where the
/// engine has a switch: the agent is asked at once, the effort level is not
/// touched, and the status row follows what the agent confirms in the words
/// every frontend uses.
#[tokio::test]
async fn thinking_turns_off_and_on_apart_from_the_effort() {
    let mut app = thinking_app(Some(agent::model::Engine::LlamaCpp));
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    assert_eq!(app.reasoning_words(), "Thinking: on · Effort: low");

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/thinking OFF",
    )
    .await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
            if session_id == "s-1" && name == "thinking" && value == "off"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { .. })
    ));
    assert!(
        op_rx.try_recv().is_err(),
        "the effort is not asked to change"
    );
    app.session_setting_changed("s-1", "thinking", "off");
    assert_eq!(app.reasoning_words(), "Thinking: off");
    assert_eq!(app.effort_level(), "low", "the level is kept");
    assert_eq!(
        system_rows(&app),
        ["Saved as default: thinking off for openai".to_string()]
    );

    // `/effort <level>` while thinking is off is accepted, and shown again
    // once thinking is on.
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort high",
    )
    .await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. }) if name == "effort" && value == "high"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { .. })
    ));
    app.session_setting_changed("s-1", "effort", "high");
    assert_eq!(app.reasoning_words(), "Thinking: off");
    assert_eq!(
        system_rows(&app).last().map(String::as_str),
        Some("Saved as default: effort high for openai; it applies when thinking is on")
    );
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/thinking on",
    )
    .await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. }) if name == "thinking" && value == "on"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { .. })
    ));
    app.session_setting_changed("s-1", "thinking", "on");
    assert_eq!(app.reasoning_words(), "Thinking: on · Effort: high");

    // A word that is neither state is refused before anything is sent.
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/thinking maybe",
    )
    .await;
    assert!(op_rx.try_recv().is_err());
    assert!(system_rows(&app)
        .last()
        .is_some_and(|row| row.contains("Unknown thinking 'maybe'")));
}

/// `/thinking off` saves the state for the provider, beside its effort,
/// without touching the saved effort.
#[tokio::test]
async fn thinking_saves_and_leaves_the_saved_effort() {
    let mut app = thinking_app(Some(agent::model::Engine::LlamaCpp));
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort high",
    )
    .await;
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/thinking off",
    )
    .await;
    let provider = agent::ProviderName::openai();
    assert_eq!(app.settings.config.thinking(&provider), "off");
    assert_eq!(app.settings.config.effort(&provider), "high");
    assert!(system_rows(&app)
        .iter()
        .any(|row| row == "Saved as default: thinking off for openai"));
    let mut sent = Vec::new();
    while let Ok(op) = op_rx.try_recv() {
        sent.push(op);
    }
    assert!(sent
        .iter()
        .any(|op| matches!(op, AgentOp::RefreshConfig { .. })));
}

/// Where the engine records no thinking switch, `/thinking` says so for
/// either state, and the status row shows only the effort.
#[tokio::test]
async fn thinking_reports_that_an_engine_has_no_switch() {
    let mut app = thinking_app(None);
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    for command in ["/thinking off", "/thinking on", "/thinking off"] {
        run_slash(
            &mut app,
            &LoopSenders::for_test(&op_tx, &pending_tx),
            command,
        )
        .await;
    }
    assert!(op_rx.try_recv().is_err(), "nothing is sent");
    assert_eq!(
        system_rows(&app),
        vec![agent::present::THINKING_UNSUPPORTED.to_string(); 3]
    );
    assert_eq!(app.reasoning_words(), "Effort: low");
    assert_eq!(
        app.settings.config.thinking(&agent::ProviderName::openai()),
        agent::config::DEFAULT_THINKING,
        "nothing is saved"
    );
}

/// An engine that ignores the effort hint (oMLX, measured) has no effort
/// to show or set: its words are only the thinking switch, `/effort <level>`
/// says why and sends nothing, and the settings tab's levels are a locked row.
#[tokio::test]
async fn an_engine_that_ignores_effort_has_no_effort_to_set() {
    for engine in [agent::model::Engine::Omlx, agent::model::Engine::MlxLm] {
        an_engine_that_ignores_effort_has_none_to_set(engine).await;
    }
}

async fn an_engine_that_ignores_effort_has_none_to_set(engine: agent::model::Engine) {
    let mut app = thinking_app(Some(engine));
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    assert_eq!(app.reasoning_words(), "Thinking: on", "{engine}");
    assert_eq!(
        app.settings_context().effort_unavailable,
        Some(agent::EffortUnavailable::Unsupported)
    );
    assert!(app.settings_context().effort_levels.is_empty());

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort high",
    )
    .await;
    assert!(op_rx.try_recv().is_err(), "no level is sent");
    assert_eq!(
        system_rows(&app).last().map(String::as_str),
        Some(agent::present::EFFORT_IGNORED)
    );

    // Thinking still works there.
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/thinking off",
    )
    .await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. }) if name == "thinking" && value == "off"
    ));
}

/// An engine that reads effort keeps its levels in the context.
#[test]
fn an_engine_that_reads_effort_offers_its_levels() {
    let app = thinking_app(Some(agent::model::Engine::LlamaCpp));
    assert_eq!(app.settings_context().effort_unavailable, None);
    assert!(!app.settings_context().effort_levels.is_empty());
}

/// An app on an `openai` provider at `endpoint` whose model list published
/// `levels` for model `id` (seeded in place of the background read).
fn listed_app(endpoint: &str, id: &str, levels: Vec<&'static str>) -> App {
    let mut cfg = agent::Config::default();
    cfg.providers.insert(
        agent::ProviderName::openai(),
        agent::ProviderConfig {
            base_url: Some(endpoint.to_string()),
            ..Default::default()
        },
    );
    // The key is the endpoint the provider resolves to (`OpenAI` gets its `/v1`).
    agent::providers::engine::seed_listed_effort_levels(
        agent::BackendProtocol::OpenAi,
        &agent::providers::resolver::resolved_base_url(&agent::ProviderName::openai(), &cfg),
        id,
        levels,
    );
    let mut app = App::new(
        Some(format!("openai:{id}").parse().unwrap()),
        Arc::new(cfg.clone()),
        Arc::new(cfg),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app
}

/// The levels offered are the model's published ones, `/effort`
/// refuses the others naming the ones it has, and a level kept from another
/// model of the provider shows as the nearest the model takes (the level the
/// request sends), not as itself.
#[tokio::test]
async fn the_effort_levels_are_the_models_published_ones() {
    let mut app = listed_app(
        "http://127.0.0.1:9/tui-effort-listed",
        "alpha",
        vec!["low", "medium", "xhigh"],
    );
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let context = app.settings_context();
    assert_eq!(context.effort_levels, ["low", "medium", "xhigh"]);
    assert_eq!(context.effort_unavailable, None);

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort max",
    )
    .await;
    assert!(
        op_rx.try_recv().is_err(),
        "a level the model lacks is not sent"
    );
    let refusal = system_rows(&app).last().cloned().unwrap_or_default();
    assert!(
        refusal.contains("low, medium, xhigh") && !refusal.contains("none"),
        "{refusal}"
    );

    // `high` kept from another model: shown as the level the request sends.
    app.session_setting_changed("s-1", "effort", "high");
    assert_eq!(app.effort_level(), "medium");
    assert!(app.reasoning_words().contains("Effort: medium"));

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort xhigh",
    )
    .await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. }) if name == "effort" && value == "xhigh"
    ));
}

/// A model whose list says it takes no effort is "unavailable", said as such
/// (not "no model"), and nothing is sent.
#[tokio::test]
async fn a_model_whose_list_says_it_takes_no_effort_has_none_to_set() {
    let mut app = listed_app("http://127.0.0.1:9/tui-effort-none", "plain", Vec::new());
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let context = app.settings_context();
    assert!(context.effort_levels.is_empty());
    assert_eq!(
        context.effort_unavailable,
        Some(agent::EffortUnavailable::Unsupported)
    );

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort high",
    )
    .await;
    assert!(op_rx.try_recv().is_err());
    assert_eq!(
        system_rows(&app).last().map(String::as_str),
        Some(agent::present::EFFORT_IGNORED)
    );
}

/// An engine that reads the hint but whose levels lulu cannot
/// tell (nothing published, nothing declared) offers no effort and says how to
/// get one; declaring levels under the provider turns it on.
#[tokio::test]
async fn an_undeclared_engine_offers_no_effort_until_the_person_declares_levels() {
    let mut app = thinking_app_declaring(Some(agent::model::Engine::LlamaCpp), None);
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let context = app.settings_context();
    assert!(context.effort_levels.is_empty());
    assert_eq!(
        context.effort_unavailable,
        Some(agent::EffortUnavailable::Unknown)
    );
    assert_eq!(app.reasoning_words(), "Thinking: on");

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/effort high",
    )
    .await;
    assert!(op_rx.try_recv().is_err(), "nothing is sent");
    assert_eq!(
        system_rows(&app).last().map(String::as_str),
        Some(agent::present::EFFORT_UNKNOWN)
    );

    let declared = thinking_app(Some(agent::model::Engine::LlamaCpp));
    let context = declared.settings_context();
    assert_eq!(
        context.effort_levels,
        ["none", "low", "medium", "high", "xhigh"]
    );
    assert_eq!(context.effort_unavailable, None);
}
