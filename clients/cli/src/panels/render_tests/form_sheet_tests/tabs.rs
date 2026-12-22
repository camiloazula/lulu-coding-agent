//! Form sheets drawn: the providers tab and its delete question, and the model tab's groups.

use super::*;

/// The Providers tab asks `⊘ Delete Groq?` on its detail line, the name once
/// (the question already names the row), and with no provider the list is
/// just the action, focused, saying why on the detail line.
#[test]
fn the_providers_tab_asks_before_deleting_and_says_when_it_is_empty() {
    let cfg = Arc::new(model_cfg());
    let mut page = crate::panels::ProvidersSheet::new(&cfg);
    page.sheet_mut().set_focus("provider:openai");
    let mut settings = on_settings(page);
    press(
        &mut settings,
        &cfg,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
    );
    let (_, rows, _) = inner(&settings);
    let (_, ask) = find_row(&rows, "Delete openai?");
    // The name is not repeated; what stays true is said instead.
    assert_eq!(
        ask.trim_end(),
        " ⊘ Delete openai?  Still resolves: cloud default, no saved key.",
    );
    assert!(rows
        .iter()
        .any(|row| row.contains("enter delete  ·  esc keep")));

    let empty = Arc::new(Config::default());
    let settings = on_settings(crate::panels::ProvidersSheet::new(&empty));
    let (_, rows, _) = inner(&settings);
    let (_, action) = find_row(&rows, "Add provider");
    assert!(action.contains('›'), "the action has the cursor: {rows:#?}");
    assert!(
        rows.iter()
            .any(|row| row.contains("No providers yet. Add one to get started.")),
        "{rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.contains("ctrl+d")),
        "nothing to delete: {rows:#?}"
    );
}

/// The delete question says what deleting does not undo, in full at 80
/// columns, from the list and from a provider's form: `anthropic` and `openai`
/// still resolve with no section; a provider the user's config and this
/// project's both declare is back next start; a plain provider says nothing
/// but its name. A provider only the project declares is not asked about.
#[test]
fn the_delete_question_says_what_stays() {
    let mut cfg = model_cfg();
    let section = |in_project_config| agent::ProviderConfig {
        protocol: Some(agent::BackendProtocol::OpenAi),
        base_url: Some("http://localhost:8001/v1".to_string()),
        in_project_config,
        ..Default::default()
    };
    for (name, in_project) in [("Local Ollama", true), ("Mine", false), ("Theirs", true)] {
        cfg.providers
            .insert(agent::ProviderName::new(name).unwrap(), section(in_project));
    }
    cfg.providers
        .get_mut(&agent::ProviderName::anthropic())
        .unwrap()
        .in_project_config = true;
    // The user's own config has all but `Theirs`.
    let mut global = cfg.clone();
    global
        .providers
        .remove(&agent::ProviderName::new("Theirs").unwrap());
    let (cfg, global) = (Arc::new(cfg), Arc::new(global));
    let writer = agent::config_writer::ConfigWriter::test_sink();
    let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let key = |settings: &mut crate::panels::SettingsSheet, key| {
        SheetOwner::take_key(
            settings,
            key,
            &mut Arc::clone(&cfg),
            &mut Arc::clone(&global),
            &writer,
        )
    };
    // The question as the list asks it, at 80 columns.
    let ask = |provider: &str| {
        let mut page = crate::panels::ProvidersSheet::new(&cfg);
        page.sheet_mut().set_focus(&format!("provider:{provider}"));
        let mut settings = on_settings(page);
        key(&mut settings, ctrl_d);
        let (_, rows, _) = inner_at(&settings, 80);
        find_row(&rows, "⊘").1
    };
    assert_eq!(
        ask("Local Ollama").trim_end(),
        " ⊘ Delete Local Ollama?  Back next start: this project declares it."
    );
    assert_eq!(
        ask("openai").trim_end(),
        " ⊘ Delete openai?  Still resolves: cloud default, no saved key."
    );
    assert_eq!(
        ask("anthropic").trim_end(),
        " ⊘ Delete anthropic?  Still resolves: this project declares it too."
    );
    assert_eq!(ask("Mine").trim_end(), " ⊘ Delete Mine?");

    // The form's own `Delete this provider` says the same, in the room it has.
    let form_ask = |provider: &str| {
        let mut page = crate::panels::ProvidersSheet::new(&cfg);
        page.sheet_mut().set_focus(&format!("provider:{provider}"));
        let mut settings = on_settings(page);
        key(&mut settings, KeyEvent::from(KeyCode::Enter));
        settings.sheet_mut().set_focus("delete");
        key(&mut settings, KeyEvent::from(KeyCode::Enter));
        let (_, rows, _) = inner_at(&settings, 80);
        find_row(&rows, "⊘").1
    };
    assert_eq!(
        form_ask("Local Ollama").trim_end(),
        " ⊘ Delete provider Local Ollama?  Back next start: this project declares it."
    );
    assert_eq!(
        form_ask("openai").trim_end(),
        " ⊘ Delete provider openai?  Still resolves: cloud default, no saved key."
    );

    // A provider only the project declares is refused, not asked about.
    let mut page = crate::panels::ProvidersSheet::new(&cfg);
    page.sheet_mut().set_focus("provider:Theirs");
    let mut settings = on_settings(page);
    let PanelAction::Message(text) = key(&mut settings, ctrl_d) else {
        panic!("a refusal");
    };
    assert_eq!(
        text,
        "Theirs comes from this project's config; remove it there."
    );
    let (_, rows, _) = inner_at(&settings, 80);
    assert!(!rows.iter().any(|row| row.contains('⊘')), "{rows:#?}");
}

/// The model mockup, on the settings sheet: the settings tabs with Model
/// underlined, the filter, each provider a group of its models as one
/// choose-one list with the one in use, the link to its settings, the
/// provider on the detail line, and the list's keys.
#[test]
fn the_model_tab_groups_the_models_by_provider() {
    let theme = crate::theme::theme();
    let (buffer, rows, _) = inner(&on_settings(model_sheet()));
    let (_, title) = find_row(&rows, "Settings");
    assert!(
        title.starts_with(" Settings   saved to ~/.lulu/config.yaml"),
        "{rows:#?}"
    );
    assert!(title.ends_with("esc close"), "{rows:#?}");
    let (y, tabs) = find_row(&rows, "Permissions");
    assert_eq!(
        tabs,
        " Model   Providers   Permissions   Security   Effort   Profile   Capabilities   Integrations   …"
    );
    let active = style_on(&buffer, y, "Model");
    assert_eq!(active.fg, Some(theme.accent));
    assert!(active
        .add_modifier
        .contains(Modifier::BOLD | Modifier::UNDERLINED));
    assert_eq!(style_on(&buffer, y, "Integrations").fg, Some(theme.muted));
    // The sheet's rhythm: a blank row, the filter and its rule, a blank row,
    // then each provider's group, a blank row between them.
    let below = |at: u16| rows[usize::from(y + at)].as_str();
    assert_eq!(below(1), "");
    assert_eq!(below(2), " filter  type to narrow the list");
    assert!(below(3).trim_start().starts_with('─'), "{rows:#?}");
    assert_eq!(below(4), "");
    assert_eq!(below(5), " anthropic");
    assert_eq!(below(6), "    ○ claude-sonnet-4-5");
    assert_eq!(below(7), "");
    assert_eq!(below(8), " openai");
    assert_eq!(
        style_on(&buffer, y + 8, "openai").fg,
        Some(theme.hint),
        "a group heading"
    );
    let (_, chosen) = find_row(&rows, "nemotron-3.5-lightning  ");
    assert!(
        chosen.starts_with("  › ● nemotron-3.5-lightning  in use"),
        "{rows:#?}"
    );
    let (_, other) = find_row(&rows, "qwen2.5-coder:14b");
    assert_eq!(other, "    ○ qwen2.5-coder:14b");
    let (_, link) = find_row(&rows, "Model settings");
    assert!(link.starts_with("      Model settings"), "{rows:#?}");
    assert!(link.ends_with("nemotron-3.5-lightning ▸"), "{rows:#?}");
    let strict = if agent::providers::strict_tools_default(true) {
        "strict"
    } else {
        "native"
    };
    assert_eq!(
        rows[rows.len() - 4],
        format!(" Provider  base URL http://localhost:8000/v1 · no API key · {strict} tool calls")
    );
    assert_eq!(
        rows[rows.len() - 2],
        " ↑↓ move  ·  ←→ section  ·  enter use  ·  ctrl+e edit provider  ·  esc close"
    );
}

/// A provider whose list failed says why on its `Provider` row, in `err`;
/// `ctrl+e` there opens its details, a sub-screen with the key masked,
/// behind the trail `Settings › Providers`.
#[test]
fn a_failed_list_says_why_and_ctrl_e_opens_the_provider() {
    let theme = crate::theme::theme();
    let cfg = Arc::new(model_cfg());
    let mut model = model_sheet();
    model.fail(
        &agent::ProviderName::openai(),
        "Model server unreachable.",
        &cfg,
    );
    let mut sheet = on_settings(model);
    let (buffer, rows, _) = inner(&sheet);
    let (y, row) = find_row(&rows, "Model server unreachable.");
    assert!(row.starts_with("      Provider"), "{rows:#?}");
    assert!(row.ends_with("Model server unreachable. ▸"), "{rows:#?}");
    assert_eq!(style_on(&buffer, y, "Model server").fg, Some(theme.err));
    assert!(!rows.iter().any(|row| row.contains("Model settings")));

    sheet.sheet_mut().set_focus("provider:openai");
    press(
        &mut sheet,
        &cfg,
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
    );
    sheet.sheet_mut().set_focus("api-key");
    let (_, rows, _) = inner(&sheet);
    let (_, title) = find_row(&rows, "esc back");
    assert!(
        title.starts_with(" Settings  ›  Providers  ›  openai   saved to"),
        "{rows:#?}"
    );
    assert!(title.ends_with("esc back"), "{rows:#?}");
    assert_eq!(
        sheet.sheet().tabs().1,
        crate::panels::SettingsTab::Model as usize,
        "the Model tab stays the highlighted one"
    );
    let (_, key) = find_row(&rows, "API key");
    assert!(key.starts_with("  › API key"), "{rows:#?}");
    assert!(key.ends_with("not set"), "{rows:#?}");
    let (_, url) = find_row(&rows, "Base URL");
    assert!(url.ends_with("http://localhost:8000/v1"), "{rows:#?}");
    find_row(&rows, "Strict tool calls");
    assert_eq!(
        rows[rows.len() - 2],
        " ↑↓ move  ·  ←→ section  ·  enter edit  ·  esc back"
    );

    // The key is typed masked, the cursor after the mask.
    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    for ch in "sk-1".chars() {
        press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Char(ch)));
    }
    let (buffer, rows, cursor) = inner(&sheet);
    let (y, key) = find_row(&rows, "API key");
    assert!(key.ends_with("API key               ••••"), "{rows:#?}");
    assert!(!rows.join("\n").contains("sk-1"));
    let x = u16::try_from(crate::ui_text::display_width(&key)).unwrap() + 1;
    assert_eq!(cursor, Some(Position::new(x, y)));
    assert_eq!(buffer[(x - 1, y)].symbol(), "•");
}

/// The provider's pickers opened from the Model tab keep the trail under
/// `Providers`: `Settings › Providers › openai › Engine`.
#[test]
fn a_picker_opened_from_the_model_tab_names_providers_in_its_trail() {
    let cfg = Arc::new(model_cfg());
    let mut sheet = on_settings(model_sheet());
    // The cursor starts on the model in use: its provider's form.
    press(
        &mut sheet,
        &cfg,
        KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
    );
    sheet.sheet_mut().set_focus("engine");
    press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Enter));
    assert_eq!(sheet.sheet().title(), "Engine");
    assert_eq!(sheet.sheet().trail(), ["Settings", "Providers", "openai"]);
    let (_, rows, _) = inner(&sheet);
    let (_, title) = find_row(&rows, "Engine   saved to");
    assert!(
        title.starts_with(" Settings  ›  Providers  ›  openai  ›  Engine   saved to"),
        "{rows:#?}"
    );
}

/// Six providers of ten models on a screen: drawn, the list shows `… N more`
/// below the first rows, and every step of the cursor (↑↓) leaves the focused
/// row on screen, headings and all.
#[test]
fn many_providers_scroll_with_the_cursor_on_screen() {
    let mut cfg = Config::default();
    let mut listed = Vec::new();
    for at in 1..=6 {
        let provider = agent::ProviderName::new(format!("P{at}")).unwrap();
        cfg.providers.insert(
            provider.clone(),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                base_url: Some(format!("http://127.0.0.1:{}/v1", 9000 + at)),
                ..Default::default()
            },
        );
        listed.push((
            provider,
            (1..=10)
                .map(|model| format!("m{at}-{model}"))
                .collect::<Vec<_>>(),
        ));
    }
    let cfg = Arc::new(cfg);
    let mut sheet = on_settings(ModelSheet::with_loaded_models(&cfg, &listed));
    let (_, rows, _) = inner(&sheet);
    assert!(rows.iter().any(|row| row.contains("more")), "{rows:#?}");
    for step in 0..60 {
        let (_, rows, _) = inner(&sheet);
        let focused = sheet
            .sheet()
            .focused()
            .map(|row| row.label.clone())
            .unwrap();
        assert!(
            rows.iter()
                .any(|row| row.contains(&format!("› ○ {focused}"))
                    || row.contains(&format!("› ● {focused}"))),
            "step {step}: `{focused}` is not on screen: {rows:#?}"
        );
        press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Down));
    }
    // And back up: the first rows say what is above.
    for _ in 0..60 {
        press(&mut sheet, &cfg, KeyEvent::from(KeyCode::Up));
    }
    let (_, rows, _) = inner(&sheet);
    assert!(!rows.iter().any(|row| row.contains("above")), "{rows:#?}");
}
