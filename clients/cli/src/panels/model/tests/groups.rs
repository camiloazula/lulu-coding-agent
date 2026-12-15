//! Model tab tests of the groups: one per provider, moving and choosing, and the edit links.

use super::*;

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
    assert!(matches!(sheet.sub, Some(ModelSubScreen::Provider(..))));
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
    assert!(matches!(sheet.sub, Some(ModelSubScreen::Provider(..))));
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
    assert!(
        matches!(&sheet.sub, Some(ModelSubScreen::Settings(model, _)) if model.id == "gpt-test")
    );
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
